/* Aide du différentiel pour `options` : l'ORACLE est la VRAIE libcups du système (cupsParseOptions / cupsGetOption /
 * cupsFreeOptions), la même que le filtre C lie encore. Ratification D6 de docs/dev/RUST-ARCHITECTURE.md : le filtre Rust ne lie
 * plus libcups, mais c'est ici, et ici seulement, que l'on joue la bibliothèque de cupsd pour exiger l'octet près.
 *
 * Entrée : champ chaîne (les octets d'argv[5], NUL compris : le C la lit comme une chaîne, un NUL la coupe, le Rust fait de
 * même), u32 nq, nq x champ nom (les options consultées : un NUL coupe le nom).
 * Sortie : u32 n (le retour de cupsParseOptions), n x (champ nom, champ valeur) dans l'ORDRE du tableau de libcups, puis nq x
 * (u32 trouvé 0/1, champ valeur) — la réponse de cupsGetOption.
 *
 * Les valeurs d'une option ne contiennent jamais de NUL (une chaîne C) : il n'y a donc pas de cas « valeur avec NUL » à
 * représenter. L'ordre du tableau est une propriété à part entière (cupsGetOption en dépend par sa recherche dichotomique). */
#include <cups/cups.h>

#include "diff.h"

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    size_t sl;
    const uint8_t *s = dcur_champ(&c, &sl);
    const uint32_t nq = dcur_u32(&c);
    char *chaine = diff_cstr(s, sl);
    cups_option_t *opts = NULL;
    const int nopts = cupsParseOptions(chaine, 0, &opts);
    if (nopts < 0)
        diff_die("cupsParseOptions a rendu un compte négatif");
    dbuf_u32(out, (uint32_t)nopts);
    for (int i = 0; i < nopts; i++) {
        dbuf_str(out, opts[i].name);
        dbuf_str(out, opts[i].value);
    }
    for (uint32_t k = 0; k < nq; k++) {
        size_t ql;
        const uint8_t *q = dcur_champ(&c, &ql);
        char *nom = diff_cstr(q, ql);
        const char *v = cupsGetOption(nom, nopts, opts);
        dbuf_u32(out, v != NULL ? 1u : 0u);
        dbuf_str(out, v != NULL ? v : "");
        free(nom);
    }
    dcur_fin(&c);
    cupsFreeOptions(nopts, opts);
    free(chaine);
}

