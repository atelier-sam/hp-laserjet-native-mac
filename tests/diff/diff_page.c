/* Aide du différentiel pour `page` : m12w_geom_make / m12w_dmpaper / m12w_page_from_hdr du vrai C (src/page.c).
 *
 * Entrée : u32 op, puis
 *   0 GEOM    : u32 largeur, u32 hauteur (cupsWidth, cupsHeight)
 *   1 DMPAPER : u32 PageSize[0], u32 PageSize[1] (points entiers)
 *   2 HDR     : les 16 champs de m12w_hdr, u32 chacun, dans l'ordre de la structure (width, height, bits_color, bits_pixel,
 *               bytes_per_line, color_order, color_space, compression, res_x, res_y, page_w, page_h, num_copies,
 *               media_position, media_type, collate)
 * Sortie : u32 code (m12w_err). Puis
 *   GEOM    : si OK, la géométrie : width, height, video_x, video_y, raster_x, raster_y, xd, yd, row_bytes (u32), puis
 *             bitmap_bytes en deux u32 (poids faible, poids fort : size_t fait 64 bits). Sur un refus la structure n'est pas
 *             lue : le C ne promet rien de son contenu partiel, personne ne le voit.
 *   DMPAPER : rien de plus (le code DMPAPER EST la sortie, après le code d'erreur qui vaut toujours 0).
 *   HDR     : u32 « why présent » (0/1), champ why (vide si absent) ; si OK : la géométrie comme ci-dessus, puis u32 mode de
 *             tramage (401 ou 1 : l'IDENTITÉ du pointeur `tuile`, réduite au mode qui la désigne, ratification D9),
 *             dmpaper, copies, source, mediatype, collate, res_x, res_y.
 *
 * Les cas 0..NHAND-1 sont écrits à la main : la grille des plafonds de largeur et de hauteur (de part et d'autre de chacun, 12/13,
 * 20000/20001, 30000/30001, les multiples de 12 et de 128, « hauteur 2^32-1 »), la table DMPAPER (égalité exacte, un point de
 * plus ou de moins, formats tournés), puis les en-têtes : un par motif de refus de tests/unit/test_page.c, l'ordre des refus
 * (gris, octets par ligne, mode, dimensions), « cupsBytesPerLine 0x7FFFFFFF » et le jeu des modes 401 / 1. Ensuite : un tirage
 * à graine fixe dans le cadre de tests/fuzz/fuzz.h. */
#include "diff.h"
#include "page.h"

#define NF 16u /* champs de m12w_hdr */

static void put_geom(dbuf *out, const m12w_geom *g)
{
    dbuf_u32(out, g->width);
    dbuf_u32(out, g->height);
    dbuf_u32(out, g->video_x);
    dbuf_u32(out, g->video_y);
    dbuf_u32(out, g->raster_x);
    dbuf_u32(out, g->raster_y);
    dbuf_u32(out, g->xd);
    dbuf_u32(out, g->yd);
    dbuf_u32(out, g->row_bytes);
    dbuf_u32(out, (uint32_t)(uint64_t)g->bitmap_bytes);
    dbuf_u32(out, (uint32_t)((uint64_t)g->bitmap_bytes >> 32));
}

