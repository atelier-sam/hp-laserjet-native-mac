/* Aide du différentiel pour `tramage` : m12w_halftone_row et m12w_halftone_table du vrai C (src/halftone.c), joués sur une LIGNE de
 * gris, une rangée de tuile et un tampon de sortie de taille choisie.
 *
 * Entrée : u32 op, puis
 *   0 ROW   : u32 mode (cupsCompression : 401, 1, ou toute autre valeur), u32 y, u32 out_bytes, champ gris (la largeur de la ligne
 *             est la LONGUEUR du champ)
 *   1 TABLE : u32 mode
 * Sortie :
 *   ROW   : u32 code (m12w_err), champ : les out_bytes octets de sortie APRÈS l'appel. Ils sont pré-remplis de 0xA5 : un refus
 *           (RANGE si out_bytes < ceil(largeur / 4), ARG si le mode n'a pas de table) doit les laisser INTACTS, et un succès les
 *           mettre à zéro d'abord (le remplissage à droite d'une ligne vaut 0, comme chez HP).
 *   TABLE : u32 présente (0 si le mode n'a pas de table), champ : les 432 octets de la tuile, seuils[y][x][k] en ordre y, x, k
 *           (vide si absente).
 *
 * Hors du champ de ce banc, par construction : `M12W_E_ARG` pour un `gray` ou un `out` nuls (une tranche n'est jamais nulle côté
 * Rust ; tests/unit/test_halftone.c garde ces cas). Un mode sans table donne ARG ici : c'est ce que le C rend quand on passe le
 * NULL de m12w_halftone_table à m12w_halftone_row.
 *
 * Corpus : un PLAN écrit à la main, puis un tirage à graine fixe.
 *   - la période de 12 : y de 0 à 23, des y énormes (2^32 - 1, 2^31) ;
 *   - toutes les largeurs de 0 à 130, puis les frontières 4k - 1, 4k, 4k + 1 (l'octet de sortie se remplit par quarts) et celles des
 *     blocs de 64 pixels (63, 64, 65, 127, 128, 129), la largeur d'un A4 à 600 dpi (4758) et le plafond (20 000) ;
 *   - les valeurs de gris 0, 1, 127, 128, 254, 255, et, pour CHAQUE case de CHAQUE rangée de CHAQUE tuile, chacun des trois seuils
 *     moins un, égal, plus un (le plus petit écart qui change un niveau) ;
 *   - le saut de bloc : une ligne dont tous les pixels valent le plus grand seuil de la rangée (« limite », sautée) et dont un seul,
 *     à chaque position utile autour des frontières de bloc, vaut limite - 1 (pas sauté) ;
 *   - out_bytes à ceil(largeur / 4) moins un, exact, plus un, plus sept, et 0. */
#include "diff.h"
#include "halftone.h"

enum { OP_ROW = 0, OP_TABLE = 1 };
enum { P_CONST, P_RAMP, P_PROBE, P_NOISE, P_SPARSE, P_BLOCK, P_RUNS, N_PATTERNS };

#define OUT_MAX (1u << 22)
#define WIDTH_MAX (1u << 22)
#define GARDE 0xA5u

/* ---- l'oracle ---- */

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t op = dcur_u32(&c);
    if (op == OP_TABLE) {
        const uint32_t mode = dcur_u32(&c);
        dcur_fin(&c);
        m12w_seuils t = m12w_halftone_table(mode);
        dbuf_u32(out, t != NULL ? 1u : 0u);
        dbuf_champ(out, t, t != NULL ? (size_t)M12W_TUILE * M12W_TUILE * 3u : 0u);
        return;
    }
    if (op != OP_ROW)
        diff_die("op de tramage inconnue");
    const uint32_t mode = dcur_u32(&c), y = dcur_u32(&c), out_bytes = dcur_u32(&c);
    size_t gl;
    const uint8_t *gray = dcur_champ(&c, &gl);
    dcur_fin(&c);
    if (out_bytes > OUT_MAX || gl > WIDTH_MAX)
        diff_die("ligne ou sortie démesurée");
    static const uint8_t vide[1] = {0};
    uint8_t *o = malloc((size_t)out_bytes + 1u);
    if (o == NULL)
        diff_die("mémoire insuffisante");
    memset(o, (int)GARDE, out_bytes);
    const m12w_err e = m12w_halftone_row(m12w_halftone_table(mode), y, gl != 0 ? gray : vide, (uint32_t)gl, o, out_bytes);
    dbuf_u32(out, (uint32_t)e);
    dbuf_champ(out, o, out_bytes);
    free(o);
}