/* Le corpus écrit à la main : les cas de tests/unit/test_job.c, les idiomes de cupsd, puis les pièges de la grammaire. */
static const char *const HAND[] = {
    /* test_job.c */
    "", "pjlDensity=5", "pjlJamRecovery=True pjlDensity=1", "pjlJamRecovery=true", "pjlDensity=9", "pjlDensity=",
    "pjlDensity='4' foo='a b c'", "pjlDensity=3\\ \\@PJL\\ JOB\\ NAME=pirate", "EconoMode", "EconoMode=true", "EconoMode=True",
    "EconoMode=1", "EconoMode=on", "EconoMode=oui", "EconoMode=", "EconoMode=FALSEE", "econoMode=true", "EconoMode=false",
    "EconoMode=False", "EconoMode=FALSE", "noEconoMode", "nopjlJamRecovery", "sides=two-sided-long-edge", "sides=two-sided-short-edge",
    "sides=TWO-SIDED-LONG-EDGE", "sides=one-sided", "Duplex=DuplexNoTumble",
    /* ce que cupsd passe vraiment */
    "copies=1 device-uri=usb://HP/LaserJet%20Pro%20M12w?serial=XYZ finishings=3 job-uuid=urn:uuid:12345678-1234-1234-1234-123456789012 "
    "number-up=1 job-originating-host-name=localhost date-time-at-creation= date-time-at-processing= time-at-creation=1700000000 "
    "time-at-processing=1700000001 print-quality=4 cupsPrintQuality=Normal PageSize=A4 media=iso_a4_210x297mm output-order=reverse "
    "Resolution=600dpi pjlDensity=3 pjlJamRecovery=False",
    "document-format=application/pdf print-quality=5 sides=two-sided-long-edge media-source=auto",
    "landscape orientation-requested=4 fit-to-page print-scaling=fit noprint-color-optimize",
    /* collections et guillemets */
    "{a=b}", "{", "}", "{}", "{ }", "{a}", "a={b c}", "a={b {c d} e} f=g", "a=\"b\\\"c\"", "a='b", "a=\"b", "a=b'c", "a=b\"c d\"",
    "a={", "a={b", "a=}", "a={}}", "a={{}", "a='b c'd", "a=\"b c\"'d e'", "a=b,\"c d\",e", "a=\"\"", "a=''", "a='' b=\"\"",
    "{a=1 b=2}", "{a=1 b={c d}}", "{a=1} b=2", "a={b={c={d}}}", "a={b c}d e=f", "a={x\\}y} b=1",
    /* virgules et vides */
    "a=,", "a=,,", "a=b,c d", "a=b, c", "a=,b", "a=b,", "a=1,2,3 b=4", "a=\"x,y\",z",
    /* noms et signes égal */
    "=", "=a", "a =b", "a= b", "a = b", "a\t=\tb", "a==b", "a=b=c", "a=b c=d=e", "==", "a=b =c d=e", "a b=c", "a=b c",
    /* booléens et préfixe no */
    "no", "NO", "No", "nO", "noNo", "no=1", "NO=1", "nO=1", "no no", "noa", "NOa", "nOa b noB", "a b c", "A a", "nota", "no=",
    /* doublons et casse */
    "a=1 A=2", "A=1 a=2", "a=1 a=2 a=3", "a b A B", "Abc=1 aBC=2 ABC=3", "z=1 y=2 x=3 a=4 b=5", "b=1 a=2 B=3 A=4",
    /* alias de qualité */
    "cupsPrintQuality=3 print-quality=5", "print-quality=5 cupsPrintQuality=3", "PRINT-QUALITY=4", "CUPSPRINTQUALITY=2",
    "print-quality=3 PRINT-QUALITY=4", "cupsPrintQuality=3 cupsprintquality=4 print-quality=5", "print-quality cupsPrintQuality",
    "print-quality=3 a=1 cupsPrintQuality=4 b=2 print-quality=5", "noprint-quality", "nocupsPrintQuality",
    /* octets hauts, ponctuation autour de la frontière majuscule/minuscule : l'ordre du tableau */
    "\xC3\xA9=1 e=2", "\xE9=1 a=2 Z=3", "\xFF=1 a=2", "\x80=1 \x7F=2 a=3", "~=1 a=2", "[=1 a=2 _=3", "^=1 `=2 a=3 Z=4", "_=1 a=2 Z=3 A=4",
    "@=1 A=2 [=3 {=4", "0=1 9=2 a=3", ".=1 -=2 +=3", "a\xC3\xA9=1 aa=2 az=3", "aZ=1 a_=2 aa=3 a[=4 a`=5", "Z=1 a=2 _=3 [=4",
    /* échappements */
    "\\", "a=\\", "a=\\\\", "a\\=b", "a=b\\ c", "a=\\ b", "a=b\\", "a=\\'b'", "a=\\\"b\"", "a='b\\'c'", "a={b\\}c}",
    "\\a=b", "a=b\\c", "a=\\,b", "a=b\\\nc", "a=\\\\\\\\",
    /* blancs */
    "   a=1   b=2   ", "\ta=1\tb=2\t", "a=1\nb=2", "a=1\r\nb=2", "\va=1\fb=2", " \t\n\v\f\r", "a=1  ", "  a", "a  ", "a=1 \t \n b=2",
    /* valeurs étranges */
    "a=\"unterminated b=1", "a='unterminated b=1", "a={unterminated b=1", "a=b c='d e", "a=\"b\" c=\"d\" e", "a=b'", "a='", "a=\"",
    "a=xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
    "http://x/y?z=1&w=2 a=b", "a=b%20c", "a=%", "a=\xC3\xA9 \xC3\xA9=a", "a=\xFF\xFE",
};
#define NHAND (sizeof HAND / sizeof HAND[0])

/* Les noms consultés, dans le corpus : ceux que le filtre demande (job.c) et des voisins. */
static const char *const LOOKUP[] = {"pjlDensity", "pjlJamRecovery", "EconoMode", "sides", "a", "A", "b", "print-quality",
                                     "cupsPrintQuality", "PRINT-QUALITY", "econoMode", "SIDES", "pjldensity", "Resolution", "copies",
                                     "", "z", "no", "\xC3\xA9", "\xE9", "_", "~", "Z", "e"};
