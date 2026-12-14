/* Aide du différentiel pour `spool` : la réserve bornée de pages encodées du recto-verso manuel (src/spool.c), jouée par un SCRIPT d'appels
 * sur le vrai C.
 *
 * Entrée : u32 plafond de pages, u32 haut + u32 bas du plafond d'octets, u32 nombre d'appels, puis chaque appel :
 *   0 ADD : u32 haut + u32 bas de la longueur, u32 graine, u32 mode (0 = de vraies données, 1 = un pointeur qui ne doit jamais être
 *           lu, 2 = un pointeur nul)
 *   1 GET : u32 haut + u32 bas de l'indice
 * Les données d'une page sont un motif reproductible de leur graine et de leur longueur : octet i = graine + 131 i + (i >> 8) (sur 8
 * bits). Le mode 1 n'est donné qu'avec une longueur SUPÉRIEURE au plafond d'octets, que le C refuse (RANGE) avant de toucher aux
 * données : lire ce pointeur serait une faute, et l'aide plante dessus.
 * Sortie : après chaque appel, u32 code (ADD : le m12w_err ; GET : 0 = page rendue, 1 = NULL) puis, pour un GET réussi, la longueur
 * (u32 haut, bas) et le hachage FNV-1a 64 bits de la page (u32 haut, bas) ; puis, toujours, u32 `count`, u64 `bytes` (haut, bas).
 * À la fin du script : pour chaque page stockée (dans l'ordre), longueur (haut, bas) et hachage (haut, bas), puis le tableau n'a pas
 * d'autre trace : le C est libéré (m12w_spool_free) dans l'aide, ce que valgrind ou ASan verrait.
 *
 * Hors du champ de ce banc, par construction : `s == NULL` et `data == NULL` (le Rust reçoit une page, jamais un pointeur) ; ils sont
 * JOUÉS ici (mode 2 : le C rend M12W_E_ARG) et xtask vérifie ce code sans appeler le Rust ; ils restent gardés par
 * tests/unit/test_spool.c. M12W_E_NOMEM (malloc qui échoue) n'est pas reproductible de façon déterministe ; il est gardé par le même fichier.
 *
 * Corpus : un PLAN de scripts écrits à la main avec les plafonds RÉELS (10 000 pages ; 256 Mio : deux pages de 128 Mio puis un octet)
 * puis des plafonds MINUSCULES (1 à 5 pages, 1 à 64 octets) qui touchent chaque frontière ; ensuite un tirage à graine fixe. */
#include "diff.h"
#include "spool.h"

enum { K_ADD = 0, K_GET = 1 };
enum { M_REAL = 0, M_FAKE = 1, M_NULL = 2 };

#define PAGE_REEL_MAX ((uint64_t)136u << 20) /* au-delà : l'aide ne fabrique pas la page */

static uint64_t get64(dcur *c)
{
    const uint64_t hi = dcur_u32(c);
    return (hi << 32) | dcur_u32(c);
}

static void put64(dbuf *b, uint64_t v)
{
    dbuf_u32(b, (uint32_t)(v >> 32));
    dbuf_u32(b, (uint32_t)v);
}

static uint64_t fnv1a(const uint8_t *p, size_t n)
{
    uint64_t h = 0xCBF29CE484222325ull;
    for (size_t i = 0; i < n; i++)
        h = (h ^ p[i]) * 0x100000001B3ull;
    return h;
}

static void pattern(uint8_t *p, size_t n, uint32_t seed)
{
    for (size_t i = 0; i < n; i++)
        p[i] = (uint8_t)(seed + 131u * (uint32_t)i + (uint32_t)(i >> 8));
}

