/* Aide du différentiel pour `ustatus` : l'analyseur des trames d'état que l'imprimante renvoie sur le canal retour (src/ustatus.c), joué
 * sur le vrai C.
 *
 * Entrée : un FLUX d'octets déjà DÉCOUPÉ : u32 nombre de morceaux, puis chaque morceau (un champ : u32 longueur + octets, la longueur peut
 * être 0). Le découpage fait partie de l'entrée parce que c'est une propriété à prouver (« le résultat ne dépend pas du découpage ») : le
 * générateur le tire, le Rust le rejoue tel quel.
 * Sortie : pour chaque morceau, dans l'ordre :
 *   u32 nombre d'évènements émis PENDANT ce `feed`, puis chacun : u32 kind, has_code, code, online, job_phase, result, pages (l'int en
 *   u32), puis le jeton (champ : strlen) ;
 *   les trois compteurs APRÈS ce morceau (frames, malformed, discarded_lines), chacun un u64 (haut, bas).
 * Les compteurs après CHAQUE morceau (et non à la fin seulement) donnent le premier morceau où le Rust s'écarte du C.
 *
 * Hors du champ de ce banc : `sink == NULL` (les compteurs tournent quand même ; gardé par tests/unit/test_ustatus.c).
 *
 * Corpus : un PLAN de trames écrites à la main (valeurs limites de CODE/PAGES, ONLINE, RESULT, phases des deux formes, jetons d'écho de 0 à
 * 45 octets, NAME=/DISPLAY= hostiles, lignes de 127 à 300 octets, 31 à 34 lignes, FF au milieu d'une ligne, nouvel en-tête dans une trame,
 * 0x00 partout...), chacune jouée avec HUIT découpages (d'un bloc, un octet à la fois, tailles tirées, un morceau par CR/LF/FF, coupé après
 * chaque LF, après chaque CR, autour de chaque FF, gros morceaux) ; ensuite un tirage à graine fixe de flux de 1 à 3 trames hostiles. */
#include "diff.h"
#include "ustatus.h"

/* ---- l'oracle ---- */

typedef struct {
    dbuf ev;
    uint32_t n;
} sink_ctx;

static void sink(const m12w_ustatus_event *ev, void *ctx)
{
    sink_ctx *c = ctx;
    dbuf_u32(&c->ev, (uint32_t)ev->kind);
    dbuf_u32(&c->ev, (uint32_t)ev->has_code);
    dbuf_u32(&c->ev, ev->code);
    dbuf_u32(&c->ev, (uint32_t)ev->online);
    dbuf_u32(&c->ev, (uint32_t)ev->job_phase);
    dbuf_u32(&c->ev, (uint32_t)ev->result);
    dbuf_u32(&c->ev, (uint32_t)ev->pages);
    dbuf_champ(&c->ev, ev->token, strlen(ev->token));
    c->n++;
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t nchunks = dcur_u32(&c);
    sink_ctx sc;
    memset(&sc, 0, sizeof sc);
    m12w_ustatus u;
    m12w_ustatus_init(&u, sink, &sc);
    for (uint32_t k = 0; k < nchunks; k++) {
        size_t len;
        const uint8_t *chunk = dcur_champ(&c, &len);
        dbuf_clear(&sc.ev);
        sc.n = 0;
        m12w_ustatus_feed(&u, chunk, len);
        dbuf_u32(out, sc.n);
        dbuf_put(out, sc.ev.p, sc.ev.len);
        dbuf_u64(out, (uint64_t)u.count.frames);
        dbuf_u64(out, (uint64_t)u.count.malformed);
        dbuf_u64(out, (uint64_t)u.count.discarded_lines);
    }
    dcur_fin(&c);
    free(sc.ev.p);
}

/* ---- les découpages ---- */

enum { SP_WHOLE, SP_BYTE, SP_RAND_SMALL, SP_ISOLATE_CTRL, SP_AFTER_LF, SP_AFTER_CR, SP_AROUND_FF, SP_RAND_LARGE, SP_N };

static int is_ctrl(uint8_t c)
{
    return c == '\r' || c == '\n' || c == '\f';
}

/* Écrit dans `in` le flux `s[0..n)` découpé selon `plan` (tailles tirées dans `r`). Un morceau VIDE est parfois inséré : feed(…, 0) doit
 * être sans effet. */
