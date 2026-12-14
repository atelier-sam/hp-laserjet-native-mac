/* Aide du différentiel pour `ppd` : m12w_ppd_parse / m12w_ppd_load / m12w_ppd_find_choice du vrai C (src/ppdmin.c).
 *
 * Entrée : u32 op, puis
 *   0 PARSE : champ texte (octets quelconques, NUL compris : le C prend une longueur), u32 nq, nq x (u32 option, champ valeur)
 *   1 LOAD  : champ chemin (relatif au dossier courant : xtask se place à la racine du dépôt ; jamais de NUL)
 * Sortie : u32 code (m12w_err) ; si le code est M12W_OK : u32 npjl, puis par option champ nom, champ gabarit, champ défaut,
 * u32 nchoix, nchoix x champ choix ; puis, pour l'op 0 seulement et SEULEMENT si npjl > 0, une réponse par requête :
 * u32 trouvé (0/1), champ (le choix rendu, vide sinon) — l'option visée est `option % npjl`. Sur un refus, le contenu partiel
 * de la structure n'est pas lu : main.c abandonne le travail, personne ne le voit.
 *
 * Les cas 0..NHAND-1 sont écrits à la main : les cas de tests/unit/test_ppdmin.c, la grille des plafonds (de part et d'autre de
 * chacun), les fins de ligne, les NUL, les lignes de 4094 à 4097 octets, un fichier de 1 Mio et de 1 Mio + 1. Puis les chemins
 * réels (op 1). Ensuite : un PPD tiré au hasard par structure (options, défauts, choix, bruit, fins de ligne) puis muté. */
#include <stdarg.h>

#include "diff.h"
#include "hp_ppd.h"
#include "ppdmin.h"

static void put_ppd(dbuf *out, m12w_err e, const m12w_ppd *p)
{
    dbuf_u32(out, (uint32_t)e);
    if (e != M12W_OK)
        return;
    dbuf_u32(out, p->npjl);
    for (unsigned i = 0; i < p->npjl; i++) {
        const m12w_ppd_pjl *o = &p->pjl[i];
        dbuf_str(out, o->name);
        dbuf_str(out, o->tmpl);
        dbuf_str(out, o->deflt);
        dbuf_u32(out, o->nchoices);
        for (unsigned c = 0; c < o->nchoices; c++)
            dbuf_str(out, o->choices[c]);
    }
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t op = dcur_u32(&c);
    m12w_ppd *ppd = calloc(1, sizeof *ppd);
    if (ppd == NULL)
        diff_die("mémoire insuffisante");
    if (op == 0) {
        size_t tl;
        const uint8_t *t = dcur_champ(&c, &tl);
        const uint32_t nq = dcur_u32(&c);
        const m12w_err e = m12w_ppd_parse((const char *)t, tl, ppd);
        put_ppd(out, e, ppd);
        for (uint32_t k = 0; k < nq; k++) {
            const uint32_t which = dcur_u32(&c);
            size_t vl;
            const uint8_t *v = dcur_champ(&c, &vl);
            if (e == M12W_OK && ppd->npjl > 0) {
                char *val = diff_cstr(v, vl);
                const char *r = m12w_ppd_find_choice(&ppd->pjl[which % ppd->npjl], val);
                dbuf_u32(out, r != NULL ? 1u : 0u);
                dbuf_str(out, r != NULL ? r : "");
                free(val);
            }
        }
        dcur_fin(&c);
    } else if (op == 1) {
        size_t pl;
        const uint8_t *pa = dcur_champ(&c, &pl);
        dcur_fin(&c);
        if (memchr(pa, 0, pl) != NULL)
            diff_die("chemin avec un NUL : hors du domaine du C");
        char *path = diff_cstr(pa, pl);
        put_ppd(out, m12w_ppd_load(path, ppd), ppd);
        free(path);
    } else {
        diff_die("op de ppd inconnue");
    }
    free(ppd);
}

/* ---- construction de textes ---- */

static void lit(dbuf *t, const char *s)
{
    dbuf_put(t, s, strlen(s));
}

