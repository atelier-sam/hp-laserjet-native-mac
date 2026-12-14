#include "printer.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include "emit.h"

/* ---- (a) durées ---- */

/* Une table plutôt que sept constantes : le nom de variable, le défaut et le test de chaque durée sont la même ligne, et
 * P2/P3 en liront par `dur.ms[M12W_T_…]`. Les défauts sont ceux du plan (valeurs de départ, à confirmer par la mesure P5). */
static const struct {
    const char *env;
    int dflt;
} T_TABLE[M12W_T_COUNT] = {
    [M12W_T_PROBE_SOFT_MS] = {"M12W_T_PROBE_SOFT_MS", 5000},
    [M12W_T_PROBE_MS] = {"M12W_T_PROBE_MS", 45000},
    [M12W_T_ATTENTION_PRE_MS] = {"M12W_T_ATTENTION_PRE_MS", 600000},
    [M12W_T_ATTENTION_MID_MS] = {"M12W_T_ATTENTION_MID_MS", 600000},
    [M12W_T_CLOSE_MS] = {"M12W_T_CLOSE_MS", 5000},
    [M12W_T_JOBEND_MS] = {"M12W_T_JOBEND_MS", 60000},
    [M12W_T_DEBOUNCE_MS] = {"M12W_T_DEBOUNCE_MS", 500},
};

const char *m12w_duration_env_name(m12w_duration_id id)
{
    return (unsigned)id < M12W_T_COUNT ? T_TABLE[id].env : NULL;
}

int m12w_duration_default(m12w_duration_id id)
{
    return (unsigned)id < M12W_T_COUNT ? T_TABLE[id].dflt : 0;
}

int m12w_duration_parse(const char *text, int dflt)
{
    if (text == NULL)
        return dflt;
    const char *p = text;
    int neg = 0;
    if (*p == '-') {
        neg = 1;
        p++;
    }
    if (*p == '\0')
        return dflt; /* « » et « - » */
    long long v = 0;
    for (; *p != '\0'; p++) {
        if (*p < '0' || *p > '9')
            return dflt;
        /* On cesse de grossir au-delà du plafond : la valeur reste énorme (donc plafonnée) sans jamais déborder, quel que
         * soit le nombre de chiffres. */
        if (v <= 10LL * M12W_T_CEIL_MS)
            v = v * 10 + (*p - '0');
    }
    if (neg)
        v = -v;
    if (v < M12W_T_FLOOR_MS)
        return M12W_T_FLOOR_MS;
    if (v > M12W_T_CEIL_MS)
        return M12W_T_CEIL_MS;
    return (int)v;
}

void m12w_durations_load(m12w_durations *d, m12w_env_fn env)
{
    for (int i = 0; i < M12W_T_COUNT; i++) {
        const char *v = env != NULL ? env(T_TABLE[i].env) : getenv(T_TABLE[i].env);
        d->ms[i] = m12w_duration_parse(v, T_TABLE[i].dflt);
    }
}

/* ---- (b) l'émetteur d'états ---- */

static long long default_clock(void *ctx)
{
    (void)ctx;
    return m12w_now_ms();
}

static void on_event(const m12w_ustatus_event *ev, void *ctx);

void m12w_printer_init_with(m12w_printer *p, const m12w_durations *d, m12w_lang lang, m12w_clock_fn clock, void *clock_ctx)
{
    memset(p, 0, sizeof *p);
    p->dur = *d;
    p->lang = lang;
    p->clock = clock != NULL ? clock : default_clock;
    p->clock_ctx = clock_ctx;
    p->proof_echo = M12W_PROBE_BY_ECHO;
    m12w_ustatus_init(&p->parser, on_event, p);
}

void m12w_printer_init(m12w_printer *p)
{
    m12w_durations d;
    m12w_durations_load(&d, NULL);
    /* La langue se lit ICI, pas dans states.c qui reste pur : LC_ALL > LC_MESSAGES > LANG (cupsd pose LANG pour le travail). */
    const m12w_lang lang = m12w_lang_choose(getenv("LC_ALL"), getenv("LC_MESSAGES"), getenv("LANG"));
    m12w_printer_init_with(p, &d, lang, NULL, NULL);
}

static int posed_find(const m12w_printer *p, const char *reason)
{
    for (unsigned i = 0; i < p->nposed; i++)
        if (strcmp(p->posed[i], reason) == 0)
            return (int)i;
    return -1;
}

