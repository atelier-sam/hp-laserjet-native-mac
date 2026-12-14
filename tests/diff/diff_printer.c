/* Aide du différentiel pour `printer` : LA CONVERSATION AVEC L'IMPRIMANTE (src/printer.c) jouée sur le vrai C, dans un monde SIMULÉ : une
 * horloge qui n'avance que par la pompe ou par un appel `ADV`, une pompe qui rejoue un calendrier d'arrivées d'octets, un arrêt, et le
 * flux stderr de l'enregistreur capturé en mémoire. Rien ne dort, rien ne lit un descripteur, rien ne lit l'environnement.
 *
 * Cette aide est construite DEUX fois : `diff_printer` (la preuve de vie par l'ÉCHO, M12W_PROBE_BY_ECHO = 1, le défaut du C) et
 * `diff_printer_trame` (`printer_trame.o`, compilé avec -DM12W_PROBE_BY_ECHO=0 : toute trame d'état valide prouve que l'imprimante répond).
 * Le même script est donc joué par les deux variantes ; seul le nom du protocole change (M12W_DIFF_NOM).
 *
 * Entrée :
 *   CONFIG : 7 × u32 durées en ms (dans l'ordre de m12w_duration_id), u32 langue (0 en, 1 fr), u64 heure de départ de l'horloge ;
 *   u32 nombre d'appels, puis chaque appel : u32 genre, puis ses arguments :
 *     0 FEED  champ octets (n == 0 : un tick)      1 TICK                  2 CLOSED
 *     3 POSE  champ raison      4 RETRACT champ raison      5 FINISH      6 SET_TOKEN champ jeton
 *     7 PROBE, 8 WAIT_ATTENTION, 9 WAIT_FRONTIER, 11 WAIT_JOB_END : u32 mode (bit 0 : pompe NULL ; bit 1 : arrêt NULL)
 *    10 EPILOGUE u32 mode (bit 0 : pompe NULL)
 *    12 SAY_FATAL     13 SAY_WRITE_TIMEOUT u32 limite_ms (un int), u32 closing     14 ADV u32 ms
 *    15 SCHED_BYTES u64 délai, champ octets : une arrivée à (horloge + délai), après celles de même date déjà prévues
 *    16 SCHED_CLOSE u64 délai : le canal se ferme à (horloge + délai) quand plus rien n'est à livrer
 *    17 SCHED_STOP u64 délai : l'arrêt est demandé à partir de (horloge + délai)
 *    18 STOP_AFTER u32 n : l'arrêt est demandé à partir du (n+1)e appel suivant du test d'arrêt
 *    19 JITTER u32 n, n × u32 : la liste cyclique des écarts de la pompe (voir fpump)
 *    20 OBSERVE : rien (pour relever l'état)
 * Sortie : après CHAQUE appel : u32 code de retour (les rendus de pose, set_token, probe, wait_* ; 0 sinon), le champ des octets écrits sur
 * stderr pendant l'appel, puis l'ÉTAT observable (put_state) : l'horloge, les compteurs du monde, et tous les champs de m12w_printer que le
 * comportement lit (jamais un champ périmé : un différé qui n'en est pas un, un jeton non armé...).
 *
 * Hors du champ de ce banc, par construction (gardé par tests/unit/test_printer.c) : `m12w_printer_init` (lit l'environnement),
 * `m12w_printer_arm` (pid et horloge réelle), l'horloge par défaut, une raison ou un jeton NULL, une pompe ou un arrêt qui viole son contrat. */
#include <stdarg.h>

#include "diff.h"
#include "log.h"
#include "printer.h"
#include "states.h"
#include "ustatus.h"

#ifndef M12W_DIFF_NOM
#define M12W_DIFF_NOM "printer"
#endif

enum {
    O_FEED = 0,
    O_TICK,
    O_CLOSED,
    O_POSE,
    O_RETRACT,
    O_FINISH,
    O_SET_TOKEN,
    O_PROBE,
    O_WAIT_ATTENTION,
    O_WAIT_FRONTIER,
    O_EPILOGUE,
    O_WAIT_JOB_END,
    O_SAY_FATAL,
    O_SAY_WRITE_TIMEOUT,
    O_ADV,
    O_SCHED_BYTES,
    O_SCHED_CLOSE,
    O_SCHED_STOP,
    O_STOP_AFTER,
    O_JITTER,
    O_OBSERVE,
    O_N
};

/* ------------------------------------------------------------------------------------------------ le monde simulé */

typedef struct {
    long long at;
    size_t off, n;
} deliv_t;

typedef struct {
    m12w_printer p;
    long long now;
    deliv_t *sched;
    size_t nsched, capsched, snext;
    dbuf pool;
    int has_close, has_stop, has_limit;
    long long close_at, stop_at;
    unsigned long stop_calls, stop_limit, pump_calls, pump_calls_op;
    uint32_t *jit;
    size_t njit, jpos;
    int closed_ever, last_timeout;
    long long guard_until;
} world;

static world W;

#define GUARD_MS (40LL * 1000 * 1000) /* une attente qui dépasse ceci à partir du début de l'appel ne finira pas : faute de l'oracle */
#define GUARD_TURNS 4000000ul

static void world_reset(long long now0)
{
    free(W.sched);
    free(W.pool.p);
    free(W.jit);
    memset(&W, 0, sizeof W);
    W.now = now0;
}

static long long fclock(void *ctx)
{
    (void)ctx;
    return W.now;
}

static int fstop(void)
{
    W.stop_calls++;
    if (W.has_stop && W.now >= W.stop_at)
        return 1;
    return W.has_limit && W.stop_calls > W.stop_limit;
}

static void sched_add(long long at, const uint8_t *b, size_t n)
{
    if (n == 0)
        diff_die("printer : une arrivée vide (la pompe rend 1 pour des octets)");
    if (W.nsched == W.capsched) {
        const size_t cap = W.capsched != 0 ? W.capsched * 2u : 32u;
        deliv_t *q = realloc(W.sched, cap * sizeof *q);
        if (q == NULL)
            diff_die("mémoire insuffisante");
        W.sched = q;
        W.capsched = cap;
    }
    const size_t off = W.pool.len;
    dbuf_put(&W.pool, b, n);
    /* rangée parmi les arrivées pas encore livrées, APRÈS celles de même date */
    size_t pos = W.nsched;
    while (pos > W.snext && W.sched[pos - 1u].at > at) {
        W.sched[pos] = W.sched[pos - 1u];
        pos--;
    }
    W.sched[pos].at = at;
    W.sched[pos].off = off;
    W.sched[pos].n = n;
    W.nsched++;
}

/* Le contrat de m12w_emit_pump : 1 si des octets sont arrivés (remis au puits), 0 au bout du délai ou sur un signal (le temps a passé ET le
 * puits a reçu un tick : idle_tick d'emit.c, aussi à 0 ms), -1 quand le canal est fermé. Les écarts de temps d'un tour qui n'a rien vu venir
 * viennent de la liste JITTER, cyclique : 0 exact, 1 plus tôt (un signal), 2 plus tard (poll rend la main en retard), 3 exact. */
static int fpump(void *ctx, int timeout_ms)
{
    (void)ctx;
    W.pump_calls++;
    if (W.now > W.guard_until)
        diff_die("printer : ATTENTE SANS BORNE (l'horloge a dépassé la garde sans verdict)");
    if (++W.pump_calls_op > GUARD_TURNS)
        diff_die("printer : ATTENTE SANS BORNE (trop de tours de pompe dans un appel)");
    if (timeout_ms < 0 || timeout_ms > M12W_WAIT_STEP_MS)
        diff_die("printer : la pompe reçoit un délai hors de 0..WAIT_STEP (contrat violé par le C)");
    W.last_timeout = timeout_ms;
    if (W.closed_ever)
        return -1;
    const long long horizon = W.now + timeout_ms;
    if (W.snext < W.nsched && W.sched[W.snext].at <= horizon) {
        const deliv_t d = W.sched[W.snext++];
        if (d.at > W.now)
            W.now = d.at;
        m12w_printer_feed(W.pool.p + d.off, d.n, &W.p);
        return 1;
    }
    if (W.snext >= W.nsched && W.has_close && W.close_at <= horizon) {
        if (W.close_at > W.now)
            W.now = W.close_at;
        W.closed_ever = 1;
        return -1;
    }
    long long adv = 0;
    if (timeout_ms > 0) {
        adv = timeout_ms;
        if (W.njit != 0) {
            const uint32_t j = W.jit[W.jpos++ % W.njit];
            const uint32_t v = j >> 2;
            switch (j & 3u) {
            case 1:
                adv = 1 + (long long)(v % (uint32_t)timeout_ms);
                break;
            case 2:
                adv = timeout_ms + (long long)(v % 151u);
                break;
            default:
                break;
            }
        }
    }
    W.now += adv;
    m12w_printer_feed(NULL, 0, &W.p);
    return 0;
}

