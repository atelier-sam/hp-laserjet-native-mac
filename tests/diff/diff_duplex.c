/* Aide du différentiel pour `duplex` : m12w_duplex_plan_len et m12w_duplex_plan du vrai C (src/duplex.c), l'ordre d'émission du
 * recto-verso manuel (paires à rebours, PAUSE, impaires ; la page blanche d'un nombre impair a l'indice `pages` et part la première).
 *
 * Entrée : u32 op, puis
 *   0 PLAN_LEN : u32 haut, u32 bas (le nombre de pages, 64 bits)
 *   1 PLAN     : u32 haut, u32 bas (pages), u32 mode du plafond, u32 valeur, u32 drapeaux
 *      mode 0 : plafond = plan_len(pages) (juste assez) ; 1 : plan_len - 1 ; 2 : 0 ; 3 : la valeur donnée ; 4 : plan_len + 3
 *      drapeaux : bit 0 = `order` NULL, bit 1 = `count` NULL
 * Sortie : PLAN_LEN : u32 haut, u32 bas. PLAN : u32 code ; s'il vaut M12W_OK : u32 nombre d'entrées, puis chacune sur 32 bits (la
 * PAUSE est 0xFFFFFFFF ; aucun indice d'une page ne s'en approche : le plan a au plus 100 003 entrées).
 *
 * Deux propriétés du C que l'aide VÉRIFIE elle-même (elle s'arrête sur une faute, ce n'est pas une sortie à comparer) : une
 * demande refusée n'écrit pas un octet dans `order`, et une demande acceptée n'écrit pas au-delà de `cap` (un octet de garde suit).
 *
 * Hors du champ de ce banc, par construction : les pointeurs nuls (`order`, `count`) n'existent pas côté Rust, où le résultat est un
 * vecteur. Ils sont JOUÉS ici (le C rend M12W_E_ARG) et xtask vérifie ce code sans appeler le Rust ; ils restent gardés par
 * tests/unit/test_duplex.c.
 *
 * Corpus : un PLAN écrit à la main (les nombres de pages 0 à 11, autour de 100, 10 000 (le plafond du spool), 2^31, 2^32, 2^63,
 * SIZE_MAX - 3 à SIZE_MAX, avec chaque mode de plafond), puis un tirage à graine fixe. */
#include "diff.h"
#include "duplex.h"

enum { OP_PLAN_LEN = 0, OP_PLAN = 1 };

#define PLAN_CAP_MAX ((size_t)1u << 20) /* au-delà, on n'alloue pas : l'aide ne reçoit jamais un plafond que le C peut remplir */
#define GARDE 0xA5A5A5A5A5A5A5A5ull

static void put64(dbuf *b, uint64_t v)
{
    dbuf_u32(b, (uint32_t)(v >> 32));
    dbuf_u32(b, (uint32_t)v);
}

static uint64_t get64(dcur *c)
{
    const uint64_t hi = dcur_u32(c);
    return (hi << 32) | dcur_u32(c);
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t op = dcur_u32(&c);
    const size_t pages = (size_t)get64(&c);
    if (op == OP_PLAN_LEN) {
        dcur_fin(&c);
        put64(out, (uint64_t)m12w_duplex_plan_len(pages));
        return;
    }
    if (op != OP_PLAN)
        diff_die("op de duplex inconnue");
    const uint32_t mode = dcur_u32(&c), value = dcur_u32(&c), flags = dcur_u32(&c);
    dcur_fin(&c);
    const size_t len = m12w_duplex_plan_len(pages);
    size_t cap = 0;
    switch (mode) {
    case 0:
        cap = len;
        break;
    case 1:
        cap = len == 0 ? 0 : len - 1u;
        break;
    case 2:
        cap = 0;
        break;
    case 3:
        cap = value;
        break;
    case 4:
        cap = len + 3u;
        break;
    default:
        diff_die("mode de plafond inconnu");
    }
    if (cap > PLAN_CAP_MAX)
        diff_die("plafond démesuré : l'aide ne peut pas le remplir");
    /* cap + 1 cases : la dernière est une garde qu'aucun appel ne doit toucher */
    size_t *order = malloc((cap + 1u) * sizeof *order);
    if (order == NULL)
        diff_die("mémoire insuffisante");
    for (size_t i = 0; i <= cap; i++)
        order[i] = (size_t)GARDE;
    size_t count = (size_t)GARDE;
    const m12w_err e = m12w_duplex_plan(pages, (flags & 1u) != 0 ? NULL : order, cap, (flags & 2u) != 0 ? NULL : &count);
    if (order[cap] != (size_t)GARDE)
        diff_die("m12w_duplex_plan a écrit au-delà du plafond");
    dbuf_u32(out, (uint32_t)e);
    if (e == M12W_OK) {
        if (count > cap)
            diff_die("m12w_duplex_plan annonce plus d'entrées que le plafond");
        dbuf_u32(out, (uint32_t)count);
        for (size_t i = 0; i < count; i++)
            dbuf_u32(out, order[i] == M12W_DUPLEX_PAUSE ? 0xFFFFFFFFu : (uint32_t)order[i]);
        for (size_t i = count; i < cap; i++)
            if (order[i] != (size_t)GARDE)
                diff_die("m12w_duplex_plan a écrit après la dernière entrée annoncée");
    } else {
        for (size_t i = 0; i <= cap; i++)
            if (order[i] != (size_t)GARDE)
                diff_die("m12w_duplex_plan a écrit dans `order` malgré son refus");
        if ((flags & 2u) == 0 && count != (size_t)GARDE)
            diff_die("m12w_duplex_plan a écrit `count` malgré son refus");
    }
    free(order);
}