/* Place pour `n` lignes sous le plafond ? Sinon rien n'est écrit, et la première fois UNE ligne DEBUG le dit (elle ne compte
 * pas dans le plafond : c'est elle qui l'annonce). Le changement est refusé EN ENTIER : jamais `STATE: -ancien` sans le
 * `STATE: +nouveau` qui le suit, ce qui laisserait la file dans un état que `shown` ne décrit pas. */
static int budget(m12w_printer *p, unsigned n)
{
    if (p->lines + n <= M12W_PRINTER_LINES_MAX)
        return 1;
    p->stats.suppressed++;
    if (!p->cap_noted) {
        p->cap_noted = 1;
        m12w_log_debug("plafond de %u lignes d'état pour ce travail : un changement qui ne tient plus dans ce qui reste est refusé en "
                       "entier (un plus court peut encore passer) ; le retrait d'une raison posée (STATE: -) et le retrait final "
                       "passent toujours",
                       M12W_PRINTER_LINES_MAX);
    }
    return 0;
}

static void touch(m12w_printer *p)
{
    p->last_write_ms = p->clock(p->clock_ctx);
    p->has_written = 1;
}

static void refused(m12w_printer *p, const char *why)
{
    p->stats.refused++;
    if (!p->refused_noted) {
        p->refused_noted = 1;
        m12w_log_debug("raison d'état refusée : %s", why);
    }
}

/* Écrit `STATE: +raison` et la note dans le tableau. La raison a déjà été validée et la place vérifiée par l'appelant. */
static void posed_add(m12w_printer *p, const char *reason)
{
    (void)m12w_log_state_set(reason);
    memcpy(p->posed[p->nposed], reason, strlen(reason) + 1u);
    p->nposed++;
}

/* Écrit `STATE: -raison` si, et seulement si, NOUS l'avons posée. */
static void posed_drop(m12w_printer *p, const char *reason)
{
    const int i = posed_find(p, reason);
    if (i < 0)
        return;
    (void)m12w_log_state_clear(reason);
    for (unsigned k = (unsigned)i + 1u; k < p->nposed; k++)
        memcpy(p->posed[k - 1u], p->posed[k], sizeof p->posed[k]);
    p->nposed--;
}

int m12w_printer_pose(m12w_printer *p, const char *reason)
{
    if (!m12w_log_reason_valid(reason)) {
        refused(p, "caractère ou longueur hors [a-z-]");
        return -1;
    }
    if (posed_find(p, reason) >= 0)
        return 0;
    if (p->nposed >= M12W_PRINTER_REASONS_MAX) {
        refused(p, "trop de raisons posées à la fois");
        return -1;
    }
    if (!budget(p, 1))
        return 1;
    posed_add(p, reason);
    p->lines++;
    touch(p);
    return 0;
}

void m12w_printer_retract(m12w_printer *p, const char *reason)
{
    if (reason == NULL)
        return;
    posed_drop(p, reason);
    /* Si c'était la raison que les évènements affichent, `shown` ne doit plus la décrire : un même état ré-annoncé la reposera.
     * Le texte qui l'accompagnait ne reste pas non plus à l'écran sans état : il s'efface (`STATE: -raison` puis `INFO:` vide, comme
     * un retour à « prêt »), et cette ligne-là passe SOUS le plafond comme toute ligne d'INFO. Si le plafond la refuse, le texte reste
     * affiché et `info_set` (et `probe_info`) continuent de le dire : c'est `finish` qui l'efface. */
    if (p->shown.active && strcmp(p->shown.reason, reason) == 0) {
        p->shown.active = 0;
        if (p->info_set && budget(p, 1)) {
            m12w_log_info_clear();
            p->info_set = 0;
            p->probe_info = 0;
            p->lines++;
            touch(p);
        }
    }
}

static int view_same(const m12w_printer_view *a, const m12w_printer_view *b)
{
    if (a->active != b->active)
        return 0;
    return !a->active || (strcmp(a->reason, b->reason) == 0 && strcmp(a->text, b->text) == 0);
}

/* Remplace l'affichage par `t`. Rend 1 si c'est fait, 0 si le plafond ou le tableau plein l'a refusé (rien n'est écrit,
 * `shown` reste ce qu'il était : ce qu'on affiche et ce que `shown` dit ne se séparent jamais). Les lignes, dans l'ordre :
 * `STATE: -ancienne`, `STATE: +nouvelle`, `INFO: texte` ; et pour un retour à « prêt », `STATE: -ancienne` puis `INFO:` vide. */
