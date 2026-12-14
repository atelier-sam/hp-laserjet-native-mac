/* Aide du différentiel pour `jbig` : m12w_jbig_encode du vrai C (src/jbigw.c, qui appelle le JBIG-KIT de third_party/jbig corrigé),
 * joué sur un bitmap 1 bit et ses dimensions.
 *
 * Entrée : u32 xd (largeur en bits), u32 yd (hauteur en lignes), champ bitmap. Quand l'appel est valide (xd > 0, yd > 0,
 *   xd multiple de 128), le champ fait EXACTEMENT (xd / 8) x yd octets : l'aide refuse l'entrée sinon (le C lirait au-delà de ce
 *   qu'on lui donne, un comportement indéfini que le banc ne rejoue jamais). Pour un appel invalide le champ est quelconque : le C
 *   rend M12W_E_ARG sans le lire.
 * Sortie : u32 code ; si 0, champ BIH (20 octets) puis champ BID (le reste du flux, concaténé). Rien d'autre sur un échec.
 *
 * Le plafond « bitmap + 1 Mio » de la sortie (m12w_jbig_encode rend M12W_E_JBIG au-delà) se touche avec du BRUIT PUR : JBIG1 le
 * grossit de 4,3 % (mesuré : 1,043 sur 1,2 Mo comme sur 8,2 Mo), donc le flux dépasse le bitmap + 1 Mio à partir d'environ 24 Mo
 * de bitmap. Trois cas du plan le franchissent : à xd = 9600 et la graine 11, yd = 20443 rend OK avec 37 octets de marge (flux de
 * 25 580 139 octets pour un plafond de 25 580 176), yd = 20444 rend E_JBIG. Le tirage ne les joue pas (24 Mo chacun).
 *
 * Corpus : un PLAN écrit à la main, puis un tirage à graine fixe.
 *   - les refus : xd nul, yd nul, xd non multiple de 128 (de 1 à 255), les deux à la fois ;
 *   - la grille xd (128, 256, 384, 4864, 9600, 40 064 = le maximum, pour une page de 20 000 pixels) x yd (1, 2, 11, 12, 13,
 *     127, 128, 129, 130, 255, 256, 257 : de part et d'autre des bandes de 128 lignes et de la période de 12) x les motifs (blanc,
 *     noir, damier, bandes, bruit clairsemé, bruit dense, du « texte », un seul pixel) ;
 *   - des flux de plus de 65 536 octets (plusieurs BID) : du bruit dense assez grand, 3 BID et 4 BID ;
 *   - le plafond de la sortie, touché (voir plus haut). */
#include "diff.h"
#include "jbigw.h"
#include "page.h"

enum { J_WHITE, J_BLACK, J_CHECK, J_STRIPES, J_SPARSE, J_DENSE, J_TEXT, J_ONE, J_HALF, N_PATTERNS };

#define BITMAP_MAX ((size_t)48u << 20)

/* ---- l'oracle ---- */

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t xd = dcur_u32(&c), yd = dcur_u32(&c);
    size_t bl;
    const uint8_t *bitmap = dcur_champ(&c, &bl);
    dcur_fin(&c);
    static const uint8_t vide[1] = {0};
    const int valide = xd != 0 && yd != 0 && xd % M12W_JBIG_BAND == 0;
    if (valide) {
        const uint64_t need = (uint64_t)(xd / 8u) * yd;
        if (need > BITMAP_MAX || need != bl)
            diff_die("bitmap : longueur différente de (xd / 8) x yd");
    }
    m12w_jbig_out jo;
    memset(&jo, 0, sizeof jo);
    const m12w_err e = m12w_jbig_encode(bl != 0 ? bitmap : vide, xd, yd, &jo);
    dbuf_u32(out, (uint32_t)e);
    if (e == M12W_OK) {
        dbuf_champ(out, jo.bih, M12W_JBIG_BIH_LEN);
        dbuf_champ(out, jo.bid, jo.bid_len);
    }
    m12w_jbig_free(&jo);
}

/* ---- l'émission d'une entrée ---- */

/* Un cas du plan : v[0] xd, v[1] yd, v[2] motif, v[3] et v[4] paramètres :
 *   STRIPES : v[3] hauteur d'une bande (lignes)     SPARSE / DENSE : v[3] graine, v[4] densité (0..255 : octets tirés, le reste 0)
 *   TEXT    : v[3] graine                           ONE : v[3] colonne, v[4] ligne du pixel allumé (modulo les dimensions)
 *   HALF    : v[3] graine (des octets à deux bits par pixel, 0..3 : l'allure d'un bitmap tramé) */
