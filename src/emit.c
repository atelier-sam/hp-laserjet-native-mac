#include "emit.h"

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "pjl.h"
#include "ustatus.h"
#include "zjs.h"

/* Octets par write(). poll() annonce « écrivable » dès qu'il reste la place d'un PIPE_BUF dans le tuyau, pas davantage : un
 * write() plus gros sur un tuyau presque plein BLOQUE dans le noyau jusqu'à avoir tout écrit, et pendant ce temps le canal
 * retour n'est plus surveillé, ni l'échéance, ni SIGTERM. PIPE_BUF vaut 512 sous macOS (mesuré : poll() rend POLLOUT avec 600
 * octets libres) et 4096 sous Linux ; l'ancienne valeur fixe de 4096 n'était juste que sous Linux. Pile le cas qui compte :
 * l'imprimante n'avale plus (papier, porte), le tuyau se remplit, et c'est alors que ses états doivent être lus. */
#define WRITE_CHUNK ((size_t)PIPE_BUF)
#define POLL_TIMEOUT_MS 1000  /* au bout de ce délai sans progrès, un SIGTERM reçu interrompt l'écriture */
#define ABORT_POLL_MS 100     /* tant qu'un abandon sur panne est branché : une panne déjà connue coupe une écriture qui vient de se
                               * bloquer en ce délai au plus, sans attendre le tour de POLL_TIMEOUT_MS */
#define STOP_GRACE_MS 2000    /* après SIGTERM, une écriture DÉJÀ commencée continue tant que le backend avale, et renonce
                               * après ce délai sans un octet de plus (voir write_all) */
#define PREAMBLE_MAX 16384u   /* préambule PJL + signature + START_DOC */

static volatile sig_atomic_t g_stop;

static void on_sigterm(int sig)
{
    (void)sig;
    g_stop = 1;
}

void m12w_emit_install_signals(void)
{
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sigemptyset(&sa.sa_mask);
    sa.sa_handler = SIG_IGN; /* un backend mort : write() rend EPIPE, on sort proprement au lieu de mourir */
    (void)sigaction(SIGPIPE, &sa, NULL);
    sa.sa_handler = on_sigterm; /* sans SA_RESTART : poll() et write() rendent la main */
    (void)sigaction(SIGTERM, &sa, NULL);
}

int m12w_emit_stop_requested(void)
{
    return g_stop != 0;
}

void m12w_emit_init(m12w_emit *e, int out_fd, int back_fd)
{
    e->out_fd = out_fd;
    e->back_fd = back_fd;
    e->started = 0;
    e->torn = 0;
    e->sink = NULL;
    e->sink_ctx = NULL;
    e->on_closed = NULL;
    e->on_closed_ctx = NULL;
    e->gate = NULL;
    e->gate_ctx = NULL;
    e->gate_token = NULL;
    e->gate_refused = 0;
    e->stall_ms = 0;
    e->close_ms = 0;
    e->abort_fn = NULL;
    e->abort_ctx = NULL;
    e->aborted = 0;
    e->limit_hit_ms = 0;
}

void m12w_emit_set_stall_ms(m12w_emit *e, int ms)
{
    e->stall_ms = ms > 0 ? ms : 0;
}

void m12w_emit_set_close_ms(m12w_emit *e, int ms)
{
    e->close_ms = ms > 0 ? ms : 0;
}

void m12w_emit_set_abort(m12w_emit *e, m12w_abort_fn fn, void *ctx)
{
    e->abort_fn = fn;
    e->abort_ctx = ctx;
}

void m12w_emit_set_gate(m12w_emit *e, const char *echo_token, m12w_gate_fn fn, void *ctx)
{
    e->gate = fn;
    e->gate_ctx = ctx;
    e->gate_token = echo_token;
}

int m12w_emit_uri_probes(const char *device_uri)
{
    return device_uri != NULL && (strncmp(device_uri, "usb:", 4) == 0 || strncmp(device_uri, "socket:", 7) == 0);
}

void m12w_emit_set_back_sink(m12w_emit *e, m12w_back_sink_fn fn, void *ctx)
{
    e->sink = fn;
    e->sink_ctx = ctx;
}

void m12w_emit_set_back_closed(m12w_emit *e, m12w_back_closed_fn fn, void *ctx)
{
    e->on_closed = fn;
    e->on_closed_ctx = ctx;
}

long long m12w_now_ms(void)
{
    struct timespec ts;
    (void)clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000 + (long long)(ts.tv_nsec / 1000000);
}

