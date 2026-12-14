/* Aide du différentiel pour `flux` : la COMPOSITION du flux ZjStream par src/emit.c (m12w_emit_begin / page / pause / finish), jouée sur
 * un vrai fichier dont la taille est bornée par RLIMIT_FSIZE. C'est la moitié « composition » de l'émission (D16) : ce qui est écrit, dans
 * quel ordre, et dans quel état le flux reste quand une écriture est coupée. Le transport (poll, canal retour, porte, échéances, signaux)
 * est HORS de ce banc : le descripteur de sortie est un fichier, il n'y a ni porte ni canal retour (back_fd = -1), le préambule part en
 * UNE écriture.
 *
 * POURQUOI une limite de fichier : c'est la seule façon de couper une écriture AU MILIEU d'un élément sur le vrai C, de façon exacte et
 * reproductible (un tuyau plein bloquerait, un tuyau fermé rendrait EPIPE sans rien écrire). Mesuré sous macOS : une écriture qui franchit la
 * limite est ACCEPTÉE JUSQU'À la limite (retour partiel), l'écriture suivante rend EFBIG (SIGXFSZ ignoré), une écriture exactement à la limite
 * rend EFBIG, une écriture de 0 octet rend 0. Le Rust modélise cela (m12w_core::flux::SortieBornee) ; ce banc est ce qui prouve que le modèle
 * est celui du C. La limite n'est posée que PENDANT les appels à emit : la sortie de l'aide elle-même (stdout) n'est jamais soumise à la limite.
 *
 * Entrée : u32 limite (0xFFFFFFFF = aucune), champ titre (octets, ni NUL ni plus de 255 : c'est un titre DÉJÀ assaini, que le préambule
 * recopie tel quel), champ réglages PJL (octets passés tels quels dans job.pjl, aucune validation : elle est dans job.c), u32 nombre d'appels,
 * puis chaque appel : u32 genre, u32 a, u32 b.
 *   0 BEGIN  : a = DMCOLLATE de la première page ; b ignoré
 *   1 PAGE   : a = longueur (>= 1, <= 100000), b = graine ; contenu : octet i = graine + 7 i + (i >> 8) (8 bits)
 *   2 PAUSE  : a, b ignorés
 *   3 FINISH : a, b ignorés
 * Sortie : u32 nombre d'appels, puis pour chacun : u32 code (m12w_err), u32 `started`, u32 `torn`, u32 taille du fichier APRÈS l'appel ; puis
 * un champ : tous les octets du fichier à la fin.
 *
 * Hors du champ de ce banc, par construction : une page VIDE (n = 0) sur un flux `torn` (le C rend OK, rien n'étant à écrire ; le Rust refuse
 * d'écrire dans un flux coupé) : une page encodée n'est jamais vide, l'aide la refuse. Un pointeur nul n'existe pas côté Rust.
 *
 * Corpus : un PLAN de scénarios écrits à la main (travail normal, recto-verso, travail sans page, mésusages dans toutes les positions, deux
 * BEGIN de suite, deux travaux à la suite, titres difficiles, préambule de 16 383 / 16 384 / 16 385 octets) rejoués avec la limite posée à chaque
 * frontière d'élément (-1, 0, +1) et au milieu de chaque élément ; puis un tirage à graine fixe. */
#include <fcntl.h>
#include <signal.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <unistd.h>

#include "diff.h"
#include "emit.h"
#include "job.h"
#include "pjl.h"
#include "zjs.h"

enum { K_BEGIN = 0, K_PAGE = 1, K_PAUSE = 2, K_FINISH = 3 };

#define SANS_LIMITE 0xFFFFFFFFu
#define OPS_MAX 24u
#define PAGE_LONGUEUR_MAX 100000u
#define SETTINGS_MAX 20000u
#define PREAMBLE_MAX 16384u /* le plafond de src/emit.c */

typedef struct {
    uint32_t kind, a, b;
} op_t;

typedef struct {
    uint32_t limit;
    size_t tlen;
    char title[M12W_TITLE_MAX + 1u];
    size_t slen;
    uint8_t settings[SETTINGS_MAX];
    unsigned n;
    op_t ops[OPS_MAX];
} scen_t;

typedef struct {
    uint32_t code[OPS_MAX], started[OPS_MAX], torn[OPS_MAX], size[OPS_MAX];
    uint8_t *bytes;
    size_t nbytes;
} outcome_t;