static void make_bitmap(const diff_item *it, uint8_t *bm)
{
    const uint32_t xd = it->v[0], yd = it->v[1], a = it->v[3], b = it->v[4];
    const size_t rb = xd / 8u;
    const size_t total = rb * yd;
    fz_rng r;
    fz_seed_case(&r, a, 0xB17u);
    switch (it->v[2]) {
    case J_WHITE:
        memset(bm, 0, total);
        break;
    case J_BLACK:
        memset(bm, 0xFF, total);
        break;
    case J_CHECK:
        for (uint32_t y = 0; y < yd; y++)
            memset(bm + rb * y, y & 1u ? 0x55 : 0xAA, rb);
        break;
    case J_STRIPES:
        for (uint32_t y = 0; y < yd; y++)
            memset(bm + rb * y, ((y / (a != 0 ? a : 1u)) & 1u) ? 0xFF : 0x00, rb);
        break;
    case J_SPARSE:
    case J_DENSE:
        diff_fill(bm, total, a, b, 0u);
        break;
    case J_TEXT: {
        /* des « lignes de texte » : tous les 14 rangs, une bande de 9 lignes où chaque cellule de 8 colonnes porte un glyphe de
         * 5 colonnes et 7 lignes à motif aléatoire, une cellule sur six vide (un espace) */
        memset(bm, 0, total);
        for (uint32_t y0 = 3; y0 + 9u <= yd; y0 += 14u)
            for (size_t cx = 1; cx + 1u < rb; cx++) {
                if (fz_chance(&r, 17))
                    continue;
                for (uint32_t dy = 0; dy < 7u; dy++)
                    bm[rb * (y0 + dy) + cx] = (uint8_t)(fz_next(&r) & 0x7Cu);
            }
        break;
    }
    case J_ONE:
        memset(bm, 0, total);
        if (total != 0) {
            const size_t col = (size_t)(a % xd), row = (size_t)(b % yd);
            bm[rb * row + col / 8u] = (uint8_t)(0x80u >> (col % 8u));
        }
        break;
    default: /* HALF */
        for (size_t i = 0; i < total; i++) {
            const uint64_t v = fz_next(&r);
            const unsigned lv0 = (unsigned)((v >> 20) & 3u), lv1 = (unsigned)((v >> 30) & 3u), lv2 = (unsigned)((v >> 40) & 3u),
                           lv3 = (unsigned)((v >> 50) & 3u);
            const int vide = (v & 0x3u) != 0; /* les trois quarts des octets sont du blanc : une page presque vide */
            bm[i] = vide ? 0u : (uint8_t)((lv0 << 6) | (lv1 << 4) | (lv2 << 2) | lv3);
        }
        break;
    }
}

static void emit(const diff_item *it, dbuf *in)
{
    const uint32_t xd = it->v[0], yd = it->v[1];
    dbuf_u32(in, xd);
    dbuf_u32(in, yd);
    if (xd == 0 || yd == 0 || xd % M12W_JBIG_BAND != 0) {
        /* un appel invalide ne lit pas son bitmap : un champ court et quelconque */
        uint8_t bm[16];
        diff_fill(bm, sizeof bm, it->v[3], 255u, 0u);
        dbuf_champ(in, bm, it->v[2] % 3u == 0 ? 0u : sizeof bm);
        return;
    }
    const size_t total = (size_t)(xd / 8u) * yd;
    uint8_t *bm = malloc(total + 1u);
    if (bm == NULL)
        diff_die("mémoire insuffisante");
    make_bitmap(it, bm);
    dbuf_champ(in, bm, total);
    free(bm);
}

/* ---- le plan à la main ---- */

static diff_plan plan;