static int apply(m12w_printer *p, const m12w_printer_view *t)
{
    const int had = p->shown.active;
    const int reason_changes = t->active && (!had || strcmp(p->shown.reason, t->reason) != 0);
    const int retract = had && (!t->active || reason_changes);
    const int pose = t->active && reason_changes;
    const int info_write = t->active && (reason_changes || strcmp(p->shown.text, t->text) != 0);
    const int info_clear = !t->active && p->info_set;
    const unsigned need = (unsigned)retract + (unsigned)pose + (unsigned)info_write + (unsigned)info_clear;
    if (need == 0) {
        p->shown = *t;
        return 1;
    }
    /* Tout se vérifie AVANT la première ligne : raison valide, place dans le tableau, place sous le plafond. */
    if (pose) {
        if (!m12w_log_reason_valid(t->reason)) {
            refused(p, "raison de la table hors [a-z-]");
            return 0;
        }
        /* Le tableau après le retrait de l'ancienne raison (si elle y est) doit avoir une place pour la nouvelle. */
        const unsigned freed = retract && posed_find(p, p->shown.reason) >= 0 ? 1u : 0u;
        if (posed_find(p, t->reason) < 0 && p->nposed - freed >= M12W_PRINTER_REASONS_MAX) {
            refused(p, "trop de raisons posées à la fois");
            return 0;
        }
    }
    if (!budget(p, need))
        return 0;
    if (retract)
        posed_drop(p, p->shown.reason);
    if (pose && posed_find(p, t->reason) < 0)
        posed_add(p, t->reason);
    if (info_write) {
        m12w_log_info("%s", t->text);
        p->info_set = 1;
        p->probe_info = 0; /* le message affiché n'est plus « ne répond pas encore » */
    }
    if (info_clear) {
        m12w_log_info_clear();
        p->info_set = 0;
        p->probe_info = 0;
    }
    p->lines += need;
    touch(p);
    p->shown = *t;
    return 1;
}

/* Canal fermé : plus aucune trame ne peut venir, l'anti-rebond (qui attend qu'une trame plus récente remplace la précédente) n'a plus
 * d'objet : tout changement s'écrit tout de suite. */
static int debounce_elapsed(const m12w_printer *p)
{
    return p->closed || !p->has_written || p->clock(p->clock_ctx) - p->last_write_ms >= p->dur.ms[M12W_T_DEBOUNCE_MS];
}

/* Un changement voulu : identique à l'affichage = rien (et un différé devenu inutile est oublié) ; trop proche de la dernière
 * écriture = différé ; sinon écrit. */
static void submit(m12w_printer *p, const m12w_printer_view *t)
{
    if (view_same(&p->shown, t)) {
        p->has_pending = 0;
        return;
    }
    if (!debounce_elapsed(p)) {
        p->pending = *t;
        p->has_pending = 1;
        p->stats.deferred++;
        return;
    }
    p->has_pending = 0;
    (void)apply(p, t);
}

void m12w_printer_tick(m12w_printer *p)
{
    if (!p->has_pending || !debounce_elapsed(p))
        return;
    const m12w_printer_view t = p->pending;
    p->has_pending = 0;
    if (!view_same(&p->shown, &t))
        (void)apply(p, &t);
}

/* Le canal retour est FERMÉ (fin de fichier, HUP, erreur : emit.c, ou une pompe qui rend -1). POURQUOI : un changement d'état différé
 * par l'anti-rebond ne s'écrit qu'au réveil suivant (`tick`) ; or plus personne ne réveille le puits d'un canal fermé, et `finish`
 * jette ce qui reste différé. Le dernier état lu n'était donc jamais affiché (tests/e2e/test_states.py,
 * test_nine_distinct_states_in_a_row : rouge intermittent, deux trames lues d'un bloc dont la seconde tombait dans le délai, puis la
 * fin de fichier). Règle : canal fermé = plus aucune trame à attendre, donc plus d'anti-rebond ; ce qui était différé s'écrit TOUT DE
 * SUITE (sous le plafond de lignes, comme toute ligne), et l'affichage finit égal au dernier état lu. Idempotente ; sans effet quand
 * rien n'est différé (le jeu d'or, `3</dev/null`, n'écrit aucune ligne de plus). N'écrit rien dans le flux d'impression : seulement
 * STATE:/INFO: sur stderr. */