/* Le puits est prévenu que le temps passe sans qu'un octet soit venu (voir m12w_back_sink_fn). */
static void idle_tick(const m12w_emit *e)
{
    if (e->sink != NULL)
        e->sink(NULL, 0, e->sink_ctx);
}

/* Le canal retour est perdu : le descripteur est lâché (plus jamais interrogé : sans quoi poll() reviendrait aussitôt en boucle) et le
 * puits est prévenu, UNE fois (voir m12w_back_closed_fn). Le SEUL endroit où `back_fd` retombe à -1, pour qu'aucune fermeture ne se
 * perde : le changement d'état que l'anti-rebond retenait n'a plus d'autre occasion de s'écrire. */
static void channel_lost(m12w_emit *e)
{
    if (e->back_fd < 0)
        return;
    e->back_fd = -1;
    if (e->on_closed != NULL)
        e->on_closed(e->on_closed_ctx);
}

/* Vide ce que le backend a écrit sur le canal retour (états USTATUS de l'imprimante) vers le puits. Appelé quand poll() a
 * annoncé quelque chose : le read() ne bloque donc pas. Une lecture par appel, de quoi suivre le débit du backend sans
 * jamais en retenir plus d'un tampon. Fin de fichier, erreur ou descripteur invalide : on cesse de le regarder, sans quoi
 * poll() reviendrait aussitôt en boucle. Rend le nombre d'octets lus. */
static size_t read_back(m12w_emit *e, short revents)
{
    if (revents & POLLNVAL) {
        channel_lost(e);
        return 0;
    }
    if (revents & POLLIN) {
        uint8_t scratch[4096];
        const ssize_t n = read(e->back_fd, scratch, sizeof scratch);
        if (n == 0 || (n < 0 && errno != EINTR && errno != EAGAIN)) {
            channel_lost(e);
            return 0;
        }
        if (n > 0) {
            if (e->sink != NULL)
                e->sink(scratch, (size_t)n, e->sink_ctx);
            return (size_t)n;
        }
    } else if (revents & (POLLHUP | POLLERR)) {
        channel_lost(e);
    }
    return 0;
}

/* Le canal est-il VIVANT, maintenant ? Décidé AVANT d'écrire un octet d'écho : un `3</dev/null` (le jeu d'or, un backend sans
 * retour) doit donner le flux de HP à l'octet près, et un canal mort ne répondra jamais à l'écho (sinon : 45 s d'attente puis
 * un travail refusé pour une imprimante qui va très bien). poll() à 0 ms ne bloque pas. POLLNVAL couvre le descripteur fermé
 * ou invalide (macOS le rend aussi pour /dev/null) ; POLLHUP, l'autre bout fermé ; si des octets attendent, une lecture
 * tranche : > 0 = canal vivant (octets périmés d'une session précédente, donnés au puits comme d'habitude), 0 = fin de fichier
 * (Linux rend POLLIN pour /dev/null, puis read() == 0). Un descripteur fermé ou ouvert en écriture seule est mort d'emblée
 * (fcntl, avant tout poll). */
int m12w_emit_channel_alive(m12w_emit *e)
{
    if (e == NULL || e->back_fd < 0)
        return 0;
    /* Un descripteur fermé, ou ouvert en écriture seule : aucune réponse ne peut venir par là (poll() sur le bout d'écriture d'un
     * tuyau ne signale RIEN sous macOS, il passerait pour vivant). */
    const int fl = fcntl(e->back_fd, F_GETFL);
    if (fl < 0 || (fl & O_ACCMODE) == O_WRONLY) {
        channel_lost(e);
        return 0;
    }
    struct pollfd fd;
    fd.fd = e->back_fd;
    fd.events = POLLIN;
    fd.revents = 0;
    int r;
    do {
        r = poll(&fd, 1, 0);
    } while (r < 0 && errno == EINTR);
    if (r < 0 || (fd.revents & (POLLNVAL | POLLERR))) {
        channel_lost(e);
        return 0;
    }
    if (fd.revents & POLLIN) {
        (void)read_back(e, fd.revents);
        if (e->back_fd < 0)
            return 0;
    }
    if (fd.revents & POLLHUP)
        return 0;
    return 1;
}

int m12w_emit_pump(m12w_emit *e, int timeout_ms)
{
    if (e == NULL || e->back_fd < 0)
        return -1;
    struct pollfd fd;
    fd.fd = e->back_fd;
    fd.events = POLLIN;
    fd.revents = 0;
    const int r = poll(&fd, 1, timeout_ms < 0 ? 0 : timeout_ms);
    if (r < 0) {
        if (errno == EINTR)
            return 0;
        channel_lost(e);
        return -1;
    }
    if (r == 0) {
        idle_tick(e);
        return 0;
    }
    const size_t got = read_back(e, fd.revents);
    if (got > 0)
        return 1;
    return e->back_fd < 0 ? -1 : 0;
}

