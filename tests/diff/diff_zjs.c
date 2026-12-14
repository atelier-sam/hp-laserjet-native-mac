/* Aide du différentiel pour `zjs` : la sérialisation ZjStream du vrai C (src/zjs.c) ET le tampon plafonné qu'elle remplit
 * (src/buf.c), joués sur un tampon dont le PLAFOND est choisi par le cas.
 *
 * POURQUOI le plafond est une entrée : « refuser au même octet » est la promesse du tampon (un chunk coupé en deux par un plafond
 * est une page jamais livrée). Un plafond choisi PILE sur un octet de la sortie, ou un octet avant, dit si le Rust écrit les mêmes
 * morceaux dans le même ordre que le C : un seul `reserve` en tête de chunk échouerait ailleurs.
 *
 * Entrée : u32 op, u32 max (plafond du tampon, en octets), u32 prefix (octets 0x5A écrits d'abord, pour que l'écriture ne
 * commence pas à zéro), puis selon `op` :
 *   0 SIGNATURE : rien
 *   1 CHUNK     : u32 type, u32 nitems, puis nitems x (u32 type d'item, u32 valeur) ; un type d'item tient sur 16 bits
 *   2 PAYLOAD   : u32 type, champ données (zjs_put_payload_chunk : la longueur du champ est `len`)
 *   3 BID       : champ données (zjs_put_bid)
 *   4 BUF       : u32 nops, puis nops x (u32 genre, puis un champ pour 0 APPEND, un u32 pour 1 U16BE et 2 U32BE) ; le tampon seul
 * Sortie : u32 code ; u32 rang de l'opération qui a échoué (0 hors BUF ; pour BUF, nops s'il n'y en a pas) ; champ : les octets
 * du tampon APRÈS l'appel, c'est-à-dire ce qui a été écrit avant l'échec s'il y en a un.
 *
 * Hors du champ de ce banc, par construction (un pointeur nul ou une longueur qui ne tient pas dans une tranche n'existent pas
 * côté Rust) : `M12W_E_ARG` pour `items == NULL` avec nitems > 0, pour `data == NULL` avec len > 0, et pour `p == NULL` dans
 * m12w_buf_append. Ils restent gardés par tests/unit/test_zjs.c et test_buf.c (aucun test C n'est supprimé).
 *
 * Corpus : un PLAN écrit à la main (chaque forme de chunk, chaque longueur de BID autour de 4, 65 536 et 131 072, des plafonds sur
 * CHAQUE octet des premiers chunks et de part et d'autre des frontières de chunk), puis un tirage à graine fixe dont le plafond
 * est tiré autour de la taille que le C écrit sans plafond (mesurée par l'oracle lui-même). */
#include "diff.h"
#include "zjs.h"

enum { OP_SIG = 0, OP_CHUNK = 1, OP_PAYLOAD = 2, OP_BID = 3, OP_BUF = 4 };
enum { K_APPEND = 0, K_U16 = 1, K_U32 = 2 };

#define PREFIX_MAX 4096u
#define NITEMS_MAX 4096u
#define NOPS_MAX 65536u
#define SANS_PLAFOND 0xFFFFFFFFu
#define OCTET_PREFIXE 0x5Au

