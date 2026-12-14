/* Fuzz des options et du titre (job.c + pjl.c) : ce que cupsd passe en argv[3] (titre, choisi par l'utilisateur du Mac,
 * donc hostile en puissance) et argv[5] (options, analysées par cupsParseOptions de libcups). Exigé de n'importe quelle
 * entrée :
 *   - aucune faute mémoire ; deux appels identiques rendent les mêmes octets ;
 *   - titre assaini : au plus 255 octets, aucun contrôle ; UTF-8 valide en entrée = UTF-8 valide en sortie, même coupé ;
 *   - le PRÉAMBULE PJL complet garde sa forme : un seul ESC (le UEL de tête), CR et LF toujours en paire, une ligne
 *     « @PJL JOB NAME= » qui est exactement le titre assaini : ni retour à la ligne ni commande PJL injectés par le titre ;
 *   - avec le PPD de la M12w : une seule combinaison de lignes de réglage parmi les 10 possibles, jamais autre chose. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "buf.h"
#include "fuzz.h"
#include "hp_ppd.h"
#include "job.h"
#include "pjl.h"
#include "ppdmin.h"

#define OPT_CAP 600u
#define TITLE_CAP 700u
#define POOL 48u

static const char *const OPT_DICT[] = {
    "pjlDensity=", "pjlJamRecovery=", "EconoMode=", "EconoMode", "noEconoMode", "sides=", "two-sided-long-edge",
    "two-sided-short-edge", "one-sided", "Resolution=", "600x600dpi", "copies=", "True", "False", "true", "false", "1", "5", "0",
    "9", "=", " ", "\t", "\n", "\"", "'", "\\", "{", "}", ",", "a b", "pjlDensity=3 ", "pjlDensity=\"4\" ",
};
static const char *const TITLE_DICT[] = {
    "\r\n", "\n", "\r", "\033", "\033%-12345X", "@PJL SET DENSITY = 5", "@PJL EOJ", "@PJL ENTER LANGUAGE=ZJS", "\r\n@PJL ",
    "%s", "%n", "\xC3\xA9", "\xE2\x82\xAC", "\xF0\x9F\x98\x80", "\xC3", "\x80", "\xFF", "\x7f",
};
static const char *const PPD_DICT[] = {"*cupsPJL ", "*Default", "%s", "%n", "%?", ":", ";", "\"", "/", "\r\n", "\n", "On:1;", " 1/1: \"\""};

static const char *const FIX_LINES_DENSITY[] = {"@PJL SET DENSITY = 1", "@PJL SET DENSITY = 2", "@PJL SET DENSITY = 3",
                                                "@PJL SET DENSITY = 4", "@PJL SET DENSITY = 5"};
static const char *const FIX_LINES_JAM[] = {"@PJL SET JAMRECOVERY = OFF", "@PJL SET JAMRECOVERY = AUTO"};

static unsigned long long n_ok, n_ppd, n_nomem;

static void fail(uint64_t idx, uint64_t seed, const char *title, const char *opts, const char *why)
{
    fprintf(fz_err, "fuzz_options: cas %llu : %s\n", (unsigned long long)idx, why);
    char dump[TITLE_CAP + OPT_CAP + 32u];
    const int n = snprintf(dump, sizeof dump, "titre=%s\n--\noptions=%s\n", title != NULL ? title : "(NULL)",
                           opts != NULL ? opts : "(NULL)");
    fz_dump("options", idx, seed, "txt", dump, n > 0 ? (size_t)n : 0);
    exit(1);
}

static int valid_utf8(const char *s)
{
    const uint8_t *p = (const uint8_t *)s;
    while (*p != 0) {
        unsigned need;
        if (*p < 0x80)
            need = 0;
        else if (*p >= 0xC2 && *p <= 0xDF)
            need = 1;
        else if (*p >= 0xE0 && *p <= 0xEF)
            need = 2;
        else if (*p >= 0xF0 && *p <= 0xF4)
            need = 3;
        else
            return 0;
        p++;
        for (unsigned i = 0; i < need; i++, p++)
            if ((*p & 0xC0u) != 0x80u)
                return 0;
    }
    return 1;
}

/* Ce qui doit rester vrai du préambule, pour un PPD quelconque : voir l'en-tête du fichier. */
static const char *check_preamble(const m12w_job *job)
{
    m12w_buf b;
    m12w_buf_init(&b, 16384);
    if (m12w_pjl_preamble(&b, job->title, job->pjl.len != 0 ? (const char *)job->pjl.data : "", job->pjl.len) != M12W_OK) {
        m12w_buf_free(&b);
        return "m12w_pjl_preamble a échoué";
    }
    const char *why = NULL;
    unsigned esc = 0;
    for (size_t i = 0; i < b.len && why == NULL; i++) {
        const uint8_t c = b.data[i];
        if (c == 0x1B) {
            esc++;
            if (i != 0)
                why = "un ESC ailleurs qu'en tête du préambule";
        } else if (c == '\r') {
            if (i + 1 >= b.len || b.data[i + 1] != '\n')
                why = "un CR sans LF";
            else
                i++;
        } else if (c < 0x20 || c == 0x7f) {
            why = "un contrôle dans le préambule";
        }
    }
    if (why == NULL && esc != 1)
        why = "le préambule n'a pas exactement un ESC";
    /* La ligne du titre : la seule qui contient « JOB NAME= », égale à la ligne attendue. */
    if (why == NULL) {
        const char key[] = "@PJL JOB NAME=";
        const char *text = (const char *)b.data;
        const char *at = NULL;
        unsigned seen = 0;
        for (size_t i = 0; i + sizeof key - 1u <= b.len; i++)
            if (memcmp(text + i, key, sizeof key - 1u) == 0) {
                seen++;
                if (at == NULL)
                    at = text + i;
            }
        const size_t tl = strlen(job->title);
        if (seen != 1u || at == NULL)
            why = "la ligne JOB NAME n'apparaît pas exactement une fois";
        else {
            const char *line = at + sizeof key - 1u;
            const size_t left = (size_t)(text + b.len - line);
            if (left < tl + 2u || memcmp(line, job->title, tl) != 0 || line[tl] != '\r' || line[tl + 1u] != '\n')
                why = "la ligne JOB NAME n'est pas le titre assaini suivi de CR LF";
        }
    }
    m12w_buf_free(&b);
    return why;
}

