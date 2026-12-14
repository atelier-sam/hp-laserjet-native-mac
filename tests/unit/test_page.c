#include <stdio.h>
#include <string.h>

#include "page.h"
#include "test.h"

/* Les formats mesurés (docs/FORMAT-ZJS-M12W.md §5) : égalité exacte, droit et tourné. */
static void dmpaper_cases(void)
{
    static const struct { uint32_t w, h, code; } T[] = {
        {612, 792, 1},   {792, 612, 75},  {612, 1008, 5}, {595, 842, 9},  {842, 595, 77},  {522, 756, 7},
        {612, 936, 41},  {420, 595, 11},  {595, 420, 78}, {297, 420, 70}, {420, 297, 83},  {516, 729, 13},
        {729, 516, 80},  {284, 419, 43},  {419, 284, 81}, {567, 420, 69}, {420, 567, 82},  {297, 684, 20},
        {279, 540, 37},  {499, 709, 34},  {459, 649, 28}, {312, 624, 27}, {624, 312, 113},
    };
    for (size_t i = 0; i < sizeof T / sizeof T[0]; i++) {
        if (m12w_dmpaper(T[i].w, T[i].h) != T[i].code)
            fprintf(stderr, "dmpaper %ux%u : %u attendu\n", T[i].w, T[i].h, T[i].code);
        CHECK_EQ(m12w_dmpaper(T[i].w, T[i].h), T[i].code);
        /* tolérance NULLE : un point de plus ou de moins dans un sens ou l'autre donne 0 */
        CHECK_EQ(m12w_dmpaper(T[i].w + 1, T[i].h), 0);
        CHECK_EQ(m12w_dmpaper(T[i].w, T[i].h + 1), 0);
        CHECK_EQ(m12w_dmpaper(T[i].w - 1, T[i].h), 0);
        CHECK_EQ(m12w_dmpaper(T[i].w, T[i].h - 1), 0);
    }
    /* formats tournés sans code chez HP, et 16K (aucune variante ne tombe sur des points entiers) */
    CHECK_EQ(m12w_dmpaper(1008, 612), 0);
    CHECK_EQ(m12w_dmpaper(756, 522), 0);
    CHECK_EQ(m12w_dmpaper(684, 297), 0);
    CHECK_EQ(m12w_dmpaper(0, 0), 0);
    CHECK_EQ(m12w_dmpaper(0xFFFFFFFFu, 0xFFFFFFFFu), 0);
    /* aucun doublon de couple, aucun code nul dans la table : le balayage rend le code attendu pour chacun */
    for (size_t i = 0; i < sizeof T / sizeof T[0]; i++)
        for (size_t j = i + 1; j < sizeof T / sizeof T[0]; j++)
            CHECK(!(T[i].w == T[j].w && T[i].h == T[j].h));
}

static m12w_hdr good_hdr(void)
{
    m12w_hdr h;
    memset(&h, 0, sizeof h);
    h.width = 4758;
    h.height = 6817;
    h.bits_color = 8;
    h.bits_pixel = 8;
    h.bytes_per_line = 4758;
    h.compression = 401;
    h.res_x = 600;
    h.res_y = 600;
    h.page_w = 595;
    h.page_h = 842;
    h.num_copies = 2;
    h.media_position = 0;
    h.media_type = 5;
    h.collate = 1;
    return h;
}

static void hdr_cases(void)
{
    m12w_page p;
    const char *why = NULL;
    m12w_hdr h = good_hdr();

    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    CHECK(why == NULL);
    CHECK_EQ(p.geom.video_x, 4758);
    CHECK_EQ(p.geom.video_y, 6828);
    CHECK_EQ(p.dmpaper, 9);
    CHECK_EQ(p.copies, 2);
    CHECK_EQ(p.source, 7); /* MediaPosition 0 devient 7 */
    CHECK_EQ(p.mediatype, 5);
    CHECK_EQ(p.collate, 1);
    CHECK_EQ(p.res_x, 600);
    CHECK_EQ(p.res_y, 400); /* mode 401 : 400 */
    CHECK(p.tuile == m12w_halftone_table(401));

    /* RESOLUTION_Y (sondes hwres-*) : 401 -> 400 quelle que soit HWResolution ; 1 -> HWResolution[1] tel quel, 0 compris */
    h.res_y = 1200;
    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    CHECK_EQ(p.res_y, 400);
    h.compression = 1;
    h.res_y = 600;
    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    CHECK_EQ(p.res_y, 600);
    CHECK(p.tuile == m12w_halftone_table(1));
    h.res_y = 0;
    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    CHECK_EQ(p.res_y, 0);
    h.res_y = 1234;
    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    CHECK_EQ(p.res_y, 1234);

    /* MediaPosition non nul : recopié */
    h = good_hdr();
    h.media_position = 3;
    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    CHECK_EQ(p.source, 3);
    h.num_copies = 0xFFFFFFFFu;
    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    CHECK_EQ(p.copies, 0xFFFFFFFFu);

    /* refus : chacun avec sa raison, jamais avec un `why` vide */
#define REFUSE(field_stmt, err)                                                                             \
    do {                                                                                                    \
        h = good_hdr();                                                                                     \
        field_stmt;                                                                                         \
        why = NULL;                                                                                         \
        CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), (err));                                                  \
        CHECK(why != NULL && why[0] != '\0');                                                               \
    } while (0)
    REFUSE(h.color_space = 1, M12W_E_INPUT);       /* RGB */
    REFUSE(h.color_space = 3, M12W_E_INPUT);       /* CMYK */
    REFUSE(h.bits_color = 1, M12W_E_INPUT);
    REFUSE(h.bits_color = 16, M12W_E_INPUT);
    REFUSE(h.bits_pixel = 16, M12W_E_INPUT);
    REFUSE(h.bits_pixel = 24, M12W_E_INPUT);
    REFUSE(h.color_order = 1, M12W_E_INPUT);       /* bandes */
    REFUSE(h.bytes_per_line = h.width + 1, M12W_E_INPUT);
    REFUSE(h.bytes_per_line = 0, M12W_E_INPUT);
    REFUSE(h.compression = 0, M12W_E_INPUT);
    REFUSE(h.compression = 2, M12W_E_INPUT);
    REFUSE(h.compression = 400, M12W_E_INPUT);
    REFUSE(h.compression = 402, M12W_E_INPUT);
    REFUSE(h.compression = 999, M12W_E_INPUT);
    REFUSE(h.compression = 0xFFFFFFFFu, M12W_E_INPUT);
    REFUSE((h.width = 12, h.bytes_per_line = 12), M12W_E_RANGE);
    REFUSE((h.width = 0, h.bytes_per_line = 0), M12W_E_RANGE);
    REFUSE(h.height = 0, M12W_E_RANGE);
    REFUSE((h.width = M12W_MAX_WIDTH + 1, h.bytes_per_line = M12W_MAX_WIDTH + 1), M12W_E_RANGE);
    REFUSE(h.height = M12W_MAX_HEIGHT + 1, M12W_E_RANGE);
