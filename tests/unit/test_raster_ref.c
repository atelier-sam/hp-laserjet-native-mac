/* Lecteur raster natif (src/raster_in.c) CONTRE libcups : libcups est l'écrivain de référence (rasgen.h) ET l'oracle de
 * relecture. Sur tout flux valide que libcups sait écrire, notre lecteur doit rendre les mêmes en-têtes et les mêmes lignes,
 * quels que soient le boutisme, la compression, la façon dont les octets arrivent et le nombre de lignes lues avant la page
 * suivante. Sur les flux malformés, il n'y a pas d'oracle (libcups ne les juge pas pareil) : on vérifie le contrat du
 * lecteur — jamais un faux « fin propre », erreur définitive, aucun débordement (voir `make sanitize`). */
#include <cups/raster.h>
#include <errno.h>
#include <signal.h>
#include <string.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "rasgen.h"
#include "raster_in.h"
#include "test.h"

/* ---------- l'oracle : libcups relit un tampon ---------- */

typedef struct {
    const uint8_t *d;
    size_t len, pos;
} memsrc;

static ssize_t memsrc_read(void *c, unsigned char *b, size_t n)
{
    memsrc *m = c;
    size_t left = m->len - m->pos;
    if (n > left)
        n = left;
    memcpy(b, m->d + m->pos, n);
    m->pos += n;
    return (ssize_t)n;
}

/* ---------- motifs de pixels : de quoi exercer toutes les branches du RLE ---------- */

static uint32_t mix(uint32_t a, uint32_t b, uint32_t c)
{
    uint32_t h = a * 0x9E3779B1u ^ (b + 0x7F4A7C15u) * 0x85EBCA6Bu ^ (c + 0x165667B1u) * 0xC2B2AE35u;
    h ^= h >> 15;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12;
    return h;
}

static uint8_t pattern(const rasgen_page *p, unsigned x, unsigned y)
{
    switch (p->seed & 3u) {
    case 0:  return (uint8_t)p->seed;                         /* aplat : toutes les lignes se répètent */
    case 1:  return (uint8_t)(x * 5u + y);                    /* dégradé : que des suites littérales, lignes distinctes */
    case 2:  return (uint8_t)mix(p->seed, x, y);              /* bruit */
    default: {                                                /* plages égales, de longueurs et de répétitions variées */
        const unsigned run = 1u + (p->seed >> 2) % 200u, rep = 1u + (p->seed >> 10) % 300u;
        return (uint8_t)(mix(p->seed, x / run, y / rep) & 0xC0u);
    }
    }
}

typedef struct {
    unsigned w, h, bits_pixel, bytes_per_line; /* bytes_per_line 0 = w */
} shape;

static const shape SHAPES[] = {
    {1, 3, 8, 0},   {2, 300, 8, 0},  {17, 40, 8, 0},  {127, 5, 8, 0},  {128, 260, 8, 0}, {129, 3, 8, 0},   {255, 2, 8, 0},
    {256, 520, 8, 0}, {257, 3, 8, 0}, {600, 12, 8, 0}, {5, 9, 16, 10},  {7, 6, 24, 21},   {40, 4, 32, 160},
};
#define NSHAPES (sizeof SHAPES / sizeof SHAPES[0])

static rasgen_page make_page(const shape *s, unsigned seed)
{
    rasgen_page p = rasgen_default(s->w, s->h);
    p.bits_pixel = s->bits_pixel;
    p.bytes_per_line = s->bytes_per_line;
    if (s->bits_pixel > 8)
        p.color_space = CUPS_CSPACE_RGB;
    p.pixel2 = pattern;
    p.seed = seed;
    p.copies = 1u + seed % 4u;
    p.res_y = seed % 2u ? 400u : 600u;
    p.compression = seed % 2u ? 401u : 1u;
    p.media_position = seed % 5u;
    p.media_type = seed % 7u;
    p.collate = seed % 2u;
    return p;
}

/* ---------- comparaison avec l'oracle ---------- */

enum { SRC_MEM = 0, SRC_PIPE };

typedef struct {
    int source;
    size_t chunk;        /* SRC_MEM : octets par remplissage ; SRC_PIPE : octets par write() */
    int partial;         /* 1 : ne lire que la moitié des lignes de chaque page avant de passer à la suivante */
} readmode;