static const char *check_title(const char *in, const char *out)
{
    const size_t n = strlen(out);
    if (n > M12W_TITLE_MAX)
        return "titre assaini au-delà de 255 octets";
    for (size_t i = 0; i < n; i++)
        if ((uint8_t)out[i] < 0x20 || (uint8_t)out[i] == 0x7f)
            return "titre assaini avec un contrôle";
    if (in != NULL && valid_utf8(in) && !valid_utf8(out))
        return "UTF-8 valide en entrée, invalide en sortie (coupe au milieu d'un caractère)";
    return NULL;
}

/* PPD de la M12w : la sortie est l'une des 10 combinaisons, ni plus ni moins. */
static const char *check_m12w_lines(const m12w_job *job)
{
    const char *text = job->pjl.len != 0 ? (const char *)job->pjl.data : "";
    for (size_t d = 0; d < 5; d++)
        for (size_t j = 0; j < 2; j++) {
            char want[128];
            const int n = snprintf(want, sizeof want, "%s\r\n%s\r\n", FIX_LINES_DENSITY[d], FIX_LINES_JAM[j]);
            if (n > 0 && (size_t)n == job->pjl.len && memcmp(text, want, (size_t)n) == 0)
                return NULL;
        }
    return "les lignes de réglage ne sont pas l'une des 10 combinaisons permises";
}