#define NLOOKUP (sizeof LOOKUP / sizeof LOOKUP[0])

/* ---- le tirage ---- */

static const char *const NAMES[] = {"pjlDensity", "pjlJamRecovery", "EconoMode", "sides", "Resolution", "copies", "print-quality",
                                    "cupsPrintQuality", "PageSize", "media", "Duplex", "a", "b", "foo", "job-uuid", "no", "NO",
                                    "noEconoMode", "Z", "_x", "x-y", "A", "B", "device-uri", "noa", "NOb", "nOc", "orientation-requested"};
static const char *const HOSTILE[] = {"\xC3\xA9", "\xE9", "\x80", "\xFF", "~", "[", "_", "^", "`", "@", "0", "9", ".", "-", "+",
                                      "a\xC3\xA9", "aZ", "a_", "a[", "a`", "a{", "A\xFF", "\x7F"};
static const char *const VALS[] = {"1", "3", "5", "9", "True", "False", "true", "false", "on", "off", "two-sided-long-edge",
                                   "one-sided", "600x600dpi", "A4", "", "a b", "a,b,c", "'a b'", "\"a b\"", "{x=1 y=2}",
                                   "{a {b c} d}", "a\\ b", "x'y", "\"unterminated", "'unterminated", "{unterminated", "\\", "a\\",
                                   "a\\\\b", "3,4,5", "http://x/y?z=1", "urn:uuid:1234", "\xC3\xA9", "\xFF", "=", "==", "a=b",
                                   "{a=1,b=2}", "\"a\\\"b\"", "'a\\'b'", "x\"y z\"w", ",", ",,", "a,", ",a", "\"\"", "''", "{}"};
static const char *const SEPS[] = {" ", " ", " ", "  ", "\t", "\n", "\r\n", " \t ", "\v", "\f", "\r"};
static const char *const DICT[] = {"pjlDensity=", "pjlJamRecovery=", "EconoMode=", "EconoMode", "noEconoMode", "sides=", "print-quality=",
                                   "cupsPrintQuality=", "no", "NO", "=", " ", "\t", "\n", "\"", "'", "\\", "{", "}", ",", "a b", "=true",
                                   "=false", "\xC3\xA9", "\xFF", "\x80", "\x01"};