static void put_state(dbuf *out, const m12w_spool *s)
{
    dbuf_u32(out, (uint32_t)s->count);
    put64(out, (uint64_t)s->bytes);
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t max_pages = dcur_u32(&c);
    const uint64_t max_bytes = get64(&c);
    const uint32_t nops = dcur_u32(&c);
    m12w_spool sp;
    m12w_spool_init(&sp, max_pages, (size_t)max_bytes);
    for (uint32_t k = 0; k < nops; k++) {
        const uint32_t kind = dcur_u32(&c);
        if (kind == K_ADD) {
            const uint64_t len = get64(&c);
            const uint32_t seed = dcur_u32(&c), mode = dcur_u32(&c);
            uint8_t *data = NULL;
            m12w_err e;
            if (mode == M_REAL) {
                if (len > PAGE_REEL_MAX)
                    diff_die("page réelle démesurée : l'aide ne la fabrique pas");
                data = malloc(len != 0 ? (size_t)len : 1u);
                if (data == NULL)
                    diff_die("mémoire insuffisante");
                pattern(data, (size_t)len, seed);
                e = m12w_spool_add(&sp, data, (size_t)len);
            } else if (mode == M_FAKE) {
                if (len <= max_bytes)
                    diff_die("pointeur interdit donné avec une longueur que le C peut lire");
                e = m12w_spool_add(&sp, (const uint8_t *)(uintptr_t)0x1000u, (size_t)len);
            } else {
                e = m12w_spool_add(&sp, NULL, (size_t)len);
            }
            free(data);
            dbuf_u32(out, (uint32_t)e);
        } else if (kind == K_GET) {
            const uint64_t idx = get64(&c);
            const m12w_spool_page *pg = m12w_spool_get(&sp, (size_t)idx);
            dbuf_u32(out, pg != NULL ? 0u : 1u);
            if (pg != NULL) {
                put64(out, (uint64_t)pg->len);
                put64(out, fnv1a(pg->data, pg->len));
            }
        } else {
            diff_die("appel de spool inconnu");
        }
        put_state(out, &sp);
    }
    dcur_fin(&c);
    for (size_t i = 0; i < sp.count; i++) {
        put64(out, (uint64_t)sp.pages[i].len);
        put64(out, fnv1a(sp.pages[i].data, sp.pages[i].len));
    }
    m12w_spool_free(&sp);
}

/* ---- le script en construction ---- */

typedef struct {
    uint32_t max_pages;
    uint64_t max_bytes;
    dbuf ops;
    uint32_t n;
} script_t;

static void s_begin(script_t *s, uint32_t max_pages, uint64_t max_bytes)
{
    s->max_pages = max_pages;
    s->max_bytes = max_bytes;
    memset(&s->ops, 0, sizeof s->ops);
    s->n = 0;
}

static void s_add(script_t *s, uint64_t len, uint32_t seed, uint32_t mode)
{
    dbuf_u32(&s->ops, K_ADD);
    put64(&s->ops, len);
    dbuf_u32(&s->ops, seed);
    dbuf_u32(&s->ops, mode);
    s->n++;
}

static void s_get(script_t *s, uint64_t idx)
{
    dbuf_u32(&s->ops, K_GET);
    put64(&s->ops, idx);
    s->n++;
}

static void s_emit(script_t *s, dbuf *in)
{
    dbuf_u32(in, s->max_pages);
    put64(in, s->max_bytes);
    dbuf_u32(in, s->n);
    dbuf_put(in, s->ops.p, s->ops.len);
    free(s->ops.p);
}

/* ---- le plan à la main ---- */