void m12w_printer_closed(m12w_printer *p)
{
    p->closed = 1;
    if (!p->has_pending)
        return;
    const m12w_printer_view t = p->pending;
    p->has_pending = 0;
    if (!view_same(&p->shown, &t))
        (void)apply(p, &t);
}

/* Code inconnu d'une imprimante en ligne (ou sans indication de ligne) : rien n'est affiché ni retiré, une ligne DEBUG le dit,
 * une seule fois pour un même code répété. Un état inconnu ne doit PAS effacer un état posé : une réponse périmée (une
 * réponse à `INFO STATUS` peut arriver dans la session suivante) ne défait pas une trame d'état plus récente. */
static void note_ignored(m12w_printer *p, const m12w_ustatus_event *ev)
{
    if (p->has_ignored && p->ignored_code == ev->code && p->ignored_online == ev->online)
        return;
    p->has_ignored = 1;
    p->ignored_code = ev->code;
    p->ignored_online = ev->online;
    if (!budget(p, 1))
        return;
    m12w_log_debug("état ignoré : code %u, %s", ev->code,
                   ev->online == M12W_USTATUS_ONLINE_TRUE ? "imprimante en ligne" : "sans indication de ligne");
    p->lines++;
}

#define OUTCOME_NONE 0
#define OUTCOME_DONE 1
#define OUTCOME_CANCELED 2

/* Un JOB ou un PAGE valide. AVANT la marque de l'épilogue il ne libère rien : c'est la fin d'un travail précédent, ou le début du
 * nôtre. APRÈS : c'est un signe de vie (il repart la fenêtre du régime B), et un JOB END porte le verdict. Le PREMIER verdict
 * reste. FORME MESURÉE le 27/10 (P5) : le vrai END porte RESULT=OK. On ne conclut que de ce que l'analyseur a lu sans ambiguïté
 * (phase END avec RESULT=OK, ou une annulation) ; un END sans résultat lisible (jamais vu) n'est qu'un signe de vie. */
static void job_page_event(m12w_printer *p, const m12w_ustatus_event *ev)
{
    if (!p->epi_marked) {
        p->early_frames++;
        return;
    }
    p->late_frames++;
    p->progress_ms = p->clock(p->clock_ctx);
    if (ev->kind != M12W_USTATUS_JOB || p->outcome != OUTCOME_NONE)
        return;
    if (ev->job_phase == M12W_USTATUS_PHASE_CANCELED) {
        p->outcome = OUTCOME_CANCELED;
        p->cancel_result = ev->result;
        return;
    }
    if (ev->job_phase != M12W_USTATUS_PHASE_END)
        return;
    switch (ev->result) {
    case M12W_USTATUS_RESULT_OK:
        p->outcome = OUTCOME_DONE;
        break;
    case M12W_USTATUS_RESULT_USER_CANCELED:
    case M12W_USTATUS_RESULT_HOST_CANCELED:
    case M12W_USTATUS_RESULT_RESOURCE_CANCELED:
        p->outcome = OUTCOME_CANCELED;
        p->cancel_result = ev->result;
        break;
    case M12W_USTATUS_RESULT_NONE:
    case M12W_USTATUS_RESULT_OTHER:
        break;
    }
}