static void emit_split(dbuf *in, const uint8_t *s, size_t n, unsigned plan, fz_rng *r)
{
    dbuf sizes = {0};
    size_t at = 0;
    while (at < n) {
        size_t k;
        switch (plan) {
        case SP_WHOLE:
            k = n - at;
            break;
        case SP_BYTE:
            k = 1;
            break;
        case SP_RAND_SMALL:
            k = 1u + fz_below(r, 17);
            break;
        case SP_RAND_LARGE:
            k = 1u + fz_below(r, 300);
            break;
        case SP_ISOLATE_CTRL: /* chaque CR, LF, FF est seul ; le reste forme des morceaux */
            if (is_ctrl(s[at])) {
                k = 1;
            } else {
                k = 1;
                while (at + k < n && !is_ctrl(s[at + k]))
                    k++;
            }
            break;
        case SP_AFTER_LF:
        case SP_AFTER_CR: {
            const uint8_t cut = plan == SP_AFTER_LF ? '\n' : '\r';
            k = 1;
            while (at + k <= n && s[at + k - 1u] != cut && at + k < n)
                k++;
            break;
        }
        default: /* SP_AROUND_FF */
            if (s[at] == '\f') {
                k = 1;
            } else {
                k = 1;
                while (at + k < n && s[at + k] != '\f')
                    k++;
            }
            break;
        }
        if (k > n - at)
            k = n - at;
        if ((plan == SP_RAND_SMALL || plan == SP_RAND_LARGE) && fz_chance(r, 5))
            dbuf_u32(&sizes, 0); /* un morceau vide */
        dbuf_u32(&sizes, (uint32_t)k);
        at += k;
    }
    dbuf_u32(in, (uint32_t)(sizes.len / 4u));
    size_t off = 0;
    for (size_t i = 0; i < sizes.len; i += 4u) {
        const uint32_t k = (uint32_t)sizes.p[i] | ((uint32_t)sizes.p[i + 1u] << 8) | ((uint32_t)sizes.p[i + 2u] << 16) |
                           ((uint32_t)sizes.p[i + 3u] << 24);
        dbuf_champ(in, s + off, k);
        off += k;
    }
    free(sizes.p);
}

/* ---- le plan à la main : les trames ---- */

typedef struct {
    const char *p;
    size_t n;
} lit_t;
#define F(lit) {lit, sizeof lit - 1u}

#define H_DEV "@PJL USTATUS DEVICE\r\n"
#define H_INF "@PJL INFO STATUS\r\n"
#define H_JOB "@PJL USTATUS JOB\r\n"
#define H_PAGE "@PJL USTATUS PAGE\r\n"