/* ---- l'oracle ---- */

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t op = dcur_u32(&c), max = dcur_u32(&c), prefix = dcur_u32(&c);
    if (prefix > PREFIX_MAX)
        diff_die("préfixe démesuré");
    m12w_buf b;
    m12w_buf_init(&b, max);
    m12w_err e = M12W_OK;
    uint32_t rang = 0;
    if (prefix != 0) {
        uint8_t pre[PREFIX_MAX];
        memset(pre, OCTET_PREFIXE, prefix);
        e = m12w_buf_append(&b, pre, prefix);
    }
    switch (op) {
    case OP_SIG:
        dcur_fin(&c);
        if (e == M12W_OK)
            e = zjs_put_signature(&b);
        break;
    case OP_CHUNK: {
        const uint32_t type = dcur_u32(&c), nitems = dcur_u32(&c);
        if (nitems > NITEMS_MAX)
            diff_die("trop d'items");
        zjs_item *items = malloc(((size_t)nitems + 1u) * sizeof *items);
        if (items == NULL)
            diff_die("mémoire insuffisante");
        for (uint32_t i = 0; i < nitems; i++) {
            const uint32_t t = dcur_u32(&c);
            if (t > 0xFFFFu)
                diff_die("type d'item hors de 16 bits");
            items[i].type = (uint16_t)t;
            items[i].value = dcur_u32(&c);
        }
        dcur_fin(&c);
        if (e == M12W_OK)
            e = zjs_put_chunk(&b, type, items, nitems);
        free(items);
        break;
    }
    case OP_PAYLOAD: {
        const uint32_t type = dcur_u32(&c);
        size_t len;
        const uint8_t *data = dcur_champ(&c, &len);
        dcur_fin(&c);
        /* `data` d'un champ vide pointe quelque part de valide dans l'enregistrement : jamais NULL, comme côté Rust (une tranche) */
        if (e == M12W_OK)
            e = zjs_put_payload_chunk(&b, type, data, len);
        break;
    }
    case OP_BID: {
        size_t len;
        const uint8_t *data = dcur_champ(&c, &len);
        dcur_fin(&c);
        if (e == M12W_OK)
            e = zjs_put_bid(&b, data, len);
        break;
    }
    case OP_BUF: {
        const uint32_t nops = dcur_u32(&c);
        if (nops > NOPS_MAX)
            diff_die("trop d'opérations");
        rang = nops;
        for (uint32_t i = 0; i < nops; i++) {
            const uint32_t kind = dcur_u32(&c);
            m12w_err f = M12W_OK;
            if (kind == K_APPEND) {
                size_t len;
                const uint8_t *data = dcur_champ(&c, &len);
                if (e == M12W_OK)
                    f = m12w_buf_append(&b, data, len);
            } else if (kind == K_U16 || kind == K_U32) {
                const uint32_t v = dcur_u32(&c);
                if (kind == K_U16 && v > 0xFFFFu)
                    diff_die("valeur de 16 bits hors limites");
                if (e == M12W_OK)
                    f = kind == K_U16 ? m12w_buf_put_u16be(&b, (uint16_t)v) : m12w_buf_put_u32be(&b, v);
            } else {
                diff_die("genre d'opération de tampon inconnu");
            }
            if (e == M12W_OK && f != M12W_OK) {
                e = f;
                rang = i;
            }
        }
        dcur_fin(&c);
        break;
    }
    default:
        diff_die("op de zjs inconnue");
    }
    dbuf_u32(out, (uint32_t)e);
    dbuf_u32(out, rang);
    dbuf_champ(out, b.data, b.len);
    m12w_buf_free(&b);
}

/* ---- l'émission d'une entrée ---- */

/* Une entrée décrite par des entiers (le « plan » : voir diff_item) :
 *   v[0] op, v[1] max, v[2] prefix, v[3..5] paramètres de l'op :
 *   CHUNK   : v[3] type, v[4] nitems, v[5] graine des items
 *   PAYLOAD : v[3] type, v[4] longueur, v[5] graine des octets
 *   BID     : v[4] longueur, v[5] graine des octets
 *   BUF     : v[3] numéro de script */
static const uint32_t ITEM_TYPES[] = {1, 3, 4, 5, 6, 7, 8, 9, 12, 13, 16, 17, 18, 23, 0, 0x0100u, 0x7FFFu, 0xFFFFu};
static const uint32_t ITEM_VALUES[] = {0, 1, 2, 7, 400, 600, 4758, 6828, 0x7FFFFFFFu, 0x80000000u, 0xFFFFFFFEu, 0xFFFFFFFFu};
#define N_ITEM_TYPES (sizeof ITEM_TYPES / sizeof ITEM_TYPES[0])
#define N_ITEM_VALUES (sizeof ITEM_VALUES / sizeof ITEM_VALUES[0])

static void put_head(dbuf *in, const diff_item *it)
{
    dbuf_u32(in, it->v[0]);
    dbuf_u32(in, it->v[1]);
    dbuf_u32(in, it->v[2]);
}

static void put_data(dbuf *in, uint32_t len, uint32_t seed)
{
    uint8_t *d = malloc((size_t)len + 1u);
    if (d == NULL)
        diff_die("mémoire insuffisante");
    diff_fill(d, len, seed, 160u, 0u);
    dbuf_champ(in, d, len);
    free(d);
}