static void on_event(const m12w_ustatus_event *ev, void *ctx)
{
    m12w_printer *p = ctx;
    if (ev->kind == M12W_USTATUS_ECHO) {
        /* La réponse à NOTRE écho, ou celle d'une session précédente (un autre jeton) : seule la première compte. Un écho ne dit
         * rien d'un état à afficher. */
        if (p->token_set && strcmp(ev->token, p->token) == 0)
            p->echo_seen = 1;
        else
            p->echo_other++;
        return;
    }
    /* JOB et PAGE ne disent rien d'un état à afficher : ils servent à l'attente du JOB END après l'épilogue. */
    if (ev->kind == M12W_USTATUS_JOB || ev->kind == M12W_USTATUS_PAGE) {
        job_page_event(p, ev);
        return;
    }
    if (ev->kind != M12W_USTATUS_DEVICE && ev->kind != M12W_USTATUS_INFO_STATUS)
        return;
    if (!ev->has_code)
        return; /* l'analyseur n'en laisse pas passer ; garde de ce contrat, pas une branche utile */
    p->frame_seen = 1;
    const m12w_state st = m12w_state_lookup(ev->code, ev->online, p->lang);
    /* Un code inconnu SANS indication de ligne ne dit pas que l'imprimante est rétablie (revue Codex, 05/11) : s'il remplaçait la
     * classe de l'attente, un « 41102 hors ligne » suivi d'une réponse périmée ou d'une trame inconnue libérerait l'envoi alors
     * que l'affichage garde l'erreur (note_ignored ne touche pas à l'état posé). Il ne change donc NI l'affichage NI l'attente.
     * Un code inconnu « en ligne » reste une preuve de disponibilité : il passe plus bas et libère. */
    if (st.reason == NULL && !st.known && ev->online != M12W_USTATUS_ONLINE_TRUE) {
        note_ignored(p, ev);
        return;
    }
    /* Le DERNIER état lu décide de l'attente avant envoi, indépendamment de ce que l'anti-rebond a déjà écrit : un « prêt », ou
     * un code inconnu que l'imprimante dit en ligne, est de classe INFO. Le texte est celui que l'affichage va porter. */
    p->att_cls = st.cls;
    p->att_text[0] = '\0';
    if (st.reason != NULL) {
        const char *text = st.text != NULL ? st.text : "";
        if (st.known)
            (void)snprintf(p->att_text, sizeof p->att_text, "%s", text);
        else
            (void)snprintf(p->att_text, sizeof p->att_text, "%s (code %u)", text, st.code);
    }
    m12w_printer_view t;
    memset(&t, 0, sizeof t);
    if (st.reason == NULL && !st.known) {
        note_ignored(p, ev);
        return;
    }
    p->has_ignored = 0;
    if (st.reason != NULL) {
        if (strlen(st.reason) > M12W_REASON_MAX) {
            refused(p, "raison de la table trop longue");
            return;
        }
        t.active = 1;
        memcpy(t.reason, st.reason, strlen(st.reason) + 1u);
        /* Une famille non listée dit son code : « (code 41120) », écrit ICI (states.h). Le texte reste une constante. */
        memcpy(t.text, p->att_text, sizeof t.text);
    }
    /* sinon : « prêt » connu (10001, 10003, 10023) : t.active == 0 retire ce que nous avions posé */
    submit(p, &t);
}

void m12w_printer_feed(const uint8_t *data, size_t n, void *ctx)
{
    m12w_printer *p = ctx;
    m12w_printer_tick(p); /* d'abord ce qui était différé et dont l'heure est venue, puis les évènements de ces octets */
    if (n > 0)
        m12w_ustatus_feed(&p->parser, data, n);
}

void m12w_printer_finish(m12w_printer *p)
{
    /* Dans l'ordre inverse de la pose ; hors plafond (au plus 8 lignes, plus l'effacement du message) : sans ce retrait la raison
     * resterait affichée dans la file après la fin du travail. */
    while (p->nposed > 0) {
        (void)m12w_log_state_clear(p->posed[p->nposed - 1u]);
        p->nposed--;
    }
    if (p->info_set) {
        m12w_log_info_clear();
        p->info_set = 0;
    }
    p->shown.active = 0;
    p->has_pending = 0;
}

/* ---- (c) la sonde et l'attente d'intervention ---- */

/* Un jeton ne contient que [0-9A-Za-z_-] (la forme que lit ustatus.c), 1 à M12W_ECHO_TOKEN_MAX octets. */
static int token_valid(const char *t)
{
    return t != NULL && m12w_echo_token_valid((const uint8_t *)t, strnlen(t, M12W_ECHO_TOKEN_MAX + 1u));
}

int m12w_printer_set_token(m12w_printer *p, const char *token)
{
    if (!token_valid(token))
        return -1;
    memcpy(p->token, token, strlen(token) + 1u);
    p->token_set = 1;
    p->echo_seen = 0;
    return 0;
}

void m12w_printer_arm(m12w_printer *p)
{
    if (!p->proof_echo)
        return;
    /* pid + horloge monotone en nanosecondes + compteur du processus : deux exécutions ne produisent jamais le même jeton, ni deux
     * armements du même processus. Alphabet [0-9a-f-], au plus 8 + 1 + 16 + 1 + 8 = 34 octets. */
    static unsigned counter;
    struct timespec ts;
    (void)clock_gettime(CLOCK_MONOTONIC, &ts);
    const unsigned long long ns = (unsigned long long)ts.tv_sec * 1000000000ull + (unsigned long long)ts.tv_nsec;
    char tok[M12W_ECHO_TOKEN_MAX + 1u];
    (void)snprintf(tok, sizeof tok, "%x-%llx-%x", (unsigned)getpid(), ns, counter++);
    (void)m12w_printer_set_token(p, tok);
}