static const lit_t LIT[] = {
    /* la forme documentée en tête de ustatus.h, et celles du canal réel */
    F(H_INF "CODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\f"),
    F(H_DEV "CODE=10209\r\nDISPLAY=\"PRET\"\r\nONLINE=TRUE\r\n\f"),
    F(H_JOB "START\r\nNAME=\"doc\"\r\n\f"),
    F(H_JOB "END\r\nRESULT=OK\r\nPAGES=1\r\n\f"),
    F(H_JOB "CANCELED\r\nRESULT=USER_CANCELED\r\n\f"),
    F("@PJL USTATUS JOB START\r\n\f"),
    F("@PJL USTATUS JOB END\r\nRESULT=OK\r\n\f"),
    F("@PJL USTATUS JOB CANCELED\r\nRESULT=HOST_CANCELED\r\n\f"),
    F(H_PAGE "1\r\n\f"),
    F(H_PAGE "PAGES=12\r\n\f"),
    F("@PJL ECHO m12w-jeton-0001\r\n\f"),
    F("@PJL ECHO m12w-jeton-0001\r\n\f@PJL INFO PAGECOUNT\r\n427\r\n\f"),
    F("@PJL INFO PAGECOUNT\r\n427\r\n\f@PJL ECHO abc\r\n\f"),
    /* CODE : valeurs limites */
    F(H_DEV "CODE=0\r\n\f"),
    F(H_DEV "CODE=1\r\n\f"),
    F(H_DEV "CODE=99999\r\n\f"),
    F(H_DEV "CODE=100000\r\n\f"),
    F(H_DEV "CODE=00041\r\n\f"),
    F(H_DEV "CODE=000041\r\n\f"),
    F(H_DEV "CODE=\r\n\f"),
    F(H_DEV "CODE=+1\r\n\f"),
    F(H_DEV "CODE=-1\r\n\f"),
    F(H_DEV "CODE=1 2\r\n\f"),
    F(H_DEV "CODE= 12\r\n\f"),
    F(H_DEV "CODE=12 \r\n\f"),
    F(H_DEV "CODE=0x10\r\n\f"),
    F(H_DEV "CODE=1e3\r\n\f"),
    F(H_DEV "CODE=\xd9\xa1\r\n\f"),
    F(H_DEV "CODE=4\0002\r\n\f"),
    F(H_DEV "ONLINE=TRUE\r\n\f"),
    F(H_INF "ONLINE=FALSE\r\n\f"),
    F(H_DEV "\f"),
    F(H_DEV "CODE=5\r\nCODE=5\r\n\f"),
    F(H_DEV "CODE=5\r\nCODE=6\r\n\f"),
    F(H_DEV "CODE=5\r\nCODE=bad\r\n\f"),
    F(H_DEV "CODE=bad\r\nCODE=5\r\n\f"),
    F(H_DEV "code=5\r\n\f"),
    F(H_DEV " CODE=5\r\n\f"),
    F(H_DEV "CODE =5\r\n\f"),
    F(H_DEV "XCODE=5\r\nCODE=7\r\n\f"),
    F(H_DEV "CODE\r\n\f"),
    /* ONLINE */
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=FALSE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=true\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE \r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\nONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\nONLINE=FALSE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\nONLINE=maybe\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINEX=TRUE\r\n\f"),
    /* PAGES */
    F(H_PAGE "PAGES=0\r\n\f"),
    F(H_PAGE "PAGES=99999\r\n\f"),
    F(H_PAGE "PAGES=100000\r\n\f"),
    F(H_PAGE "PAGES=abc\r\n\f"),
    F(H_PAGE "PAGES=\r\n\f"),
    F(H_PAGE "PAGES=3\r\nPAGES=3\r\n\f"),
    F(H_PAGE "PAGES=3\r\nPAGES=4\r\n\f"),
    F(H_PAGE "PAGES=3\r\nPAGES=bad\r\n\f"),
    F(H_PAGE "PAGES=bad\r\nPAGES=3\r\n\f"),
    F(H_DEV "CODE=1\r\nPAGES=7\r\n\f"),
    /* RESULT */
    F(H_JOB "END\r\nRESULT=OK\r\n\f"),
    F(H_JOB "END\r\nRESULT=USER_CANCELED\r\n\f"),
    F(H_JOB "END\r\nRESULT=HOST_CANCELED\r\n\f"),
    F(H_JOB "END\r\nRESULT=RESOURCE_CANCELED\r\n\f"),
    F(H_JOB "END\r\nRESULT=WEIRD\r\n\f"),
    F(H_JOB "END\r\nRESULT=\r\n\f"),
    F(H_JOB "END\r\nRESULT=OK\r\nRESULT=OK\r\n\f"),
    F(H_JOB "END\r\nRESULT=OK\r\nRESULT=USER_CANCELED\r\n\f"),
    F(H_JOB "END\r\nRESULT=OK \r\n\f"),
    F(H_JOB "END\r\nRESULT=ok\r\n\f"),
    F(H_DEV "CODE=1\r\nRESULT=OK\r\n\f"),
    /* les deux formes de la phase de JOB */
    F("@PJL USTATUS JOB\r\n\f"),
    F("@PJL USTATUS JOB START\r\nSTART\r\n\f"),
    F("@PJL USTATUS JOB START\r\nEND\r\n\f"),
    F("@PJL USTATUS JOB END\r\nEND\r\nRESULT=OK\r\n\f"),
    F("@PJL USTATUS JOB FOO\r\nCODE=1\r\n\f"),
    F("@PJL USTATUS JOB \r\nEND\r\n\f"),
    F("@PJL USTATUS JOBS\r\nEND\r\n\f"),
    F("@PJL USTATUS JOB  END\r\nRESULT=OK\r\n\f"),
    F(H_JOB "NAME=\"x\"\r\nEND\r\nRESULT=OK\r\n\f"),
    F(H_JOB "START\r\nEND\r\n\f"),
    F(H_JOB "start\r\nPAGES=1\r\n\f"),
    F(H_JOB "END \r\n\f"),
    F(H_JOB "CANCELED\r\nCANCELED\r\n\f"),
    F(H_DEV "CODE=1\r\nSTART\r\n\f"),
    F(H_PAGE "END\r\n\f"),
    /* ECHO : le corps n'est jamais lu, le jeton est jugé sur l'en-tête */
    F("@PJL ECHO \r\n\f"),
    F("@PJL ECHO a\r\n\f"),
    F("@PJL ECHO a b\r\n\f"),
    F("@PJL ECHO a.b\r\n\f"),
    F("@PJL ECHO a\xff\r\n\f"),
    F("@PJL ECHO a\0b\r\n\f"),
    F("@PJL ECHO A_z-9\r\n\f"),
    F("@PJL ECHO tok\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"),
    F("@PJL ECHO tok\r\nRESULT=OK\r\n\f"),
    F("@PJL ECHO\r\n\f"),
    F("@PJL ECHOtok\r\n\f"),
    F("@PJL echo tok\r\n\f"),
    F("@PJL ECHO tok \r\n\f"),
    F("@PJL ECHO  tok\r\n\f"),
    F("@PJL ECHO tok\r\n@PJL ECHO tok2\r\n\f"),
    /* NAME= et DISPLAY= : jamais lus, même quand ils portent une clé */
    F(H_DEV "NAME=\"CODE=40021\"\r\nCODE=10209\r\n\f"),
    F(H_DEV "NAME=\"x\nCODE=40021\"\r\nCODE=10209\r\n\f"),
    F(H_DEV "NAME=\"x\r\nCODE=40021\"\r\nCODE=10209\r\n\f"),
    F(H_DEV "NAME=\"x\r\nCODE=40021\r\n\"\r\nCODE=10209\r\n\f"),
    F(H_DEV "DISPLAY=\"ONLINE=FALSE\"\r\nCODE=1\r\nONLINE=TRUE\r\n\f"),
    F(H_DEV "DISPLAY=\"x\rCODE=2\"\r\nCODE=1\r\n\f"),
    F(H_DEV "DISPLAY=\"x\r\r\nCODE=2\"\r\nCODE=1\r\n\f"),
    F(H_DEV "DISPLAY=\"a\fb\"\r\nCODE=1\r\n\f"),
    F(H_JOB "NAME=\"RESULT=OK\"\r\nEND\r\n\f"),
    F(H_JOB "NAME=\"\r\nEND\r\nRESULT=OK\r\n\"\r\n\f"),
    F(H_JOB "NAME=\"@PJL USTATUS DEVICE\"\r\nEND\r\nRESULT=OK\r\n\f"),
    F(H_DEV "NAME=\"\xff\xfe\x01\x7f\"\r\nCODE=3\r\n\f"),
    /* fin de ligne : CR LF exactement */
    F("@PJL USTATUS DEVICE\nCODE=1\r\n\f"),
    F("@PJL USTATUS DEVICE\rCODE=1\r\n\f"),
    F("@PJL USTATUS DEVICE\r\rCODE=1\r\n\f"),
    F("@PJL USTATUS DEVICE\r\r\nCODE=1\r\n\f"),
    F(H_DEV "CODE=1\nONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\r\nONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\rONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\n\r\n\r\nONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\n\r\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\n\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE"),
    F(H_DEV "CODE=1\r\n"),
    F("@PJL USTATUS DEVICE"),
    F("@PJL USTATUS DEVICE\r"),
    F("@PJL USTATUS DEVICE\r\n"),
    /* FF : hors trame, doublé, au milieu d'une ligne, en tête */
    F("\f"),
    F("\f\f\f"),
    F("\r\n\f"),
    F("abc\f"),
    F("abc\r\nCODE=1\r\n\f"),
    F(H_DEV "CODE=1\r\n\f\f"),
    F(H_DEV "CODE=1\r\n\f" H_DEV "CODE=2\r\n\f"),
    F(H_DEV "CODE=1\r\n\f" H_DEV "CODE=2\r\n\f" H_JOB "END\r\nRESULT=OK\r\n\f"),
    F(H_DEV "CODE=1\r\nONL\fINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\nxx\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\r\nxx\r\f"),
    /* un nouvel en-tête dans une trame abandonne la précédente */
    F(H_DEV "CODE=1\r\n" H_DEV "CODE=2\r\n\f"),
    F(H_DEV "CODE=1\r\n" H_JOB "END\r\nRESULT=OK\r\n\f"),
    F(H_JOB "END\r\n" H_PAGE "PAGES=2\r\n\f"),
    F(H_DEV "CODE=1\r\n@PJL ECHO tok\r\n\f"),
    F("@PJL ECHO tok\r\n" H_DEV "CODE=1\r\n\f"),
    F(H_DEV H_DEV H_DEV "CODE=1\r\n\f"),
    /* en-têtes qui n'en sont pas */
    F("@PJL USTATUS DEVICE \r\nCODE=1\r\n\f"),
    F("@PJL USTATUS  DEVICE\r\nCODE=1\r\n\f"),
    F(" @PJL USTATUS DEVICE\r\nCODE=1\r\n\f"),
    F("@pjl ustatus device\r\nCODE=1\r\n\f"),
    F("@PJL\r\nCODE=1\r\n\f"),
    F("@PJL \r\nCODE=1\r\n\f"),
    F("@PJL INFO STATUS \r\nCODE=1\r\n\f"),
    F("@PJL INFO PAGECOUNT\r\nCODE=1\r\n\f"),
    F("@PJL USTATUS\r\nCODE=1\r\n\f"),
    F("@PJL USTATUS PAGE \r\nPAGES=1\r\n\f"),
    F("PJL USTATUS DEVICE\r\nCODE=1\r\n\f"),
    /* 0x00 partout */
    F("\0\0\0\0"),
    F("@PJL USTATUS DEVICE\r\n\0\r\nCODE=1\r\n\f"),
    F("@PJL\0 USTATUS DEVICE\r\nCODE=1\r\n\f"),
    F(H_DEV "CODE=1\r\n\0\0\0\r\nONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=\0TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\nONLINE=TRUE\0\r\n\f"),
    F(H_DEV "\0CODE=1\r\n\f"),
    F(H_DEV "CODE=1\r\n\0\f"),
    F("\0@PJL USTATUS DEVICE\r\nCODE=1\r\n\f"),
    F(H_JOB "EN\0D\r\nRESULT=OK\r\n\f"),
    F(H_JOB "END\r\nRESULT=O\0K\r\n\f"),
    /* plusieurs trames de suite */
    F(H_INF "CODE=41102\r\nONLINE=FALSE\r\n\f" H_INF "CODE=10209\r\nONLINE=TRUE\r\n\f"),
    F(H_DEV "CODE=1\r\n\f" H_JOB "START\r\n\f" H_PAGE "PAGES=1\r\n\f" H_JOB "END\r\nRESULT=OK\r\nPAGES=1\r\n\f"),
    F("@PJL ECHO t1\r\n\f@PJL ECHO t2\r\n\f@PJL ECHO t3\r\n\f"),
    F("garbage\r\n" H_DEV "CODE=1\r\n\f" "garbage\r\n"),
};
#define N_LIT (sizeof LIT / sizeof LIT[0])

