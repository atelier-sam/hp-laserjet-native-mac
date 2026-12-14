/* Fuzz du lecteur de PPD (ppdmin.c) et des gabarits *cupsPJL (pjl.c) : le PPD est lu sous l'identité de cupsd, et ses
 * valeurs finissent dans le flux PJL envoyé à l'imprimante. Ce qu'on exige de n'importe quel octet d'entrée :
 *   - aucune faute mémoire (ASan/UBSan) ni boucle sans fin ;
 *   - un code de retour parmi OK / E_PPD / E_RANGE, jamais E_ARG ni E_NOMEM ni E_IO ;
 *   - si le PPD est accepté : plafonds respectés, noms et choix faits des seuls caractères permis, défaut parmi les
 *     choix, deux lectures du même texte identiques, `m12w_ppd_load` (fichier) identique à `m12w_ppd_parse` (mémoire) ;
 *   - le gabarit développé ne contient AUCUN contrôle hors des paires CR LF : un PPD trafiqué ne fait pas passer d'ESC
 *     ni de commande PJL de plus (c'est la raison d'être de ppdmin et de pjl_expand). */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "buf.h"
#include "fuzz.h"
#include "hp_ppd.h"
#include "pjl.h"
#include "ppdmin.h"

#define CAP ((size_t)M12W_PPD_MAX_BYTES + 256u)

static const char RICH[] =
    "*PPD-Adobe: \"4.3\"\r\n"
    "*cupsPJL pjlA: \"@PJL SET A = %s%n\"\r\n"
    "*cupsPJL\tpjlB: \"@PJL SET B = %?On:1;%?Off:0;%n\"\r\n"
    "*cupsPJL pjlC: \"%?x:y;%?z:w;\"\r\n"
    "*DefaultpjlA: a1\r\n*pjlA a1/Un: \"\"\r\n*pjlA a2/Deux: \"\"\r\n*pjlA a3: \"\"\r\n"
    "*DefaultpjlB: Off\r\n*pjlB On/Oui: \"\"\r\n*pjlB Off/Non: \"\"\r\n"
    "*DefaultpjlC: x\r\n*pjlC x/X: \"\"\r\n*pjlC z/Z: \"\"\r\n";

static const char *const DICT[] = {
    "*cupsPJL ", "*cupsPJL\t", "*Default", "*OpenUI *", "*CloseUI: *", "pjlDensity", "pjlJamRecovery", "pjlA", "%s", "%n", "%?",
    "%%", "%x", "%", ":", ";", "\"", "\"\"", "/", "\r\n", "\n", "\r", "\t", "On:1;", "Off:0;", " 1/1: \"\"", "\033", "@PJL ",
};

static unsigned long long n_ok, n_ppd, n_range;

static int token_char(char c)
{
    return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '.' || c == '+' ||
           c == '-';
}

static int token_ok(const char *s)
{
    const size_t n = strnlen(s, M12W_PPD_NAME_MAX);
    if (n == 0 || n >= M12W_PPD_NAME_MAX)
        return 0;
    for (size_t i = 0; i < n; i++)
        if (!token_char(s[i]))
            return 0;
    return 1;
}

/* Hors CR LF en paire, aucun octet de contrôle. */
static int only_crlf_controls(const uint8_t *p, size_t n)
{
    for (size_t i = 0; i < n; i++) {
        if (p[i] == '\r') {
            if (i + 1 >= n || p[i + 1] != '\n')
                return 0;
            i++;
        } else if (p[i] < 0x20 || p[i] == 0x7f) {
            return 0;
        }
    }
    return 1;
}