/* ---- le fichier et la limite ---- */

static int g_fd = -1;

static void open_sink(void)
{
    if (g_fd >= 0)
        return;
    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sigemptyset(&sa.sa_mask);
    sa.sa_handler = SIG_IGN; /* sans cela, franchir la limite TUE le processus au lieu de rendre EFBIG */
    if (sigaction(SIGXFSZ, &sa, NULL) != 0)
        diff_die("sigaction(SIGXFSZ) a échoué");
    FILE *f = tmpfile(); /* supprimé à la fermeture ; jamais fermé : l'aide vit le temps du lot */
    if (f == NULL)
        diff_die("tmpfile a échoué");
    g_fd = fileno(f);
}

/* La taille écrite = le décalage d'écriture : le fichier n'est écrit que de façon séquentielle depuis 0, et le noyau juge la limite sur ce
 * décalage (mesuré). On ne le tronque donc pas entre deux cas (un ftruncate par cas coûtait l'essentiel du temps) : ce qui dépasse le
 * décalage final est du reste d'un cas précédent et n'est jamais relu. */
static uint32_t file_size(void)
{
    const off_t pos = lseek(g_fd, 0, SEEK_CUR);
    if (pos < 0 || (uint64_t)pos > UINT32_MAX)
        diff_die("lseek a échoué ou taille démesurée");
    return (uint32_t)pos;
}

static void fill_page(uint8_t *p, size_t n, uint32_t seed)
{
    for (size_t i = 0; i < n; i++)
        p[i] = (uint8_t)(seed + 7u * (uint32_t)i + (uint32_t)(i >> 8));
}

/* Joue le scénario sur le vrai C. `o->bytes` est à libérer par l'appelant. */
static void run(const scen_t *s, outcome_t *o)
{
    open_sink();
    memset(o, 0, sizeof *o);
    struct rlimit saved;
    if (getrlimit(RLIMIT_FSIZE, &saved) != 0)
        diff_die("getrlimit a échoué");
    struct rlimit lim = saved;
    if (s->limit != SANS_LIMITE) {
        if (saved.rlim_max != RLIM_INFINITY && saved.rlim_max < s->limit)
            diff_die("la limite dure du processus est trop basse pour ce cas");
        lim.rlim_cur = s->limit;
    }
    if (lseek(g_fd, 0, SEEK_SET) != 0)
        diff_die("le fichier de sortie ne se remet pas à zéro");

    m12w_job job;
    memset(&job, 0, sizeof job);
    memcpy(job.title, s->title, s->tlen);
    m12w_buf_init(&job.pjl, (size_t)1u << 20);
    if (s->slen != 0 && m12w_buf_append(&job.pjl, s->settings, s->slen) != M12W_OK)
        diff_die("réglages PJL démesurés pour l'aide");

    if (setrlimit(RLIMIT_FSIZE, &lim) != 0)
        diff_die("setrlimit a échoué");
    m12w_emit e;
    m12w_emit_init(&e, g_fd, -1);
    for (unsigned i = 0; i < s->n; i++) {
        const op_t *op = &s->ops[i];
        m12w_err err = M12W_OK;
        if (op->kind == K_BEGIN) {
            m12w_page first;
            memset(&first, 0, sizeof first);
            first.collate = op->a;
            err = m12w_emit_begin(&e, &job, &first);
        } else if (op->kind == K_PAGE) {
            uint8_t *page = malloc(op->a);
            if (page == NULL)
                diff_die("mémoire insuffisante");
            fill_page(page, op->a, op->b);
            const m12w_buf chunks = {page, op->a, op->a, op->a};
            err = m12w_emit_page(&e, &chunks);
            free(page);
        } else if (op->kind == K_PAUSE) {
            err = m12w_emit_pause(&e);
        } else {
            err = m12w_emit_finish(&e);
        }
        o->code[i] = (uint32_t)err;
        o->started[i] = (uint32_t)(e.started != 0);
        o->torn[i] = (uint32_t)(e.torn != 0);
        o->size[i] = file_size();
    }
    if (setrlimit(RLIMIT_FSIZE, &saved) != 0)
        diff_die("setrlimit (retour) a échoué");
    m12w_buf_free(&job.pjl);

    o->nbytes = file_size();
    o->bytes = malloc(o->nbytes != 0 ? o->nbytes : 1u);
    if (o->bytes == NULL)
        diff_die("mémoire insuffisante");
    size_t got = 0;
    while (got < o->nbytes) {
        const ssize_t r = pread(g_fd, o->bytes + got, o->nbytes - got, (off_t)got);
        if (r <= 0)
            diff_die("relecture du fichier impossible");
        got += (size_t)r;
    }
}