static void hand_script(uint32_t id, dbuf *in)
{
    script_t s;
    const uint64_t REAL_BYTES = (uint64_t)M12W_SPOOL_BYTES_MAX;
    switch (id) {
    case 0: /* plafonds réels, quelques pages de tailles diverses, relues */
        s_begin(&s, M12W_SPOOL_PAGES_MAX, REAL_BYTES);
        s_add(&s, 1, 1, M_REAL);
        s_add(&s, 4096, 2, M_REAL);
        s_add(&s, 100000, 3, M_REAL);
        s_add(&s, 2, 4, M_REAL);
        for (uint64_t i = 0; i < 6; i++)
            s_get(&s, i);
        s_get(&s, UINT64_MAX);
        break;
    case 1: /* plafonds réels : longueur nulle (ARG), pointeur nul (ARG), valeurs absurdes (RANGE sans toucher aux données) */
        s_begin(&s, M12W_SPOOL_PAGES_MAX, REAL_BYTES);
        s_add(&s, 0, 0, M_REAL);
        s_add(&s, 5, 0, M_NULL);
        s_add(&s, 0, 0, M_NULL);
        s_add(&s, REAL_BYTES + 1u, 0, M_FAKE);
        s_add(&s, REAL_BYTES * 2u, 0, M_FAKE);
        s_add(&s, UINT64_MAX, 0, M_FAKE);
        s_add(&s, (uint64_t)1 << 63, 0, M_FAKE);
        s_add(&s, 7, 9, M_REAL);
        s_get(&s, 0);
        break;
    case 2: /* 256 Mio exactement en deux pages, puis un octet de trop */
        s_begin(&s, M12W_SPOOL_PAGES_MAX, REAL_BYTES);
        s_add(&s, REAL_BYTES / 2u, 11, M_REAL);
        s_add(&s, REAL_BYTES / 2u, 12, M_REAL);
        s_add(&s, 1, 13, M_REAL);
        s_add(&s, REAL_BYTES + 1u, 0, M_FAKE);
        s_get(&s, 1);
        break;
    case 3: /* trois pages de 64 Mio, une de 64 Mio moins un octet : un octet sous le plafond ; puis 1 octet (le plafond), puis 1 de trop */
        s_begin(&s, M12W_SPOOL_PAGES_MAX, REAL_BYTES);
        s_add(&s, REAL_BYTES / 4u, 21, M_REAL);
        s_add(&s, REAL_BYTES / 4u, 22, M_REAL);
        s_add(&s, REAL_BYTES / 4u, 23, M_REAL);
        s_add(&s, REAL_BYTES / 4u - 1u, 24, M_REAL);
        s_add(&s, 1, 25, M_REAL);
        s_add(&s, 1, 26, M_REAL);
        s_get(&s, 3);
        s_get(&s, 4);
        s_get(&s, 5);
        break;
    case 4: { /* 10 000 pages d'un octet, puis la 10 001e */
        s_begin(&s, M12W_SPOOL_PAGES_MAX, REAL_BYTES);
        for (uint32_t i = 0; i < M12W_SPOOL_PAGES_MAX + 2u; i++)
            s_add(&s, 1, i, M_REAL);
        s_get(&s, 0);
        s_get(&s, M12W_SPOOL_PAGES_MAX - 1u);
        s_get(&s, M12W_SPOOL_PAGES_MAX);
        break;
    }
    case 5: /* le plafond de pages est atteint ; une longueur nulle est quand même ARG avant RANGE */
        s_begin(&s, 2, REAL_BYTES);
        s_add(&s, 3, 1, M_REAL);
        s_add(&s, 3, 2, M_REAL);
        s_add(&s, 0, 0, M_REAL);
        s_add(&s, 3, 3, M_REAL);
        s_add(&s, 5, 0, M_NULL);
        break;
    default: {
        /* plafonds MINUSCULES : id - 6 numérote (pages, octets, schéma) */
        const uint32_t k = id - 6u;
        static const uint32_t PAGES[] = {0, 1, 2, 3, 5};
        static const uint64_t BYTES[] = {0, 1, 2, 8, 64};
        s_begin(&s, PAGES[k % 5u], BYTES[(k / 5u) % 5u]);
        const uint32_t scheme = k / 25u;
        static const uint64_t LENS[][8] = {{1, 1, 1, 1, 1, 1, 1, 1}, {2, 3, 1, 0, 4, 8, 1, 64}, {64, 1, 64, 1, 0, 65, 2, 7}};
        for (unsigned i = 0; i < 8; i++) {
            const uint64_t len = LENS[scheme % 3u][i];
            s_add(&s, len, k * 8u + i, len > s.max_bytes ? M_FAKE : M_REAL);
            s_get(&s, i);
        }
        s_get(&s, 8);
        break;
    }
    }
    s_emit(&s, in);
}

/* 6 scripts réels + 25 combinaisons de plafonds minuscules × 3 schémas = 81 : le nombre total est N_HAND. */
#define N_HAND (6u + 25u * 3u)

/* ---- le tirage ---- */