/* ---- l'émission d'une entrée ---- */

/* Un cas ROW du plan : v[0] op, v[1] mode, v[2] y, v[3] largeur, v[4] out_bytes, v[5] motif, v[6] et v[7] paramètres du motif :
 *   CONST  : v[6] la valeur         RAMP  : v[6] départ, v[7] pas       NOISE : v[6] graine
 *   PROBE  : v[6] k (0..2), v[7] 0 / 1 / 2 pour seuil - 1 / seuil / seuil + 1
 *   SPARSE : v[6] graine, v[7] pour cent de pixels sombres (le reste vaut 255)
 *   BLOCK  : v[6] position du pixel singulier, v[7] 0 : limite - 1 parmi des limite / 1 : tout limite / 2 : tout limite - 1
 *   RUNS   : v[6] graine (des plages de 1 à 80 pixels, alternativement sombres et blanches : du texte) */
static unsigned limite_de(uint32_t mode, uint32_t y)
{
    m12w_seuils t = m12w_halftone_table(mode);
    if (t == NULL)
        return 255u;
    unsigned lim = 0;
    for (unsigned x = 0; x < M12W_TUILE; x++)
        for (unsigned k = 0; k < 3; k++)
            lim = t[y % M12W_TUILE][x][k] > lim ? t[y % M12W_TUILE][x][k] : lim;
    return lim;
}

static uint8_t clamp8(int v)
{
    return (uint8_t)(v < 0 ? 0 : v > 255 ? 255 : v);
}

static void make_gray(const diff_item *it, uint8_t *g)
{
    const uint32_t mode = it->v[1], y = it->v[2], w = it->v[3], a = it->v[6], b = it->v[7];
    fz_rng r;
    fz_seed_case(&r, a, 0x6A7u);
    switch (it->v[5]) {
    case P_CONST:
        memset(g, (int)(a & 0xFFu), w);
        break;
    case P_RAMP:
        for (uint32_t x = 0; x < w; x++)
            g[x] = (uint8_t)((a + b * x) & 0xFFu);
        break;
    case P_PROBE: {
        m12w_seuils t = m12w_halftone_table(mode);
        for (uint32_t x = 0; x < w; x++) {
            const int s = t != NULL ? t[y % M12W_TUILE][x % M12W_TUILE][a % 3u] : 128;
            g[x] = clamp8(s + (int)b - 1);
        }
        break;
    }
    case P_NOISE:
        for (uint32_t x = 0; x < w; x++)
            g[x] = (uint8_t)fz_next(&r);
        break;
    case P_SPARSE:
        for (uint32_t x = 0; x < w; x++)
            g[x] = fz_chance(&r, b) ? (uint8_t)fz_next(&r) : 255u;
        break;
    case P_BLOCK: {
        const unsigned lim = limite_de(mode, y);
        const uint8_t base = b == 2 ? clamp8((int)lim - 1) : clamp8((int)lim);
        memset(g, base, w);
        if (b == 0 && a < w)
            g[a] = clamp8((int)lim - 1);
        break;
    }
    default: { /* RUNS */
        uint32_t x = 0;
        int sombre = 1;
        while (x < w) {
            uint32_t run = 1u + fz_below(&r, 80u);
            if (run > w - x)
                run = w - x;
            for (uint32_t i = 0; i < run; i++)
                g[x + i] = sombre ? (uint8_t)fz_below(&r, 128u) : 255u;
            x += run;
            sombre = !sombre;
        }
        break;
    }
    }
}

static void emit(const diff_item *it, dbuf *in)
{
    dbuf_u32(in, it->v[0]);
    if (it->v[0] == OP_TABLE) {
        dbuf_u32(in, it->v[1]);
        return;
    }
    dbuf_u32(in, it->v[1]);
    dbuf_u32(in, it->v[2]);
    dbuf_u32(in, it->v[4]);
    uint8_t *g = malloc((size_t)it->v[3] + 1u);
    if (g == NULL)
        diff_die("mémoire insuffisante");
    make_gray(it, g);
    dbuf_champ(in, g, it->v[3]);
    free(g);
}

/* ---- le plan à la main ---- */

static diff_plan plan;

static void add_row(uint32_t mode, uint32_t y, uint32_t w, uint32_t out_bytes, uint32_t pat, uint32_t a, uint32_t b)
{
    diff_item *it = diff_plan_add(&plan);
    it->v[0] = OP_ROW;
    it->v[1] = mode;
    it->v[2] = y;
    it->v[3] = w;
    it->v[4] = out_bytes;
    it->v[5] = pat;
    it->v[6] = a;
    it->v[7] = b;
}

