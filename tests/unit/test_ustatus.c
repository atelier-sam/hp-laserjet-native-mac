/* Analyseur des trames USTATUS / INFO STATUS (src/ustatus.c). Le canal retour est une entrée non fiable : la plupart des cas
 * ici sont hostiles (titre piégé, ligne sans fin, valeurs illisibles, octets quelconques). Chaque test se joue aussi coupé
 * en morceaux : la sortie ne dépend jamais du découpage. */
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "test.h"
#include "ustatus.h"

#define MAXEV 64

typedef struct {
    m12w_ustatus_event ev[MAXEV];
    size_t n;
} rec;

static void sink(const m12w_ustatus_event *e, void *ctx)
{
    rec *r = ctx;
    if (r->n < MAXEV)
        r->ev[r->n] = *e;
    r->n++;
}

/* Nourrit un analyseur neuf avec `n` octets, par morceaux de `chunk` octets (0 = tout d'un bloc). */
static void run(rec *r, m12w_ustatus_counters *cnt, const void *data, size_t n, size_t chunk)
{
    m12w_ustatus u;
    memset(r, 0, sizeof *r);
    m12w_ustatus_init(&u, sink, r);
    const uint8_t *p = data;
    if (chunk == 0)
        chunk = n > 0 ? n : 1;
    for (size_t off = 0; off < n; off += chunk)
        m12w_ustatus_feed(&u, p + off, n - off < chunk ? n - off : chunk);
    if (cnt != NULL)
        *cnt = u.count;
}

#define LIT(s) (s), (sizeof(s) - 1u)

/* Les champs un par un : un échec dit la ligne du test, pas celle de l'assistant. */
#define EXPECT_EV(r, i, K, HC, C, O, P, R, PG)                                                                      \
    do {                                                                                                            \
        CHECK((r).n > (i));                                                                                         \
        if ((r).n > (i) && (i) < MAXEV) {                                                                           \
            CHECK_EQ((r).ev[(i)].kind, (K));                                                                        \
            CHECK_EQ((r).ev[(i)].has_code, (HC));                                                                   \
            CHECK_EQ((r).ev[(i)].code, (C));                                                                        \
            CHECK_EQ((r).ev[(i)].online, (O));                                                                      \
            CHECK_EQ((r).ev[(i)].job_phase, (P));                                                                   \
            CHECK_EQ((r).ev[(i)].result, (R));                                                                      \
            CHECK_EQ((r).ev[(i)].pages, (PG));                                                                      \
        }                                                                                                           \
    } while (0)

#define EXPECT_COUNT(c, F, M, D)                                                                                    \
    do {                                                                                                            \
        CHECK_EQ((c).frames, (F));                                                                                  \
        CHECK_EQ((c).malformed, (M));                                                                               \
        CHECK_EQ((c).discarded_lines, (D));                                                                         \
    } while (0)

#define NONE_PHASE M12W_USTATUS_PHASE_NONE
#define NONE_RESULT M12W_USTATUS_RESULT_NONE
#define UNK M12W_USTATUS_ONLINE_UNKNOWN
#define ON_T M12W_USTATUS_ONLINE_TRUE
#define ON_F M12W_USTATUS_ONLINE_FALSE

/* Trames de référence. REAL_41102 est l'enregistrement exact de la vraie imprimante (63 octets : retour2.bin, réponse à
 * @PJL INFO STATUS après un travail, 26/10) ; les autres suivent le MÊME format, avec les codes mesurés au repos (10209,
 * ONLINE=TRUE) ou repris de la table HP (10001) : seul 41102 est un enregistrement octet pour octet. */
#define REAL_41102 "@PJL INFO STATUS\r\nCODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\f"
#define REAL_10209 "@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"Normal\"\r\nONLINE=TRUE\r\n\f"
#define DEV_10001 "@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"Pret\"\r\nONLINE=TRUE\r\n\f"
#define DEV_40021 "@PJL USTATUS DEVICE\r\nCODE=40021\r\nDISPLAY=\"Porte ouverte\"\r\nONLINE=FALSE\r\n\f"
#define JOB_END "@PJL USTATUS JOB END\r\nNAME=\"essai\"\r\nPAGES=2\r\nRESULT=OK\r\n\f"
/* La réponse RÉELLE à `@PJL ECHO m12w-jeton-0001` (tests/unit/retour-reel/echo-jeton-avec-pagecount-perime.bin, 55 octets) : un
 * PAGECOUNT périmé d'une session précédente, puis l'écho (CR LF puis FF). */
#define REAL_ECHO_CAPTURE "@PJL INFO PAGECOUNT\r\n427\r\n\f@PJL ECHO m12w-jeton-0001\r\n\f"

static void real_frames(void)
{
    rec r;
    m12w_ustatus_counters c;

    CHECK_EQ(sizeof(REAL_41102) - 1u, 63u);
    run(&r, &c, LIT(REAL_41102), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 1u, 0u, 0u);

    run(&r, &c, LIT(REAL_10209), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 10209u, ON_T, NONE_PHASE, NONE_RESULT, -1);

    run(&r, &c, LIT(DEV_10001), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 10001u, ON_T, NONE_PHASE, NONE_RESULT, -1);

    run(&r, &c, LIT(DEV_40021), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 40021u, ON_F, NONE_PHASE, NONE_RESULT, -1);

    /* le canal bavard de tests/e2e/test_robust.py : 40 trames d'un bloc */
    char many[40 * sizeof(DEV_10001)];
    size_t len = 0;
    for (int i = 0; i < 40; i++) {
        memcpy(many + len, DEV_10001, sizeof(DEV_10001) - 1u);
        len += sizeof(DEV_10001) - 1u;
    }
    run(&r, &c, many, len, 0);
    CHECK_EQ(r.n, 40);
    EXPECT_COUNT(c, 40u, 0u, 0u);
}

/* La sortie ne dépend pas du découpage : un octet à la fois, par morceaux, et coupé en DEUX à chaque position d'octet. */
static int rec_same(const rec *a, const rec *b)
{
    if (a->n != b->n)
        return 0;
    for (size_t i = 0; i < a->n && i < MAXEV; i++) {
        const m12w_ustatus_event *x = &a->ev[i], *y = &b->ev[i];
        if (x->kind != y->kind || x->has_code != y->has_code || x->code != y->code || x->online != y->online ||
            x->job_phase != y->job_phase || x->result != y->result || x->pages != y->pages ||
            strcmp(x->token, y->token) != 0)
            return 0;
    }
    return 1;
}

static int cnt_same(const m12w_ustatus_counters *a, const m12w_ustatus_counters *b)
{
    return a->frames == b->frames && a->malformed == b->malformed && a->discarded_lines == b->discarded_lines;
}

static void chunk_independent(const void *data, size_t n)
{
    rec ref, got;
    m12w_ustatus_counters cref, cgot;
    run(&ref, &cref, data, n, 0);
    static const size_t CHUNKS[] = {1, 2, 3, 5, 7, 13, 64, 127, 128, 129, 1000};
    for (size_t k = 0; k < sizeof CHUNKS / sizeof CHUNKS[0]; k++) {
        run(&got, &cgot, data, n, CHUNKS[k]);
        CHECK(rec_same(&ref, &got) && cnt_same(&cref, &cgot));
    }
    /* coupé en deux à CHAQUE position (y compris 0 et n), au milieu d'un CR LF, d'un en-tête, d'une valeur */
    const uint8_t *p = data;
    for (size_t cut = 0; cut <= n; cut++) {
        rec r;
        m12w_ustatus u;
        memset(&r, 0, sizeof r);
        m12w_ustatus_init(&u, sink, &r);
        m12w_ustatus_feed(&u, p, cut);
        m12w_ustatus_feed(&u, p + cut, n - cut);
        CHECK(rec_same(&ref, &r) && cnt_same(&cref, &u.count));
    }
}