typedef struct {
    uint8_t *buf;
    size_t cap, len;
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

static void a_case_flipped(fz_rng *r, arena_t *a, const char *s)
{
    for (; *s != '\0'; s++) {
        char ch = *s;
        if (fz_chance(r, 35)) {
            if (ch >= 'a' && ch <= 'z')
                ch = (char)(ch - 'a' + 'A');
            else if (ch >= 'A' && ch <= 'Z')
                ch = (char)(ch - 'A' + 'a');
        }
        a_put(a, &ch, 1);
    }
}

#define USED_MAX 40u

typedef struct {
    const char *used[USED_MAX];
    unsigned n;
} used_t;

static const char *name_of(fz_rng *r, used_t *u)
{
    const char *nm = fz_chance(r, 8) ? HOSTILE[fz_below(r, (uint32_t)(sizeof HOSTILE / sizeof HOSTILE[0]))]
                                    : NAMES[fz_below(r, (uint32_t)(sizeof NAMES / sizeof NAMES[0]))];
    if (u->n < USED_MAX)
        u->used[u->n++] = nm;
    return nm;
}

static void gen_item(fz_rng *r, arena_t *a, used_t *u)
{
    const char *nm = name_of(r, u);
    switch (fz_below(r, 10)) {
    case 0: /* booléen nu */
        a_case_flipped(r, a, nm);
        break;
    case 1: /* contraire */
        a_str(a, fz_chance(r, 70) ? "no" : (fz_chance(r, 50) ? "NO" : "No"));
        a_case_flipped(r, a, nm);
        break;
    case 2: /* nom=  (valeur vide) */
        a_case_flipped(r, a, nm);
        a_str(a, "=");
        break;
    case 3: /* des blancs autour du « = » */
        a_case_flipped(r, a, nm);
        a_str(a, SEPS[fz_below(r, (uint32_t)(sizeof SEPS / sizeof SEPS[0]))]);
        a_str(a, "=");
        a_str(a, SEPS[fz_below(r, (uint32_t)(sizeof SEPS / sizeof SEPS[0]))]);
        a_str(a, VALS[fz_below(r, (uint32_t)(sizeof VALS / sizeof VALS[0]))]);
        break;
    default: /* nom=valeur, la forme normale */
        a_case_flipped(r, a, nm);
        a_str(a, "=");
        a_str(a, VALS[fz_below(r, (uint32_t)(sizeof VALS / sizeof VALS[0]))]);
        if (fz_chance(r, 12)) { /* une valeur en plusieurs segments */
            a_str(a, VALS[fz_below(r, (uint32_t)(sizeof VALS / sizeof VALS[0]))]);
        }
        break;
    }
}

enum { CAPA = 16384 };

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    if (idx < NHAND) {
        dbuf_str(in, HAND[idx]);
        dbuf_u32(in, (uint32_t)NLOOKUP);
        for (size_t k = 0; k < NLOOKUP; k++)
            dbuf_str(in, LOOKUP[k]);
        return;
    }
    static uint8_t store[CAPA];
    arena_t a = {store, CAPA - 1024u, 0};
    used_t u = {{0}, 0};
    const uint32_t d = fz_below(&r, 100);
    if (d < 6) { /* octets quelconques, NUL compris (la chaîne C s'arrête au premier) */
        const size_t n = fz_below(&r, 90);
        for (size_t i = 0; i < n; i++) {
            const uint8_t b = (uint8_t)fz_next(&r);
            a_put(&a, &b, 1);
        }
    } else if (d < 9) { /* une très longue valeur : le tampon du C se redimensionne */
        a_str(&a, "a=");
        const size_t n = 2000u + fz_below(&r, 9000);
        for (size_t i = 0; i < n; i++) {
            const char ch = fz_chance(&r, 6) ? ',' : (char)('a' + (char)fz_below(&r, 26));
            a_put(&a, &ch, 1);
        }
        a_str(&a, " b=1");
    } else {
        const uint32_t kind = fz_below(&r, 100);
        const unsigned items = kind < 8 ? 15u + fz_below(&r, 120) : (kind < 30 ? 6u + fz_below(&r, 8) : fz_below(&r, 6));
        if (fz_chance(&r, 6))
            a_str(&a, "{");
        for (unsigned i = 0; i < items; i++) {
            if (i > 0)
                a_str(&a, SEPS[fz_below(&r, (uint32_t)(sizeof SEPS / sizeof SEPS[0]))]);
            gen_item(&r, &a, &u);
        }
        if (a.len > 0 && fz_chance(&r, 6))
            a_str(&a, "}");
    }
    size_t len = a.len;
    if (fz_chance(&r, 45))
        fz_mutate(&r, store, &len, CAPA, DICT, sizeof DICT / sizeof DICT[0]);
    dbuf_champ(in, store, len);
    const uint32_t nq = 1u + fz_below(&r, 6);
    dbuf_u32(in, nq);
    for (uint32_t k = 0; k < nq; k++) {
        const uint32_t pick = fz_below(&r, 10);
        if (pick < 6 && u.n > 0) { /* un nom présent dans la chaîne, de casse parfois changée */
            arena_t q = {(uint8_t *)malloc(128), 120, 0};
            if (q.buf == NULL)
                diff_die("mémoire insuffisante");
            a_case_flipped(&r, &q, u.used[fz_below(&r, u.n)]);
            dbuf_champ(in, q.buf, q.len);
            free(q.buf);
        } else if (pick < 9) {
            dbuf_str(in, LOOKUP[fz_below(&r, (uint32_t)NLOOKUP)]);
        } else {
            uint8_t junk[8];
            const size_t n = fz_below(&r, 8);
            for (size_t i = 0; i < n; i++)
                junk[i] = (uint8_t)fz_next(&r);
            dbuf_champ(in, junk, n);
        }
    }
}

int main(int argc, char **argv)
{
    static const diff_module m = {"options", oracle, cas};
    return diff_main(argc, argv, &m);
}
