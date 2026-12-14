#include "encode.h"

#include <stdlib.h>
#include <string.h>

#include "halftone.h"
#include "jbigw.h"
#include "zjs.h"

m12w_err m12w_encode_bitmap_from_raster(m12w_raster *r, const m12w_page *p, uint8_t *bitmap)
{
    if (r == NULL || p == NULL || bitmap == NULL)
        return M12W_E_ARG;
    const m12w_geom *g = &p->geom;
    memset(bitmap, 0, g->bitmap_bytes); /* remplissage à droite et en bas : 0, comme chez HP (§7) */
    uint8_t *row = malloc(g->width);
    if (row == NULL)
        return M12W_E_NOMEM;
    m12w_err e = M12W_OK;
    for (uint32_t y = 0; y < g->height && e == M12W_OK; y++) {
        e = m12w_raster_row(r, row, g->width);
        if (e == M12W_OK)
            e = m12w_halftone_row(p->tuile, y, row, g->width, bitmap + (size_t)y * g->row_bytes, g->row_bytes);
    }
    free(row);
    return e;
}

m12w_err m12w_encode_page_chunks(const m12w_page *p, int econo, const uint8_t *bitmap, m12w_buf *out)
{
    if (p == NULL || bitmap == NULL || out == NULL)
        return M12W_E_ARG;
    const m12w_geom *g = &p->geom;
    /* Les 13 items de START_PAGE, dans l'ordre mesuré (§4). */
    const zjs_item items[] = {
        {ZJS_DMPAPER, p->dmpaper},        {ZJS_DMCOPIES, p->copies},      {ZJS_DMDEFAULTSOURCE, p->source},
        {ZJS_DMMEDIATYPE, p->mediatype},  {ZJS_NBIE, 1},                  {ZJS_RESOLUTION_X, p->res_x},
        {ZJS_RESOLUTION_Y, p->res_y},     {ZJS_RASTER_X, g->raster_x},    {ZJS_RASTER_Y, g->raster_y},
        {ZJS_VIDEO_BPP, 2},               {ZJS_VIDEO_X, g->video_x},      {ZJS_VIDEO_Y, g->video_y},
        {ZJS_ECONOMODE, econo ? 1u : 0u},
    };
    m12w_jbig_out jo;
    m12w_err e = m12w_jbig_encode(bitmap, g->xd, g->yd, &jo);
    if (e != M12W_OK)
        return e;
    if ((e = zjs_put_chunk(out, ZJS_START_PAGE, items, sizeof items / sizeof items[0])) == M12W_OK &&
        (e = zjs_put_payload_chunk(out, ZJS_JBIG_BIH, jo.bih, M12W_JBIG_BIH_LEN)) == M12W_OK &&
        (e = zjs_put_bid(out, jo.bid, jo.bid_len)) == M12W_OK && (e = zjs_put_chunk(out, ZJS_END_JBIG, NULL, 0)) == M12W_OK)
        e = zjs_put_chunk(out, ZJS_END_PAGE, NULL, 0);
    m12w_jbig_free(&jo);
    return e;
}
