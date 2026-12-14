/* Fuzz de l'analyseur du canal retour (ustatus.c) et de la table des états (states.c) : les octets viennent de l'imprimante,
 * donc d'un périphérique dont on ne contrôle ni le micrologiciel ni ce qu'il recopie (le titre du document). Ce qu'on exige de
 * n'importe quelle entrée :
 *   - aucune faute mémoire (ASan/UBSan) ni boucle sans fin, avec un tampon de ligne fixe et sans malloc ;
 *   - la sortie ne dépend pas du découpage : d'un bloc, un octet à la fois et par morceaux au hasard donnent les mêmes évènements
 *     et les mêmes compteurs ;
 *   - chaque évènement est cohérent (code ≤ 99999, énumérations dans leur domaine, DEVICE et INFO_STATUS toujours avec un code,
 *     ECHO toujours avec un jeton de 1 à 40 octets de [0-9A-Za-z_-] et SANS code, ni ONLINE, ni RESULT, ni PAGES, ni phase ; un
 *     jeton hors de ECHO est toujours vide), leur nombre est celui des trames acceptées, et il n'y en a jamais plus que de FF dans
 *     l'entrée ;
 *   - la table rend, pour tout code d'un évènement, une raison de la forme [a-z-] (ou aucune), un texte sans contrôle quand
 *     quelque chose s'affiche, et jamais une erreur sans raison ;
 *   - TITRE PIÉGÉ (audit-avant.md, exigence 1) : une trame dont les lignes sont toutes des NAME= ou des DISPLAY= bourrés de
 *     « CODE=40021 », « ONLINE=FALSE », « RESULT=OK », « PAGES=3 », « @PJL USTATUS DEVICE », « START »… ne fabrique AUCUN état :
 *     une trame d'état n'en sort pas, une trame JOB sort sans code, sans ONLINE, sans RESULT, sans PAGES. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "fuzz.h"
#include "states.h"
#include "ustatus.h"

#define CAP 8192u
#define MAXEV 512u

typedef struct {
    m12w_ustatus_event ev[MAXEV];
    size_t n; /* tous les évènements, y compris ceux qui ne tiennent plus dans ev[] */
} rec;

static void sink(const m12w_ustatus_event *e, void *ctx)
{
    rec *r = ctx;
    if (r->n < MAXEV)
        r->ev[r->n] = *e;
    r->n++;
}

#define SEED(s) {(s), sizeof(s) - 1u}
typedef struct {
    const char *p;
    size_t n;
} seed;

static const seed SEEDS[] = {
    SEED("@PJL INFO STATUS\r\nCODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\f"), /* l'enregistrement réel, 63 octets */
    SEED("@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"Normal\"\r\nONLINE=TRUE\r\n\f"),
    SEED("@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"Pret\"\r\nONLINE=TRUE\r\n\f"),
    SEED("@PJL USTATUS DEVICE\r\nCODE=40021\r\nDISPLAY=\"Porte ouverte\"\r\nONLINE=FALSE\r\n\f"),
    SEED("@PJL USTATUS DEVICE\r\nCODE=50003\r\nDISPLAY=\"\"\r\nONLINE=FALSE\r\n\f"),
    SEED("@PJL USTATUS JOB END\r\nNAME=\"essai\"\r\nPAGES=2\r\nRESULT=OK\r\n\f"),
    SEED("@PJL USTATUS JOB\r\nCANCELED\r\nNAME=\"x\"\r\nRESULT=USER_CANCELED\r\n\f"),
    SEED("@PJL USTATUS JOB\r\nSTART\r\nNAME=\"x CODE=40021\"\r\n\f"),
    SEED("@PJL USTATUS PAGE\r\nPAGES=1\r\n\f"),
    SEED("@PJL INFO PAGECOUNT\r\n427\r\n\f@PJL ECHO m12w-jeton-0001\r\n\f"), /* la capture réelle de l'écho, 55 octets */
    SEED("@PJL ECHO 1a2b-3c4d5e6f\r\n\f"),
    SEED("@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\r\n\f@PJL ECHO 1a2b-3c4d5e6f\r\n\f"),
    SEED("@PJL ECHO aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n\f"), /* 41 octets : rejeté */
    SEED("@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\r\n\f@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\f"),
    SEED("junk\0\xff\r\n@PJL ECHO x\r\n@PJL USTATUS DEVICE\r\nCODE=1\0\r\nCODE=00041\r\nCODE=41\r\nONLINE=TRUE\r\n\f"),
};
#define NSEEDS (sizeof SEEDS / sizeof SEEDS[0])

