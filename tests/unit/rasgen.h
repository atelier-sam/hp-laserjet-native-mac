/* Fabrique de flux raster CUPS pour les tests : écrit des pages par l'API d'ÉCRITURE de libcups (cupsRasterOpenIO en
 * CUPS_RASTER_WRITE) dans un tampon mémoire. Ainsi les tests lisent un flux que libcups sait relire, sans fichier gelé,
 * et la forme d'une page (dimensions, résolution, mode) se règle par les champs de m12w_rasgen_page. Réservé aux tests :
 * le filtre lui-même ne lit plus par libcups (src/raster_in.c est son propre lecteur) : libcups ne sert aux tests que
 * d'écrivain de référence ici et d'oracle de relecture (test_raster_ref.c, fuzz_raster.c). */
#ifndef M12W_RASGEN_H
#define M12W_RASGEN_H

#include <cups/raster.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>

typedef struct {
    uint8_t *data;
    size_t len, cap;
} rasgen_buf;

typedef struct rasgen_page {
    unsigned width, height;
    unsigned page_w, page_h;     /* PageSize en points */
    unsigned res_x, res_y;       /* HWResolution */
    unsigned compression;        /* cupsCompression : 401 ou 1 */
    unsigned copies;
    unsigned media_position, media_type;
    unsigned collate;
    unsigned bits_color, bits_pixel, bytes_per_line; /* 0 = valeur de la page grise 8 bits standard */
    int color_space;             /* -1 = gris (CUPS_CSPACE_W) */
    uint8_t fill;                /* valeur de tous les pixels, sauf si `pixel` ou `pixel2` est fourni */
    uint8_t (*pixel)(unsigned x, unsigned y);
    /* Variante qui voit la page (dimensions, graine) : pour les motifs aléatoires reproductibles de genras. */
    uint8_t (*pixel2)(const struct rasgen_page *pg, unsigned x, unsigned y);
    unsigned seed;
} rasgen_page;

static inline rasgen_page rasgen_default(unsigned w, unsigned h)
{
    rasgen_page p;
    memset(&p, 0, sizeof p);
    p.width = w;
    p.height = h;
    p.page_w = 595;
    p.page_h = 842;
    p.res_x = 600;
    p.res_y = 600;
    p.compression = 401;
    p.copies = 1;
    p.color_space = -1;
    p.fill = 0xFF;
    return p;
}

static inline ssize_t rasgen_write_cb(void *ctx, unsigned char *b, size_t n)
{
    rasgen_buf *o = ctx;
    if (o->len + n > o->cap) {
        size_t nc = o->cap ? o->cap : 4096;
        while (nc < o->len + n)
            nc *= 2;
        uint8_t *nd = realloc(o->data, nc);
        if (nd == NULL)
            return -1;
        o->data = nd;
        o->cap = nc;
    }
    memcpy(o->data + o->len, b, n);
    o->len += n;
    return (ssize_t)n;
}

/* Écrit `n` pages dans `out` (qui doit être mis à zéro avant), dans le mode d'écriture de libcups demandé :
 * CUPS_RASTER_WRITE (lignes brutes) ou CUPS_RASTER_WRITE_COMPRESSED (lignes en RLE : le fuzz du lecteur s'en sert).
 * Rend 0 si tout a été écrit. */
static inline int rasgen_make_mode(rasgen_buf *out, const rasgen_page *pages, unsigned n, cups_mode_t mode)
{
    cups_raster_t *r = cupsRasterOpenIO(rasgen_write_cb, out, mode);
    if (r == NULL)
        return -1;
    for (unsigned i = 0; i < n; i++) {
        const rasgen_page *p = &pages[i];
        cups_page_header2_t h;
        memset(&h, 0, sizeof h);
        h.cupsWidth = p->width;
        h.cupsHeight = p->height;
        h.cupsBitsPerColor = p->bits_color ? p->bits_color : 8;
        h.cupsBitsPerPixel = p->bits_pixel ? p->bits_pixel : 8;
        h.cupsBytesPerLine = p->bytes_per_line ? p->bytes_per_line : p->width;
        h.cupsColorOrder = CUPS_ORDER_CHUNKED;
        h.cupsColorSpace = p->color_space < 0 ? CUPS_CSPACE_W : (cups_cspace_t)p->color_space;
        h.cupsCompression = p->compression;
        h.HWResolution[0] = p->res_x;
        h.HWResolution[1] = p->res_y;
        h.PageSize[0] = p->page_w;
        h.PageSize[1] = p->page_h;
        h.NumCopies = p->copies;
        h.MediaPosition = p->media_position;
        h.cupsMediaType = p->media_type;
        h.Collate = p->collate;
        if (!cupsRasterWriteHeader2(r, &h)) {
            cupsRasterClose(r);
            return -1;
        }
        uint8_t *row = malloc(h.cupsBytesPerLine ? h.cupsBytesPerLine : 1u);
        if (row == NULL) {
            cupsRasterClose(r);
            return -1;
        }
        for (unsigned y = 0; y < p->height; y++) {
            for (unsigned x = 0; x < h.cupsBytesPerLine; x++)
                row[x] = p->pixel2 != NULL ? p->pixel2(p, x, y) : p->pixel != NULL ? p->pixel(x, y) : p->fill;
            if (cupsRasterWritePixels(r, row, h.cupsBytesPerLine) != h.cupsBytesPerLine) {
                free(row);
                cupsRasterClose(r);
                return -1;
            }
        }
        free(row);
    }
    cupsRasterClose(r);
    return 0;
}

static inline int rasgen_make(rasgen_buf *out, const rasgen_page *pages, unsigned n)
{
    return rasgen_make_mode(out, pages, n, CUPS_RASTER_WRITE);
}

static inline void rasgen_free(rasgen_buf *b)
{
    free(b->data);
    b->data = NULL;
    b->len = b->cap = 0;
}

#endif