/* Rend NULL si tout va bien, sinon la raison. */
static const char *check_ppd(const m12w_ppd *p)
{
    if (p->npjl > M12W_PPD_MAX_PJL)
        return "npjl au-delà du plafond";
    for (unsigned i = 0; i < p->npjl; i++) {
        const m12w_ppd_pjl *o = &p->pjl[i];
        if (!token_ok(o->name) || !token_ok(o->deflt))
            return "nom d'option ou défaut hors des caractères permis";
        if (strnlen(o->tmpl, M12W_PPD_TMPL_MAX) >= M12W_PPD_TMPL_MAX)
            return "gabarit non terminé";
        if (o->nchoices == 0 || o->nchoices > M12W_PPD_MAX_CHOICES)
            return "nombre de choix hors plafond";
        if (m12w_ppd_find_choice(o, o->deflt) == NULL)
            return "défaut absent des choix";
        for (unsigned j = 0; j < i; j++)
            if (strcmp(p->pjl[j].name, o->name) == 0)
                return "option en double";
        for (unsigned c = 0; c < o->nchoices; c++) {
            if (!token_ok(o->choices[c]))
                return "choix hors des caractères permis";
            m12w_buf b;
            m12w_buf_init(&b, 4096);
            const m12w_err e = m12w_pjl_expand(o->tmpl, o->choices[c], &b);
            /* E_NOMEM : le plafond du tampon (une suite de %s). E_PPD : un gabarit que pjl_expand refuse, c'est son rôle. */
            if (e != M12W_OK && e != M12W_E_PPD && e != M12W_E_NOMEM) {
                m12w_buf_free(&b);
                return "pjl_expand : code de retour inattendu";
            }
            const int clean = e != M12W_OK || only_crlf_controls(b.data, b.len);
            m12w_buf_free(&b);
            if (!clean)
                return "le gabarit développé contient un contrôle hors CR LF";
        }
    }
    return NULL;
}

static void fail(uint64_t idx, uint64_t seed, const uint8_t *buf, size_t len, const char *why)
{
    fprintf(fz_err, "fuzz_ppd: cas %llu : %s\n", (unsigned long long)idx, why);
    fz_dump("ppd", idx, seed, "ppd", buf, len);
    exit(1);
}

static void via_file(uint64_t idx, uint64_t seed, const uint8_t *buf, size_t len, m12w_err want, const m12w_ppd *mem)
{
    char path[] = "fuzz-ppd-XXXXXX";
    const int fd = mkstemp(path);
    if (fd < 0)
        fail(idx, seed, buf, len, "mkstemp");
    for (size_t off = 0; off < len;) {
        const ssize_t w = write(fd, buf + off, len - off);
        if (w <= 0)
            fail(idx, seed, buf, len, "écriture du fichier de test");
        off += (size_t)w;
    }
    close(fd);
    m12w_ppd viafile;
    const m12w_err got = m12w_ppd_load(path, &viafile);
    unlink(path);
    if (got != want)
        fail(idx, seed, buf, len, "m12w_ppd_load et m12w_ppd_parse ne rendent pas le même code");
    if (got == M12W_OK && memcmp(&viafile, mem, sizeof viafile) != 0)
        fail(idx, seed, buf, len, "m12w_ppd_load et m12w_ppd_parse ne rendent pas le même PPD");
}

static void one(const uint8_t *buf, size_t len, uint64_t idx, uint64_t seed, int check_file)
{
    m12w_ppd a, b;
    const m12w_err e = m12w_ppd_parse((const char *)buf, len, &a);
    if (e != M12W_OK && e != M12W_E_PPD && e != M12W_E_RANGE)
        fail(idx, seed, buf, len, "code de retour inattendu de m12w_ppd_parse");
    if (m12w_ppd_parse((const char *)buf, len, &b) != e || (e == M12W_OK && memcmp(&a, &b, sizeof a) != 0))
        fail(idx, seed, buf, len, "deux lectures du même texte diffèrent");
    if (e == M12W_OK) {
        const char *why = check_ppd(&a);
        if (why != NULL)
            fail(idx, seed, buf, len, why);
        n_ok++;
    } else if (e == M12W_E_PPD) {
        n_ppd++;
    } else {
        n_range++;
    }
    if (check_file)
        via_file(idx, seed, buf, len, e, &a);
}