/* ------------------------------------------------------------------------------------------------ l'état observable */

static void put_view(dbuf *o, const m12w_printer_view *v)
{
    dbuf_u32(o, (uint32_t)v->active);
    dbuf_champ(o, v->reason, strnlen(v->reason, sizeof v->reason));
    dbuf_champ(o, v->text, strnlen(v->text, sizeof v->text));
}

static void put_state(dbuf *o)
{
    const m12w_printer *p = &W.p;
    dbuf_u64(o, (uint64_t)W.now);
    dbuf_u64(o, (uint64_t)W.pump_calls);
    dbuf_u64(o, (uint64_t)W.stop_calls);
    dbuf_u32(o, (uint32_t)W.snext);
    dbuf_u32(o, (uint32_t)W.closed_ever);
    dbuf_u32(o, (uint32_t)W.last_timeout);
    dbuf_u32(o, p->nposed);
    for (unsigned i = 0; i < p->nposed; i++)
        dbuf_champ(o, p->posed[i], strnlen(p->posed[i], sizeof p->posed[i]));
    put_view(o, &p->shown);
    dbuf_u32(o, (uint32_t)p->info_set);
    dbuf_u32(o, (uint32_t)p->has_pending);
    if (p->has_pending)
        put_view(o, &p->pending);
    dbuf_u32(o, (uint32_t)p->closed);
    dbuf_u64(o, (uint64_t)p->last_write_ms);
    dbuf_u32(o, (uint32_t)p->has_written);
    dbuf_u32(o, p->lines);
    dbuf_u32(o, (uint32_t)p->cap_noted);
    dbuf_u32(o, (uint32_t)p->refused_noted);
    dbuf_u32(o, (uint32_t)p->has_ignored);
    if (p->has_ignored) {
        dbuf_u32(o, p->ignored_code);
        dbuf_u32(o, (uint32_t)p->ignored_online);
    }
    dbuf_u64(o, (uint64_t)p->stats.deferred);
    dbuf_u64(o, (uint64_t)p->stats.suppressed);
    dbuf_u64(o, (uint64_t)p->stats.refused);
    dbuf_u32(o, (uint32_t)p->proof_echo);
    dbuf_u32(o, (uint32_t)p->token_set);
    if (p->token_set)
        dbuf_champ(o, p->token, strnlen(p->token, sizeof p->token));
    dbuf_u32(o, (uint32_t)p->echo_seen);
    dbuf_u32(o, (uint32_t)p->frame_seen);
    dbuf_u64(o, (uint64_t)p->echo_other);
    dbuf_u32(o, (uint32_t)p->att_cls);
    dbuf_champ(o, p->att_text, strnlen(p->att_text, sizeof p->att_text));
    dbuf_u32(o, (uint32_t)p->probe_info);
    dbuf_u32(o, (uint32_t)p->epi_marked);
    dbuf_u64(o, (uint64_t)p->epi_ms);
    dbuf_u64(o, (uint64_t)p->progress_ms);
    dbuf_u64(o, (uint64_t)p->early_frames);
    dbuf_u64(o, (uint64_t)p->late_frames);
    dbuf_u32(o, (uint32_t)p->outcome);
    dbuf_u32(o, (uint32_t)p->cancel_result);
    dbuf_u32(o, (uint32_t)p->fatal_said);
    dbuf_u64(o, (uint64_t)p->parser.count.frames);
    dbuf_u64(o, (uint64_t)p->parser.count.malformed);
    dbuf_u64(o, (uint64_t)p->parser.count.discarded_lines);
    /* ce que les accesseurs rendent */
    dbuf_u32(o, (uint32_t)m12w_printer_answered(p));
    dbuf_u32(o, (uint32_t)m12w_printer_fatal(p));
    const char *tok = m12w_printer_token(p);
    dbuf_u32(o, tok != NULL ? 1u : 0u);
    if (tok != NULL)
        dbuf_str(o, tok);
}

/* ------------------------------------------------------------------------------------------------ l'oracle */

static char *cstr_nonul(const uint8_t *p, size_t n)
{
    if (n != 0 && memchr(p, 0, n) != NULL)
        diff_die("printer : un NUL dans une chaîne C (le générateur n'en tire pas)");
    return diff_cstr(p, n);
}

static void oracle(const uint8_t *in, size_t len, dbuf *out)
{
    dcur c = {in, len, 0};
    m12w_durations d;
    for (int i = 0; i < M12W_T_COUNT; i++) {
        const uint32_t v = dcur_u32(&c);
        if (v > 0x7FFFFFFFu)
            diff_die("printer : durée hors d'un int");
        d.ms[i] = (int)v;
    }
    const uint32_t lang = dcur_u32(&c);
    if (lang > 1u)
        diff_die("printer : langue hors de l'énumération");
    const long long now0 = (long long)dcur_u64(&c);
    const uint32_t nops = dcur_u32(&c);
    world_reset(now0);
    m12w_printer_init_with(&W.p, &d, (m12w_lang)lang, fclock, NULL);

    char *cap = NULL;
    size_t capsz = 0;
    FILE *ms = open_memstream(&cap, &capsz);
    if (ms == NULL)
        diff_die("printer : open_memstream");
    FILE *const saved = stderr;
    stderr = ms;
    size_t capoff = 0;

    for (uint32_t k = 0; k < nops; k++) {
        const uint32_t kind = dcur_u32(&c);
        int rc = 0;
        W.pump_calls_op = 0;
        W.guard_until = W.now + GUARD_MS;
        switch (kind) {
        case O_FEED: {
            size_t n;
            const uint8_t *b = dcur_champ(&c, &n);
            m12w_printer_feed(n != 0 ? b : NULL, n, &W.p);
            break;
        }
        case O_TICK:
            m12w_printer_tick(&W.p);
            break;
        case O_CLOSED:
            m12w_printer_closed(&W.p);
            break;
        case O_POSE:
        case O_RETRACT:
        case O_SET_TOKEN: {
            size_t n;
            const uint8_t *b = dcur_champ(&c, &n);
            char *s = cstr_nonul(b, n);
            if (kind == O_POSE)
                rc = m12w_printer_pose(&W.p, s);
            else if (kind == O_RETRACT)
                m12w_printer_retract(&W.p, s);
            else
                rc = m12w_printer_set_token(&W.p, s);
            free(s);
            break;
        }
        case O_FINISH:
            m12w_printer_finish(&W.p);
            break;
        case O_PROBE:
        case O_WAIT_ATTENTION:
        case O_WAIT_FRONTIER:
        case O_WAIT_JOB_END: {
            const uint32_t mode = dcur_u32(&c);
            m12w_pump_fn pump = (mode & 1u) ? NULL : fpump;
            m12w_stop_fn stop = (mode & 2u) ? NULL : fstop;
            if (kind == O_PROBE)
                rc = (int)m12w_printer_probe(&W.p, pump, NULL, stop);
            else if (kind == O_WAIT_ATTENTION)
                rc = (int)m12w_printer_wait_attention(&W.p, pump, NULL, stop);
            else if (kind == O_WAIT_FRONTIER)
                rc = (int)m12w_printer_wait_frontier(&W.p, pump, NULL, stop);
            else
                rc = (int)m12w_printer_wait_job_end(&W.p, pump, NULL, stop);
            break;
        }
        case O_EPILOGUE: {
            const uint32_t mode = dcur_u32(&c);
            m12w_printer_epilogue_written(&W.p, (mode & 1u) ? NULL : fpump, NULL);
            break;
        }
        case O_SAY_FATAL:
            m12w_printer_say_fatal(&W.p);
            break;
        case O_SAY_WRITE_TIMEOUT: {
            const int limit = (int)dcur_u32(&c);
            const uint32_t closing = dcur_u32(&c);
            m12w_printer_say_write_timeout(&W.p, limit, (int)closing);
            break;
        }
        case O_ADV:
            W.now += (long long)dcur_u32(&c);
            break;
        case O_SCHED_BYTES: {
            const long long delta = (long long)dcur_u64(&c);
            size_t n;
            const uint8_t *b = dcur_champ(&c, &n);
            sched_add(W.now + delta, b, n);
            break;
        }
        case O_SCHED_CLOSE:
            W.has_close = 1;
            W.close_at = W.now + (long long)dcur_u64(&c);
            break;
        case O_SCHED_STOP:
            W.has_stop = 1;
            W.stop_at = W.now + (long long)dcur_u64(&c);
            break;
        case O_STOP_AFTER:
            W.has_limit = 1;
            W.stop_limit = W.stop_calls + dcur_u32(&c);
            break;
        case O_JITTER: {
            const uint32_t nj = dcur_u32(&c);
            free(W.jit);
            W.jit = nj != 0 ? malloc((size_t)nj * sizeof *W.jit) : NULL;
            if (nj != 0 && W.jit == NULL)
                diff_die("mémoire insuffisante");
            for (uint32_t j = 0; j < nj; j++)
                W.jit[j] = dcur_u32(&c);
            W.njit = nj;
            W.jpos = 0;
            break;
        }
        case O_OBSERVE:
            break;
        default:
            diff_die("printer : genre d'appel inconnu");
        }
        if (fflush(ms) != 0)
            diff_die("printer : fflush de la capture");
        dbuf_u32(out, (uint32_t)rc);
        dbuf_champ(out, cap + capoff, capsz - capoff);
        capoff = capsz;
        put_state(out);
    }
    dcur_fin(&c);
    stderr = saved;
    (void)fclose(ms);
    free(cap);
}