/* ---- l'oracle ---- */

static void parse(const uint8_t *p, size_t n, scen_t *s)
{
    dcur c = {p, n, 0};
    memset(s, 0, sizeof *s);
    s->limit = dcur_u32(&c);
    size_t len = 0;
    const uint8_t *t = dcur_champ(&c, &len);
    if (len > M12W_TITLE_MAX || memchr(t, 0, len) != NULL)
        diff_die("titre : au plus 255 octets et aucun NUL");
    memcpy(s->title, t, len);
    s->tlen = len;
    const uint8_t *st = dcur_champ(&c, &len);
    if (len > SETTINGS_MAX)
        diff_die("réglages PJL : trop longs pour l'aide");
    memcpy(s->settings, st, len);
    s->slen = len;
    s->n = dcur_u32(&c);
    if (s->n > OPS_MAX)
        diff_die("trop d'appels dans un scénario");
    for (unsigned i = 0; i < s->n; i++) {
        s->ops[i].kind = dcur_u32(&c);
        s->ops[i].a = dcur_u32(&c);
        s->ops[i].b = dcur_u32(&c);
        if (s->ops[i].kind > K_FINISH)
            diff_die("genre d'appel inconnu");
        if (s->ops[i].kind == K_PAGE && (s->ops[i].a == 0 || s->ops[i].a > PAGE_LONGUEUR_MAX))
            diff_die("page : longueur hors de 1..100000");
    }
    dcur_fin(&c);
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    static scen_t s;
    outcome_t o;
    parse(p, n, &s);
    run(&s, &o);
    dbuf_u32(out, s.n);
    for (unsigned i = 0; i < s.n; i++) {
        dbuf_u32(out, o.code[i]);
        dbuf_u32(out, o.started[i]);
        dbuf_u32(out, o.torn[i]);
        dbuf_u32(out, o.size[i]);
    }
    dbuf_champ(out, o.bytes, o.nbytes);
    free(o.bytes);
}

/* ---- la construction des scénarios ---- */

static void sc_init(scen_t *s, const char *title)
{
    memset(s, 0, sizeof *s);
    s->limit = SANS_LIMITE;
    s->tlen = strlen(title);
    if (s->tlen > M12W_TITLE_MAX)
        diff_die("titre trop long pour l'aide");
    memcpy(s->title, title, s->tlen);
}

static void sc_op(scen_t *s, uint32_t kind, uint32_t a, uint32_t b)
{
    if (s->n >= OPS_MAX)
        diff_die("trop d'appels");
    s->ops[s->n].kind = kind;
    s->ops[s->n].a = a;
    s->ops[s->n].b = b;
    s->n++;
}

static void sc_settings(scen_t *s, const char *text)
{
    s->slen = strlen(text);
    if (s->slen > SETTINGS_MAX)
        diff_die("réglages trop longs");
    memcpy(s->settings, text, s->slen);
}

/* Des réglages VALIDES (lignes « @PJL SET NOM = V CR LF ») d'exactement `total` octets, total = 0 ou >= 16. Le préambule n'en vérifie
 * pas la forme (c'est le travail de job.c), mais des réglages vraisemblables rendent le cas lisible. */
static int sc_settings_exact(scen_t *s, size_t total)
{
    s->slen = 0;
    if (total == 0)
        return 1;
    if (total < 16u || total > SETTINGS_MAX)
        return 0;
    const size_t lines = (total + 254u) / 255u;
    const size_t base = total / lines, rem = total % lines;
    size_t at = 0;
    for (size_t k = 0; k < lines; k++) {
        const size_t len = base + (k < rem ? 1u : 0u);
        const size_t name = len - 15u;
        static const char head[] = "@PJL SET ";
        memcpy(s->settings + at, head, sizeof head - 1u);
        at += sizeof head - 1u;
        for (size_t i = 0; i < name; i++)
            s->settings[at++] = (uint8_t)('A' + (i + k) % 26u);
        memcpy(s->settings + at, " = V\r\n", 6u);
        at += 6u;
    }
    s->slen = at;
    return at == total;
}