const char *m12w_printer_token(const m12w_printer *p)
{
    return p->proof_echo && p->token_set ? p->token : NULL;
}

/* LA décision « l'imprimante a répondu » : UN endroit, voir M12W_PROBE_BY_ECHO. */
static int printer_answered(const m12w_printer *p)
{
    return p->proof_echo ? p->echo_seen : p->frame_seen;
}

/* « 45 s », « 10 minutes » : pour les messages. */
static void fmt_duration(char *out, size_t cap, int ms)
{
    /* Une durée n'est jamais négative (m12w_duration_parse la borne à 50 ms au moins) ; si un appelant en donnait une, INT_MIN compris,
     * le message dirait « -2147483648 ms ». « 0 ms » est la seule chose vraie à dire d'une durée qui n'existe pas. */
    if (ms < 0)
        ms = 0;
    if (ms >= 120000)
        (void)snprintf(out, cap, "%d minutes", ms / 60000);
    else if (ms >= 1000)
        (void)snprintf(out, cap, "%d s", ms / 1000);
    else
        (void)snprintf(out, cap, "%d ms", ms);
}

static int wait_step(long long left)
{
    if (left > M12W_WAIT_STEP_MS)
        return M12W_WAIT_STEP_MS;
    return left < 1 ? 1 : (int)left;
}

/* L'imprimante répond : le message « ne répond pas encore » n'a plus lieu d'être, il reste sinon affiché jusqu'à la fin du
 * travail. Écrit seulement si c'est encore NOTRE dernier message. Si le plafond de lignes retient l'effacement, le texte RESTE à
 * l'écran : le drapeau reste levé (il ne doit jamais dire qu'un texte est parti quand il est encore là), et c'est le retrait
 * final (`finish`, hors plafond) qui l'efface. */
static void probe_info_retract(m12w_printer *p)
{
    if (!p->probe_info)
        return;
    if (p->info_set) {
        if (!budget(p, 1))
            return;
        m12w_log_info_clear();
        p->info_set = 0;
        p->lines++;
        touch(p);
    }
    p->probe_info = 0;
}

/* UN tour de pompe, pour toutes les attentes. -1 = plus de canal (ou pas de pompe) : l'anti-rebond lâche ce qu'il retenait
 * (m12w_printer_closed). Redit ce qu'emit.c a déjà dit par sa propre voie quand la fermeture a été vue pendant une écriture : sans
 * effet la seconde fois. Les pompes des bancs, qui ne passent pas par emit.c, y trouvent aussi leur fermeture. */
static int pump_turn(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, int timeout_ms)
{
    const int r = pump != NULL ? pump(pump_ctx, timeout_ms) : -1;
    if (r < 0)
        m12w_printer_closed(p);
    return r;
}

m12w_probe_result m12w_printer_probe(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop)
{
    const long long t0 = p->clock(p->clock_ctx);
    const int soft = p->dur.ms[M12W_T_PROBE_SOFT_MS];
    const int hard = p->dur.ms[M12W_T_PROBE_MS];
    int soft_said = 0;
    for (;;) {
        if (printer_answered(p)) {
            probe_info_retract(p);
            return M12W_PROBE_ANSWERED;
        }
        if (stop != NULL && stop())
            return M12W_PROBE_STOPPED;
        const long long elapsed = p->clock(p->clock_ctx) - t0;
        if (elapsed >= hard) {
            char d[32];
            fmt_duration(d, sizeof d, hard);
            m12w_log_error("l'imprimante ne répond pas (aucune réponse en %s) : vérifiez qu'elle est allumée et reliée à ce Mac, "
                           "éteignez-la puis rallumez-la, puis relancez l'impression",
                           d);
            return M12W_PROBE_SILENT;
        }
        if (!soft_said && elapsed >= soft) {
            soft_said = 1;
            if (budget(p, 1)) {
                char d[32];
                fmt_duration(d, sizeof d, hard);
                m12w_log_info("l'imprimante ne répond pas encore : attente de sa réponse (au plus %s)", d);
                p->info_set = 1;
                p->probe_info = 1;
                p->lines++;
                touch(p);
            }
        }
        long long left = hard - elapsed;
        if (!soft_said && soft - elapsed < left)
            left = soft - elapsed;
        const int r = pump_turn(p, pump, pump_ctx, wait_step(left));
        if (r < 0) {
            /* plus de canal : ce n'est pas une panne. Mais ce que la dernière lecture a rendu compte d'abord. */
            if (printer_answered(p)) {
                probe_info_retract(p);
                return M12W_PROBE_ANSWERED;
            }
            probe_info_retract(p);
            return M12W_PROBE_CLOSED;
        }
    }
}