__attribute__((format(printf, 2, 3))) static void fmt(dbuf *t, const char *f, ...)
{
    char tmp[1024];
    va_list ap;
    va_start(ap, f);
    const int k = vsnprintf(tmp, sizeof tmp, f, ap);
    va_end(ap);
    if (k < 0 || (size_t)k >= sizeof tmp)
        diff_die("fmt : ligne trop longue pour le tampon");
    dbuf_put(t, tmp, (size_t)k);
}

/* Un littéral AVEC ses NUL : sizeof compte tout, strlen s'arrêterait au premier. */
#define PUTLIT(t, s) dbuf_put((t), (s), sizeof(s) - 1u)

static void rep(dbuf *t, char ch, size_t n)
{
    for (size_t i = 0; i < n; i++)
        dbuf_put(t, &ch, 1);
}

/* Le PPD « minimal valide » d'une option a (défaut 1, choix 1 et 2), pour y greffer une variante. */
#define A_BASE "*cupsPJL a: \"x%s\"\n*Defaulta: 1\n*a 1/1: \"\"\n*a 2/2: \"\"\n"

static void convert_eol(dbuf *t, const char *src, const char *eol)
{
    for (const char *s = src; *s != '\0'; s++) {
        if (*s == '\n')
            lit(t, eol);
        else
            dbuf_put(t, s, 1);
    }
}

#define NAME47 "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTU"
#define NAME48 "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUV"