/* La taille du préambule + signature + START_DOC SANS réglages, calculée par le C lui-même. */
static size_t fixed_len(const scen_t *s, uint32_t collate)
{
    char title[M12W_TITLE_MAX + 1u];
    memcpy(title, s->title, s->tlen);
    title[s->tlen] = '\0';
    m12w_buf b;
    m12w_buf_init(&b, (size_t)1u << 20);
    const zjs_item c = {ZJS_DMCOLLATE, collate};
    if (m12w_pjl_preamble(&b, title, "", 0) != M12W_OK || zjs_put_signature(&b) != M12W_OK ||
        zjs_put_chunk(&b, ZJS_START_DOC, &c, 1) != M12W_OK)
        diff_die("préambule de référence impossible");
    const size_t n = b.len;
    m12w_buf_free(&b);
    return n;
}

static void ser(const scen_t *s, dbuf *in)
{
    dbuf_u32(in, s->limit);
    dbuf_champ(in, s->title, s->tlen);
    dbuf_champ(in, s->settings, s->slen);
    dbuf_u32(in, s->n);
    for (unsigned i = 0; i < s->n; i++) {
        dbuf_u32(in, s->ops[i].kind);
        dbuf_u32(in, s->ops[i].a);
        dbuf_u32(in, s->ops[i].b);
    }
}

/* ---- le plan à la main ---- */

#define N_SCEN 18u

static const char *const TITRES[] = {"Doc", "", "a", "Rapport final.pdf", "A\r\n@PJL SET X = Y", "\033%-12345X@PJL EOJ", "Caf\xC3\xA9"};

static void scenario(unsigned id, scen_t *s)
{
    sc_init(s, "Doc");
    switch (id) {
    case 0: /* un travail normal d'une page */
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 100, 1);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 1: /* deux réglages, plusieurs pages, DMCOLLATE à 0 */
        sc_settings(s, "@PJL SET ECONOMODE = ON\r\n@PJL SET RET = LIGHT\r\n");
        sc_op(s, K_BEGIN, 0, 0);
        sc_op(s, K_PAGE, 600, 2);
        sc_op(s, K_PAGE, 1000, 3);
        sc_op(s, K_PAGE, 1, 4);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 2: /* recto-verso manuel : paires, PAUSE, impaires */
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 50, 5);
        sc_op(s, K_PAGE, 70, 6);
        sc_op(s, K_PAUSE, 0, 0);
        sc_op(s, K_PAGE, 90, 7);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 3: /* un travail sans page : rien ne part */
        sc_op(s, K_FINISH, 0, 0);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 4: /* mésusages dans toutes les positions, puis un travail normal, puis encore des mésusages */
        sc_op(s, K_PAGE, 10, 1);
        sc_op(s, K_PAUSE, 0, 0);
        sc_op(s, K_FINISH, 0, 0);
        sc_op(s, K_BEGIN, 2, 0);
        sc_op(s, K_PAGE, 10, 2);
        sc_op(s, K_FINISH, 0, 0);
        sc_op(s, K_PAGE, 10, 3);
        sc_op(s, K_PAUSE, 0, 0);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 5: /* deux BEGIN de suite : le C écrit un second préambule */
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_BEGIN, 2, 0);
        sc_op(s, K_PAGE, 20, 1);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 6: /* deux travaux à la suite sur le même flux (le second recommence par un préambule) */
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 30, 1);
        sc_op(s, K_FINISH, 0, 0);
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 40, 2);
        sc_op(s, K_PAUSE, 0, 0);
        sc_op(s, K_PAGE, 40, 3);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 7: /* BEGIN puis FINISH, sans page : un préambule, END_DOC et l'épilogue */
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 8: /* titre fait d'injections : recopié tel quel (l'assainissement est ailleurs) */
        sc_init(s, TITRES[4]);
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 5, 1);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 9: /* titre vide, DMCOLLATE à son maximum */
        sc_init(s, "");
        sc_op(s, K_BEGIN, 0xFFFFFFFFu, 0);
        sc_op(s, K_PAGE, 5, 1);
        sc_op(s, K_PAUSE, 0, 0);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 10: { /* titre de 255 octets */
        char t[M12W_TITLE_MAX + 1u];
        memset(t, 'T', M12W_TITLE_MAX);
        t[M12W_TITLE_MAX] = '\0';
        sc_init(s, t);
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 5, 1);
        sc_op(s, K_FINISH, 0, 0);
        break;
    }
    case 11: /* beaucoup de petites pages et plusieurs PAUSE */
        sc_op(s, K_BEGIN, 1, 0);
        for (uint32_t i = 0; i < 6; i++)
            sc_op(s, K_PAGE, 1u + i, i);
        sc_op(s, K_PAUSE, 0, 0);
        sc_op(s, K_PAUSE, 0, 0);
        for (uint32_t i = 0; i < 6; i++)
            sc_op(s, K_PAGE, 7u - i, i + 9u);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 12: /* une page plus longue que plusieurs tours d'écriture (512 octets chacun) */
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 3000, 1);
        sc_op(s, K_PAGE, 1024, 2);
        sc_op(s, K_FINISH, 0, 0);
        break;
    case 13:
    case 14:
    case 15: { /* le plafond de 16 384 octets du préambule : 16 383 (passe), 16 384 (passe), 16 385 (NOMEM, aucun octet) */
        const size_t total = PREAMBLE_MAX - 1u + (id - 13u);
        const size_t f = fixed_len(s, 1);
        if (!sc_settings_exact(s, total - f))
            diff_die("réglages de la bonne taille impossibles");
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 20, 1);
        sc_op(s, K_FINISH, 0, 0);
        break;
    }
    case 16: { /* un préambule de 16 385 octets refusé (NOMEM), puis des appels sur ce flux qui n'a jamais commencé, puis un second refus */
        const size_t f = fixed_len(s, 1);
        if (!sc_settings_exact(s, PREAMBLE_MAX + 1u - f))
            diff_die("réglages de la bonne taille impossibles");
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 20, 1);
        sc_op(s, K_PAUSE, 0, 0);
        sc_op(s, K_FINISH, 0, 0);
        sc_op(s, K_BEGIN, 1, 0);
        break;
    }
    case 17: /* les pages les plus longues que l'aide accepte : 70 000 et 100 000 octets (le tirage n'en fabrique pas : trop de volume) */
        sc_op(s, K_BEGIN, 1, 0);
        sc_op(s, K_PAGE, 70000, 1);
        sc_op(s, K_PAGE, PAGE_LONGUEUR_MAX, 2);
        sc_op(s, K_FINISH, 0, 0);
        break;
    default:
        diff_die("scénario inconnu");
    }
}