/* Une itération de write_all n'a pu rien écrire (la sortie n'accepte rien, ou rien ne s'est passé avant le délai de poll) : la
 * panne fatale de l'imprimante coupe l'écriture tout de suite (F7), sinon on regarde si une borne a expiré. Rend 1 et pose
 * `*err` si l'écriture doit s'arrêter. Les bornes ne se jugent qu'ICI, jamais quand la sortie avance : un backend qui avale
 * (même lentement) n'est pas en panne. `total_ms` d'abord : c'est la plus courte (l'épilogue), son message est le bon. */
static int blocked_stop(m12w_emit *e, int stall_ms, int total_ms, long long start, long long last_progress, m12w_err *err)
{
    if (e->abort_fn != NULL && e->abort_fn(e->abort_ctx)) {
        e->aborted = 1;
        *err = M12W_E_IO;
        return 1;
    }
    const long long now = m12w_now_ms();
    if (total_ms > 0 && now - start >= total_ms) {
        e->limit_hit_ms = total_ms;
        *err = M12W_E_TIMEOUT;
        return 1;
    }
    if (stall_ms > 0 && now - last_progress >= stall_ms) {
        e->limit_hit_ms = stall_ms;
        *err = M12W_E_TIMEOUT;
        return 1;
    }
    return 0;
}

/* Le temps qu'il reste avant `limit_ms` à partir de `since`, en ms, jamais moins de 1 (poll(…, 0) tournerait à vide) ni plus que
 * POLL_TIMEOUT_MS. */
static int until_ms(long long now, long long since, int limit_ms)
{
    const long long left = limit_ms - (now - since);
    return left < 1 ? 1 : (left > POLL_TIMEOUT_MS ? POLL_TIMEOUT_MS : (int)left);
}

/* Écrit p[0..*left) ; `*left` rend ce qui n'est PAS parti (0 si tout l'est), même quand une erreur interrompt la boucle :
 * l'appelant sait ainsi si le flux s'arrête au milieu de ce tampon.
 * SIGTERM (cupsd annule) : si RIEN de ce tampon n'est encore parti, on s'arrête dès que le backend n'avale pas ; si une
 * partie est partie, on n'abandonne pas un chunk à moitié envoyé tant que le backend continue d'avaler : on le finit, et
 * on ne renonce qu'après STOP_GRACE_MS sans un octet de progrès (backend bloqué : on part vite, le flux est alors `torn`).
 * Le délai se mesure à l'horloge, pas en tours de poll() : un canal retour bavard réveille poll() sans faire avancer
 * la sortie.
 * BORNES (P3) : `stall_ms` > 0 : aucun octet accepté pendant ce délai → M12W_E_TIMEOUT (chaque octet accepté remet le compte à
 * zéro) ; `total_ms` > 0 : l'écriture entière en ce délai au plus. Le délai de poll est le plus court de POLL_TIMEOUT_MS et de
 * ce qu'il reste de chaque échéance (F17) : l'échéance tombe à quelques ms près, sans dérive ni tour à vide. */
