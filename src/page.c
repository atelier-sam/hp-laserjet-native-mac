#include "page.h"

/* Plus petit multiple de `m` supérieur ou égal à `v` (v <= 2^32 - m, garanti par les plafonds ci-dessous). */
static uint32_t arrondi_sup(uint32_t v, uint32_t m)
{
    return (v + m - 1u) / m * m;
}

m12w_err m12w_geom_make(uint32_t cups_width, uint32_t cups_height, m12w_geom *g)
{
    if (g == NULL)
        return M12W_E_ARG;
    /* Les plafonds sont testés AVANT tout calcul : aucune multiplication ne peut déborder. */
    if (cups_width < M12W_MIN_WIDTH || cups_height == 0 || cups_width > M12W_MAX_WIDTH || cups_height > M12W_MAX_HEIGHT)
        return M12W_E_RANGE;
    g->width = cups_width;
    g->height = cups_height;
    g->video_x = cups_width;
    g->raster_x = 2u * cups_width;
    g->video_y = arrondi_sup(cups_height, M12W_PAD_Y);
    g->raster_y = g->video_y;
    g->xd = arrondi_sup(g->raster_x, M12W_JBIG_BAND);
    g->yd = g->video_y;
    g->row_bytes = g->xd / 8u;
    g->bitmap_bytes = (size_t)g->row_bytes * g->yd;
    if (g->bitmap_bytes > M12W_MAX_BITMAP)
        return M12W_E_RANGE;
    return M12W_OK;
}

/* Table DMPAPER, mesurée (docs §5). Largeur x hauteur en points entiers ; les lignes « tourné » sont les mêmes formats
 * pivotés, quand HP leur donne un code. */
static const struct {
    uint32_t w, h, code;
} PAPIERS[] = {
    {612, 792, 1},   {792, 612, 75},  /* Letter */
    {612, 1008, 5},                   /* Legal */
    {595, 842, 9},   {842, 595, 77},  /* A4 */
    {522, 756, 7},                    /* Executive */
    {612, 936, 41},                   /* 8.5x13 */
    {420, 595, 11},  {595, 420, 78},  /* A5 */
    {297, 420, 70},  {420, 297, 83},  /* A6 */
    {516, 729, 13},  {729, 516, 80},  /* B5 (JIS) */
    {284, 419, 43},  {419, 284, 81},  /* carte postale */
    {567, 420, 69},  {420, 567, 82},  /* carte postale double */
    {297, 684, 20},                   /* enveloppe #10 */
    {279, 540, 37},                   /* Monarch */
    {499, 709, 34},                   /* enveloppe B5 */
    {459, 649, 28},                   /* enveloppe C5 */
    {312, 624, 27},  {624, 312, 113}, /* enveloppe DL */
};

uint32_t m12w_dmpaper(uint32_t page_w, uint32_t page_h)
{
    for (size_t i = 0; i < sizeof PAPIERS / sizeof PAPIERS[0]; i++)
        if (PAPIERS[i].w == page_w && PAPIERS[i].h == page_h)
            return PAPIERS[i].code;
    return 0;
}

m12w_err m12w_page_from_hdr(const m12w_hdr *h, m12w_page *p, const char **why)
{
    static const char *none;
    if (why == NULL)
        why = &none;
    *why = NULL;
    if (h == NULL || p == NULL)
        return M12W_E_ARG;
    /* CUPS_CSPACE_W = 0 (gris), CUPS_ORDER_CHUNKED = 0 : valeurs fixes de l'ABI du raster CUPS. */
    if (h->color_space != 0 || h->bits_color != 8 || h->bits_pixel != 8 || h->color_order != 0) {
        *why = "le raster n'est pas du gris 8 bits (seul cas mesuré chez HP)";
        return M12W_E_INPUT;
    }
    if (h->bytes_per_line != h->width) {
        *why = "cupsBytesPerLine différent de cupsWidth";
        return M12W_E_INPUT;
    }
    const m12w_seuils tuile = m12w_halftone_table(h->compression);
    if (tuile == NULL) {
        *why = "cupsCompression hors de {401, 1} : mode de résolution non offert par le PPD";
        return M12W_E_INPUT;
    }
    const m12w_err e = m12w_geom_make(h->width, h->height, &p->geom);
    if (e != M12W_OK) {
        *why = "dimensions de la page hors des limites";
        return e;
    }
    p->tuile = tuile;
    p->dmpaper = m12w_dmpaper(h->page_w, h->page_h);
    p->copies = h->num_copies;
    p->source = h->media_position == 0 ? 7u : h->media_position;
    p->mediatype = h->media_type;
    p->collate = h->collate;
    p->res_x = h->res_x;
    /* Mesuré (sondes hwres-*) : en mode 401 HP écrit 400 quelle que soit HWResolution ; en mode 1 il recopie
     * HWResolution[1] tel quel (0 compris). Le PPD envoie 600, d'où l'ancienne lecture « 600 en mode 1 ». */
    p->res_y = h->compression == 401 ? 400u : h->res_y;
    return M12W_OK;
}