static diff_plan plan;

static int cmp_u32(const void *x, const void *y)
{
    const uint32_t a = *(const uint32_t *)x, b = *(const uint32_t *)y;
    return a < b ? -1 : (a > b);
}

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    static scen_t s;
    for (unsigned id = 0; id < N_SCEN; id++) {
        scenario(id, &s);
        outcome_t o;
        run(&s, &o);
        free(o.bytes);
        uint32_t cand[8u + 4u * OPS_MAX + 2u], nc = 0;
        for (uint32_t v = 0; v <= 5; v++)
            cand[nc++] = v;
        uint32_t prev = 0;
        for (unsigned i = 0; i < s.n; i++) {
            const uint32_t c = o.size[i];
            if (c != prev) {
                cand[nc++] = c - 1u;
                cand[nc++] = c;
                cand[nc++] = c + 1u;
                cand[nc++] = prev + (c - prev) / 2u;
            }
            prev = c;
        }
        cand[nc++] = prev + 512u;
        qsort(cand, nc, sizeof cand[0], cmp_u32);
        diff_item *it = diff_plan_add(&plan);
        it->v[0] = id;
        it->v[1] = SANS_LIMITE;
        for (uint32_t k = 0; k < nc; k++) {
            if (k != 0 && cand[k] == cand[k - 1u])
                continue;
            it = diff_plan_add(&plan);
            it->v[0] = id;
            it->v[1] = cand[k];
        }
    }
}

/* ---- le tirage ---- */

static void draw_title(fz_rng *r, scen_t *s)
{
    const uint32_t cls = fz_below(r, 100);
    char t[M12W_TITLE_MAX + 1u];
    size_t n = 0;
    if (cls < 5) {
        n = 0;
    } else if (cls < 45) {
        const char *w = TITRES[fz_below(r, (uint32_t)(sizeof TITRES / sizeof TITRES[0]))];
        n = strlen(w);
        memcpy(t, w, n);
    } else if (cls < 55) {
        n = M12W_TITLE_MAX;
        memset(t, 'x' + (int)fz_below(r, 3), n);
    } else {
        n = fz_below(r, 120);
        for (size_t i = 0; i < n; i++)
            t[i] = (char)(1u + fz_below(r, 255));
    }
    memcpy(s->title, t, n);
    s->tlen = n;
}