/* Les trames FABRIQUÉES (une boucle les écrit mieux qu'un littéral) : ids N_LIT.. */
enum { G_ECHO_TOKEN = 0, G_DIGITS, G_CODE_LINE_AT, G_LONG_LINE, G_LONG_ALL, G_LONG_HEADER, G_N };
#define G_ECHO_N 46u   /* jetons de 0 à 45 octets */
#define G_DIGITS_N 12u /* CODE= de 0 à 11 chiffres */
#define G_LINE_AT_N 8u /* CODE= en ligne 28 à 35 */
#define G_LONG_N 9u    /* lignes longues de 125 à 133 octets, avant un CODE= */
#define G_LONGALL_N 3u /* 31, 32, 33 lignes longues puis un CODE= */
#define G_HDR_N 6u     /* en-tête ECHO de 124 à 129 octets */
#define N_GEN (G_ECHO_N + G_DIGITS_N + G_LINE_AT_N + G_LONG_N + G_LONGALL_N + G_HDR_N)

static void put_n(dbuf *b, uint8_t c, size_t n)
{
    for (size_t i = 0; i < n; i++)
        dbuf_put(b, &c, 1);
}

static void put_lit(dbuf *b, const char *s)
{
    dbuf_put(b, s, strlen(s));
}

static void gen_frame(uint32_t id, dbuf *b)
{
    if (id < G_ECHO_N) { /* jeton de `id` octets, alphabet valide */
        put_lit(b, "@PJL ECHO ");
        static const char ALPHA[] = "0123456789abcdefABCDEF_-ghijklmnopqrstuvwxyzGHIJKLMNOPQRSTUVWXYZ";
        for (uint32_t i = 0; i < id; i++)
            dbuf_put(b, &ALPHA[i % (sizeof ALPHA - 1u)], 1);
        put_lit(b, "\r\n\f");
        return;
    }
    id -= G_ECHO_N;
    if (id < G_DIGITS_N) { /* CODE= de `id` chiffres : des 9 jusqu'à 5 chiffres (valide), des 0 au-delà (« 000000 » : trop de chiffres) */
        put_lit(b, H_DEV "CODE=");
        put_n(b, id <= 5u ? '9' : '0', id);
        put_lit(b, "\r\n\f");
        return;
    }
    id -= G_DIGITS_N;
    if (id < G_LINE_AT_N) { /* le CODE= est la ligne 28 + id : accepté jusqu'à la 32e, ignoré après */
        put_lit(b, H_DEV);
        for (uint32_t i = 1; i < 28u + id; i++)
            put_lit(b, "X=1\r\n");
        put_lit(b, "CODE=41102\r\nONLINE=FALSE\r\n\f");
        return;
    }
    id -= G_LINE_AT_N;
    if (id < G_LONG_N) { /* une ligne de 125 + id octets (CR LF exclus) avant le CODE= */
        put_lit(b, H_DEV "NAME=");
        put_n(b, 'x', 120u + id);
        put_lit(b, "\r\nCODE=41102\r\n\f");
        return;
    }
    id -= G_LONG_N;
    if (id < G_LONGALL_N) { /* 31 + id lignes jetées (129 octets), puis CODE= : les lignes jetées comptent dans les 32 */
        put_lit(b, H_DEV);
        for (uint32_t i = 0; i < 31u + id; i++) {
            put_lit(b, "NAME=");
            put_n(b, 'x', 124);
            put_lit(b, "\r\n");
        }
        put_lit(b, "CODE=41102\r\n\f");
        return;
    }
    id -= G_LONGALL_N;
    /* en-tête ECHO de 124 + id octets : un jeton de 114 + id octets (donc trop long) ; à 129 octets l'en-tête est jeté */
    put_lit(b, "@PJL ECHO ");
    put_n(b, 'a', 114u + id);
    put_lit(b, "\r\nCODE=41102\r\n\f");
}

