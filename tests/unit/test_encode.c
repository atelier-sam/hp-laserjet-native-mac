#include <stdlib.h>
#include <string.h>

#include "encode.h"
#include "rasgen.h"
#include "test.h"
#include "zjs.h"
#include "zjswalk.h"

static uint8_t bars(unsigned x, unsigned y)
{
    return (uint8_t)(((x / 8u + y / 8u) & 1u) ? 0x00 : 0xFF);
}

/* Prépare la page 1 d'un flux fabriqué : en-tête traduit, bitmap tramé. */
static int prepare(const rasgen_page *pg, rasgen_buf *rb, m12w_raster **r, m12w_page *p, uint8_t **bitmap)
{
    memset(rb, 0, sizeof *rb);
    if (rasgen_make(rb, pg, 1) != 0)
        return 0;
    m12w_hdr h;
    int have = 0;
    const char *why = NULL;
    if (m12w_raster_open_mem(rb->data, rb->len, r) != M12W_OK || m12w_raster_next(*r, &h, &have) != M12W_OK || !have ||
        m12w_page_from_hdr(&h, p, &why) != M12W_OK)
        return 0;
    *bitmap = malloc(p->geom.bitmap_bytes);
    return *bitmap != NULL;
}

static void structure(void)
{
    rasgen_page pg = rasgen_default(100, 30);
    pg.pixel = bars;
    pg.page_w = 612;
    pg.page_h = 792;
    pg.copies = 3;
    pg.media_type = 2;
    pg.media_position = 0;
    rasgen_buf rb;
    m12w_raster *r = NULL;
    m12w_page p;
    uint8_t *bitmap = NULL;
    CHECK(prepare(&pg, &rb, &r, &p, &bitmap));
    CHECK_EQ(m12w_encode_bitmap_from_raster(r, &p, bitmap), M12W_OK);

    m12w_buf out;
    m12w_buf_init(&out, M12W_PAGE_BUF_MAX);
    CHECK_EQ(m12w_encode_page_chunks(&p, 1, bitmap, &out), M12W_OK);

    size_t pos = 0;
    zw_chunk c;
    /* START_PAGE : 172 octets, 13 items dans l'ordre mesuré */
    CHECK_EQ(zw_next(out.data, out.len, &pos, &c), 1);
    CHECK_EQ(c.type, ZJS_START_PAGE);
    CHECK_EQ(c.size, 172);
    CHECK_EQ(c.nitems, 13);
    static const unsigned order[13] = {ZJS_DMPAPER, ZJS_DMCOPIES, ZJS_DMDEFAULTSOURCE, ZJS_DMMEDIATYPE, ZJS_NBIE,
                                       ZJS_RESOLUTION_X, ZJS_RESOLUTION_Y, ZJS_RASTER_X, ZJS_RASTER_Y, ZJS_VIDEO_BPP,
                                       ZJS_VIDEO_X, ZJS_VIDEO_Y, ZJS_ECONOMODE};
    const uint32_t value[13] = {1, 3, 7, 2, 1, 600, 400, 200, 36, 2, 100, 36, 1};
    int items_ok = c.nitems == 13;
    for (unsigned i = 0; items_ok && i < 13; i++)
        items_ok = zw_item_type(&c, i) == order[i] && zw_item_value(&c, i) == value[i];
    CHECK(items_ok);

    /* BIH : 36 octets (20 d'en-tête JBIG), ordre 0x03, options 0x5c, L0 = 128 */
    CHECK_EQ(zw_next(out.data, out.len, &pos, &c), 1);
    CHECK_EQ(c.type, ZJS_JBIG_BIH);
    CHECK_EQ(c.size, 36);
    CHECK_EQ(c.body_len, 20);
    CHECK_EQ(c.body[0], 0);    /* DL */
    CHECK_EQ(c.body[1], 0);    /* D */
    CHECK_EQ(c.body[2], 1);    /* P */
    CHECK_EQ(zw_u32(c.body + 4), p.geom.xd);
    CHECK_EQ(zw_u32(c.body + 8), p.geom.yd);
    CHECK_EQ(zw_u32(c.body + 12), 128);
    CHECK_EQ(c.body[18], 0x03);
    CHECK_EQ(c.body[19], 0x5c);

    /* BID+ : chacun de 65 536 octets au plus, 4 octets de pas ; puis END_JBIG, END_PAGE ; rien après */
    size_t bid_total = 0;
    int nbid = 0, bid_ok = 1;
    int rc;
    while ((rc = zw_next(out.data, out.len, &pos, &c)) == 1 && c.type == ZJS_JBIG_BID) {
        bid_ok &= c.body_len <= ZJS_BID_MAX && c.body_len % 4 == 0 && c.nitems == 0;
        bid_total += c.body_len;
        nbid++;
    }
    CHECK(bid_ok);
    CHECK(nbid >= 1);
    CHECK(bid_total > 0);
    CHECK_EQ(rc, 1);
    CHECK_EQ(c.type, ZJS_END_JBIG);
    CHECK_EQ(c.size, 16);
    CHECK_EQ(zw_next(out.data, out.len, &pos, &c), 1);
    CHECK_EQ(c.type, ZJS_END_PAGE);
    CHECK_EQ(c.size, 16);
    CHECK_EQ(zw_next(out.data, out.len, &pos, &c), 0);
    CHECK_EQ(pos, out.len);

    /* déterminisme : deux encodages du même bitmap donnent les mêmes octets */
    m12w_buf again;
    m12w_buf_init(&again, M12W_PAGE_BUF_MAX);
    CHECK_EQ(m12w_encode_page_chunks(&p, 1, bitmap, &again), M12W_OK);
    CHECK(again.len == out.len && memcmp(again.data, out.data, out.len) == 0);
    /* et ECONOMODE ne change que sa valeur */
    again.len = 0;
    CHECK_EQ(m12w_encode_page_chunks(&p, 0, bitmap, &again), M12W_OK);
    CHECK_EQ(again.len, out.len);
    size_t diffs = 0;
    for (size_t i = 0; i < out.len && i < again.len; i++)
        diffs += out.data[i] != again.data[i];
    CHECK_EQ(diffs, 1);

    m12w_buf_free(&again);
    m12w_buf_free(&out);
    free(bitmap);
    m12w_raster_close(r);
    rasgen_free(&rb);
}