static void chunking(void)
{
    /* de vraies trames, des trames hostiles, plusieurs à la suite, du bruit : tout ce que les autres tests produisent */
    chunk_independent(LIT(REAL_41102));
    chunk_independent(LIT(REAL_10209 DEV_10001 DEV_40021 JOB_END));
    chunk_independent(LIT("\f\f@PJL ECHO x\r\n" REAL_41102 "junk\r\n\f" DEV_40021));
    chunk_independent(LIT(REAL_ECHO_CAPTURE));
    chunk_independent(LIT(REAL_ECHO_CAPTURE REAL_41102 "@PJL ECHO 1a2b-3c4d\r\nCODE=40021\r\nONLINE=FALSE\r\n\f" DEV_10001));
    chunk_independent(LIT("@PJL ECHO abc\r\n@PJL ECHO def\r\n\f"));            /* l'en-tête suivant abandonne le premier */
    chunk_independent(LIT("@PJL ECHO \r\n\f@PJL ECHO a b\r\n\f@PJL ECHO\r\n\f"));  /* jeton vide, avec espace, sans espace */
    chunk_independent(LIT("@PJL USTATUS DEVICE\r\nCODE=40021\r\n" REAL_41102));        /* trame abandonnée par un nouvel en-tête */
    chunk_independent(LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=40021\r\nONLINE=TRUE\r\n\f")); /* ambiguë */
    chunk_independent(LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\rONLINE=TRUE\r\n\f"));  /* CR CR, CR seul */
    chunk_independent(LIT("@PJL USTATUS DEVICE\r\nCODE=41\n102\r\nCODE=41102\r\n\f"));  /* LF seul */
    chunk_independent(LIT("@PJL INFO STATUS\0\r\nCODE=41102\r\n\f\0\xff\x80\r\n"));
    chunk_independent(LIT("@PJL USTATUS JOB\r\nEND\r\nNAME=\"x CODE=40021\"\r\nPAGES=7\r\nRESULT=OK\r\n\f"));
    chunk_independent(LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=TRU\f"));         /* ligne coupée par le FF */

    char big[600];
    size_t n = (size_t)snprintf(big, sizeof big, "@PJL USTATUS DEVICE\r\n");
    memset(big + n, 'x', 300); /* ligne au-delà du plafond */
    n += 300;
    n += (size_t)snprintf(big + n, sizeof big - n, "\r\nCODE=41102\r\nONLINE=FALSE\r\n\f");
    chunk_independent(big, n);
}

static void two_frames_in_one_read(void)
{
    rec r;
    m12w_ustatus_counters c;
    run(&r, &c, LIT(REAL_41102 DEV_40021), 0);
    CHECK_EQ(r.n, 2);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_EV(r, 1, M12W_USTATUS_DEVICE, 1, 40021u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 2u, 0u, 0u);

    /* une trame complète, puis le début d'une autre : seule la première sort, la seconde attend son FF */
    run(&r, &c, LIT(REAL_41102 "@PJL USTATUS DEVICE\r\nCODE=40021\r\nONLINE=FALSE\r\n"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_COUNT(c, 1u, 0u, 0u);

    /* un état ne déteint pas sur la trame suivante : ONLINE, PAGES, RESULT repartent de zéro */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\nPAGES=3\r\nRESULT=OK\r\n\f"
                    "@PJL INFO STATUS\r\nCODE=10209\r\n\f"),
        0);
    CHECK_EQ(r.n, 2);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 41102u, ON_F, NONE_PHASE, M12W_USTATUS_RESULT_OK, 3);
    EXPECT_EV(r, 1, M12W_USTATUS_INFO_STATUS, 1, 10209u, UNK, NONE_PHASE, NONE_RESULT, -1);
}

/* Une trame rejetée (ambiguë, illisible, sans code) ne laisse rien derrière elle : la suivante se lit comme si elle était seule. */
static void a_rejected_frame_leaves_nothing_behind(void)
{
    static const char *const BAD_FRAMES[] = {
        "@PJL USTATUS DEVICE\r\nCODE=1\r\nCODE=2\r\n\f",           /* CODE ambigu */
        "@PJL USTATUS DEVICE\r\nCODE=zz\r\n\f",                    /* CODE illisible */
        "@PJL USTATUS DEVICE\r\nONLINE=TRUE\r\nONLINE=FALSE\r\n\f", /* ONLINE ambigu */
        "@PJL USTATUS DEVICE\r\nONLINE=TRUE\r\n\f",                /* aucun CODE */
        "@PJL USTATUS JOB\r\nRESULT=OK\r\nRESULT=USER_CANCELED\r\n\f",
        "@PJL USTATUS JOB START\r\nEND\r\n\f",                    /* phases contradictoires */
        "@PJL USTATUS DEVICE\r\nCODE=1\r\n@PJL USTATUS DEVICE\r\nCODE=2\r\n", /* abandonnée, puis abandonnée par le FF qui suit */
    };
    for (size_t i = 0; i < sizeof BAD_FRAMES / sizeof BAD_FRAMES[0]; i++) {
        char buf[512];
        const int n = snprintf(buf, sizeof buf, "%s%s", BAD_FRAMES[i], REAL_41102);
        rec r;
        m12w_ustatus_counters c;
        run(&r, &c, buf, (size_t)n, 0);
        CHECK(r.n >= 1);
        if (r.n >= 1)
            EXPECT_EV(r, r.n - 1, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
        CHECK(c.malformed >= 1);
    }
}

static void ff_closes_the_frame(void)
{
    rec r;
    m12w_ustatus u;
    memset(&r, 0, sizeof r);
    m12w_ustatus_init(&u, sink, &r);

    /* FF absent : rien ne sort, la trame attend */
    m12w_ustatus_feed(&u, LIT("@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\r\n"));
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(u.count, 0u, 0u, 0u);
    /* … puis FF présent : elle sort */
    m12w_ustatus_feed(&u, LIT("\f"));
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    /* un second FF juste après : hors trame, ignoré */
    m12w_ustatus_feed(&u, LIT("\f\f\f"));
    CHECK_EQ(r.n, 1);
    EXPECT_COUNT(u.count, 1u, 0u, 0u);

    /* un FF hors trame ne casse rien et ne compte pour rien */
    rec r2;
    m12w_ustatus_counters c;
    run(&r2, &c, LIT("\f\f" REAL_41102), 0);
    CHECK_EQ(r2.n, 1);
    EXPECT_COUNT(c, 1u, 0u, 0u);

    /* un nouvel en-tête avant le FF abandonne la trame en cours : une trame malformée, la seconde sort */
    run(&r2, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=40021\r\nONLINE=FALSE\r\n" REAL_41102), 0);
    CHECK_EQ(r2.n, 1);
    EXPECT_EV(r2, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 1u, 1u, 0u);

    /* la dernière ligne n'a pas son CR LF : ce n'est pas une ligne, elle est jetée (et comptée), la trame sort sans elle */
    run(&r2, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\f"), 0);
    CHECK_EQ(r2.n, 1);
    EXPECT_EV(r2, 0, M12W_USTATUS_DEVICE, 1, 41102u, UNK, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 1u, 0u, 1u);
    /* même chose pour un CR final sans LF */
    run(&r2, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\f"), 0);
    EXPECT_EV(r2, 0, M12W_USTATUS_DEVICE, 1, 41102u, UNK, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 1u, 0u, 1u);
}

static void garbage_outside_frames(void)
{
    rec r;
    m12w_ustatus_counters c;

    /* des lignes `CODE=` hors de toute trame ne sont pas un état */
    run(&r, &c, LIT("CODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 0u, 0u);

    /* @PJL inconnus et octets parasites : ignorés jusqu'au prochain en-tête reconnu, sans compter de trame malformée */
    run(&r, &c, LIT("bruit\r\n@PJL COMMENT x\r\n@PJL USTATUS FOO\r\nCODE=40021\r\nONLINE=FALSE\r\n\f" REAL_41102), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 1u, 0u, 0u);

    /* un @PJL inconnu DANS une trame n'en défait pas la forme : ignoré comme n'importe quel champ inconnu */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\n@PJL COMMENT x\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);

    /* en-têtes presque justes : aucun ne démarre une trame */
    static const char *const NOT_HEADERS[] = {
        " @PJL INFO STATUS",     "@pjl info status",    "@PJL INFO STATUS ",     "@PJL INFO  STATUS",    "@PJL INFO STATUSX",
        "@PJL USTATUS DEVICEX",  "@PJL USTATUS DEVICE ", "@PJL USTATUS PAGEX",   "@PJL USTATUS JOBX",    "@PJL USTATUS JOB FOO",
        "@PJL USTATUS JOB  END", "@PJL USTATUS JOB END ", "@PJL USTATUS",        "@PJL",                  "PJL INFO STATUS",
        "@PJL INFO STATUS=1",    "x@PJL INFO STATUS",   "@PJL USTATUS JOB end",  "\x1b%-12345X@PJL INFO STATUS",
    };
    for (size_t i = 0; i < sizeof NOT_HEADERS / sizeof NOT_HEADERS[0]; i++) {
        char buf[256];
        const int n = snprintf(buf, sizeof buf, "%s\r\nCODE=41102\r\nONLINE=FALSE\r\n\f", NOT_HEADERS[i]);
        run(&r, &c, buf, (size_t)n, 0);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 0u, 0u);
    }

    /* les quatre en-têtes, et les trois phases de JOB sur la ligne d'en-tête */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=1\r\n\f@PJL INFO STATUS\r\nCODE=2\r\n\f@PJL USTATUS JOB\r\n\f@PJL USTATUS PAGE\r\n\f"),
        0);
    CHECK_EQ(r.n, 4);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 1u, UNK, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_EV(r, 1, M12W_USTATUS_INFO_STATUS, 1, 2u, UNK, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_EV(r, 2, M12W_USTATUS_JOB, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_EV(r, 3, M12W_USTATUS_PAGE, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL USTATUS JOB START\r\n\f@PJL USTATUS JOB END\r\n\f@PJL USTATUS JOB CANCELED\r\n\f"), 0);
    CHECK_EQ(r.n, 3);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_START, NONE_RESULT, -1);
    EXPECT_EV(r, 1, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, NONE_RESULT, -1);
    EXPECT_EV(r, 2, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_CANCELED, NONE_RESULT, -1);
}

/* `CODE=<value>` dans une trame DEVICE : 1 à 5 chiffres, rien d'autre. */
static void code_case(const char *value, int ok, unsigned want)
{
    char buf[256];
    const int n = snprintf(buf, sizeof buf, "@PJL USTATUS DEVICE\r\nCODE=%s\r\nONLINE=TRUE\r\n\f", value);
    rec r;
    m12w_ustatus_counters c;
    run(&r, &c, buf, (size_t)n, 0);
    if (ok) {
        CHECK_EQ(r.n, 1);
        EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, want, ON_T, NONE_PHASE, NONE_RESULT, -1);
        EXPECT_COUNT(c, 1u, 0u, 0u);
    } else {
        if (r.n != 0)
            fprintf(stderr, "CODE=%s accepté à tort\n", value);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 1u, 0u);
    }
}

static void code_values(void)
{
    code_case("0", 1, 0u);
    code_case("7", 1, 7u);
    code_case("41102", 1, 41102u);
    code_case("99999", 1, 99999u);
    code_case("00041", 1, 41u); /* 5 caractères : zéros en tête permis */
    code_case("00000", 1, 0u);
    code_case("100000", 0, 0u);        /* > 99999 */
    code_case("000041", 0, 0u);        /* zéros en tête au-delà de 5 caractères */
    code_case("0000000", 0, 0u);
    code_case("", 0, 0u);              /* vide */
    code_case("-1", 0, 0u);            /* négatif */
    code_case("-0", 0, 0u);
    code_case("+1", 0, 0u);
    code_case("4x", 0, 0u);
    code_case("x4", 0, 0u);
    code_case("abc", 0, 0u);
    code_case(" 41", 0, 0u);
    code_case("41 ", 0, 0u);
    code_case("4 1", 0, 0u);
    code_case("41\t", 0, 0u);
    code_case("0x29", 0, 0u);
    code_case("4.1", 0, 0u);
    code_case("4e3", 0, 0u);
    code_case("4294967296", 0, 0u);    /* 2^32 : un strtoul 32 bits le ferait boucler à 0 */
    code_case("18446744073709551616", 0, 0u);
    code_case("99999999999999999999", 0, 0u);
    code_case("\xef\xbc\x94\xef\xbc\x91", 0, 0u); /* chiffres pleine largeur (UTF-8) */
    code_case("\xd9\xa4\xd9\xa1", 0, 0u);         /* chiffres arabes */

    rec r;
    m12w_ustatus_counters c;
    /* octets 0x00 et 8 bits dans la valeur */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\0\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=4\0" "1\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41\xff\r\n\f"), 0);
    CHECK_EQ(r.n, 0);

    /* `CODE=` répété à l'identique : accepté, y compris écrit autrement (41 et 00041 sont le même nombre) */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41\r\nCODE=00041\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 41u, UNK, NONE_PHASE, NONE_RESULT, -1);
    /* répété avec une AUTRE valeur : la trame est rejetée, aucun état fabriqué ; dans les deux ordres */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=40021\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=40021\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    /* une valeur valide puis une illisible, ou l'inverse : rejetée aussi */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=abc\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=abc\r\nCODE=41102\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    /* sans aucune ligne CODE : une trame d'état sans code ne dit rien */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    run(&r, &c, LIT("@PJL INFO STATUS\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
}

static void online_values(void)
{
    rec r;
    m12w_ustatus_counters c;
    run(&r, &c, LIT("@PJL INFO STATUS\r\nCODE=1\r\nONLINE=TRUE\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 1u, ON_T, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL INFO STATUS\r\nCODE=1\r\nONLINE=FALSE\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 1u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL INFO STATUS\r\nCODE=1\r\nONLINE=TRUE\r\nONLINE=TRUE\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 1u, ON_T, NONE_PHASE, NONE_RESULT, -1);
    /* absent : inconnu, la trame sort quand même */
    run(&r, &c, LIT("@PJL INFO STATUS\r\nCODE=1\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 1u, UNK, NONE_PHASE, NONE_RESULT, -1);
    /* ambiguë ou illisible : trame rejetée */
    static const char *const BAD[] = {"ONLINE=TRUE\r\nONLINE=FALSE", "ONLINE=FALSE\r\nONLINE=TRUE", "ONLINE=true", "ONLINE=False",
                                      "ONLINE=",                      "ONLINE=TRUE ",              "ONLINE= TRUE", "ONLINE=1",
                                      "ONLINE=TRUEX",                 "ONLINE=TRUE\r\nONLINE=x"};
    for (size_t i = 0; i < sizeof BAD / sizeof BAD[0]; i++) {
        char buf[256];
        const int n = snprintf(buf, sizeof buf, "@PJL INFO STATUS\r\nCODE=1\r\n%s\r\n\f", BAD[i]);
        run(&r, &c, buf, (size_t)n, 0);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 1u, 0u);
    }
}

/* Audit, exigence 1 : NAME= est le titre de l'utilisateur, DISPLAY= un texte libre. Rien de ce qu'ils contiennent ne devient
 * un état, quelle que soit la forme du piège. */
static void hostile_titles(void)
{
    rec r;
    m12w_ustatus_counters c;

    /* le titre contient un CODE= : aucune ligne ne COMMENCE par CODE=, donc aucun état ; la trame JOB sort sans code */
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nEND\r\nNAME=\"x CODE=40021\"\r\nPAGES=1\r\nRESULT=OK\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, 1);
    /* titre qui finit par une barre oblique inverse : pas de séquence d'échappement qui avale la fin de ligne */
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nEND\r\nNAME=\"x\\\"\r\nPAGES=1\r\nRESULT=OK\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, 1);
    /* titre qui contient ONLINE=FALSE, RESULT=… et PAGES=… au milieu */
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nSTART\r\nNAME=\"ONLINE=FALSE RESULT=USER_CANCELED PAGES=9 CODE=50003\"\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_START, NONE_RESULT, -1);
    /* titre qui contient un en-tête : ne démarre pas de trame, n'abandonne pas la trame en cours */
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nEND\r\nNAME=\"@PJL USTATUS DEVICE\"\r\nRESULT=OK\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, -1);
    EXPECT_COUNT(c, 1u, 0u, 0u);

    /* le piège le plus court : la clé suit le guillemet, sans espace */
    run(&r, &c, LIT("@PJL INFO STATUS\r\nNAME=\"CODE=40021\"\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    run(&r, &c, LIT("@PJL INFO STATUS\r\nNAME=\"ONLINE=FALSE\"\r\nCODE=10209\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 10209u, UNK, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nDISPLAY=\"RESULT=OK\"\r\nNAME=\"PAGES=5\"\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, NONE_RESULT, -1);

    /* un CR qui n'est pas suivi de LF est du CONTENU : il n'est ni retiré ni compté comme fin de ligne, donc il ne peut pas
     * « réparer » une valeur illisible */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=4\r1102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\r\n\f"), 0);
    CHECK_EQ(r.n, 0); /* « FALSE\r » n'est pas « FALSE » : illisible, la trame entière est rejetée */
    EXPECT_COUNT(c, 0u, 1u, 0u);

    /* une trame d'ÉTAT dont le seul CODE est dans un NAME ou un DISPLAY : sans code, donc rejetée, aucun état */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nNAME=\"x CODE=40021\"\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    run(&r, &c, LIT("@PJL INFO STATUS\r\nDISPLAY=\"CODE=40021\"\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    /* … et avec un vrai CODE ailleurs, c'est lui qui compte, pas celui du titre */
    run(&r, &c, LIT("@PJL INFO STATUS\r\nDISPLAY=\"CODE=40021 ONLINE=TRUE\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL INFO STATUS\r\nNAME=\"x CODE=40021\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);

    /* LF seul ou CR seul dans le titre : ce n'est pas une fin de ligne (fin de ligne = CR LF), donc pas de ligne `CODE=` ;
     * la ligne entière commence par NAME= et n'est pas lue */
    run(&r, &c, LIT("@PJL INFO STATUS\r\nNAME=\"x\nCODE=40021\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL INFO STATUS\r\nNAME=\"x\rCODE=40021\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    /* LA LIMITE : un CR LF réel dans le titre ferait une vraie ligne, aucun analyseur ne peut le distinguer. C'est src/pjl.c qui
     * l'empêche (m12w_pjl_sanitize_title remplace tout contrôle par une espace avant que le titre parte). Ici « CR CR LF » :
     * le premier CR est du contenu, le CR LF qui suit termine la ligne NAME=, et la ligne suivante est une vraie ligne. */
    run(&r, &c, LIT("@PJL INFO STATUS\r\nNAME=\"x\r\r\nCODE=40021\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 40021u, UNK, NONE_PHASE, NONE_RESULT, -1);

    /* clés écrites autrement : pas des clés */
    static const char *const NOT_KEYS[] = {" CODE=40021", "code=40021", "Code=40021", "CODE =40021", "CODE:40021", "\tCODE=40021",
                                           "XCODE=40021", "\"CODE=40021", "CODES=40021", "MYCODE=40021"};
    for (size_t i = 0; i < sizeof NOT_KEYS / sizeof NOT_KEYS[0]; i++) {
        char buf[256];
        const int n = snprintf(buf, sizeof buf, "@PJL USTATUS DEVICE\r\n%s\r\nONLINE=FALSE\r\n\f", NOT_KEYS[i]);
        run(&r, &c, buf, (size_t)n, 0);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 1u, 0u);
    }
    static const char *const NOT_ONLINE[] = {" ONLINE=FALSE", "online=FALSE", "XONLINE=FALSE", "\"ONLINE=FALSE"};
    for (size_t i = 0; i < sizeof NOT_ONLINE / sizeof NOT_ONLINE[0]; i++) {
        char buf[256];
        const int n = snprintf(buf, sizeof buf, "@PJL USTATUS DEVICE\r\nCODE=1\r\n%s\r\n\f", NOT_ONLINE[i]);
        run(&r, &c, buf, (size_t)n, 0);
        CHECK_EQ(r.n, 1);
        EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 1u, UNK, NONE_PHASE, NONE_RESULT, -1);
    }
}

/* Octets 0x00 et 8 bits : jamais une raison d'arrêter l'analyse, jamais un état. */
static void binary_bytes(void)
{
    rec r;
    m12w_ustatus_counters c;

    /* NUL et octets hauts dans DISPLAY et dans le bruit entre les trames : la trame se lit normalement */
    run(&r, &c, LIT("\0\0\xff\x80\xfe\r\n" "@PJL USTATUS DEVICE\r\nDISPLAY=\"\xff\0\x80 \xc3\xa9\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\f\0\xff"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);

    /* un NUL dans l'en-tête : pas un en-tête, donc ni trame ni état */
    run(&r, &c, LIT("@PJL INFO STATUS\0\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 0u, 0u);
    run(&r, &c, LIT("@PJL INFO\0STATUS\r\nCODE=41102\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    /* un NUL dans la clé, ou après la valeur */
    run(&r, &c, LIT("@PJL INFO STATUS\r\nCO\0DE=40021\r\nCODE=41102\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, UNK, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\0\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);

    /* les 256 valeurs d'octet, dans l'ordre, avant puis après une trame : le bruit ne gêne pas la trame */
    uint8_t all[256 + 2 + sizeof(REAL_41102) - 1u + 256];
    for (size_t i = 0; i < 256; i++)
        all[i] = (uint8_t)i;
    memcpy(all + 256, "\r\n" REAL_41102, sizeof(REAL_41102) + 1u); /* le bruit finit sa ligne : l'en-tête doit commencer la sienne */
    for (size_t i = 0; i < 256; i++)
        all[256 + 2 + sizeof(REAL_41102) - 1u + i] = (uint8_t)(255u - i);
    run(&r, &c, all, sizeof all, 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    chunk_independent(all, sizeof all);
}

static void line_cap(void)
{
    rec r;
    m12w_ustatus_counters c;
    char buf[4096];
    size_t n;

    /* une ligne de 128 octets (le plafond) passe ; de 129, elle est jetée ; dans les deux cas le reste de la trame se lit */
    for (size_t len = 126; len <= 131; len++) {
        n = (size_t)snprintf(buf, sizeof buf, "@PJL USTATUS DEVICE\r\n");
        memset(buf + n, 'x', len);
        n += len;
        n += (size_t)snprintf(buf + n, sizeof buf - n, "\r\nCODE=41102\r\nONLINE=FALSE\r\n\f");
        run(&r, &c, buf, n, 0);
        CHECK_EQ(r.n, 1);
        EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
        EXPECT_COUNT(c, 1u, 0u, len > M12W_USTATUS_LINE_MAX ? 1u : 0u);
    }

    /* un CR de plus ou de moins à la frontière : 128 octets puis CR seul puis un octet = 130 de contenu -> jetée */
    memcpy(buf, "@PJL USTATUS DEVICE\r\n", 21);
    memset(buf + 21, 'x', 128);
    n = 21 + 128 + (size_t)snprintf(buf + 21 + 128, sizeof buf - 21 - 128, "\ry\r\nCODE=41102\r\n\f");
    run(&r, &c, buf, n, 0);
    CHECK_EQ(r.n, 1);
    EXPECT_COUNT(c, 1u, 0u, 1u);

    /* une ligne `CODE=` qu'on étire au-delà du plafond n'est PAS tronquée en un CODE valide : elle est jetée, la trame sans code
     * est rejetée */
    n = (size_t)snprintf(buf, sizeof buf, "@PJL USTATUS DEVICE\r\nCODE=41102");
    memset(buf + n, ' ', 200);
    n += 200;
    n += (size_t)snprintf(buf + n, sizeof buf - n, "\r\nONLINE=FALSE\r\n\f");
    run(&r, &c, buf, n, 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 1u);
    /* même chose avec une valeur dont les 128 premiers octets seraient lisibles */
    n = (size_t)snprintf(buf, sizeof buf, "@PJL USTATUS DEVICE\r\nCODE=");
    memset(buf + n, '0', 300);
    n += 300;
    n += (size_t)snprintf(buf + n, sizeof buf - n, "41102\r\nONLINE=FALSE\r\n\f");
    run(&r, &c, buf, n, 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 1u);

    /* un titre de 255 octets (le maximum du filtre) fait une ligne NAME= de 262 octets : jetée, sans gêner le reste du JOB */
    n = (size_t)snprintf(buf, sizeof buf, "@PJL USTATUS JOB\r\nEND\r\nNAME=\"");
    memset(buf + n, 'a', 255);
    n += 255;
    n += (size_t)snprintf(buf + n, sizeof buf - n, "\"\r\nPAGES=4\r\nRESULT=OK\r\n\f");
    run(&r, &c, buf, n, 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, 4);
    EXPECT_COUNT(c, 1u, 0u, 1u);

    /* une ligne sans fin (1 Mio, sans CR LF) puis un FF : mémoire bornée, une seule ligne jetée, rien d'émis ; la suite se lit */
    const size_t big = (size_t)1u << 20;
    uint8_t *junk = malloc(21 + big + 1 + sizeof(REAL_41102));
    CHECK(junk != NULL);
    if (junk != NULL) {
        memcpy(junk, "@PJL USTATUS DEVICE\r\n", 21);
        memset(junk + 21, 'q', big);
        junk[21 + big] = '\f';
        memcpy(junk + 21 + big + 1, REAL_41102, sizeof(REAL_41102) - 1u);
        run(&r, &c, junk, 21 + big + 1 + sizeof(REAL_41102) - 1u, 0);
        CHECK_EQ(r.n, 1); /* seule la trame INFO STATUS qui suit */
        EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
        EXPECT_COUNT(c, 1u, 1u, 1u);
        /* le même flux, un octet à la fois */
        run(&r, &c, junk, 21 + big + 1 + sizeof(REAL_41102) - 1u, 1);
        CHECK_EQ(r.n, 1);
        EXPECT_COUNT(c, 1u, 1u, 1u);
        free(junk);
    }
}

/* Au plus 32 lignes lues par trame (l'en-tête n'en fait pas partie). */
static void lines_cap(void)
{
    rec r;
    m12w_ustatus_counters c;
    char buf[2048];

    for (unsigned junk = 29; junk <= 34; junk++) {
        size_t n = (size_t)snprintf(buf, sizeof buf, "@PJL USTATUS DEVICE\r\n");
        for (unsigned i = 0; i < junk; i++)
            n += (size_t)snprintf(buf + n, sizeof buf - n, "FOO=%u\r\n", i);
        n += (size_t)snprintf(buf + n, sizeof buf - n, "CODE=41102\r\n\f");
        run(&r, &c, buf, n, 0);
        if (junk + 1u <= M12W_USTATUS_LINES_MAX) { /* CODE est la ligne junk+1 */
            CHECK_EQ(r.n, 1);
            EXPECT_COUNT(c, 1u, 0u, 0u);
        } else { /* au-delà de la 32e : ignorée, donc trame sans code */
            CHECK_EQ(r.n, 0);
            EXPECT_COUNT(c, 0u, 1u, 0u);
        }
    }
}

/* Les lignes jetées pour excès de longueur comptent dans les 32 lues : le plafond borne le travail quoi qu'elles contiennent. */
static void lines_cap_with_long_lines(void)
{
    rec r;
    m12w_ustatus_counters c;
    const size_t cap = 32u * 202u + 256u;
    char *buf = malloc(cap);
    CHECK(buf != NULL);
    if (buf == NULL)
        return;
    size_t n = (size_t)snprintf(buf, cap, "@PJL USTATUS DEVICE\r\n");
    for (unsigned i = 0; i < M12W_USTATUS_LINES_MAX; i++) {
        memset(buf + n, 'z', 200);
        n += 200;
        buf[n++] = '\r';
        buf[n++] = '\n';
    }
    n += (size_t)snprintf(buf + n, cap - n, "CODE=41102\r\n\f");
    run(&r, &c, buf, n, 0);
    CHECK_EQ(r.n, 0); /* 32 lignes jetées ont épuisé le plafond : CODE= est la 33e */
    EXPECT_COUNT(c, 0u, 1u, M12W_USTATUS_LINES_MAX);
    free(buf);
}

static void job_frames(void)
{
    rec r;
    m12w_ustatus_counters c;

    /* phase sur la ligne d'en-tête, ou en première ligne du corps */
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nSTART\r\nNAME=\"t\"\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_START, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nEND\r\nNAME=\"t\"\r\nPAGES=3\r\nRESULT=OK\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, 3);
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nCANCELED\r\nRESULT=USER_CANCELED\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_CANCELED, M12W_USTATUS_RESULT_USER_CANCELED, -1);
    run(&r, &c, LIT(JOB_END), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, 2);
    /* « END » ailleurs qu'en première ligne du corps n'est pas une phase */
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nNAME=\"t\"\r\nEND\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nend\r\n\f@PJL USTATUS JOB\r\nEND \r\n\f@PJL USTATUS JOB\r\nENDED\r\n\f"), 0);
    CHECK_EQ(r.n, 3);
    for (size_t i = 0; i < 3; i++)
        EXPECT_EV(r, i, M12W_USTATUS_JOB, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1);
    /* hors JOB, une ligne « END » seule n'est rien */
    run(&r, &c, LIT("@PJL USTATUS DEVICE\r\nEND\r\nCODE=1\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 1u, UNK, NONE_PHASE, NONE_RESULT, -1);
    /* même phase des deux côtés : acceptée ; phases contradictoires : trame rejetée */
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nEND\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL USTATUS JOB START\r\nEND\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);

    /* RESULT : les quatre valeurs nommées, et toute autre est OTHER (jamais un succès, jamais rejetée) */
    static const struct {
        const char *v;
        m12w_ustatus_result want;
    } RES[] = {{"OK", M12W_USTATUS_RESULT_OK},
               {"USER_CANCELED", M12W_USTATUS_RESULT_USER_CANCELED},
               {"HOST_CANCELED", M12W_USTATUS_RESULT_HOST_CANCELED},
               {"RESOURCE_CANCELED", M12W_USTATUS_RESULT_RESOURCE_CANCELED},
               {"FOO", M12W_USTATUS_RESULT_OTHER},
               {"", M12W_USTATUS_RESULT_OTHER},
               {"ok", M12W_USTATUS_RESULT_OTHER},
               {"OK ", M12W_USTATUS_RESULT_OTHER},
               {"OKAY", M12W_USTATUS_RESULT_OTHER},
               {"USER_CANCELED_", M12W_USTATUS_RESULT_OTHER}};
    for (size_t i = 0; i < sizeof RES / sizeof RES[0]; i++) {
        char buf[256];
        const int n = snprintf(buf, sizeof buf, "@PJL USTATUS JOB END\r\nRESULT=%s\r\n\f", RES[i].v);
        run(&r, &c, buf, (size_t)n, 0);
        CHECK_EQ(r.n, 1);
        EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, RES[i].want, -1);
    }
    /* RESULT répété : identique accepté, différent rejeté */
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nRESULT=OK\r\nRESULT=OK\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, -1);
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nRESULT=OK\r\nRESULT=USER_CANCELED\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);

    /* PAGES : 0 à 99999 ; illisible = ignorée (la trame sort, pages = -1) ; répétée différente = rejetée */
    static const struct {
        const char *v;
        int want;
    } PG[] = {{"0", 0}, {"1", 1}, {"99999", 99999}, {"00007", 7}, {"100000", -1}, {"-1", -1}, {"", -1}, {"3x", -1}, {" 3", -1}};
    for (size_t i = 0; i < sizeof PG / sizeof PG[0]; i++) {
        char buf[256];
        const int n = snprintf(buf, sizeof buf, "@PJL USTATUS JOB END\r\nPAGES=%s\r\n\f", PG[i].v);
        run(&r, &c, buf, (size_t)n, 0);
        CHECK_EQ(r.n, 1);
        EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, NONE_RESULT, PG[i].want);
    }
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nPAGES=2\r\nPAGES=2\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, NONE_RESULT, 2);
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nPAGES=2\r\nPAGES=x\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, NONE_RESULT, 2);
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nPAGES=2\r\nPAGES=3\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);

    /* une trame JOB peut porter un CODE : lu s'il est valide ; illisible, il rejette la trame comme ailleurs */
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nCODE=41102\r\n\f"), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 1, 41102u, UNK, M12W_USTATUS_PHASE_END, NONE_RESULT, -1);
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nCODE=zz\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);

    /* USTATUS PAGE : sort sans code ; PAGES lu s'il est là */
    run(&r, &c, LIT("@PJL USTATUS PAGE\r\nPAGES=1\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_PAGE, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, 1);

    /* un champ inconnu est ignoré, quelle que soit la forme */
    run(&r, &c, LIT("@PJL USTATUS JOB END\r\nFOO=bar\r\n=\r\n\r\nBAZ\r\nRESULT=OK\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, -1);
}

/* ---- la réponse à `@PJL ECHO <jeton>` (P2 : preuve de vie de la sonde) ---- */

#define EXPECT_ECHO(r, i, TOK)                                                                                      \
    do {                                                                                                            \
        EXPECT_EV((r), (i), M12W_USTATUS_ECHO, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1);                            \
        if ((r).n > (i) && (i) < MAXEV)                                                                             \
            CHECK(strcmp((r).ev[(i)].token, (TOK)) == 0);                                                           \
    } while (0)

/* La définition UNIQUE du jeton (ce que nous écrivons et ce que nous lisons) : bornes et alphabet, sans passer par une trame. */
static void echo_token_valid(void)
{
    uint8_t forty_one[M12W_ECHO_TOKEN_MAX + 2u];
    memset(forty_one, 'a', sizeof forty_one);
    CHECK_EQ(m12w_echo_token_valid(NULL, 3), 0);
    CHECK_EQ(m12w_echo_token_valid(forty_one, 0), 0);
    CHECK_EQ(m12w_echo_token_valid(forty_one, 1), 1);
    CHECK_EQ(m12w_echo_token_valid(forty_one, M12W_ECHO_TOKEN_MAX), 1);
    CHECK_EQ(m12w_echo_token_valid(forty_one, M12W_ECHO_TOKEN_MAX + 1u), 0);
    for (int c = 0; c < 256; c++) {
        const uint8_t one = (uint8_t)c;
        const int want = (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_' || c == '-';
        CHECK_EQ(m12w_echo_token_valid(&one, 1), want);
        const uint8_t two[2] = {'a', one}; /* un octet hors alphabet en queue n'est pas excusé par le reste */
        CHECK_EQ(m12w_echo_token_valid(two, 2), want);
    }
}

static void echo_frames(void)
{
    rec r;
    m12w_ustatus_counters c;

    /* La capture RÉELLE : le PAGECOUNT périmé n'est pas une trame d'état (en-tête inconnu), l'écho en est une. */
    CHECK_EQ(sizeof(REAL_ECHO_CAPTURE) - 1u, 55u);
    run(&r, &c, LIT(REAL_ECHO_CAPTURE), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_ECHO(r, 0, "m12w-jeton-0001");
    EXPECT_COUNT(c, 1u, 0u, 0u);

    /* Les formes du jeton qu'on écrit nous-mêmes : pid et horloge en hexadécimal. */
    run(&r, &c, LIT("@PJL ECHO 1a2b-3c4d5e6f\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_ECHO(r, 0, "1a2b-3c4d5e6f");

    /* Les bornes : 1 octet passe, 40 passent, 41 sont rejetés (et rien n'en sort). */
    char buf[256];
    for (size_t len = 0; len <= 45; len++) {
        char tok[64];
        memset(tok, 'a', len);
        tok[len] = '\0';
        const int n = snprintf(buf, sizeof buf, "@PJL ECHO %s\r\n\f", tok);
        run(&r, &c, buf, (size_t)n, 0);
        if (len >= 1 && len <= M12W_ECHO_TOKEN_MAX) {
            CHECK_EQ(r.n, 1);
            EXPECT_ECHO(r, 0, tok);
            EXPECT_COUNT(c, 1u, 0u, 0u);
        } else {
            CHECK_EQ(r.n, 0); /* vide ou trop long : la trame entière est rejetée */
            EXPECT_COUNT(c, 0u, 1u, 0u);
        }
        chunk_independent(buf, (size_t)n);
    }

    /* Le jeton est de l'ASCII [0-9A-Za-z_-] : toute autre chose rejette la trame, sans rien copier. */
    static const char *const BAD[] = {"a b", "a\"b", "a;b", "a=b", "a.b", "a/b", "a\tb", "a\x7f", "a\xc3\xa9", "a\xff", ("a\x80" "b"),
                                      "a b ", " a", "a ", "%", "<", "a,b", "a:b"};
    for (size_t k = 0; k < sizeof BAD / sizeof BAD[0]; k++) {
        const int n = snprintf(buf, sizeof buf, "@PJL ECHO %s\r\n\f", BAD[k]);
        run(&r, &c, buf, (size_t)n, 0);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 1u, 0u);
    }
    run(&r, &c, LIT("@PJL ECHO a\0b\r\n\f"), 0); /* un NUL dans le jeton */
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);
    /* Les lettres majuscules, le tiret bas et le tiret passent (captures et bancs en portent). */
    run(&r, &c, LIT("@PJL ECHO Abc_9-Z\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_ECHO(r, 0, "Abc_9-Z");

    /* Une ligne plus longue que le tampon est jetée en entier : pas d'en-tête, pas de trame. */
    {
        char longline[256];
        int n = snprintf(longline, sizeof longline, "@PJL ECHO ");
        memset(longline + n, 'a', 119); /* 10 + 119 = 129 octets : un de trop */
        n += 119;
        n += snprintf(longline + n, sizeof longline - (size_t)n, "\r\n\f");
        run(&r, &c, longline, (size_t)n, 0);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 0u, 1u);
        chunk_independent(longline, (size_t)n);
        /* 128 octets exactement : une ligne valide, mais un jeton de 118 octets : rejeté comme trop long */
        n = snprintf(longline, sizeof longline, "@PJL ECHO ");
        memset(longline + n, 'a', 118);
        n += 118;
        n += snprintf(longline + n, sizeof longline - (size_t)n, "\r\n\f");
        run(&r, &c, longline, (size_t)n, 0);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 1u, 0u);
    }

    /* L'en-tête est ANCRÉ en début de ligne et exact : rien devant, et « ECHO » sans l'espace qui annonce un jeton n'en est pas un. */
    static const char *const NOT_HEADERS[] = {" @PJL ECHO a\r\n\f", "x@PJL ECHO a\r\n\f", "@PJL  ECHO a\r\n\f", "@PJL echo a\r\n\f",
                                              "@PJL ECHO\r\n\f", "@PJLECHO a\r\n\f", "PJL ECHO a\r\n\f", "@PJL ECHOa\r\n\f"};
    for (size_t k = 0; k < sizeof NOT_HEADERS / sizeof NOT_HEADERS[0]; k++) {
        run(&r, &c, NOT_HEADERS[k], strlen(NOT_HEADERS[k]), 0);
        CHECK_EQ(r.n, 0);
        EXPECT_COUNT(c, 0u, 0u, 0u);
    }
    /* Titre piégé : un NAME= qui contient la ligne d'écho (avec un LF seul, qui n'est pas une fin de ligne) ne fabrique pas
     * d'écho, ni un CODE. */
    run(&r, &c, LIT("@PJL USTATUS JOB\r\nNAME=\"x\n@PJL ECHO tok\"\r\nDISPLAY=\"@PJL ECHO tok\"\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1);
    CHECK_EQ(r.ev[0].token[0], '\0');

    /* Le corps d'une trame ECHO n'est pas lu : ni CODE, ni ONLINE, ni RESULT ne s'y fabriquent. */
    run(&r, &c, LIT("@PJL ECHO tok\r\nCODE=41102\r\nONLINE=FALSE\r\nRESULT=OK\r\nPAGES=3\r\nSTART\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_ECHO(r, 0, "tok");
    EXPECT_COUNT(c, 1u, 0u, 0u);
    run(&r, &c, LIT("@PJL ECHO tok\r\nCODE=oops\r\nONLINE=maybe\r\n\f"), 0); /* même un corps illisible ne rejette pas l'écho */
    CHECK_EQ(r.n, 1);
    EXPECT_ECHO(r, 0, "tok");

    /* Un nouvel en-tête avant le FF abandonne l'écho (comme toute trame) ; la suivante sort seule. */
    run(&r, &c, LIT("@PJL ECHO abc\r\n@PJL ECHO def\r\n\f"), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_ECHO(r, 0, "def");
    EXPECT_COUNT(c, 1u, 1u, 0u);
    run(&r, &c, LIT("@PJL ECHO abc\r\n" REAL_41102), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    CHECK_EQ(r.ev[0].token[0], '\0'); /* le jeton de la trame abandonnée ne déteint pas */
    EXPECT_COUNT(c, 1u, 1u, 0u);

    /* Dans l'ordre d'arrivée, mêlé aux trames d'état ; une trame d'état après un écho n'hérite pas du jeton. */
    run(&r, &c, LIT(REAL_10209 "@PJL ECHO aa-bb\r\n\f" DEV_40021 "@PJL ECHO cc\r\n\f"), 0);
    CHECK_EQ(r.n, 4);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 10209u, ON_T, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_ECHO(r, 1, "aa-bb");
    EXPECT_EV(r, 2, M12W_USTATUS_DEVICE, 1, 40021u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    CHECK_EQ(r.ev[2].token[0], '\0');
    EXPECT_ECHO(r, 3, "cc");
    EXPECT_COUNT(c, 4u, 0u, 0u);

    /* Un écho dont le FF n'arrive jamais ne sort pas : il attend. */
    run(&r, &c, LIT("@PJL ECHO tok\r\n"), 0);
    CHECK_EQ(r.n, 0);
    /* Un FF d'écho sans CR LF avant lui : la ligne d'en-tête n'est pas finie, pas de trame. */
    run(&r, &c, LIT("@PJL ECHO tok\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 0u, 1u);

    /* Un LF seul n'est pas une fin de ligne : « tok\n » n'est pas le jeton « tok » (octet hors alphabet). */
    run(&r, &c, LIT("@PJL ECHO tok\n\r\n\f"), 0);
    CHECK_EQ(r.n, 0);
    EXPECT_COUNT(c, 0u, 1u, 0u);

    /* Le même jeton redit deux fois est deux évènements (c'est l'appelant qui juge) ; le plafond de 32 lignes ne gêne pas. */
    run(&r, &c, LIT("@PJL ECHO t\r\n\f@PJL ECHO t\r\n\f"), 0);
    CHECK_EQ(r.n, 2);
    EXPECT_ECHO(r, 0, "t");
    EXPECT_ECHO(r, 1, "t");
}

static void sink_and_counters(void)
{
    /* sans puits, les compteurs tournent quand même */
    m12w_ustatus u;
    m12w_ustatus_init(&u, NULL, NULL);
    m12w_ustatus_feed(&u, NULL, 0);
    m12w_ustatus_feed(&u, LIT(REAL_41102 DEV_10001 "@PJL INFO STATUS\r\n\f"));
    CHECK_EQ(u.count.frames, 2u);
    CHECK_EQ(u.count.malformed, 1u);

    /* les compteurs saturent au lieu de reboucler */
    m12w_ustatus_init(&u, NULL, NULL);
    u.count.frames = ULONG_MAX;
    u.count.malformed = ULONG_MAX;
    m12w_ustatus_feed(&u, LIT(REAL_41102 "@PJL INFO STATUS\r\n\f"));
    CHECK(u.count.frames == ULONG_MAX);
    CHECK(u.count.malformed == ULONG_MAX);

    /* deux analyseurs indépendants, nourris en alternance : aucun état partagé */
    rec ra, rb;
    m12w_ustatus a, b;
    memset(&ra, 0, sizeof ra);
    memset(&rb, 0, sizeof rb);
    m12w_ustatus_init(&a, sink, &ra);
    m12w_ustatus_init(&b, sink, &rb);
    const char *fa = REAL_41102, *fb = DEV_40021;
    const size_t la = sizeof(REAL_41102) - 1u, lb = sizeof(DEV_40021) - 1u;
    for (size_t i = 0; i < la || i < lb; i++) {
        if (i < la)
            m12w_ustatus_feed(&a, fa + i, 1);
        if (i < lb)
            m12w_ustatus_feed(&b, fb + i, 1);
    }
    CHECK_EQ(ra.n, 1);
    CHECK_EQ(rb.n, 1);
    EXPECT_EV(ra, 0, M12W_USTATUS_INFO_STATUS, 1, 41102u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_EV(rb, 0, M12W_USTATUS_DEVICE, 1, 40021u, ON_F, NONE_PHASE, NONE_RESULT, -1);
}

/* Du bruit pseudo-aléatoire à graine fixe (le fuzz fait le vrai travail) : l'analyseur ne perd jamais pied, et le découpage
 * ne change toujours rien. */
static void noise(void)
{
    uint64_t x = 0x9E3779B97F4A7C15ull;
    uint8_t buf[3000];
    static const char *const BITS[] = {"@PJL USTATUS DEVICE\r\n", "@PJL INFO STATUS\r\n", "CODE=", "ONLINE=TRUE", "ONLINE=FALSE", "\r\n",
                                       "\f",                       "4",                   "1",     "0",            "\r",           "\n",
                                       "@PJL ECHO a1\r\n",         "@PJL ECHO "};
    for (int round = 0; round < 40; round++) {
        size_t n = 0;
        while (n + 24 < sizeof buf) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            if ((x & 3u) == 0) {
                buf[n++] = (uint8_t)(x >> 8);
            } else {
                const char *w = BITS[(x >> 8) % (sizeof BITS / sizeof BITS[0])];
                const size_t wl = strlen(w);
                memcpy(buf + n, w, wl);
                n += wl;
            }
        }
        rec ref, got;
        m12w_ustatus_counters cref, cgot;
        run(&ref, &cref, buf, n, 0);
        run(&got, &cgot, buf, n, 1);
        CHECK(rec_same(&ref, &got) && cnt_same(&cref, &cgot));
        run(&got, &cgot, buf, n, 17);
        CHECK(rec_same(&ref, &got) && cnt_same(&cref, &cgot));
        CHECK(ref.n == cref.frames); /* un évènement par trame acceptée, ni plus ni moins */
    }
}

/* ---- les trames RÉELLES du 27/10 (P5, tests/unit/retour-reel/travail-auto-1page.bin et travail-manuel-page-tenue-41104.bin) ----
 * Octet pour octet, avec leur longueur : un travail réel d'une page en Auto, puis la page tenue au bac manuel. Ce que P3 n'avait pas
 * pu voir : la trame PAGE porte son numéro sur une ligne SEULE (pas `PAGES=1`), le JOB END réel a sa phase sur sa propre ligne, dans
 * l'ordre RESULT puis PAGES, sans NAME= ni ID=, et c'est bien un `RESULT=OK`. Aucune ne doit être rejetée ni compter une ligne jetée. */
#define REAL_P5_ECHO "@PJL ECHO 2b57-17e4a985d9848-0\r\n\f"
#define REAL_P5_DEV_10023 "@PJL USTATUS DEVICE\r\nCODE=10023\r\nDISPLAY=\"\"\r\nONLINE=TRUE\r\n\f"
#define REAL_P5_JOB_START "@PJL USTATUS JOB\r\nSTART\r\n\f"
#define REAL_P5_PAGE "@PJL USTATUS PAGE\r\n1\r\n\f"
#define REAL_P5_JOB_END "@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\f"
#define REAL_P5_DEV_41104 "@PJL USTATUS DEVICE\r\nCODE=41104\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\f"
#define REAL_P5_INFO_10209 "@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"\"\r\nONLINE=TRUE\r\n\f"
#define REAL_P5_DEV_10209 "@PJL USTATUS DEVICE\r\nCODE=10209\r\nDISPLAY=\"\"\r\nONLINE=TRUE\r\n\f"

static void real_frames_p5(void)
{
    rec r;
    m12w_ustatus_counters c;

    CHECK_EQ(sizeof(REAL_P5_INFO_10209) - 1u, 56u);
    CHECK_EQ(sizeof(REAL_P5_ECHO) - 1u, 33u);
    CHECK_EQ(sizeof(REAL_P5_DEV_10023) - 1u, 59u);
    CHECK_EQ(sizeof(REAL_P5_JOB_START) - 1u, 26u);
    CHECK_EQ(sizeof(REAL_P5_PAGE) - 1u, 23u);
    CHECK_EQ(sizeof(REAL_P5_JOB_END) - 1u, 44u);
    CHECK_EQ(sizeof(REAL_P5_DEV_41104) - 1u, 66u);
    CHECK_EQ(sizeof(REAL_P5_DEV_10209) - 1u, 59u);

    /* chaque trame seule */
    run(&r, &c, LIT(REAL_P5_PAGE), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_PAGE, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1); /* le numéro de page n'est pas lu : un signe de vie */
    EXPECT_COUNT(c, 1u, 0u, 0u);
    run(&r, &c, LIT(REAL_P5_JOB_END), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, 1);
    EXPECT_COUNT(c, 1u, 0u, 0u);
    run(&r, &c, LIT(REAL_P5_JOB_START), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_START, NONE_RESULT, -1);
    run(&r, &c, LIT(REAL_P5_DEV_41104), 0);
    CHECK_EQ(r.n, 1);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 41104u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    run(&r, &c, LIT(REAL_P5_DEV_10023), 0);
    EXPECT_EV(r, 0, M12W_USTATUS_DEVICE, 1, 10023u, ON_T, NONE_PHASE, NONE_RESULT, -1);

    /* le travail entier, dans l'ordre où le backend l'a rendu : sept trames, sept évènements, aucune ligne jetée */
    static const char JOB[] = REAL_P5_INFO_10209 REAL_P5_ECHO REAL_P5_DEV_10023 REAL_P5_JOB_START REAL_P5_PAGE REAL_P5_JOB_END
        REAL_P5_DEV_10209;
    CHECK_EQ(sizeof JOB - 1u, 300u); /* la taille de travail-auto-1page.bin */
    run(&r, &c, JOB, sizeof JOB - 1u, 0);
    CHECK_EQ(r.n, 7);
    EXPECT_EV(r, 0, M12W_USTATUS_INFO_STATUS, 1, 10209u, ON_T, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_ECHO(r, 1, "2b57-17e4a985d9848-0");
    EXPECT_EV(r, 2, M12W_USTATUS_DEVICE, 1, 10023u, ON_T, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_EV(r, 3, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_START, NONE_RESULT, -1);
    EXPECT_EV(r, 4, M12W_USTATUS_PAGE, 0, 0u, UNK, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_EV(r, 5, M12W_USTATUS_JOB, 0, 0u, UNK, M12W_USTATUS_PHASE_END, M12W_USTATUS_RESULT_OK, 1);
    EXPECT_EV(r, 6, M12W_USTATUS_DEVICE, 1, 10209u, ON_T, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 7u, 0u, 0u);
    chunk_independent(JOB, sizeof JOB - 1u);

    /* la page tenue au bac manuel : cinq trames, la dernière est 41104 ONLINE=FALSE */
    static const char HELD[] = REAL_P5_INFO_10209 "@PJL ECHO 15eef-17e763e643d20-0\r\n\f" REAL_P5_DEV_10023 REAL_P5_JOB_START
        REAL_P5_DEV_41104;
    CHECK_EQ(sizeof HELD - 1u, 241u); /* la taille de travail-manuel-page-tenue-41104.bin */
    run(&r, &c, HELD, sizeof HELD - 1u, 0);
    CHECK_EQ(r.n, 5);
    EXPECT_EV(r, 4, M12W_USTATUS_DEVICE, 1, 41104u, ON_F, NONE_PHASE, NONE_RESULT, -1);
    EXPECT_COUNT(c, 5u, 0u, 0u);
    chunk_independent(HELD, sizeof HELD - 1u);
}

int main(void)
{
    real_frames();
    real_frames_p5();
    chunking();
    two_frames_in_one_read();
    a_rejected_frame_leaves_nothing_behind();
    ff_closes_the_frame();
    garbage_outside_frames();
    code_values();
    online_values();
    hostile_titles();
    binary_bytes();
    line_cap();
    lines_cap();
    lines_cap_with_long_lines();
    job_frames();
    echo_token_valid();
    echo_frames();
    sink_and_counters();
    noise();
    T_DONE();
}