static int same_header(const m12w_hdr *h, const cups_page_header2_t *o)
{
    return h->width == o->cupsWidth && h->height == o->cupsHeight && h->bits_color == o->cupsBitsPerColor &&
           h->bits_pixel == o->cupsBitsPerPixel && h->bytes_per_line == o->cupsBytesPerLine &&
           h->color_order == (uint32_t)o->cupsColorOrder && h->color_space == (uint32_t)o->cupsColorSpace &&
           h->compression == o->cupsCompression && h->res_x == o->HWResolution[0] && h->res_y == o->HWResolution[1] &&
           h->page_w == o->PageSize[0] && h->page_h == o->PageSize[1] && h->num_copies == o->NumCopies &&
           h->media_position == o->MediaPosition && h->media_type == o->cupsMediaType &&
           h->collate == (uint32_t)o->Collate;
}

/* Lit `d` des deux façons et compare tout ; rend le nombre de pages lues. */
static unsigned diff_read(const uint8_t *d, size_t len, readmode m)
{
    m12w_raster *r = NULL;
    pid_t kid = -1;
    int fds[2] = {-1, -1};
    if (m.source == SRC_PIPE) {
        CHECK_EQ(pipe(fds), 0);
        kid = fork();
        if (kid == 0) {
            close(fds[0]);
            for (size_t off = 0; off < len;) {
                const size_t n = len - off < m.chunk ? len - off : m.chunk;
                if (write(fds[1], d + off, n) != (ssize_t)n)
                    _exit(1);
                off += n;
            }
            _exit(0);
        }
        close(fds[1]);
        CHECK_EQ(m12w_raster_open_fd(fds[0], NULL, &r), M12W_OK);
    } else {
        CHECK_EQ(m12w_raster_open_mem_chunked(d, len, m.chunk, &r), M12W_OK);
    }
    memsrc ms = {d, len, 0};
    cups_raster_t *o = cupsRasterOpenIO(memsrc_read, &ms, CUPS_RASTER_READ);
    CHECK(o != NULL);
    unsigned pages = 0;
    for (; r != NULL && o != NULL;) {
        m12w_hdr h;
        cups_page_header2_t oh;
        int have = 0;
        const m12w_err e = m12w_raster_next(r, &h, &have);
        const unsigned ohave = cupsRasterReadHeader2(o, &oh);
        CHECK_EQ(e, M12W_OK);
        CHECK_EQ(have, ohave);
        if (!have || !ohave || e != M12W_OK)
            break;
        pages++;
        CHECK(same_header(&h, &oh));
        uint8_t *a = malloc(h.bytes_per_line), *b = malloc(h.bytes_per_line);
        CHECK(a != NULL && b != NULL);
        /* libcups ne saute pas les lignes non lues avant l'en-tête suivant (la doc de l'API le demande à l'appelant) :
         * l'oracle les lit toutes, nous seulement la moitié en mode partiel, et c'est à NOUS de tomber juste ensuite. */
        const unsigned rows = m.partial ? h.height / 2u : h.height;
        unsigned bad = 0;
        for (unsigned y = 0; y < h.height; y++) {
            const unsigned got = cupsRasterReadPixels(o, b, h.bytes_per_line);
            if (y >= rows)
                continue;
            const m12w_err re = m12w_raster_row(r, a, h.bytes_per_line);
            if (bad == 0 && (re != M12W_OK || got != h.bytes_per_line || memcmp(a, b, h.bytes_per_line) != 0))
                bad = y + 1u;
        }
        CHECK_EQ(bad, 0);
        free(a);
        free(b);
        if (bad != 0)
            break;
    }
    if (o != NULL)
        cupsRasterClose(o);
    m12w_raster_close(r);
    if (kid > 0) {
        int st = 0;
        close(fds[0]);
        CHECK(waitpid(kid, &st, 0) == kid && WIFEXITED(st) && WEXITSTATUS(st) == 0);
    }
    return pages;
}

