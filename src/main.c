/* rastertom12w : filtre CUPS natif pour la HP LaserJet Pro M12w (raster CUPS gris 8 bits -> flux ZjStream).
 * Contrat CUPS (filter(7)) : argv = job utilisateur titre copies options [fichier] ; raster sur stdin ou `fichier` ;
 * ZjStream sur stdout ; messages sur stderr ; PPD dans l'environnement ; descripteur 3 = canal retour du backend.
 * Code de sortie 0 = travail transmis en entier, 1 = refus ou échec (cupsd marque alors le travail en erreur). */
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "buf.h"
#include "duplex.h"
#include "emit.h"
#include "encode.h"
#include "errors.h"
#include "job.h"
#include "log.h"
#include "page.h"
#include "ppdmin.h"
#include "printer.h"
#include "raster_in.h"
#include "spool.h"

#define BACK_CHANNEL_FD 3

static int back_channel(void)
{
    return fcntl(BACK_CHANNEL_FD, F_GETFD) >= 0 ? BACK_CHANNEL_FD : -1;
}

/* Un arrêt demandé par cupsd (SIGTERM) n'est pas une faute du travail : un INFO, pas une ERROR. */
static void log_failure(m12w_err e, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
static void log_failure(m12w_err e, const char *fmt, ...)
{
    char what[160];
    va_list ap;
    va_start(ap, fmt);
    (void)vsnprintf(what, sizeof what, fmt, ap);
    va_end(ap);
    if (e == M12W_E_STOP)
        m12w_log_info("arrêt demandé : %s interrompu", what);
    else
        m12w_log_error("%s : %s", what, m12w_strerror(e));
}

/* Une échéance d'écriture (hors épilogue) a expiré : l'imprimante n'avale plus rien, écrire la fin du travail ne servirait à rien
 * (et coûterait T_CLOSE_MS de plus). Posé par log_write_failure, lu par close_stream. */
static int g_wedged;

/* Une écriture vers le backend a échoué : le message dépend de POURQUOI. Une panne fatale connue (l'écriture a été abandonnée,
 * m12w_emit_set_abort) et une échéance (m12w_emit_set_stall_ms / set_close_ms) ont leur texte, dans src/printer.c ; tout le
 * reste (backend mort, EPIPE, SIGTERM) garde le texte d'avant. `closing` : c'était la clôture du flux. */
static void log_write_failure(const m12w_emit *em, m12w_printer *pr, m12w_err e, int closing, const char *fmt, ...)
    __attribute__((format(printf, 5, 6)));
static void log_write_failure(const m12w_emit *em, m12w_printer *pr, m12w_err e, int closing, const char *fmt, ...)
{
    if (em->aborted) {
        m12w_printer_say_fatal(pr);
        return;
    }
    if (e == M12W_E_TIMEOUT && em->limit_hit_ms > 0) {
        m12w_printer_say_write_timeout(pr, em->limit_hit_ms, closing);
        if (!closing)
            g_wedged = 1;
        return;
    }
    char what[160];
    va_list ap;
    va_start(ap, fmt);
    (void)vsnprintf(what, sizeof what, fmt, ap);
    va_end(ap);
    log_failure(e, "%s", what);
}

/* L'abandon d'une écriture bloquée : la dernière panne lue est fatale (50xxx, moteur, four). */
static int abort_on_fatal(void *ctx)
{
    return m12w_printer_fatal(ctx);
}

/* Le délai du pump est une durée de `printer` (jamais un nombre ici) ; ceci n'est que l'adaptateur entre les deux modules. */
static int pump_adapter(void *ctx, int timeout_ms)
{
    return m12w_emit_pump(ctx, timeout_ms);
}

/* Le canal retour que emit.c vient de lâcher (fin de fichier, HUP, erreur) devient, pour printer, la fin de l'anti-rebond : ce qu'il
 * retenait s'écrit (src/printer.h, m12w_printer_closed). */
static void closed_adapter(void *ctx)
{
    m12w_printer_closed(ctx);
}

/* LA PORTE entre les deux écritures du préambule (voir src/emit.h) : prouver que l'imprimante répond, puis attendre qu'elle
 * soit prête. Toute la politique (durées, messages, ce qui est récupérable) est dans src/printer.c ; ici on ne fait que
 * traduire son verdict en code d'erreur pour m12w_emit_begin. Un refus a DÉJÀ été expliqué à cupsd (ERROR:) : main ne le
 * redit pas (`gate_refused`). Canal fermé en cours de sonde : ce n'est pas une panne, le travail part comme avant. */
static m12w_err gate(m12w_emit *em, void *ctx)
{
    m12w_printer *pr = ctx;
    switch (m12w_printer_probe(pr, pump_adapter, em, m12w_emit_stop_requested)) {
    case M12W_PROBE_ANSWERED:
        break;
    case M12W_PROBE_CLOSED:
        return M12W_OK;
    case M12W_PROBE_SILENT:
        return M12W_E_TIMEOUT;
    case M12W_PROBE_STOPPED:
        return M12W_E_STOP;
    }
    switch (m12w_printer_wait_attention(pr, pump_adapter, em, m12w_emit_stop_requested)) {
    case M12W_ATTENTION_GO:
        return M12W_OK;
    case M12W_ATTENTION_FATAL:
        return M12W_E_IO; /* une panne que l'attente ne règle pas : le travail est abandonné, le message est déjà parti */
    case M12W_ATTENTION_TIMEOUT:
        return M12W_E_TIMEOUT;
    case M12W_ATTENTION_STOPPED:
        return M12W_E_STOP;
    }
    return M12W_E_ARG; /* inatteignable : un verdict ajouté sans être traité ici refuse le travail plutôt que de le laisser partir */
}

/* L'échec de m12w_emit_begin : la porte, quand elle refuse, a déjà écrit son ERROR (sauf pour un arrêt demandé, qui reste un
 * INFO « arrêt demandé » comme partout ailleurs). */
static void log_begin_failure(const m12w_emit *em, m12w_printer *pr, m12w_err e)
{
    if (em->gate_refused && e != M12W_E_STOP)
        return;
    log_write_failure(em, pr, e, 0, "écriture du préambule");
}

/* UNE FRONTIÈRE du travail (entre deux pages, après la PAUSE du recto-verso) : si l'imprimante attend une intervention (papier,
 * porte, retourner la pile), on attend qu'elle soit faite, au plus T_ATTENTION_MID_MS ; une panne fatale refuse le travail tout de
 * suite. Rend 0 si le travail continue, 1 sinon (le message est déjà parti, l'appelant clôt le flux proprement et sort en 1). Hors
 * d'une URI sondée (`usb:`, `socket:`) : rien n'est attendu, comme avant. */
static int frontier(m12w_emit *em, m12w_printer *pr, int armed)
{
    if (!armed)
        return 0;
    switch (m12w_printer_wait_frontier(pr, pump_adapter, em, m12w_emit_stop_requested)) {
    case M12W_ATTENTION_GO:
        return 0;
    case M12W_ATTENTION_STOPPED:
        m12w_log_info("arrêt demandé : le travail est interrompu pendant l'attente de l'imprimante");
        return 1;
    case M12W_ATTENTION_FATAL:
    case M12W_ATTENTION_TIMEOUT:
        return 1;
    }
    return 1; /* inatteignable : un verdict ajouté sans être traité ici arrête le travail plutôt que de le laisser continuer */
}

/* Clôt un flux dont au moins un octet est parti (END_DOC + épilogue PJL), en T_CLOSE_MS au plus et PAR POLL (jamais par un signal
 * d'horloge : un backend qui n'avale plus fait échouer la clôture, il ne fait pas mourir le filtre), QUELLE QUE SOIT la cause de
 * l'arrêt et le nombre de pages complètes : un travail PJL ouvert ne doit pas rester ouvert dans l'imprimante. Sans effet si rien
 * n'est parti (un échec avant la 1re page complète ne laisse aucun octet). Rien n'est ajouté non plus (et on rend 1) quand le flux
 * est coupé au milieu d'un chunk (`torn`) ou que l'imprimante n'a rien accepté pendant tout le délai (`g_wedged`, règle D2).
 * Rend 0 si rien à clore ou clos, 1 si l'épilogue n'a pas pu partir : l'appelant en fait un échec du travail, car la sortie 0
 * promet que tout a été transmis (ce que cupsd en conclut : travail terminé, pas de reprise). Quand l'épilogue est ENTIÈREMENT
 * écrit, la marque est posée (l'attente du JOB END compte depuis là). */
static int close_stream(m12w_emit *em, m12w_printer *pr, int armed)
{
    if (!em->started)
        return 0;
    if (em->torn) {
        /* Le flux s'est arrêté au milieu d'un chunk (backend mort, ou SIGTERM pendant l'attente d'un backend qui n'avale plus) :
         * cupsd arrête le backend en même temps que nous, et END_DOC + l'épilogue seraient lus comme la fin de la page coupée.
         * On n'ajoute rien (docs/FORMAT-ZJS-M12W.md §6). */
        m12w_log_warn("le flux est coupé au milieu d'une page : l'épilogue n'est pas écrit");
        em->started = 0;
        return 1;
    }
    if (g_wedged) {
        /* L'imprimante n'a rien accepté pendant tout le délai (le message est parti) : écrire la fin du travail ne ferait que
         * attendre T_CLOSE_MS de plus avant d'échouer. Le flux reste ouvert dans l'imprimante, c'est ce qu'il faut éteindre. */
        m12w_log_debug("l'épilogue n'est pas écrit : l'imprimante n'accepte plus de données");
        em->started = 0;
        return 1;
    }
    const m12w_err e = m12w_emit_finish(em);
    if (e == M12W_OK) {
        if (armed)
            m12w_printer_epilogue_written(pr, pump_adapter, em);
        return 0;
    }
    log_write_failure(em, pr, e, 1, "écriture de l'épilogue du flux");
    return 1;
}

/* APRÈS l'épilogue, le filtre garde stdout OUVERT jusqu'au JOB END : le backend USB, lui, n'attend que 7 s après la fin du flux
 * puis sort 0 sans avoir vu de JOB END (mesuré le 26/10) ; cupsd conclurait « travail réussi » alors que l'imprimante tient
 * encore la page (papier, Go du recto-verso). Tout le jugement est dans src/printer.c ; ici, le code de sortie. Rend 0 ou 1. */
static int await_job_end(m12w_emit *em, m12w_printer *pr)
{
    switch (m12w_printer_wait_job_end(pr, pump_adapter, em, m12w_emit_stop_requested)) {
    case M12W_JOBEND_DONE:
    case M12W_JOBEND_UNCONFIRMED: /* le WARNING est parti, l'imprimante n'a rien dit de contraire */
    case M12W_JOBEND_NO_CHANNEL:
        return 0;
    case M12W_JOBEND_CANCELED:
    case M12W_JOBEND_FAILED:
        return 1;
    case M12W_JOBEND_STOPPED:
        m12w_log_info("arrêt demandé : l'attente de la fin du travail est interrompue");
        return 1;
    }
    return 1; /* inatteignable : un verdict non traité ici ne doit pas passer pour un succès */
}

/* Recto-verso manuel, à la fin de l'entrée : émet les pages gardées dans l'ordre de duplex.h (paires à rebours, PAUSE,
 * impaires), précédées de la page blanche qui complète un nombre impair. Rien n'est parti avant cet appel (aucune page ne
 * peut l'être : la première émise est la dernière lue) ; une erreur ici laisse donc un flux commencé, que l'appelant clôt.
 * `bitmap` : tampon de la dernière page, assez grand pour sa géométrie ; `chunks` : tampon de travail. */
static int despool_duplex(m12w_emit *em, m12w_printer *pr, int armed, const m12w_job *job, const m12w_page *first,
                          const m12w_page *last, const m12w_spool *sp, uint8_t *bitmap, m12w_buf *chunks)
{
    const size_t n = sp->count;
    m12w_err e;
    if ((n & 1u) != 0) {
        /* Une page tout en blanc = un bitmap tout à zéro (niveau 0 partout), à la géométrie de la dernière page : la même
         * feuille, son verso. Un raster blanc de la même page donne exactement ces octets (tests/e2e/test_duplex.py). */
        memset(bitmap, 0, last->geom.bitmap_bytes);
        chunks->len = 0;
        if ((e = m12w_encode_page_chunks(last, job->econo, bitmap, chunks)) != M12W_OK) {
            m12w_log_error("page blanche du recto-verso manuel : %s", m12w_strerror(e));
            return 1;
        }
        m12w_log_info("recto-verso manuel : nombre impair de pages (%zu), une page blanche complète la dernière feuille", n);
    }
    const size_t plan_len = m12w_duplex_plan_len(n);
    size_t *plan = plan_len != 0 ? malloc(plan_len * sizeof *plan) : NULL;
    size_t count = 0;
    if (plan == NULL || (e = m12w_duplex_plan(n, plan, plan_len, &count)) != M12W_OK) {
        m12w_log_error("plan du recto-verso manuel : %s", m12w_strerror(plan == NULL ? M12W_E_NOMEM : e));
        free(plan);
        return 1;
    }
    int rc = 1;
    unsigned sent = 0;
    if ((e = m12w_emit_begin(em, job, first)) != M12W_OK) {
        log_begin_failure(em, pr, e);
        goto out;
    }
    for (size_t k = 0; k < count; k++) {
        if (m12w_emit_stop_requested()) {
            m12w_log_info("arrêt demandé : le travail est interrompu pendant l'impression");
            goto out;
        }
        /* Frontière avant chaque élément du plan sauf le premier (la porte a déjà attendu avant l'envoi) : la page suivante, et
         * surtout ce qui vient APRÈS la PAUSE, quand l'imprimante attend qu'on retourne la pile. */
        if (k > 0 && frontier(em, pr, armed))
            goto out;
        if (plan[k] == M12W_DUPLEX_PAUSE) {
            e = m12w_emit_pause(em);
        } else if (plan[k] == n) {
            e = m12w_emit_write(em, chunks->data, chunks->len); /* la page blanche : jamais comptée dans PAGE: */
        } else {
            const m12w_spool_page *pg = m12w_spool_get(sp, plan[k]);
            e = m12w_emit_write(em, pg->data, pg->len);
            if (e == M12W_OK)
                m12w_log_page(++sent, 1u);
        }
        if (e != M12W_OK) {
            log_write_failure(em, pr, e, 0, "écriture du recto-verso manuel (entrée %zu du plan)", k + 1u);
            goto out;
        }
    }
    rc = 0;
out:
    free(plan);
    return rc;
}

/* `back_fd` : le canal retour de cupsd (descripteur 3) ou -1, DÉCIDÉ par main() avant d'ouvrir le fichier raster. */
static int run(const char *title, const char *options, int in_fd, int back_fd, m12w_printer *pr)
{
    const char *ppd_path = getenv("PPD");
    if (ppd_path == NULL || ppd_path[0] == '\0') {
        m12w_log_error("la variable PPD est absente : cupsd ne l'a pas fournie");
        return 1;
    }
    m12w_ppd ppd;
    m12w_err e = m12w_ppd_load(ppd_path, &ppd);
    if (e != M12W_OK) {
        m12w_log_error("PPD « %s » : %s", ppd_path, m12w_strerror(e));
        return 1;
    }
    m12w_job job;
    if (m12w_job_make(title, options, &ppd, &job) != M12W_OK)
        return 1;
    m12w_raster *ras = NULL;
    if ((e = m12w_raster_open_fd(in_fd, m12w_emit_stop_requested, &ras)) != M12W_OK) {
        log_failure(e, "lecture du raster");
        m12w_job_free(&job);
        return 1;
    }

    m12w_emit em;
    m12w_emit_init(&em, STDOUT_FILENO, back_fd);
    m12w_emit_set_back_sink(&em, m12w_printer_feed, pr); /* les états de l'imprimante deviennent des STATE:/INFO: pour cupsd */
    m12w_emit_set_back_closed(&em, closed_adapter, pr); /* canal fermé : le changement d'état différé s'écrit tout de suite */
    /* L'épilogue est borné par poll, sans signal, pour TOUTES les destinations (le signal d'horloge d'avant est retiré). */
    m12w_emit_set_close_ms(&em, m12w_printer_duration_ms(pr, M12W_T_CLOSE_MS));
    /* Garde d'URI : seule une imprimante jointe par `usb:` ou `socket:` est sondée. Tout le reste (URI absente, `ipp:`,
     * `dnssd:`, `lpd:`…) garde le comportement d'avant : ni jeton, ni ligne d'écho, ni attente. Le jeton est armé ICI, avant
     * la première écriture : une réponse peut arriver pendant que le préambule part. */
    const int armed = m12w_emit_uri_probes(getenv("DEVICE_URI"));
    if (armed) {
        m12w_printer_arm(pr);
        m12w_emit_set_gate(&em, m12w_printer_token(pr), gate, pr);
        /* Seulement ici : aucun octet accepté pendant T_ATTENTION_MID_MS au milieu d'un tampon = l'imprimante est bloquée (D2),
         * et une panne fatale lue pendant qu'une écriture est bloquée l'arrête tout de suite (F7). Une destination sans retour
         * d'état garde l'écriture sans borne d'avant. */
        m12w_emit_set_stall_ms(&em, m12w_printer_duration_ms(pr, M12W_T_ATTENTION_MID_MS));
        m12w_emit_set_abort(&em, abort_on_fatal, pr);
    }
    m12w_buf chunks;
    m12w_buf_init(&chunks, M12W_PAGE_BUF_MAX);
    uint8_t *bitmap = NULL;
    size_t bitmap_cap = 0;
    unsigned pages = 0;
    int rc = 1;
    /* Recto-verso manuel : les pages sont gardées encodées jusqu'à la fin de l'entrée (docs/FORMAT-ZJS-M12W.md §6). */
    m12w_spool spool;
    m12w_spool_init(&spool, M12W_SPOOL_PAGES_MAX, M12W_SPOOL_BYTES_MAX);
    m12w_page first_page, last_page;
    memset(&first_page, 0, sizeof first_page);
    memset(&last_page, 0, sizeof last_page);

    for (;;) {
        if (m12w_emit_stop_requested()) {
            m12w_log_info("arrêt demandé : le travail est interrompu entre deux pages");
            break;
        }
        m12w_hdr hdr;
        int have = 0;
        if ((e = m12w_raster_next(ras, &hdr, &have)) != M12W_OK) {
            log_failure(e, "en-tête de la page %u", pages + 1u);
            break;
        }
        if (!have) {
            if (pages == 0)
                m12w_log_error("le flux raster ne contient aucune page");
            else
                rc = 0;
            break;
        }
        m12w_page page;
        const char *why = NULL;
        if ((e = m12w_page_from_hdr(&hdr, &page, &why)) != M12W_OK) {
            m12w_log_error("page %u refusée : %s", pages + 1u, why != NULL ? why : m12w_strerror(e));
            break;
        }
        if (page.geom.bitmap_bytes > bitmap_cap) {
            uint8_t *nb = realloc(bitmap, page.geom.bitmap_bytes);
            if (nb == NULL) {
                m12w_log_error("page %u : %s", pages + 1u, m12w_strerror(M12W_E_NOMEM));
                break;
            }
            bitmap = nb;
            bitmap_cap = page.geom.bitmap_bytes;
        }
        chunks.len = 0;
        if ((e = m12w_encode_bitmap_from_raster(ras, &page, bitmap)) != M12W_OK ||
            (e = m12w_encode_page_chunks(&page, job.econo, bitmap, &chunks)) != M12W_OK) {
            log_failure(e, "page %u", pages + 1u);
            break;
        }
        if (job.manual_duplex) {
            /* Rien ne peut partir avant la fin de l'entrée : la 1re page émise sera la dernière lue. Une erreur d'ici là
             * (page refusée, flux coupé, SIGTERM, plafond du spool) ne laisse donc AUCUN octet sur la sortie. */
            if ((e = m12w_spool_add(&spool, chunks.data, chunks.len)) != M12W_OK) {
                if (e == M12W_E_RANGE)
                    m12w_log_error("recto-verso manuel : au plus %u pages et %zu Mio de pages encodées gardées avant "
                                   "impression ; imprimez le travail en plusieurs fois",
                                   M12W_SPOOL_PAGES_MAX, M12W_SPOOL_BYTES_MAX >> 20);
                else
                    m12w_log_error("page %u : %s", pages + 1u, m12w_strerror(e));
                break;
            }
        } else {
            /* La page est complète en mémoire : seulement maintenant le préambule part (émission page-atomique). */
            if (!em.started && (e = m12w_emit_begin(&em, &job, &page)) != M12W_OK) {
                log_begin_failure(&em, pr, e);
                break;
            }
            /* Frontière entre deux pages (la 1re est gardée par la porte, avant l'envoi). */
            if (pages > 0 && frontier(&em, pr, armed))
                break;
            if ((e = m12w_emit_page(&em, &chunks)) != M12W_OK) {
                log_write_failure(&em, pr, e, 0, "écriture de la page %u", pages + 1u);
                break;
            }
        }
        if (pages == 0)
            first_page = page;
        last_page = page;
        pages++;
        if (!job.manual_duplex)
            m12w_log_page(pages, 1u); /* l'imprimante fait elle-même les copies (DMCOPIES) : on n'en compte pas deux fois */
    }

    if (rc == 0 && job.manual_duplex)
        rc = despool_duplex(&em, pr, armed, &job, &first_page, &last_page, &spool, bitmap, &chunks);
    if (close_stream(&em, pr, armed) != 0)
        rc = 1;
    m12w_spool_free(&spool);
    free(bitmap);
    m12w_buf_free(&chunks);
    m12w_raster_close(ras);
    m12w_job_free(&job);
    /* Le travail est entièrement parti : on ne sort pas avant que l'imprimante ait dit ce qu'elle en a fait. Seulement si elle a
     * répondu à la sonde (un canal absent, fermé ou muet ne dira rien) ; stdout reste ouvert pendant toute l'attente. */
    if (rc == 0 && armed && m12w_printer_answered(pr))
        rc = await_job_end(&em, pr);
    return rc;
}

int main(int argc, char **argv)
{
    if (argc != 6 && argc != 7) {
        m12w_log_error("usage: rastertom12w job utilisateur titre copies options [fichier]");
        return 1;
    }
    m12w_emit_install_signals();
    /* Le canal retour se décide AVANT d'ouvrir le fichier raster. Lancé sans descripteur 3 (ligne de commande, `cupsfilter`),
     * `open()` rend le plus petit numéro libre, c'est-à-dire 3 : testé APRÈS, le fichier raster passait pour le canal retour,
     * le transport lisait ses octets comme des réponses de l'imprimante et le filtre perdait des pages (« flux raster
     * tronqué », ou une page manquante sans erreur quand la coupure tombait entre deux pages). Revue terminale, 11/11/2026. */
    const int back_fd = back_channel();
    int in_fd = STDIN_FILENO;
    if (argc == 7) {
        in_fd = open(argv[6], O_RDONLY);
        if (in_fd < 0) {
            m12w_log_error("impossible d'ouvrir le fichier raster « %s »", argv[6]);
            return 1;
        }
    }
    m12w_printer pr;
    m12w_printer_init(&pr);
    const int rc = run(argv[3], argv[5], in_fd, back_fd, &pr);
    /* UN seul point de retrait, après la fin de run() quelle qu'en soit l'issue (succès, échec, SIGTERM) : une raison posée
     * par ce travail ne doit pas rester dans la file. Un SIGKILL ne passe pas ici (voir PLAN.md, mesure P5). */
    m12w_printer_finish(&pr);
    if (in_fd != STDIN_FILENO)
        close(in_fd);
    return rc;
}