/* Le tirage ne fabrique pas de grosse page (c'est le travail des scripts à la main, qui jouent les 256 Mio) : 200 000 cas doivent tenir en
 * quelques secondes. Le cas « juste ce qui reste » des plafonds réels est donc ramené sous cette taille. */
#define TIRAGE_PAGE_MAX 4096u

static void gen_len(fz_rng *r, uint64_t max_bytes, uint64_t remaining, int tiny, uint64_t *len, uint32_t *mode)
{
    *mode = M_REAL;
    const uint32_t cls = fz_below(r, 100);
    if (cls < 8) {
        *len = 0;
    } else if (cls < 50) {
        *len = 1u + fz_below(r, tiny ? 24u : 64u);
    } else if (cls < 70) {
        *len = tiny ? 1u + fz_below(r, 80u) : 1u + fz_below(r, TIRAGE_PAGE_MAX);
    } else if (cls < 82) {
        *len = remaining != 0 ? 1u + (fz_next(r) % remaining) : 1u; /* de quoi remplir de près */
        if (*len > TIRAGE_PAGE_MAX)
            *len = 1u + fz_below(r, TIRAGE_PAGE_MAX);
    } else if (cls < 90) {
        *len = remaining; /* juste ce qui reste */
        if (*len > TIRAGE_PAGE_MAX)
            *len = 1u + fz_below(r, TIRAGE_PAGE_MAX);
    } else if (cls < 94) {
        *len = remaining + 1u;
        if (*len > TIRAGE_PAGE_MAX)
            *len = 1u + fz_below(r, TIRAGE_PAGE_MAX);
    } else {
        static const uint64_t ABSURD[] = {UINT64_MAX, UINT64_MAX - 1u, (uint64_t)1 << 63, (uint64_t)1 << 40, (uint64_t)1 << 32};
        *len = ABSURD[fz_below(r, 5)];
        if (*len > max_bytes)
            *mode = M_FAKE;
    }
    if (*mode == M_REAL && *len > max_bytes) {
        /* un « trop long » réel : une vraie page de max_bytes + 1 octets est trop grosse pour le plafond réel ; on passe en faux */
        *mode = M_FAKE;
    }
    if (fz_chance(r, 3))
        *mode = M_NULL;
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
    const uint32_t cls = fz_below(&r, 100);
    const int tiny = cls < 55;
    uint32_t max_pages;
    uint64_t max_bytes;
    if (tiny) {
        max_pages = fz_chance(&r, 5) ? 0u : 1u + fz_below(&r, 6);
        max_bytes = fz_chance(&r, 5) ? 0u : 1u + fz_below(&r, 64);
    } else if (cls < 90) {
        max_pages = 3u + fz_below(&r, 20);
        max_bytes = 100u + fz_below(&r, 5000);
    } else {
        max_pages = M12W_SPOOL_PAGES_MAX;
        max_bytes = (uint64_t)M12W_SPOOL_BYTES_MAX;
    }
    s_begin(&s, max_pages, max_bytes);
    const unsigned nops = 1u + fz_below(&r, 20);
    uint64_t used = 0;
    uint32_t stored = 0;
    for (unsigned i = 0; i < nops; i++) {
        if (fz_chance(&r, 30)) {
            const uint32_t pick = fz_below(&r, 10);
            s_get(&s, pick < 7 ? fz_below(&r, stored + 2u) : (pick < 9 ? stored : UINT64_MAX - fz_below(&r, 3)));
            continue;
        }
        uint64_t len;
        uint32_t mode;
        gen_len(&r, max_bytes, max_bytes > used ? max_bytes - used : 0u, tiny || max_bytes < 100000u, &len, &mode);
        s_add(&s, len, (uint32_t)fz_next(&r), mode);
        /* le modèle de ce qui sera stocké, pour placer les longueurs suivantes ; si le C refuse, l'écart n'a pas d'importance */
        if (mode == M_REAL && len != 0 && stored < max_pages && len <= max_bytes - used) {
            used += len;
            stored++;
        }
    }
    s_emit(&s, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"spool", oracle, cas};
    return diff_main(argc, argv, &m);
}
