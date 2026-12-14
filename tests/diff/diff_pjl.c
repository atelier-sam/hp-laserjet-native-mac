/* Aide du différentiel pour `pjl` : les cinq fonctions de src/pjl.c, jouées par le vrai C (titre assaini, développement d'un
 * gabarit `*cupsPJL`, contrôle des réglages développés, préambule, épilogue).
 *
 * POURQUOI les plafonds sont une entrée : tout ce que ce fichier écrit passe par le tampon plafonné (src/buf.c), et « refuser au
 * même octet » est sa promesse (un gabarit qui déborde laisse dans le tampon ce qui a été écrit AVANT le refus : c'est ce qui
 * est comparé). Un plafond posé pile sur un octet de la sortie, ou un octet avant, dit si le Rust ajoute les mêmes morceaux dans
 * le même ordre que le C (un littéral d'un octet à la fois, `%s` et le texte d'un `%?…;` d'un bloc).
 *
 * Entrée : u32 op, puis
 *   0 TITLE    : champ titre (une chaîne C : le premier NUL la termine)
 *   1 EXPAND   : u32 plafond, champ gabarit, champ choix (deux chaînes C)
 *   2 CHECK    : champ réglages (octets quelconques, la longueur est celle du champ)
 *   3 PREAMBLE : u32 plafond, champ titre (chaîne C, mis TEL QUEL : l'assainissement est l'affaire de TITLE), champ réglages
 *   4 EPILOGUE : u32 plafond
 * Sortie : TITLE : champ (le titre assaini). EXPAND, PREAMBLE, EPILOGUE : u32 code, champ (le tampon APRÈS l'appel : ce qui a été
 * écrit avant un refus). CHECK : u32 code.
 *
 * Hors du champ de ce banc, par construction : un pointeur nul (`tmpl`, `choice`, `out`, `s` avec n > 0) n'existe pas côté Rust,
 * où chaque argument est une tranche ; `m12w_pjl_sanitize_title(NULL, …)` non plus. Ils restent gardés par tests/unit/test_pjl.c.
 *
 * Corpus : un PLAN écrit à la main (chaque octet seul, chaque contrôle à chaque position utile, les frontières des 255 octets sur
 * 1 à 4 octets, des séquences UTF-8 valides, tronquées, surlongues, des demi-substituts, 100 000 octets ; chaque spécificateur du
 * gabarit et chaque façon de le mal former, croisés avec des choix de toute forme et des plafonds sur chaque octet des petites
 * sorties ; chaque famille de réglages refusés), puis un tirage à graine fixe (gabarits et réglages faits d'une grammaire puis
 * mutés avec le dictionnaire de ce format, titres faits d'octets de toutes sortes). */
#include "diff.h"
#include "pjl.h"

enum { OP_TITLE = 0, OP_EXPAND = 1, OP_CHECK = 2, OP_PREAMBLE = 3, OP_EPILOGUE = 4 };

#define SANS_PLAFOND 0xFFFFFFFFu

/* ---- l'oracle ---- */

static void put_buf(dbuf *out, m12w_err e, const m12w_buf *b)
{
    dbuf_u32(out, (uint32_t)e);
    dbuf_champ(out, b->data, b->len);
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t op = dcur_u32(&c);
    switch (op) {
    case OP_TITLE: {
        size_t tl;
        const uint8_t *t = dcur_champ(&c, &tl);
        dcur_fin(&c);
        char *s = diff_cstr(t, tl);
        char res[M12W_TITLE_MAX + 1u];
        memset(res, 0xEE, sizeof res); /* un octet de pile non écrit ne peut pas passer pour un résultat */
        m12w_pjl_sanitize_title(s, res);
        dbuf_str(out, res);
        free(s);
        break;
    }
    case OP_EXPAND: {
        const uint32_t max = dcur_u32(&c);
        size_t tl, cl;
        const uint8_t *t = dcur_champ(&c, &tl);
        const uint8_t *ch = dcur_champ(&c, &cl);
        dcur_fin(&c);
        char *ts = diff_cstr(t, tl), *cs = diff_cstr(ch, cl);
        m12w_buf b;
        m12w_buf_init(&b, max);
        const m12w_err e = m12w_pjl_expand(ts, cs, &b);
        put_buf(out, e, &b);
        m12w_buf_free(&b);
        free(ts);
        free(cs);
        break;
    }
    case OP_CHECK: {
        size_t sl;
        const uint8_t *s = dcur_champ(&c, &sl);
        dcur_fin(&c);
        dbuf_u32(out, (uint32_t)m12w_pjl_check_settings((const char *)s, sl));
        break;
    }
    case OP_PREAMBLE: {
        const uint32_t max = dcur_u32(&c);
        size_t tl, sl;
        const uint8_t *t = dcur_champ(&c, &tl);
        const uint8_t *s = dcur_champ(&c, &sl);
        dcur_fin(&c);
        char *ts = diff_cstr(t, tl);
        m12w_buf b;
        m12w_buf_init(&b, max);
        const m12w_err e = m12w_pjl_preamble(&b, ts, (const char *)s, sl);
        put_buf(out, e, &b);
        m12w_buf_free(&b);
        free(ts);
        break;
    }
    case OP_EPILOGUE: {
        const uint32_t max = dcur_u32(&c);
        dcur_fin(&c);
        m12w_buf b;
        m12w_buf_init(&b, max);
        const m12w_err e = m12w_pjl_epilogue(&b);
        put_buf(out, e, &b);
        m12w_buf_free(&b);
        break;
    }
    default:
        diff_die("op de pjl inconnue");
    }
}

