#include "ustatus.h"

#include <limits.h>
#include <string.h>

/* Automate octet par octet à tampon de ligne fixe : pas de malloc, O(n), et le découpage de l'entrée ne change rien puisque
 * l'état tient tout entier dans la structure. Les comparaisons se font toujours à longueur connue (memcmp) : un 0x00 dans
 * une ligne n'arrête jamais une lecture, il fait seulement que la ligne ne ressemble à rien de connu. */

#define FF 0x0Cu
#define NUMBER_DIGITS_MAX 5u /* `CODE=` et `PAGES=` : 1 à 5 chiffres, zéros en tête compris */

/* Saturation plutôt que bouclage : un compteur qui repasse à 0 ferait croire à une entrée saine. */
static void bump(unsigned long *c)
{
    if (*c != ULONG_MAX)
        (*c)++;
}

static int starts_with(const uint8_t *p, size_t n, const char *lit)
{
    const size_t m = strlen(lit);
    return n >= m && memcmp(p, lit, m) == 0;
}

static int equals(const uint8_t *p, size_t n, const char *lit)
{
    return n == strlen(lit) && memcmp(p, lit, n) == 0;
}

/* 1 à 5 chiffres, rien d'autre : ni signe, ni espace, ni lettre, ni chiffre de plus. Pas de strtoul : il accepte les espaces
 * et les signes en tête, et déborde en silence. Un zéro en tête compte dans les 5 (« 000041 » est refusé). */
static int read_number(const uint8_t *p, size_t n, unsigned *out)
{
    if (n == 0 || n > NUMBER_DIGITS_MAX)
        return 0;
    unsigned v = 0;
    for (size_t i = 0; i < n; i++) {
        if (p[i] < '0' || p[i] > '9')
            return 0;
        v = v * 10u + (unsigned)(p[i] - '0');
    }
    *out = v;
    return 1;
}

/* Un caractère de jeton : [0-9A-Za-z_-]. Notre générateur n'écrit que [0-9a-f-] (src/printer.c), mais l'analyseur lit aussi les
 * captures et les bancs, qui ont des jetons lisibles (« m12w-jeton-0001 ») ; rien d'autre n'est un jeton. */
static int token_char(uint8_t c)
{
    return (c >= '0' && c <= '9') || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_' || c == '-';
}

int m12w_echo_token_valid(const uint8_t *tok, size_t n)
{
    if (tok == NULL || n == 0 || n > M12W_ECHO_TOKEN_MAX)
        return 0;
    for (size_t i = 0; i < n; i++) {
        if (!token_char(tok[i]))
            return 0;
    }
    return 1;
}

/* Une ligne d'en-tête reconnue, sinon 0. Exactement ces cinq, rien derrière : une ligne `@PJL` quelconque n'ouvre pas
 * de trame. `USTATUS JOB` peut porter sa phase sur la même ligne (« USTATUS JOB END ») : la forme réelle de la M12w n'est pas
 * mesurée (voir body_line), les deux sont acceptées jusqu'à la mesure de P5. L'en-tête `@PJL ECHO ` ouvre toujours une trame
 * ECHO : son jeton (le reste de la ligne) est rendu dans `*tok` / `*tok_len`, jugé plus tard par begin_frame. */
static int parse_header(const uint8_t *p, size_t n, m12w_ustatus_kind *kind, m12w_ustatus_phase *phase, const uint8_t **tok,
                        size_t *tok_len)
{
    *phase = M12W_USTATUS_PHASE_NONE;
    *tok = NULL;
    *tok_len = 0;
    if (!starts_with(p, n, "@PJL "))
        return 0;
    p += 5;
    n -= 5;
    if (starts_with(p, n, "ECHO ")) {
        *kind = M12W_USTATUS_ECHO;
        *tok = p + 5;
        *tok_len = n - 5;
        return 1;
    }
    if (equals(p, n, "INFO STATUS")) {
        *kind = M12W_USTATUS_INFO_STATUS;
        return 1;
    }
    if (equals(p, n, "USTATUS DEVICE")) {
        *kind = M12W_USTATUS_DEVICE;
        return 1;
    }
    if (equals(p, n, "USTATUS PAGE")) {
        *kind = M12W_USTATUS_PAGE;
        return 1;
    }
    if (starts_with(p, n, "USTATUS JOB")) {
        p += 11;
        n -= 11;
        *kind = M12W_USTATUS_JOB;
        if (n == 0)
            return 1;
        if (equals(p, n, " START"))
            *phase = M12W_USTATUS_PHASE_START;
        else if (equals(p, n, " END"))
            *phase = M12W_USTATUS_PHASE_END;
        else if (equals(p, n, " CANCELED"))
            *phase = M12W_USTATUS_PHASE_CANCELED;
        else
            return 0;
        return 1;
    }
    return 0;
}