/* Un PPD d'une option `name` de gabarit `tmpl_len` octets 'g'. */
static void with_template(dbuf *t, size_t tmpl_len)
{
    lit(t, "*cupsPJL a: \"");
    rep(t, 'g', tmpl_len);
    lit(t, "\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
}

#define NHAND 100u

/* Remplit `t` avec le texte du cas à la main `k` ; rend 0 pour une op PARSE, 1 si `t` est un chemin (op LOAD). */
static int hand(uint32_t k, dbuf *t)
{
    switch (k) {
    case 0:
        lit(t, HP);
        break;
    case 1:
        lit(t, "*PPD-Adobe: \"4.3\"\r\n*cupsPJL pjlA: \"@PJL SET A = %s%n\"\r\n*cupsPJL\tpjlB: \"@PJL SET B = %?On:1;%?Off:0;%n\"\r\n"
               "*cupsPJL pjlC: \"%?x:y;%?z:w;\"\r\n*DefaultpjlA: a1\r\n*pjlA a1/Un: \"\"\r\n*pjlA a2/Deux: \"\"\r\n*pjlA a3: \"\"\r\n"
               "*DefaultpjlB: Off\r\n*pjlB On/Oui: \"\"\r\n*pjlB Off/Non: \"\"\r\n*DefaultpjlC: x\r\n*pjlC x/X: \"\"\r\n"
               "*pjlC z/Z: \"\"\r\n");
        break;
    case 2:
        break;
    case 3:
        lit(t, "*PPD-Adobe: \"4.3\"\n*DefaultPageSize: A4\n");
        break;
    case 4:
        convert_eol(t, HP, "\r\n");
        break;
    case 5:
        convert_eol(t, HP, "\r");
        break;
    case 6: /* défauts et choix AVANT le gabarit */
        lit(t, "*DefaultpjlDensity: 2\n*pjlDensity 1/1: \"\"\n*pjlDensity 2/2: \"\"\n*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n");
        break;
    case 7: /* un nom plus long qui commence pareil */
        lit(t, "*cupsPJL pjl: \"x%s\"\n*Defaultpjl: a\n*pjl a/a: \"\"\n*pjlDensity 9/9: \"\"\n");
        break;
    case 8: /* ligne démesurée, ignorée */
        lit(t, "*Junk: ");
        rep(t, 'x', 99999);
        lit(t, "\n");
        lit(t, HP);
        break;
    case 9:
    case 10:
    case 11:
    case 12: /* ligne de bourrage de 4094, 4095, 4096, 4097 octets avant le PPD */
        rep(t, 'x', 4094u + (k - 9u));
        lit(t, "\n");
        lit(t, HP);
        break;
    case 13:
    case 14:
    case 15:
    case 16: { /* le gabarit tient dans une ligne de 4094..4097 octets : espaces après le guillemet fermant */
        lit(t, "*cupsPJL a: \"x%s\"");
        rep(t, ' ', 4094u + (k - 13u) - strlen("*cupsPJL a: \"x%s\""));
        lit(t, "\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    }
    case 17:
    case 18:
    case 19: /* le défaut « 1 » tombe sur l'octet 4094, 4095 ou 4096 de sa ligne : coupé ou gardé */
        lit(t, "*cupsPJL a: \"x%s\"\n*a 1/1: \"\"\n*Defaulta:");
        rep(t, ' ', 4083u + (k - 17u));
        lit(t, "1\n");
        break;
    case 20:
        lit(t, "*cupsPJL " NAME47 ": \"x\"\n*Default" NAME47 ": 1\n*" NAME47 " 1/1: \"\"\n");
        break;
    case 21:
        lit(t, "*cupsPJL " NAME48 ": \"x\"\n*Default" NAME48 ": 1\n*" NAME48 " 1/1: \"\"\n");
        break;
    case 22:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: " NAME47 "\n*a " NAME47 "/x: \"\"\n");
        break;
    case 23:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a 1/x: \"\"\n*a " NAME48 "/x: \"\"\n");
        break;
    case 24:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: " NAME47 "\n*a 1/x: \"\"\n");
        break;
    case 25:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: " NAME48 "\n*a " NAME47 "/x: \"\"\n");
        break;
    case 26:
    case 27:
    case 28:
    case 29: /* gabarit de 254, 255, 256, 257 octets */
        with_template(t, 254u + (k - 26u));
        break;
    case 30:
    case 31: { /* 8 options valides, puis 9 */
        const unsigned count = k == 30 ? 8u : 9u;
        for (unsigned i = 0; i < count; i++)
            fmt(t, "*cupsPJL o%u: \"x\"\n", i);
        for (unsigned i = 0; i < count; i++)
            fmt(t, "*Defaulto%u: a\n*o%u a/a: \"\"\n", i, i);
        break;
    }
    case 32:
    case 33:
    case 34: { /* 16 choix, 17 choix, 17e choix invalide */
        lit(t, "*cupsPJL a: \"%s\"\n*Defaulta: c0\n");
        const unsigned count = k == 32 ? 16u : 17u;
        for (unsigned i = 0; i < count; i++) {
            if (k == 34 && i == 16)
                lit(t, "*a c%x/c: \"\"\n");
            else
                fmt(t, "*a c%u/c: \"\"\n", i);
        }
        break;
    }
    case 35:
        lit(t, "*cupsPJL a: \"x\"\n*cupsPJL a: \"y\"\n");
        break;
    case 36:
        lit(t, "*cupsPJL a: \"%s\"\n*a 1/1: \"\"\n");
        break;
    case 37:
        lit(t, "*cupsPJL a: \"%s\"\n*Defaulta: 9\n*a 1/1: \"\"\n");
        break;
    case 38:
        lit(t, "*cupsPJL a: \"%s\"\n*Defaulta: 1\n");
        break;
    case 39:
        lit(t, "*cupsPJL a\"b: \"x\"\n");
        break;
    case 40:
        lit(t, "*cupsPJL a: x\n");
        break;
    case 41:
        lit(t, "*cupsPJL : \"x\"\n");
        break;
    case 42:
        lit(t, "*cupsPJL a: \"%s\"\n*Defaulta: 1\n*a 1%x/1: \"\"\n");
        break;
    case 43:
        lit(t, "*cupsPJL a");
        break;
    case 44:
        lit(t, "*cupsPJL a:\n");
        break;
    case 45:
        lit(t, "*cupsPJL a: \"\n");
        break;
    case 46:
        lit(t, "*cupsPJL a: \"\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 47:
        lit(t, "*cupsPJL a : \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 48:
        lit(t, "*cupsPJL a\t:\t\"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 49:
        lit(t, "*cupsPJL a/b: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 50:
        lit(t, "*cupsPJL\ta: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 51:
        lit(t, "*cupsPJL a: \"x\"y\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 52:
        lit(t, "*cupsPJL a: \"x\" junk\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 53:
        lit(t, "*cupsPJL a: \"x\\\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 54:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta:1\n*a 1/1: \"\"\n");
        break;
    case 55:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta:\t1\n*a 1/1: \"\"\n");
        break;
    case 56:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1/x\n*a 1/1: \"\"\n");
        break;
    case 57:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1 x\n*a 1/1: \"\"\n");
        break;
    case 58: /* défaut d'une autre casse que le choix : accepté, orthographe du défaut gardée */
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: ABC\n*a abc/1: \"\"\n");
        break;
    case 59:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta:\n*a 1/1: \"\"\n");
        break;
    case 60:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: \"1\"\n*a 1/1: \"\"\n");
        break;
    case 61:
        lit(t, "*cupsPJL a: \"x\"\n*Default a: 1\n*a 1/1: \"\"\n");
        break;
    case 62: /* deux défauts : le dernier gagne */
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*Defaulta: 2\n*a 1/1: \"\"\n*a 2/2: \"\"\n");
        break;
    case 63: /* un défaut valide puis un invalide : refus */
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*Defaulta: %\n*a 1/1: \"\"\n");
        break;
    case 64:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a\t1/x: \"\"\n");
        break;
    case 65:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a  1\n");
        break;
    case 66:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n*a \n");
        break;
    case 67:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n*a");
        break;
    case 68: /* deux options dont l'une est le préfixe de l'autre */
        lit(t, "*cupsPJL a: \"x\"\n*cupsPJL ab: \"y\"\n*Defaulta: 1\n*Defaultab: 2\n*a 1/1: \"\"\n*ab 2/2: \"\"\n*ab 3/3: \"\"\n");
        break;
    case 69: /* NUL avant l'étoile : la ligne devient « <espace>*cupsPJL … », qui n'est plus un gabarit */
        PUTLIT(t, "\0*cupsPJL a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 70: /* NUL au milieu du mot-clé */
        PUTLIT(t, "*cupsPJ\0L a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 71: /* NUL dans le nom : devient une espace, le nom s'arrête là */
        PUTLIT(t, "*cupsPJL a\0b: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        break;
    case 72: /* NUL dans la valeur du défaut */
        PUTLIT(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\0z\n*a 1/1: \"\"\n");
        break;
    case 73: /* NUL terminal */
        lit(t, A_BASE);
        dbuf_put(t, "\0", 1);
        break;
    case 74: /* NUL seul */
        dbuf_put(t, "\0", 1);
        break;
    case 75:
        lit(t, "*cupsPJL a: \"x\"\n\r*Defaulta: 1\r\r\n*a 1/1: \"\"\n\n\r\r");
        break;
    case 76: /* pas de fin de ligne finale */
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"");
        break;
    case 77: /* un fichier de 1 Mio exactement : accepté */
        lit(t, HP);
        rep(t, '\n', (size_t)M12W_PPD_MAX_BYTES - strlen(HP));
        break;
    case 78: /* 1 Mio + 1 : refusé */
        lit(t, HP);
        rep(t, '\n', (size_t)M12W_PPD_MAX_BYTES + 1u - strlen(HP));
        break;
    case 79: /* 1 Mio exactement, la dernière ligne sans fin : une seule ligne énorme */
        lit(t, HP);
        rep(t, ' ', (size_t)M12W_PPD_MAX_BYTES - strlen(HP));
        break;
    case 80: /* choix en double */
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n*a 1/1: \"\"\n");
        break;
    case 81: /* octets hauts */
        lit(t, "*cupsPJL \xC3\xA9: \"x\"\n");
        break;
    case 82: /* deux options dont les noms ne diffèrent que par la casse : deux options distinctes */
        lit(t, "*cupsPJL pjlA: \"x\"\n*cupsPJL pjla: \"y\"\n*DefaultpjlA: True\n*Defaultpjla: x\n*pjlA true/1: \"\"\n*pjla X/1: \"\"\n");
        break;
    case 83:
        rep(t, '\xFF', 3000);
        break;
    case 84:
        lit(t, "*\n**\n*cupsPJL\n*cupsPJL \n*cupsPJLx a: \"x\"\n*cupsPJL\t\n");
        break;
    case 85: /* un gabarit puis un défaut sans choix */
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a /1: \"\"\n");
        break;
    case 86:
        lit(t, "*cupsPJL a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n*cupsPJL b: \"y\"\n");
        break;
    case 87: /* 8 options mais la neuvième est un doublon : le doublon est refusé avant le plafond */
        for (unsigned i = 0; i < 8; i++)
            fmt(t, "*cupsPJL o%u: \"x\"\n", i);
        lit(t, "*cupsPJL o3: \"x\"\n");
        break;
    case 88: /* neuf options dont la neuvième a un nom invalide : le nom est refusé avant le plafond */
        for (unsigned i = 0; i < 8; i++)
            fmt(t, "*cupsPJL o%u: \"x\"\n", i);
        lit(t, "*cupsPJL o\"9: \"x\"\n");
        break;
    case 89: /* gabarit de 256 octets sur une neuvième option */
        for (unsigned i = 0; i < 8; i++)
            fmt(t, "*cupsPJL o%u: \"x\"\n", i);
        lit(t, "*cupsPJL o9: \"");
        rep(t, 'g', 300);
        lit(t, "\"\n");
        break;
    /* les chemins réels (op LOAD) */
    case 90:
        lit(t, "packaging/m12w-natif.ppd");
        return 1;
    case 91:
        lit(t, "tests/fixtures/m12w-min.ppd");
        return 1;
    case 92:
        lit(t, "/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd");
        return 1;
    case 93:
        lit(t, "/etc/cups/ppd/HP_LaserJet_Pro_M12w_natif.ppd");
        return 1;
    case 94: /* chemin vide */
        return 1;
    case 95:
        lit(t, "/");
        return 1;
    case 96:
        lit(t, "/nonexistent/x.ppd");
        return 1;
    case 97:
        lit(t, "/dev/null");
        return 1;
    case 98:
        lit(t, "/dev/zero");
        return 1;
    case 99:
        lit(t, "tests/unit/hp_ppd.h");
        return 1;
    default:
        diff_die("cas à la main inconnu");
    }
    return 0;
}