/* Quel mode désigne ce pointeur de table ? 401, 1, ou 0 s'il n'est ni l'un ni l'autre (jamais, sur un succès). */
static uint32_t mode_de(m12w_seuils t)
{
    if (t == m12w_halftone_table(401))
        return 401u;
    if (t == m12w_halftone_table(1))
        return 1u;
    return 0u;
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t op = dcur_u32(&c);
    if (op == 0) {
        const uint32_t w = dcur_u32(&c), h = dcur_u32(&c);
        dcur_fin(&c);
        m12w_geom g;
        memset(&g, 0, sizeof g);
        const m12w_err e = m12w_geom_make(w, h, &g);
        dbuf_u32(out, (uint32_t)e);
        if (e == M12W_OK)
            put_geom(out, &g);
    } else if (op == 1) {
        const uint32_t w = dcur_u32(&c), h = dcur_u32(&c);
        dcur_fin(&c);
        dbuf_u32(out, 0);
        dbuf_u32(out, m12w_dmpaper(w, h));
    } else if (op == 2) {
        m12w_hdr hd;
        uint32_t v[NF];
        for (unsigned i = 0; i < NF; i++)
            v[i] = dcur_u32(&c);
        dcur_fin(&c);
        hd.width = v[0];
        hd.height = v[1];
        hd.bits_color = v[2];
        hd.bits_pixel = v[3];
        hd.bytes_per_line = v[4];
        hd.color_order = v[5];
        hd.color_space = v[6];
        hd.compression = v[7];
        hd.res_x = v[8];
        hd.res_y = v[9];
        hd.page_w = v[10];
        hd.page_h = v[11];
        hd.num_copies = v[12];
        hd.media_position = v[13];
        hd.media_type = v[14];
        hd.collate = v[15];
        m12w_page pg;
        memset(&pg, 0, sizeof pg);
        const char *why = NULL;
        const m12w_err e = m12w_page_from_hdr(&hd, &pg, &why);
        dbuf_u32(out, (uint32_t)e);
        dbuf_u32(out, why != NULL ? 1u : 0u);
        dbuf_str(out, why != NULL ? why : "");
        if (e == M12W_OK) {
            put_geom(out, &pg.geom);
            dbuf_u32(out, mode_de(pg.tuile));
            dbuf_u32(out, pg.dmpaper);
            dbuf_u32(out, pg.copies);
            dbuf_u32(out, pg.source);
            dbuf_u32(out, pg.mediatype);
            dbuf_u32(out, pg.collate);
            dbuf_u32(out, pg.res_x);
            dbuf_u32(out, pg.res_y);
        }
    } else {
        diff_die("op de page inconnue");
    }
}

/* ---- le corpus à la main ---- */

enum { F_WIDTH, F_HEIGHT, F_BITS_COLOR, F_BITS_PIXEL, F_BPL, F_ORDER, F_SPACE, F_COMP, F_RES_X, F_RES_Y, F_PAGE_W, F_PAGE_H,
       F_COPIES, F_MEDIA_POS, F_MEDIA_TYPE, F_COLLATE };

/* L'en-tête de tests/unit/test_page.c (good_hdr) : un A4 à 600 dpi en mode 401. */
static void good_hdr(uint32_t v[NF])
{
    static const uint32_t G[NF] = {4758, 6817, 8, 8, 4758, 0, 0, 401, 600, 600, 595, 842, 2, 0, 5, 1};
    memcpy(v, G, sizeof G);
}

static const uint32_t WIDTHS[] = {0,     1,     12,    13,     14,       26,        63,         64,         65,         127,        128,
                                  129,   4758,  19999, 20000,  20001,    65535,     65536,      0x7FFFFFFFu, 0x80000000u, 0xFFFFFFFEu, 0xFFFFFFFFu};
static const uint32_t HEIGHTS[] = {0,     1,     11,    12,     13,    23,         24,         25,         6817, 29999,
                                   30000, 30001, 65536, 0x7FFFFFFFu, 0x80000000u, 0xFFFFFFFEu, 0xFFFFFFFFu};
#define NW (sizeof WIDTHS / sizeof WIDTHS[0])
#define NH (sizeof HEIGHTS / sizeof HEIGHTS[0])
#define N_GEOM (NW * NH)

/* La table de tests/unit/test_page.c (dmpaper_cases) : les formats MESURÉS. */
static const struct { uint32_t w, h; } PAPERS[] = {
    {612, 792}, {792, 612}, {612, 1008}, {595, 842}, {842, 595}, {522, 756}, {612, 936}, {420, 595}, {595, 420}, {297, 420}, {420, 297}, {516, 729},
    {729, 516}, {284, 419}, {419, 284},  {567, 420}, {420, 567}, {297, 684}, {279, 540}, {499, 709}, {459, 649}, {312, 624}, {624, 312},
};
#define NP (sizeof PAPERS / sizeof PAPERS[0])
/* par format : exact, w+1, w-1, h+1, h-1, puis le format tourné s'il n'est pas dans la table */
#define N_DMP_TABLE (NP * 6u)
static const uint32_t DMP_EXTRA[][2] = {{1008, 612}, {756, 522}, {684, 297}, {0, 0}, {0xFFFFFFFFu, 0xFFFFFFFFu}, {612, 0}, {0, 792},
                                        {0x80000000u + 612u, 792}, {612, 0x80000000u + 792u}, {1, 1}};
#define N_DMP_EXTRA (sizeof DMP_EXTRA / sizeof DMP_EXTRA[0])