/* ------------------------------------------------------------------------------------------------ le script en construction */

typedef struct {
    dbuf ops;
    uint32_t n;
    uint32_t dur[M12W_T_COUNT];
    uint32_t lang;
    uint64_t now0;
} script_t;

static void s_begin(script_t *s)
{
    memset(s, 0, sizeof *s);
    for (int i = 0; i < M12W_T_COUNT; i++)
        s->dur[i] = (uint32_t)m12w_duration_default((m12w_duration_id)i);
    s->lang = 1;
}

static void s_kind(script_t *s, uint32_t kind)
{
    dbuf_u32(&s->ops, kind);
    s->n++;
}

static void s_plain(script_t *s, uint32_t kind)
{
    s_kind(s, kind);
}

static void s_u32(script_t *s, uint32_t kind, uint32_t a)
{
    s_kind(s, kind);
    dbuf_u32(&s->ops, a);
}

static void s_bytes(script_t *s, uint32_t kind, const void *p, size_t n)
{
    s_kind(s, kind);
    dbuf_champ(&s->ops, p, n);
}

static void s_str(script_t *s, uint32_t kind, const char *str)
{
    s_bytes(s, kind, str, strlen(str));
}

static void s_sched(script_t *s, uint64_t delta, const void *p, size_t n)
{
    if (n == 0) /* une arrivée vide n'existe pas : la pompe rend 1 pour des octets, 0 pour rien */
        return;
    s_kind(s, O_SCHED_BYTES);
    dbuf_u64(&s->ops, delta);
    dbuf_champ(&s->ops, p, n);
}

static void s_sched_str(script_t *s, uint64_t delta, const char *str)
{
    s_sched(s, delta, str, strlen(str));
}

static void s_delta(script_t *s, uint32_t kind, uint64_t delta)
{
    s_kind(s, kind);
    dbuf_u64(&s->ops, delta);
}

static void s_emit(script_t *s, dbuf *in)
{
    for (int i = 0; i < M12W_T_COUNT; i++)
        dbuf_u32(in, s->dur[i]);
    dbuf_u32(in, s->lang);
    dbuf_u64(in, s->now0);
    dbuf_u32(in, s->n);
    dbuf_put(in, s->ops.p, s->ops.len);
    free(s->ops.p);
}

/* ------------------------------------------------------------------------------------------------ les trames */

#define TOK "m12w-jeton-0001"
#define ECHO_OURS "@PJL ECHO " TOK "\r\n\f"
#define ECHO_OTHER "@PJL ECHO m12w-jeton-0002\r\n\f"
#define STATE_41102 "@PJL INFO STATUS\r\nCODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\f"
#define STATE_41002 "@PJL USTATUS DEVICE\r\nCODE=41002\r\nONLINE=FALSE\r\n\f"
#define STATE_40021 "@PJL USTATUS DEVICE\r\nCODE=40021\r\nONLINE=FALSE\r\n\f"
#define STATE_42001 "@PJL USTATUS DEVICE\r\nCODE=42001\r\nONLINE=FALSE\r\n\f"
#define STATE_50003 "@PJL USTATUS DEVICE\r\nCODE=50003\r\nONLINE=FALSE\r\n\f"
#define STATE_40050 "@PJL USTATUS DEVICE\r\nCODE=40050\r\nONLINE=FALSE\r\n\f"
#define STATE_READY "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\f"
#define STATE_REPOS "@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"PRET\"\r\nONLINE=TRUE\r\n\f"
#define STATE_UNKNOWN_OFF "@PJL INFO STATUS\r\nCODE=12345\r\nONLINE=FALSE\r\n\f"
#define STATE_41120_ON "@PJL INFO STATUS\r\nCODE=41120\r\nONLINE=TRUE\r\n\f"
#define STATE_41120_OFF "@PJL INFO STATUS\r\nCODE=41120\r\nONLINE=FALSE\r\n\f"
#define JOB_START "@PJL USTATUS JOB\r\nSTART\r\n\f"
#define JOB_END_OK "@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\f"
#define JOB_END_BARE "@PJL USTATUS JOB\r\nEND\r\n\f"
#define JOB_END_WEIRD "@PJL USTATUS JOB\r\nEND\r\nRESULT=WEIRD\r\n\f"
#define JOB_END_USER "@PJL USTATUS JOB\r\nEND\r\nRESULT=USER_CANCELED\r\n\f"
#define JOB_END_HOST "@PJL USTATUS JOB END\r\nRESULT=HOST_CANCELED\r\n\f"
#define JOB_END_RES "@PJL USTATUS JOB\r\nEND\r\nRESULT=RESOURCE_CANCELED\r\n\f"
#define JOB_CANCELED "@PJL USTATUS JOB CANCELED\r\n\f"
#define JOB_CANCELED_BODY "@PJL USTATUS JOB\r\nCANCELED\r\nRESULT=HOST_CANCELED\r\n\f"
#define PAGE_1 "@PJL USTATUS PAGE\r\n1\r\n\f"

static const char *const GOOD_TOKENS[] = {TOK, "a", "1f3-5a7b9c-0", "tok_A-Z_09", "0123456789012345678901234567890123456789"};
static const char *const BAD_TOKENS[] = {"", "a b", "tok.", "\xff", "01234567890123456789012345678901234567890", "m12w jeton"};

static const unsigned CODES_READY[] = {10001, 10003, 10023};
static const unsigned CODES_RECOV[] = {40021, 40120, 40121, 40131, 40600, 41002, 41003, 41004, 41100, 41102, 41104, 41150, 41199,
                                       42000, 42001, 42002, 42003, 42004, 42005, 41000, 41999, 41120, 40001, 40999};
static const unsigned CODES_FATAL[] = {40050, 40060, 40072, 50003, 50005, 50007, 40073, 40049, 50000, 50999, 40001};
static const unsigned CODES_UNK[] = {10209, 0, 1, 12345, 30000, 99999, 10002, 10024, 60000, 41200};
#define NEL(a) (sizeof(a) / sizeof((a)[0]))

static unsigned pick_code(fz_rng *r)
{
    const uint32_t k = fz_below(r, 100);
    if (k < 32)
        return CODES_RECOV[fz_below(r, NEL(CODES_RECOV))];
    if (k < 52)
        return CODES_READY[fz_below(r, NEL(CODES_READY))];
    if (k < 72)
        return CODES_FATAL[fz_below(r, NEL(CODES_FATAL))];
    if (k < 92)
        return CODES_UNK[fz_below(r, NEL(CODES_UNK))];
    return fz_below(r, 100000);
}

static void put_str(dbuf *b, const char *s)
{
    dbuf_put(b, s, strlen(s));
}