static const char *const QVAL[] = {"true", "TRUE", "True", "False", "1", "6", "", "3", "abc", "ABC", "x", "On", "1 ", " 1", "2"};
#define NQVAL (sizeof QVAL / sizeof QVAL[0])

static void queries(dbuf *in, uint32_t nq, fz_rng *r)
{
    dbuf_u32(in, nq);
    for (uint32_t k = 0; k < nq; k++) {
        dbuf_u32(in, fz_chance(r, 80) ? fz_below(r, 10) : fz_interesting(r));
        dbuf_str(in, QVAL[fz_below(r, (uint32_t)NQVAL)]);
    }
}

/* ---- le tirage : un PPD structuré au hasard, puis muté ---- */

static const char *const ONAMES[] = {"pjlDensity", "pjlJamRecovery", "a", "b", "ab", "pjlA", "pjla", "opt.1", "x_y", "A", "a+b",
                                     "a-b", "o1", "o2"};
static const char *const CHOICES[] = {"1", "2", "3", "4", "5", "On", "Off", "True", "False", "true", "x", "y", "a1", "A1", "z-1", "0"};
static const char *const TEMPLATES[] = {"@PJL SET DENSITY = %s%n", "x%s", "%s", "", "@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n",
                                         "a\"b", "%%", "%n", "%?x:y;", "\xC3\xA9%s", "  %s  "};