static m12w_err write_all(m12w_emit *e, const uint8_t *p, size_t *left, int stall_ms, int total_ms)
{
    const size_t total = *left;
    size_t n = total;
    m12w_err err = M12W_OK;
    const long long start = m12w_now_ms();
    long long last_progress = start;
    while (n > 0) {
        int wait_ms = POLL_TIMEOUT_MS;
        const long long now = m12w_now_ms();
        if (g_stop && n < total) {
            const long long grace_left = STOP_GRACE_MS - (now - last_progress);
            if (grace_left <= 0) {
                err = M12W_E_STOP;
                break;
            }
            if (grace_left < wait_ms)
                wait_ms = (int)grace_left;
        }
        if (e->abort_fn != NULL && wait_ms > ABORT_POLL_MS)
            wait_ms = ABORT_POLL_MS;
        if (stall_ms > 0) {
            const int w = until_ms(now, last_progress, stall_ms);
            if (w < wait_ms)
                wait_ms = w;
        }
        if (total_ms > 0) {
            const int w = until_ms(now, start, total_ms);
            if (w < wait_ms)
                wait_ms = w;
        }
        struct pollfd fds[2];
        nfds_t nfds = 1;
        fds[0].fd = e->out_fd;
        fds[0].events = POLLOUT;
        fds[0].revents = 0;
        if (e->back_fd >= 0) {
            fds[1].fd = e->back_fd;
            fds[1].events = POLLIN;
            fds[1].revents = 0;
            nfds = 2;
        }
        const int r = poll(fds, nfds, wait_ms);
        if (r < 0) {
            if (errno == EINTR) {
                if (g_stop && n == total) {
                    err = M12W_E_STOP;
                    break;
                }
                continue;
            }
            err = M12W_E_IO;
            break;
        }
        if (r == 0) {
            idle_tick(e);
            if (g_stop && n == total) {
                err = M12W_E_STOP;
                break;
            }
            if (blocked_stop(e, stall_ms, total_ms, start, last_progress, &err))
                break;
            continue;
        }
        if (nfds == 2 && fds[1].revents != 0)
            (void)read_back(e, fds[1].revents);
        if (fds[0].revents & (POLLERR | POLLNVAL)) {
            err = M12W_E_IO;
            break;
        }
        if (fds[0].revents & (POLLOUT | POLLHUP)) {
            const size_t chunk = n < WRITE_CHUNK ? n : WRITE_CHUNK;
            const ssize_t w = write(e->out_fd, p, chunk);
            if (w < 0) {
                if (errno == EINTR || errno == EAGAIN)
                    continue;
                err = M12W_E_IO; /* EPIPE : le backend est mort */
                break;
            }
            if (w > 0)
                last_progress = m12w_now_ms();
            p += (size_t)w;
            n -= (size_t)w;
        } else if (g_stop && n == total) {
            /* Sortie non écrivable, mais poll() a été réveillé par le canal retour (r > 0) : ni r == 0 ni EINTR ne relisent alors
             * le drapeau, et un SIGTERM arrivé entre deux poll() resterait ignoré tant que le backend parle. Rien de ce tampon
             * n'est parti : on s'arrête dès que le backend n'avale pas (même règle qu'aux deux autres sorties). */
            err = M12W_E_STOP;
            break;
        } else if (blocked_stop(e, stall_ms, total_ms, start, last_progress, &err)) {
            break;
        }
    }
    *left = n;
    return err;
}

/* write_all + la marque `torn` : une partie du tampon est partie et le reste ne partira pas, le flux s'arrête au milieu d'un
 * élément. */
static m12w_err emit_write(m12w_emit *e, const uint8_t *p, size_t n, int stall_ms, int total_ms)
{
    if (e == NULL || (p == NULL && n != 0))
        return M12W_E_ARG;
    size_t left = n;
    const m12w_err err = write_all(e, p, &left, stall_ms, total_ms);
    if (err != M12W_OK && left < n)
        e->torn = 1;
    return err;
}

m12w_err m12w_emit_write(m12w_emit *e, const uint8_t *p, size_t n)
{
    if (e == NULL)
        return M12W_E_ARG;
    return emit_write(e, p, n, e->stall_ms, 0);
}

/* Où couper le préambule : juste après la ligne `@PJL INFO STATUS` (la dernière écrite par HP avant le titre du travail). 0 si
 * elle n'y est pas (le préambule a changé : on n'invente pas de coupure, il part d'un bloc comme avant). Le titre est assaini
 * (aucun CR ni LF) et vient après : la première occurrence est la bonne. */
static size_t preamble_split(const m12w_buf *b)
{
    static const char marker[] = "@PJL INFO STATUS\r\n";
    const size_t m = sizeof marker - 1u;
    if (b->len < m)
        return 0;
    for (size_t i = 0; i + m <= b->len; i++) {
        if (b->data[i] == (uint8_t)marker[0] && memcmp(b->data + i, marker, m) == 0)
            return i + m;
    }
    return 0;
}

/* Le préambule complet (b : PJL + signature + START_DOC) : d'un bloc, ou en deux avec la porte entre les deux.
 *
 * L'ÉCRITURE 1 s'arrête après `@PJL INFO STATUS` et porte, quand un jeton est posé, la ligne `@PJL ECHO <jeton>` de plus que
 * HP (la preuve de vie : voir src/printer.h). L'écriture 2 est la suite EXACTE du préambule de HP : écriture 1 sans la ligne
 * d'écho, puis écriture 2, redonnent le flux de HP octet pour octet (tests/unit/test_emit.c, et le jeu d'or par ailleurs).
 * Le flux n'est `started` qu'APRÈS l'écriture 2 (ou si une écriture est coupée au milieu : `torn`) : si la porte refuse, ou si
 * l'écriture 2 ne part pas du tout, il n'y a ni JOB ni START_DOC à clore et finish() n'écrit RIEN (surtout pas un UEL seul). */