static void put_buf_script(dbuf *in, uint32_t id)
{
    static const char NOTE[] = "ZJS";
    switch (id) {
    case 0: /* un mélange court : toutes les primitives, un ajout vide compris */
        dbuf_u32(in, 17);
        for (unsigned i = 0; i < 8; i++) {
            dbuf_u32(in, K_APPEND);
            dbuf_champ(in, NOTE, 3);
        }
        dbuf_u32(in, K_U16);
        dbuf_u32(in, 0x1234u);
        dbuf_u32(in, K_U32);
        dbuf_u32(in, 0xDEADBEEFu);
        dbuf_u32(in, K_APPEND);
        dbuf_champ(in, NOTE, 0);
        for (unsigned i = 0; i < 6; i++) {
            dbuf_u32(in, K_U16);
            dbuf_u32(in, 0xFFFFu);
        }
        break;
    case 1: /* 3 000 u16 : 6 000 octets, la croissance de la capacité franchit 4 096 */
        dbuf_u32(in, 3000);
        for (unsigned i = 0; i < 3000; i++) {
            dbuf_u32(in, K_U16);
            dbuf_u32(in, i & 0xFFFFu);
        }
        break;
    case 2: /* 4 100 ajouts d'un octet */
        dbuf_u32(in, 4100);
        for (unsigned i = 0; i < 4100; i++) {
            dbuf_u32(in, K_APPEND);
            dbuf_champ(in, NOTE, 1);
        }
        break;
    case 3: { /* un ajout de 4 096 octets, puis un octet, puis un ajout de 8 192 */
        uint8_t big[8192];
        diff_fill(big, sizeof big, 3, 255u, 0u);
        dbuf_u32(in, 3);
        dbuf_u32(in, K_APPEND);
        dbuf_champ(in, big, 4096);
        dbuf_u32(in, K_APPEND);
        dbuf_champ(in, big, 1);
        dbuf_u32(in, K_APPEND);
        dbuf_champ(in, big, 8192);
        break;
    }
    default: /* des u32 : 2 100 x 4 = 8 400 octets, plusieurs doublements de la capacité */
        dbuf_u32(in, 2100);
        for (unsigned i = 0; i < 2100; i++) {
            dbuf_u32(in, K_U32);
            dbuf_u32(in, 0x01020304u * i);
        }
        break;
    }
}
#define N_BUF_SCRIPTS 5u

static void emit(const diff_item *it, dbuf *in)
{
    put_head(in, it);
    switch (it->v[0]) {
    case OP_SIG:
        break;
    case OP_CHUNK: {
        dbuf_u32(in, it->v[3]);
        dbuf_u32(in, it->v[4]);
        fz_rng r;
        fz_seed_case(&r, it->v[5], 0xC4u);
        for (uint32_t i = 0; i < it->v[4]; i++) {
            dbuf_u32(in, ITEM_TYPES[(i + it->v[5]) % N_ITEM_TYPES]);
            dbuf_u32(in, fz_chance(&r, 40) ? ITEM_VALUES[fz_below(&r, (uint32_t)N_ITEM_VALUES)] : (uint32_t)fz_next(&r));
        }
        break;
    }
    case OP_PAYLOAD:
        dbuf_u32(in, it->v[3]);
        put_data(in, it->v[4], it->v[5]);
        break;
    case OP_BID:
        put_data(in, it->v[4], it->v[5]);
        break;
    case OP_BUF:
        put_buf_script(in, it->v[3]);
        break;
    default:
        diff_die("op de plan inconnue");
    }
}

/* L'octet de sortie du C sans plafond : la mesure qui sert à placer les plafonds. */
static uint32_t taille_libre(diff_item it)
{
    it.v[1] = SANS_PLAFOND;
    dbuf in = {0}, out = {0};
    emit(&it, &in);
    oracle(in.p, in.len, &out);
    dcur c = {out.p, out.len, 0};
    (void)dcur_u32(&c);
    (void)dcur_u32(&c);
    size_t n;
    (void)dcur_champ(&c, &n);
    free(in.p);
    free(out.p);
    return (uint32_t)n;
}

/* ---- le plan à la main ---- */

static diff_plan plan;

static void add(uint32_t op, uint32_t max, uint32_t prefix, uint32_t a, uint32_t b, uint32_t c)
{
    diff_item *it = diff_plan_add(&plan);
    it->v[0] = op;
    it->v[1] = max;
    it->v[2] = prefix;
    it->v[3] = a;
    it->v[4] = b;
    it->v[5] = c;
}

/* Les plafonds qui comptent pour une sortie de `base` octets : sans plafond, 0, chaque octet des 40 premiers et des 40 derniers, et
 * les frontières de chunk BID (un chunk plein fait 16 + 65 536 octets) à un octet près. `tout` : chaque octet (sinon seulement les
 * bords : base - 1, base, base + 1, 0, la moitié). */