static const char *const SEPS[] = {" ", "\t", "  ", " \t "};
static const char *const JUNK[] = {"*PPD-Adobe: \"4.3\"", "*% commentaire", "*OpenUI *a/Text: PickOne", "*CloseUI: *a",
                                   "*OrderDependency: 10 AnySetup *a", "*DefaultPageSize: A4", "*Foo: \"\"", "", "  ", "*",
                                   "*Default", "*cupsPJL", "*cupsPJLx", "*Defaulta", "\xC3\xA9", "*a", "*a:"};
static const char *const DICT[] = {"*cupsPJL ", "*cupsPJL\t", "*Default", "*OpenUI *", "*CloseUI: *", "pjlDensity", "pjlJamRecovery",
                                   "%s", "%n", "%?", "%%", "%x", "%", ":", ";", "\"", "\"\"", "/", "\r\n", "\n", "\r", "\t", " ",
                                   "On:1;", "Off:0;", " 1/1: \"\"", "\033", "@PJL ", "\xC3\xA9", "\xFF", "a", "b", "1"};

typedef struct {
    uint8_t *buf;
    size_t cap;
    size_t len;
} arena_t;

static void a_put(arena_t *a, const void *s, size_t n)
{
    if (n > a->cap - a->len)
        n = a->cap - a->len;
    memcpy(a->buf + a->len, s, n);
    a->len += n;
}