typedef struct {
    unsigned n;
    struct { unsigned f; uint32_t v; } m[4];
} edit;

/* Les modifications d'un en-tête valide : un motif de refus (ou de succès limite) par ligne. */
static const edit HC[] = {
    {0, {{0, 0}}},                                                            /* 0 : l'en-tête valide */
    {1, {{F_RES_Y, 1200}}},                                                   /* mode 401 : res_y rendu 400 */
    {2, {{F_COMP, 1}, {F_RES_Y, 600}}},                                       /* mode 1 : res_y recopié */
    {2, {{F_COMP, 1}, {F_RES_Y, 0}}},                                         /* mode 1, res_y 0 */
    {2, {{F_COMP, 1}, {F_RES_Y, 1234}}},
    {2, {{F_COMP, 1}, {F_RES_Y, 0xFFFFFFFFu}}},
    {1, {{F_MEDIA_POS, 3}}},                                                  /* MediaPosition non nul : recopié */
    {1, {{F_MEDIA_POS, 0xFFFFFFFFu}}},
    {1, {{F_COPIES, 0xFFFFFFFFu}}},
    {1, {{F_COPIES, 0}}},
    {1, {{F_MEDIA_TYPE, 0xFFFFFFFFu}}},
    {2, {{F_COLLATE, 0xFFFFFFFFu}, {F_RES_X, 0xFFFFFFFFu}}},
    {1, {{F_SPACE, 1}}},                                                      /* RGB */
    {1, {{F_SPACE, 3}}},                                                      /* CMYK */
    {1, {{F_SPACE, 0xFFFFFFFFu}}},
    {1, {{F_BITS_COLOR, 1}}},
    {1, {{F_BITS_COLOR, 16}}},
    {1, {{F_BITS_COLOR, 0}}},
    {1, {{F_BITS_PIXEL, 16}}},
    {1, {{F_BITS_PIXEL, 24}}},
    {1, {{F_BITS_PIXEL, 0}}},
    {1, {{F_ORDER, 1}}},                                                      /* bandes */
    {1, {{F_ORDER, 2}}},
    {1, {{F_ORDER, 0xFFFFFFFFu}}},
    {1, {{F_BPL, 4759}}},                                                     /* octets par ligne != largeur */
    {1, {{F_BPL, 4757}}},
    {1, {{F_BPL, 0}}},
    {1, {{F_BPL, 0x7FFFFFFFu}}},                                              /* cupsBytesPerLine 0x7FFFFFFF, largeur 4758 */
    {2, {{F_WIDTH, 0x7FFFFFFFu}, {F_BPL, 0x7FFFFFFFu}}},                      /* cupsBytesPerLine 0x7FFFFFFF ET largeur égale */
    {2, {{F_WIDTH, 0xFFFFFFFFu}, {F_BPL, 0xFFFFFFFFu}}},
    {1, {{F_COMP, 0}}},                                                       /* modes hors {401, 1} */
    {1, {{F_COMP, 2}}},
    {1, {{F_COMP, 400}}},
    {1, {{F_COMP, 402}}},
    {1, {{F_COMP, 999}}},
    {1, {{F_COMP, 0xFFFFFFFFu}}},
    {2, {{F_WIDTH, 12}, {F_BPL, 12}}},                                        /* RANGE : largeur < 13 */
    {2, {{F_WIDTH, 0}, {F_BPL, 0}}},
    {2, {{F_WIDTH, 13}, {F_BPL, 13}}},                                        /* le plancher passe */
    {1, {{F_HEIGHT, 0}}},                                                     /* RANGE : hauteur nulle */
    {1, {{F_HEIGHT, 1}}},
    {2, {{F_WIDTH, 20001}, {F_BPL, 20001}}},                                  /* RANGE : plafond de largeur */
    {2, {{F_WIDTH, 20000}, {F_BPL, 20000}}},                                  /* le plafond passe */
    {1, {{F_HEIGHT, 30000}}},
    {1, {{F_HEIGHT, 30001}}},                                                 /* RANGE : plafond de hauteur */
    {1, {{F_HEIGHT, 0xFFFFFFFFu}}},                                           /* hauteur 2^32 - 1 */
    {1, {{F_HEIGHT, 0x80000000u}}},
    {3, {{F_WIDTH, 20000}, {F_BPL, 20000}, {F_HEIGHT, 30000}}},               /* le pire cas autorisé */
    {3, {{F_WIDTH, 20001}, {F_BPL, 20001}, {F_HEIGHT, 30001}}},
    /* l'ordre des refus : gris > octets par ligne > mode > dimensions */
    {3, {{F_SPACE, 1}, {F_COMP, 999}, {F_WIDTH, 0}}},
    {3, {{F_BPL, 1}, {F_COMP, 999}, {F_HEIGHT, 0}}},
    {2, {{F_COMP, 999}, {F_HEIGHT, 0}}},
    {2, {{F_WIDTH, 0}, {F_HEIGHT, 0}}},
    {4, {{F_BITS_COLOR, 16}, {F_BPL, 0}, {F_COMP, 0}, {F_HEIGHT, 0}}},
    {2, {{F_ORDER, 1}, {F_SPACE, 1}}},
};
#define N_HC (sizeof HC / sizeof HC[0])
#define N_HDR_PAPER (NP + 4u) /* chaque format de la table dans un en-tête valide, puis quatre formats hors table */

