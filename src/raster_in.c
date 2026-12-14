#include "raster_in.h"

#include <errno.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

/* Signatures, lues comme un mot de 32 bits natif (c'est ainsi que libcups les définit). Le mot inversé est un flux écrit
 * dans l'autre boutisme : tous les champs de 32 bits de l'en-tête sont alors à retourner. */
#define SYNC_V3 0x52615333u      /* RaS3 : en-tête de 1796 octets, lignes brutes */
#define SYNC_V3_REV 0x33536152u
#define SYNC_V1 0x52615374u      /* RaSt : en-tête de 420 octets, lignes brutes */
#define SYNC_V1_REV 0x74536152u
#define SYNC_V2 0x52615332u      /* RaS2 : en-tête de 1796 octets, lignes RLE */
#define SYNC_V2_REV 0x32536152u

#define HDR_V1_LEN 420u
#define HDR_V2_LEN 1796u

/* Décalages de cups_page_header2_t (/usr/include/cups/raster.h). test_raster_ref.c (field_offsets) les vérifie un par un,
 * avec une valeur distincte par champ, dans une structure cups_page_header2_t réelle. */
#define OFF_COLLATE 264u
#define OFF_HWRES 276u
#define OFF_MEDIA_POSITION 324u
#define OFF_NUM_COPIES 340u
#define OFF_PAGESIZE 352u
#define OFF_WIDTH 372u
#define OFF_HEIGHT 376u
#define OFF_MEDIA_TYPE 380u
#define OFF_BITS_COLOR 384u
#define OFF_BITS_PIXEL 388u
#define OFF_BPL 392u
#define OFF_ORDER 396u
#define OFF_SPACE 400u
#define OFF_COMPRESSION 404u

#define ORDER_CHUNKED 0u
#define SRC_BUF (1u << 16)
#define POLL_MS 1000 /* au bout de ce délai sans octet, `stop` est relu */

struct m12w_raster {
    int fd;                     /* >= 0 : descripteur ; -1 : tampon mémoire */
    int (*stop)(void);
    const uint8_t *mem;
    size_t mem_len, mem_pos;
    size_t chunk;               /* > 0 : au plus `chunk` octets par remplissage (tampon mémoire, pour les tests) */
    uint8_t buf[SRC_BUF];       /* tampon de la source ; interne : rien n'est lu « en avance » hors de nos propres décisions */
    size_t b_pos, b_end;
    int eof;
    m12w_err failed;            /* erreur de flux : définitive */
    int empty;                  /* flux vide : aucune signature, aucune page */
    int swapped, v1, compressed;
    /* page courante */
    int in_page;
    uint32_t order, bpl, bpp;
    uint64_t rows_left;
    uint8_t *line;              /* RLE : la ligne décodée, répétée repeat_left fois */
    size_t line_cap;
    uint32_t repeat_left;
};

static m12w_err fail(struct m12w_raster *r, m12w_err e)
{
    r->failed = e;
    return e;
}

/* Remplit le tampon (vide) depuis la source. À la sortie OK : octets disponibles, ou r->eof. */
static m12w_err src_fill(struct m12w_raster *r)
{
    r->b_pos = r->b_end = 0;
    if (r->fd < 0) {
        size_t take = r->mem_len - r->mem_pos;
        if (take > sizeof r->buf)
            take = sizeof r->buf;
        if (r->chunk > 0 && take > r->chunk)
            take = r->chunk;
        if (take == 0) {
            r->eof = 1;
            return M12W_OK;
        }
        memcpy(r->buf, r->mem + r->mem_pos, take);
        r->mem_pos += take;
        r->b_end = take;
        return M12W_OK;
    }
    for (;;) {
        if (r->stop != NULL && r->stop())
            return M12W_E_STOP;
        struct pollfd p = {.fd = r->fd, .events = POLLIN, .revents = 0};
        const int n = poll(&p, 1, r->stop != NULL ? POLL_MS : -1);
        if (n < 0) {
            if (errno == EINTR)
                continue; /* SIGTERM : la boucle relit `stop` */
            return M12W_E_IO;
        }
        if (n == 0)
            continue;
        const ssize_t got = read(r->fd, r->buf, sizeof r->buf);
        if (got > 0) {
            r->b_end = (size_t)got;
            return M12W_OK;
        }
        if (got == 0) {
            r->eof = 1;
            return M12W_OK;
        }
        if (errno == EINTR || errno == EAGAIN)
            continue;
        return M12W_E_IO;
    }
}

/* Lit `n` octets dans `dst` (NULL = les jeter). *got < n seulement à la fin de la source. */
static m12w_err src_take(struct m12w_raster *r, uint8_t *dst, size_t n, size_t *got)
{
    size_t done = 0;
    while (done < n) {
        if (r->b_pos == r->b_end) {
            if (r->eof)
                break;
            const m12w_err e = src_fill(r);
            if (e != M12W_OK) {
                *got = done;
                return e;
            }
            if (r->b_pos == r->b_end)
                break;
        }
        size_t k = n - done;
        if (k > r->b_end - r->b_pos)
            k = r->b_end - r->b_pos;
        if (dst != NULL)
            memcpy(dst + done, r->buf + r->b_pos, k);
        r->b_pos += k;
        done += k;
    }
    *got = done;
    return M12W_OK;
}