#define N_FRAMES (N_LIT + N_GEN)

static void frame_bytes(uint32_t f, dbuf *b)
{
    if (f < N_LIT)
        dbuf_put(b, LIT[f].p, LIT[f].n);
    else
        gen_frame(f - (uint32_t)N_LIT, b);
}

/* ---- le tirage ---- */

static const char *const DICT[] = {"@PJL USTATUS DEVICE\r\n", "@PJL USTATUS JOB\r\n", "@PJL USTATUS PAGE\r\n", "@PJL INFO STATUS\r\n",
                                   "@PJL ECHO ",  "CODE=",    "ONLINE=TRUE\r\n", "ONLINE=FALSE\r\n", "RESULT=OK\r\n", "END\r\n",
                                   "CANCELED\r\n", "START\r\n", "\r\n",           "\f",             "\"",           "41102",
                                   "40021",        "99999",    "NAME=\"",         "DISPLAY=\"",      "PAGES=",       "\r"};
#define NDICT (sizeof DICT / sizeof DICT[0])

static void gen_number(fz_rng *r, dbuf *b)
{
    static const char *const FIXED[] = {"0",     "1",      "41102", "40021", "10209",  "99999", "100000", "00041", "000041", "",
                                        "+1",    "-1",     "1 2",   " 12",   "12 ",    "0x10",  "1e3",    "abc",   "\xd9\xa1", "4294967295"};
    char tmp[32];
    switch (fz_below(r, 6)) {
    case 0:
        (void)snprintf(tmp, sizeof tmp, "%u", fz_below(r, 100000));
        put_lit(b, tmp);
        break;
    case 1:
        (void)snprintf(tmp, sizeof tmp, "%u", fz_interesting(r) % 100001u);
        put_lit(b, tmp);
        break;
    case 2:
        (void)snprintf(tmp, sizeof tmp, "%0*u", (int)(1u + fz_below(r, 8)), fz_below(r, 100000));
        put_lit(b, tmp);
        break;
    default:
        put_lit(b, FIXED[fz_below(r, sizeof FIXED / sizeof FIXED[0])]);
        break;
    }
}