#define NHAND (N_GEOM + N_DMP_TABLE + N_DMP_EXTRA + N_HC + N_HDR_PAPER)

static void rec_geom(dbuf *in, uint32_t w, uint32_t h)
{
    dbuf_u32(in, 0);
    dbuf_u32(in, w);
    dbuf_u32(in, h);
}

static void rec_dmp(dbuf *in, uint32_t w, uint32_t h)
{
    dbuf_u32(in, 1);
    dbuf_u32(in, w);
    dbuf_u32(in, h);
}

static void rec_hdr(dbuf *in, const uint32_t v[NF])
{
    dbuf_u32(in, 2);
    for (unsigned i = 0; i < NF; i++)
        dbuf_u32(in, v[i]);
}

static void hand(uint64_t k, dbuf *in)
{
    if (k < N_GEOM) {
        rec_geom(in, WIDTHS[k / NH], HEIGHTS[k % NH]);
        return;
    }
    k -= N_GEOM;
    if (k < N_DMP_TABLE) {
        const uint32_t w = PAPERS[k / 6u].w, h = PAPERS[k / 6u].h;
        switch (k % 6u) {
        case 0: rec_dmp(in, w, h); break;
        case 1: rec_dmp(in, w + 1u, h); break;
        case 2: rec_dmp(in, w - 1u, h); break;
        case 3: rec_dmp(in, w, h + 1u); break;
        case 4: rec_dmp(in, w, h - 1u); break;
        default: rec_dmp(in, h, w); break; /* tourné (dans la table pour 14 formats, absent pour les autres) */
        }
        return;
    }
    k -= N_DMP_TABLE;
    if (k < N_DMP_EXTRA) {
        rec_dmp(in, DMP_EXTRA[k][0], DMP_EXTRA[k][1]);
        return;
    }
    k -= N_DMP_EXTRA;
    uint32_t v[NF];
    good_hdr(v);
    if (k < N_HC) {
        for (unsigned i = 0; i < HC[k].n; i++)
            v[HC[k].m[i].f] = HC[k].m[i].v;
        rec_hdr(in, v);
        return;
    }
    k -= N_HC;
    if (k < NP) {
        v[F_PAGE_W] = PAPERS[k].w;
        v[F_PAGE_H] = PAPERS[k].h;
    } else {
        static const uint32_t OFF[4][2] = {{595, 843}, {596, 842}, {0, 0}, {0xFFFFFFFFu, 0xFFFFFFFFu}};
        v[F_PAGE_W] = OFF[k - NP][0];
        v[F_PAGE_H] = OFF[k - NP][1];
    }
    rec_hdr(in, v);
}

/* ---- le tirage ---- */

/* Une dimension qui frôle un bord : un multiple de `m` (12 ou 128), à -1/0/+1. */
static uint32_t near_multiple(fz_rng *r, uint32_t m, uint32_t max)
{
    const uint32_t k = fz_below(r, max / m + 2u);
    const uint32_t d = fz_below(r, 3);
    return k * m + d - 1u; /* k = 0 et d = 0 donne 0xFFFFFFFF : voulu, c'est une valeur de bord */
}

static uint32_t draw_dim(fz_rng *r, uint32_t lo, uint32_t hi, uint32_t m)
{
    const uint32_t d = fz_below(r, 100);
    if (d < 40)
        return fz_interesting(r);
    if (d < 70)
        return lo + fz_below(r, hi - lo + 1u);
    if (d < 95)
        return near_multiple(r, m, hi);
    return (uint32_t)(fz_next(r) >> 32);
}