static void draw_settings(fz_rng *r, scen_t *s, uint32_t collate)
{
    const uint32_t cls = fz_below(r, 100);
    static const char *const LIGNES[] = {"@PJL SET ECONOMODE = ON\r\n", "@PJL SET RET = LIGHT\r\n", "@PJL SET DENSITY = 3\r\n",
                                         "@PJL SET JAMRECOVERY = OFF\r\n", "@PJL SET A = B\r\n"};
    s->slen = 0;
    if (cls < 40)
        return;
    if (cls < 80) {
        const unsigned k = 1u + fz_below(r, 4);
        for (unsigned i = 0; i < k; i++) {
            const char *l = LIGNES[fz_below(r, 5)];
            const size_t ln = strlen(l);
            memcpy(s->settings + s->slen, l, ln);
            s->slen += ln;
        }
    } else if (cls < 90) {
        s->slen = fz_below(r, 64);
        for (size_t i = 0; i < s->slen; i++)
            s->settings[i] = (uint8_t)fz_below(r, 256); /* NUL compris : pjl_preamble l'ajoute par sa longueur */
    } else {
        const size_t f = fixed_len(s, collate);
        const size_t total = PREAMBLE_MAX - 4u + fz_below(r, 9);
        if (total > f && !sc_settings_exact(s, total - f))
            s->slen = 0;
    }
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    build_plan();
    static scen_t s;
    if (idx < plan.n) {
        scenario(plan.p[idx].v[0], &s);
        s.limit = plan.p[idx].v[1];
        ser(&s, in);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    sc_init(&s, "");
    draw_title(&r, &s);
    static const uint32_t COLLATES[] = {0, 1, 2, 0xFFFFFFFFu, 0x80000000u};
    const uint32_t collate = fz_chance(&r, 85) ? COLLATES[fz_below(&r, 5)] : (uint32_t)fz_next(&r);
    draw_settings(&r, &s, collate);
    const unsigned nops = 1u + fz_below(&r, 12);
    int begun = 0;
    for (unsigned i = 0; i < nops; i++) {
        const uint32_t cls = fz_below(&r, 100);
        if (i == 0 && fz_chance(&r, 80)) {
            sc_op(&s, K_BEGIN, collate, 0);
            begun = 1;
        } else if (cls < 40 || (cls < 85 && !begun)) {
            const uint32_t sz = fz_below(&r, 1000);
            const uint32_t len = sz < 550 ? 1u + fz_below(&r, 32) : (sz < 900 ? 1u + fz_below(&r, 600) : 600u + fz_below(&r, 2400));
            sc_op(&s, K_PAGE, len, (uint32_t)fz_next(&r));
        } else if (cls < 52) {
            sc_op(&s, K_PAUSE, 0, 0);
        } else if (cls < 68) {
            sc_op(&s, K_FINISH, 0, 0);
            begun = 0;
        } else {
            sc_op(&s, K_BEGIN, fz_chance(&r, 60) ? collate : (uint32_t)fz_next(&r), 0);
            begun = 1;
        }
    }
    /* la limite, choisie sur le déroulé SANS limite pour la poser à une frontière d'élément (ou au hasard) */
    outcome_t o;
    run(&s, &o);
    uint32_t total = 0;
    for (unsigned i = 0; i < s.n; i++)
        total = o.size[i];
    uint32_t limit = SANS_LIMITE;
    const uint32_t cls = fz_below(&r, 100);
    if (cls < 25) {
        limit = SANS_LIMITE;
    } else if (cls < 90) {
        const uint32_t c = o.size[fz_below(&r, s.n)];
        limit = c + (uint32_t)fz_below(&r, 3) - 1u;
        if (c == 0)
            limit = fz_below(&r, 2);
    } else if (cls < 96) {
        limit = fz_below(&r, total + 17u);
    } else {
        limit = fz_below(&r, 41);
    }
    free(o.bytes);
    s.limit = limit;
    ser(&s, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"flux", oracle, cas};
    return diff_main(argc, argv, &m);
}