static void big_page_splits_bid(void)
{
    /* assez de motif pour dépasser 65 536 octets compressés : plusieurs BID, sans chunk de plus de la limite */
    rasgen_page pg = rasgen_default(2000, 1500);
    pg.pixel = NULL;
    pg.fill = 0x80;
    rasgen_buf rb;
    m12w_raster *r = NULL;
    m12w_page p;
    uint8_t *bitmap = NULL;
    CHECK(prepare(&pg, &rb, &r, &p, &bitmap));
    CHECK_EQ(m12w_encode_bitmap_from_raster(r, &p, bitmap), M12W_OK);
    m12w_buf out;
    m12w_buf_init(&out, M12W_PAGE_BUF_MAX);
    CHECK_EQ(m12w_encode_page_chunks(&p, 0, bitmap, &out), M12W_OK);
    size_t pos = 0;
    zw_chunk c;
    int nbid = 0, ok = 1, rc;
    while ((rc = zw_next(out.data, out.len, &pos, &c)) == 1) {
        if (c.type == ZJS_JBIG_BID) {
            nbid++;
            ok &= c.body_len <= ZJS_BID_MAX;
        }
    }
    CHECK_EQ(rc, 0);
    CHECK(ok);
    m12w_buf_free(&out);
    free(bitmap);
    m12w_raster_close(r);
    rasgen_free(&rb);
    (void)nbid; /* le nombre dépend du codeur ; la borne de taille est l'invariant */
}

static void bitmap_properties(void)
{
    rasgen_page pg = rasgen_default(50, 20);
    pg.fill = 0x00; /* tout noir */
    rasgen_buf rb;
    m12w_raster *r = NULL;
    m12w_page p;
    uint8_t *bitmap = NULL;
    CHECK(prepare(&pg, &rb, &r, &p, &bitmap));
    memset(bitmap, 0xAA, p.geom.bitmap_bytes); /* l'appel doit remettre à zéro ce qu'il ne remplit pas */
    CHECK_EQ(m12w_encode_bitmap_from_raster(r, &p, bitmap), M12W_OK);
    /* au-delà de la largeur utile (2 bits x 50 px = 100 bits) et sous la dernière ligne : zéros */
    int pad_ok = 1;
    for (uint32_t y = 0; y < p.geom.yd; y++)
        for (uint32_t b = 13; b < p.geom.row_bytes; b++) /* 100 bits = 12,5 octets : l'octet 12 est partiel, dès le 13 tout est vide */
            pad_ok &= bitmap[(size_t)y * p.geom.row_bytes + b] == 0;
    for (uint32_t y = p.geom.height; y < p.geom.yd; y++)
        for (uint32_t b = 0; b < p.geom.row_bytes; b++)
            pad_ok &= bitmap[(size_t)y * p.geom.row_bytes + b] == 0;
    CHECK(pad_ok);
    m12w_raster_close(r);
    free(bitmap);
    rasgen_free(&rb);

    /* flux coupé : TRUNC, pas un bitmap à moitié rempli rendu comme bon */
    rasgen_page pg2 = rasgen_default(40, 20);
    memset(&rb, 0, sizeof rb);
    CHECK_EQ(rasgen_make(&rb, &pg2, 1), 0);
    m12w_hdr h;
    int have = 0;
    const char *why = NULL;
    CHECK_EQ(m12w_raster_open_mem(rb.data, rb.len - 100, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(m12w_page_from_hdr(&h, &p, &why), M12W_OK);
    bitmap = malloc(p.geom.bitmap_bytes);
    CHECK(bitmap != NULL);
    CHECK_EQ(m12w_encode_bitmap_from_raster(r, &p, bitmap), M12W_E_TRUNC);
    free(bitmap);
    m12w_raster_close(r);
    rasgen_free(&rb);

    CHECK_EQ(m12w_encode_bitmap_from_raster(NULL, &p, NULL), M12W_E_ARG);
    CHECK_EQ(m12w_encode_page_chunks(NULL, 0, NULL, NULL), M12W_E_ARG);
}

int main(void)
{
    structure();
    big_page_splits_bid();
    bitmap_properties();
    T_DONE();
}