static void case_one(const m12w_ppd *ppd, int is_m12w, const char *title, const char *opts, uint64_t idx, uint64_t seed)
{
    m12w_job a, b;
    const m12w_err e = m12w_job_make(title, opts, ppd, &a);
    if (e == M12W_E_PPD) {
        n_ppd++; /* un PPD de la réserve dont un gabarit est refusé à l'expansion : légitime, pas pour celui de la M12w */
        if (is_m12w)
            fail(idx, seed, title, opts, "job_make a refusé le PPD de la M12w");
        return;
    }
    if (e == M12W_E_NOMEM) {
        n_nomem++; /* les réglages développés dépassent 4096 octets : plafond voulu */
        if (is_m12w)
            fail(idx, seed, title, opts, "NOMEM avec le PPD de la M12w");
        return;
    }
    if (e != M12W_OK)
        fail(idx, seed, title, opts, "code de retour inattendu de m12w_job_make");
    n_ok++;
    const char *why = check_title(title, a.title);
    if (why == NULL)
        why = check_preamble(&a);
    if (why == NULL && is_m12w)
        why = check_m12w_lines(&a);
    if (why == NULL && (a.econo < 0 || a.econo > 1 || a.manual_duplex < 0 || a.manual_duplex > 1))
        why = "econo ou manual_duplex hors de {0, 1}";
    if (why == NULL && (m12w_job_make(title, opts, ppd, &b) != M12W_OK || strcmp(a.title, b.title) != 0 ||
                        a.pjl.len != b.pjl.len || (a.pjl.len != 0 && memcmp(a.pjl.data, b.pjl.data, a.pjl.len) != 0) ||
                        a.econo != b.econo || a.manual_duplex != b.manual_duplex)) {
        why = "deux appels identiques rendent des résultats différents";
        m12w_job_free(&b);
    } else if (why == NULL) {
        m12w_job_free(&b);
    }
    m12w_job_free(&a);
    if (why != NULL)
        fail(idx, seed, title, opts, why);
}

/* Des PPD valides mais variés pour la réserve : on mute les graines jusqu'à ce que ppdmin en accepte. */
static unsigned build_pool(m12w_ppd *pool, uint64_t seed)
{
    static const char RICH[] =
        "*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n*cupsPJL pjlJamRecovery: \"@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n\"\n"
        "*cupsPJL pjlX: \"%?a:A;%?b:B;%s%n\"\n*DefaultpjlDensity: 3\n*pjlDensity 1/1: \"\"\n*pjlDensity 3/3: \"\"\n"
        "*DefaultpjlJamRecovery: False\n*pjlJamRecovery True/Y: \"\"\n*pjlJamRecovery False/N: \"\"\n*DefaultpjlX: a\n"
        "*pjlX a/a: \"\"\n*pjlX b/b: \"\"\n*pjlX c/c: \"\"\n";
    unsigned n = 0;
    uint8_t buf[2048];
    for (uint64_t i = 0; n < POOL && i < 20000; i++) {
        fz_rng r;
        fz_seed_case(&r, seed, 1000000000ull + i);
        const char *src = (i & 1u) ? RICH : HP;
        size_t len = strlen(src);
        memcpy(buf, src, len);
        fz_mutate(&r, buf, &len, sizeof buf, PPD_DICT, sizeof PPD_DICT / sizeof PPD_DICT[0]);
        if (m12w_ppd_parse((const char *)buf, len, &pool[n]) == M12W_OK && pool[n].npjl > 0)
            n++;
    }
    return n;
}