/* ---- les morceaux de titres ---- */

/* Des séquences UTF-8 de toute sorte, valides ou non : le C ne regarde que les bits de tête (10xxxxxx = suite, 11xxxxxx = tête). */
static const char *const SEQ[] = {
    "\xC3\xA9",                 /* é */
    "\xE2\x82\xAC",             /* € */
    "\xF0\x9F\x98\x80",         /* émoji sur 4 octets */
    "\xE2",                     /* tête de 3 octets seule */
    "\xE2\x82",                 /* tête de 3 octets et une suite */
    "\x80",                     /* suite seule */
    "\x80\x80\x80",             /* trois suites */
    "\xC0\x80",                 /* surlongue */
    "\xE0\x80\x80",             /* surlongue sur 3 */
    "\xED\xA0\x80",             /* demi-substitut */
    "\xF4\x90\x80\x80",         /* au-delà de U+10FFFF */
    "\xF8\x88\x80\x80\x80",     /* ancienne forme sur 5 octets */
    "\xFF",                     /* jamais valide */
    "\xC3",                     /* tête de 2 octets seule */
    "\xF0\x9F\x98",             /* émoji coupé avant son dernier octet */
    "\xF0\x9F",                 /* émoji coupé après deux octets */
};
#define N_SEQ (sizeof SEQ / sizeof SEQ[0])

static const char *const INJECTIONS[] = {
    "a\r\n@PJL SET DENSITY = 5\r\n",
    "x\033%-12345X@PJL EOJ\ty\x7f",
    "\033%-12345X@PJL EOJ\r\n\033%-12345X",
    "titre\r\n@PJL ENTER LANGUAGE=ZJS",
    "\n\n\n",
    "\r",
    "\t\t",
    " ",
    "a\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f",
    "a\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1b\x1c\x1d\x1e\x1f",
    "\x7f\x7f\x7f",
    "Rapport trimestriel 2026",
    "é à ç € – test",
    "\x7f\x80\x81\xFE\xFF",
};
#define N_INJ (sizeof INJECTIONS / sizeof INJECTIONS[0])

static void put_repeat(dbuf *b, const char *s, size_t n, uint32_t times)
{
    for (uint32_t i = 0; i < times; i++)
        dbuf_put(b, s, n);
}