/* Les trois limites de taille, exactes : fichier de 1 Mio accepté, d'un octet de plus refusé, ligne de plus de 4096 octets. */
static void boundaries(void)
{
    uint8_t *big = malloc(CAP);
    if (big == NULL)
        exit(2);
    const size_t base = sizeof HP - 1u;
    memcpy(big, HP, base);
    for (size_t i = base; i < CAP; i++)
        big[i] = (i % 64u == 63u) ? '\n' : 'c'; /* lignes de commentaire sans « * » : ignorées */
    m12w_ppd p;
    if (m12w_ppd_parse((const char *)big, M12W_PPD_MAX_BYTES, &p) != M12W_OK || p.npjl != 2)
        fail(0, 0, big, M12W_PPD_MAX_BYTES, "un PPD d'exactement 1 Mio devait être accepté");
    if (m12w_ppd_parse((const char *)big, (size_t)M12W_PPD_MAX_BYTES + 1u, &p) != M12W_E_RANGE)
        fail(0, 0, big, (size_t)M12W_PPD_MAX_BYTES + 1u, "un PPD d'un octet de plus devait être refusé (E_RANGE)");
    /* une ligne de 10 000 octets au milieu : lue, tronquée, sans écraser la mémoire voisine */
    size_t len = base;
    memcpy(big, HP, base);
    memset(big + len, 'x', 10000);
    len += 10000;
    big[len++] = '\n';
    if (m12w_ppd_parse((const char *)big, len, &p) != M12W_OK)
        fail(0, 0, big, len, "une très longue ligne ignorable devait être acceptée");
    free(big);
}

/* Un PPD AUX plafonds : 8 options (le maximum) de 15 choix (un de moins que le maximum), pour que les mutations passent
 * de part et d'autre de chaque limite au lieu de ne jamais l'approcher. */
static size_t make_limits(char *out, size_t cap)
{
    size_t n = 0;
    for (unsigned o = 0; o < M12W_PPD_MAX_PJL; o++)
        n += (size_t)snprintf(out + n, cap - n, "*cupsPJL opt%u: \"@PJL SET O%u = %%s%%n\"\n", o, o);
    for (unsigned o = 0; o < M12W_PPD_MAX_PJL; o++) {
        n += (size_t)snprintf(out + n, cap - n, "*Defaultopt%u: c0\n", o);
        for (unsigned c = 0; c + 1u < M12W_PPD_MAX_CHOICES; c++)
            n += (size_t)snprintf(out + n, cap - n, "*opt%u c%u/Choix %u: \"\"\n", o, c, c);
    }
    return n;
}

int main(int argc, char **argv)
{
    const fz_args a = fz_parse_args(argc, argv);
    fz_quiet();
    boundaries();
    char limits[8192];
    if (make_limits(limits, sizeof limits) >= sizeof limits)
        return 2;
    const char *const seeds[] = {HP, RICH, limits};
    uint8_t *buf = malloc(CAP);
    if (buf == NULL)
        return 2;
    for (uint64_t k = 0; k < a.cases; k++) {
        const uint64_t idx = a.first + k;
        fz_rng r;
        fz_seed_case(&r, a.seed, idx);
        const char *src = seeds[fz_below(&r, 3)];
        size_t len = strlen(src);
        memcpy(buf, src, len);
        /* une fois sur dix, le texte intact : le harnais doit voir des PPD acceptés, sinon il ne teste que des refus */
        if (!fz_chance(&r, 10))
            fz_mutate(&r, buf, &len, CAP, DICT, sizeof DICT / sizeof DICT[0]);
        one(buf, len, idx, a.seed, idx % 997u == 0);
    }
    free(buf);
    printf("fuzz_ppd : %llu cas (graine %llu, du cas %llu) : %llu acceptés, %llu refusés (PPD), %llu refusés (plafond), 0 faute\n",
           (unsigned long long)a.cases, (unsigned long long)a.seed, (unsigned long long)a.first, n_ok, n_ppd, n_range);
    /* un harnais qui n'accepte presque jamais ne teste que le refus : seuil d'au moins 2 % de PPD acceptés */
    if (a.cases >= 1000 && n_ok * 50u < a.cases) {
        fprintf(fz_err, "fuzz_ppd: trop peu de PPD acceptés (%llu sur %llu) : le harnais ne couvre plus le chemin nominal\n", n_ok,
                (unsigned long long)a.cases);
        return 1;
    }
    return 0;
}