static void add(uint32_t xd, uint32_t yd, uint32_t pat, uint32_t a, uint32_t b)
{
    diff_item *it = diff_plan_add(&plan);
    it->v[0] = xd;
    it->v[1] = yd;
    it->v[2] = pat;
    it->v[3] = a;
    it->v[4] = b;
}

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    /* les refus */
    static const uint32_t BAD_XD[] = {0, 1, 2, 7, 8, 64, 127, 129, 130, 255, 257, 1000, 4863, 4865, 0xFFFFFFFFu, 0x7FFFFFFFu};
    for (unsigned k = 0; k < sizeof BAD_XD / sizeof BAD_XD[0]; k++)
        for (uint32_t yd = 0; yd <= 2; yd++)
            add(BAD_XD[k], yd, k + yd, k, 0);
    add(128, 0, 0, 0, 0);
    add(256, 0, 1, 0, 0);
    add(0, 0xFFFFFFFFu, 2, 0, 0);
    /* la grille de dimensions x motifs */
    static const uint32_t XDS[] = {128, 256, 384, 4864};
    static const uint32_t YDS[] = {1, 2, 11, 12, 13, 127, 128, 129, 130, 255, 256, 257};
    for (unsigned x = 0; x < sizeof XDS / sizeof XDS[0]; x++)
        for (unsigned y = 0; y < sizeof YDS / sizeof YDS[0]; y++) {
            const uint32_t xd = XDS[x], yd = YDS[y];
            add(xd, yd, J_WHITE, 0, 0);
            add(xd, yd, J_BLACK, 0, 0);
            add(xd, yd, J_CHECK, 0, 0);
            add(xd, yd, J_STRIPES, 1u + y % 5u, 0);
            add(xd, yd, J_SPARSE, y, 12);
            add(xd, yd, J_DENSE, x * 16u + y, 255);
            add(xd, yd, J_TEXT, x * 16u + y, 0);
            add(xd, yd, J_ONE, 0, 0);
            add(xd, yd, J_ONE, xd - 1u, yd - 1u);
            add(xd, yd, J_ONE, xd / 2u + 1u, yd / 2u);
            add(xd, yd, J_HALF, x * 16u + y, 0);
        }
    /* les largeurs d'une page réelle et la largeur maximale (20 000 pixels = 40 064 bits) */
    static const uint32_t XDB[] = {9600, 40064, 20096, 1024};
    static const uint32_t YDB[] = {1, 12, 13, 127, 128, 129};
    for (unsigned x = 0; x < sizeof XDB / sizeof XDB[0]; x++)
        for (unsigned y = 0; y < sizeof YDB / sizeof YDB[0]; y++) {
            add(XDB[x], YDB[y], J_WHITE, 0, 0);
            add(XDB[x], YDB[y], J_BLACK, 0, 0);
            add(XDB[x], YDB[y], J_TEXT, x + y, 0);
            add(XDB[x], YDB[y], J_SPARSE, x * 8u + y, 8);
            add(XDB[x], YDB[y], J_DENSE, x * 8u + y, 255);
            add(XDB[x], YDB[y], J_HALF, x * 8u + y, 0);
        }
    /* plus de 65 536 octets de flux : plusieurs BID (du bruit dense ne se compresse presque pas) */
    add(1024, 700, J_DENSE, 1, 255);
    add(1024, 1100, J_DENSE, 2, 255);
    add(2048, 400, J_DENSE, 3, 255);
    add(4864, 120, J_DENSE, 4, 255);
    add(4864, 400, J_DENSE, 5, 255);
    add(9600, 80, J_DENSE, 6, 255);
    /* le plafond de la sortie : du bruit pur, à la marge (voir l'en-tête) */
    add(9600, 20443, J_DENSE, 11, 255);
    add(9600, 20444, J_DENSE, 11, 255);
    add(9600, 21000, J_DENSE, 11, 255);
    add(1024, 1100, J_SPARSE, 7, 128);
    add(1024, 700, J_HALF, 8, 0);
    add(4864, 300, J_TEXT, 9, 0);
    add(9600, 300, J_TEXT, 10, 0);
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
    const uint32_t xs = fz_below(&r, 1000), ys = fz_below(&r, 100);
    uint32_t xd, yd;
    if (xs < 4) { /* invalide, pour garder les refus dans le tirage */
        xd = fz_chance(&r, 50) ? 128u * fz_below(&r, 4u) : fz_interesting(&r);
        yd = fz_below(&r, 4u);
        /* Un xd « intéressant » qui est un multiple de 128 (2^31, 65 536…) avec yd >= 1 rend l'appel VALIDE : le bitmap devrait alors
         * faire (xd / 8) x yd octets, des centaines de Mio, que l'oracle refuse (BITMAP_MAX) en arrêtant tout le lot. Mesuré : le
         * cas 28 972 de la graine 1 (xd = 2^31) tuait un tirage de 200 000 cas. L'appel redevient invalide (xd n'est plus un multiple
         * de 128) : c'est le refus que ce cas du tirage est là pour jouer. Les cas qui tenaient sous le plafond ne bougent pas. */
        if (yd != 0 && xd % M12W_JBIG_BAND == 0 && (uint64_t)(xd / 8u) * yd > BITMAP_MAX)
            xd |= 1u;
    } else {
        if (xs < 800)
            xd = 128u * (1u + fz_below(&r, 8u));
        else if (xs < 960)
            xd = 128u * (9u + fz_below(&r, 32u));
        else
            xd = 128u * (41u + fz_below(&r, 272u)); /* jusqu'à 40 064 */
        const uint32_t bytes_row = xd / 8u;
        const uint32_t ymax = bytes_row > 600u ? 24u : bytes_row > 160u ? 80u : 300u;
        yd = ys < 45 ? 1u + fz_below(&r, 40u) : ys < 80 ? 1u + fz_below(&r, ymax) : ys < 92 ? fz_interesting(&r) % (ymax + 1u) : 1u + fz_below(&r, ymax);
        if (yd == 0)
            yd = 1;
        if (yd > ymax)
            yd = ymax;
    }
    it.v[0] = xd;
    it.v[1] = yd;
    it.v[2] = fz_below(&r, N_PATTERNS);
    it.v[3] = (uint32_t)fz_next(&r);
    switch (it.v[2]) {
    case J_STRIPES:
        it.v[3] = 1u + fz_below(&r, 20u);
        break;
    case J_SPARSE:
        it.v[4] = 1u + fz_below(&r, 40u);
        break;
    case J_DENSE:
        it.v[4] = 100u + fz_below(&r, 156u);
        break;
    case J_ONE:
        it.v[4] = (uint32_t)fz_next(&r);
        break;
    default:
        break;
    }
    emit(&it, in);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"jbig", oracle, cas};
    return diff_main(argc, argv, &m);
}