/* Le titre n° (kind, a, b, c) du plan. */
static void make_title(dbuf *t, const diff_item *it)
{
    const uint32_t kind = it->v[1], a = it->v[2], b = it->v[3], c = it->v[4];
    switch (kind) {
    case 0: /* un octet seul */
        dbuf_put(t, &(uint8_t){(uint8_t)a}, 1);
        break;
    case 1: /* un octet de b à la position a, entouré de lettres */
        put_repeat(t, "a", 1, a);
        dbuf_put(t, &(uint8_t){(uint8_t)b}, 1);
        dbuf_put(t, "z", 1);
        break;
    case 2: /* une séquence qui chevauche (ou touche) le plafond de 255 octets */
        put_repeat(t, "a", 1, a);
        dbuf_put(t, SEQ[b % N_SEQ], strlen(SEQ[b % N_SEQ]));
        if (c != 0)
            dbuf_put(t, "zz", 2);
        break;
    case 3: /* la même séquence, a fois */
        put_repeat(t, SEQ[b % N_SEQ], strlen(SEQ[b % N_SEQ]), a);
        break;
    case 4: /* une longueur, avec éventuellement un contrôle ou un NUL APRÈS le plafond */
        put_repeat(t, "A", 1, a);
        if (c != 0)
            dbuf_put(t, &(uint8_t){(uint8_t)b}, 1);
        break;
    case 5: /* une chaîne d'injection */
        dbuf_put(t, INJECTIONS[a % N_INJ], strlen(INJECTIONS[a % N_INJ]));
        break;
    case 6: /* un NUL au milieu : la chaîne C s'arrête là */
        put_repeat(t, "a", 1, a);
        dbuf_put(t, "\0", 1);
        put_repeat(t, "b", 1, b);
        break;
    default:
        diff_die("genre de titre inconnu");
    }
}

/* ---- gabarits, choix, réglages : les listes du plan ---- */

static const char *const TMPL[] = {
    "", "plain", "@PJL SET DENSITY = %s%n", "@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n", "%s", "%s%s%s", "%n", "%n%n",
    "%", "a%", "%x", "%S", "%N", "%%", "% ", "%?", "%?x", "%?x:", "%?x:y", "%?x;y", "%?:;", "%?:y;", "%?x:;", "%?False:OFF;",
    "%?false:OFF;", "%?FALSE:OFF;", "%?Fals:OFF;", "%?Falsee:OFF;", "%?False:O%FF;", "%?False:O%sFF;", "%?False:O\tFF;",
    "%?False:OFF", "%?a:b;%?c:d;%?e:f;", "%?;:;", "%?::;", "%?a:b:c;", "%?%s:x;", "%?x:%s;", "%?x:%n;", "%?x:%?y:z;;",
    "a\tb", "a\rb", "a\nb", "a\033b", "a\177b", "\xC3\xA9%s", "%?\xC3\xA9:ok;", "@PJL SET A = %?1:2;%n", "@PJL SET A = %s%s%s%n",
    "%s%?False:Y;%n%s", "abc%", "abc%?", "abc%?x:y", "%?x:y;z", "%?x:y;%", "%s %s", "%?a:b;%s;", "%\n", "%\t", "%\033",
    "%?X:1;%?x:2;%?X:3;",
};
#define N_TMPL (sizeof TMPL / sizeof TMPL[0])

static const char *const CHOICE[] = {
    "", "1", "5", "False", "false", "FALSE", "True", "OFF", "x", "X", "a b", "%s", "\xC3\xA9", "Fals", "Falsee",
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstu", /* 47 : le plus long nom de choix du PPD */
};
#define N_CHOICE (sizeof CHOICE / sizeof CHOICE[0])

typedef struct {
    const char *s;
    size_t n;
} bytes_t;
#define BYT(lit) {lit, sizeof lit - 1u}