static const char *const DICT[] = {
    "@PJL USTATUS DEVICE\r\n", "@PJL USTATUS JOB\r\n", "@PJL USTATUS JOB END\r\n", "@PJL USTATUS JOB START\r\n",
    "@PJL USTATUS JOB CANCELED\r\n", "@PJL USTATUS PAGE\r\n", "@PJL INFO STATUS\r\n", "@PJL ", "@PJL ECHO ", "@PJL ECHO abc-123\r\n", "abc-123", "m12w-jeton-0001", "CODE=", "ONLINE=TRUE\r\n",
    "ONLINE=FALSE\r\n", "RESULT=OK\r\n", "RESULT=USER_CANCELED\r\n", "RESULT=HOST_CANCELED\r\n", "RESULT=RESOURCE_CANCELED\r\n", "PAGES=",
    "NAME=\"", "DISPLAY=\"", "START\r\n", "END\r\n", "CANCELED\r\n", "\r\n", "\r", "\n", "\f", "\"", "\\", "41102", "00041", "99999",
    "100000", "-1", "0", "\033%-12345X", "ONLINE=", "RESULT=", "CODE=40021", " CODE=40021", "\r\r\n",
};
#define NDICT (sizeof DICT / sizeof DICT[0])

/* Fragments qu'un titre ou un DISPLAY piégé peut porter : tout ce qui, pris pour une ligne, fabriquerait un état. */
static const char *const TRAPS[] = {
    "CODE=40021", " CODE=40021", "x CODE=40021", "ONLINE=FALSE", "x ONLINE=TRUE", "RESULT=OK", "RESULT=USER_CANCELED", "PAGES=3",
    "PAGES=99999", "@PJL USTATUS DEVICE", "@PJL INFO STATUS", "@PJL USTATUS JOB END", "START", "END", "CANCELED", "\\", "\\\"",
    "\"", "=", "x", "", "CODE=41102 ONLINE=FALSE", "\033%-12345X@PJL USTATUS DEVICE", "@PJL ECHO abc-123", " @PJL ECHO abc-123",
};
#define NTRAPS (sizeof TRAPS / sizeof TRAPS[0])

static unsigned long long n_events, n_cases_with_event, n_malformed, n_discarded, n_titled;
static unsigned long long n_kind[6];

static void fail(uint64_t idx, uint64_t seed_, const uint8_t *buf, size_t len, const char *why)
{
    fprintf(fz_err, "fuzz_ustatus: cas %llu : %s\n", (unsigned long long)idx, why);
    fz_dump("ustatus", idx, seed_, "bin", buf, len);
    exit(1);
}

/* Nourrit un analyseur neuf : mode 0 = d'un bloc, 1 = un octet à la fois, 2 = morceaux de taille tirée par `r`. */
static void run(rec *out, m12w_ustatus_counters *cnt, const uint8_t *buf, size_t len, int mode, fz_rng *r)
{
    m12w_ustatus u;
    memset(out, 0, sizeof *out);
    m12w_ustatus_init(&u, sink, out);
    if (mode == 0) {
        m12w_ustatus_feed(&u, buf, len);
    } else if (mode == 1) {
        for (size_t i = 0; i < len; i++)
            m12w_ustatus_feed(&u, buf + i, 1);
    } else {
        for (size_t off = 0; off < len;) {
            size_t k = 1u + fz_below(r, 200);
            if (k > len - off)
                k = len - off;
            m12w_ustatus_feed(&u, buf + off, k);
            off += k;
        }
    }
    *cnt = u.count;
}

static int same(const rec *a, const m12w_ustatus_counters *ca, const rec *b, const m12w_ustatus_counters *cb)
{
    if (a->n != b->n || ca->frames != cb->frames || ca->malformed != cb->malformed || ca->discarded_lines != cb->discarded_lines)
        return 0;
    for (size_t i = 0; i < a->n && i < MAXEV; i++) {
        const m12w_ustatus_event *x = &a->ev[i], *y = &b->ev[i];
        if (x->kind != y->kind || x->has_code != y->has_code || x->code != y->code || x->online != y->online ||
            x->job_phase != y->job_phase || x->result != y->result || x->pages != y->pages || strcmp(x->token, y->token) != 0)
            return 0;
    }
    return 1;
}