/* Ce que l'imprimante peut mettre de libre dans NAME= et DISPLAY= : jamais lu. */
static void payload(fz_rng *r, dbuf *b)
{
    static const char *const BITS[] = {"CODE=40021",  "ONLINE=FALSE",       "RESULT=OK",         "\\\"", "%s%n%x",   "\xff\xfe", "\t",
                                       "@PJL ECHO x", "\r\nCODE=41102",     "\r\nRESULT=OK\r\n", "ERROR: forged", "STATE: +evil-error", "x\nCODE=40021"};
    put_str(b, "QLEAKQ");
    const unsigned k = fz_below(r, 4);
    for (unsigned i = 0; i < k; i++) {
        if (fz_chance(r, 85)) {
            put_str(b, BITS[fz_below(r, NEL(BITS))]);
        } else {
            const uint8_t c = (uint8_t)(1u + fz_below(r, 254));
            dbuf_put(b, &c, 1);
        }
    }
}

/* online : 0 absent, 1 FALSE, 2 TRUE. Les lignes dans un ordre quelconque, DISPLAY= et NAME= piégés. */
static void fr_state(fz_rng *r, dbuf *b, int info, unsigned code, int online)
{
    put_str(b, info ? "@PJL INFO STATUS\r\n" : "@PJL USTATUS DEVICE\r\n");
    const uint32_t order = fz_below(r, 3);
    char tmp[32];
    for (uint32_t part = 0; part < 4; part++) {
        const uint32_t w = (part + order) % 4u;
        if (w == 0) {
            (void)snprintf(tmp, sizeof tmp, "CODE=%u\r\n", code);
            put_str(b, tmp);
        } else if (w == 1 && online != 0) {
            put_str(b, online == 1 ? "ONLINE=FALSE\r\n" : "ONLINE=TRUE\r\n");
        } else if (w == 2 && fz_chance(r, 70)) {
            put_str(b, "DISPLAY=\"");
            payload(r, b);
            put_str(b, "\"\r\n");
        } else if (w == 3 && fz_chance(r, 35)) {
            put_str(b, "NAME=\"");
            payload(r, b);
            put_str(b, "\"\r\n");
        }
    }
    put_str(b, "\f");
}

static void fr_job(fz_rng *r, dbuf *b)
{
    static const char *const PH[] = {"START", "END", "CANCELED"};
    static const char *const RES[] = {"OK", "USER_CANCELED", "HOST_CANCELED", "RESOURCE_CANCELED", "WEIRD"};
    const uint32_t phase = fz_below(r, 100) < 20 ? 0u : fz_below(r, 100) < 70 ? 1u : 2u;
    char tmp[64];
    if (fz_chance(r, 55)) {
        put_str(b, "@PJL USTATUS JOB\r\n");
        (void)snprintf(tmp, sizeof tmp, "%s\r\n", PH[phase]);
        put_str(b, tmp);
    } else {
        (void)snprintf(tmp, sizeof tmp, "@PJL USTATUS JOB %s\r\n", PH[phase]);
        put_str(b, tmp);
    }
    if (fz_chance(r, 30)) {
        put_str(b, "NAME=\"");
        payload(r, b);
        put_str(b, "\"\r\n");
    }
    if (fz_chance(r, 50)) {
        (void)snprintf(tmp, sizeof tmp, "PAGES=%u\r\n", fz_below(r, 40));
        put_str(b, tmp);
    }
    if (phase != 0u && fz_chance(r, phase == 1u ? 80u : 50u)) {
        (void)snprintf(tmp, sizeof tmp, "RESULT=%s\r\n", RES[fz_below(r, fz_chance(r, 85) ? 4u : 5u)]);
        put_str(b, tmp);
    }
    put_str(b, "\f");
}