static const bytes_t SETTINGS[] = {
    BYT(""),
    BYT("@PJL SET DENSITY = 3\r\n"),
    BYT("@PJL SET JAMRECOVERY = OFF\r\n"),
    BYT("@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = AUTO\r\n"),
    BYT("@PJL SET A = b\r\n"),
    BYT("@PJL SET A_1 = B_2\r\n"),
    BYT("@PJL SET A=B\r\n"),
    BYT("@PJL SET A =B\r\n"),
    BYT("@PJL SET A= B\r\n"),
    BYT("@PJL SET A  = B\r\n"),
    BYT("@PJL SET A =  B\r\n"),
    BYT("@PJL SET  A = B\r\n"),
    BYT("@PJL  SET A = B\r\n"),
    BYT("@PJL SET = B\r\n"),
    BYT("@PJL SET A = \r\n"),
    BYT("@PJL SET A = B"),
    BYT("@PJL SET A = B\n"),
    BYT("@PJL SET A = B\r"),
    BYT("@PJL SET A = B\n\r"),
    BYT("@PJL SET A = B\r\n\r\n"),
    BYT("\r\n"),
    BYT("\r\n@PJL SET A = B\r\n"),
    BYT("@PJL SET a = B\r\n"),
    BYT("@PJL SET A-B = C\r\n"),
    BYT("@PJL SET A.B = C\r\n"),
    BYT("@PJL SET A = B C\r\n"),
    BYT("@PJL SET A = B-C\r\n"),
    BYT("@PJL SET A = B.C\r\n"),
    BYT("@PJL SET A = \"B\"\r\n"),
    BYT("@PJL SET A = B;\r\n"),
    BYT("@PJL SET A = B\t\r\n"),
    BYT("@PJL SET A = B\x7f\r\n"),
    BYT("@PJL SET A = B\xC3\xA9\r\n"),
    BYT("@PJL SET A = B\0C\r\n"),
    BYT("@PJL SET A = B\033\r\n"),
    BYT("@PJL SET A = b\r\n@PJL SET C = D"),
    BYT("@PJL EOJ\r\n"),
    BYT("@PJL EOJ\r\n@PJL JOB NAME=X\r\n"),
    BYT("@PJL SET A = B\r\n@PJL EOJ\r\n"),
    BYT("@PJL JOB NAME=X\r\n"),
    BYT("@PJL ENTER LANGUAGE=ZJS\r\n"),
    BYT("@PJL DEFAULT A = B\r\n"),
    BYT("@PJL INFO STATUS\r\n"),
    BYT("@PJL FSDELETE NAME=\"0:/x\"\r\n"),
    BYT("@PJL USTATUS JOB=ON\r\n"),
    BYT("\033%-12345X"),
    BYT("\033%-12345X\r\n"),
    BYT("@PJL SET A = B\033%-12345X\r\n"),
    BYT("@PJL SET A = @PJL SET B = C\r\n"),
    BYT("@PJL SET A = B@PJL SET C = D\r\n"),
    BYT("@PJL SET A = B\r\n@PJL SET C = D\r\n@PJL SET E = F\r\n"),
    BYT("@pjl SET A = B\r\n"),
    BYT("@PJL set A = B\r\n"),
    BYT("@PJL SET A = B\r\n\n"),
    BYT("@PJL SET A = B\r\n@PJL"),
    BYT("@PJL SET A = B\r\nX"),
    BYT("X"),
    BYT("@"),
    BYT("@PJL SET "),
    BYT("@PJL SET A"),
    BYT("@PJL SET A ="),
    BYT("@PJL SET A = "),
    BYT("@PJL SET A = B\r\n\0"),
    BYT("\0"),
    BYT("\r\n\r\n\r\n"),
    BYT("@PJL SET AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA = BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB\r\n"),
};
#define N_SETTINGS (sizeof SETTINGS / sizeof SETTINGS[0])

static const char *const PRE_TITLES[] = {
    "", "essai", "Rapport trimestriel 2026", "a\r\nb", "é à ç €",
    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
};
#define N_PRE_TITLES (sizeof PRE_TITLES / sizeof PRE_TITLES[0])

/* ---- l'émission d'une entrée ---- */

/* v[0] op ; TITLE : v[1] genre, v[2..4] ; EXPAND : v[1] numéro de gabarit, v[2] numéro de choix, v[3] plafond ; CHECK : v[1] numéro
 * de réglages ; PREAMBLE : v[1] numéro de titre, v[2] numéro de réglages, v[3] plafond ; EPILOGUE : v[3] plafond. */
static void emit(const diff_item *it, dbuf *in)
{
    dbuf_u32(in, it->v[0]);
    switch (it->v[0]) {
    case OP_TITLE: {
        dbuf t = {0};
        make_title(&t, it);
        dbuf_champ(in, t.p, t.len);
        free(t.p);
        break;
    }
    case OP_EXPAND:
        dbuf_u32(in, it->v[3]);
        dbuf_str(in, TMPL[it->v[1] % N_TMPL]);
        dbuf_str(in, CHOICE[it->v[2] % N_CHOICE]);
        break;
    case OP_CHECK:
        dbuf_champ(in, SETTINGS[it->v[1] % N_SETTINGS].s, SETTINGS[it->v[1] % N_SETTINGS].n);
        break;
    case OP_PREAMBLE:
        dbuf_u32(in, it->v[3]);
        dbuf_str(in, PRE_TITLES[it->v[1] % N_PRE_TITLES]);
        dbuf_champ(in, SETTINGS[it->v[2] % N_SETTINGS].s, SETTINGS[it->v[2] % N_SETTINGS].n);
        break;
    case OP_EPILOGUE:
        dbuf_u32(in, it->v[3]);
        break;
    default:
        diff_die("op de plan inconnue");
    }
}