static void differential(void)
{
    static const cups_mode_t modes[] = {CUPS_RASTER_WRITE, CUPS_RASTER_WRITE_COMPRESSED, CUPS_RASTER_WRITE_PWG};
    static const size_t chunks[] = {0, 1, 7, 4093};
    for (size_t m = 0; m < sizeof modes / sizeof modes[0]; m++) {
        for (size_t i = 0; i < NSHAPES; i++) {
            /* Les pixels de 16 bits d'un flux gros-boutiste (le PWG en est un) sont retournés par libcups à la lecture ;
             * nous rendons les octets tels qu'écrits (le filtre ne lit que du gris 8 bits, page.c refuse le reste). */
            if (modes[m] == CUPS_RASTER_WRITE_PWG && (SHAPES[i].bits_pixel == 16 || SHAPES[(i + 3) % NSHAPES].bits_pixel == 16))
                continue;
            for (unsigned seed = 0; seed < 8; seed++) {
                rasgen_page pg[2] = {make_page(&SHAPES[i], seed), make_page(&SHAPES[(i + 3) % NSHAPES], seed + 1u)};
                rasgen_buf b = {0};
                CHECK_EQ(rasgen_make_mode(&b, pg, 2, modes[m]), 0);
                for (size_t c = 0; c < sizeof chunks / sizeof chunks[0]; c++) {
                    readmode full = {SRC_MEM, chunks[c], 0}, half = {SRC_MEM, chunks[c], 1};
                    CHECK_EQ(diff_read(b.data, b.len, full), 2);
                    CHECK_EQ(diff_read(b.data, b.len, half), 2);
                }
                if (seed == 3 && i % 4 == 0) { /* par un tuyau, écritures minuscules : des lectures partielles partout */
                    readmode pipe_small = {SRC_PIPE, 13, 0}, pipe_big = {SRC_PIPE, 70000, 1};
                    CHECK_EQ(diff_read(b.data, b.len, pipe_small), 2);
                    CHECK_EQ(diff_read(b.data, b.len, pipe_big), 2);
                }
                rasgen_free(&b);
            }
        }
    }
}

/* ---------- les décalages de champs, un par un ---------- */

static void swap4(uint8_t *p)
{
    uint8_t t = p[0];
    p[0] = p[3];
    p[3] = t;
    t = p[1];
    p[1] = p[2];
    p[2] = t;
}

static void put_u32(uint8_t *p, uint32_t v)
{
    memcpy(p, &v, sizeof v);
}

static void header_defaults(cups_page_header2_t *h, unsigned w, unsigned ht, unsigned bpl)
{
    memset(h, 0, sizeof *h);
    h->cupsWidth = w;
    h->cupsHeight = ht;
    h->cupsBitsPerColor = 8;
    h->cupsBitsPerPixel = 8;
    h->cupsBytesPerLine = bpl;
    h->cupsColorSpace = CUPS_CSPACE_W;
    h->cupsColorOrder = CUPS_ORDER_CHUNKED;
    h->HWResolution[0] = 600;
    h->HWResolution[1] = 600;
    h->PageSize[0] = 595;
    h->PageSize[1] = 842;
    h->NumCopies = 1;
}

/* Écrit signature + en-tête (hdr_len octets) ; `swapped` retourne tous les mots de 32 bits, signature comprise. */
static size_t put_head(uint8_t *out, uint32_t sync, const cups_page_header2_t *h, size_t hdr_len, int swapped)
{
    put_u32(out, sync);
    memcpy(out + 4, h, hdr_len);
    if (swapped) {
        swap4(out);
        for (size_t w = 0; w < hdr_len; w += 4)
            swap4(out + 4 + w);
    }
    return 4 + hdr_len;
}

/* Un champ = une valeur distincte : un décalage faux ou une paire de champs échangés ne passe pas. Les trois signatures
 * brutes, les deux boutismes. */