static m12w_err send_preamble(m12w_emit *e, const m12w_buf *b)
{
    size_t split = 0;
    const int gated = e->gate != NULL && (split = preamble_split(b)) != 0;
    if (gated && e->gate_token != NULL &&
        !m12w_echo_token_valid((const uint8_t *)e->gate_token, strnlen(e->gate_token, M12W_ECHO_TOKEN_MAX + 1u)))
        return M12W_E_ARG; /* avant tout octet */
    if (!gated || !m12w_emit_channel_alive(e))
        return m12w_emit_write(e, b->data, b->len);

    m12w_buf first;
    m12w_buf_init(&first, PREAMBLE_MAX);
    m12w_err err = m12w_buf_append(&first, b->data, split);
    if (err == M12W_OK && e->gate_token != NULL) {
        err = m12w_buf_append(&first, "@PJL ECHO ", 10u);
        if (err == M12W_OK)
            err = m12w_buf_append(&first, e->gate_token, strlen(e->gate_token));
        if (err == M12W_OK)
            err = m12w_buf_append(&first, "\r\n", 2u);
    }
    if (err == M12W_OK)
        err = m12w_emit_write(e, first.data, first.len); /* coupée au milieu : `torn`, et begin() déclare le flux commencé */
    m12w_buf_free(&first);
    if (err != M12W_OK)
        return err;
    const m12w_err verdict = e->gate(e, e->gate_ctx);
    if (verdict != M12W_OK) {
        e->gate_refused = 1;
        return verdict;
    }
    return m12w_emit_write(e, b->data + split, b->len - split);
}

m12w_err m12w_emit_begin(m12w_emit *e, const m12w_job *job, const m12w_page *first)
{
    if (e == NULL || job == NULL || first == NULL)
        return M12W_E_ARG;
    m12w_buf b;
    m12w_buf_init(&b, PREAMBLE_MAX);
    const zjs_item collate = {ZJS_DMCOLLATE, first->collate};
    m12w_err err = m12w_pjl_preamble(&b, job->title, job->pjl.len != 0 ? (const char *)job->pjl.data : "", job->pjl.len);
    if (err == M12W_OK && (err = zjs_put_signature(&b)) == M12W_OK)
        err = zjs_put_chunk(&b, ZJS_START_DOC, &collate, 1);
    if (err == M12W_OK) {
        e->gate_refused = 0;
        err = send_preamble(e, &b);
        /* Le flux existe dès que write() a accepté un octet (une écriture coupée laisse un flux commencé, `torn`) ; si
         * rien n'est parti, il n'y a rien à clore : un END_DOC seul, sans préambule, serait lui-même un flux fautif. */
        if (err == M12W_OK || e->torn)
            e->started = 1;
    }
    m12w_buf_free(&b);
    return err;
}

m12w_err m12w_emit_page(m12w_emit *e, const m12w_buf *chunks)
{
    if (e == NULL || chunks == NULL || !e->started)
        return M12W_E_ARG;
    return m12w_emit_write(e, chunks->data, chunks->len);
}

m12w_err m12w_emit_pause(m12w_emit *e)
{
    if (e == NULL || !e->started)
        return M12W_E_ARG;
    m12w_buf b;
    m12w_buf_init(&b, PREAMBLE_MAX);
    m12w_err err = zjs_put_chunk(&b, ZJS_PAUSE, NULL, 0);
    if (err == M12W_OK)
        err = m12w_emit_write(e, b.data, b.len);
    m12w_buf_free(&b);
    return err;
}

m12w_err m12w_emit_finish(m12w_emit *e)
{
    if (e == NULL)
        return M12W_E_ARG;
    if (!e->started)
        return M12W_OK;
    e->started = 0;
    if (e->torn)
        return M12W_E_IO; /* au milieu d'un chunk : END_DOC et l'épilogue partiraient comme des données de la page coupée */
    m12w_buf b;
    m12w_buf_init(&b, PREAMBLE_MAX);
    m12w_err err = zjs_put_chunk(&b, ZJS_END_DOC, NULL, 0);
    if (err == M12W_OK)
        err = m12w_pjl_epilogue(&b);
    if (err == M12W_OK)
        err = emit_write(e, b.data, b.len, e->stall_ms, e->close_ms);
    m12w_buf_free(&b);
    return err;
}