static void add_plafonds(uint32_t op, uint32_t prefix, uint32_t a, uint32_t b, uint32_t c, int tout)
{
    diff_item probe;
    memset(&probe, 0, sizeof probe);
    probe.v[0] = op;
    probe.v[2] = prefix;
    probe.v[3] = a;
    probe.v[4] = b;
    probe.v[5] = c;
    const uint32_t base = taille_libre(probe);
    add(op, SANS_PLAFOND, prefix, a, b, c);
    if (!tout) {
        add(op, 0, prefix, a, b, c);
        if (base > 0)
            add(op, base - 1u, prefix, a, b, c);
        add(op, base, prefix, a, b, c);
        add(op, base + 1u, prefix, a, b, c);
        add(op, base / 2u, prefix, a, b, c);
        return;
    }
    for (uint32_t m = 0; m <= base + 1u && m <= 40u; m++)
        add(op, m, prefix, a, b, c);
    if (base > 41u)
        for (uint32_t m = base > 40u ? base - 40u : 0u; m <= base + 1u; m++)
            if (m > 40u)
                add(op, m, prefix, a, b, c);
    for (uint32_t k = 1; (uint64_t)k * 65552u < base; k++) {
        const uint32_t fin = prefix + k * 65552u;
        for (int32_t d = -1; d <= 1; d++)
            add(op, (uint32_t)((int64_t)fin + d), prefix, a, b, c);
        for (int32_t d = 15; d <= 17; d++)
            add(op, (uint32_t)((int64_t)fin + d), prefix, a, b, c);
    }
}

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    /* SIGNATURE */
    for (uint32_t pre = 0; pre < 3; pre += 2)
        add_plafonds(OP_SIG, pre, 0, 0, 0, 1);
    /* CHUNK : START_PAGE (type 2) sur tout nombre d'items de 0 à 14 puis autour du plafond de 64 */
    static const uint32_t NITEMS[] = {0, 1, 2, 3, 13, 14, 63, 64, 65, 66, 70};
    for (unsigned k = 0; k < sizeof NITEMS / sizeof NITEMS[0]; k++)
        add_plafonds(OP_CHUNK, 0, 2, NITEMS[k], 7u + k, NITEMS[k] <= 3u || NITEMS[k] == 13u);
    for (uint32_t n = 0; n <= 14; n++)
        add_plafonds(OP_CHUNK, 0, 2, n, 100u + n, 0);
    static const uint32_t TYPES[] = {0, 1, 3, 4, 5, 6, 11, 0xFFFFu, 0x10000u, 0x7FFFFFFFu, 0xFFFFFFFFu};
    for (unsigned k = 0; k < sizeof TYPES / sizeof TYPES[0]; k++) {
        add_plafonds(OP_CHUNK, 0, TYPES[k], 0, 0, 0);
        add_plafonds(OP_CHUNK, 0, TYPES[k], 5, k, 0);
    }
    add_plafonds(OP_CHUNK, 3, 2, 13, 1, 1); /* un préfixe : l'écriture ne part pas de zéro */
    add_plafonds(OP_CHUNK, 4096, 2, 13, 2, 0);
    /* PAYLOAD : la longueur de la charge est la longueur du champ ; multiples de 4 jusqu'à 65 536 */
    static const uint32_t PLEN[] = {0, 1, 2, 3, 4, 5, 8, 19, 20, 21, 24, 65532, 65533, 65535, 65536, 65537, 65540, 131072};
    for (unsigned k = 0; k < sizeof PLEN / sizeof PLEN[0]; k++)
        add_plafonds(OP_PAYLOAD, 0, 4, PLEN[k], k + 1u, PLEN[k] == 4u || PLEN[k] == 20u || PLEN[k] == 24u);
    add_plafonds(OP_PAYLOAD, 0, 0xFFFFFFFFu, 20, 1, 0);
    /* BID : le découpage à 65 536 et le bourrage du dernier chunk */
    static const uint32_t BLEN[] = {0,     1,     2,     3,      4,      5,      6,      7,      8,      9,      12,     100,
                                    65531, 65532, 65533, 65534,  65535,  65536,  65537,  65538,  65539,  65540,  131068, 131069,
                                    131071, 131072, 131073, 131074, 131075, 196608, 196609};
    for (unsigned k = 0; k < sizeof BLEN / sizeof BLEN[0]; k++)
        add_plafonds(OP_BID, 0, 0, BLEN[k], 11u + k, BLEN[k] <= 7u || BLEN[k] == 65536u || BLEN[k] == 65537u || BLEN[k] == 131073u);
    add_plafonds(OP_BID, 5, 0, 70000, 3, 0);
    /* BUF : la capacité du tampon double à partir de 4 096 ; les plafonds autour de chaque total */
    for (uint32_t s = 0; s < N_BUF_SCRIPTS; s++) {
        diff_item probe;
        memset(&probe, 0, sizeof probe);
        probe.v[0] = OP_BUF;
        probe.v[3] = s;
        const uint32_t base = taille_libre(probe);
        add(OP_BUF, SANS_PLAFOND, 0, s, 0, 0);
        static const int32_t D[] = {-4097, -4096, -4095, -2, -1, 0, 1, 2};
        for (unsigned k = 0; k < sizeof D / sizeof D[0]; k++)
            if ((int64_t)base + D[k] >= 0)
                add(OP_BUF, (uint32_t)((int64_t)base + D[k]), 0, s, 0, 0);
        for (uint32_t m = 4094; m <= 4098; m++)
            add(OP_BUF, m, 0, s, 0, 0);
        add(OP_BUF, 8191, 0, s, 0, 0);
        add(OP_BUF, 8192, 0, s, 0, 0);
        add(OP_BUF, 8193, 0, s, 0, 0);
        add(OP_BUF, 0, 0, s, 0, 0);
        add(OP_BUF, 1, 0, s, 0, 0);
    }
    /* un préfixe plus gros que le plafond : l'échec est dans l'écriture du préfixe lui-même */
    add(OP_SIG, 3, 4, 0, 0, 0);
    add(OP_SIG, 0, 1, 0, 0, 0);
}