/* Un octet : TRUNC si la source s'arrête. */
static m12w_err take_byte(struct m12w_raster *r, uint8_t *b)
{
    size_t got;
    const m12w_err e = src_take(r, b, 1, &got);
    if (e != M12W_OK)
        return e;
    return got == 1 ? M12W_OK : M12W_E_TRUNC;
}

static m12w_err open_common(struct m12w_raster *r, m12w_raster **out)
{
    uint8_t s[4];
    size_t got;
    m12w_err e = src_take(r, s, sizeof s, &got);
    if (e != M12W_OK) {
        free(r);
        return e;
    }
    if (got == 0) { /* flux vide : une fin propre sans page */
        r->empty = 1;
        *out = r;
        return M12W_OK;
    }
    if (got < sizeof s) {
        free(r);
        return M12W_E_TRUNC;
    }
    uint32_t w;
    memcpy(&w, s, sizeof w);
    switch (w) {
    case SYNC_V3:
    case SYNC_V3_REV:
        break;
    case SYNC_V1:
    case SYNC_V1_REV:
        r->v1 = 1;
        break;
    case SYNC_V2:
    case SYNC_V2_REV:
        r->compressed = 1;
        break;
    default: /* UNIR (raster Apple), PWG « PwgR », du texte : hors périmètre */
        free(r);
        return M12W_E_INPUT;
    }
    r->swapped = w == SYNC_V3_REV || w == SYNC_V1_REV || w == SYNC_V2_REV;
    *out = r;
    return M12W_OK;
}

m12w_err m12w_raster_open_fd(int fd, int (*stop)(void), m12w_raster **out)
{
    if (fd < 0 || out == NULL)
        return M12W_E_ARG;
    struct m12w_raster *r = calloc(1, sizeof *r);
    if (r == NULL)
        return M12W_E_NOMEM;
    r->fd = fd;
    r->stop = stop;
    return open_common(r, out);
}

m12w_err m12w_raster_open_mem_chunked(const uint8_t *data, size_t len, size_t chunk, m12w_raster **out)
{
    if ((data == NULL && len != 0) || out == NULL)
        return M12W_E_ARG;
    struct m12w_raster *r = calloc(1, sizeof *r);
    if (r == NULL)
        return M12W_E_NOMEM;
    r->fd = -1;
    r->mem = data;
    r->mem_len = len;
    r->chunk = chunk;
    return open_common(r, out);
}

m12w_err m12w_raster_open_mem(const uint8_t *data, size_t len, m12w_raster **out)
{
    return m12w_raster_open_mem_chunked(data, len, 0, out);
}

static uint32_t field(const struct m12w_raster *r, const uint8_t *hdr, size_t off)
{
    uint32_t v;
    memcpy(&v, hdr + off, sizeof v);
    return r->swapped ? __builtin_bswap32(v) : v;
}

/* Décode le groupe de lignes suivant du flux RLE dans r->line et arme repeat_left. Format (spec-raster de CUPS) : un octet
 * « répétitions de la ligne - 1 », puis des segments jusqu'à cupsBytesPerLine octets : un octet n < 128 = le pixel suivant
 * (bpp octets) répété n+1 fois ; n >= 128 = les 257-n pixels suivants, tels quels. */
static m12w_err rle_group(struct m12w_raster *r)
{
    if (r->line_cap < r->bpl) {
        uint8_t *nl = realloc(r->line, r->bpl);
        if (nl == NULL)
            return M12W_E_NOMEM;
        r->line = nl;
        r->line_cap = r->bpl;
    }
    uint8_t b;
    m12w_err e = take_byte(r, &b);
    if (e != M12W_OK)
        return e;
    const uint32_t repeat = (uint32_t)b + 1u;
    if (repeat > r->rows_left)
        return M12W_E_INPUT; /* le groupe déborde de la page */
    size_t pos = 0;
    while (pos < r->bpl) {
        if ((e = take_byte(r, &b)) != M12W_OK)
            return e;
        size_t got;
        if (b & 0x80u) {
            const size_t bytes = (257u - (size_t)b) * r->bpp;
            if (bytes > r->bpl - pos)
                return M12W_E_INPUT;
            if ((e = src_take(r, r->line + pos, bytes, &got)) != M12W_OK)
                return e;
            if (got < bytes)
                return M12W_E_TRUNC;
            pos += bytes;
        } else {
            const size_t px = (size_t)b + 1u;
            if (px * r->bpp > r->bpl - pos)
                return M12W_E_INPUT;
            if ((e = src_take(r, r->line + pos, r->bpp, &got)) != M12W_OK)
                return e;
            if (got < r->bpp)
                return M12W_E_TRUNC;
            for (size_t i = 1; i < px; i++)
                memcpy(r->line + pos + i * r->bpp, r->line + pos, r->bpp);
            pos += px * r->bpp;
        }
    }
    r->repeat_left = repeat;
    return M12W_OK;
}