static uint32_t draw_hdr_value(fz_rng *r, unsigned f)
{
    switch (f) {
    case F_WIDTH:
        return draw_dim(r, M12W_MIN_WIDTH, M12W_MAX_WIDTH, 64u);
    case F_HEIGHT:
        return draw_dim(r, 1, M12W_MAX_HEIGHT, 12u);
    case F_BPL:
        return fz_chance(r, 50) ? fz_interesting(r) : draw_dim(r, 1, M12W_MAX_WIDTH, 64u);
    case F_COMP: {
        static const uint32_t C[] = {401, 1, 0, 2, 400, 402, 999, 0xFFFFFFFFu};
        return fz_chance(r, 70) ? C[fz_below(r, (uint32_t)(sizeof C / sizeof C[0]))] : fz_interesting(r);
    }
    case F_BITS_COLOR:
    case F_BITS_PIXEL: {
        static const uint32_t B[] = {8, 8, 8, 1, 16, 24, 32, 0, 7, 9, 0xFFFFFFF9u};
        return fz_chance(r, 80) ? B[fz_below(r, (uint32_t)(sizeof B / sizeof B[0]))] : fz_interesting(r);
    }
    case F_ORDER:
    case F_SPACE:
        return fz_chance(r, 60) ? fz_below(r, 4) : fz_interesting(r);
    case F_PAGE_W:
    case F_PAGE_H: {
        const uint32_t i = fz_below(r, (uint32_t)NP);
        const uint32_t base = f == F_PAGE_W ? PAPERS[i].w : PAPERS[i].h;
        const uint32_t d = fz_below(r, 100);
        if (d < 60)
            return base;
        if (d < 75)
            return base + 1u;
        if (d < 90)
            return base - 1u;
        return fz_interesting(r);
    }
    default:
        return fz_chance(r, 50) ? fz_below(r, 1300) : fz_interesting(r);
    }
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    if (idx < NHAND) {
        hand(idx, in);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    const uint32_t d = fz_below(&r, 100);
    if (d < 15) {
        rec_geom(in, draw_dim(&r, M12W_MIN_WIDTH, M12W_MAX_WIDTH, 64u), draw_dim(&r, 1, M12W_MAX_HEIGHT, 12u));
    } else if (d < 25) {
        const uint32_t i = fz_below(&r, (uint32_t)NP);
        if (fz_chance(&r, 60)) {
            const uint32_t t = fz_below(&r, 100);
            rec_dmp(in, PAPERS[i].w + (t < 15 ? 1u : t < 30 ? 0xFFFFFFFFu : 0u), PAPERS[i].h + (t >= 30 && t < 40 ? 1u : 0u));
        } else {
            rec_dmp(in, draw_hdr_value(&r, F_PAGE_W), draw_hdr_value(&r, F_PAGE_H));
        }
    } else {
        uint32_t v[NF];
        good_hdr(v);
        /* un en-tête valide d'abord (la plupart des tirages), puis 0 à 4 champs remplacés */
        v[F_WIDTH] = fz_chance(&r, 70) ? 13u + fz_below(&r, 6000) : draw_hdr_value(&r, F_WIDTH);
        v[F_BPL] = fz_chance(&r, 85) ? v[F_WIDTH] : draw_hdr_value(&r, F_BPL);
        v[F_HEIGHT] = fz_chance(&r, 70) ? 1u + fz_below(&r, 7000) : draw_hdr_value(&r, F_HEIGHT);
        v[F_COMP] = fz_chance(&r, 85) ? (fz_chance(&r, 50) ? 401u : 1u) : draw_hdr_value(&r, F_COMP);
        const unsigned edits = fz_chance(&r, 25) ? 0u : 1u + fz_below(&r, 4);
        for (unsigned i = 0; i < edits; i++) {
            const unsigned f = fz_below(&r, NF);
            v[f] = draw_hdr_value(&r, f);
            if (f == F_WIDTH && fz_chance(&r, 70))
                v[F_BPL] = v[f]; /* l'en-tête reste COHÉRENT : sinon le refus des octets par ligne cache les dimensions */
        }
        rec_hdr(in, v);
    }
}

int main(int argc, char **argv)
{
    static const diff_module m = {"page", oracle, cas};
    return diff_main(argc, argv, &m);
}