static uint32_t need(uint32_t w)
{
    return (w + 3u) / 4u;
}

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    static const uint32_t MODES[2] = {401, 1};
    /* les tables elles-mêmes, et les modes sans table */
    static const uint32_t TOUS_MODES[] = {401, 1, 0, 2, 400, 402, 600, 0x7FFFFFFFu, 0xFFFFFFFFu};
    for (unsigned k = 0; k < sizeof TOUS_MODES / sizeof TOUS_MODES[0]; k++) {
        diff_item *it = diff_plan_add(&plan);
        it->v[0] = OP_TABLE;
        it->v[1] = TOUS_MODES[k];
    }
    /* la période : y de 0 à 23, des largeurs qui coupent un octet, une rampe */
    static const uint32_t W1[] = {13, 14, 15, 16, 17, 63, 64, 65, 66, 127, 128, 129, 130, 255, 256, 257, 4757, 4758, 4759, 20000};
    for (unsigned m = 0; m < 2; m++)
        for (uint32_t y = 0; y < 24; y++)
            for (unsigned k = 0; k < sizeof W1 / sizeof W1[0]; k++)
                add_row(MODES[m], y, W1[k], need(W1[k]), P_RAMP, y + 3u * k, 7u + k);
    /* y énormes : la rangée est y mod 12 sur 32 bits */
    static const uint32_t YB[] = {12, 24, 35, 36, 47, 48, 0x7FFFFFFFu, 0x80000000u, 0xFFFFFFF4u, 0xFFFFFFFCu, 0xFFFFFFFEu, 0xFFFFFFFFu};
    for (unsigned m = 0; m < 2; m++)
        for (unsigned k = 0; k < sizeof YB / sizeof YB[0]; k++)
            add_row(MODES[m], YB[k], 130, need(130), P_NOISE, k, 0);
    /* toutes les largeurs de 0 à 130 (le champ vide compris), puis les 4k +- 1 jusqu'à 400 */
    for (unsigned m = 0; m < 2; m++) {
        for (uint32_t w = 0; w <= 130; w++)
            add_row(MODES[m], w % 12u, w, need(w), P_NOISE, w, 0);
        for (uint32_t w = 4; w <= 400; w += 4)
            for (int32_t d = -1; d <= 1; d++)
                add_row(MODES[m], 5, (uint32_t)((int32_t)w + d), need((uint32_t)((int32_t)w + d)), P_SPARSE, w, 30);
    }
    /* les valeurs de gris particulières, sur toutes les rangées */
    static const uint32_t GV[] = {0, 1, 127, 128, 254, 255};
    static const uint32_t W2[] = {13, 64, 65, 4758};
    for (unsigned m = 0; m < 2; m++)
        for (uint32_t y = 0; y < 12; y++)
            for (unsigned g = 0; g < sizeof GV / sizeof GV[0]; g++)
                for (unsigned k = 0; k < sizeof W2 / sizeof W2[0]; k++)
                    add_row(MODES[m], y, W2[k], need(W2[k]), P_CONST, GV[g], 0);
    /* le seuil moins un, égal, plus un, pour chaque rangée, chaque trame, deux largeurs (24 : deux périodes ; 130) */
    for (unsigned m = 0; m < 2; m++)
        for (uint32_t y = 0; y < 12; y++)
            for (uint32_t k = 0; k < 3; k++)
                for (uint32_t d = 0; d < 3; d++) {
                    add_row(MODES[m], y, 24, need(24), P_PROBE, k, d);
                    add_row(MODES[m], y, 130, need(130), P_PROBE, k, d);
                }
    /* le saut de bloc : un pixel à limite - 1 dans un fond de limite, à chaque position utile ; et le fond seul */
    static const uint32_t W3[] = {64, 65, 66, 127, 128, 129, 130, 200};
    static const uint32_t POS[] = {0, 1, 2, 3, 4, 5, 61, 62, 63, 64, 65, 66, 67, 126, 127, 128, 129};
    for (unsigned m = 0; m < 2; m++)
        for (uint32_t y = 0; y < 12; y++)
            for (unsigned k = 0; k < sizeof W3 / sizeof W3[0]; k++) {
                add_row(MODES[m], y, W3[k], need(W3[k]), P_BLOCK, 0, 1);
                add_row(MODES[m], y, W3[k], need(W3[k]), P_BLOCK, 0, 2);
                for (unsigned p = 0; p < sizeof POS / sizeof POS[0]; p++)
                    if (POS[p] < W3[k])
                        add_row(MODES[m], y, W3[k], need(W3[k]), P_BLOCK, POS[p], 0);
            }
    /* out_bytes autour de ceil(largeur / 4) : trop petit (RANGE, sortie intacte), exact, plus grand (zéros à droite), nul */
    static const uint32_t W4[] = {0, 1, 2, 3, 4, 5, 13, 16, 17, 63, 64, 65, 129, 4758};
    for (unsigned m = 0; m < 2; m++)
        for (unsigned k = 0; k < sizeof W4 / sizeof W4[0]; k++) {
            const uint32_t nd = need(W4[k]);
            if (nd > 0)
                add_row(MODES[m], 3, W4[k], nd - 1u, P_NOISE, k, 0);
            add_row(MODES[m], 3, W4[k], nd, P_NOISE, k, 0);
            add_row(MODES[m], 3, W4[k], nd + 1u, P_NOISE, k, 0);
            add_row(MODES[m], 3, W4[k], nd + 7u, P_NOISE, k, 0);
            add_row(MODES[m], 3, W4[k], 0, P_NOISE, k, 0);
            add_row(MODES[m], 3, W4[k], nd + 1200u, P_CONST, 0, 0);
        }
    /* un mode sans table : ARG, sortie intacte (le refus de largeur n'est jamais atteint) */
    for (unsigned k = 0; k < sizeof TOUS_MODES / sizeof TOUS_MODES[0]; k++)
        if (TOUS_MODES[k] != 401u && TOUS_MODES[k] != 1u) {
            add_row(TOUS_MODES[k], 0, 40, need(40), P_NOISE, k, 0);
            add_row(TOUS_MODES[k], 7, 40, 3, P_NOISE, k, 0);
        }
    /* du texte, du presque blanc et du bruit sur une page entière (A4 600 dpi) */
    for (unsigned m = 0; m < 2; m++)
        for (uint32_t y = 0; y < 12; y += 5) {
            add_row(MODES[m], y, 4758, need(4758), P_RUNS, y, 0);
            add_row(MODES[m], y, 4758, need(4758), P_SPARSE, y, 2);
            add_row(MODES[m], y, 4758, 1200, P_NOISE, y, 0);
        }
}