/* ---- le plan à la main ---- */

static diff_plan plan;

static void add(uint64_t pages, uint32_t mode, uint32_t value, uint32_t flags, uint32_t op)
{
    diff_item *it = diff_plan_add(&plan);
    it->v[0] = op;
    it->v[1] = (uint32_t)(pages >> 32);
    it->v[2] = (uint32_t)pages;
    it->v[3] = mode;
    it->v[4] = value;
    it->v[5] = flags;
}

static void emit(const diff_item *it, dbuf *in)
{
    dbuf_u32(in, it->v[0]);
    dbuf_u32(in, it->v[1]);
    dbuf_u32(in, it->v[2]);
    if (it->v[0] == OP_PLAN) {
        /* Un plafond que l'aide ne peut pas remplir n'est jamais donné : pour un nombre de pages dont le plan ne tient pas dans la
         * mémoire, le plafond « juste assez » devient 0 (le C refuse, RANGE, sans rien écrire : c'est ce qui est comparé). */
        uint32_t mode = it->v[3];
        const size_t len = m12w_duplex_plan_len((size_t)(((uint64_t)it->v[1] << 32) | it->v[2]));
        if (mode != 3u && len > PLAN_CAP_MAX)
            mode = 2;
        dbuf_u32(in, mode);
        dbuf_u32(in, it->v[4]);
        dbuf_u32(in, it->v[5]);
    }
}

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    static const uint64_t PAGES[] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 98, 99, 100, 101, 102, 9998, 9999, 10000, 10001, 10002, 10003,
                                     65535, 65536, 65537, 99997, 99998, 99999, 100000, 0x7FFFFFFFull, 0x80000000ull, 0xFFFFFFFFull,
                                     0x100000000ull, 0x100000001ull, 0x7FFFFFFFFFFFFFFFull, 0x8000000000000000ull, UINT64_MAX - 5u,
                                     UINT64_MAX - 4u, UINT64_MAX - 3u, UINT64_MAX - 2u, UINT64_MAX - 1u, UINT64_MAX};
    for (unsigned i = 0; i < sizeof PAGES / sizeof PAGES[0]; i++) {
        add(PAGES[i], 0, 0, 0, OP_PLAN_LEN);
        for (uint32_t mode = 0; mode <= 4; mode++) {
            if (mode == 3) {
                static const uint32_t VALUES[] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 100, 10002, 10003, 10004, 100003};
                for (unsigned v = 0; v < sizeof VALUES / sizeof VALUES[0]; v++)
                    add(PAGES[i], 3, VALUES[v], 0, OP_PLAN);
            } else {
                add(PAGES[i], mode, 0, 0, OP_PLAN);
            }
        }
        add(PAGES[i], 0, 0, 1, OP_PLAN); /* order NULL */
        add(PAGES[i], 0, 0, 2, OP_PLAN); /* count NULL */
        add(PAGES[i], 0, 0, 3, OP_PLAN); /* les deux */
        add(PAGES[i], 2, 0, 1, OP_PLAN); /* order NULL ET plafond 0 : l'ordre des refus */
    }
    /* chaque nombre de pages de 0 à 40 avec chaque plafond de 0 à 45 : toutes les frontières de l'écriture */
    for (uint32_t pages = 0; pages <= 40; pages++)
        for (uint32_t cap = 0; cap <= 45; cap++)
            add(pages, 3, cap, 0, OP_PLAN);
}

/* ---- le tirage ---- */

static uint64_t draw_pages(fz_rng *r)
{
    const uint32_t cls = fz_below(r, 1000);
    if (cls < 700)
        return fz_below(r, 41);
    if (cls < 900)
        return fz_below(r, 400);
    if (cls < 940)
        return 9990u + fz_below(r, 25);
    if (cls < 960)
        return fz_below(r, 100001);
    if (cls < 975)
        return UINT64_MAX - fz_below(r, 6);
    if (cls < 990) {
        const unsigned k = 31u + fz_below(r, 33);
        return (uint64_t)1 << k;
    }
    return fz_next(r);
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    build_plan();
    if (idx < plan.n) {
        emit(&plan.p[idx], in);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    diff_item it;
    memset(&it, 0, sizeof it);
    uint64_t pages = draw_pages(&r);
    if (fz_chance(&r, 20) && pages > 1 && pages < UINT64_MAX)
        pages += fz_chance(&r, 50) ? 1u : (uint64_t)-1; /* au voisin */
    it.v[0] = fz_chance(&r, 10) ? OP_PLAN_LEN : OP_PLAN;
    it.v[1] = (uint32_t)(pages >> 32);
    it.v[2] = (uint32_t)pages;
    it.v[3] = fz_below(&r, 5);
    it.v[4] = fz_chance(&r, 70) ? fz_below(&r, 50) : fz_below(&r, 100010);
    it.v[5] = fz_chance(&r, 6) ? fz_below(&r, 4) : 0u;
    emit(&it, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"duplex", oracle, cas};
    return diff_main(argc, argv, &m);
}