/* Vide ce qui est DÉJÀ arrivé sur le canal, sans attendre (un tour de pompe à 0 ms tant qu'elle rend des octets, 64 tours au plus :
 * un canal bavard ne retient pas l'appelant). -1 s'il n'y a plus de canal. */
static int drain_now(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx)
{
    for (int i = 0; i < 64; i++) {
        const int r = pump_turn(p, pump, pump_ctx, 0);
        if (r <= 0)
            return r;
    }
    return 0;
}

/* L'attente d'une intervention, d'après le DERNIER état lu. `frontier` : à une frontière du travail (limite MID, état rafraîchi
 * d'abord, messages de milieu de travail) ; sinon avant le premier octet (limite PRE). */
static m12w_attention_result wait_recoverable(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop, int frontier)
{
    const int limit = p->dur.ms[frontier ? M12W_T_ATTENTION_MID_MS : M12W_T_ATTENTION_PRE_MS];
    if (frontier)
        (void)drain_now(p, pump, pump_ctx); /* un canal qui vient de se fermer n'efface pas ce qu'il a dit : l'état est jugé plus bas */
    int waiting = 0;
    long long t0 = 0;
    for (;;) {
        if (stop != NULL && stop())
            return M12W_ATTENTION_STOPPED;
        if (p->att_cls == M12W_STATE_FATAL) {
            m12w_printer_say_fatal(p);
            return M12W_ATTENTION_FATAL;
        }
        if (p->att_cls != M12W_STATE_RECOVERABLE)
            return M12W_ATTENTION_GO;
        const long long now = p->clock(p->clock_ctx);
        if (!waiting) {
            waiting = 1;
            t0 = now;
        }
        const long long elapsed = now - t0;
        if (elapsed >= limit) {
            char d[32];
            fmt_duration(d, sizeof d, limit);
            if (frontier)
                m12w_log_error("intervention non faite après %s : %s ; le travail est clos là où il en est, relancez-le une fois "
                               "l'imprimante prête",
                               d, p->att_text);
            else
                m12w_log_error("intervention non faite après %s : %s ; le travail est abandonné, relancez-le une fois l'imprimante "
                               "prête",
                               d, p->att_text);
            return M12W_ATTENTION_TIMEOUT;
        }
        const int r = pump_turn(p, pump, pump_ctx, wait_step(limit - elapsed));
        if (r < 0)
            return M12W_ATTENTION_GO; /* plus de canal : on ne saura plus rien, on envoie comme avant */
    }
}

m12w_attention_result m12w_printer_wait_attention(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop)
{
    return wait_recoverable(p, pump, pump_ctx, stop, 0);
}

/* ---- (d) frontières, panne fatale, écritures bornées, fin du travail ---- */

int m12w_printer_duration_ms(const m12w_printer *p, m12w_duration_id id)
{
    return (unsigned)id < M12W_T_COUNT ? p->dur.ms[id] : 0;
}

int m12w_printer_answered(const m12w_printer *p)
{
    return printer_answered(p);
}

int m12w_printer_fatal(const m12w_printer *p)
{
    return p->att_cls == M12W_STATE_FATAL;
}

void m12w_printer_say_fatal(m12w_printer *p)
{
    if (p->fatal_said)
        return;
    p->fatal_said = 1;
    m12w_log_error("l'imprimante signale une panne qu'attendre ne règle pas : %s ; le travail est abandonné",
                   p->att_text[0] != '\0' ? p->att_text : "panne matérielle");
}

void m12w_printer_say_write_timeout(m12w_printer *p, int limit_ms, int closing)
{
    (void)p;
    char d[32];
    fmt_duration(d, sizeof d, limit_ms);
    if (closing)
        m12w_log_error("l'imprimante n'a pas accepté la fin du travail en %s : éteignez puis rallumez l'imprimante, puis relancez "
                       "l'impression",
                       d);
    else
        m12w_log_error("l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la (aucun octet accepté en %s) : le "
                       "travail est interrompu et la dernière page peut être coupée",
                       d);
}

m12w_attention_result m12w_printer_wait_frontier(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop)
{
    return wait_recoverable(p, pump, pump_ctx, stop, 1);
}