static int text_ok(const char *t)
{
    if (t == NULL || t[0] == '\0')
        return 0;
    for (const unsigned char *p = (const unsigned char *)t; *p != '\0'; p++)
        if (*p < 0x20 || *p == 0x7f)
            return 0;
    return 1;
}

static const char *check_state(const m12w_state *s, unsigned code)
{
    if (s->code != code)
        return "lookup ne rend pas le code demandé";
    if (s->reason == NULL) {
        if (s->cls != M12W_STATE_INFO)
            return "une erreur sans raison";
    } else {
        const size_t n = strlen(s->reason);
        if (n == 0 || n > 32)
            return "raison vide ou trop longue";
        for (size_t i = 0; i < n; i++)
            if (!((s->reason[i] >= 'a' && s->reason[i] <= 'z') || s->reason[i] == '-'))
                return "raison hors de [a-z-]";
        if (s->cls == M12W_STATE_INFO)
            return "une raison avec la classe INFO";
        if (!text_ok(s->text))
            return "raison sans texte propre";
    }
    if (s->text != NULL && !text_ok(s->text))
        return "texte vide ou avec un contrôle";
    if (s->reason == NULL && !s->known && s->text != NULL)
        return "état ignoré qui porte un texte";
    return NULL;
}

static const char *check_events(const rec *r, const m12w_ustatus_counters *c, unsigned long ffs)
{
    if (r->n != c->frames)
        return "le nombre d'évènements n'est pas celui des trames acceptées";
    if (r->n > ffs)
        return "plus d'évènements que de FF dans l'entrée";
    for (size_t i = 0; i < r->n && i < MAXEV; i++) {
        const m12w_ustatus_event *e = &r->ev[i];
        if (e->kind < M12W_USTATUS_DEVICE || e->kind > M12W_USTATUS_ECHO)
            return "kind hors domaine";
        if (e->has_code != 0 && e->has_code != 1)
            return "has_code ni 0 ni 1";
        if (e->code > M12W_USTATUS_CODE_MAX)
            return "code au-delà de 99999";
        if (!e->has_code && e->code != 0)
            return "code non nul sans has_code";
        if ((e->kind == M12W_USTATUS_DEVICE || e->kind == M12W_USTATUS_INFO_STATUS) && !e->has_code)
            return "trame d'état sans code acceptée";
        if ((int)e->online < (int)M12W_USTATUS_ONLINE_UNKNOWN || (int)e->online > (int)M12W_USTATUS_ONLINE_TRUE)
            return "online hors domaine";
        if ((int)e->job_phase < (int)M12W_USTATUS_PHASE_NONE || (int)e->job_phase > (int)M12W_USTATUS_PHASE_CANCELED)
            return "phase hors domaine";
        if (e->kind != M12W_USTATUS_JOB && e->job_phase != M12W_USTATUS_PHASE_NONE)
            return "phase de travail sur une trame qui n'est pas JOB";
        if ((int)e->result < (int)M12W_USTATUS_RESULT_NONE || (int)e->result > (int)M12W_USTATUS_RESULT_OTHER)
            return "result hors domaine";
        if (e->pages < -1 || e->pages > 99999)
            return "pages hors domaine";
        if (e->kind == M12W_USTATUS_ECHO) {
            const size_t tl = strlen(e->token);
            if (tl == 0 || tl > M12W_ECHO_TOKEN_MAX)
                return "jeton d'écho vide ou trop long accepté";
            for (size_t k = 0; k < tl; k++) {
                const char ch = e->token[k];
                if (!((ch >= '0' && ch <= '9') || (ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') || ch == '_' || ch == '-'))
                    return "jeton d'écho hors de [0-9A-Za-z_-] accepté";
            }
            if (e->has_code || e->code != 0 || e->online != M12W_USTATUS_ONLINE_UNKNOWN || e->job_phase != M12W_USTATUS_PHASE_NONE ||
                e->result != M12W_USTATUS_RESULT_NONE || e->pages != -1)
                return "une trame d'écho a fabriqué un champ (code, ONLINE, phase, RESULT ou PAGES)";
        } else if (e->token[0] != '\0') {
            return "un jeton hors d'une trame d'écho";
        }
        n_kind[e->kind]++;
        if (e->has_code) {
            for (int l = 0; l < 2; l++) {
                for (int o = 0; o < 3; o++) {
                    const m12w_state s = m12w_state_lookup(e->code, (m12w_ustatus_online)o, l == 0 ? M12W_LANG_EN : M12W_LANG_FR);
                    const char *why = check_state(&s, e->code);
                    if (why != NULL)
                        return why;
                }
            }
        }
    }
    return NULL;
}

static unsigned long count_ff(const uint8_t *buf, size_t len)
{
    unsigned long n = 0;
    for (size_t i = 0; i < len; i++)
        if (buf[i] == 0x0C)
            n++;
    return n;
}

/* Après un FF l'analyseur n'a plus rien en mémoire de ce qui précède : traiter A·B (A finissant par un FF) revient à traiter A
 * puis B séparément. Une trame rejetée qui contaminerait la suivante, un état qui déteint, un tampon qui garde un reste : ces
 * défauts-là ne rompent ni les bornes ni le découpage, mais rompent celle-ci. Joué au premier et au dernier FF de l'entrée. */
static const char *check_concat(const rec *whole, const m12w_ustatus_counters *cw, const uint8_t *buf, size_t len, size_t ff_at,
                                fz_rng *r)
{
    rec a, b;
    m12w_ustatus_counters ca, cb;
    run(&a, &ca, buf, ff_at + 1u, 0, r);
    run(&b, &cb, buf + ff_at + 1u, len - ff_at - 1u, 0, r);
    if (whole->n != a.n + b.n || cw->frames != ca.frames + cb.frames || cw->malformed != ca.malformed + cb.malformed ||
        cw->discarded_lines != ca.discarded_lines + cb.discarded_lines)
        return "A·B ne donne pas A puis B : un état survit à un FF";
    for (size_t i = 0; i < whole->n && i < MAXEV; i++) {
        const m12w_ustatus_event *x = &whole->ev[i];
        const m12w_ustatus_event *y = i < a.n ? &a.ev[i] : &b.ev[i - a.n];
        if (x->kind != y->kind || x->has_code != y->has_code || x->code != y->code || x->online != y->online ||
            x->job_phase != y->job_phase || x->result != y->result || x->pages != y->pages || strcmp(x->token, y->token) != 0)
            return "A·B ne donne pas A puis B : un évènement diffère";
    }
    return NULL;
}

static void one(uint64_t idx, uint64_t seed_, const uint8_t *buf, size_t len, fz_rng *r)
{
    rec a, b, c;
    m12w_ustatus_counters ca, cb, cc;
    run(&a, &ca, buf, len, 0, r);
    run(&b, &cb, buf, len, 1, r);
    run(&c, &cc, buf, len, 2, r);
    if (!same(&a, &ca, &b, &cb))
        fail(idx, seed_, buf, len, "d'un bloc et un octet à la fois ne donnent pas la même chose");
    if (!same(&a, &ca, &c, &cc))
        fail(idx, seed_, buf, len, "d'un bloc et par morceaux au hasard ne donnent pas la même chose");
    const char *why = check_events(&a, &ca, count_ff(buf, len));
    if (why != NULL)
        fail(idx, seed_, buf, len, why);
    size_t first_ff = len, last_ff = len;
    for (size_t i = 0; i < len; i++) {
        if (buf[i] == 0x0C) {
            if (first_ff == len)
                first_ff = i;
            last_ff = i;
        }
    }
    if (first_ff < len) {
        why = check_concat(&a, &ca, buf, len, first_ff, r);
        if (why == NULL && last_ff != first_ff)
            why = check_concat(&a, &ca, buf, len, last_ff, r);
        if (why != NULL)
            fail(idx, seed_, buf, len, why);
    }
    n_events += a.n;
    if (a.n > 0)
        n_cases_with_event++;
    n_malformed += ca.malformed;
    n_discarded += ca.discarded_lines;
}

/* Un octet de titre : n'importe lequel SAUF ceux qui terminent une ligne ou une trame (CR, LF, FF). Un titre qui en porterait
 * un serait un CR LF réel : c'est pjl.c qui l'interdit à l'émission (m12w_pjl_sanitize_title), l'analyseur ne le peut pas. */
static uint8_t title_byte(fz_rng *r)
{
    for (;;) {
        const uint8_t b = (uint8_t)fz_next(r);
        if (b != '\r' && b != '\n' && b != 0x0C)
            return b;
    }
}

/* Une trame faite UNIQUEMENT de lignes NAME= / DISPLAY= piégées. Attendu à l'octet près : voir l'en-tête du fichier. */
static void titled_case(uint64_t idx, uint64_t seed_, fz_rng *r, uint8_t *buf)
{
    static const struct {
        const char *h;
        int kind; /* 0 trame d'état (rejetée faute de code), 1 trame JOB, 2 trame ECHO (le corps n'est pas lu) */
        m12w_ustatus_phase phase;
    } HEADERS[] = {
        {"@PJL USTATUS DEVICE\r\n", 0, M12W_USTATUS_PHASE_NONE},
        {"@PJL INFO STATUS\r\n", 0, M12W_USTATUS_PHASE_NONE},
        {"@PJL USTATUS JOB\r\n", 1, M12W_USTATUS_PHASE_NONE},
        {"@PJL USTATUS JOB START\r\n", 1, M12W_USTATUS_PHASE_START},
        {"@PJL USTATUS JOB END\r\n", 1, M12W_USTATUS_PHASE_END},
        {"@PJL USTATUS JOB CANCELED\r\n", 1, M12W_USTATUS_PHASE_CANCELED},
        {"@PJL ECHO abc-123\r\n", 2, M12W_USTATUS_PHASE_NONE},
    };
    const unsigned h = fz_below(r, (uint32_t)(sizeof HEADERS / sizeof HEADERS[0]));
    size_t len = 0;
    const size_t hl = strlen(HEADERS[h].h);
    memcpy(buf, HEADERS[h].h, hl);
    len = hl;
    const unsigned lines = 1u + fz_below(r, 8);
    for (unsigned l = 0; l < lines; l++) {
        const char *key = fz_chance(r, 50) ? "NAME=\"" : "DISPLAY=\"";
        memcpy(buf + len, key, strlen(key));
        len += strlen(key);
        const unsigned parts = fz_below(r, 5);
        for (unsigned p = 0; p < parts && len + 300 < CAP; p++) {
            if (fz_chance(r, 60)) {
                const char *t = TRAPS[fz_below(r, (uint32_t)NTRAPS)];
                memcpy(buf + len, t, strlen(t));
                len += strlen(t);
            } else {
                const unsigned k = fz_below(r, 24);
                for (unsigned q = 0; q < k; q++)
                    buf[len++] = title_byte(r);
            }
        }
        buf[len++] = '"';
        buf[len++] = '\r';
        buf[len++] = '\n';
    }
    buf[len++] = '\f';

    rec a;
    m12w_ustatus_counters ca;
    run(&a, &ca, buf, len, 0, r);
    if (HEADERS[h].kind == 0) {
        if (a.n != 0 || ca.frames != 0 || ca.malformed != 1)
            fail(idx, seed_, buf, len, "titre piégé : une trame d'état sans vrai CODE a produit un état");
    } else if (HEADERS[h].kind == 2) {
        if (a.n != 1 || ca.frames != 1)
            fail(idx, seed_, buf, len, "titre piégé : la trame ECHO n'est pas sortie une fois");
        const m12w_ustatus_event *e = &a.ev[0];
        if (e->kind != M12W_USTATUS_ECHO || strcmp(e->token, "abc-123") != 0 || e->has_code || e->code != 0 ||
            e->online != M12W_USTATUS_ONLINE_UNKNOWN || e->result != M12W_USTATUS_RESULT_NONE || e->pages != -1 ||
            e->job_phase != M12W_USTATUS_PHASE_NONE)
            fail(idx, seed_, buf, len, "titre piégé : un champ a été fabriqué dans une trame d'écho");
    } else {
        if (a.n != 1 || ca.frames != 1)
            fail(idx, seed_, buf, len, "titre piégé : la trame JOB n'est pas sortie une fois");
        const m12w_ustatus_event *e = &a.ev[0];
        if (e->kind != M12W_USTATUS_JOB || e->has_code || e->code != 0 || e->online != M12W_USTATUS_ONLINE_UNKNOWN ||
            e->result != M12W_USTATUS_RESULT_NONE || e->pages != -1 || e->job_phase != HEADERS[h].phase)
            fail(idx, seed_, buf, len, "titre piégé : un champ a été fabriqué par un NAME= ou un DISPLAY=");
    }
    n_titled++;
    one(idx, seed_, buf, len, r);
}

int main(int argc, char **argv)
{
    const fz_args a = fz_parse_args(argc, argv);
    fz_quiet();
    uint8_t *buf = malloc(CAP);
    if (buf == NULL)
        return 2;
    for (uint64_t k = 0; k < a.cases; k++) {
        const uint64_t idx = a.first + k;
        fz_rng r;
        fz_seed_case(&r, a.seed, idx);
        size_t len = 0;
        switch (fz_below(&r, 10)) {
        case 6: /* octets au hasard */
            len = fz_below(&r, 600);
            for (size_t i = 0; i < len; i++)
                buf[i] = (uint8_t)fz_next(&r);
            break;
        case 7: { /* salade de fragments du dictionnaire et d'octets au hasard */
            const unsigned parts = 1u + fz_below(&r, 60);
            for (unsigned p = 0; p < parts && len + 64 < CAP; p++) {
                if (fz_chance(&r, 75)) {
                    const char *w = DICT[fz_below(&r, (uint32_t)NDICT)];
                    memcpy(buf + len, w, strlen(w));
                    len += strlen(w);
                } else {
                    buf[len++] = (uint8_t)fz_next(&r);
                }
            }
            break;
        }
        case 8: /* titre piégé : attendu exact */
            titled_case(idx, a.seed, &r, buf);
            continue;
        case 9: { /* une trame, puis une très longue ligne (avec ou sans fin) et une autre trame */
            const seed *s = &SEEDS[fz_below(&r, (uint32_t)NSEEDS)];
            memcpy(buf, s->p, s->n);
            len = s->n;
            size_t run_len = 100u + fz_below(&r, 3000);
            if (run_len > CAP - len - 200)
                run_len = CAP - len - 200;
            const uint8_t fill = (uint8_t)(fz_chance(&r, 50) ? 'x' : fz_next(&r));
            for (size_t i = 0; i < run_len; i++)
                buf[len++] = (uint8_t)((fill == '\r' || fill == '\n' || fill == 0x0C) ? 'y' : fill);
            if (fz_chance(&r, 70)) {
                buf[len++] = '\r';
                buf[len++] = '\n';
            }
            const seed *t = &SEEDS[fz_below(&r, (uint32_t)NSEEDS)];
            memcpy(buf + len, t->p, t->n);
            len += t->n;
            break;
        }
        default: { /* mutation d'une ou deux trames de départ */
            const seed *s = &SEEDS[fz_below(&r, (uint32_t)NSEEDS)];
            memcpy(buf, s->p, s->n);
            len = s->n;
            if (fz_chance(&r, 30)) {
                const seed *t = &SEEDS[fz_below(&r, (uint32_t)NSEEDS)];
                memcpy(buf + len, t->p, t->n);
                len += t->n;
            }
            /* une fois sur dix, la trame intacte : le harnais doit voir des trames acceptées, pas seulement des refus */
            if (!fz_chance(&r, 10))
                fz_mutate(&r, buf, &len, CAP, DICT, NDICT);
            break;
        }
        }
        one(idx, a.seed, buf, len, &r);
    }
    free(buf);
    printf("fuzz_ustatus : %llu cas (graine %llu, du cas %llu) : %llu évènements (DEVICE %llu, INFO %llu, JOB %llu, PAGE %llu, "
           "ECHO %llu), %llu trames rejetées, %llu lignes jetées, %llu titres piégés, 0 faute\n",
           (unsigned long long)a.cases, (unsigned long long)a.seed, (unsigned long long)a.first, n_events,
           n_kind[M12W_USTATUS_DEVICE], n_kind[M12W_USTATUS_INFO_STATUS], n_kind[M12W_USTATUS_JOB], n_kind[M12W_USTATUS_PAGE],
           n_kind[M12W_USTATUS_ECHO], n_malformed, n_discarded, n_titled);
    /* un harnais qui n'accepte presque jamais ne teste que le refus : au moins 2 % des cas avec une trame acceptée */
    if (a.cases >= 1000 && n_cases_with_event * 50u < a.cases) {
        fprintf(fz_err, "fuzz_ustatus: trop peu de cas avec une trame acceptée (%llu sur %llu) : le chemin nominal n'est plus couvert\n",
                n_cases_with_event, (unsigned long long)a.cases);
        return 1;
    }
    return 0;
}