static void field_offsets(void)
{
    cups_page_header2_t h;
    header_defaults(&h, 101, 2, 105);
    h.cupsBitsPerColor = 103;
    h.cupsBitsPerPixel = 104;
    h.cupsColorOrder = CUPS_ORDER_CHUNKED;
    h.cupsColorSpace = (cups_cspace_t)107;
    h.cupsCompression = 108;
    h.HWResolution[0] = 109;
    h.HWResolution[1] = 110;
    h.PageSize[0] = 111;
    h.PageSize[1] = 112;
    h.NumCopies = 113;
    h.MediaPosition = 114;
    h.cupsMediaType = 115;
    h.Collate = 116;
    static const struct {
        uint32_t sync;
        size_t hdr_len;
    } kinds[] = {{CUPS_RASTER_SYNC, sizeof(cups_page_header2_t)}, {CUPS_RASTER_SYNCv1, 420}};
    for (size_t k = 0; k < 2; k++) {
        for (int swapped = 0; swapped < 2; swapped++) {
            uint8_t *s = calloc(1, 4 + kinds[k].hdr_len + 2 * 105);
            CHECK(s != NULL);
            const size_t n = put_head(s, kinds[k].sync, &h, kinds[k].hdr_len, swapped);
            m12w_raster *r = NULL;
            m12w_hdr o;
            int have = 0;
            CHECK_EQ(m12w_raster_open_mem(s, n + 2 * 105, &r), M12W_OK);
            CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_OK);
            CHECK_EQ(have, 1);
            CHECK_EQ(o.width, 101);
            CHECK_EQ(o.height, 2);
            CHECK_EQ(o.bits_color, 103);
            CHECK_EQ(o.bits_pixel, 104);
            CHECK_EQ(o.bytes_per_line, 105);
            CHECK_EQ(o.color_order, 0);
            CHECK_EQ(o.color_space, 107);
            CHECK_EQ(o.compression, 108);
            CHECK_EQ(o.res_x, 109);
            CHECK_EQ(o.res_y, 110);
            CHECK_EQ(o.page_w, 111);
            CHECK_EQ(o.page_h, 112);
            /* la v1 s'arrête à 420 octets : NumCopies... Collate sont dans cette partie, tous lus */
            CHECK_EQ(o.num_copies, 113);
            CHECK_EQ(o.media_position, 114);
            CHECK_EQ(o.media_type, 115);
            CHECK_EQ(o.collate, 116);
            m12w_raster_close(r);
            free(s);
        }
    }
}

/* Un flux v1 (RaSt, 420 octets) et v3 relus par libcups : les mêmes lignes. */
static void v1_against_oracle(void)
{
    cups_page_header2_t h;
    header_defaults(&h, 16, 4, 16);
    for (int swapped = 0; swapped < 2; swapped++) {
        uint8_t s[4 + 420 + 64];
        memset(s, 0, sizeof s);
        put_head(s, CUPS_RASTER_SYNCv1, &h, 420, swapped);
        for (unsigned y = 0; y < 4; y++)
            for (unsigned x = 0; x < 16; x++)
                s[4 + 420 + y * 16 + x] = (uint8_t)(x * 3u + y);
        readmode a = {SRC_MEM, 0, 0}, b = {SRC_MEM, 5, 1};
        CHECK_EQ(diff_read(s, sizeof s, a), 1);
        CHECK_EQ(diff_read(s, sizeof s, b), 1);
    }
}

/* ---------- troncatures : à tous les octets, en brut et en RLE ---------- */

typedef struct {
    unsigned pages_ok;   /* pages dont toutes les lignes ont été lues sans erreur */
    m12w_err err;        /* M12W_OK = fin propre */
} sweep_result;

static sweep_result read_all(const uint8_t *d, size_t len, const uint8_t *const *ref_rows, const unsigned *ref_h,
                             unsigned ref_pages)
{
    sweep_result res = {0, M12W_OK};
    m12w_raster *r = NULL;
    if ((res.err = m12w_raster_open_mem(d, len, &r)) != M12W_OK)
        return res;
    for (;;) {
        m12w_hdr h;
        int have = 0;
        if ((res.err = m12w_raster_next(r, &h, &have)) != M12W_OK || !have)
            break;
        uint8_t *row = malloc(h.bytes_per_line);
        CHECK(row != NULL);
        unsigned y = 0;
        for (; y < h.height; y++) {
            if ((res.err = m12w_raster_row(r, row, h.bytes_per_line)) != M12W_OK)
                break;
            /* les lignes déjà rendues sont exactes, même dans un flux qui sera coupé plus loin */
            if (res.pages_ok < ref_pages && y < ref_h[res.pages_ok])
                CHECK(memcmp(row, ref_rows[res.pages_ok] + (size_t)y * h.bytes_per_line, h.bytes_per_line) == 0);
        }
        free(row);
        if (res.err != M12W_OK)
            break;
        res.pages_ok++;
    }
    m12w_raster_close(r);
    return res;
}