static void a_str(arena_t *a, const char *s)
{
    a_put(a, s, strlen(s));
}

static void a_eol(arena_t *a, fz_rng *r, uint32_t style)
{
    static const char *const E[] = {"\n", "\r\n", "\r"};
    a_str(a, style < 3 ? E[style] : E[fz_below(r, 3)]);
}

/* Le nom d'une option : surtout du jeu, parfois à la limite des 47 octets, parfois invalide. */
static void pick_name(fz_rng *r, char *out, size_t cap)
{
    const uint32_t d = fz_below(r, 100);
    if (d < 80) {
        snprintf(out, cap, "%s", ONAMES[fz_below(r, (uint32_t)(sizeof ONAMES / sizeof ONAMES[0]))]);
    } else if (d < 90) {
        const size_t n = 45u + fz_below(r, 5);
        for (size_t i = 0; i < n && i + 1 < cap; i++)
            out[i] = (char)('a' + (char)fz_below(r, 26)), out[i + 1] = '\0';
    } else {
        static const char *const BAD[] = {"a\"b", "\xC3\xA9", "a%", "a;", "a b", "", "a/b", "a:b", "*", "a\tb"};
        snprintf(out, cap, "%s", BAD[fz_below(r, (uint32_t)(sizeof BAD / sizeof BAD[0]))]);
    }
}