/* Ce que l'imprimante peut mettre de libre dans NAME= et DISPLAY= : jamais lu. */
static void gen_payload(fz_rng *r, dbuf *b)
{
    static const char *const BITS[] = {"CODE=40021", "x\nCODE=40021", "x\r\nCODE=40021", "ONLINE=FALSE", "RESULT=OK", "\"Normal\"",
                                       "\r",         "\r\r\n",        "\xff\xfe",        "\t",           "@PJL ECHO x", "\r\nCODE=41102",
                                       "\r\nRESULT=OK\r\n", "\fCODE=1", "hello",        "\x7f"};
    const unsigned k = fz_below(r, 4);
    for (unsigned i = 0; i < k; i++) {
        if (fz_chance(r, 85))
            put_lit(b, BITS[fz_below(r, sizeof BITS / sizeof BITS[0])]);
        else {
            const uint8_t c = (uint8_t)fz_next(r);
            dbuf_put(b, &c, 1);
        }
    }
}

static void gen_line(fz_rng *r, dbuf *b)
{
    switch (fz_below(r, 24)) {
    case 0:
    case 1:
    case 2:
    case 3:
        put_lit(b, "CODE=");
        gen_number(r, b);
        break;
    case 4:
    case 5: {
        static const char *const O[] = {"TRUE", "FALSE", "true", "", "TRUE ", "maybe"};
        put_lit(b, "ONLINE=");
        put_lit(b, O[fz_below(r, fz_chance(r, 70) ? 2u : sizeof O / sizeof O[0])]);
        break;
    }
    case 6:
    case 7:
        put_lit(b, "PAGES=");
        gen_number(r, b);
        break;
    case 8:
    case 9: {
        static const char *const V[] = {"OK", "USER_CANCELED", "HOST_CANCELED", "RESOURCE_CANCELED", "WEIRD", "", "ok", "OK "};
        put_lit(b, "RESULT=");
        put_lit(b, V[fz_below(r, fz_chance(r, 75) ? 4u : sizeof V / sizeof V[0])]);
        break;
    }
    case 10:
    case 11: {
        static const char *const V[] = {"START", "END", "CANCELED", "start", "END ", "FOO", ""};
        put_lit(b, V[fz_below(r, sizeof V / sizeof V[0])]);
        break;
    }
    case 12:
    case 13:
        put_lit(b, "NAME=\"");
        gen_payload(r, b);
        put_lit(b, "\"");
        break;
    case 14:
    case 15:
        put_lit(b, "DISPLAY=\"");
        gen_payload(r, b);
        put_lit(b, "\"");
        break;
    case 16: { /* une ligne longue, autour de 128 */
        static const uint32_t L[] = {120, 126, 127, 128, 129, 130, 140, 300};
        put_lit(b, fz_chance(r, 50) ? "NAME=" : "CODE=1");
        put_n(b, 'x', L[fz_below(r, sizeof L / sizeof L[0])]);
        break;
    }
    case 17:
        break; /* ligne vide */
    case 18: { /* du bruit */
        const unsigned k = fz_below(r, 30);
        for (unsigned i = 0; i < k; i++) {
            uint8_t c = (uint8_t)fz_next(r);
            if (c == '\f' && !fz_chance(r, 10))
                c = 'f';
            dbuf_put(b, &c, 1);
        }
        break;
    }
    case 19: {
        static const char *const V[] = {"code=1", " CODE=1", "CODE =1", "XCODE=1", "ONLINE", "RESULT", "CODE", "PAGES", "\tCODE=1", "CODE=1;"};
        put_lit(b, V[fz_below(r, sizeof V / sizeof V[0])]);
        break;
    }
    case 20: {
        static const char *const V[] = {"@PJL USTATUS DEVICE", "@PJL USTATUS PAGE", "@PJL USTATUS JOB", "@PJL INFO STATUS", "@PJL ECHO tok"};
        put_lit(b, V[fz_below(r, sizeof V / sizeof V[0])]);
        break;
    }
    case 21: {
        put_lit(b, "CODE=4");
        const uint8_t z = 0;
        dbuf_put(b, &z, 1);
        put_lit(b, "1");
        break;
    }
    default:
        gen_number(r, b); /* un nombre nu */
        break;
    }
}