/* Combien d'octets le C écrit sans plafond (ce qu'il a écrit avant un refus, s'il y en a un) : de quoi placer les plafonds. */
static uint32_t taille_libre(diff_item it)
{
    it.v[3] = SANS_PLAFOND;
    dbuf in = {0}, out = {0};
    emit(&it, &in);
    oracle(in.p, in.len, &out);
    dcur c = {out.p, out.len, 0};
    (void)dcur_u32(&c);
    size_t n;
    (void)dcur_champ(&c, &n);
    free(in.p);
    free(out.p);
    return (uint32_t)n;
}

/* ---- le plan à la main ---- */

static diff_plan plan;

static void add(uint32_t op, uint32_t a, uint32_t b, uint32_t c, uint32_t d, uint32_t e)
{
    diff_item *it = diff_plan_add(&plan);
    it->v[0] = op;
    it->v[1] = a;
    it->v[2] = b;
    it->v[3] = c;
    it->v[4] = d;
    it->v[5] = e;
}

/* Les plafonds qui comptent pour une sortie de `base` octets : sans plafond, 0, un octet avant la fin, la fin, un après, la moitié ;
 * et, pour une petite sortie, chaque valeur de 0 à base + 1. */
static void add_plafonds(uint32_t op, uint32_t a, uint32_t b, uint32_t d)
{
    diff_item probe;
    memset(&probe, 0, sizeof probe);
    probe.v[0] = op;
    probe.v[1] = a;
    probe.v[2] = b;
    const uint32_t base = taille_libre(probe);
    add(op, a, b, SANS_PLAFOND, d, 0);
    if (base <= 12u) {
        for (uint32_t m = 0; m <= base + 1u; m++)
            add(op, a, b, m, d, 0);
        return;
    }
    add(op, a, b, 0, d, 0);
    add(op, a, b, 1, d, 0);
    add(op, a, b, base - 1u, d, 0);
    add(op, a, b, base, d, 0);
    add(op, a, b, base + 1u, d, 0);
    add(op, a, b, base / 2u, d, 0);
}

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    /* TITLE : chaque octet seul, puis chaque contrôle (et 0x7F, 0x80, 0xFF) devant, au milieu et derrière un texte */
    for (uint32_t b = 0; b < 256; b++)
        add(OP_TITLE, 0, b, 0, 0, 0);
    static const uint32_t POS[] = {0, 1, 5, 253, 254, 255, 256, 300};
    static const uint32_t SPECIAL[] = {0x00, 0x01, 0x09, 0x0A, 0x0D, 0x1B, 0x1F, 0x20, 0x21, 0x7E, 0x7F, 0x80, 0xBF, 0xC0, 0xFF};
    for (unsigned p = 0; p < sizeof POS / sizeof POS[0]; p++)
        for (unsigned s = 0; s < sizeof SPECIAL / sizeof SPECIAL[0]; s++)
            add(OP_TITLE, 1, POS[p], SPECIAL[s], 0, 0);
    /* le plafond de 255 octets sur 1 à 4 octets : chaque séquence à chaque position de 248 à 258 */
    for (uint32_t a = 248; a <= 258; a++)
        for (uint32_t s = 0; s < N_SEQ; s++) {
            add(OP_TITLE, 2, a, s, 0, 0);
            add(OP_TITLE, 2, a, s, 1, 0);
        }
    /* des caractères tous multi-octets : le plafond tombe dans l'un d'eux, ou pile entre deux */
    for (uint32_t s = 0; s < N_SEQ; s++)
        for (uint32_t times = 1; times <= 130; times += (times < 8 ? 1u : 31u))
            add(OP_TITLE, 3, times, s, 0, 0);
    add(OP_TITLE, 3, 100, 0, 0, 0);
    add(OP_TITLE, 3, 85, 1, 0, 0);
    add(OP_TITLE, 3, 64, 2, 0, 0);
    /* les longueurs : vide, 1, 254 à 257, 1 000, 100 000 ; avec et sans octet de trop après le plafond */
    static const uint32_t LONG[] = {0, 1, 2, 254, 255, 256, 257, 1000, 100000};
    for (unsigned l = 0; l < sizeof LONG / sizeof LONG[0]; l++) {
        add(OP_TITLE, 4, LONG[l], 0, 0, 0);
        add(OP_TITLE, 4, LONG[l], 0x0A, 1, 0);
        add(OP_TITLE, 4, LONG[l], 0x00, 1, 0);
    }
    for (uint32_t i = 0; i < N_INJ; i++)
        add(OP_TITLE, 5, i, 0, 0, 0);
    for (uint32_t a = 0; a < 3; a++)
        for (uint32_t b = 0; b < 3; b++)
            add(OP_TITLE, 6, a, b, 0, 0);
    add(OP_TITLE, 6, 254, 10, 0, 0);
    add(OP_TITLE, 6, 300, 10, 0, 0);
    /* EXPAND : chaque gabarit contre chaque choix, plafonds sur la sortie */
    for (uint32_t t = 0; t < N_TMPL; t++)
        for (uint32_t c = 0; c < N_CHOICE; c++)
            add_plafonds(OP_EXPAND, t, c, 0);
    /* CHECK : chaque ligne de réglages */
    for (uint32_t s = 0; s < N_SETTINGS; s++)
        add(OP_CHECK, s, 0, 0, 0, 0);
    /* PREAMBLE : chaque titre avec chaque réglage, plafonds sur la sortie (ils tombent dans chaque morceau du préambule) */
    for (uint32_t t = 0; t < N_PRE_TITLES; t++)
        for (uint32_t s = 0; s < 4; s++)
            add_plafonds(OP_PREAMBLE, t, s, 0);
    /* EPILOGUE : 28 octets, chaque plafond de 0 à 30 */
    add_plafonds(OP_EPILOGUE, 0, 0, 0);
    for (uint32_t m = 0; m <= 30; m++)
        add(OP_EPILOGUE, 0, 0, m, 0, 0);
}