static m12w_ustatus_phase phase_of(const uint8_t *p, size_t n)
{
    if (equals(p, n, "START"))
        return M12W_USTATUS_PHASE_START;
    if (equals(p, n, "END"))
        return M12W_USTATUS_PHASE_END;
    if (equals(p, n, "CANCELED"))
        return M12W_USTATUS_PHASE_CANCELED;
    return M12W_USTATUS_PHASE_NONE;
}

/* Toute valeur inconnue (ou vide) est OTHER : jamais lue comme un succès, jamais rejetée (la forme n'est pas mesurée). */
static m12w_ustatus_result result_of(const uint8_t *p, size_t n)
{
    if (equals(p, n, "OK"))
        return M12W_USTATUS_RESULT_OK;
    if (equals(p, n, "USER_CANCELED"))
        return M12W_USTATUS_RESULT_USER_CANCELED;
    if (equals(p, n, "HOST_CANCELED"))
        return M12W_USTATUS_RESULT_HOST_CANCELED;
    if (equals(p, n, "RESOURCE_CANCELED"))
        return M12W_USTATUS_RESULT_RESOURCE_CANCELED;
    return M12W_USTATUS_RESULT_OTHER;
}

static void begin_frame(m12w_ustatus *u, m12w_ustatus_kind kind, m12w_ustatus_phase phase, const uint8_t *tok, size_t tok_len)
{
    memset(&u->ev, 0, sizeof u->ev);
    u->ev.kind = kind;
    u->ev.job_phase = phase;
    u->ev.pages = -1;
    u->in_frame = 1;
    u->bad = 0;
    u->lines = 0;
    if (kind != M12W_USTATUS_ECHO)
        return;
    /* Un jeton vide, trop long ou hors alphabet : la trame est rejetée à son FF. On ne copie rien de ce qu'on rejette. */
    if (!m12w_echo_token_valid(tok, tok_len)) {
        u->bad = 1;
        return;
    }
    memcpy(u->ev.token, tok, tok_len); /* le NUL final vient du memset */
}

/* Une ligne `CLE=valeur` du corps de la trame. Seules quatre clés comptent, et seulement en début de ligne ; NAME= et
 * DISPLAY= (le titre de l'utilisateur et un texte localisé) n'ont AUCUNE branche ici : ce qu'elles contiennent, même un
 * `CODE=40021` ou un `ONLINE=FALSE` au milieu, n'est jamais lu.
 *
 * Qui décide d'un état (CODE, ONLINE, RESULT) est strict : valeur illisible, ou clé répétée avec une AUTRE valeur, rejette
 * la trame. PAGES ne sert qu'à l'affichage : illisible, elle est ignorée. */
static void body_line(m12w_ustatus *u, const uint8_t *p, size_t n)
{
    if (u->lines >= M12W_USTATUS_LINES_MAX)
        return;
    u->lines++;
    m12w_ustatus_event *e = &u->ev;
    unsigned v = 0;

    if (e->kind == M12W_USTATUS_ECHO)
        return; /* la réponse à ECHO se réduit à son en-tête : un corps éventuel ne dit rien et n'est pas lu */

    if (starts_with(p, n, "CODE=")) {
        if (!read_number(p + 5, n - 5, &v))
            u->bad = 1;
        else if (e->has_code && e->code != v)
            u->bad = 1;
        else {
            e->has_code = 1;
            e->code = v;
        }
    } else if (starts_with(p, n, "ONLINE=")) {
        const m12w_ustatus_online o = equals(p + 7, n - 7, "TRUE")    ? M12W_USTATUS_ONLINE_TRUE
                                      : equals(p + 7, n - 7, "FALSE") ? M12W_USTATUS_ONLINE_FALSE
                                                                      : M12W_USTATUS_ONLINE_UNKNOWN;
        if (o == M12W_USTATUS_ONLINE_UNKNOWN)
            u->bad = 1;
        else if (e->online != M12W_USTATUS_ONLINE_UNKNOWN && e->online != o)
            u->bad = 1;
        else
            e->online = o;
    } else if (starts_with(p, n, "PAGES=")) {
        if (read_number(p + 6, n - 6, &v)) {
            if (e->pages >= 0 && (unsigned)e->pages != v)
                u->bad = 1;
            else
                e->pages = (int)v;
        }
    } else if (starts_with(p, n, "RESULT=")) {
        const m12w_ustatus_result r = result_of(p + 7, n - 7);
        if (e->result != M12W_USTATUS_RESULT_NONE && e->result != r)
            u->bad = 1;
        else
            e->result = r;
    } else if (u->lines == 1 && e->kind == M12W_USTATUS_JOB) {
        /* Seconde forme possible de la phase : une ligne seule, « START », « END » ou « CANCELED », en première ligne du corps.
         * C'est la forme RÉELLE de la M12w pour START et END (mesurée le 27/10, P5) ; CANCELED n'a jamais été vue. La phase sur
         * l'en-tête (`USTATUS JOB END`) l'est aussi, par prudence : on accepte les deux, et deux phases contradictoires rejettent
         * la trame. */
        const m12w_ustatus_phase ph = phase_of(p, n);
        if (ph != M12W_USTATUS_PHASE_NONE) {
            if (e->job_phase != M12W_USTATUS_PHASE_NONE && e->job_phase != ph)
                u->bad = 1;
            else
                e->job_phase = ph;
        }
    }
    /* tout autre champ (NAME, DISPLAY, inconnu) : ignoré */
}