/* Saute les lignes restantes de la page courante. */
static m12w_err skip_rows(struct m12w_raster *r)
{
    if (r->order != ORDER_CHUNKED)
        return M12W_E_INPUT; /* la longueur d'une page à plans séparés n'est pas calculée : on ne devine pas où finit la page */
    if (!r->compressed) {
        uint64_t left = r->rows_left * r->bpl;
        while (left > 0) {
            const size_t k = left > (1u << 20) ? (size_t)(1u << 20) : (size_t)left;
            size_t got;
            const m12w_err e = src_take(r, NULL, k, &got);
            if (e != M12W_OK)
                return e;
            if (got < k)
                return M12W_E_TRUNC;
            left -= k;
        }
    } else {
        while (r->rows_left > 0) {
            if (r->repeat_left == 0) {
                const m12w_err e = rle_group(r);
                if (e != M12W_OK)
                    return e;
            }
            const uint64_t n = r->repeat_left < r->rows_left ? r->repeat_left : r->rows_left;
            r->repeat_left -= (uint32_t)n;
            r->rows_left -= n;
        }
    }
    r->rows_left = 0;
    return M12W_OK;
}

m12w_err m12w_raster_next(m12w_raster *r, m12w_hdr *h, int *have)
{
    if (r == NULL || h == NULL || have == NULL)
        return M12W_E_ARG;
    *have = 0;
    if (r->failed != M12W_OK)
        return r->failed;
    if (r->empty)
        return M12W_OK;
    m12w_err e;
    if (r->rows_left > 0 && (e = skip_rows(r)) != M12W_OK)
        return fail(r, e);
    r->in_page = 0;
    r->repeat_left = 0;
    uint8_t hdr[HDR_V2_LEN];
    const size_t hlen = r->v1 ? HDR_V1_LEN : HDR_V2_LEN;
    size_t got;
    if ((e = src_take(r, hdr, hlen, &got)) != M12W_OK)
        return fail(r, e);
    if (got == 0)
        return M12W_OK; /* fin propre : aucun octet après la dernière page */
    if (got < hlen)
        return fail(r, M12W_E_TRUNC);
    const uint32_t bpl = field(r, hdr, OFF_BPL), height = field(r, hdr, OFF_HEIGHT);
    if (bpl > M12W_RASTER_LINE_MAX)
        return fail(r, M12W_E_INPUT);
    if (bpl == 0 || height == 0)
        return fail(r, M12W_E_TRUNC); /* un en-tête complet qui ne porte aucune ligne n'est pas une page */
    h->width = field(r, hdr, OFF_WIDTH);
    h->height = height;
    h->bits_color = field(r, hdr, OFF_BITS_COLOR);
    h->bits_pixel = field(r, hdr, OFF_BITS_PIXEL);
    h->bytes_per_line = bpl;
    h->color_order = field(r, hdr, OFF_ORDER);
    h->color_space = field(r, hdr, OFF_SPACE);
    h->compression = field(r, hdr, OFF_COMPRESSION);
    h->res_x = field(r, hdr, OFF_HWRES);
    h->res_y = field(r, hdr, OFF_HWRES + 4u);
    h->page_w = field(r, hdr, OFF_PAGESIZE);
    h->page_h = field(r, hdr, OFF_PAGESIZE + 4u);
    h->num_copies = field(r, hdr, OFF_NUM_COPIES);
    h->media_position = field(r, hdr, OFF_MEDIA_POSITION);
    h->media_type = field(r, hdr, OFF_MEDIA_TYPE);
    h->collate = field(r, hdr, OFF_COLLATE);
    r->order = h->color_order;
    r->bpl = bpl;
    r->bpp = (h->bits_pixel + 7u) / 8u;
    if (r->bpp == 0 || r->bpp > bpl)
        r->bpp = 1; /* libcups fait de même pour un champ nul ; un pixel plus large que la ligne ne peut pas se décoder */
    r->rows_left = height;
    r->in_page = 1;
    *have = 1;
    return M12W_OK;
}

m12w_err m12w_raster_row(m12w_raster *r, uint8_t *row, size_t len)
{
    if (r == NULL || row == NULL || len == 0)
        return M12W_E_ARG;
    if (r->failed != M12W_OK)
        return r->failed;
    if (!r->in_page || r->rows_left == 0)
        return M12W_E_TRUNC; /* pas de page ouverte, ou toutes ses lignes sont lues */
    if (len != r->bpl)
        return M12W_E_ARG;
    if (r->order != ORDER_CHUNKED)
        return fail(r, M12W_E_INPUT);
    m12w_err e = M12W_OK;
    if (!r->compressed) {
        size_t got;
        e = src_take(r, row, len, &got);
        if (e == M12W_OK && got < len)
            e = M12W_E_TRUNC;
    } else {
        if (r->repeat_left == 0)
            e = rle_group(r);
        if (e == M12W_OK) {
            memcpy(row, r->line, len);
            r->repeat_left--;
        }
    }
    if (e != M12W_OK)
        return fail(r, e);
    r->rows_left--;
    return M12W_OK;
}

void m12w_raster_close(m12w_raster *r)
{
    if (r == NULL)
        return;
    free(r->line);
    free(r);
}