int main(int argc, char **argv)
{
    const fz_args a = fz_parse_args(argc, argv);
    fz_quiet();
    m12w_ppd m12w;
    if (m12w_ppd_parse(HP, sizeof HP - 1u, &m12w) != M12W_OK)
        return 2;
    m12w_ppd *pool = calloc(POOL, sizeof *pool);
    if (pool == NULL)
        return 2;
    const unsigned npool = build_pool(pool, a.seed);
    if (npool == 0)
        return 2;

    static const char *const OPT_SEEDS[] = {"", "pjlDensity=4 pjlJamRecovery=True EconoMode=true", "sides=two-sided-long-edge",
                                            "pjlDensity=9 EconoMode=false", "Resolution=600x600dpi noEconoMode"};
    char title[TITLE_CAP], opts[OPT_CAP];
    uint8_t buf[TITLE_CAP > OPT_CAP ? TITLE_CAP : OPT_CAP];
    for (uint64_t k = 0; k < a.cases; k++) {
        const uint64_t idx = a.first + k;
        fz_rng r;
        fz_seed_case(&r, a.seed, idx);

        /* options : une graine mutée */
        const char *os = OPT_SEEDS[fz_below(&r, sizeof OPT_SEEDS / sizeof OPT_SEEDS[0])];
        size_t ol = strlen(os);
        memcpy(buf, os, ol);
        if (fz_chance(&r, 85))
            fz_mutate(&r, buf, &ol, OPT_CAP - 1u, OPT_DICT, sizeof OPT_DICT / sizeof OPT_DICT[0]);
        memcpy(opts, buf, ol);
        opts[ol] = '\0'; /* un NUL au milieu coupe la chaîne : c'est ce que cupsd livre aussi */

        /* titre : court, hostile, ou long avec des caractères de plusieurs octets autour de la coupe à 255 octets */
        size_t tl = 0;
        const uint32_t kind = fz_below(&r, 4);
        if (kind == 0) {
            static const char *const T[] = {"Document", "", "report.pdf", "Mon rapport \xC3\xA9t\xC3\xA9"};
            const char *t = T[fz_below(&r, 4)];
            tl = strlen(t);
            memcpy(buf, t, tl);
        } else if (kind == 1) {
            tl = fz_below(&r, 40);
            for (size_t i = 0; i < tl; i++)
                buf[i] = (uint8_t)fz_next(&r);
        } else {
            /* 250 à 270 octets faits de caractères de 2, 3 ou 4 octets : la coupe tombe au milieu de l'un d'eux */
            static const char *const U[] = {"\xC3\xA9", "\xE2\x82\xAC", "\xF0\x9F\x98\x80", "a"};
            const size_t want = 245u + fz_below(&r, 30);
            while (tl < want) {
                const char *u = U[fz_below(&r, 4)];
                const size_t ul = strlen(u);
                if (tl + ul > TITLE_CAP - 1u)
                    break;
                memcpy(buf + tl, u, ul);
                tl += ul;
            }
        }
        if (fz_chance(&r, 60))
            fz_mutate(&r, buf, &tl, TITLE_CAP - 1u, TITLE_DICT, sizeof TITLE_DICT / sizeof TITLE_DICT[0]);
        memcpy(title, buf, tl);
        title[tl] = '\0';

        const char *t = fz_chance(&r, 2) ? NULL : title;
        const char *o = fz_chance(&r, 2) ? NULL : opts;
        if (fz_chance(&r, 70))
            case_one(&m12w, 1, t, o, idx, a.seed);
        else
            case_one(&pool[fz_below(&r, npool)], 0, t, o, idx, a.seed);
    }
    free(pool);
    printf("fuzz_options : %llu cas (graine %llu, du cas %llu) : %llu acceptés, %llu gabarits refusés, %llu au plafond, 0 faute\n",
           (unsigned long long)a.cases, (unsigned long long)a.seed, (unsigned long long)a.first, n_ok, n_ppd, n_nomem);
    if (a.cases >= 1000 && n_ok * 2u < a.cases) {
        fprintf(fz_err, "fuzz_options: trop peu de cas acceptés (%llu sur %llu)\n", n_ok, (unsigned long long)a.cases);
        return 1;
    }
    return 0;
}