static void gen_structured(fz_rng *r, arena_t *a)
{
    char names[10][64];
    unsigned nopt = fz_chance(r, 8) ? 0u : 1u + fz_below(r, fz_chance(r, 12) ? 12u : 4u);
    if (nopt > 10u)
        nopt = 10u;
    const uint32_t style = fz_below(r, 100) < 70 ? 0u : (fz_below(r, 100) < 60 ? 1u : (fz_below(r, 100) < 50 ? 2u : 3u));
    if (fz_chance(r, 50))
        a_str(a, JUNK[0]), a_eol(a, r, style);
    for (unsigned i = 0; i < nopt; i++) {
        pick_name(r, names[i], sizeof names[i]);
        if (fz_chance(r, 15) && i > 0)
            snprintf(names[i], sizeof names[i], "%s", names[fz_below(r, i)]); /* un doublon */
    }
    const int defaults_first = fz_chance(r, 15);
    /* passe « gabarits » */
    for (unsigned i = 0; i < nopt; i++) {
        if (fz_chance(r, 10))
            a_str(a, JUNK[fz_below(r, (uint32_t)(sizeof JUNK / sizeof JUNK[0]))]), a_eol(a, r, style);
        if (defaults_first && i > 0)
            continue;
        a_str(a, "*cupsPJL");
        a_str(a, SEPS[fz_below(r, 4)]);
        a_str(a, names[i]);
        a_str(a, fz_chance(r, 90) ? "" : SEPS[fz_below(r, 4)]);
        if (fz_chance(r, 96))
            a_str(a, ":");
        a_str(a, fz_chance(r, 70) ? " " : SEPS[fz_below(r, 4)]);
        a_str(a, "\"");
        if (fz_chance(r, 8)) {
            const size_t n = 240u + fz_below(r, 30);
            for (size_t j = 0; j < n; j++)
                a_put(a, "g", 1);
        } else {
            a_str(a, TEMPLATES[fz_below(r, (uint32_t)(sizeof TEMPLATES / sizeof TEMPLATES[0]))]);
        }
        if (fz_chance(r, 96))
            a_str(a, "\"");
        if (fz_chance(r, 5))
            a_str(a, " trailing");
        a_eol(a, r, style);
    }
    if (defaults_first)
        for (unsigned i = 1; i < nopt; i++) {
            a_str(a, "*cupsPJL ");
            a_str(a, names[i]);
            a_str(a, ": \"x%s\"");
            a_eol(a, r, style);
        }
    /* passe « options » : défaut et choix, dans un ordre quelconque */
    for (unsigned i = 0; i < nopt; i++) {
        const char *chosen[20];
        unsigned nch = fz_chance(r, 6) ? 0u : (fz_chance(r, 8) ? 15u + fz_below(r, 4) : 1u + fz_below(r, 5));
        if (nch > 20u)
            nch = 20u;
        for (unsigned c = 0; c < nch; c++)
            chosen[c] = CHOICES[fz_below(r, (uint32_t)(sizeof CHOICES / sizeof CHOICES[0]))];
        const int def_before = fz_chance(r, 70);
        char defline[160];
        const uint32_t dd = fz_below(r, 100);
        const char *dv = dd < 70 && nch > 0 ? chosen[fz_below(r, nch)] : (dd < 85 ? "9" : (dd < 92 ? "" : "bad%"));
        snprintf(defline, sizeof defline, "*Default%s:%s%s", names[i], fz_chance(r, 90) ? " " : "", dv);
        if (def_before && fz_chance(r, 94))
            a_str(a, defline), a_eol(a, r, style);
        for (unsigned c = 0; c < nch; c++) {
            if (fz_chance(r, 10))
                a_str(a, JUNK[fz_below(r, (uint32_t)(sizeof JUNK / sizeof JUNK[0]))]), a_eol(a, r, style);
            a_str(a, "*");
            a_str(a, names[i]);
            a_str(a, SEPS[fz_below(r, 4)]);
            a_str(a, chosen[c]);
            if (fz_chance(r, 70))
                a_str(a, "/Texte");
            a_str(a, fz_chance(r, 85) ? ": \"\"" : "");
            a_eol(a, r, style);
        }
        if (!def_before && fz_chance(r, 94))
            a_str(a, defline), a_eol(a, r, style);
    }
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    if (idx < NHAND) {
        dbuf t = {0};
        const int is_path = hand((uint32_t)idx, &t);
        fz_rng r;
        fz_seed_case(&r, seed, idx);
        if (is_path) {
            dbuf_u32(in, 1);
            dbuf_champ(in, t.p, t.len);
        } else {
            dbuf_u32(in, 0);
            dbuf_champ(in, t.p, t.len);
            queries(in, 3, &r);
        }
        free(t.p);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    enum { CAPA = 12288 };
    static uint8_t store[CAPA];
    arena_t a = {store, CAPA - 512u, 0};
    const uint32_t d = fz_below(&r, 100);
    if (d < 8) { /* les PPD connus, mutés */
        a_str(&a, fz_chance(&r, 50) ? HP : "*cupsPJL a: \"x%s\"\n*Defaulta: 1\n*a 1/1: \"\"\n*a 2/2: \"\"\n");
    } else if (d < 12) { /* des lignes de 4090 à 4100 octets avant et dans le PPD */
        const size_t n = 4090u + fz_below(&r, 11);
        for (size_t i = 0; i < n; i++)
            a_put(&a, "x", 1);
        a_str(&a, "\n");
        a_str(&a, HP);
    } else if (d < 14) { /* du bruit pur */
        const size_t n = fz_below(&r, 300);
        for (size_t i = 0; i < n; i++) {
            const uint8_t b = (uint8_t)fz_next(&r);
            a_put(&a, &b, 1);
        }
    } else {
        gen_structured(&r, &a);
    }
    size_t len = a.len;
    if (fz_chance(&r, 55))
        fz_mutate(&r, store, &len, CAPA, DICT, sizeof DICT / sizeof DICT[0]);
    dbuf_u32(in, 0);
    dbuf_champ(in, store, len);
    queries(in, fz_below(&r, 5), &r);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"ppd", oracle, cas};
    return diff_main(argc, argv, &m);
}