void m12w_printer_epilogue_written(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx)
{
    (void)drain_now(p, pump, pump_ctx); /* ce qui était déjà là est d'AVANT notre épilogue : il passe par on_event, non marqué */
    p->epi_marked = 1;
    p->epi_ms = p->clock(p->clock_ctx);
}

static const char *cancel_who(m12w_ustatus_result r)
{
    switch (r) {
    case M12W_USTATUS_RESULT_USER_CANCELED:
        return "depuis l'imprimante (annulation par l'utilisateur)";
    case M12W_USTATUS_RESULT_HOST_CANCELED:
        return "par l'ordinateur";
    case M12W_USTATUS_RESULT_RESOURCE_CANCELED:
        return "par l'imprimante faute de ressources (mémoire)";
    case M12W_USTATUS_RESULT_NONE:
    case M12W_USTATUS_RESULT_OK:
    case M12W_USTATUS_RESULT_OTHER:
        break;
    }
    return "sur l'imprimante";
}

/* Pas de verdict de l'imprimante (échéance, ou canal fermé) : un état d'erreur actif (récupérable non résolu, ou fatal) fait
 * échouer le travail ; sinon l'imprimante n'a rien dit de contraire et on sort 0 avec un WARNING. `closed` : c'est le canal qui
 * s'est fermé, non l'échéance qui est venue. */
static m12w_jobend_result unconfirmed(m12w_printer *p, int closed, long long since_ms)
{
    char d[32];
    fmt_duration(d, sizeof d, since_ms > 0 && since_ms < M12W_T_CEIL_MS ? (int)since_ms : 0);
    if (p->att_cls != M12W_STATE_INFO) {
        const char *why = p->att_text[0] != '\0' ? p->att_text : "une panne";
        if (closed)
            m12w_log_error("le canal retour de l'imprimante s'est fermé %s après l'épilogue et elle signale : %s ; le travail "
                           "n'a peut-être pas été imprimé",
                           d, why);
        else
            m12w_log_error("l'imprimante n'a pas confirmé la fin du travail %s après l'épilogue et signale : %s ; le travail "
                           "n'a peut-être pas été imprimé",
                           d, why);
        return M12W_JOBEND_FAILED;
    }
    if (closed) {
        m12w_log_warn("le canal retour de l'imprimante s'est fermé %s après l'épilogue sans confirmer la fin du travail : on ne "
                      "peut pas savoir s'il a été imprimé",
                      d);
        return M12W_JOBEND_NO_CHANNEL;
    }
    m12w_log_warn("l'imprimante n'a pas confirmé la fin du travail %s après l'épilogue : on ne peut pas savoir s'il a été imprimé",
                  d);
    return M12W_JOBEND_UNCONFIRMED;
}

m12w_jobend_result m12w_printer_wait_job_end(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop)
{
    if (!p->epi_marked)
        m12w_printer_epilogue_written(p, pump, pump_ctx);
    const int window = p->dur.ms[M12W_T_JOBEND_MS];
    const long long ceiling = p->epi_ms + p->dur.ms[M12W_T_ATTENTION_MID_MS];
    long long from = p->epi_ms; /* d'où court la fenêtre du régime B */
    int was_recoverable = 0;
    int closed = 0;
    for (;;) {
        if (p->outcome == OUTCOME_DONE)
            return M12W_JOBEND_DONE;
        if (p->outcome == OUTCOME_CANCELED) {
            m12w_log_error("le travail a été annulé %s : rien de plus ne sera imprimé", cancel_who(p->cancel_result));
            return M12W_JOBEND_CANCELED;
        }
        const long long now = p->clock(p->clock_ctx);
        if (closed)
            return unconfirmed(p, 1, now - p->epi_ms);
        if (stop != NULL && stop())
            return M12W_JOBEND_STOPPED;
        const int recoverable = p->att_cls == M12W_STATE_RECOVERABLE;
        if (was_recoverable && !recoverable)
            from = now; /* l'intervention est faite : l'impression commence, la fenêtre repart d'ici */
        was_recoverable = recoverable;
        if (p->progress_ms > from)
            from = p->progress_ms;
        long long limit = recoverable ? ceiling : from + window;
        if (limit > ceiling)
            limit = ceiling;
        if (now >= limit)
            return unconfirmed(p, 0, now - p->epi_ms);
        const int r = pump_turn(p, pump, pump_ctx, wait_step(limit - now));
        if (r < 0)
            closed = 1; /* ce que cette dernière lecture a rendu compte d'abord (haut de boucle) */
    }
}
