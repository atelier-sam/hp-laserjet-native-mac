/* Fuzz de l'AUTOMATE D'ÉTATS du filtre (src/printer.c) : ce que le filtre fait des trames du canal retour, de l'horloge et de
 * l'ordre des appels. L'analyseur (ustatus.c) a son fuzz ; ici on exige de la politique d'attente et de l'émetteur d'états, quelle
 * que soit la suite de trames, de dates et d'appels :
 *   - aucune faute mémoire (ASan/UBSan), aucun appel qui plante, même hors séquence (finish au milieu, wait_job_end avant tout,
 *     pompe ou arrêt NULL, jeton ou raison hostiles) ;
 *   - TOUT s'écrit dans des formes connues : chaque ligne de stderr est un STATE:/INFO:/DEBUG:/ERROR:/WARNING: construit d'une
 *     raison et d'un texte CONSTANTS (aucun contrôle, aucun octet de DISPLAY= ou de NAME= ni de jeton d'écho, planté avec une
 *     marque) ;
 *   - STATE: l'ensemble des raisons posées (relu dans les lignes) est celui de p->posed, jamais plus de M12W_PRINTER_REASONS_MAX,
 *     jamais posé deux fois, jamais retiré sans avoir été posé, jamais `STATE: none` ; M12W_PRINTER_LINES_MAX lignes budgétées au
 *     plus (hors retrait et finish), UNE seule ligne DEBUG du plafond, qui n'existe que si un changement a été refusé ;
 *   - finish : plus AUCUNE raison posée, plus de message INFO: affiché, plus de différé ; un second finish n'écrit rien ;
 *   - ANTI-REBOND : deux écritures d'un état ne se suivent jamais à moins de T_DEBOUNCE_MS, un différé s'écrit dès le délai écoulé
 *     (jamais perdu), A puis B puis A dans la fenêtre ne produit AUCUNE ligne, un état répété ne produit rien ;
 *   - CANAL FERMÉ (P11) : dès que la pompe a rendu -1, plus aucune trame ne peut venir ; l'anti-rebond n'a plus d'objet, donc plus rien n'est
 *     différé et l'état affiché est le DERNIER ÉTAT LU (sauf ce que le plafond de lignes ou le tableau plein a refusé, jamais une 201e
 *     ligne). La fermeture se joue à tout moment, y compris DANS la fenêtre d'anti-rebond et avec deux trames lues d'un même bloc (le
 *     rouge intermittent de test_nine_distinct_states_in_a_row), la moitié des cas avec le rappel d'emit.c (main.c : closed_adapter), l'autre
 *     sans (les attentes du filtre disent alors elles-mêmes la fermeture) ;
 *   - l'INTERPRÉTATION des trames est celle de l'en-tête : un second analyseur reçoit les mêmes octets et son flux d'évènements
 *     est l'oracle (classe du dernier état, écho au bon jeton, JOB END RESULT=OK = DONE, annulation = CANCELED, un END sans
 *     RESULT n'est qu'un signe de vie, rien n'est compté avant la marque de l'épilogue) ;
 *   - TOUTE attente rend son verdict avant son plafond plus un dépassement de pompe, jamais avant son échéance quand elle conclut
 *     à un délai, et chaque verdict écrit exactement le message qu'il doit (ou rien : arrêt demandé, fin normale) ;
 *   - la même graine donne les mêmes lignes, les mêmes verdicts et les mêmes compteurs (chaque cas est joué deux fois).
 * Rien n'est lu dans l'environnement, rien ne dort : l'horloge est injectée et la pompe est un calendrier d'arrivées d'octets
 * (une trame, ou un morceau de trame, à une date) auquel les phases du cas viennent ajouter des réponses.
 *
 * Usage : fuzz_printer N GRAINE [PREMIER_CAS] ; un cas en échec est conservé dans fuzz-fail-printer-<cas>.txt et se rejoue seul :
 * fuzz_printer 1 GRAINE CAS (voir `make fuzz`). Les cas se répartissent en profils : l'ordre légal du cycle de vie, un ordre
 * quelconque, l'imprimante bavarde (le plafond de lignes), le BORD du plafond (sonde, attentes et JOB END quand il reste 0 à 12 lignes ;
 * c'est là qu'a été trouvé, au cas 32444 de la graine 1, le défaut corrigé par c8e8dd7), le tableau de huit raisons, le JOB END sous
 * un flux de signes de vie.
 *
 * Contrat de la pompe simulée (celui de m12w_emit_pump) : rend 1 si des octets sont arrivés (et les a remis au puits), 0 au bout du
 * délai ou sur un signal (le temps a passé), -1 quand le canal est fermé SANS avoir remis d'octets dans cet appel. */
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "fuzz.h"
#include "log.h"
#include "printer.h"
#include "states.h"
#include "ustatus.h"

#define MARK "QLEAKQ" /* planté dans tout ce que l'imprimante peut renvoyer de libre : ne doit JAMAIS ressortir */
#define J_MS 150      /* dépassement maximal d'un tour de pompe sur son délai (poll rend parfois la main en retard) */
#define POOL_BYTES (96u * 1024u)
#define TRACE_BYTES (128u * 1024u)
#define MAX_SCHED 320u

/* ---------------------------------------------------------------- oracle : tables dérivées de states.c */

#define MAX_R 64u
#define MAX_T 256u
static char ALLOWED_R[MAX_R][M12W_REASON_MAX + 1u];
static unsigned N_R;
static char TEXTS[MAX_T][M12W_PRINTER_TEXT_MAX];
static unsigned N_T;
/* codes par famille de classe : 0 prêt/info, 1 récupérable, 2 fatal */
static unsigned CODES[3][128];
static unsigned N_CODES[3];

static void add_reason(const char *r)
{
    if (r == NULL)
        return;
    for (unsigned i = 0; i < N_R; i++)
        if (strcmp(ALLOWED_R[i], r) == 0)
            return;
    if (N_R < MAX_R && strlen(r) <= M12W_REASON_MAX)
        memcpy(ALLOWED_R[N_R++], r, strlen(r) + 1u);
}

static void add_text(const char *t)
{
    if (t == NULL)
        return;
    for (unsigned i = 0; i < N_T; i++)
        if (strcmp(TEXTS[i], t) == 0)
            return;
    if (N_T < MAX_T)
        (void)snprintf(TEXTS[N_T++], sizeof TEXTS[0], "%s", t);
}

static void add_code(int cls, unsigned code)
{
    if (N_CODES[cls] < 128u)
        CODES[cls][N_CODES[cls]++] = code;
}

static void init_tables(void)
{
    size_t n = 0;
    const m12w_state_entry *tab = m12w_states_table(&n);
    for (size_t i = 0; i < n; i++) {
        add_reason(tab[i].reason);
        add_text(tab[i].text_fr);
        add_text(tab[i].text_en);
        const int k = tab[i].cls == M12W_STATE_RECOVERABLE ? 1 : tab[i].cls == M12W_STATE_FATAL ? 2 : 0;
        add_code(k, tab[i].lo);
        add_code(k, tab[i].hi);
        add_code(k, tab[i].lo + (tab[i].hi - tab[i].lo) / 2u);
    }
    /* les règles de famille et le fourre-tout : leurs raisons et leurs textes, relus par la table elle-même */
    static const unsigned SAMPLE[] = {40000u, 40999u, 41000u, 41999u, 50000u, 50999u, 12345u, 10209u, 99999u, 0u, 1u};
    for (size_t i = 0; i < sizeof SAMPLE / sizeof SAMPLE[0]; i++)
        for (int o = 0; o < 3; o++)
            for (int l = 0; l < 2; l++) {
                const m12w_state st = m12w_state_lookup(SAMPLE[i], (m12w_ustatus_online)o, (m12w_lang)l);
                add_reason(st.reason);
                add_text(st.text);
            }
    add_code(1, 41000u);
    add_code(1, 41999u);
    add_code(2, 40001u);
    add_code(2, 40999u);
    add_code(2, 50999u);
}

/* ---------------------------------------------------------------- le cas */

typedef struct {
    long long at;
    size_t off, n;
} deliv;

/* Le modèle des évènements : ce que l'en-tête de printer.h dit que le filtre doit avoir compris, calculé à partir du flux
 * d'évènements d'un SECOND analyseur qui reçoit les mêmes octets. */
typedef struct {
    m12w_state_class att_cls;
    int frame_seen, echo_seen;
    unsigned long echo_other, early, late;
    int outcome; /* 0 rien, 1 OK, 2 annulé : le PREMIER verdict reçu après la marque */
    m12w_ustatus_result who;
    long long progress, exit_ms, epi_ms;
    char token[M12W_ECHO_TOKEN_MAX + 1u];
    int token_set;
    int marked;
    unsigned last_code;
    m12w_ustatus_online last_online; /* ce que la DERNIÈRE trame d'état a dit, lu par l'analyseur de l'oracle */
    unsigned long state_events; /* trames d'état lues (avec CODE=), pour savoir qu'une trame a bien été lue UNE fois */
    int sub_valid; /* la dernière vue SOUMISE à l'affichage : une raison et son texte, ou « prêt » */
    m12w_printer_view sub;
} mdl;

typedef struct {
    uint64_t idx, seed;
    fz_rng r;
    m12w_printer p;
    m12w_ustatus shadow;
    mdl m;
    long long now;
    int proof_echo;
    m12w_lang lang;
    m12w_durations dur;
    int maxdur;
    /* capture de stderr */
    FILE *ms;
    char *cap;
    size_t capsz, capoff;
    /* relecture des lignes */
    char P[M12W_PRINTER_REASONS_MAX][M12W_REASON_MAX + 1u];
    unsigned nP, budgeted, cap_lines, refused_lines, fatal_errors, ignored_lines;
    char info_now[M12W_PRINTER_TEXT_MAX + 64u];
    int exempt; /* l'opération en cours est un retrait ou un finish : ses lignes ne sont pas budgétées */
    unsigned op_err, op_warn, op_soft, op_info_empty;
    int retracting; /* op_retract en cours : son `INFO:` vide est une ligne BUDGÉTÉE (le STATE: - du retrait ne l'est jamais) */
    char op_err_text[320], op_warn_text[320];
    char hreasons[48][M12W_REASON_MAX + 1u];
    unsigned nh;
    /* pompe */
    deliv sched[MAX_SCHED];
    size_t nsched, snext, pooln;
    long long close_at, stop_at, guard_until;
    int closed_seen, closed_loop, stop_seen, in_jobend, null_pump;
    int wired;       /* la pompe simulée rappelle m12w_printer_closed à la fermeture, comme emit.c (m12w_emit_set_back_closed) */
    int closed_ever; /* la pompe a rendu -1 une fois dans ce cas : le canal est fermé pour le reste du cas (closed_seen, lui, est par attente) */
    int null_ran;    /* une attente a tourné sans pompe : le filtre peut avoir tenu le canal pour fermé, sans que le banc le sache */
    unsigned long pump_calls_op;
    int chatty, tainted, bench_posed, clean;
    unsigned flap;
    /* verdicts du dernier bloc */
    uint64_t hash;
    size_t tracen;
    unsigned nops;
} cx;

static cx *G;
static uint8_t POOL[POOL_BYTES];
static char TRACE[TRACE_BYTES];

/* compteurs du résumé et de la garde de couverture */
static struct {
    unsigned long long cases, ops, events, lines, flaps, abas, abas_full, repeats, repeats_full, settles, caps, refusals, finishes;
    unsigned long long probe[4], attn[4], front[4], jobend[6], dur_checks;
    unsigned long long closes, closes_deferred, closes_capped;
} S;