static void truncation_sweep(cups_mode_t mode)
{
    rasgen_page pg[2] = {make_page(&SHAPES[2], 2), make_page(&SHAPES[11], 3)};
    pg[1].seed = 1; /* dégradé : une suite de lignes toutes différentes */
    rasgen_buf full = {0}, first = {0};
    CHECK_EQ(rasgen_make_mode(&full, pg, 2, mode), 0);
    CHECK_EQ(rasgen_make_mode(&first, pg, 1, mode), 0);
    CHECK(first.len < full.len && memcmp(first.data, full.data, first.len) == 0); /* la page 1 seule = le début */

    /* référence : les lignes de chaque page, relues dans le flux entier */
    unsigned ref_h[2] = {pg[0].height, pg[1].height};
    const size_t bpl[2] = {pg[0].bytes_per_line ? pg[0].bytes_per_line : pg[0].width,
                           pg[1].bytes_per_line ? pg[1].bytes_per_line : pg[1].width};
    uint8_t *ref[2] = {malloc(bpl[0] * ref_h[0]), malloc(bpl[1] * ref_h[1])};
    CHECK(ref[0] != NULL && ref[1] != NULL);
    {
        m12w_raster *r = NULL;
        CHECK_EQ(m12w_raster_open_mem(full.data, full.len, &r), M12W_OK);
        for (int p = 0; p < 2; p++) {
            m12w_hdr h;
            int have = 0;
            CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
            for (unsigned y = 0; y < ref_h[p]; y++)
                CHECK_EQ(m12w_raster_row(r, ref[p] + y * bpl[p], bpl[p]), M12W_OK);
        }
        m12w_raster_close(r);
    }
    const uint8_t *const refp[2] = {ref[0], ref[1]};

    unsigned wrong = 0;
    for (size_t cut = 0; cut <= full.len; cut++) {
        const sweep_result res = read_all(full.data, cut, refp, ref_h, 2);
        const int boundary = cut == 0 || cut == 4 || cut == first.len || cut == full.len;
        if (boundary) {
            const unsigned want = cut == full.len ? 2u : cut == first.len ? 1u : 0u;
            if (res.err != M12W_OK || res.pages_ok != want)
                wrong++;
        } else {
            const unsigned want = cut > first.len ? 1u : 0u;
            if (res.err != M12W_E_TRUNC || res.pages_ok != want)
                wrong++;
        }
    }
    CHECK_EQ(wrong, 0);
    free(ref[0]);
    free(ref[1]);
    rasgen_free(&full);
    rasgen_free(&first);
}

/* ---------- RLE malformé, écrit à la main ---------- */

/* RaS2 natif, une page de 8 colonnes et `rows` lignes, suivie de `data`. */
static size_t rle_stream(uint8_t *out, unsigned rows, const uint8_t *data, size_t n)
{
    cups_page_header2_t h;
    header_defaults(&h, 8, rows, 8);
    size_t len = put_head(out, CUPS_RASTER_SYNCv2, &h, sizeof h, 0);
    memcpy(out + len, data, n);
    return len + n;
}