static void fr_echo(fz_rng *r, dbuf *b, const char *tok, int which)
{
    if (fz_chance(r, 25))
        put_str(b, "@PJL INFO PAGECOUNT\r\n427\r\n\f");
    put_str(b, "@PJL ECHO ");
    switch (which) {
    case 0:
        put_str(b, tok);
        break;
    case 1:
        put_str(b, "m12w-jeton-0002");
        break;
    case 2:
        put_str(b, tok);
        put_str(b, "x");
        break;
    default:
        put_str(b, fz_chance(r, 50) ? "a b" : "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        break;
    }
    put_str(b, "\r\n\f");
}

static const char *const DICT[] = {"@PJL USTATUS DEVICE\r\n", "@PJL USTATUS JOB\r\n", "@PJL USTATUS PAGE\r\n", "@PJL INFO STATUS\r\n",
                                   "@PJL ECHO ",  "CODE=",   "ONLINE=TRUE\r\n", "ONLINE=FALSE\r\n", "RESULT=OK\r\n", "END\r\n",
                                   "CANCELED\r\n", "START\r\n", "\r\n",          "\f",              "\"",          "41102",
                                   "40021",        "50003",   "00041",          "99999"};

/* Une trame quelconque (ou du bruit) ; `tok` est le jeton du travail. */
static void random_frame(fz_rng *r, dbuf *b, const char *tok)
{
    const uint32_t k = fz_below(r, 100);
    if (k < 38) {
        fr_state(r, b, fz_chance(r, 30), pick_code(r), (int)fz_below(r, 3));
    } else if (k < 52) {
        fr_job(r, b);
    } else if (k < 58) {
        put_str(b, "@PJL USTATUS PAGE\r\n");
        char tmp[32];
        (void)snprintf(tmp, sizeof tmp, "%u\r\n", fz_below(r, 40));
        put_str(b, tmp);
        put_str(b, "\f");
    } else if (k < 76) {
        const uint32_t w = fz_below(r, 100);
        fr_echo(r, b, tok, w < 65 ? 0 : w < 85 ? 1 : w < 93 ? 2 : 3);
    } else if (k < 84) {
        const unsigned n = fz_below(r, 60);
        for (unsigned i = 0; i < n; i++) {
            const uint8_t c = (uint8_t)fz_next(r);
            dbuf_put(b, &c, 1);
        }
    } else {
        fr_state(r, b, fz_chance(r, 30), pick_code(r), (int)fz_below(r, 3));
        if (fz_chance(r, 40))
            fr_job(r, b);
        size_t n = b->len;
        dbuf_reserve(b, 64);
        fz_mutate(r, b->p, &n, b->cap, DICT, sizeof DICT / sizeof DICT[0]);
        b->len = n;
    }
}

/* ------------------------------------------------------------------------------------------------ le plan à la main */

static void durations_default(script_t *s)
{
    for (int i = 0; i < M12W_T_COUNT; i++)
        s->dur[i] = (uint32_t)m12w_duration_default((m12w_duration_id)i);
}

/* Les parcours de la vie d'un travail, avec les durées par défaut ou réduites. */
static void hand_script(uint32_t id, dbuf *in)
{
    script_t s;
    s_begin(&s);
    switch (id) {
    case 0: /* rien du tout */
        s_plain(&s, O_FINISH);
        break;
    case 1: /* le travail réel, auto, une page : l'écho répond, le JOB END arrive */
        s_str(&s, O_SET_TOKEN, TOK);
        s_sched_str(&s, 300, ECHO_OURS);
        s_u32(&s, O_PROBE, 0);
        s_u32(&s, O_WAIT_ATTENTION, 0);
        s_u32(&s, O_EPILOGUE, 0);
        s_sched_str(&s, 400, JOB_START);
        s_sched_str(&s, 900, PAGE_1);
        s_sched_str(&s, 1500, JOB_END_OK);
        s_u32(&s, O_WAIT_JOB_END, 0);
        s_plain(&s, O_FINISH);
        break;
    case 2: /* recto-verso manuel : 41102, on attend, le Go arrive, le JOB END aussi */
        s_str(&s, O_SET_TOKEN, TOK);
        s_sched_str(&s, 100, ECHO_OURS);
        s_sched_str(&s, 150, STATE_41102);
        s_sched_str(&s, 20000, STATE_REPOS);
        s_u32(&s, O_PROBE, 0);
        s_u32(&s, O_WAIT_ATTENTION, 0);
        s_u32(&s, O_WAIT_FRONTIER, 0);
        s_u32(&s, O_EPILOGUE, 0);
        s_sched_str(&s, 700, JOB_END_OK);
        s_u32(&s, O_WAIT_JOB_END, 0);
        s_plain(&s, O_FINISH);
        break;
    case 3: /* l'imprimante est muette : INFO à 5 s, ERROR à 45 s */
        s_str(&s, O_SET_TOKEN, TOK);
        s_u32(&s, O_PROBE, 0);
        s_plain(&s, O_FINISH);
        break;
    case 4: /* une panne fatale avant l'envoi */
        s_str(&s, O_SET_TOKEN, TOK);
        s_sched_str(&s, 50, STATE_50003);
        s_sched_str(&s, 60, ECHO_OURS);
        s_u32(&s, O_PROBE, 0);
        s_u32(&s, O_WAIT_ATTENTION, 0);
        s_plain(&s, O_SAY_FATAL);
        s_plain(&s, O_FINISH);
        break;
    case 5: /* le papier ne vient jamais : 600 s */
        s_str(&s, O_SET_TOKEN, TOK);
        s_sched_str(&s, 10, ECHO_OURS);
        s_sched_str(&s, 20, STATE_41002);
        s_u32(&s, O_PROBE, 0);
        s_u32(&s, O_WAIT_ATTENTION, 0);
        s_plain(&s, O_FINISH);
        break;
    case 6: /* la même attente à une frontière : l'autre message */
        s_str(&s, O_SET_TOKEN, TOK);
        s_sched_str(&s, 10, STATE_42001);
        s_u32(&s, O_WAIT_FRONTIER, 0);
        s_plain(&s, O_FINISH);
        break;
    case 7: /* le JOB END annulé : l'utilisateur, l'ordinateur, la mémoire, et une annulation sans RESULT */
    case 8:
    case 9:
    case 10: {
        static const char *const J[] = {JOB_END_USER, JOB_END_HOST, JOB_END_RES, JOB_CANCELED};
        s_u32(&s, O_EPILOGUE, 0);
        s_sched_str(&s, 500, J[id - 7u]);
        s_u32(&s, O_WAIT_JOB_END, 0);
        s_plain(&s, O_FINISH);
        break;
    }
    case 11: /* échéance sans verdict ni état d'erreur : WARNING, 60 s */
        s_u32(&s, O_EPILOGUE, 0);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 12: /* échéance avec un état récupérable actif : ERROR, 600 s */
        s_sched_str(&s, 5, STATE_41102);
        s_u32(&s, O_EPILOGUE, 0);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 13: /* le canal se ferme sans verdict ni état : WARNING */
        s_u32(&s, O_EPILOGUE, 0);
        s_delta(&s, O_SCHED_CLOSE, 2500);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 14: /* le canal se ferme avec un état fatal : ERROR */
        s_sched_str(&s, 5, STATE_50003);
        s_u32(&s, O_EPILOGUE, 0);
        s_delta(&s, O_SCHED_CLOSE, 2500);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 15: /* arrêt demandé pendant l'attente du JOB END */
        s_u32(&s, O_EPILOGUE, 0);
        s_delta(&s, O_SCHED_STOP, 3000);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 16: /* un JOB END d'AVANT l'épilogue ne libère rien ; un END sans RESULT, ni un END d'une autre valeur */
        s_u32(&s, O_EPILOGUE, 0);
        s_bytes(&s, O_FEED, JOB_END_OK, strlen(JOB_END_OK));
        s_u32(&s, O_EPILOGUE, 0);
        s_sched_str(&s, 100, JOB_END_BARE);
        s_sched_str(&s, 200, JOB_END_WEIRD);
        s_sched_str(&s, 70000, JOB_END_OK);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 17: /* la fenêtre du régime B repart à chaque signe de vie */
        s_u32(&s, O_EPILOGUE, 0);
        for (uint64_t t = 40000; t < 600000; t += 40000)
            s_sched_str(&s, t, PAGE_1);
        s_sched_str(&s, 615000, JOB_END_OK);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 18: /* A -> B : l'intervention est faite à la minute 9, la fenêtre repart */
        s_sched_str(&s, 5, STATE_41102);
        s_u32(&s, O_EPILOGUE, 0);
        s_sched_str(&s, 540000, STATE_REPOS);
        s_sched_str(&s, 590000, JOB_END_OK);
        s_u32(&s, O_WAIT_JOB_END, 0);
        break;
    case 19: /* anti-rebond : A, B, A dans la fenêtre = aucune ligne */
        s_bytes(&s, O_FEED, STATE_41002, strlen(STATE_41002));
        s_u32(&s, O_ADV, 600);
        s_bytes(&s, O_FEED, STATE_40021, strlen(STATE_40021));
        s_u32(&s, O_ADV, 100);
        s_bytes(&s, O_FEED, STATE_41002, strlen(STATE_41002));
        s_u32(&s, O_ADV, 100);
        s_plain(&s, O_TICK);
        s_u32(&s, O_ADV, 600);
        s_plain(&s, O_TICK);
        s_plain(&s, O_FINISH);
        break;
    case 20: /* anti-rebond : un différé s'écrit dès le délai écoulé ; la fermeture le libère */
        s_bytes(&s, O_FEED, STATE_41002, strlen(STATE_41002));
        s_u32(&s, O_ADV, 100);
        s_bytes(&s, O_FEED, STATE_40021, strlen(STATE_40021));
        s_u32(&s, O_ADV, 100);
        s_bytes(&s, O_FEED, STATE_42001, strlen(STATE_42001));
        s_plain(&s, O_CLOSED);
        s_plain(&s, O_CLOSED);
        s_bytes(&s, O_FEED, STATE_READY, strlen(STATE_READY));
        s_plain(&s, O_FINISH);
        s_plain(&s, O_FINISH);
        break;
    case 21: /* sonde par trame : l'écho ne prouve rien dans la variante trame, la trame ne prouve rien dans la variante écho */
        s_str(&s, O_SET_TOKEN, TOK);
        s_sched_str(&s, 100, STATE_READY);
        s_sched_str(&s, 200, ECHO_OTHER);
        s_sched_str(&s, 300, ECHO_OURS);
        s_u32(&s, O_PROBE, 0);
        break;
    case 22: /* sonde : pompe NULL (aucun canal), arrêt demandé, canal fermé avec ou sans réponse */
        s_str(&s, O_SET_TOKEN, TOK);
        s_u32(&s, O_PROBE, 1);
        s_u32(&s, O_PROBE, 2);
        s_u32(&s, O_WAIT_ATTENTION, 1);
        s_u32(&s, O_WAIT_FRONTIER, 1);
        s_u32(&s, O_WAIT_JOB_END, 3);
        break;
    case 23:
        s_str(&s, O_SET_TOKEN, TOK);
        s_delta(&s, O_SCHED_STOP, 7000);
        s_u32(&s, O_PROBE, 0);
        break;
    case 24:
        s_str(&s, O_SET_TOKEN, TOK);
        s_delta(&s, O_SCHED_CLOSE, 8000);
        s_u32(&s, O_PROBE, 0);
        s_u32(&s, O_PROBE, 0);
        break;
    case 25: /* l'avertissement « ne répond pas encore » s'efface à la réponse */
        s_str(&s, O_SET_TOKEN, TOK);
        s_sched_str(&s, 6000, ECHO_OURS);
        s_sched_str(&s, 6100, STATE_READY);
        s_u32(&s, O_PROBE, 0);
        s_plain(&s, O_FINISH);
        break;
    case 26: /* les messages d'écriture bornée, aux frontières de formatage */
    case 27: {
        static const int L[] = {0, 1, 999, 1000, 1999, 119999, 120000, 600000, 3600000, 2147483647, -1, (int)-2147483647 - 1};
        for (size_t i = 0; i < NEL(L); i++) {
            s_kind(&s, O_SAY_WRITE_TIMEOUT);
            dbuf_u32(&s.ops, (uint32_t)L[i]);
            dbuf_u32(&s.ops, id == 26u ? 0u : 1u);
        }
        break;
    }
    case 28: /* les raisons posées : valides, invalides, doublons, retraits d'une raison jamais posée */
        s_str(&s, O_POSE, "media-needed");
        s_str(&s, O_POSE, "media-needed");
        s_str(&s, O_POSE, "Bad");
        s_str(&s, O_POSE, "");
        s_str(&s, O_POSE, "-lead");
        s_str(&s, O_POSE, "a_b");
        s_str(&s, O_POSE, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"); /* 47 */
        s_str(&s, O_POSE, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"); /* 48 */
        s_str(&s, O_RETRACT, "never-posed");
        s_str(&s, O_RETRACT, "media-needed");
        s_str(&s, O_RETRACT, "media-needed");
        s_plain(&s, O_FINISH);
        break;
    case 29: /* le tableau des huit raisons, la neuvième refusée */
        for (char ch = 'a'; ch <= 'j'; ch++) {
            char r[8] = {'r', ch, 0};
            s_str(&s, O_POSE, r);
        }
        s_bytes(&s, O_FEED, STATE_41002, strlen(STATE_41002));
        s_plain(&s, O_FINISH);
        break;
    default: { /* jetons : bons et mauvais, avant et après des réponses */
        const uint32_t k = id - 30u;
        if (k < NEL(GOOD_TOKENS)) {
            s_str(&s, O_SET_TOKEN, GOOD_TOKENS[k]);
            s_sched_str(&s, 10, ECHO_OURS);
            s_u32(&s, O_PROBE, 0);
        } else {
            s_str(&s, O_SET_TOKEN, BAD_TOKENS[(k - NEL(GOOD_TOKENS)) % NEL(BAD_TOKENS)]);
            s_sched_str(&s, 10, ECHO_OURS);
            s_plain(&s, O_OBSERVE);
        }
        break;
    }
    }
    s_emit(&s, in);
}

#define N_HAND (30u + NEL(GOOD_TOKENS) + NEL(BAD_TOKENS))

/* ------------------------------------------------------------------------------------------------ le tirage */

/* Un délai pour une arrivée, par rapport à un horizon d'attente : 0, dans la fenêtre d'anti-rebond, sur l'horizon à un ms près, autour. */
static uint64_t pick_delta(fz_rng *r, uint32_t horizon, uint32_t deb)
{
    const uint32_t k = fz_below(r, 100);
    if (k < 18)
        return 0;
    if (k < 33)
        return fz_below(r, deb + 1u);
    if (k < 43)
        return (uint64_t)(deb > 1u ? deb - 1u : 0u) + fz_below(r, 3);
    if (k < 68)
        return fz_below(r, horizon + 1u);
    if (k < 78)
        return (uint64_t)(horizon > 1u ? horizon - 1u : 0u) + fz_below(r, 3);
    if (k < 88)
        return (uint64_t)horizon + fz_below(r, 300);
    return fz_below(r, horizon * 2u + 1u);
}

static void sched_frames(fz_rng *r, script_t *s, uint32_t horizon, unsigned maxn, const char *tok)
{
    const unsigned n = fz_below(r, maxn + 1u);
    for (unsigned i = 0; i < n; i++) {
        dbuf f = {0};
        random_frame(r, &f, tok);
        if (f.len == 0)
            put_str(&f, "\f");
        /* une trame entière, ou en deux morceaux à des dates voisines */
        const uint64_t at = pick_delta(r, horizon, s->dur[M12W_T_DEBOUNCE_MS]);
        if (f.len > 3u && fz_chance(r, 18)) {
            const size_t cut = 1u + fz_below(r, (uint32_t)f.len - 1u);
            s_sched(s, at, f.p, cut);
            s_sched(s, at + fz_below(r, 60), f.p + cut, f.len - cut);
        } else {
            s_sched(s, at, f.p, f.len);
        }
        free(f.p);
    }
}

static uint32_t between(fz_rng *r, uint32_t lo, uint32_t hi)
{
    return lo + fz_below(r, hi - lo + 1u);
}

static void pick_durations(fz_rng *r, script_t *s)
{
    const uint32_t k = fz_below(r, 100);
    if (k < 45) { /* petites : les échéances tombent vite */
        s->dur[M12W_T_PROBE_SOFT_MS] = between(r, 50, 400);
        s->dur[M12W_T_PROBE_MS] = between(r, 100, 2000);
        s->dur[M12W_T_ATTENTION_PRE_MS] = between(r, 100, 3000);
        s->dur[M12W_T_ATTENTION_MID_MS] = between(r, 100, 4000);
        s->dur[M12W_T_CLOSE_MS] = between(r, 50, 500);
        s->dur[M12W_T_JOBEND_MS] = between(r, 50, 2000);
        s->dur[M12W_T_DEBOUNCE_MS] = fz_chance(r, 8) ? 0u : between(r, 50, 400);
    } else if (k < 75) {
        s->dur[M12W_T_PROBE_SOFT_MS] = between(r, 1000, 6000);
        s->dur[M12W_T_PROBE_MS] = between(r, 6000, 60000);
        s->dur[M12W_T_ATTENTION_PRE_MS] = between(r, 5000, 120000);
        s->dur[M12W_T_ATTENTION_MID_MS] = between(r, 5000, 120000);
        s->dur[M12W_T_CLOSE_MS] = between(r, 1000, 20000);
        s->dur[M12W_T_JOBEND_MS] = between(r, 2000, 60000);
        s->dur[M12W_T_DEBOUNCE_MS] = between(r, 100, 1000);
    } else if (k < 88) {
        durations_default(s);
    } else if (k < 95) { /* soft au-dessus de hard, jobend au-dessus de mid : les ordres que personne ne prévoit */
        s->dur[M12W_T_PROBE_SOFT_MS] = between(r, 500, 3000);
        s->dur[M12W_T_PROBE_MS] = between(r, 50, 3000);
        s->dur[M12W_T_ATTENTION_PRE_MS] = between(r, 50, 5000);
        s->dur[M12W_T_ATTENTION_MID_MS] = between(r, 50, 3000);
        s->dur[M12W_T_CLOSE_MS] = between(r, 50, 3000);
        s->dur[M12W_T_JOBEND_MS] = between(r, 50, 8000);
        s->dur[M12W_T_DEBOUNCE_MS] = between(r, 0, 800);
    } else { /* toutes les valeurs, de 0 à une heure */
        for (int i = 0; i < M12W_T_COUNT; i++)
            s->dur[i] = fz_below(r, 3600001u);
        if (s->dur[M12W_T_PROBE_MS] > 200000u)
            s->dur[M12W_T_PROBE_MS] = between(r, 0, 200000);
        if (s->dur[M12W_T_ATTENTION_MID_MS] > 200000u)
            s->dur[M12W_T_ATTENTION_MID_MS] = between(r, 0, 200000);
        if (s->dur[M12W_T_ATTENTION_PRE_MS] > 200000u)
            s->dur[M12W_T_ATTENTION_PRE_MS] = between(r, 0, 200000);
    }
}

static void maybe_jitter(fz_rng *r, script_t *s)
{
    if (!fz_chance(r, 45))
        return;
    const uint32_t n = 1u + fz_below(r, 8);
    s_kind(s, O_JITTER);
    dbuf_u32(&s->ops, n);
    for (uint32_t i = 0; i < n; i++)
        dbuf_u32(&s->ops, (uint32_t)fz_next(r));
}

static uint32_t pick_mode(fz_rng *r, int pump_ok)
{
    uint32_t m = 0;
    if (pump_ok && fz_chance(r, 4))
        m |= 1u;
    if (fz_chance(r, 8))
        m |= 2u;
    return m;
}

static void maybe_stop_close(fz_rng *r, script_t *s, uint32_t horizon)
{
    if (fz_chance(r, 10))
        s_delta(s, O_SCHED_STOP, pick_delta(r, horizon, s->dur[M12W_T_DEBOUNCE_MS]));
    else if (fz_chance(r, 4))
        s_u32(s, O_STOP_AFTER, fz_below(r, 12));
    if (fz_chance(r, 12))
        s_delta(s, O_SCHED_CLOSE, pick_delta(r, horizon, s->dur[M12W_T_DEBOUNCE_MS]));
}

static void set_token_op(fz_rng *r, script_t *s, const char **tok)
{
    *tok = TOK;
    if (fz_chance(r, 84)) {
        *tok = fz_chance(r, 70) ? TOK : GOOD_TOKENS[fz_below(r, NEL(GOOD_TOKENS))];
        s_str(s, O_SET_TOKEN, *tok);
    } else if (fz_chance(r, 50)) {
        s_str(s, O_SET_TOKEN, BAD_TOKENS[fz_below(r, NEL(BAD_TOKENS))]);
        if (fz_chance(r, 50))
            s_str(s, O_SET_TOKEN, TOK);
    }
}

static const char *const REASONS[] = {"media-needed", "media-empty", "cover-open", "toner-empty", "media-jam", "other", "x", "a-b-c",
                                      "connecting-to-device", "Upper", "", "-x", "a b", "a1", "r-a", "r-b", "r-c", "r-d", "r-e", "r-f"};

/* L'ordre légal du cycle de vie, avec des trous. */
static void gen_lifecycle(fz_rng *r, script_t *s)
{
    const char *tok;
    set_token_op(r, s, &tok);
    maybe_jitter(r, s);
    if (fz_chance(r, 25)) {
        dbuf f = {0};
        random_frame(r, &f, tok);
        s_bytes(s, O_FEED, f.p, f.len);
        free(f.p);
    }
    if (fz_chance(r, 82)) {
        const uint32_t h = s->dur[M12W_T_PROBE_MS];
        if (fz_chance(r, 80)) {
            dbuf f = {0};
            fr_echo(r, &f, tok, 0);
            s_sched(s, pick_delta(r, h, s->dur[M12W_T_DEBOUNCE_MS]), f.p, f.len);
            free(f.p);
        }
        sched_frames(r, s, h, 4, tok);
        maybe_stop_close(r, s, h);
        s_u32(s, O_PROBE, pick_mode(r, 1));
    }
    if (fz_chance(r, 80)) {
        sched_frames(r, s, s->dur[M12W_T_ATTENTION_PRE_MS], 4, tok);
        maybe_stop_close(r, s, s->dur[M12W_T_ATTENTION_PRE_MS]);
        s_u32(s, O_WAIT_ATTENTION, pick_mode(r, 1));
    }
    const unsigned fronts = fz_below(r, 4);
    for (unsigned i = 0; i < fronts; i++) {
        if (fz_chance(r, 30))
            s_u32(s, O_ADV, fz_below(r, 2000));
        sched_frames(r, s, s->dur[M12W_T_ATTENTION_MID_MS], 4, tok);
        maybe_stop_close(r, s, s->dur[M12W_T_ATTENTION_MID_MS]);
        s_u32(s, O_WAIT_FRONTIER, pick_mode(r, 1));
        if (fz_chance(r, 15))
            s_str(s, O_POSE, REASONS[fz_below(r, NEL(REASONS))]);
    }
    if (fz_chance(r, 15))
        s_bytes(s, O_FEED, JOB_END_OK, strlen(JOB_END_OK)); /* un JOB END d'un travail précédent, lu avant la marque */
    if (fz_chance(r, 88)) {
        if (fz_chance(r, 40))
            sched_frames(r, s, 100, 2, tok);
        s_u32(s, O_EPILOGUE, pick_mode(r, 1) & 1u);
    }
    if (fz_chance(r, 90)) {
        const uint32_t h = fz_chance(r, 50) ? s->dur[M12W_T_JOBEND_MS] : s->dur[M12W_T_ATTENTION_MID_MS];
        const unsigned n = fz_below(r, 5);
        for (unsigned i = 0; i < n; i++) {
            dbuf f = {0};
            const uint32_t k = fz_below(r, 100);
            if (k < 25)
                put_str(&f, JOB_END_OK);
            else if (k < 40)
                random_frame(r, &f, tok);
            else if (k < 60)
                put_str(&f, PAGE_1);
            else if (k < 70)
                put_str(&f, fz_chance(r, 50) ? JOB_END_USER : JOB_CANCELED_BODY);
            else if (k < 80)
                put_str(&f, JOB_END_BARE);
            else
                fr_job(r, &f);
            s_sched(s, pick_delta(r, h, s->dur[M12W_T_DEBOUNCE_MS]), f.p, f.len);
            free(f.p);
        }
        maybe_stop_close(r, s, h);
        s_u32(s, O_WAIT_JOB_END, pick_mode(r, 1));
    }
    if (fz_chance(r, 15))
        s_plain(s, O_SAY_FATAL);
    if (fz_chance(r, 12)) {
        s_kind(s, O_SAY_WRITE_TIMEOUT);
        dbuf_u32(&s->ops, fz_below(r, 700000));
        dbuf_u32(&s->ops, fz_below(r, 2));
    }
    if (fz_chance(r, 80))
        s_plain(s, O_FINISH);
    if (fz_chance(r, 8))
        s_plain(s, O_FINISH);
}

/* N'importe quels appels dans n'importe quel ordre. */
static void gen_soup(fz_rng *r, script_t *s)
{
    const char *tok = TOK;
    if (fz_chance(r, 60))
        set_token_op(r, s, &tok);
    maybe_jitter(r, s);
    const unsigned n = 1u + fz_below(r, 24);
    for (unsigned i = 0; i < n; i++) {
        if (fz_chance(r, 35))
            sched_frames(r, s, between(r, 1, s->dur[M12W_T_ATTENTION_MID_MS] + 1u), 3, tok);
        if (fz_chance(r, 5))
            maybe_stop_close(r, s, between(r, 1, s->dur[M12W_T_ATTENTION_MID_MS] + 1u));
        switch (fz_below(r, 20)) {
        case 0:
        case 1: {
            dbuf f = {0};
            random_frame(r, &f, tok);
            s_bytes(s, O_FEED, f.p, f.len);
            free(f.p);
            break;
        }
        case 2:
            s_plain(s, O_TICK);
            break;
        case 3:
            s_plain(s, O_CLOSED);
            break;
        case 4:
        case 5:
            s_str(s, O_POSE, REASONS[fz_below(r, NEL(REASONS))]);
            break;
        case 6:
            s_str(s, O_RETRACT, REASONS[fz_below(r, NEL(REASONS))]);
            break;
        case 7:
            s_plain(s, O_FINISH);
            break;
        case 8:
            s_str(s, O_SET_TOKEN, fz_chance(r, 70) ? GOOD_TOKENS[fz_below(r, NEL(GOOD_TOKENS))] : BAD_TOKENS[fz_below(r, NEL(BAD_TOKENS))]);
            break;
        case 9:
            s_u32(s, O_PROBE, pick_mode(r, 1));
            break;
        case 10:
            s_u32(s, O_WAIT_ATTENTION, pick_mode(r, 1));
            break;
        case 11:
            s_u32(s, O_WAIT_FRONTIER, pick_mode(r, 1));
            break;
        case 12:
            s_u32(s, O_EPILOGUE, pick_mode(r, 1) & 1u);
            break;
        case 13:
            s_u32(s, O_WAIT_JOB_END, pick_mode(r, 1));
            break;
        case 14:
            s_plain(s, O_SAY_FATAL);
            break;
        case 15:
            s_kind(s, O_SAY_WRITE_TIMEOUT);
            dbuf_u32(&s->ops, fz_below(r, 4) == 0 ? fz_interesting(r) : fz_below(r, 700000));
            dbuf_u32(&s->ops, fz_below(r, 2));
            break;
        case 16:
            s_u32(s, O_ADV, fz_chance(r, 50) ? fz_below(r, 1200) : fz_below(r, 90000));
            break;
        case 17:
            s_plain(s, O_OBSERVE);
            break;
        default:
            s_bytes(s, O_FEED, "", 0);
            break;
        }
    }
}

/* Le plafond de lignes : de longues suites de changements d'état, puis des appels qui écrivent au bord du plafond. */
static void gen_chatter(fz_rng *r, script_t *s)
{
    s->dur[M12W_T_DEBOUNCE_MS] = between(r, 50, 120);
    s->dur[M12W_T_ATTENTION_MID_MS] = 120000;
    s->dur[M12W_T_ATTENTION_PRE_MS] = 120000;
    s->dur[M12W_T_JOBEND_MS] = 60000;
    s->dur[M12W_T_PROBE_MS] = between(r, 5000, 60000);
    s->dur[M12W_T_PROBE_SOFT_MS] = between(r, 100, 5000);
    maybe_jitter(r, s);
    const unsigned changes = fz_chance(r, 70) ? between(r, 55, 80) : between(r, 2, 120);
    static const char *const FR[] = {STATE_41002, STATE_40021, STATE_42001, STATE_41102};
    uint64_t at = 10;
    unsigned prev = 99;
    for (unsigned i = 0; i < changes; i++) {
        unsigned w = fz_below(r, NEL(FR));
        if (w == prev)
            w = (w + 1u) % (unsigned)NEL(FR);
        prev = w;
        at += s->dur[M12W_T_DEBOUNCE_MS] + 1u + fz_below(r, 60);
        if (fz_chance(r, 6))
            s_sched_str(s, at, STATE_READY);
        else
            s_sched_str(s, at, FR[w]);
    }
    if (fz_chance(r, 50)) {
        s_str(s, O_SET_TOKEN, TOK);
        s_u32(s, O_PROBE, 0);
    }
    s_u32(s, fz_chance(r, 50) ? O_WAIT_FRONTIER : O_WAIT_ATTENTION, 0);
    const unsigned extra = fz_below(r, 6);
    for (unsigned i = 0; i < extra; i++) {
        switch (fz_below(r, 8)) {
        case 0:
            s_str(s, O_POSE, REASONS[fz_below(r, 6)]);
            break;
        case 1:
            s_str(s, O_RETRACT, REASONS[fz_below(r, 6)]);
            break;
        case 2:
            s_u32(s, O_PROBE, 0);
            break;
        case 3:
            s_u32(s, O_WAIT_JOB_END, 0);
            break;
        case 4:
            s_bytes(s, O_FEED, FR[fz_below(r, NEL(FR))], strlen(FR[0]));
            break;
        case 5:
            s_plain(s, O_TICK);
            break;
        case 6:
            s_u32(s, O_ADV, 700);
            break;
        default:
            s_plain(s, O_OBSERVE);
            break;
        }
    }
    s_plain(s, O_FINISH);
}

/* Le tableau des huit raisons posées. */
static void gen_reasons(fz_rng *r, script_t *s)
{
    const unsigned n = 4u + fz_below(r, 14);
    for (unsigned i = 0; i < n; i++) {
        const uint32_t k = fz_below(r, 100);
        if (k < 55)
            s_str(s, O_POSE, REASONS[fz_below(r, NEL(REASONS))]);
        else if (k < 70)
            s_str(s, O_RETRACT, REASONS[fz_below(r, NEL(REASONS))]);
        else if (k < 90) {
            dbuf f = {0};
            fr_state(r, &f, fz_chance(r, 30), pick_code(r), (int)fz_below(r, 3));
            s_bytes(s, O_FEED, f.p, f.len);
            free(f.p);
            s_u32(s, O_ADV, between(r, 0, 800));
        } else {
            s_plain(s, O_TICK);
        }
    }
    s_plain(s, O_FINISH);
}

/* Le canal se ferme à tout moment : dans la fenêtre d'anti-rebond, avec deux trames lues d'un bloc, pendant chaque attente. */
static void gen_closed(fz_rng *r, script_t *s)
{
    const char *tok;
    set_token_op(r, s, &tok);
    maybe_jitter(r, s);
    const uint32_t deb = s->dur[M12W_T_DEBOUNCE_MS];
    const unsigned n = 1u + fz_below(r, 5);
    uint64_t at = 5;
    for (unsigned i = 0; i < n; i++) {
        dbuf f = {0};
        fr_state(r, &f, fz_chance(r, 30), pick_code(r), (int)fz_below(r, 3));
        if (fz_chance(r, 40)) { /* deux trames d'un même bloc */
            fr_state(r, &f, fz_chance(r, 30), pick_code(r), (int)fz_below(r, 3));
        }
        s_sched(s, at, f.p, f.len);
        free(f.p);
        at += fz_chance(r, 60) ? fz_below(r, deb + 1u) : (uint64_t)deb + fz_below(r, 400);
    }
    s_delta(s, O_SCHED_CLOSE, at + fz_below(r, 300));
    static const uint32_t WAITS[] = {O_PROBE, O_WAIT_ATTENTION, O_WAIT_FRONTIER, O_WAIT_JOB_END};
    const unsigned k = 1u + fz_below(r, 3);
    for (unsigned i = 0; i < k; i++) {
        const uint32_t kind = WAITS[fz_below(r, NEL(WAITS))];
        if (kind == O_WAIT_JOB_END && fz_chance(r, 70))
            s_u32(s, O_EPILOGUE, 0);
        s_u32(s, kind, pick_mode(r, 1));
    }
    if (fz_chance(r, 30))
        s_plain(s, O_CLOSED);
    s_plain(s, O_FINISH);
}

/* Le JOB END sous un flux de signes de vie, dans les deux régimes. */
static void gen_jobend(fz_rng *r, script_t *s)
{
    const char *tok = TOK;
    maybe_jitter(r, s);
    s->dur[M12W_T_JOBEND_MS] = between(r, 200, 5000);
    s->dur[M12W_T_ATTENTION_MID_MS] = between(r, 2000, 20000);
    if (fz_chance(r, 40)) {
        s_bytes(s, O_FEED, STATE_41002, strlen(STATE_41002));
        s_u32(s, O_ADV, 600);
        s_plain(s, O_TICK);
    }
    s_u32(s, O_EPILOGUE, 0);
    const uint32_t w = s->dur[M12W_T_JOBEND_MS];
    uint64_t at = 0;
    const unsigned n = fz_below(r, 12);
    for (unsigned i = 0; i < n; i++) {
        at += fz_chance(r, 60) ? (uint64_t)w * 7u / 10u + fz_below(r, w / 4u + 1u) : fz_below(r, w + 1u);
        const uint32_t k = fz_below(r, 100);
        if (k < 55)
            s_sched_str(s, at, PAGE_1);
        else if (k < 75)
            s_sched_str(s, at, JOB_START);
        else if (k < 85)
            s_sched_str(s, at, fz_chance(r, 50) ? STATE_READY : STATE_41002);
        else
            s_sched_str(s, at, JOB_END_BARE);
    }
    if (fz_chance(r, 70)) {
        static const char *const V[] = {JOB_END_OK, JOB_END_USER, JOB_END_HOST, JOB_END_RES, JOB_CANCELED, JOB_CANCELED_BODY, JOB_END_WEIRD};
        s_sched_str(s, at + fz_below(r, w + 1u), V[fz_below(r, NEL(V))]);
    }
    maybe_stop_close(r, s, s->dur[M12W_T_ATTENTION_MID_MS]);
    s_u32(s, O_WAIT_JOB_END, pick_mode(r, 1));
    (void)tok;
    if (fz_chance(r, 50))
        s_plain(s, O_FINISH);
}

/* Des appels directs (sans pompe) : l'anti-rebond au ms près. */
static void gen_direct(fz_rng *r, script_t *s)
{
    const uint32_t deb = s->dur[M12W_T_DEBOUNCE_MS];
    const unsigned n = 2u + fz_below(r, 14);
    for (unsigned i = 0; i < n; i++) {
        dbuf f = {0};
        fr_state(r, &f, fz_chance(r, 30), pick_code(r), (int)fz_below(r, 3));
        if (fz_chance(r, 20))
            random_frame(r, &f, TOK);
        s_bytes(s, O_FEED, f.p, f.len);
        free(f.p);
        const uint32_t k = fz_below(r, 100);
        if (k < 40)
            s_u32(s, O_ADV, deb > 1u ? deb - 1u : 0u);
        else if (k < 60)
            s_u32(s, O_ADV, deb);
        else if (k < 75)
            s_u32(s, O_ADV, fz_below(r, deb + 2u));
        else if (k < 85)
            s_u32(s, O_ADV, deb + 1u);
        if (fz_chance(r, 50))
            s_plain(s, O_TICK);
        if (fz_chance(r, 8))
            s_plain(s, O_CLOSED);
    }
    if (fz_chance(r, 70))
        s_plain(s, O_FINISH);
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    if (idx < N_HAND) {
        hand_script((uint32_t)idx, in);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    script_t s;
    s_begin(&s);
    s.lang = fz_below(&r, 2);
    static const uint64_t NOW0[] = {0, 1, 1000, 123456789, (uint64_t)1 << 40};
    s.now0 = NOW0[fz_below(&r, NEL(NOW0))];
    pick_durations(&r, &s);
    const uint32_t k = fz_below(&r, 100);
    if (k < 30)
        gen_lifecycle(&r, &s);
    else if (k < 50)
        gen_soup(&r, &s);
    else if (k < 62)
        gen_chatter(&r, &s);
    else if (k < 70)
        gen_reasons(&r, &s);
    else if (k < 80)
        gen_closed(&r, &s);
    else if (k < 92)
        gen_jobend(&r, &s);
    else
        gen_direct(&r, &s);
    s_emit(&s, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {M12W_DIFF_NOM, oracle, cas};
    return diff_main(argc, argv, &m);
}