/* ---- le tirage ---- */

static const char *const DICT[] = {"%s", "%n", "%?", "%%", "%x", ":", ";", "\r\n", "\r", "\n", "@PJL SET ", "@PJL EOJ\r\n", "@PJL JOB NAME=",
                                   " = ", "=", "True", "False", "\033%-12345X", "\t", "\x7f", "\xC3\xA9", "\x80", "\xFF", "AUTO", "OFF"};
#define N_DICT (sizeof DICT / sizeof DICT[0])

static const char WORDS[] = "@PJL SET DENSITY = JAMRECOVERY ABC_xyz019 FalseTrueOFFAUTO";

static void put_word(fz_rng *r, dbuf *b, unsigned max)
{
    const unsigned n = 1u + fz_below(r, max);
    for (unsigned i = 0; i < n; i++)
        dbuf_put(b, &WORDS[fz_below(r, (uint32_t)(sizeof WORDS - 1u))], 1);
}

static void put_flipped(fz_rng *r, dbuf *b, const char *s)
{
    for (; *s != '\0'; s++) {
        char ch = *s;
        if (fz_chance(r, 35)) {
            if (ch >= 'a' && ch <= 'z')
                ch = (char)(ch - 'a' + 'A');
            else if (ch >= 'A' && ch <= 'Z')
                ch = (char)(ch - 'A' + 'a');
        }
        dbuf_put(b, &ch, 1);
    }
}

/* Un gabarit fait d'atomes : littéraux, %s, %n, %?Nom:texte; (bien formés le plus souvent), et de quoi le casser. */
static void gen_tmpl(fz_rng *r, dbuf *t)
{
    const unsigned atoms = fz_below(r, 9);
    for (unsigned i = 0; i < atoms; i++) {
        const uint32_t pick = fz_below(r, 100);
        if (pick < 30) {
            put_word(r, t, 8);
        } else if (pick < 48) {
            dbuf_put(t, "%s", 2);
        } else if (pick < 60) {
            dbuf_put(t, "%n", 2);
        } else if (pick < 82) {
            dbuf_put(t, "%?", 2);
            put_flipped(r, t, CHOICE[fz_below(r, (uint32_t)N_CHOICE)]);
            dbuf_put(t, ":", 1);
            put_word(r, t, 6);
            dbuf_put(t, ";", 1);
        } else if (pick < 86) {
            dbuf_put(t, "%", 1);
        } else if (pick < 90) {
            static const char *const BAD[] = {"%?x", "%?x:y", "%?x;y", "%?:", "%?;", "%?x:y:z;", "%?a:%;", "%?a:%s;"};
            dbuf_str(t, BAD[fz_below(r, (uint32_t)(sizeof BAD / sizeof BAD[0]))]);
        } else if (pick < 93) {
            const char ch[2] = {(char)(0x20 + fz_below(r, 0x5F)), '\0'};
            dbuf_put(t, "%", 1);
            dbuf_put(t, ch, 1);
        } else if (pick < 96) {
            const char ch = (char)fz_below(r, 0x20);
            dbuf_put(t, &ch, 1);
        } else {
            dbuf_put(t, "@PJL SET X = ", 13);
            dbuf_put(t, "%s%n", 4);
        }
    }
}