static m12w_err first_row(const uint8_t *s, size_t n, uint8_t row[8])
{
    m12w_raster *r = NULL;
    m12w_hdr h;
    int have = 0;
    CHECK_EQ(m12w_raster_open_mem(s, n, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    const m12w_err e = m12w_raster_row(r, row, 8);
    m12w_raster_close(r);
    return e;
}

static void rle_malformed(void)
{
    uint8_t s[4 + 1796 + 64];
    uint8_t row[8];

    static const uint8_t ok[] = {0x03, 0x07, 0x55}; /* 4 lignes, 8 pixels de 0x55 */
    size_t n = rle_stream(s, 4, ok, sizeof ok);
    CHECK_EQ(first_row(s, n, row), M12W_OK);
    CHECK(row[0] == 0x55 && row[7] == 0x55);

    static const uint8_t lit8[] = {0x00, 0xF9, 1, 2, 3, 4, 5, 6, 7, 8}; /* 257-249 = 8 pixels littéraux */
    n = rle_stream(s, 1, lit8, sizeof lit8);
    CHECK_EQ(first_row(s, n, row), M12W_OK);
    CHECK(row[0] == 1 && row[7] == 8);

    static const uint8_t run_over[] = {0x00, 0x0F, 0x55};  /* 16 pixels dans une ligne de 8 */
    static const uint8_t lit_over[] = {0x00, 0xF0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17};
    static const uint8_t rep_over[] = {0x09, 0x07, 0x55};  /* 10 répétitions pour 4 lignes */
    n = rle_stream(s, 4, run_over, sizeof run_over);
    CHECK_EQ(first_row(s, n, row), M12W_E_INPUT);
    n = rle_stream(s, 4, lit_over, sizeof lit_over);
    CHECK_EQ(first_row(s, n, row), M12W_E_INPUT);
    n = rle_stream(s, 4, rep_over, sizeof rep_over);
    CHECK_EQ(first_row(s, n, row), M12W_E_INPUT);

    static const uint8_t cut1[] = {0x03};                  /* coupé après le nombre de répétitions */
    static const uint8_t cut2[] = {0x03, 0x07};            /* coupé avant le pixel */
    static const uint8_t cut3[] = {0x00, 0xF9, 1, 2, 3};   /* coupé dans la suite littérale */
    n = rle_stream(s, 4, cut1, sizeof cut1);
    CHECK_EQ(first_row(s, n, row), M12W_E_TRUNC);
    n = rle_stream(s, 4, cut2, sizeof cut2);
    CHECK_EQ(first_row(s, n, row), M12W_E_TRUNC);
    n = rle_stream(s, 4, cut3, sizeof cut3);
    CHECK_EQ(first_row(s, n, row), M12W_E_TRUNC);

    /* deux groupes de deux lignes : lire une ligne, puis la page suivante saute les trois autres */
    static const uint8_t two[] = {0x01, 0x07, 0x11, 0x01, 0x07, 0x22};
    n = rle_stream(s, 4, two, sizeof two);
    m12w_raster *r = NULL;
    m12w_hdr h;
    int have = 0;
    CHECK_EQ(m12w_raster_open_mem(s, n, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(m12w_raster_row(r, row, 8), M12W_OK);
    CHECK_EQ(row[0], 0x11);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK); /* saute 3 lignes, tombe sur la fin propre */
    CHECK_EQ(have, 0);
    m12w_raster_close(r);

    /* sauter une page malformée : l'erreur sort de m12w_raster_next, et reste */
    n = rle_stream(s, 4, run_over, sizeof run_over);
    CHECK_EQ(m12w_raster_open_mem(s, n, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
    CHECK_EQ(have, 0);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
    CHECK_EQ(m12w_raster_row(r, row, 8), M12W_E_INPUT);
    m12w_raster_close(r);
}

/* ---------- en-têtes et signatures hors périmètre ---------- */

static void odd_headers(void)
{
    uint8_t s[4 + 1796 + 64];
    cups_page_header2_t h;
    m12w_raster *r = NULL;
    m12w_hdr o;
    int have = 0;
    uint8_t row[8];

    /* en-tête complet sans ligne : ce n'est pas une page, et ce n'est pas une fin propre */
    header_defaults(&h, 8, 4, 0);
    memset(s, 0, sizeof s);
    size_t n = put_head(s, CUPS_RASTER_SYNC, &h, sizeof h, 0);
    CHECK_EQ(m12w_raster_open_mem(s, n, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_E_TRUNC);
    CHECK_EQ(have, 0);
    m12w_raster_close(r);
    header_defaults(&h, 8, 0, 8);
    n = put_head(s, CUPS_RASTER_SYNC, &h, sizeof h, 0);
    CHECK_EQ(m12w_raster_open_mem(s, n, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_E_TRUNC);
    m12w_raster_close(r);

    /* pixels à plans séparés : l'en-tête se lit (page.c le refusera), les lignes non ; et sauter la page est impossible */
    header_defaults(&h, 8, 4, 8);
    h.cupsColorOrder = CUPS_ORDER_PLANAR;
    memset(s, 0, sizeof s);
    n = put_head(s, CUPS_RASTER_SYNC, &h, sizeof h, 0);
    CHECK_EQ(m12w_raster_open_mem(s, n + 64, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_OK);
    CHECK_EQ(have, 1);
    CHECK_EQ(o.color_order, 1 + 1);
    CHECK_EQ(m12w_raster_row(r, row, 8), M12W_E_INPUT);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_E_INPUT);
    m12w_raster_close(r);
    CHECK_EQ(m12w_raster_open_mem(s, n + 64, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_E_INPUT); /* page non lue, longueur inconnue */
    m12w_raster_close(r);

    /* signatures étrangères : raster Apple (UNIR, deux boutismes), PWG déjà couvert par RaS2, texte */
    static const char *const bad[] = {"UNIR\0\0\0\0", "RINU\0\0\0\0", "%PDF-1.7", "RaS4\0\0\0\0", "PwgR\0\0\0\0"};
    for (size_t i = 0; i < sizeof bad / sizeof bad[0]; i++) {
        CHECK_EQ(m12w_raster_open_mem((const uint8_t *)bad[i], 8, &r), M12W_E_INPUT);
    }

    /* après une erreur de flux, plus rien ne se lit */
    header_defaults(&h, 8, 4, 8);
    memset(s, 0, sizeof s);
    n = put_head(s, CUPS_RASTER_SYNC, &h, sizeof h, 0);
    CHECK_EQ(m12w_raster_open_mem(s, n + 8, &r), M12W_OK); /* une seule ligne sur quatre */
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_OK);
    CHECK_EQ(m12w_raster_row(r, row, 8), M12W_OK);
    CHECK_EQ(m12w_raster_row(r, row, 8), M12W_E_TRUNC);
    CHECK_EQ(m12w_raster_row(r, row, 8), M12W_E_TRUNC);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_E_TRUNC);
    CHECK_EQ(have, 0);
    /* un appel de travers ne condamne pas le flux */
    m12w_raster_close(r);
    CHECK_EQ(m12w_raster_open_mem(s, n + 32, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &o, &have), M12W_OK);
    CHECK_EQ(m12w_raster_row(r, row, 7), M12W_E_ARG); /* len != cupsBytesPerLine */
    CHECK_EQ(m12w_raster_row(r, row, 8), M12W_OK);
    m12w_raster_close(r);
}

/* ---------- l'en-tête de page 2 absurde, en flux COMPRESSÉ : le trou du garde par rappel de lecture ---------- */

static void huge_bpl_in_rle(void)
{
    rasgen_page pg[2] = {make_page(&SHAPES[2], 2), make_page(&SHAPES[2], 3)};
    rasgen_buf full = {0}, first = {0};
    CHECK_EQ(rasgen_make_mode(&full, pg, 2, CUPS_RASTER_WRITE_COMPRESSED), 0);
    CHECK_EQ(rasgen_make_mode(&first, pg, 1, CUPS_RASTER_WRITE_COMPRESSED), 0);
    uint8_t *w = malloc(full.len);
    CHECK(w != NULL);
    static const size_t chunks[] = {0, 1, 3, 100, 4096};
    for (size_t c = 0; c < sizeof chunks / sizeof chunks[0]; c++) {
        memcpy(w, full.data, full.len);
        put_u32(w + first.len + offsetof(cups_page_header2_t, cupsBytesPerLine), 0x2D4E233Du); /* 760 Mo, vu au fuzz */
        m12w_raster *r = NULL;
        m12w_hdr h;
        int have = 0;
        uint8_t row[17];
        CHECK_EQ(m12w_raster_open_mem_chunked(w, full.len, chunks[c], &r), M12W_OK);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
        CHECK_EQ(h.bytes_per_line, sizeof row);
        for (unsigned y = 0; y < h.height; y++)
            CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_OK);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
        CHECK_EQ(have, 0);
        m12w_raster_close(r);
    }
    free(w);
    rasgen_free(&full);
    rasgen_free(&first);
}

/* ---------- arrêt demandé pendant une lecture bloquée ---------- */

static volatile sig_atomic_t g_stop;

static void on_alarm(int sig)
{
    (void)sig;
    g_stop = 1;
}

static int stop_cb(void)
{
    return g_stop != 0;
}

static double now_s(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

static void stop_while_blocked(void)
{
    struct sigaction sa, old;
    memset(&sa, 0, sizeof sa);
    sigemptyset(&sa.sa_mask);
    sa.sa_handler = on_alarm; /* sans SA_RESTART, comme le SIGTERM de emit.c */
    CHECK_EQ(sigaction(SIGALRM, &sa, &old), 0);

    /* arrêt déjà demandé : l'ouverture d'un tuyau vide ne bloque pas */
    int fds[2];
    CHECK_EQ(pipe(fds), 0);
    m12w_raster *r = NULL;
    g_stop = 1;
    CHECK_EQ(m12w_raster_open_fd(fds[0], stop_cb, &r), M12W_E_STOP);
    close(fds[0]);
    close(fds[1]);

    /* le flux commence, une page est annoncée, les lignes ne viennent pas ; le signal tombe pendant l'attente */
    rasgen_buf b = {0};
    rasgen_page pg = rasgen_default(40, 8);
    CHECK_EQ(rasgen_make(&b, &pg, 1), 0);
    CHECK_EQ(pipe(fds), 0);
    const size_t head = 4 + sizeof(cups_page_header2_t) + 40; /* le début, une seule ligne : la 2e n'arrive jamais */
    CHECK_EQ(write(fds[1], b.data, head), (ssize_t)head);
    g_stop = 0;
    CHECK_EQ(m12w_raster_open_fd(fds[0], stop_cb, &r), M12W_OK);
    m12w_hdr h;
    int have = 0;
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    uint8_t row[40];
    CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_OK);
    struct itimerval it;
    memset(&it, 0, sizeof it);
    it.it_value.tv_usec = 150000;
    CHECK_EQ(setitimer(ITIMER_REAL, &it, NULL), 0);
    const double t0 = now_s();
    CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_E_STOP);
    const double dt = now_s() - t0;
    CHECK(dt >= 0.1 && dt < 0.9); /* libéré par le signal, pas par le délai de poll de 1 s */
    CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_E_STOP); /* définitif */
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_STOP);
    m12w_raster_close(r);
    close(fds[0]);
    close(fds[1]);
    rasgen_free(&b);
    g_stop = 0;
    (void)sigaction(SIGALRM, &old, NULL);
}

/* Un écrivain lent qui finit par tout envoyer : le délai de poll ne doit pas casser une lecture normale. */
static void slow_writer(void)
{
    rasgen_buf b = {0};
    rasgen_page pg = rasgen_default(30, 6);
    pg.pixel = NULL;
    pg.fill = 0x42;
    CHECK_EQ(rasgen_make(&b, &pg, 1), 0);
    int fds[2];
    CHECK_EQ(pipe(fds), 0);
    const pid_t kid = fork();
    if (kid == 0) {
        close(fds[0]);
        const size_t half = b.len / 2;
        if (write(fds[1], b.data, half) != (ssize_t)half)
            _exit(1);
        usleep(300000);
        if (write(fds[1], b.data + half, b.len - half) != (ssize_t)(b.len - half))
            _exit(1);
        _exit(0);
    }
    close(fds[1]);
    g_stop = 0;
    m12w_raster *r = NULL;
    m12w_hdr h;
    int have = 0;
    uint8_t row[30];
    CHECK_EQ(m12w_raster_open_fd(fds[0], stop_cb, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    for (unsigned y = 0; y < h.height; y++) {
        CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_OK);
        CHECK_EQ(row[0], 0x42);
    }
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 0);
    m12w_raster_close(r);
    close(fds[0]);
    int st = 0;
    CHECK(waitpid(kid, &st, 0) == kid && WIFEXITED(st) && WEXITSTATUS(st) == 0);
    rasgen_free(&b);
}

int main(void)
{
    differential();
    field_offsets();
    v1_against_oracle();
    truncation_sweep(CUPS_RASTER_WRITE);
    truncation_sweep(CUPS_RASTER_WRITE_COMPRESSED);
    rle_malformed();
    odd_headers();
    huge_bpl_in_rle();
    stop_while_blocked();
    slow_writer();
    T_DONE();
}