static void tr(cx *c, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
static void tr(cx *c, const char *fmt, ...)
{
    if (c->tracen + 256u >= TRACE_BYTES)
        return;
    va_list ap;
    va_start(ap, fmt);
    const int n = vsnprintf(TRACE + c->tracen, 240, fmt, ap);
    va_end(ap);
    if (n > 0) {
        c->tracen += (size_t)(n < 239 ? n : 239);
        TRACE[c->tracen++] = '\n';
    }
}

static void fail(const char *fmt, ...) __attribute__((format(printf, 1, 2), noreturn));
static void fail(const char *fmt, ...)
{
    char msg[512];
    va_list ap;
    va_start(ap, fmt);
    (void)vsnprintf(msg, sizeof msg, fmt, ap);
    va_end(ap);
    stderr = fz_err;
    fprintf(fz_err, "fuzz_printer: cas %llu (graine %llu) : %s\n", (unsigned long long)G->idx, (unsigned long long)G->seed, msg);
    const size_t from = G->tracen > 6000u ? G->tracen - 6000u : 0u;
    fprintf(fz_err, "--- les dernières opérations ---\n%.*s--- fin ---\n", (int)(G->tracen - from), TRACE + from);
    if (G->ms != NULL && fflush(G->ms) == 0 && G->cap != NULL) {
        const size_t cf = G->capsz > 3000u ? G->capsz - 3000u : 0u;
        fprintf(fz_err, "--- les dernières lignes écrites par le filtre ---\n%.*s--- fin ---\n", (int)(G->capsz - cf), G->cap + cf);
    }
    fz_dump("printer", G->idx, G->seed, "txt", TRACE, G->tracen);
    exit(1);
}

static uint32_t below(cx *c, uint32_t n)
{
    return fz_below(&c->r, n);
}

static int chance(cx *c, uint32_t pct)
{
    return fz_chance(&c->r, pct);
}

static void hash_bytes(cx *c, const void *d, size_t n)
{
    const uint8_t *b = d;
    for (size_t i = 0; i < n; i++)
        c->hash = (c->hash ^ b[i]) * 0x100000001B3ull;
}

static void hash_num(cx *c, long long v)
{
    hash_bytes(c, &v, sizeof v);
}

/* ---------------------------------------------------------------- relecture des lignes écrites par le filtre */

static int starts(const char *s, const char *prefix)
{
    return strncmp(s, prefix, strlen(prefix)) == 0;
}

static int has_mark(const char *s)
{
    return strstr(s, MARK) != NULL;
}

/* « 45 s », « 10 minutes », « 500 ms » : la même règle que les messages du filtre, écrite à part. */
static void fmt_ref(char *out, size_t cap, int ms)
{
    if (ms < 0) /* une durée n'est jamais négative : « 0 ms », jamais des millisecondes négatives */
        ms = 0;
    if (ms >= 120000)
        (void)snprintf(out, cap, "%d minutes", ms / 60000);
    else if (ms >= 1000)
        (void)snprintf(out, cap, "%d s", ms / 1000);
    else
        (void)snprintf(out, cap, "%d ms", ms);
}

static int info_text_ok(cx *c, const char *t)
{
    if (t[0] == '\0')
        return 1;
    if (starts(t, "l'imprimante ne répond pas encore")) {
        char d[32], want[160];
        fmt_ref(d, sizeof d, c->dur.ms[M12W_T_PROBE_MS]);
        (void)snprintf(want, sizeof want, "l'imprimante ne répond pas encore : attente de sa réponse (au plus %s)", d);
        return strcmp(t, want) == 0;
    }
    for (unsigned i = 0; i < N_T; i++) {
        const size_t k = strlen(TEXTS[i]);
        if (strncmp(t, TEXTS[i], k) != 0)
            continue;
        if (t[k] == '\0')
            return 1;
        if (starts(t + k, " (code ")) { /* « (code N) » : N est un code de 1 à 5 chiffres */
            const char *d = t + k + 7;
            unsigned digits = 0;
            while (d[digits] >= '0' && d[digits] <= '9')
                digits++;
            if (digits >= 1u && digits <= 5u && strcmp(d + digits, ")") == 0)
                return 1;
        }
    }
    return 0;
}

static int reason_allowed(cx *c, const char *r)
{
    for (unsigned i = 0; i < N_R; i++)
        if (strcmp(ALLOWED_R[i], r) == 0)
            return 1;
    for (unsigned i = 0; i < c->nh; i++)
        if (strcmp(c->hreasons[i], r) == 0)
            return 1;
    return 0;
}

static int posed_idx(const cx *c, const char *r)
{
    for (unsigned i = 0; i < c->nP; i++)
        if (strcmp(c->P[i], r) == 0)
            return (int)i;
    return -1;
}

static void check_line(cx *c, const char *s, size_t n, int ev)
{
    char line[1200];
    if (n >= sizeof line)
        fail("ligne de %zu octets (plus longue que ce que l'enregistreur écrit)", n);
    memcpy(line, s, n);
    line[n] = '\0';
    for (size_t i = 0; i < n; i++)
        if ((unsigned char)line[i] < 0x20 || (unsigned char)line[i] == 0x7f)
            fail("octet de contrôle 0x%02x dans la ligne « %s »", (unsigned)(unsigned char)line[i], line);
    if (has_mark(line))
        fail("FUITE : un octet venu de l'imprimante (DISPLAY=, NAME= ou jeton) est dans la ligne « %s »", line);
    S.lines++;
    if (starts(line, "STATE: ")) {
        const char sign = line[7];
        const size_t len = n - 8u;
        if ((sign != '+' && sign != '-') || n < 8u + 7u || len >= M12W_REASON_MAX + 7u || strcmp(line + n - 6u, "-error") != 0)
            fail("ligne STATE: mal formée « %s »", line);
        char r[M12W_REASON_MAX + 8u];
        memcpy(r, line + 8, len - 6u);
        r[len - 6u] = '\0';
        if (!m12w_log_reason_valid(r))
            fail("STATE: avec une raison hors [a-z-] « %s »", line);
        if (!reason_allowed(c, r))
            fail("STATE: avec une raison que ni la table ni le banc n'ont donnée « %s »", line);
        const int at = posed_idx(c, r);
        if (sign == '+') {
            if (c->exempt)
                fail("un retrait ou finish a POSÉ une raison « %s »", line);
            if (at >= 0)
                fail("raison posée deux fois « %s »", line);
            if (c->nP >= M12W_PRINTER_REASONS_MAX)
                fail("plus de %u raisons posées à la fois (« %s »)", M12W_PRINTER_REASONS_MAX, line);
            memcpy(c->P[c->nP++], r, strlen(r) + 1u);
        } else {
            if (at < 0)
                fail("on retire une raison que le filtre n'a pas posée « %s »", line);
            memmove(c->P[at], c->P[c->nP - 1u], sizeof c->P[0]);
            c->nP--;
        }
        if (!c->exempt)
            c->budgeted++;
    } else if (strcmp(line, "INFO:") == 0 || starts(line, "INFO: ")) {
        const char *t = line[5] == ' ' ? line + 6 : line + 5;
        if (!info_text_ok(c, t))
            fail("INFO: avec un texte que la table ne donne pas « %s »", line);
        if (c->exempt && t[0] != '\0')
            fail("un retrait ou finish a écrit un message INFO: non vide « %s »", line);
        if (!c->exempt || (c->retracting && t[0] == '\0'))
            c->budgeted++;
        if (t[0] == '\0')
            c->op_info_empty++;
        /* précision explicite : même coupe que la taille du tampon, mais gcc 12 (Linux) ne peut plus y voir une troncature à -Werror */
        (void)snprintf(c->info_now, sizeof c->info_now, "%.*s", (int)(sizeof c->info_now - 1u), t);
        if (starts(t, "l'imprimante ne répond pas encore"))
            c->op_soft++;
    } else if (starts(line, "DEBUG: ")) {
        const char *t = line + 7;
        if (starts(t, "plafond de ")) {
            c->cap_lines++;
            if (c->cap_lines > 1u)
                fail("la ligne DEBUG du plafond est écrite deux fois");
        } else if (starts(t, "raison d'état refusée : ")) {
            c->refused_lines++;
            if (c->refused_lines > 1u)
                fail("la ligne DEBUG d'une raison refusée est écrite deux fois");
        } else if (starts(t, "état ignoré : code ")) {
            if (c->exempt)
                fail("un retrait ou finish a écrit un DEBUG d'état ignoré");
            c->budgeted++;
            c->ignored_lines++;
        } else {
            fail("DEBUG: inconnu « %s »", line);
        }
    } else if (starts(line, "ERROR: ") || starts(line, "WARNING: ")) {
        if (ev)
            fail("un évènement du canal retour a écrit un message d'échec « %s »", line);
        const int err = line[0] == 'E';
        const char *t = line + (err ? 7 : 9);
        static const char *const HEADS[] = {"l'imprimante ne répond pas (aucune réponse en ",
                                            "l'imprimante signale une panne qu'attendre ne règle pas : ",
                                            "intervention non faite après ",
                                            "le travail a été annulé ",
                                            "le canal retour de l'imprimante s'est fermé ",
                                            "l'imprimante n'a pas confirmé la fin du travail ",
                                            "l'imprimante n'a pas accepté la fin du travail en ",
                                            "l'imprimante n'accepte plus de données"};
        int known = 0;
        for (size_t i = 0; i < sizeof HEADS / sizeof HEADS[0]; i++)
            if (starts(t, HEADS[i]))
                known = 1;
        if (!known)
            fail("message d'échec inconnu « %s »", line);
        if (starts(t, "l'imprimante signale une panne qu'attendre ne règle pas : ")) {
            c->fatal_errors++;
            if (c->fatal_errors > 1u)
                fail("l'ERROR: de la panne fatale est écrit deux fois dans le même travail");
        }
        if (err) {
            c->op_err++;
            (void)snprintf(c->op_err_text, sizeof c->op_err_text, "%s", t);
        } else {
            c->op_warn++;
            (void)snprintf(c->op_warn_text, sizeof c->op_warn_text, "%s", t);
        }
    } else {
        fail("ligne inconnue « %s »", line);
    }
    if (c->budgeted > M12W_PRINTER_LINES_MAX)
        fail("%u lignes budgétées : le plafond est %u", c->budgeted, M12W_PRINTER_LINES_MAX);
}

/* Lit ce qui a été écrit sur stderr depuis le dernier appel, ligne par ligne. ev : ces lignes viennent d'un évènement. */
static void drain(cx *c, int ev)
{
    if (fflush(c->ms) != 0)
        fail("fflush de la capture");
    while (c->capoff < c->capsz) {
        const char *s = c->cap + c->capoff;
        const char *nl = memchr(s, '\n', c->capsz - c->capoff);
        if (nl == NULL)
            fail("une ligne écrite sans fin de ligne");
        const size_t n = (size_t)(nl - s);
        check_line(c, s, n, ev);
        hash_bytes(c, s, n + 1u);
        c->capoff += n + 1u;
    }
}

/* ---------------------------------------------------------------- horloge, arrêt, pompe, calendrier */

static long long fclock(void *ctx)
{
    return ((cx *)ctx)->now;
}

static int fstop(void)
{
    if (G->stop_at >= 0 && G->now >= G->stop_at) {
        G->stop_seen = 1;
        return 1;
    }
    return 0;
}

static void mirror(cx *c);

/* Les octets vont aux deux analyseurs (le nôtre et celui de l'oracle), puis les lignes qui en sont sorties sont relues. */
static void deliver(cx *c, const uint8_t *b, size_t n)
{
    m12w_printer_feed(b, n, &c->p);
    m12w_ustatus_feed(&c->shadow, b, n);
    drain(c, 1);
    mirror(c);
}

static void deliver_tick(cx *c)
{
    m12w_printer_feed(NULL, 0, &c->p);
    drain(c, 1);
}

static int sched_closed(const cx *c)
{
    return c->close_at >= 0 && c->now >= c->close_at;
}

static void sched_add(cx *c, long long at, const uint8_t *b, size_t n)
{
    if (n == 0 || c->nsched >= MAX_SCHED || c->pooln + n > POOL_BYTES)
        return;
    if (c->close_at >= 0 && (at > c->close_at || sched_closed(c)))
        return;
    memcpy(POOL + c->pooln, b, n);
    size_t pos = c->nsched;
    while (pos > c->snext && c->sched[pos - 1u].at > at) {
        c->sched[pos] = c->sched[pos - 1u];
        pos--;
    }
    c->sched[pos].at = at;
    c->sched[pos].off = c->pooln;
    c->sched[pos].n = n;
    c->nsched++;
    c->pooln += n;
}

static void pump_guard(cx *c)
{
    if (c->now > c->guard_until)
        fail("ATTENTE SANS BORNE : l'horloge a avancé jusqu'à %lld ms (limite %lld) sans que l'opération rende son verdict", c->now,
             c->guard_until);
    if (++c->pump_calls_op > 4000000ul)
        fail("ATTENTE SANS BORNE : plus de 4 000 000 de tours de pompe dans une seule opération");
}

static int fpump(void *ctx, int timeout_ms)
{
    cx *c = ctx;
    pump_guard(c);
    if (timeout_ms < 0 || timeout_ms > M12W_WAIT_STEP_MS)
        fail("la pompe reçoit un délai de %d ms : un tour d'attente dure %d ms au plus (l'arrêt doit rester réactif)", timeout_ms,
             M12W_WAIT_STEP_MS);
    if (c->in_jobend && !c->m.marked && timeout_ms > 0) { /* le tour de vidage (délai 0) est fini : la marque de l'épilogue est posée */
        c->m.marked = 1;
        c->m.epi_ms = c->now;
    }
    const int have = c->snext < c->nsched;
    const long long horizon = c->now + (timeout_ms > 0 ? timeout_ms : 0);
    if (have && c->sched[c->snext].at <= horizon) {
        if (c->sched[c->snext].at > c->now)
            c->now = c->sched[c->snext].at;
        const deliv d = c->sched[c->snext++];
        const m12w_state_class before = c->m.att_cls;
        deliver(c, POOL + d.off, d.n);
        if (c->in_jobend && c->m.marked && before == M12W_STATE_RECOVERABLE && c->m.att_cls != M12W_STATE_RECOVERABLE)
            c->m.exit_ms = c->now;
        return 1;
    }
    if (!have && c->close_at >= 0 && c->close_at <= horizon) { /* le canal se ferme : poll rend la main sur la fermeture */
        if (c->close_at > c->now)
            c->now = c->close_at;
        c->closed_seen = 1;
        if (timeout_ms > 0) /* un tour d'attente (les tours de vidage, à 0 ms, ne ferment rien pour la boucle d'attente) */
            c->closed_loop = 1;
        if (!c->closed_ever) {
            c->closed_ever = 1;
            if (c->wired) { /* emit.c : channel_lost() rappelle le puits au moment où le descripteur est lâché, après les derniers octets */
                m12w_printer_closed(&c->p);
                drain(c, 1);
            }
        }
        return -1;
    }
    if (timeout_ms <= 0)
        return 0;
    long long adv = timeout_ms;
    const uint32_t k = below(c, 100);
    if (k < 3)
        adv = 1 + (long long)below(c, (uint32_t)timeout_ms); /* un signal : la pompe rend la main avant le délai */
    else if (k < 10)
        adv += (long long)below(c, J_MS + 1u); /* poll rend la main un peu après le délai */
    c->now += adv;
    deliver_tick(c); /* idle_tick d'emit.c : le temps a passé sans octet */
    return 0;
}

/* ---------------------------------------------------------------- fabrication des trames */

static size_t put(uint8_t *o, size_t n, size_t cap, const char *s)
{
    const size_t k = strlen(s);
    if (n + k > cap)
        return n;
    memcpy(o + n, s, k);
    return n + k;
}

static size_t putf(uint8_t *o, size_t n, size_t cap, const char *fmt, ...) __attribute__((format(printf, 4, 5)));
static size_t putf(uint8_t *o, size_t n, size_t cap, const char *fmt, ...)
{
    char tmp[256];
    va_list ap;
    va_start(ap, fmt);
    (void)vsnprintf(tmp, sizeof tmp, fmt, ap);
    va_end(ap);
    return put(o, n, cap, tmp);
}

/* Ce que l'imprimante peut mettre de libre dans DISPLAY= et NAME= : la marque, des contrôles, de fausses lignes de journal et de
 * fausses clés. Ce texte ne doit JAMAIS ressortir, et une fausse clé après un CR LF est une vraie clé pour l'analyseur : l'oracle
 * la lit comme lui. */
static size_t payload(cx *c, uint8_t *o, size_t n, size_t cap)
{
    static const char *const BITS[] = {
        MARK,           "\x1b[31m",        "STATE: +evil-error", "ERROR: forged", "INFO: forged",  "CODE=40021",
        "ONLINE=FALSE", "RESULT=OK",       "\\\"",               "%s%n%x",        "\xff\xfe",      "\t",
        "@PJL ECHO x",  "\r\nCODE=41102",  "\r\nRESULT=OK\r\n",  "\r\nSTATE: -x-error"};
    n = put(o, n, cap, MARK);
    if (c->clean) /* les scénarios d'anti-rebond veulent des trames lues comme écrites */
        return n;
    const unsigned k = below(c, 4);
    for (unsigned i = 0; i < k; i++) {
        if (chance(c, 85))
            n = put(o, n, cap, BITS[below(c, sizeof BITS / sizeof BITS[0])]);
        else if (n < cap)
            o[n++] = (uint8_t)(1u + below(c, 254));
    }
    return n;
}

static unsigned pick_code(cx *c, int cls)
{
    if (cls < 0 || cls > 2)
        return chance(c, 50) ? below(c, 100000) : (unsigned)fz_interesting(&c->r) % 100000u;
    if (N_CODES[cls] == 0)
        return 41000u;
    return CODES[cls][below(c, N_CODES[cls])];
}

/* Une trame d'état : DEVICE ou INFO STATUS, avec ou sans ONLINE, DISPLAY= et NAME= piégés, les lignes dans un ordre quelconque. */
static size_t frame_state(cx *c, uint8_t *o, size_t cap, int info, unsigned code, int online)
{
    size_t n = put(o, 0, cap, info ? "@PJL INFO STATUS\r\n" : "@PJL USTATUS DEVICE\r\n");
    const int order = (int)below(c, 3);
    for (int part = 0; part < 4; part++) {
        const int w = (part + order) % 4;
        if (w == 0)
            n = putf(o, n, cap, "CODE=%u\r\n", code);
        else if (w == 1 && online != 0)
            n = put(o, n, cap, online == 1 ? "ONLINE=FALSE\r\n" : "ONLINE=TRUE\r\n");
        else if (w == 2 && chance(c, 80)) {
            n = put(o, n, cap, "DISPLAY=\"");
            n = payload(c, o, n, cap);
            n = put(o, n, cap, "\"\r\n");
        } else if (w == 3 && chance(c, 40)) {
            n = put(o, n, cap, "NAME=\"");
            n = payload(c, o, n, cap);
            n = put(o, n, cap, "\"\r\n");
        }
    }
    return put(o, n, cap, "\f");
}

static size_t frame_job(cx *c, uint8_t *o, size_t cap, int phase, int result)
{
    static const char *const PH[] = {"START", "END", "CANCELED"};
    static const char *const RES[] = {"OK", "USER_CANCELED", "HOST_CANCELED", "RESOURCE_CANCELED", "WEIRD"};
    size_t n;
    if (chance(c, 50)) {
        n = put(o, 0, cap, "@PJL USTATUS JOB\r\n");
        n = putf(o, n, cap, "%s\r\n", PH[phase]);
    } else {
        n = putf(o, 0, cap, "@PJL USTATUS JOB %s\r\n", PH[phase]);
    }
    if (chance(c, 70)) {
        n = put(o, n, cap, "NAME=\"");
        n = payload(c, o, n, cap);
        n = put(o, n, cap, "\"\r\n");
    }
    if (chance(c, 50))
        n = putf(o, n, cap, "PAGES=%u\r\n", below(c, 40));
    if (result >= 0)
        n = putf(o, n, cap, "RESULT=%s\r\n", RES[result]);
    return put(o, n, cap, "\f");
}

static size_t frame_page(cx *c, uint8_t *o, size_t cap)
{
    size_t n = put(o, 0, cap, "@PJL USTATUS PAGE\r\n");
    n = putf(o, n, cap, "PAGES=%u\r\n", below(c, 40));
    return put(o, n, cap, "\f");
}

/* which : 0 le jeton du travail, 1 un autre jeton bien formé (réponse périmée), 2 le nôtre augmenté d'un caractère, 3 hors forme. */
static size_t frame_echo(cx *c, uint8_t *o, size_t cap, int which)
{
    size_t n = chance(c, 25) ? put(o, 0, cap, "@PJL INFO PAGECOUNT\r\n427\r\n\f") : 0;
    n = put(o, n, cap, "@PJL ECHO ");
    switch (which) {
    case 0:
        n = put(o, n, cap, c->m.token_set ? c->m.token : "none");
        break;
    case 1:
        n = putf(o, n, cap, MARK "-%x", below(c, 100000));
        break;
    case 2:
        n = put(o, n, cap, c->m.token_set ? c->m.token : "none");
        n = put(o, n, cap, "x");
        break;
    default:
        n = put(o, n, cap, below(c, 2) ? "a b" : "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        break;
    }
    return put(o, n, cap, "\r\n\f");
}

static const char *const DICT[] = {"@PJL USTATUS DEVICE\r\n", "@PJL USTATUS JOB\r\n", "@PJL USTATUS PAGE\r\n", "@PJL INFO STATUS\r\n",
                                   "@PJL ECHO ", "CODE=", "ONLINE=TRUE\r\n", "ONLINE=FALSE\r\n", "RESULT=OK\r\n", "END\r\n",
                                   "CANCELED\r\n", "START\r\n", "\r\n", "\f", "\"", "41102", "40021", "50003", "00041", "99999"};
#define NDICT (sizeof DICT / sizeof DICT[0])

/* Un morceau quelconque du canal : une trame de n'importe quel genre, entière ou abîmée, ou du bruit. */
static size_t gen_chunk(cx *c, uint8_t *o, size_t cap)
{
    size_t n = 0;
    const uint32_t k = below(c, 100);
    if (k < 36)
        n = frame_state(c, o, cap, chance(c, 30), pick_code(c, (int)below(c, 4) - 1), (int)below(c, 3));
    else if (k < 46)
        n = frame_job(c, o, cap, (int)below(c, 3), chance(c, 25) ? -1 : (int)below(c, 5));
    else if (k < 53)
        n = frame_page(c, o, cap);
    else if (k < 66)
        n = frame_echo(c, o, cap, (int)below(c, 4));
    else if (k < 73) {
        n = below(c, 60);
        for (size_t i = 0; i < n; i++)
            o[i] = (uint8_t)fz_next(&c->r);
    } else {
        n = frame_state(c, o, cap, chance(c, 30), pick_code(c, (int)below(c, 4) - 1), (int)below(c, 3));
        if (chance(c, 40))
            n += frame_job(c, o + n, cap - n, (int)below(c, 3), (int)below(c, 5));
        fz_mutate(&c->r, o, &n, cap, DICT, NDICT);
    }
    return n;
}

/* Remet n octets au filtre par morceaux de tailles quelconques (jusqu'à un octet à la fois). */
static void feed_chunked(cx *c, const uint8_t *b, size_t n)
{
    size_t at = 0;
    const int mode = (int)below(c, 4);
    while (at < n) {
        size_t k = mode == 0 ? n - at : mode == 1 ? 1u : 1u + below(c, 24);
        if (k > n - at)
            k = n - at;
        deliver(c, b + at, k);
        at += k;
        if (chance(c, 5)) {
            c->now += below(c, 40);
            deliver_tick(c);
        }
    }
}

/* ---------------------------------------------------------------- l'oracle : évènements du second analyseur */

/* La vue que le filtre soumet pour un état de la table : « prêt » = inactive ; une famille non listée dit son code. */
static void view_of(const m12w_state *st, m12w_printer_view *v)
{
    memset(v, 0, sizeof *v);
    if (st->reason == NULL)
        return;
    v->active = 1;
    (void)snprintf(v->reason, sizeof v->reason, "%s", st->reason);
    const char *text = st->text != NULL ? st->text : "";
    if (st->known)
        (void)snprintf(v->text, sizeof v->text, "%s", text);
    else
        (void)snprintf(v->text, sizeof v->text, "%s (code %u)", text, st->code);
}

static int same_view(const m12w_printer_view *a, const m12w_printer_view *b)
{
    if (a->active != b->active)
        return 0;
    return !a->active || (strcmp(a->reason, b->reason) == 0 && strcmp(a->text, b->text) == 0);
}

static void sh_sink(const m12w_ustatus_event *ev, void *ctx)
{
    cx *c = ctx;
    mdl *m = &c->m;
    S.events++;
    switch (ev->kind) {
    case M12W_USTATUS_ECHO:
        if (m->token_set && strcmp(ev->token, m->token) == 0)
            m->echo_seen = 1;
        else
            m->echo_other++;
        return;
    case M12W_USTATUS_JOB:
    case M12W_USTATUS_PAGE:
        if (!m->marked) {
            m->early++;
            return;
        }
        m->late++;
        m->progress = c->now;
        if (ev->kind != M12W_USTATUS_JOB || m->outcome != 0)
            return;
        if (ev->job_phase == M12W_USTATUS_PHASE_CANCELED) {
            m->outcome = 2;
            m->who = ev->result;
        } else if (ev->job_phase == M12W_USTATUS_PHASE_END) {
            if (ev->result == M12W_USTATUS_RESULT_OK) {
                m->outcome = 1;
            } else if (ev->result == M12W_USTATUS_RESULT_USER_CANCELED || ev->result == M12W_USTATUS_RESULT_HOST_CANCELED ||
                       ev->result == M12W_USTATUS_RESULT_RESOURCE_CANCELED) {
                m->outcome = 2;
                m->who = ev->result;
            }
        }
        return;
    case M12W_USTATUS_DEVICE:
    case M12W_USTATUS_INFO_STATUS: {
        if (!ev->has_code)
            return;
        m->frame_seen = 1;
        m->state_events++;
        m->last_code = ev->code;
        m->last_online = ev->online;
        const m12w_state st = m12w_state_lookup(ev->code, ev->online, c->lang);
        /* Revue Codex du 05/11 : un code INCONNU sans preuve que l'imprimante est en ligne ne remplace pas la classe de l'attente
         * (l'affichage garde l'erreur, l'attente aussi). Un inconnu « en ligne » libère toujours. */
        if (!(st.reason == NULL && !st.known && ev->online != M12W_USTATUS_ONLINE_TRUE))
            m->att_cls = st.cls;
        if ((st.reason != NULL || st.known) && (st.reason == NULL || strlen(st.reason) <= M12W_REASON_MAX)) {
            m->sub_valid = 1;
            view_of(&st, &m->sub);
        }
        return;
    }
    }
}

static int model_answered(const cx *c)
{
    return c->proof_echo ? c->m.echo_seen : c->m.frame_seen;
}

/* Ce que le filtre a compris doit être ce que l'en-tête dit. */
static void mirror(cx *c)
{
    const m12w_printer *p = &c->p;
    const mdl *m = &c->m;
    if (p->att_cls != m->att_cls)
        fail("classe du dernier état : %d, attendu %d", (int)p->att_cls, (int)m->att_cls);
    if ((p->frame_seen != 0) != (m->frame_seen != 0))
        fail("frame_seen : %d, attendu %d", p->frame_seen, m->frame_seen);
    if ((p->echo_seen != 0) != (m->echo_seen != 0))
        fail("echo_seen : %d, attendu %d (jeton %s)", p->echo_seen, m->echo_seen, m->token);
    if (p->echo_other != m->echo_other)
        fail("echo_other : %lu, attendu %lu", p->echo_other, m->echo_other);
    if (p->early_frames != m->early || p->late_frames != m->late)
        fail("JOB/PAGE avant/après la marque : %lu/%lu, attendu %lu/%lu", p->early_frames, p->late_frames, m->early, m->late);
    if (p->outcome != m->outcome)
        fail("verdict du travail : %d, attendu %d (un END sans RESULT, un START ou avant la marque ne concluent pas)", p->outcome,
             m->outcome);
    if (m->outcome == 2 && p->cancel_result != m->who)
        fail("qui a annulé : %d, attendu %d", (int)p->cancel_result, (int)m->who);
    if (p->progress_ms != m->progress)
        fail("dernier signe de vie après la marque : %lld, attendu %lld", p->progress_ms, m->progress);
}

/* L'ensemble des raisons posées relu dans les lignes est celui du filtre ; le compte de lignes est le sien. */
static void check_state_sets(cx *c)
{
    if (c->p.nposed != c->nP)
        fail("raisons posées : %u dans le filtre, %u dans les lignes écrites", c->p.nposed, c->nP);
    for (unsigned i = 0; i < c->p.nposed; i++)
        if (posed_idx(c, c->p.posed[i]) < 0)
            fail("le filtre croit avoir posé « %s », aucune ligne STATE: +%s-error", c->p.posed[i], c->p.posed[i]);
    /* Le compte du filtre n'est jamais en dessous de ce qui s'est écrit (sinon le plafond ne protège plus), jamais au-dessus du
     * plafond, et il est EXACT tant que le banc n'a pas posé lui-même une raison par l'interface publique : un changement d'affichage
     * compte alors la ligne « +raison » même quand la raison est déjà posée par le banc (surcompte prudent, inatteignable en
     * production où rien d'autre que les évènements ne pose). */
    /* Tant que le banc n'a rien posé lui-même, la SEULE raison posée est celle de l'état affiché (et aucune quand rien n'est affiché) :
     * un changement retire l'ancienne avant de poser la nouvelle, une fermeture de canal qui écrit un différé aussi. */
    if (!c->bench_posed && c->p.nposed != (c->p.shown.active ? 1u : 0u))
        fail("%u raisons posées alors que l'état affiché est %s (le banc n'a rien posé) : une raison est restée posée ou n'a pas été posée",
             c->p.nposed, c->p.shown.active ? c->p.shown.reason : "« prêt »");
    /* le message INFO: affiché (le dernier écrit) est celui que le filtre croit afficher, et il suit l'état affiché */
    if ((c->info_now[0] != '\0') != (c->p.info_set != 0))
        fail("message INFO: affiché « %s » mais info_set = %d", c->info_now, c->p.info_set);
    if (!c->tainted && !c->p.probe_info && c->p.info_set && !c->p.shown.active)
        fail("un message INFO: « %s » reste affiché alors que plus aucun état n'est affiché", c->info_now);
    if (!c->tainted && !c->p.probe_info && c->p.info_set && c->p.shown.active && strcmp(c->info_now, c->p.shown.text) != 0)
        fail("le message INFO: affiché « %s » n'est pas le texte de l'état affiché « %s »", c->info_now, c->p.shown.text);
    /* le drapeau peut rester posé après finish (info_set retombe à 0) : sans conséquence, il ne sert qu'à un message qui existe */
    if (c->p.probe_info && c->p.info_set && !starts(c->info_now, "l'imprimante ne répond pas encore"))
        fail("probe_info posé mais le message affiché est « %s »", c->info_now);
    if (c->p.lines < c->budgeted)
        fail("lignes comptées contre le plafond : %u dans le filtre, %u lignes budgétées écrites (le filtre en écrit plus qu'il ne compte)",
             c->p.lines, c->budgeted);
    if (c->p.lines > M12W_PRINTER_LINES_MAX)
        fail("lignes comptées contre le plafond : %u, le plafond est %u", c->p.lines, M12W_PRINTER_LINES_MAX);
    if (!c->bench_posed && c->p.lines != c->budgeted)
        fail("lignes comptées contre le plafond : %u dans le filtre, %u lignes budgétées écrites (aucune pose du banc : le compte est exact)",
             c->p.lines, c->budgeted);
    if ((c->cap_lines == 1u) != (c->p.cap_noted != 0))
        fail("ligne DEBUG du plafond : %u écrite, cap_noted = %d", c->cap_lines, c->p.cap_noted);
    if (c->cap_lines == 1u && c->p.stats.suppressed == 0)
        fail("la ligne DEBUG du plafond est écrite sans qu'aucun changement n'ait été refusé");
    if (c->p.stats.suppressed > 0 && c->cap_lines == 0u)
        fail("des changements ont été refusés par le plafond sans la ligne DEBUG qui le dit");
}

/* ---------------------------------------------------------------- opérations */

typedef enum {
    OP_FEED,
    OP_TICK,
    OP_ARM,
    OP_TOKEN,
    OP_POSE,
    OP_RETRACT,
    OP_PROBE,
    OP_WATTN,
    OP_WFRONT,
    OP_EPI,
    OP_WJOB,
    OP_SAYF,
    OP_SAYW,
    OP_FINISH,
    OP_QUERY,
    OP_ABA,
    OP_REPEAT,
    OP_SETTLE,
    OP_FLAP,
    OP_CLOSE,
    OP_COUNT
} op_kind;

static const char *const OPNAME[OP_COUNT] = {"feed",   "tick",   "arm",   "token",   "pose",  "retract", "probe",
                                             "attn",   "front",  "epi",   "wjob",    "sayf",  "sayw",    "finish",
                                             "query",  "aba",    "repeat", "settle", "flap",
                                             "close"};

static void op_begin(cx *c, op_kind k, int exempt)
{
    c->nops++;
    S.ops++;
    c->exempt = exempt;
    c->op_err = c->op_warn = c->op_soft = c->op_info_empty = 0;
    c->op_err_text[0] = c->op_warn_text[0] = '\0';
    tr(c, "t=%lld %s", c->now, OPNAME[k]);
}

/* Canal fermé (la pompe a rendu -1) : plus aucune trame à attendre, donc plus d'anti-rebond. Quoi qu'il se soit passé avant, ni un
 * changement différé qui ne s'écrira jamais, ni un affichage qui ne soit pas le dernier état lu (sauf refus du plafond ou du tableau
 * plein, ou un banc qui a retiré/posé lui-même : « tainted »). Jugé à la fin de CHAQUE opération qui suit la fermeture : un différé
 * oublié, ou un changement différé après coup, se voit dès l'opération qui le crée. */
static void closed_rule(cx *c)
{
    if (!c->closed_ever)
        return;
    if (!c->p.closed)
        fail("la pompe a rendu -1 (canal fermé) et le filtre ne le sait pas : closed = 0");
    if (c->p.has_pending)
        fail("canal fermé et un changement d'état toujours différé : plus aucune trame ni aucun tick ne l'écrira, le dernier état lu n'est pas affiché");
    if (c->tainted || !c->m.sub_valid || c->p.stats.suppressed != 0ul || c->p.stats.refused != 0ul)
        return;
    if (!same_view(&c->p.shown, &c->m.sub))
        fail("canal fermé : l'affichage (%s %s) n'est pas le dernier état lu (%s %s) alors que rien n'a été refusé",
             c->p.shown.active ? c->p.shown.reason : "prêt", c->p.shown.active ? c->p.shown.text : "",
             c->m.sub.active ? c->m.sub.reason : "prêt", c->m.sub.active ? c->m.sub.text : "");
}

static void op_end(cx *c)
{
    drain(c, 0);
    c->exempt = 0;
    mirror(c);
    check_state_sets(c);
    closed_rule(c);
}

/* Combien d'arrivées prévues à une date déjà échue : ce qu'un vidage « sans attendre » doit avoir remis. */
static size_t due_count(const cx *c)
{
    size_t n = 0;
    for (size_t i = c->snext; i < c->nsched && c->sched[i].at <= c->now; i++)
        n++;
    return n;
}

/* Un verdict d'échéance se rend APRÈS que l'arrêt a été consulté à la même date : si l'arrêt était déjà demandé, c'était STOPPED. */
static void stop_rule(const cx *c, int null_stop, const char *what)
{
    if (!null_stop && c->stop_at >= 0 && c->now >= c->stop_at)
        fail("%s alors que l'arrêt est demandé depuis %lld ms (il est consulté avant toute échéance) : le verdict devait être STOPPED", what,
             c->now - c->stop_at);
}

static void wait_begin(cx *c, int null_pump)
{
    c->guard_until = c->now + 3LL * c->maxdur + 20LL * J_MS + 10000;
    c->closed_seen = null_pump;
    c->closed_loop = 0;
    c->null_pump = null_pump;
    if (null_pump)
        c->null_ran = 1;
    c->stop_seen = 0;
    c->pump_calls_op = 0;
}

static int err_has(const cx *c, const char *needle)
{
    return c->op_err_text[0] != '\0' && strstr(c->op_err_text, needle) != NULL;
}

static int warn_has(const cx *c, const char *needle)
{
    return c->op_warn_text[0] != '\0' && strstr(c->op_warn_text, needle) != NULL;
}

/* ---- plans : ce que l'imprimante répond, ajouté au calendrier au moment où la phase commence ---- */

static void sched_frame(cx *c, long long at, size_t (*gen)(cx *, uint8_t *, size_t, int), int arg)
{
    uint8_t buf[512];
    const size_t n = gen(c, buf, sizeof buf, arg);
    if (n > 0 && chance(c, 10)) { /* la trame arrive coupée en deux morceaux, à deux dates */
        const size_t cut = 1u + below(c, (uint32_t)n);
        sched_add(c, at, buf, cut < n ? cut : n);
        if (cut < n)
            sched_add(c, at + (long long)below(c, 50), buf + cut, n - cut);
        return;
    }
    sched_add(c, at, buf, n);
}

static size_t g_state(cx *c, uint8_t *o, size_t cap, int cls)
{
    return frame_state(c, o, cap, chance(c, 25), pick_code(c, cls), (int)below(c, 3));
}

static size_t g_echo(cx *c, uint8_t *o, size_t cap, int which)
{
    return frame_echo(c, o, cap, which);
}

static size_t g_page(cx *c, uint8_t *o, size_t cap, int unused)
{
    (void)unused;
    return frame_page(c, o, cap);
}

static size_t g_job(cx *c, uint8_t *o, size_t cap, int code)
{
    return frame_job(c, o, cap, code / 8, code % 8 == 7 ? -1 : code % 8 > 4 ? 4 : code % 8);
}

static long long spread(cx *c, long long span)
{
    return span <= 0 ? 0 : (long long)(fz_next(&c->r) >> 20) % (span + 1);
}

static void plan_probe(cx *c)
{
    const long long hard = c->dur.ms[M12W_T_PROBE_MS];
    const uint32_t k = below(c, 12);
    if (k < 6)
        sched_frame(c, c->now + spread(c, hard + hard / 3), g_echo, 0);
    else if (k < 8) {
        sched_frame(c, c->now + spread(c, hard), g_echo, 1);
        sched_frame(c, c->now + spread(c, hard), g_echo, chance(c, 50) ? 2 : 3);
        if (chance(c, 50))
            sched_frame(c, c->now + spread(c, hard + hard / 3), g_echo, 0);
    } else if (k < 10) {
        sched_frame(c, c->now + spread(c, hard), g_state, (int)below(c, 4) - 1);
    }
    if (chance(c, 30))
        sched_frame(c, c->now + spread(c, hard), g_state, (int)below(c, 4) - 1);
}

static void plan_states(cx *c, long long span)
{
    const unsigned k = below(c, 5);
    for (unsigned i = 0; i < k; i++) {
        const uint32_t w = below(c, 10);
        const int cls = w < 3 ? 1 : w < 5 ? 0 : w < 6 ? 2 : (int)below(c, 4) - 1;
        sched_frame(c, c->now + spread(c, span), g_state, cls);
    }
    if (chance(c, 25)) { /* un état récupérable qui revient sans cesse : il ne rallonge pas l'attente au-delà du plafond */
        const long long step = 1 + spread(c, span / 6 + 1);
        for (long long t = step; t < span + span / 2 && c->nsched + 8u < MAX_SCHED; t += step)
            sched_frame(c, c->now + t, g_state, chance(c, 85) ? 1 : 0);
    }
}

static void plan_job(cx *c)
{
    const long long mid = c->dur.ms[M12W_T_ATTENTION_MID_MS];
    const long long win = c->dur.ms[M12W_T_JOBEND_MS];
    const unsigned k = below(c, 3) + (unsigned)(c->chatty ? 5 : 0);
    for (unsigned i = 0; i < k; i++)
        sched_frame(c, c->now + spread(c, mid + win), chance(c, 60) ? g_page : g_job, chance(c, 60) ? 0 : (int)below(c, 24));
    if (c->chatty) { /* un signe de vie plus fréquent que la fenêtre, bien au-delà du plafond de l'attente */
        long long step = win / 3 + 1;
        if (step > 20000)
            step = 20000;
        for (long long t = step; t < 2 * mid + 2 * win && c->nsched + 8u < MAX_SCHED; t += step)
            sched_frame(c, c->now + t, g_page, 0);
    }
    const uint32_t v = below(c, 10);
    const long long when = spread(c, mid + mid / 4);
    if (v < 4)
        sched_frame(c, c->now + when, g_job, 8 + 0); /* END RESULT=OK */
    else if (v < 5)
        sched_frame(c, c->now + when, g_job, 8 + 1); /* END USER_CANCELED */
    else if (v < 6)
        sched_frame(c, c->now + when, g_job, 8 + 7); /* END sans RESULT */
    else if (v < 7)
        sched_frame(c, c->now + when, g_job, 8 + 4); /* END RESULT=WEIRD */
    else if (v < 8)
        sched_frame(c, c->now + when, g_job, 16 + (int)below(c, 8)); /* CANCELED */
    if (chance(c, 30))
        sched_frame(c, c->now + spread(c, mid), g_state, (int)below(c, 4) - 1);
}

/* ---- jetons ---- */

static int token_ok(const char *t)
{
    const size_t n = t == NULL ? 0u : strlen(t);
    if (n < 1u || n > M12W_ECHO_TOKEN_MAX)
        return 0;
    for (size_t i = 0; i < n; i++) {
        const char ch = t[i];
        if (!((ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || ch == '_' || ch == '-'))
            return 0;
    }
    return 1;
}

static void rand_token(cx *c, char *out)
{
    static const char AL[] = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_-";
    const unsigned n = 1u + below(c, 40);
    for (unsigned i = 0; i < n; i++)
        out[i] = AL[below(c, sizeof AL - 1u)];
    out[n] = '\0';
}

static void set_det_token(cx *c)
{
    char tok[48];
    rand_token(c, tok);
    if (m12w_printer_set_token(&c->p, tok) != 0)
        fail("jeton valide refusé « %s »", tok);
    (void)snprintf(c->m.token, sizeof c->m.token, "%.*s", (int)(sizeof c->m.token - 1u), tok);
    c->m.token_set = 1;
    c->m.echo_seen = 0;
}

static void op_arm(cx *c)
{
    op_begin(c, OP_ARM, 0);
    const int had = c->p.token_set;
    char before[M12W_ECHO_TOKEN_MAX + 1u];
    memcpy(before, c->p.token, sizeof before);
    m12w_printer_arm(&c->p);
    if (c->proof_echo) {
        const char *t = m12w_printer_token(&c->p);
        if (t == NULL || !c->p.token_set)
            fail("arm n'a pas posé de jeton alors que la preuve est l'écho");
        if (!token_ok(t) || strlen(t) > 34u)
            fail("jeton armé hors forme ou trop long : « %s »", t);
        for (const char *q = t; *q != '\0'; q++)
            if (!((*q >= '0' && *q <= '9') || (*q >= 'a' && *q <= 'f') || *q == '-'))
                fail("jeton armé hors de [0-9a-f-] : « %s »", t);
        char first[M12W_ECHO_TOKEN_MAX + 1u];
        memcpy(first, t, sizeof first);
        m12w_printer_arm(&c->p);
        if (strcmp(first, m12w_printer_token(&c->p)) == 0)
            fail("deux armements ont donné le même jeton « %s »", first);
        set_det_token(c); /* la suite du cas ne dépend plus du pid ni de l'horloge */
    } else {
        if (m12w_printer_token(&c->p) != NULL)
            fail("un jeton est rendu alors que la preuve n'est pas l'écho");
        if (c->p.token_set != had || memcmp(before, c->p.token, sizeof before) != 0)
            fail("arm a posé un jeton alors que la preuve n'est pas l'écho");
    }
    op_end(c);
}

static void op_token(cx *c)
{
    op_begin(c, OP_TOKEN, 0);
    char buf[80];
    const char *tok;
    switch (below(c, 8)) {
    case 0:
        tok = NULL;
        break;
    case 1:
        tok = "";
        break;
    case 2:
        memset(buf, 'a', 41);
        buf[41] = '\0';
        tok = buf;
        break;
    case 3:
        tok = "has space";
        break;
    case 4:
        tok = "new\nline";
        break;
    case 5:
        tok = "caf\xc3\xa9";
        break;
    default:
        rand_token(c, buf);
        tok = buf;
        break;
    }
    const int want = token_ok(tok) ? 0 : -1;
    const int got = m12w_printer_set_token(&c->p, tok);
    if (got != want)
        fail("set_token(« %s ») rend %d, attendu %d", tok == NULL ? "(null)" : tok, got, want);
    if (got == 0) {
        (void)snprintf(c->m.token, sizeof c->m.token, "%.*s", (int)(sizeof c->m.token - 1u), tok);
        c->m.token_set = 1;
        c->m.echo_seen = 0;
    }
    op_end(c);
}

/* ---- raisons posées par le banc ---- */

static void rand_reason(cx *c, char *out)
{
    const uint32_t k = below(c, 10);
    if (k < 3) {
        (void)snprintf(out, M12W_REASON_MAX + 8u, "%s", N_R > 0 ? ALLOWED_R[below(c, N_R)] : "other");
        return;
    }
    if (k < 8) {
        const unsigned n = 1u + below(c, 12);
        for (unsigned i = 0; i < n; i++)
            out[i] = (char)(chance(c, 12) ? '-' : 'a' + (int)below(c, 26));
        out[0] = (char)('a' + (int)below(c, 26));
        out[n] = '\0';
        return;
    }
    static const char *const BAD[] = {"", "-x", "A", "a b", "x\ny", "caf\xc3\xa9", "has_underscore", "+x", "x-error\n"};
    (void)snprintf(out, M12W_REASON_MAX + 8u, "%s", BAD[below(c, sizeof BAD / sizeof BAD[0])]);
    if (k == 9) { /* trop longue */
        memset(out, 'a', M12W_REASON_MAX + 2u);
        out[M12W_REASON_MAX + 2u] = '\0';
    }
}

static void op_pose(cx *c)
{
    op_begin(c, OP_POSE, 0);
    char r[M12W_REASON_MAX + 8u];
    const int null = chance(c, 4);
    rand_reason(c, r);
    const char *reason = null ? NULL : r;
    const int valid = m12w_log_reason_valid(reason);
    const int already = valid && posed_idx(c, reason) >= 0;
    const unsigned budgeted0 = c->budgeted, nP0 = c->nP;
    if (valid && c->nh < 48u && !already) {
        memcpy(c->hreasons[c->nh++], reason, strlen(reason) + 1u);
    }
    int want;
    if (!valid)
        want = -1;
    else if (already)
        want = 0;
    else if (nP0 >= M12W_PRINTER_REASONS_MAX)
        want = -1;
    else if (c->p.lines + 1u > M12W_PRINTER_LINES_MAX)
        want = 1;
    else
        want = 0;
    const int got = m12w_printer_pose(&c->p, reason);
    drain(c, 0);
    if (got != want)
        fail("pose(« %s ») rend %d, attendu %d (%u raisons posées, %u lignes budgétées)", reason == NULL ? "(null)" : reason, got, want,
             nP0, budgeted0);
    if (c->nP != nP0)
        c->bench_posed = 1;
    const unsigned wrote = c->nP - nP0;
    if (wrote != (want == 0 && !already ? 1u : 0u))
        fail("pose(« %s ») a écrit %u raisons posées, attendu %u", reason == NULL ? "(null)" : reason, wrote,
             want == 0 && !already ? 1u : 0u);
    op_end(c);
}

static void op_retract(cx *c)
{
    op_begin(c, OP_RETRACT, 1);
    char r[M12W_REASON_MAX + 8u];
    const uint32_t k = below(c, 10);
    const char *reason;
    if (k < 5 && c->nP > 0)
        reason = c->P[below(c, c->nP)];
    else if (k == 9)
        reason = NULL;
    else {
        rand_reason(c, r);
        reason = r;
    }
    char save[M12W_REASON_MAX + 8u] = "";
    if (reason != NULL)
        (void)snprintf(save, sizeof save, "%s", reason);
    const unsigned nP0 = c->nP;
    const int was = reason != NULL && posed_idx(c, save) >= 0;
    /* Retirer la raison AFFICHÉE emporte le texte qui l'accompagnait : `STATE: -raison` puis `INFO:` vide, la seconde ligne étant une
     * ligne budgétée comme toute autre (refusée au plafond : le texte, `info_set` et `probe_info` restent, finish l'efface). Une autre
     * raison ne touche pas au message. */
    const int shown_hit = reason != NULL && c->p.shown.active && strcmp(c->p.shown.reason, save) == 0;
    const int info0 = c->p.info_set, probe0 = c->p.probe_info;
    const unsigned lines0 = c->p.lines;
    char info_before[M12W_PRINTER_TEXT_MAX];
    (void)snprintf(info_before, sizeof info_before, "%.*s", (int)(sizeof info_before - 1u), c->info_now); /* précision : voir plus haut */
    const int want_clear = shown_hit && info0 && lines0 + 1u <= M12W_PRINTER_LINES_MAX;
    if (shown_hit)
        c->tainted = 1; /* « un même état ré-annoncé la reposera » : l'affichage et l'état soumis se séparent exprès */
    c->retracting = 1;
    m12w_printer_retract(&c->p, reason == NULL ? NULL : save);
    drain(c, 0);
    c->retracting = 0;
    if (c->nP != nP0 - (was ? 1u : 0u))
        fail("retract(« %s ») : %u raisons posées avant, %u après, attendu %u", save, nP0, c->nP, nP0 - (was ? 1u : 0u));
    if (c->p.shown.active && reason != NULL && strcmp(c->p.shown.reason, save) == 0)
        fail("retract(« %s ») laisse l'affichage décrire une raison retirée", save);
    if (want_clear) {
        if (c->op_info_empty != 1u || c->p.info_set != 0 || c->p.probe_info != 0 || c->info_now[0] != '\0')
            fail("retract(« %s ») de la raison affichée n'a pas effacé son message INFO: « %s » (lignes INFO: vides %u, info_set %d, "
                 "probe_info %d)",
                 save, info_before, c->op_info_empty, c->p.info_set, c->p.probe_info);
        if (c->p.lines != lines0 + 1u)
            fail("retract(« %s ») : l'effacement du message n'est pas compté (%u lignes avant, %u après)", save, lines0, c->p.lines);
    } else {
        if (c->op_info_empty != 0u || c->p.info_set != info0 || c->p.probe_info != probe0 || c->p.lines != lines0)
            fail("retract(« %s ») a touché au message INFO: alors qu'il ne devait pas (raison affichée %d, plafond %u/%u, lignes INFO: "
                 "vides %u, info_set %d -> %d, probe_info %d -> %d, lignes %u -> %u)",
                 save, shown_hit, lines0, M12W_PRINTER_LINES_MAX, c->op_info_empty, info0, c->p.info_set, probe0, c->p.probe_info, lines0,
                 c->p.lines);
        if (shown_hit && info0 && c->p.cap_noted == 0)
            fail("retract(« %s ») : l'effacement du message a été refusé sans que la ligne DEBUG du plafond le dise", save);
    }
    op_end(c);
}

/* ---- queries ---- */

static void op_query(cx *c)
{
    op_begin(c, OP_QUERY, 0);
    if (m12w_printer_fatal(&c->p) != (c->m.att_cls == M12W_STATE_FATAL))
        fail("fatal() dit %d, le dernier état est de classe %d", m12w_printer_fatal(&c->p), (int)c->m.att_cls);
    if (m12w_printer_answered(&c->p) != model_answered(c))
        fail("answered() dit %d, attendu %d", m12w_printer_answered(&c->p), model_answered(c));
    const char *t = m12w_printer_token(&c->p);
    if ((t != NULL) != (c->proof_echo && c->m.token_set) || (t != NULL && strcmp(t, c->m.token) != 0))
        fail("token() rend « %s », attendu %s", t == NULL ? "(null)" : t, c->proof_echo && c->m.token_set ? c->m.token : "(null)");
    for (int id = -2; id < (int)M12W_T_COUNT + 2; id++) {
        const int want = id >= 0 && id < (int)M12W_T_COUNT ? c->dur.ms[id] : 0;
        if (m12w_printer_duration_ms(&c->p, (m12w_duration_id)id) != want)
            fail("duration_ms(%d) rend %d, attendu %d", id, m12w_printer_duration_ms(&c->p, (m12w_duration_id)id), want);
    }
    op_end(c);
}

/* ---- dire ---- */

static void op_say_fatal(cx *c)
{
    op_begin(c, OP_SAYF, 0);
    const unsigned before = c->fatal_errors;
    m12w_printer_say_fatal(&c->p);
    drain(c, 0);
    const unsigned want = before == 0u ? 1u : 0u;
    if (c->op_err != want)
        fail("say_fatal a écrit %u ERROR:, attendu %u (une seule fois par travail)", c->op_err, want);
    if (want == 1u && !err_has(c, "l'imprimante signale une panne qu'attendre ne règle pas : "))
        fail("say_fatal : texte inattendu « %s »", c->op_err_text);
    if (c->op_warn != 0u)
        fail("say_fatal a écrit un WARNING:");
    op_end(c);
}

static void op_say_write_timeout(cx *c)
{
    op_begin(c, OP_SAYW, 0);
    static const int LIM[] = {0, 1, 49, 50, 999, 1000, 5000, 119999, 120000, 600000, -1, -600000, 2147483647, (-2147483647 - 1)};
    const int lim = LIM[below(c, sizeof LIM / sizeof LIM[0])];
    const int closing = (int)below(c, 2);
    m12w_printer_say_write_timeout(&c->p, lim, closing);
    drain(c, 0);
    if (c->op_err != 1u || c->op_warn != 0u)
        fail("say_write_timeout(%d, %d) a écrit %u ERROR: et %u WARNING:, attendu 1 et 0", lim, closing, c->op_err, c->op_warn);
    char d[32], needle[200];
    fmt_ref(d, sizeof d, lim);
    (void)snprintf(needle, sizeof needle, closing ? "l'imprimante n'a pas accepté la fin du travail en %s : " : "(aucun octet accepté en %s) : ", d);
    if (!err_has(c, needle))
        fail("say_write_timeout(%d, %d) : texte inattendu « %s » (attendu « %s »)", lim, closing, c->op_err_text, needle);
    op_end(c);
}

/* ---- finish ---- */

static void op_finish(cx *c)
{
    op_begin(c, OP_FINISH, 1);
    S.finishes++;
    const int again = chance(c, 25);
    m12w_printer_finish(&c->p);
    drain(c, 0);
    if (c->nP != 0u || c->p.nposed != 0u)
        fail("finish laisse %u raisons posées (relues) / %u (filtre)", c->nP, c->p.nposed);
    if (c->info_now[0] != '\0' || c->p.info_set)
        fail("finish laisse le message INFO: « %s » affiché (info_set %d)", c->info_now, c->p.info_set);
    if (c->p.shown.active || c->p.has_pending)
        fail("finish laisse un affichage actif (%d) ou un différé (%d)", c->p.shown.active, c->p.has_pending);
    if (again) {
        const size_t sz = c->capsz;
        m12w_printer_finish(&c->p);
        drain(c, 0);
        if (c->capsz != sz)
            fail("un second finish a écrit des lignes");
    }
    c->tainted = 1;
    op_end(c);
}

/* ---- sonde ---- */

static void op_probe(cx *c)
{
    const int nullp = chance(c, 6), nulls = chance(c, 25);
    plan_probe(c);
    op_begin(c, OP_PROBE, 0);
    wait_begin(c, nullp);
    const long long t0 = c->now;
    const int soft = c->dur.ms[M12W_T_PROBE_SOFT_MS], hard = c->dur.ms[M12W_T_PROBE_MS];
    const m12w_probe_result res = m12w_printer_probe(&c->p, nullp ? NULL : fpump, c, nulls ? NULL : fstop);
    op_end(c);
    const long long el = c->now - t0;
    S.probe[res]++;
    tr(c, "  -> sonde %d après %lld ms (soft %d, hard %d)", (int)res, el, soft, hard);
    hash_num(c, res);
    hash_num(c, c->now);
    if (el > (long long)hard + J_MS)
        fail("la sonde a attendu %lld ms : son échéance est %d ms (+ %d de dépassement de pompe)", el, hard, J_MS);
    if (c->op_soft > 1u)
        fail("la sonde a écrit %u fois « ne répond pas encore »", c->op_soft);
    if (c->op_warn != 0u)
        fail("la sonde a écrit un WARNING:");
    switch (res) {
    case M12W_PROBE_ANSWERED:
        if (!model_answered(c))
            fail("sonde ANSWERED alors que l'imprimante n'a pas répondu (preuve %s)", c->proof_echo ? "écho" : "trame");
        if (c->op_err != 0u)
            fail("sonde ANSWERED avec une ERROR:");
        if (starts(c->info_now, "l'imprimante ne répond pas encore") && c->p.stats.suppressed == 0ul)
            fail("l'imprimante a répondu mais « ne répond pas encore » reste affiché (« %s »)", c->info_now);
        break;
    case M12W_PROBE_CLOSED:
        if (model_answered(c))
            fail("sonde CLOSED alors que l'imprimante avait répondu");
        if (!c->closed_seen)
            fail("sonde CLOSED sans que le canal se soit fermé");
        if (!c->p.closed) /* une attente qui conclut « canal fermé » (pompe qui rend -1, ou pas de pompe) l'a dit au filtre */
            fail("sonde CLOSED mais le filtre ne tient pas le canal pour fermé (closed = 0) : il ne lâcherait pas un différé");
        if (c->op_err != 0u)
            fail("sonde CLOSED avec une ERROR: (une fermeture n'est pas une panne)");
        if (starts(c->info_now, "l'imprimante ne répond pas encore") && c->p.stats.suppressed == 0ul)
            fail("canal fermé mais « ne répond pas encore » reste affiché (« %s »)", c->info_now);
        break;
    case M12W_PROBE_SILENT:
        stop_rule(c, nulls, "sonde SILENT");
        if (model_answered(c))
            fail("sonde SILENT alors que l'imprimante a répondu");
        if (el < hard)
            fail("sonde SILENT après %lld ms : l'échéance est %d ms", el, hard);
        char d[32], needle[200];
        fmt_ref(d, sizeof d, hard);
        (void)snprintf(needle, sizeof needle, "l'imprimante ne répond pas (aucune réponse en %s) : ", d);
        if (c->op_err != 1u || !err_has(c, needle))
            fail("sonde SILENT : %u ERROR:, texte « %s » (attendu « %s »)", c->op_err, c->op_err_text, needle);
        break;
    case M12W_PROBE_STOPPED:
        if (!c->stop_seen)
            fail("sonde STOPPED sans arrêt demandé");
        if (model_answered(c))
            fail("sonde STOPPED alors que l'imprimante avait répondu (la réponse est jugée avant l'arrêt)");
        if (c->op_err != 0u)
            fail("sonde STOPPED avec une ERROR: (un arrêt demandé n'est pas une panne)");
        break;
    }
}

/* ---- attente avant le premier octet / à une frontière ---- */

static void op_wait_attention(cx *c, int frontier)
{
    const int nullp = chance(c, 6), nulls = chance(c, 25);
    plan_states(c, c->dur.ms[frontier ? M12W_T_ATTENTION_MID_MS : M12W_T_ATTENTION_PRE_MS]);
    op_begin(c, frontier ? OP_WFRONT : OP_WATTN, 0);
    wait_begin(c, nullp);
    const long long t0 = c->now;
    const int limit = c->dur.ms[frontier ? M12W_T_ATTENTION_MID_MS : M12W_T_ATTENTION_PRE_MS];
    const m12w_state_class cls0 = c->m.att_cls;
    const unsigned fatal0 = c->fatal_errors;
    const size_t due0 = due_count(c), snext0 = c->snext;
    const m12w_attention_result res = frontier ? m12w_printer_wait_frontier(&c->p, nullp ? NULL : fpump, c, nulls ? NULL : fstop)
                                               : m12w_printer_wait_attention(&c->p, nullp ? NULL : fpump, c, nulls ? NULL : fstop);
    op_end(c);
    const long long el = c->now - t0;
    (frontier ? S.front : S.attn)[res]++;
    tr(c, "  -> attente %d après %lld ms (plafond %d, état %d)", (int)res, el, limit, (int)c->m.att_cls);
    hash_num(c, res);
    hash_num(c, c->now);
    if (el > (long long)limit + J_MS)
        fail("l'attente a duré %lld ms : son plafond est %d ms (+ %d de dépassement de pompe)", el, limit, J_MS);
    if (c->op_warn != 0u)
        fail("l'attente a écrit un WARNING:");
    if (frontier && !nullp && c->snext - snext0 < (due0 < 64u ? due0 : 64u))
        fail("l'attente d'une frontière n'a pas vidé ce qui était déjà arrivé (%zu arrivées échues, %zu remises)", due0, c->snext - snext0);
    switch (res) {
    case M12W_ATTENTION_GO:
        if (!c->closed_loop)
            stop_rule(c, nulls, "GO");
        if (c->m.att_cls == M12W_STATE_FATAL)
            fail("GO alors que le dernier état lu est une panne fatale");
        if (c->m.att_cls == M12W_STATE_RECOVERABLE && !c->closed_seen)
            fail("GO sur une intervention demandée, sans que le canal se soit fermé");
        if (c->m.att_cls == M12W_STATE_RECOVERABLE && !c->p.closed)
            fail("GO sur une intervention demandée parce que le canal s'est fermé, mais le filtre ne le tient pas pour fermé (closed = 0)");
        if (c->op_err != 0u)
            fail("GO avec une ERROR:");
        if (!frontier && cls0 != M12W_STATE_RECOVERABLE && cls0 != M12W_STATE_FATAL && (el != 0 || c->pump_calls_op != 0u))
            fail("aucune intervention à attendre : le filtre a pourtant attendu %lld ms (%lu tours de pompe)", el, c->pump_calls_op);
        break;
    case M12W_ATTENTION_FATAL:
        stop_rule(c, nulls, "FATAL");
        if (c->m.att_cls != M12W_STATE_FATAL)
            fail("FATAL alors que le dernier état lu est de classe %d", (int)c->m.att_cls);
        if (c->op_err != (fatal0 == 0u ? 1u : 0u))
            fail("FATAL : %u ERROR:, attendu %u (une seule fois par travail)", c->op_err, fatal0 == 0u ? 1u : 0u);
        if (c->op_err == 1u && !err_has(c, "l'imprimante signale une panne qu'attendre ne règle pas : "))
            fail("FATAL : texte inattendu « %s »", c->op_err_text);
        break;
    case M12W_ATTENTION_TIMEOUT:
        stop_rule(c, nulls, "TIMEOUT");
        if (c->m.att_cls != M12W_STATE_RECOVERABLE)
            fail("TIMEOUT alors que le dernier état lu est de classe %d", (int)c->m.att_cls);
        if (el < limit)
            fail("TIMEOUT après %lld ms : l'échéance est %d ms", el, limit);
        char d[32], needle[200];
        fmt_ref(d, sizeof d, limit);
        (void)snprintf(needle, sizeof needle, "intervention non faite après %s : ", d);
        if (c->op_err != 1u || !err_has(c, needle))
            fail("TIMEOUT : %u ERROR:, texte « %s » (attendu « %s »)", c->op_err, c->op_err_text, needle);
        if (!err_has(c, frontier ? "le travail est clos là où il en est" : "le travail est abandonné"))
            fail("TIMEOUT : la phrase ne dit pas ce qui arrive au travail « %s »", c->op_err_text);
        break;
    case M12W_ATTENTION_STOPPED:
        if (!c->stop_seen)
            fail("STOPPED sans arrêt demandé");
        if (c->op_err != 0u)
            fail("STOPPED avec une ERROR:");
        break;
    }
    /* une panne fatale déjà lue AVANT l'appel ne se laisse pas oublier : on la refuse (ou on s'arrête) sauf si un autre état l'a suivie */
    if (!frontier && cls0 == M12W_STATE_FATAL && res != M12W_ATTENTION_FATAL && res != M12W_ATTENTION_STOPPED &&
        c->m.att_cls == M12W_STATE_FATAL)
        fail("panne fatale lue avant l'attente et toujours le dernier état, verdict %d", (int)res);
}

/* ---- épilogue et attente du JOB END ---- */

static void op_epilogue(cx *c)
{
    const int nullp = chance(c, 6);
    plan_job(c);
    op_begin(c, OP_EPI, 0);
    wait_begin(c, nullp);
    m12w_printer_epilogue_written(&c->p, nullp ? NULL : fpump, c);
    op_end(c);
    if (!nullp && due_count(c) != 0u && c->pump_calls_op < 64u)
        fail("epilogue_written n'a pas vidé ce qui était déjà arrivé (%zu arrivées échues restent, %lu tours de pompe)", due_count(c),
             c->pump_calls_op);
    if (!c->p.epi_marked)
        fail("epilogue_written n'a pas posé la marque");
    /* chaque appel REPOSE la marque à la date de l'appel (le vidage n'avance pas l'horloge) ; ce qui a été lu avant elle l'a été
     * « avant l'épilogue » ou « après » selon la marque d'AVANT */
    c->m.marked = 1;
    c->m.epi_ms = c->now;
    if (c->p.epi_ms != c->m.epi_ms)
        fail("date de la marque : %lld, attendu %lld", c->p.epi_ms, c->m.epi_ms);
}

static const char *cancel_phrase(m12w_ustatus_result r)
{
    switch (r) {
    case M12W_USTATUS_RESULT_USER_CANCELED:
        return "depuis l'imprimante (annulation par l'utilisateur)";
    case M12W_USTATUS_RESULT_HOST_CANCELED:
        return "par l'ordinateur";
    case M12W_USTATUS_RESULT_RESOURCE_CANCELED:
        return "par l'imprimante faute de ressources (mémoire)";
    default:
        return "sur l'imprimante";
    }
}

static void op_wait_job_end(cx *c)
{
    const int nullp = chance(c, 6), nulls = chance(c, 25);
    plan_job(c);
    op_begin(c, OP_WJOB, 0);
    wait_begin(c, nullp);
    const long long t0 = c->now;
    const int was_marked = c->m.marked;
    const int mid = c->dur.ms[M12W_T_ATTENTION_MID_MS], win = c->dur.ms[M12W_T_JOBEND_MS];
    c->in_jobend = 1;
    c->m.exit_ms = 0; /* « l'intervention est faite » se compte dans UNE attente : l'état local de la boucle n'est pas gardé d'un appel à l'autre */
    const m12w_jobend_result res = m12w_printer_wait_job_end(&c->p, nullp ? NULL : fpump, c, nulls ? NULL : fstop);
    c->in_jobend = 0;
    op_end(c);
    if (!c->m.marked) { /* aucun tour de pompe n'a eu lieu : la marque a quand même été posée à l'entrée */
        c->m.marked = 1;
        c->m.epi_ms = t0;
    }
    if (!c->p.epi_marked)
        fail("wait_job_end n'a pas posé la marque de l'épilogue");
    if (c->p.epi_ms != c->m.epi_ms)
        fail("date de la marque : %lld, attendu %lld", c->p.epi_ms, c->m.epi_ms);
    (void)was_marked;
    S.jobend[res]++;
    tr(c, "  -> job end %d après %lld ms (marque %lld, mid %d, fenêtre %d, état %d, verdict %d)", (int)res, c->now - t0, c->m.epi_ms,
       mid, win, (int)c->m.att_cls, c->m.outcome);
    hash_num(c, res);
    hash_num(c, c->now);
    const long long epi = c->m.epi_ms;
    const long long upper = (t0 > epi + mid ? t0 : epi + mid) + J_MS;
    if (c->now > upper)
        fail("l'attente du JOB END a duré jusqu'à %lld ms, plafond %lld (marque %lld + %d ms, + %d de dépassement)", c->now, upper, epi, mid,
             J_MS);
    /* le PREMIER verdict reçu après la marque décide, avant toute fermeture, échéance ou arrêt */
    if (c->m.outcome == 1 && res != M12W_JOBEND_DONE)
        fail("RESULT=OK reçu après l'épilogue, verdict %d au lieu de DONE", (int)res);
    if (c->m.outcome == 2 && res != M12W_JOBEND_CANCELED)
        fail("annulation reçue après l'épilogue, verdict %d au lieu de CANCELED", (int)res);
    if (c->m.outcome == 0 && (res == M12W_JOBEND_DONE || res == M12W_JOBEND_CANCELED))
        fail("verdict %d sans aucun JOB END RESULT=OK ni annulation reçu après l'épilogue (un END sans RESULT n'est qu'un signe de vie)",
             (int)res);
    if (c->op_warn > 1u || c->op_err > 1u || (c->op_warn != 0u && c->op_err != 0u))
        fail("le JOB END a écrit %u ERROR: et %u WARNING:", c->op_err, c->op_warn);
    switch (res) {
    case M12W_JOBEND_DONE:
        if (c->op_err != 0u || c->op_warn != 0u)
            fail("DONE a écrit un message d'échec");
        break;
    case M12W_JOBEND_CANCELED:
        if (c->op_err != 1u || !err_has(c, "le travail a été annulé ") || !err_has(c, cancel_phrase(c->m.who)))
            fail("CANCELED : ERROR: « %s », attendu la phrase de « %s »", c->op_err_text, cancel_phrase(c->m.who));
        break;
    case M12W_JOBEND_UNCONFIRMED:
    case M12W_JOBEND_NO_CHANNEL:
        if (res == M12W_JOBEND_UNCONFIRMED)
            stop_rule(c, nulls, "UNCONFIRMED");
        if (c->m.att_cls != M12W_STATE_INFO)
            fail("verdict %d (WARNING:) alors qu'un état d'erreur est actif (classe %d) : le travail doit échouer", (int)res,
                 (int)c->m.att_cls);
        if (c->op_warn != 1u || c->op_err != 0u)
            fail("verdict %d : %u WARNING: et %u ERROR:, attendu 1 et 0", (int)res, c->op_warn, c->op_err);
        if (res == M12W_JOBEND_UNCONFIRMED && (!warn_has(c, "l'imprimante n'a pas confirmé la fin du travail ") || (c->closed_loop && !c->null_pump)))
            fail("UNCONFIRMED : texte « %s » (canal fermé vu par l'attente : %d)", c->op_warn_text, c->closed_loop);
        if (res == M12W_JOBEND_NO_CHANNEL && (!warn_has(c, "le canal retour de l'imprimante s'est fermé ") || (!c->closed_loop && !c->null_pump)))
            fail("NO_CHANNEL : texte « %s » (canal fermé vu : %d)", c->op_warn_text, c->closed_seen);
        if (res == M12W_JOBEND_NO_CHANNEL && !c->p.closed)
            fail("NO_CHANNEL mais le filtre ne tient pas le canal pour fermé (closed = 0)");
        break;
    case M12W_JOBEND_FAILED:
        if (!c->closed_loop)
            stop_rule(c, nulls, "FAILED");
        if (c->m.att_cls == M12W_STATE_INFO)
            fail("FAILED sans aucun état d'erreur actif");
        if (c->op_err != 1u || c->op_warn != 0u)
            fail("FAILED : %u ERROR: et %u WARNING:, attendu 1 et 0", c->op_err, c->op_warn);
        /* canal fermé vu par la boucle d'attente : le message le dit ; sinon c'est l'échéance. Pompe absente : l'un ou l'autre selon que
         * l'échéance était déjà venue à l'entrée. */
        if (c->null_pump ? !(err_has(c, "le canal retour de l'imprimante s'est fermé ") || err_has(c, "l'imprimante n'a pas confirmé la fin du travail "))
                         : !err_has(c, c->closed_loop ? "le canal retour de l'imprimante s'est fermé " : "l'imprimante n'a pas confirmé la fin du travail "))
            fail("FAILED : texte « %s » (canal fermé vu : %d, par l'attente : %d, pompe absente : %d)", c->op_err_text, c->closed_seen,
                 c->closed_loop, c->null_pump);
        break;
    case M12W_JOBEND_STOPPED:
        if (!c->stop_seen)
            fail("STOPPED sans arrêt demandé");
        if (c->p.outcome != 0)
            fail("STOPPED alors que le verdict du travail était lu (DONE/CANCELED passent avant l'arrêt)");
        if (c->op_err != 0u || c->op_warn != 0u)
            fail("STOPPED a écrit un message d'échec : l'arrêt ne doit rien écrire");
        break;
    }
    if (res == M12W_JOBEND_UNCONFIRMED || res == M12W_JOBEND_NO_CHANNEL || res == M12W_JOBEND_FAILED) {
        /* la durée écrite est celle qui sépare l'épilogue du verdict (0 si elle sort de ]0 ; plafond[) */
        long long since = c->now - c->m.epi_ms;
        if (!(since > 0 && since < M12W_T_CEIL_MS))
            since = 0;
        char d[32], needle[64];
        fmt_ref(d, sizeof d, (int)since);
        (void)snprintf(needle, sizeof needle, " %s après l'épilogue", d);
        const char *txt = res == M12W_JOBEND_FAILED ? c->op_err_text : c->op_warn_text;
        if (strstr(txt, needle) == NULL)
            fail("la durée écrite n'est pas celle qui sépare l'épilogue du verdict (%lld ms, attendu « %s ») : « %s »", c->now - c->m.epi_ms,
                 needle, txt);
    }
    if (c->m.outcome == 0 && (res == M12W_JOBEND_UNCONFIRMED || res == M12W_JOBEND_FAILED) && !c->closed_seen) {
        /* une échéance : jamais avant la fenêtre (comptée depuis le dernier signe de vie ou la dernière intervention faite), ni avant
         * le plafond quand une intervention est demandée */
        long long from = epi;
        if (c->m.progress > from)
            from = c->m.progress;
        if (c->m.exit_ms > from)
            from = c->m.exit_ms;
        long long lim = from + win;
        if (lim > epi + mid)
            lim = epi + mid;
        if (c->m.att_cls == M12W_STATE_RECOVERABLE) /* une intervention demandée se laisse attendre jusqu'au plafond, pas moins */
            lim = epi + mid;
        if (c->now < lim)
            fail("échéance du JOB END à %lld ms : pas avant %lld (marque %lld, dernier signe de vie %lld, intervention faite %lld, fenêtre %d, plafond %d)",
                 c->now, lim, epi, c->m.progress, c->m.exit_ms, win, mid);
    }
}

/* ---- calme, scénarios d'anti-rebond ---- */

static void consistency(cx *c)
{
    if (c->tainted || !c->m.sub_valid || c->p.stats.suppressed != 0ul || c->p.stats.refused != 0ul)
        return;
    if (c->p.has_pending)
        fail("un changement différé n'est toujours pas écrit alors que le délai est écoulé et qu'un tick est passé");
    if (!same_view(&c->p.shown, &c->m.sub))
        fail("l'affichage (%s %s) n'est pas le dernier état soumis (%s %s) alors que rien n'a été refusé ni différé",
             c->p.shown.active ? c->p.shown.reason : "prêt", c->p.shown.active ? c->p.shown.text : "", c->m.sub.active ? c->m.sub.reason : "prêt",
             c->m.sub.active ? c->m.sub.text : "");
}

static void do_settle(cx *c)
{
    c->now += c->dur.ms[M12W_T_DEBOUNCE_MS] + 1;
    deliver_tick(c);
    mirror(c);
    consistency(c);
}

static void op_settle(cx *c)
{
    op_begin(c, OP_SETTLE, 0);
    S.settles++;
    do_settle(c);
    op_end(c);
}

/* Une vue qui change vraiment l'affichage et que le filtre accepte : on la choisit parmi les codes de la table et de ses familles. */
static int pick_submittable(cx *c, unsigned *code, int *online, m12w_printer_view *out, const m12w_printer_view *not_view)
{
    for (int tries = 0; tries < 30; tries++) {
        *code = pick_code(c, (int)below(c, 4) - 1);
        *online = (int)below(c, 3);
        const m12w_state st = m12w_state_lookup(*code, (m12w_ustatus_online)*online, c->lang);
        if (st.reason == NULL && !st.known)
            continue;
        if (st.reason != NULL && strlen(st.reason) > M12W_REASON_MAX)
            continue;
        view_of(&st, out);
        if (not_view != NULL && same_view(out, not_view))
            continue;
        return 1;
    }
    return 0;
}

static unsigned state_lines_since(const cx *c, size_t off)
{
    unsigned n = 0;
    for (size_t i = off; i < c->capsz;) {
        const char *s = c->cap + i;
        const char *nl = memchr(s, '\n', c->capsz - i);
        if (nl == NULL)
            break;
        if (starts(s, "STATE: ") || starts(s, "INFO:"))
            n++;
        i += (size_t)(nl - s) + 1u;
    }
    return n;
}

static unsigned debug_lines_since(const cx *c, size_t off)
{
    unsigned n = 0;
    for (size_t i = off; i < c->capsz;) {
        const char *s = c->cap + i;
        const char *nl = memchr(s, '\n', c->capsz - i);
        if (nl == NULL)
            break;
        if (starts(s, "DEBUG: "))
            n++;
        i += (size_t)(nl - s) + 1u;
    }
    return n;
}

/* A (écrit) puis B puis A dans la fenêtre d'anti-rebond : B est différé puis oublié, AUCUNE ligne n'est écrite. */
static void op_aba(cx *c)
{
    op_begin(c, OP_ABA, 0);
    S.abas++;
    if (c->closed_ever || c->null_ran) { /* canal fermé : plus d'anti-rebond, B s'écrit tout de suite, le scénario n'a plus d'objet */
        op_end(c);
        return;
    }
    uint8_t fa[512], fb[512];
    unsigned ca, cb;
    int oa, ob;
    m12w_printer_view sa, sb;
    const int D = c->dur.ms[M12W_T_DEBOUNCE_MS];
    do_settle(c); /* ce qui était différé s'écrit d'abord : A part d'un affichage qui ne bougera plus tout seul */
    if (c->tainted || c->p.has_pending || c->p.stats.suppressed != 0ul || c->p.stats.refused != 0ul ||
        c->p.nposed >= M12W_PRINTER_REASONS_MAX - 1u || !pick_submittable(c, &ca, &oa, &sa, &c->p.shown) ||
        !pick_submittable(c, &cb, &ob, &sb, &sa)) {
        op_end(c);
        return;
    }
    c->clean = !chance(c, 15);
    const size_t na = frame_state(c, fa, sizeof fa, chance(c, 30), ca, oa);
    const size_t nb = frame_state(c, fb, sizeof fb, chance(c, 30), cb, ob);
    c->clean = 0;
    unsigned long ev = c->m.state_events;
    deliver(c, fa, na); /* A est écrit : le délai de la dernière écriture est écoulé */
    /* A doit avoir été lu UNE fois et être AFFICHÉ sans différé : un reste de trame laissé par une opération précédente, ou une trame
     * piégée que l'analyseur refuse, rend le scénario vide (pas faux) */
    if (c->m.state_events != ev + 1u || !same_view(&c->m.sub, &sa) || !same_view(&c->p.shown, &sa) || c->p.has_pending ||
        c->p.stats.suppressed != 0ul || c->p.stats.refused != 0ul || c->p.last_write_ms != c->now) {
        op_end(c);
        return;
    }
    const long long tA = c->now;
    c->now += (long long)below(c, (uint32_t)(D / 2));
    const unsigned def0 = (unsigned)c->p.stats.deferred;
    if (fflush(c->ms) != 0)
        fail("fflush");
    size_t off = c->capsz;
    ev = c->m.state_events;
    deliver(c, fb, nb);
    if (fflush(c->ms) != 0)
        fail("fflush");
    if (c->m.state_events != ev + 1u || !same_view(&c->m.sub, &sb)) { /* B n'a pas été lu comme prévu : scénario vide */
        op_end(c);
        return;
    }
    if (state_lines_since(c, off) != 0u)
        fail("A (écrit), puis B à moins de %d ms : B a été écrit au lieu d'être différé", D);
    if (!c->p.has_pending || (unsigned)c->p.stats.deferred != def0 + 1u)
        fail("B n'a pas été différé (has_pending %d, deferred %lu -> %lu)", c->p.has_pending, (unsigned long)def0,
             (unsigned long)c->p.stats.deferred);
    c->now += (long long)below(c, (uint32_t)(D / 2 - 1));
    if (c->now - tA >= D)
        fail("banc : la fenêtre d'anti-rebond est dépassée (%lld ms >= %d)", c->now - tA, D);
    off = c->capsz;
    ev = c->m.state_events;
    deliver(c, fa, na);
    if (fflush(c->ms) != 0)
        fail("fflush");
    if (c->m.state_events != ev + 1u || !same_view(&c->m.sub, &sa)) {
        op_end(c);
        return;
    }
    if (state_lines_since(c, off) != 0u)
        fail("A, B, A dans la fenêtre d'anti-rebond : des lignes ont été écrites (A est déjà affiché)");
    if (c->p.has_pending)
        fail("A, B, A dans la fenêtre : le différé de B n'a pas été oublié");
    if (!same_view(&c->p.shown, &sa))
        fail("A, B, A dans la fenêtre : l'affichage n'est plus A");
    S.abas_full++;
    off = c->capsz;
    do_settle(c);
    if (fflush(c->ms) != 0)
        fail("fflush");
    if (state_lines_since(c, off) != 0u)
        fail("A, B, A dans la fenêtre : une ligne apparaît après le délai");
    op_end(c);
}

/* Un état répété (même trame, une ou plusieurs fois, rapprochées ou non) ne produit AUCUNE ligne de plus. */
static void op_repeat(cx *c)
{
    op_begin(c, OP_REPEAT, 0);
    S.repeats++;
    uint8_t f[512];
    unsigned code;
    int online;
    m12w_printer_view st;
    if (chance(c, 20)) { /* un code inconnu d'une imprimante en ligne : une ligne DEBUG la première fois, rien ensuite */
        unsigned tries = 0;
        for (; tries < 200u; tries++) {
            code = pick_code(c, -1);
            online = (int)below(c, 2) * 2; /* inconnu ou ONLINE=TRUE : ni l'un ni l'autre ne se déduit */
            const m12w_state u = m12w_state_lookup(code, (m12w_ustatus_online)online, c->lang);
            if (u.reason == NULL && !u.known)
                break;
        }
        do_settle(c); /* ce qui était différé s'écrit d'abord : seul le code inconnu est jugé */
        if (tries < 200u && !c->p.has_pending) {
            c->clean = 1;
            const size_t un = frame_state(c, f, sizeof f, chance(c, 30), code, online);
            c->clean = 0;
            unsigned long evu = c->m.state_events;
            deliver(c, f, un);
            if (c->m.state_events == evu + 1u && c->m.last_code == code && (int)c->m.last_online == online && c->p.stats.suppressed == 0ul) {
                const unsigned times_u = 1u + below(c, 3);
                for (unsigned i = 0; i < times_u; i++) {
                    c->now += (long long)below(c, 2000);
                    if (fflush(c->ms) != 0)
                        fail("fflush");
                    const size_t offu = c->capsz;
                    evu = c->m.state_events;
                    deliver(c, f, un);
                    if (fflush(c->ms) != 0)
                        fail("fflush");
                    if (c->m.state_events == evu + 1u && c->m.last_code == code && (int)c->m.last_online == online &&
                        state_lines_since(c, offu) + debug_lines_since(c, offu) != 0u)
                        fail("un même code inconnu répété (%u, ONLINE %d) a écrit une ligne de plus", code, online);
                }
                S.repeats_full++;
            }
        }
        op_end(c);
        return;
    }
    if (!pick_submittable(c, &code, &online, &st, NULL)) {
        op_end(c);
        return;
    }
    c->clean = !chance(c, 15);
    const size_t n = frame_state(c, f, sizeof f, chance(c, 30), code, online);
    c->clean = 0;
    do_settle(c);
    unsigned long ev = c->m.state_events;
    deliver(c, f, n);
    do_settle(c);
    if (c->m.state_events != ev + 1u || !same_view(&c->m.sub, &st) || !same_view(&c->p.shown, &st) || c->p.has_pending ||
        c->p.stats.suppressed != 0ul || c->p.stats.refused != 0ul || c->tainted) {
        op_end(c); /* la vue n'est pas affichée (trame refusée, reste de trame, plafond) : le scénario est vide */
        return;
    }
    const unsigned times = 1u + below(c, 3);
    for (unsigned i = 0; i < times; i++) {
        c->now += chance(c, 50) ? (long long)below(c, 40) : (long long)c->dur.ms[M12W_T_DEBOUNCE_MS] + (long long)below(c, 40);
        if (fflush(c->ms) != 0)
            fail("fflush");
        const size_t off = c->capsz;
        ev = c->m.state_events;
        deliver(c, f, n);
        if (fflush(c->ms) != 0)
            fail("fflush");
        if (c->m.state_events != ev + 1u) {
            op_end(c);
            return;
        }
        if (state_lines_since(c, off) != 0u)
            fail("le même état répété a produit des lignes (code %u, ONLINE %d)", code, online);
    }
    S.repeats_full++;
    op_end(c);
}

/* Une alternance rapide d'états récupérables, chacun après le délai d'anti-rebond : écrit des lignes à chaque tour, jusqu'au plafond. */
static void op_flap(cx *c)
{
    op_begin(c, OP_FLAP, 0);
    S.flaps++;
    static const unsigned REC[] = {40021u, 41002u, 41120u, 42000u, 42005u, 40600u};
    /* une alternance se joue AU PLUS TÔT à l'échéance exacte de l'anti-rebond (cette borne-là est fermée : « >= »), souvent pile dessus */
    const long long D = c->dur.ms[M12W_T_DEBOUNCE_MS];
    c->now += D + (long long)(chance(c, 33) ? 0u : below(c, 20));
    if (c->p.has_written && c->now < c->p.last_write_ms + D)
        c->now = c->p.last_write_ms + D;
    const int clean_start = !c->p.has_pending && c->p.stats.suppressed == 0ul && c->p.stats.refused == 0ul && !c->tainted &&
                            c->p.nposed < M12W_PRINTER_REASONS_MAX - 1u;
    const unsigned long ev = c->m.state_events;
    uint8_t f[512];
    const unsigned code = chance(c, 10) ? 10001u : REC[c->flap++ % (sizeof REC / sizeof REC[0])];
    c->clean = !chance(c, 15);
    const size_t n = frame_state(c, f, sizeof f, 0, code, 0);
    c->clean = 0;
    deliver(c, f, n);
    /* le délai est écoulé et rien n'était différé : la trame lue une fois doit être AFFICHÉE tout de suite, sans différé */
    if (clean_start && c->m.state_events == ev + 1u && c->p.stats.suppressed == 0ul && c->p.stats.refused == 0ul &&
        (!same_view(&c->p.shown, &c->m.sub) || c->p.has_pending))
        fail("flap : le délai d'anti-rebond (%lld ms) est écoulé et l'état lu n'est pas affiché (différé : %d)", D, c->p.has_pending);
    op_end(c);
}

/* Le canal retour se FERME alors qu'un changement d'état est DIFFÉRÉ (P11). A s'écrit, B tombe dans la fenêtre d'anti-rebond de A, puis la
 * pompe rend -1 AVANT l'échéance : rien ne réveillera plus le filtre, B doit s'écrire à la fermeture (sous le plafond de lignes) et
 * l'affichage finir égal à B. Deux formes : A et B lus d'un même bloc (le rouge intermittent de tests/e2e/test_states.py), ou B lu plus
 * tard, un tick au repos (qui n'écrit rien dans la fenêtre) pouvant précéder la fermeture. Joué par le banc comme la pompe d'emit.c :
 * les octets, puis la fermeture, rien d'autre ; ce que le filtre en fait est jugé par closed_rule (à la fin de l'opération). */
static void op_close(cx *c)
{
    op_begin(c, OP_CLOSE, 0);
    /* Sans rappel d'emit.c (pompe « nue »), c'est une attente du filtre qui voit le -1 : la sonde, qui pompe tant que l'écho ne vient pas. */
    if (c->closed_ever || c->null_ran || c->tainted || (!c->wired && (!c->proof_echo || c->m.echo_seen))) {
        op_end(c);
        return;
    }
    S.closes++;
    do_settle(c); /* ce qui était différé s'écrit d'abord : A part d'un affichage qui ne bougera plus tout seul */
    const long long D = c->dur.ms[M12W_T_DEBOUNCE_MS];
    unsigned ca, cb;
    int oa, ob;
    m12w_printer_view a, b;
    if (c->p.has_pending || !pick_submittable(c, &ca, &oa, &a, &c->p.shown) || !pick_submittable(c, &cb, &ob, &b, &a)) {
        op_end(c);
        return;
    }
    uint8_t fa[512], fb[512], both[1024];
    c->clean = 1; /* trames lues comme écrites */
    const size_t na = frame_state(c, fa, sizeof fa, chance(c, 30), ca, oa);
    const size_t nb = frame_state(c, fb, sizeof fb, chance(c, 30), cb, ob);
    c->clean = 0;
    wait_begin(c, 0); /* la garde d'attente sans borne : le banc appelle la pompe lui-même */
    c->nsched = c->snext; /* ce que l'imprimante allait encore dire est perdu : elle se tait, puis le canal se ferme */
    c->close_at = -1;     /* la fermeture prévue au départ du cas (si elle l'était) est celle de cette opération */
    const unsigned long ev = c->m.state_events;
    const long long tA = c->now;
    if (chance(c, 50)) { /* A et B d'un même bloc */
        memcpy(both, fa, na);
        memcpy(both + na, fb, nb);
        sched_add(c, tA, both, na + nb);
        if (fpump(c, 0) != 1)
            fail("banc : la pompe n'a pas remis le bloc A+B");
    } else { /* A, puis B plus tard mais dans la fenêtre */
        sched_add(c, tA, fa, na);
        if (fpump(c, 0) != 1)
            fail("banc : la pompe n'a pas remis A");
        c->now = tA + (long long)below(c, (uint32_t)D);
        sched_add(c, c->now, fb, nb);
        if (fpump(c, 0) != 1)
            fail("banc : la pompe n'a pas remis B");
    }
    const int bounded = c->m.state_events == ev + 2u && same_view(&c->m.sub, &b); /* les deux trames ont été lues, B est la dernière */
    const int deferred = c->p.has_pending;
    const unsigned long sup0 = c->p.stats.suppressed;
    const unsigned lines0 = c->p.lines;
    const long long left = D - (c->now - tA); /* >= 1 : B est tombé à moins de D de l'écriture de A */
    long long t_close = c->now + (long long)below(c, (uint32_t)(left > 0 ? left : 1));
    if (chance(c, 40) && t_close > c->now) { /* un tick au repos dans la fenêtre : rien ne s'écrit */
        c->now += (long long)below(c, (uint32_t)(t_close - c->now));
        deliver_tick(c);
        if (deferred && !c->p.has_pending)
            fail("un tick au repos DANS la fenêtre d'anti-rebond a écrit le différé (%lld ms depuis A, fenêtre %lld ms)", c->now - tA, D);
    }
    if (t_close > c->now)
        c->now = t_close;
    c->close_at = c->now;
    if (c->wired) {
        if (fpump(c, 1) != -1)
            fail("banc : la pompe n'a pas rendu -1 à la fermeture");
    } else {
        const m12w_probe_result res = m12w_printer_probe(&c->p, fpump, c, NULL);
        if (res != M12W_PROBE_CLOSED)
            fail("banc : la sonde n'a pas vu la fermeture du canal (verdict %d)", (int)res);
    }
    if (!c->closed_ever)
        fail("banc : closed_ever n'est pas posé");
    if (bounded && deferred) {
        S.closes_deferred++;
        if (c->now - tA >= D && c->p.last_write_ms == tA)
            fail("banc : la fermeture est tombée hors de la fenêtre d'anti-rebond (%lld ms >= %lld)", c->now - tA, D);
        if (c->p.stats.suppressed > sup0)
            S.closes_capped++;
    }
    if (c->p.stats.suppressed > sup0 && c->p.lines != lines0)
        fail("la fermeture a compté %u lignes alors que le plafond a refusé le changement (%u avant)", c->p.lines, lines0);
    op_end(c);
}

static void op_feed(cx *c)
{
    op_begin(c, OP_FEED, 0);
    uint8_t buf[2048];
    size_t n = 0;
    const unsigned frames = 1u + below(c, 3);
    for (unsigned i = 0; i < frames; i++) {
        const size_t k = gen_chunk(c, buf + n, sizeof buf - n - 600u);
        n += k;
    }
    feed_chunked(c, buf, n);
    op_end(c);
}

static void op_tick(cx *c)
{
    op_begin(c, OP_TICK, 0);
    deliver_tick(c);
    op_end(c);
}

/* ---------------------------------------------------------------- un cas */

static long long pick_adv(cx *c)
{
    const uint32_t k = below(c, 100);
    if (k < 50)
        return 0;
    if (k < 75)
        return 1 + (long long)below(c, (uint32_t)c->dur.ms[M12W_T_DEBOUNCE_MS] + 50u);
    if (k < 93)
        return 1 + (long long)below(c, (uint32_t)c->maxdur);
    return 1 + (long long)below(c, (uint32_t)(c->maxdur > 1000000 ? 2000000 : 2 * c->maxdur));
}

static void run_op(cx *c, op_kind k)
{
    c->now += pick_adv(c);
    switch (k) {
    case OP_FEED:
        op_feed(c);
        break;
    case OP_TICK:
        op_tick(c);
        break;
    case OP_ARM:
        op_arm(c);
        break;
    case OP_TOKEN:
        op_token(c);
        break;
    case OP_POSE:
        op_pose(c);
        break;
    case OP_RETRACT:
        op_retract(c);
        break;
    case OP_PROBE:
        op_probe(c);
        break;
    case OP_WATTN:
        op_wait_attention(c, 0);
        break;
    case OP_WFRONT:
        op_wait_attention(c, 1);
        break;
    case OP_EPI:
        op_epilogue(c);
        break;
    case OP_WJOB:
        op_wait_job_end(c);
        break;
    case OP_SAYF:
        op_say_fatal(c);
        break;
    case OP_SAYW:
        op_say_write_timeout(c);
        break;
    case OP_FINISH:
        op_finish(c);
        break;
    case OP_QUERY:
        op_query(c);
        break;
    case OP_ABA:
        op_aba(c);
        break;
    case OP_REPEAT:
        op_repeat(c);
        break;
    case OP_SETTLE:
        op_settle(c);
        break;
    case OP_FLAP:
        op_flap(c);
        break;
    case OP_CLOSE:
        op_close(c);
        break;
    case OP_COUNT:
        break;
    }
    if (c->tainted && (k == OP_FEED || k == OP_FLAP || k == OP_ABA || k == OP_REPEAT)) {
        /* un nouvel état soumis refait l'accord entre l'affichage, ce qui a été soumis ET le message INFO: (un retract public de la
         * raison affichée efface son message ; refusé au plafond, il reste jusqu'à ce qu'un état ou finish le remplace) */
        const int info_ok = c->p.shown.active ? (c->p.info_set && strcmp(c->info_now, c->p.shown.text) == 0) : !c->p.info_set;
        if (same_view(&c->p.shown, &c->m.sub) && info_ok)
            c->tainted = 0;
    }
}

static op_kind random_op(cx *c)
{
    static const op_kind W[] = {OP_FEED,  OP_FEED,  OP_FEED,   OP_TICK,  OP_ARM,     OP_TOKEN,  OP_POSE,   OP_POSE,   OP_RETRACT,
                                OP_PROBE, OP_PROBE, OP_WATTN,  OP_WFRONT, OP_EPI,    OP_WJOB,   OP_SAYF,   OP_SAYW,   OP_FINISH,
                                OP_QUERY, OP_ABA,   OP_REPEAT, OP_SETTLE, OP_FLAP,   OP_FEED,   OP_WATTN,  OP_WJOB};
    return W[below(c, sizeof W / sizeof W[0])];
}

static void misc_ops(cx *c, unsigned max)
{
    const unsigned n = below(c, max + 1u);
    for (unsigned i = 0; i < n; i++) {
        static const op_kind M[] = {OP_FEED, OP_FEED, OP_TICK, OP_SETTLE, OP_POSE, OP_RETRACT, OP_QUERY, OP_ABA, OP_REPEAT, OP_FLAP, OP_SAYW};
        run_op(c, M[below(c, sizeof M / sizeof M[0])]);
    }
}

static void pick_durations(cx *c)
{
    static const int V[] = {50, 60, 120, 199, 200, 201, 250, 400, 500, 800, 1000, 1500, 2500, 4000, 7000, 20000};
    if (chance(c, 12)) {
        for (int i = 0; i < M12W_T_COUNT; i++)
            c->dur.ms[i] = m12w_duration_default((m12w_duration_id)i);
    } else {
        for (int i = 0; i < M12W_T_COUNT; i++)
            c->dur.ms[i] = V[below(c, sizeof V / sizeof V[0])];
        if (chance(c, 80) && c->dur.ms[M12W_T_PROBE_SOFT_MS] > c->dur.ms[M12W_T_PROBE_MS]) {
            const int t = c->dur.ms[M12W_T_PROBE_SOFT_MS];
            c->dur.ms[M12W_T_PROBE_SOFT_MS] = c->dur.ms[M12W_T_PROBE_MS];
            c->dur.ms[M12W_T_PROBE_MS] = t;
        }
        if (chance(c, 40)) {
            static const int DB[] = {50, 100, 500, 2000, 100000};
            c->dur.ms[M12W_T_DEBOUNCE_MS] = DB[below(c, sizeof DB / sizeof DB[0])];
        }
        if (chance(c, 1))
            c->dur.ms[below(c, M12W_T_COUNT)] = M12W_T_CEIL_MS;
    }
    c->maxdur = 0;
    for (int i = 0; i < M12W_T_COUNT; i++)
        if (c->dur.ms[i] > c->maxdur)
            c->maxdur = c->dur.ms[i];
}

/* Les durées : lecture pure et chargement, contre une lecture de référence écrite à part. */
static int ref_parse(const char *t, int dflt)
{
    if (t == NULL)
        return dflt;
    const char *p = t;
    int neg = 0;
    if (*p == '-') {
        neg = 1;
        p++;
    }
    if (*p == '\0')
        return dflt;
    unsigned long long v = 0;
    for (; *p != '\0'; p++) {
        if (*p < '0' || *p > '9')
            return dflt;
        if (v < 100000000000ull)
            v = v * 10u + (unsigned)(*p - '0');
    }
    const long long s = neg ? -(long long)v : (long long)v;
    if (s < M12W_T_FLOOR_MS)
        return M12W_T_FLOOR_MS;
    if (s > M12W_T_CEIL_MS)
        return M12W_T_CEIL_MS;
    return (int)s;
}

static char g_envtext[M12W_T_COUNT][48];
static int g_envhas[M12W_T_COUNT];

static const char *fenv(const char *name)
{
    for (int i = 0; i < M12W_T_COUNT; i++)
        if (strcmp(name, m12w_duration_env_name((m12w_duration_id)i)) == 0)
            return g_envhas[i] ? g_envtext[i] : NULL;
    fail("durations_load a demandé une variable inconnue « %s »", name);
}

static void check_durations(cx *c)
{
    static const int DEF[M12W_T_COUNT] = {5000, 45000, 600000, 600000, 5000, 60000, 500};
    for (int i = 0; i < M12W_T_COUNT; i++) {
        if (m12w_duration_default((m12w_duration_id)i) != DEF[i])
            fail("durée par défaut n° %d : %d, le plan dit %d", i, m12w_duration_default((m12w_duration_id)i), DEF[i]);
        static const char *const NAMES[M12W_T_COUNT] = {"M12W_T_PROBE_SOFT_MS", "M12W_T_PROBE_MS", "M12W_T_ATTENTION_PRE_MS",
                                                        "M12W_T_ATTENTION_MID_MS", "M12W_T_CLOSE_MS", "M12W_T_JOBEND_MS",
                                                        "M12W_T_DEBOUNCE_MS"};
        const char *nm = m12w_duration_env_name((m12w_duration_id)i);
        if (nm == NULL || strcmp(nm, NAMES[i]) != 0) /* ces noms sont documentés (docs/dev/RUST-ARCHITECTURE.md) et posés par les bancs */
            fail("nom de variable n° %d : %s, attendu %s", i, nm == NULL ? "(null)" : nm, NAMES[i]);
    }
    if (m12w_duration_env_name((m12w_duration_id)M12W_T_COUNT) != NULL || m12w_duration_env_name((m12w_duration_id)-1) != NULL ||
        m12w_duration_default((m12w_duration_id)M12W_T_COUNT) != 0)
        fail("une durée hors table n'est pas refusée");
    for (int i = 0; i < M12W_T_COUNT; i++) {
        g_envhas[i] = !chance(c, 15);
        const uint32_t k = below(c, 10);
        char *t = g_envtext[i];
        size_t n = 0;
        if (k < 5) {
            if (chance(c, 25))
                t[n++] = '-';
            const unsigned d = below(c, 14);
            for (unsigned j = 0; j < d; j++)
                t[n++] = (char)('0' + (int)below(c, 10));
        } else if (k < 8) {
            static const char *const W[] = {"", "-", "+5", " 5", "5 ", "0x10", "1e3", "12a", "--5", "5-", "٣", "00000000000000000000000000000000000012",
                                            "99999999999999999999999999999999999", "-99999999999999999999999999999999999", "0", "-0", "49", "50", "3600000", "3600001"};
            n = (size_t)snprintf(t, sizeof g_envtext[0], "%s", W[below(c, sizeof W / sizeof W[0])]);
        } else {
            const unsigned d = 1u + below(c, 20);
            for (unsigned j = 0; j < d; j++)
                t[n++] = (char)(1 + (int)below(c, 126));
        }
        t[n] = '\0';
        const int want = ref_parse(g_envhas[i] ? t : NULL, DEF[i]);
        if (m12w_duration_parse(g_envhas[i] ? t : NULL, DEF[i]) != want)
            fail("duration_parse(« %s ») rend %d, attendu %d", g_envhas[i] ? t : "(null)", m12w_duration_parse(g_envhas[i] ? t : NULL, DEF[i]),
                 want);
        S.dur_checks++;
    }
    m12w_durations d;
    m12w_durations_load(&d, fenv);
    for (int i = 0; i < M12W_T_COUNT; i++) {
        const int want = ref_parse(g_envhas[i] ? g_envtext[i] : NULL, DEF[i]);
        if (d.ms[i] != want)
            fail("durations_load : durée n° %d = %d pour « %s », attendu %d", i, d.ms[i], g_envhas[i] ? g_envtext[i] : "(absente)", want);
    }
}

/* Un cas. Rend l'empreinte de tout ce qu'il a écrit et décidé, pour la comparaison de déterminisme. */
static uint64_t run_case(cx *c, uint64_t seed, uint64_t idx)
{
    memset(c, 0, sizeof *c);
    c->idx = idx;
    c->seed = seed;
    c->hash = 0xcbf29ce484222325ull;
    c->close_at = c->stop_at = -1;
    G = c;
    fz_seed_case(&c->r, seed, idx);
    c->tracen = 0;
    pick_durations(c);
    c->lang = chance(c, 50) ? M12W_LANG_FR : M12W_LANG_EN;
    c->now = (long long)below(c, 5000);
    m12w_printer_init_with(&c->p, &c->dur, c->lang, fclock, c);
    m12w_ustatus_init(&c->shadow, sh_sink, c);
    if (chance(c, 20)) {
        c->p.proof_echo = 0; /* la garde P5 : toute trame d'état valide prouve que l'imprimante répond */
        c->proof_echo = 0;
    } else {
        c->proof_echo = 1;
    }
    tr(c, "cas %llu graine %llu durées %d/%d/%d/%d/%d/%d/%d langue %d preuve %s", (unsigned long long)idx, (unsigned long long)seed,
       c->dur.ms[0], c->dur.ms[1], c->dur.ms[2], c->dur.ms[3], c->dur.ms[4], c->dur.ms[5], c->dur.ms[6], (int)c->lang,
       c->proof_echo ? "écho" : "trame");

    c->ms = open_memstream(&c->cap, &c->capsz);
    if (c->ms == NULL)
        fail("open_memstream");
    stderr = c->ms;

    check_durations(c);
    c->chatty = chance(c, 12);
    c->wired = !chance(c, 25);
    if (chance(c, 20))
        c->close_at = (long long)below(c, (uint32_t)(c->maxdur > 400000 ? 400000 : c->maxdur + 1));
    if (chance(c, 25))
        c->stop_at = (long long)below(c, (uint32_t)(c->maxdur > 400000 ? 400000 : 2 * c->maxdur + 1));
    /* le calendrier de départ : des arrivées d'octets à des dates quelconques */
    {
        const unsigned k = below(c, 30);
        const long long span = c->maxdur > 300000 ? 300000 : 2LL * c->maxdur;
        for (unsigned i = 0; i < k; i++) {
            uint8_t buf[512];
            const size_t n = gen_chunk(c, buf, sizeof buf);
            sched_add(c, spread(c, span), buf, n);
        }
    }

    const uint32_t prof = below(c, 100);
    if (prof < 45) { /* l'ordre légal du cycle de vie, des opérations quelconques entre les phases */
        if (chance(c, 60))
            run_op(c, OP_ARM);
        else if (chance(c, 30))
            run_op(c, OP_TOKEN);
        misc_ops(c, 3);
        run_op(c, OP_PROBE);
        misc_ops(c, 3);
        run_op(c, OP_WATTN);
        const unsigned fr = below(c, 3);
        for (unsigned i = 0; i < fr; i++) {
            misc_ops(c, 2);
            run_op(c, OP_WFRONT);
        }
        misc_ops(c, 2);
        if (chance(c, 75))
            run_op(c, OP_EPI);
        misc_ops(c, 2);
        run_op(c, OP_WJOB);
        if (chance(c, 90))
            run_op(c, OP_FINISH);
        misc_ops(c, 2);
    } else if (prof < 68) { /* un ordre quelconque, illégal compris */
        const unsigned n = 5u + below(c, 55);
        for (unsigned i = 0; i < n; i++)
            run_op(c, random_op(c));
    } else if (prof < 76) { /* un imprimante bavarde : le plafond de lignes */
        c->dur.ms[M12W_T_DEBOUNCE_MS] = 50;
        c->p.dur.ms[M12W_T_DEBOUNCE_MS] = 50;
        const unsigned n = 90u + below(c, 110);
        for (unsigned i = 0; i < n; i++) {
            run_op(c, chance(c, 90) ? OP_FLAP : (chance(c, 50) ? OP_POSE : OP_QUERY));
            if (chance(c, 3))
                run_op(c, OP_SETTLE);
        }
        run_op(c, OP_SETTLE);
        run_op(c, OP_FINISH);
    } else if (prof < 82) {
        /* le BORD du plafond : la sonde, l'attente et leurs messages quand il ne reste que quelques lignes (une ou deux, ou aucune).
         * Le défaut que ce fuzz a trouvé au cas 32444 de la graine 1 (le message « ne répond pas encore » que le plafond empêchait
         * d'effacer) n'existe que dans cette région, que ni l'ordre légal ni la bavarde ne visitent avec des sondes derrière. */
        c->dur.ms[M12W_T_DEBOUNCE_MS] = 50;
        c->p.dur.ms[M12W_T_DEBOUNCE_MS] = 50;
        const unsigned target = M12W_PRINTER_LINES_MAX - 12u + below(c, 12u); /* 188 … 199 */
        for (unsigned i = 0; i < 400u && c->p.lines < target; i++)
            run_op(c, OP_FLAP);
        if (chance(c, 60))
            run_op(c, OP_ARM);
        else if (chance(c, 30))
            run_op(c, OP_TOKEN);
        const unsigned n = 2u + below(c, 6);
        for (unsigned i = 0; i < n; i++) {
            const uint32_t k = below(c, 100);
            run_op(c, k < 42 ? OP_PROBE : k < 57 ? OP_FLAP : k < 67 ? OP_WATTN : k < 74 ? OP_WFRONT : k < 80 ? OP_QUERY : k < 91 ? OP_RETRACT : OP_SETTLE);
        }
        if (chance(c, 50)) {
            run_op(c, OP_EPI);
            run_op(c, OP_WJOB);
        }
        run_op(c, OP_FINISH);
    } else if (prof < 90) { /* les raisons posées : le tableau de huit */
        const unsigned n = 12u + below(c, 40);
        for (unsigned i = 0; i < n; i++)
            run_op(c, chance(c, 80) ? OP_POSE : (chance(c, 50) ? OP_RETRACT : OP_FLAP));
        run_op(c, OP_FINISH);
    } else if (prof < 95) {
        /* la FERMETURE du canal avec un changement différé (P11), seule ou au bord du plafond de lignes (il reste de 1 à 12 lignes : le
         * différé écrit à la fermeture est budgété comme tout autre, refusé en entier s'il ne tient pas, jamais une 201e ligne) */
        if (chance(c, 40)) {
            c->dur.ms[M12W_T_DEBOUNCE_MS] = 50;
            c->p.dur.ms[M12W_T_DEBOUNCE_MS] = 50;
            const unsigned target = M12W_PRINTER_LINES_MAX - 12u + below(c, 12u); /* 188 … 199 */
            for (unsigned i = 0; i < 400u && c->p.lines < target; i++)
                run_op(c, OP_FLAP);
            const unsigned k = below(c, 4);
            for (unsigned i = 0; i < k; i++)
                run_op(c, OP_POSE);
        } else {
            misc_ops(c, 4);
        }
        run_op(c, OP_CLOSE);
        misc_ops(c, 3);
        if (chance(c, 40))
            run_op(c, chance(c, 50) ? OP_PROBE : OP_WJOB);
        run_op(c, OP_FINISH);
    } else { /* l'attente du JOB END sous un flux de signes de vie */
        c->chatty = 1;
        run_op(c, OP_ARM);
        run_op(c, OP_PROBE);
        run_op(c, OP_EPI);
        run_op(c, OP_WJOB);
        run_op(c, OP_FINISH);
    }
    if (chance(c, 60))
        run_op(c, OP_FINISH);
    else
        run_op(c, OP_SETTLE);
    hash_num(c, c->now);
    hash_num(c, (long long)c->p.lines);
    hash_num(c, (long long)c->p.stats.deferred);
    hash_num(c, (long long)c->p.stats.suppressed);
    hash_num(c, (long long)c->p.stats.refused);
    hash_num(c, (long long)c->p.nposed);
    if (c->cap_lines)
        S.caps++;
    if (c->refused_lines)
        S.refusals++;

    (void)fclose(c->ms);
    free(c->cap);
    c->ms = NULL;
    c->cap = NULL;
    stderr = fz_err;
    return c->hash;
}

static cx CASE;

int main(int argc, char **argv)
{
    const fz_args a = fz_parse_args(argc, argv);
    fz_err = stderr;
    init_tables();
    for (uint64_t k = 0; k < a.cases; k++) {
        const uint64_t idx = a.first + k;
        S.cases++;
        const uint64_t h1 = run_case(&CASE, a.seed, idx);
        /* la même graine, les mêmes sorties : le second passage ne refait que le tirage, les contrôles ne sont pas relâchés */
        const uint64_t h2 = run_case(&CASE, a.seed, idx);
        if (h1 != h2) {
            G = &CASE;
            fail("NON DÉTERMINISTE : deux passages de la même graine donnent les empreintes %016llx et %016llx",
                 (unsigned long long)h1, (unsigned long long)h2);
        }
    }
    printf("fuzz_printer : %llu cas (graine %llu, du cas %llu) : %llu opérations, %llu évènements lus, %llu lignes relues ; "
           "sonde %llu/%llu/%llu/%llu, attente %llu/%llu/%llu/%llu, frontière %llu/%llu/%llu/%llu, JOB END %llu/%llu/%llu/%llu/%llu/%llu ; "
           "%llu alternances, %llu A-B-A, %llu répétitions, %llu plafonds de lignes, %llu raisons refusées, %llu finish, "
           "%llu fermetures (%llu avec un différé, %llu refusé par le plafond), 0 faute\n",
           (unsigned long long)a.cases, (unsigned long long)a.seed, (unsigned long long)a.first, S.ops, S.events, S.lines, S.probe[0],
           S.probe[1], S.probe[2], S.probe[3], S.attn[0], S.attn[1], S.attn[2], S.attn[3], S.front[0], S.front[1], S.front[2],
           S.front[3], S.jobend[0], S.jobend[1], S.jobend[2], S.jobend[3], S.jobend[4], S.jobend[5], S.flaps, S.abas_full, S.repeats_full, S.caps,
           S.refusals, S.finishes, S.closes, S.closes_deferred, S.closes_capped);
    /* un harnais qui ne voit jamais un verdict ne le teste pas : sur une vraie série, chaque verdict doit être arrivé */
    if (a.cases >= 3000) {
        int ok = 1;
        for (int i = 0; i < 4; i++)
            ok = ok && S.probe[i] > 0 && S.attn[i] > 0 && S.front[i] > 0;
        for (int i = 0; i < 6; i++)
            ok = ok && S.jobend[i] > 0;
        ok = ok && S.caps > 0 && S.refusals > 0 && S.abas_full > 0 && S.repeats_full > 0 && S.closes_deferred > 0 && S.closes_capped > 0;
        if (!ok) {
            fprintf(fz_err, "fuzz_printer: un verdict, le plafond de lignes ou un scénario n'a jamais été atteint : le chemin n'est plus couvert\n");
            return 1;
        }
    }
    return 0;
}