/* ---- le tirage ---- */

static uint32_t plafond_autour(fz_rng *r, uint32_t base)
{
    const uint32_t how = fz_below(r, 100);
    if (how < 40)
        return SANS_PLAFOND;
    if (how < 70)
        return base == 0 ? 0u : base - 1u + fz_below(r, 3u); /* base - 1, base, base + 1 */
    if (how < 85)
        return base == 0 ? 0u : fz_below(r, base);
    if (how < 95)
        return base + fz_below(r, 64u);
    return fz_interesting(r);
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
    const uint32_t pick = fz_below(&r, 100);
    uint32_t x;
    if (pick < 3) {
        it.v[0] = OP_SIG;
    } else if (pick < 47) {
        it.v[0] = OP_CHUNK;
        static const uint32_t TY[] = {0, 1, 2, 3, 4, 5, 6, 11};
        it.v[3] = fz_chance(&r, 85) ? TY[fz_below(&r, (uint32_t)(sizeof TY / sizeof TY[0]))] : fz_interesting(&r);
        x = fz_below(&r, 100);
        it.v[4] = x < 55 ? 13u : x < 85 ? fz_below(&r, 15u) : x < 97 ? 60u + fz_below(&r, 10u) : fz_below(&r, 200u);
        it.v[5] = (uint32_t)fz_next(&r);
    } else if (pick < 62) {
        it.v[0] = OP_PAYLOAD;
        it.v[3] = fz_chance(&r, 70) ? 4u : (uint32_t)fz_next(&r);
        x = fz_below(&r, 100);
        it.v[4] = x < 45 ? 4u * fz_below(&r, 16u) : x < 65 ? 20u : x < 90 ? fz_below(&r, 64u) : x < 98 ? 4u * fz_below(&r, 2000u) : x < 99 ? 4u * (16380u + fz_below(&r, 6u)) : fz_below(&r, 140000u);
        it.v[5] = (uint32_t)fz_next(&r);
    } else if (pick < 97) {
        it.v[0] = OP_BID;
        x = fz_below(&r, 1000);
        it.v[4] = x < 450 ? fz_below(&r, 40u) : x < 900 ? fz_below(&r, 2000u) : x < 985 ? fz_below(&r, 20000u) : x < 996 ? 65530u + fz_below(&r, 12u) : fz_below(&r, 140000u);
        it.v[5] = (uint32_t)fz_next(&r);
    } else {
        it.v[0] = OP_BUF;
        it.v[3] = fz_chance(&r, 60) ? 0u : fz_below(&r, N_BUF_SCRIPTS);
    }
    it.v[2] = fz_chance(&r, 75) ? 0u : fz_below(&r, 12u);
    it.v[1] = SANS_PLAFOND;
    const uint32_t base = taille_libre(it);
    it.v[1] = plafond_autour(&r, base);
    emit(&it, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"zjs", oracle, cas};
    return diff_main(argc, argv, &m);
}