static void gen_one_frame(fz_rng *r, dbuf *b)
{
    switch (fz_below(r, 14)) {
    case 0:
    case 1:
    case 2:
        put_lit(b, H_DEV);
        break;
    case 3:
    case 4:
        put_lit(b, H_INF);
        break;
    case 5:
        put_lit(b, H_PAGE);
        break;
    case 6:
    case 7: {
        static const char *const V[] = {"@PJL USTATUS JOB\r\n", "@PJL USTATUS JOB START\r\n", "@PJL USTATUS JOB END\r\n",
                                        "@PJL USTATUS JOB CANCELED\r\n", "@PJL USTATUS JOB FOO\r\n"};
        put_lit(b, V[fz_below(r, sizeof V / sizeof V[0])]);
        break;
    }
    case 8:
    case 9: {
        static const uint32_t L[] = {0, 1, 2, 12, 39, 40, 41, 42, 100};
        put_lit(b, "@PJL ECHO ");
        const uint32_t n = L[fz_below(r, sizeof L / sizeof L[0])];
        for (uint32_t i = 0; i < n; i++) {
            static const char A[] = "0123456789abcdefABCDEF_-";
            uint8_t c = (uint8_t)A[fz_below(r, sizeof A - 1u)];
            if (fz_chance(r, 3))
                c = (uint8_t)" .\xff\"/:"[fz_below(r, 6)]; /* hors alphabet */
            dbuf_put(b, &c, 1);
        }
        break;
    }
    case 10:
        put_lit(b, "@PJL INFO PAGECOUNT\r\n");
        break;
    case 11:
        put_lit(b, "@PJL USTATUS");
        break;
    default:
        put_lit(b, fz_chance(r, 50) ? "garbage" : "@PJL");
        break;
    }
    /* la fin de l'en-tête : CR LF presque toujours (l'en-tête ci-dessus n'a pas toujours la sienne) */
    {
        const size_t have = b->len >= 2u && b->p[b->len - 2u] == '\r' && b->p[b->len - 1u] == '\n';
        if (!have) {
            const uint32_t t = fz_below(r, 100);
            put_lit(b, t < 88 ? "\r\n" : t < 92 ? "\n" : t < 95 ? "\r" : t < 97 ? "\r\r\n" : "");
        }
    }
    unsigned lines = fz_chance(r, 8) ? 28u + fz_below(r, 10) : fz_below(r, 7);
    for (unsigned i = 0; i < lines; i++) {
        gen_line(r, b);
        const uint32_t t = fz_below(r, 100);
        put_lit(b, t < 88 ? "\r\n" : t < 92 ? "\n" : t < 95 ? "\r" : t < 97 ? "\r\r\n" : "");
    }
    const uint32_t e = fz_below(r, 100);
    put_lit(b, e < 88 ? "\f" : e < 92 ? "" : e < 95 ? "\f\f" : "\r\f");
}