/* ---- le tirage ---- */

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
    it.v[0] = OP_ROW;
    if (fz_chance(&r, 2)) {
        it.v[0] = OP_TABLE;
        it.v[1] = fz_chance(&r, 50) ? fz_interesting(&r) : (uint32_t)fz_next(&r);
        emit(&it, in);
        return;
    }
    it.v[1] = fz_chance(&r, 92) ? (fz_chance(&r, 50) ? 401u : 1u) : fz_interesting(&r);
    const uint32_t ys = fz_below(&r, 100);
    it.v[2] = ys < 50 ? fz_below(&r, 24u) : ys < 80 ? fz_below(&r, 40000u) : fz_interesting(&r);
    const uint32_t ws = fz_below(&r, 100);
    uint32_t w = ws < 40   ? 13u + fz_below(&r, 52u)
                 : ws < 80 ? 65u + fz_below(&r, 536u)
                 : ws < 96 ? 600u + fz_below(&r, 4400u)
                 : ws < 99 ? 5000u + fz_below(&r, 15001u)
                           : fz_below(&r, 13u);
    if (fz_chance(&r, 15)) /* de part et d'autre d'une frontière de quart d'octet ou de bloc de 64 */
        w = (w & ~63u) + (fz_chance(&r, 50) ? 0u : 4u * fz_below(&r, 17u)) + fz_below(&r, 3u);
    it.v[3] = w;
    const uint32_t os = fz_below(&r, 100);
    const uint32_t nd = need(w);
    it.v[4] = os < 75 ? nd : os < 85 ? nd + 1u + fz_below(&r, 64u) : os < 92 ? (nd > 0 ? nd - 1u : 0u) : os < 96 ? fz_below(&r, nd + 10u) : 0u;
    it.v[5] = fz_below(&r, N_PATTERNS);
    it.v[6] = (uint32_t)fz_next(&r);
    switch (it.v[5]) {
    case P_RAMP:
        it.v[7] = fz_below(&r, 9u);
        break;
    case P_PROBE:
        it.v[7] = fz_below(&r, 3u);
        break;
    case P_SPARSE:
        it.v[7] = 1u + fz_below(&r, 40u);
        break;
    case P_BLOCK:
        it.v[6] = fz_below(&r, w + 1u);
        it.v[7] = fz_below(&r, 3u);
        break;
    default:
        break;
    }
    emit(&it, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"tramage", oracle, cas};
    return diff_main(argc, argv, &m);
}