#undef REFUSE
    CHECK_EQ(m12w_page_from_hdr(NULL, &p, &why), M12W_E_ARG);
    CHECK_EQ(m12w_page_from_hdr(&h, NULL, &why), M12W_E_ARG);
    h = good_hdr();
    CHECK_EQ(m12w_page_from_hdr(&h, &p, NULL), M12W_OK); /* `why` facultatif */
    h.color_space = 1;
    CHECK_EQ(m12w_page_from_hdr(&h, &p, NULL), M12W_E_INPUT);
}

int main(void)
{
    m12w_geom g;

    /* A4 à 600 dpi tel que cgpdftoraster le rend, mesuré sur captures/hp-a4-defaut/coins-A4.zjs */
    CHECK_EQ(m12w_geom_make(4758, 6817, &g), M12W_OK);
    CHECK_EQ(g.video_x, 4758);
    CHECK_EQ(g.raster_x, 9516);
    CHECK_EQ(g.video_y, 6828);
    CHECK_EQ(g.raster_y, 6828);
    CHECK_EQ(g.xd, 9600);
    CHECK_EQ(g.yd, 6828);
    CHECK_EQ(g.row_bytes, 1200);
    CHECK_EQ(g.bitmap_bytes, 8193600);

    /* plus petit possible : 13 px de large (en dessous HP écrit des parasites, voir page.h), 1 ligne */
    CHECK_EQ(m12w_geom_make(M12W_MIN_WIDTH, 1, &g), M12W_OK);
    CHECK_EQ(g.raster_x, 26);
    CHECK_EQ(g.xd, 128);
    CHECK_EQ(g.yd, 12);
    CHECK_EQ(g.row_bytes, 16);

    /* pile sur un multiple : pas d'arrondi supplémentaire (64 px -> 128 bits = un multiple de 128) */
    CHECK_EQ(m12w_geom_make(64, 12, &g), M12W_OK);
    CHECK_EQ(g.xd, 128);
    CHECK_EQ(g.yd, 12);
    CHECK_EQ(m12w_geom_make(65, 13, &g), M12W_OK);
    CHECK_EQ(g.xd, 256);
    CHECK_EQ(g.yd, 24);

    /* pire cas autorisé : 20000 x 30000, sous le plafond de 256 Mio */
    CHECK_EQ(m12w_geom_make(M12W_MAX_WIDTH, M12W_MAX_HEIGHT, &g), M12W_OK);
    CHECK_EQ(g.xd, 40064);
    CHECK_EQ(g.bitmap_bytes, (size_t)5008 * 30000);
    CHECK(g.bitmap_bytes <= M12W_MAX_BITMAP);

    /* refus */
    CHECK_EQ(m12w_geom_make(0, 10, &g), M12W_E_RANGE);
    CHECK_EQ(m12w_geom_make(1, 1, &g), M12W_E_RANGE);               /* dim-1x1 du jeu d'or */
    CHECK_EQ(m12w_geom_make(M12W_MIN_WIDTH - 1, 10, &g), M12W_E_RANGE);
    CHECK_EQ(m12w_geom_make(10, 0, &g), M12W_E_RANGE);
    CHECK_EQ(m12w_geom_make(M12W_MAX_WIDTH + 1, 10, &g), M12W_E_RANGE);
    CHECK_EQ(m12w_geom_make(10, M12W_MAX_HEIGHT + 1, &g), M12W_E_RANGE);
    CHECK_EQ(m12w_geom_make(0xFFFFFFFFu, 0xFFFFFFFFu, &g), M12W_E_RANGE);
    CHECK_EQ(m12w_geom_make(10, 10, NULL), M12W_E_ARG);

    /* invariants sur de nombreuses tailles */
    int ok = 1;
    for (uint32_t w = M12W_MIN_WIDTH; w <= 1500 && ok; w += 7)
        for (uint32_t h = 1; h <= 200 && ok; h += 5) {
            if (m12w_geom_make(w, h, &g) != M12W_OK) { ok = 0; break; }
            ok = g.xd % 128 == 0 && g.xd >= g.raster_x && g.xd - g.raster_x < 128 && g.yd % 12 == 0 &&
                 g.yd >= h && g.yd - h < 12 && g.row_bytes * 8 == g.xd && g.raster_x == 2 * w;
        }
    CHECK(ok);
    dmpaper_cases();
    hdr_cases();
    T_DONE();
}