#define STREAM_MAX 16384u

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    fz_rng r;
    dbuf s = {0};
    unsigned plan;
    if (idx < (uint64_t)N_FRAMES * SP_N) {
        frame_bytes((uint32_t)(idx / SP_N), &s);
        plan = (unsigned)(idx % SP_N);
        fz_seed_case(&r, seed, idx);
    } else {
        fz_seed_case(&r, seed, idx);
        if (fz_chance(&r, 10))
            put_lit(&s, "\r\njunk\r\n");
        const unsigned frames = 1u + fz_below(&r, fz_chance(&r, 15) ? 4u : 2u);
        for (unsigned i = 0; i < frames; i++)
            gen_one_frame(&r, &s);
        if (s.len > STREAM_MAX)
            s.len = STREAM_MAX;
        if (fz_chance(&r, 30)) { /* mutations de tout le flux */
            size_t len = s.len;
            dbuf_reserve(&s, 64);
            fz_mutate(&r, s.p, &len, s.cap, DICT, NDICT);
            s.len = len;
        }
        if (fz_chance(&r, 5) && s.len > 0) { /* 0x00 partout */
            const unsigned k = 1u + fz_below(&r, 6);
            for (unsigned i = 0; i < k; i++)
                s.p[fz_below(&r, (uint32_t)s.len)] = 0;
        }
        plan = fz_below(&r, SP_N);
    }
    emit_split(in, s.p, s.len, plan, &r);
    free(s.p);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"ustatus", oracle, cas};
    return diff_main(argc, argv, &m);
}