static void gen_choice(fz_rng *r, dbuf *c)
{
    if (fz_chance(r, 55)) {
        dbuf_str(c, CHOICE[fz_below(r, (uint32_t)N_CHOICE)]);
        return;
    }
    static const char NAMECH[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.+-";
    const unsigned n = fz_chance(r, 90) ? fz_below(r, 12) : 40u + fz_below(r, 12);
    for (unsigned i = 0; i < n; i++) {
        if (fz_chance(r, 4))
            dbuf_put(c, &(uint8_t){(uint8_t)fz_next(r)}, 1);
        else
            dbuf_put(c, &NAMECH[fz_below(r, (uint32_t)(sizeof NAMECH - 1u))], 1);
    }
}

/* Des réglages faits de lignes « @PJL SET NOM = VALEUR » aux séparateurs variés, avec de quoi les casser. */
static void gen_settings(fz_rng *r, dbuf *s)
{
    static const char NAMECH[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_";
    static const char VALCH[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_";
    static const char *const SEP[] = {"\r\n", "\r\n", "\r\n", "\r\n", "\n", "\r", "", "\r\n\r\n", " \r\n"};
    static const char *const FOREIGN[] = {"@PJL EOJ", "@PJL JOB NAME=X", "@PJL ENTER LANGUAGE=ZJS", "@PJL DEFAULT A = B", "@PJL INFO STATUS",
                                          "@PJL FSDELETE NAME=\"0:/x\"", "\033%-12345X", "@PJL USTATUS JOB=ON", "junk", ""};
    const unsigned lines = fz_below(r, 5);
    for (unsigned i = 0; i < lines; i++) {
        if (fz_chance(r, 10)) {
            dbuf_str(s, FOREIGN[fz_below(r, (uint32_t)(sizeof FOREIGN / sizeof FOREIGN[0]))]);
        } else {
            dbuf_str(s, fz_chance(r, 96) ? "@PJL SET " : "@PJL SET  ");
            const unsigned nl = fz_chance(r, 96) ? 1u + fz_below(r, 12) : 0u;
            for (unsigned k = 0; k < nl; k++)
                dbuf_put(s, &NAMECH[fz_below(r, (uint32_t)(sizeof NAMECH - 1u))], 1);
            dbuf_str(s, fz_chance(r, 95) ? " = " : (fz_chance(r, 50) ? "=" : " =  "));
            const unsigned vl = fz_chance(r, 94) ? 1u + fz_below(r, 14) : 0u;
            for (unsigned k = 0; k < vl; k++) {
                if (fz_chance(r, 2))
                    dbuf_put(s, &(uint8_t){(uint8_t)fz_next(r)}, 1);
                else
                    dbuf_put(s, &VALCH[fz_below(r, (uint32_t)(sizeof VALCH - 1u))], 1);
            }
        }
        dbuf_str(s, SEP[fz_below(r, (uint32_t)(sizeof SEP / sizeof SEP[0]))]);
    }
}

static void gen_title(fz_rng *r, dbuf *t)
{
    const uint32_t cls = fz_below(r, 1000);
    uint32_t n;
    if (cls < 700)
        n = fz_below(r, 40);
    else if (cls < 900)
        n = 200u + fz_below(r, 100);
    else if (cls < 960)
        n = 248u + fz_below(r, 14);
    else if (cls < 985)
        n = fz_below(r, 1200);
    else if (cls < 998)
        n = fz_below(r, 12000);
    else
        n = fz_below(r, 100001);
    for (uint32_t i = 0; i < n; i++) {
        const uint32_t k = fz_below(r, 100);
        if (k < 70) {
            const char ch = (char)(0x20 + fz_below(r, 0x5F));
            dbuf_put(t, &ch, 1);
        } else if (k < 78) {
            const char ch = (char)fz_below(r, 0x20);
            dbuf_put(t, &ch, 1);
        } else if (k < 93) {
            dbuf_str(t, SEQ[fz_below(r, (uint32_t)N_SEQ)]);
        } else if (k < 98) {
            dbuf_put(t, &(uint8_t){(uint8_t)fz_next(r)}, 1);
        } else {
            dbuf_put(t, "\0", 1);
        }
    }
}

static uint32_t plafond_autour(fz_rng *r, uint32_t base)
{
    const uint32_t how = fz_below(r, 100);
    if (how < 35)
        return SANS_PLAFOND;
    if (how < 70)
        return base == 0 ? 0u : base - 1u + fz_below(r, 3u); /* base - 1, base, base + 1 */
    if (how < 85)
        return base == 0 ? 0u : fz_below(r, base);
    if (how < 95)
        return base + fz_below(r, 32u);
    return fz_interesting(r);
}

/* Le tampon d'un cas tiré : on construit l'entrée complète deux fois (sans plafond pour mesurer, puis avec). */
static void build_drawn(uint32_t op, fz_rng *r, dbuf *in)
{
    dbuf a = {0}, b = {0}, probe_in = {0}, probe_out = {0};
    switch (op) {
    case OP_TITLE:
        dbuf_u32(in, op);
        gen_title(r, &a);
        dbuf_champ(in, a.p, a.len);
        break;
    case OP_CHECK:
        dbuf_u32(in, op);
        gen_settings(r, &a);
        if (fz_chance(r, 40)) {
            size_t len = a.len;
            uint8_t *buf = malloc(a.len + 64u);
            if (buf == NULL)
                diff_die("mémoire insuffisante");
            if (a.len != 0)
                memcpy(buf, a.p, a.len);
            fz_mutate(r, buf, &len, a.len + 64u, DICT, N_DICT);
            a.len = 0;
            dbuf_put(&a, buf, len);
            free(buf);
        }
        dbuf_champ(in, a.p, a.len);
        break;
    case OP_EXPAND:
    case OP_PREAMBLE: {
        if (op == OP_EXPAND) {
            gen_tmpl(r, &a);
            if (fz_chance(r, 30)) {
                size_t len = a.len;
                uint8_t *buf = malloc(a.len + 64u);
                if (buf == NULL)
                    diff_die("mémoire insuffisante");
                if (a.len != 0)
                    memcpy(buf, a.p, a.len);
                fz_mutate(r, buf, &len, a.len + 64u, DICT, N_DICT);
                a.len = 0;
                dbuf_put(&a, buf, len);
                free(buf);
            }
            gen_choice(r, &b);
        } else {
            gen_title(r, &a);
            if (a.len > 400u && fz_chance(r, 80))
                a.len = fz_below(r, 400u); /* le préambule tient dans 16 Kio le plus souvent ; le dépasser reste possible */
            gen_settings(r, &b);
        }
        /* mesure sans plafond */
        dbuf_u32(&probe_in, op);
        dbuf_u32(&probe_in, SANS_PLAFOND);
        dbuf_champ(&probe_in, a.p, a.len);
        dbuf_champ(&probe_in, b.p, b.len);
        oracle(probe_in.p, probe_in.len, &probe_out);
        dcur c = {probe_out.p, probe_out.len, 0};
        (void)dcur_u32(&c);
        size_t base;
        (void)dcur_champ(&c, &base);
        dbuf_u32(in, op);
        dbuf_u32(in, plafond_autour(r, (uint32_t)base));
        dbuf_champ(in, a.p, a.len);
        dbuf_champ(in, b.p, b.len);
        break;
    }
    case OP_EPILOGUE:
        dbuf_u32(in, op);
        dbuf_u32(in, fz_chance(r, 50) ? SANS_PLAFOND : fz_below(r, 40u));
        break;
    default:
        diff_die("op tirée inconnue");
    }
    free(a.p);
    free(b.p);
    free(probe_in.p);
    free(probe_out.p);
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    build_plan();
    if (idx < plan.n) {
        emit(&plan.p[idx], in);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    const uint32_t pick = fz_below(&r, 100);
    const uint32_t op = pick < 22   ? OP_TITLE
                        : pick < 58 ? OP_EXPAND
                        : pick < 92 ? OP_CHECK
                        : pick < 98 ? OP_PREAMBLE
                                    : OP_EPILOGUE;
    build_drawn(op, &r, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"pjl", oracle, cas};
    return diff_main(argc, argv, &m);
}