/* Une ligne complète (CR LF reçu, plus courte que le tampon). */
static void on_line(m12w_ustatus *u, const uint8_t *p, size_t n)
{
    m12w_ustatus_kind kind = M12W_USTATUS_DEVICE;
    m12w_ustatus_phase phase = M12W_USTATUS_PHASE_NONE;
    const uint8_t *tok = NULL;
    size_t tok_len = 0;
    if (parse_header(p, n, &kind, &phase, &tok, &tok_len)) {
        if (u->in_frame)
            bump(&u->count.malformed); /* un nouvel en-tête avant le FF : la trame précédente est abandonnée */
        begin_frame(u, kind, phase, tok, tok_len);
        return;
    }
    if (u->in_frame)
        body_line(u, p, n);
    /* hors trame : octets parasites, `@PJL` inconnu... ignorés jusqu'au prochain en-tête reconnu */
}

static void end_of_line(m12w_ustatus *u)
{
    if (u->overflow) {
        /* la ligne jetée compte parmi les lignes lues de la trame : le plafond de 32 borne le travail, quoi que contiennent
         * les lignes */
        if (u->in_frame && u->lines < M12W_USTATUS_LINES_MAX)
            u->lines++;
    } else {
        on_line(u, u->line, u->line_len);
    }
    u->line_len = 0;
    u->overflow = 0;
    u->pending_cr = 0;
}

/* Octet de contenu de ligne. À la 129e, la ligne est jetée en entier (jusqu'au CR LF) : jamais coupée en une ligne qui
 * pourrait être lue comme valide. */
static void push(m12w_ustatus *u, uint8_t c)
{
    if (u->overflow)
        return;
    if (u->line_len >= M12W_USTATUS_LINE_MAX) {
        u->overflow = 1;
        u->line_len = 0;
        bump(&u->count.discarded_lines);
        return;
    }
    u->line[u->line_len++] = c;
}

static void close_frame(m12w_ustatus *u)
{
    u->in_frame = 0;
    const int needs_code = u->ev.kind == M12W_USTATUS_DEVICE || u->ev.kind == M12W_USTATUS_INFO_STATUS;
    if (u->bad || (needs_code && !u->ev.has_code)) {
        bump(&u->count.malformed);
        return;
    }
    bump(&u->count.frames);
    if (u->sink != NULL) {
        const m12w_ustatus_event ev = u->ev; /* copie : le puits ne tient pas notre structure en main */
        u->sink(&ev, u->ctx);
    }
}

static void on_ff(m12w_ustatus *u)
{
    /* une ligne commencée mais jamais finie par CR LF n'est pas une ligne : jetée, et comptée */
    if (!u->overflow && (u->line_len > 0 || u->pending_cr))
        bump(&u->count.discarded_lines);
    u->line_len = 0;
    u->overflow = 0;
    u->pending_cr = 0;
    if (u->in_frame)
        close_frame(u);
    /* un FF hors trame est ignoré */
}

void m12w_ustatus_init(m12w_ustatus *u, m12w_ustatus_sink sink, void *ctx)
{
    memset(u, 0, sizeof *u);
    u->sink = sink;
    u->ctx = ctx;
    u->ev.pages = -1;
}

void m12w_ustatus_feed(m12w_ustatus *u, const void *data, size_t n)
{
    const uint8_t *p = data;
    for (size_t i = 0; i < n; i++) {
        const uint8_t c = p[i];
        if (c == FF) {
            on_ff(u);
            continue;
        }
        /* Fin de ligne = CR LF, exactement. Un LF seul est un octet de contenu, pas une fin de ligne : sinon un titre qui en
         * contiendrait un ferait commencer une ligne `CODE=` de son choix. */
        if (c == '\n' && u->pending_cr) {
            end_of_line(u);
            continue;
        }
        if (u->pending_cr) {
            push(u, '\r'); /* le CR d'avant n'était pas suivi de LF : c'est du contenu */
            u->pending_cr = 0;
        }
        if (c == '\r') {
            u->pending_cr = 1;
            continue;
        }
        push(u, c);
    }
}
