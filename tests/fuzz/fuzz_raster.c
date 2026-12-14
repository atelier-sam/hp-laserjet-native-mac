/* Fuzz du chemin raster -> flux ZjStream (raster_in, page, encode, halftone, jbigw, zjs) : c'est lui qui lit ce que
 * cgpdftoraster (ou n'importe quel programme que l'utilisateur branche sur la file) envoie. Les entrées sont des flux
 * RaS3 et RaS2 valides fabriqués par rasgen (lignes brutes ET lignes en RLE), puis mutés : octets au hasard, MOTS DE L'EN-TÊTE
 * remplacés par des valeurs aux limites (largeur 12/13/20000/20001, résolution, mode...), coupures aux frontières, pages
 * retirées, dupliquées ou permutées. Exigé de n'importe quelle entrée :
 *   - aucune faute mémoire ni boucle sans fin (ASan, UBSan sans récupération) ;
 *   - chaque étape rend un code de son ensemble permis (open : TRUNC/INPUT ; next : TRUNC/INPUT ; page_from_hdr :
 *     INPUT/RANGE avec un « why » ; bitmap : TRUNC/INPUT ; encodage d'une page acceptée : OK, toujours) ;
 *   - une erreur de flux est DÉFINITIVE : l'appel suivant rend la même ;
 *   - tout ce que notre lecteur accepte (en-têtes et lignes, signatures natives), libcups le relit à l'identique : il sert
 *     d'oracle, mais seulement sur les pages que nous avons lues sans erreur, jamais au-delà (il alloue sans plafond) ;
 *   - une page acceptée a la géométrie documentée (multiples de 12 et de 128, plafonds) et un bitmap dont le bord est vide ;
 *   - le flux de chunks d'une page encodée est bien formé (START_PAGE de 13 items, BIH de 36 octets, BID de 65 536 octets
 *     au plus et de pas 4, END_JBIG, END_PAGE) ET se décode, avec le décodeur de JBIG-KIT, en exactement le bitmap tramé.
 * Les pages dont le bitmap dépasse FZ_BITMAP_CAP ne sont pas encodées (un cas coûterait des secondes) : leurs plafonds sont
 * éprouvés par test_page et par les tests de bout en bout. */
#define FZ_RASTER_GEN /* tweak_field, reshape_pages, coupures et CHUNKS : tests/fuzz/fuzz.h (D15) */
#include <cups/raster.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "buf.h"
#include "encode.h"
#include "fuzz.h"
#include "jbig.h"
#include "page.h"
#include "raster_in.h"
#include "rasgen.h"
#include "zjs.h"
#include "zjswalk.h"

#define FZ_BITMAP_CAP ((size_t)4u << 20)
#define MAX_PAGES 4u
#define MAX_SEEDS 40u
#define HDR_SIZE 1796u
#define SYNC_SIZE 4u

typedef struct {
    uint8_t *data;
    size_t len;
    unsigned npages;
    size_t hdr_off[MAX_PAGES]; /* décalage de l'en-tête de chaque page ; seulement pour les flux bruts (0 sinon) */
    size_t page_end[MAX_PAGES];
    int raw;
} seed_t;

static seed_t seeds[MAX_SEEDS];
static unsigned nseeds;

static uint8_t px_bars(unsigned x, unsigned y)
{
    return (uint8_t)(((x / 8u + y / 8u) & 1u) ? 0x00 : 0xFF);
}
static uint8_t px_grad(unsigned x, unsigned y)
{
    return (uint8_t)(x * 7u + y * 3u);
}
static uint8_t px_noise(const rasgen_page *p, unsigned x, unsigned y)
{
    uint32_t h = (x * 0x9E3779B1u) ^ (y * 0x85EBCA77u) ^ (p->seed * 0xC2B2AE3Du);
    h ^= h >> 15;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12;
    return (uint8_t)(h >> 8);
}

static void add_seed(unsigned npages, const unsigned (*dims)[2], unsigned comp, unsigned kind, int compressed)
{
    if (nseeds >= MAX_SEEDS)
        return;
    rasgen_page pages[MAX_PAGES];
    for (unsigned i = 0; i < npages; i++) {
        pages[i] = rasgen_default(dims[i][0], dims[i][1]);
        pages[i].compression = comp;
        pages[i].seed = i + kind;
        if (kind == 0)
            pages[i].pixel = px_bars;
        else if (kind == 1)
            pages[i].pixel = px_grad;
        else if (kind == 2)
            pages[i].pixel2 = px_noise;
        else
            pages[i].fill = 0xFF;
        if (comp == 1)
            pages[i].res_y = 600;
    }
    rasgen_buf rb;
    memset(&rb, 0, sizeof rb);
    if (rasgen_make_mode(&rb, pages, npages, compressed ? CUPS_RASTER_WRITE_COMPRESSED : CUPS_RASTER_WRITE) != 0) {
        fprintf(stderr, "fuzz_raster: rasgen a échoué\n");
        exit(2);
    }
    seed_t *s = &seeds[nseeds++];
    s->data = rb.data;
    s->len = rb.len;
    s->npages = npages;
    s->raw = !compressed;
    if (s->raw) {
        size_t off = SYNC_SIZE;
        for (unsigned i = 0; i < npages; i++) {
            s->hdr_off[i] = off;
            off += HDR_SIZE + (size_t)dims[i][0] * dims[i][1];
            s->page_end[i] = off;
        }
    } else {
        s->hdr_off[0] = SYNC_SIZE; /* l'en-tête de la 1re page est toujours brut */
    }
}

static void build_seeds(void)
{
    static const unsigned one[][2] = {{40, 24}}, small[][2] = {{13, 12}}, mid[][2] = {{128, 30}}, two[][2] = {{40, 24}, {17, 13}},
                          three[][2] = {{64, 12}, {13, 25}, {200, 8}}, odd[][2] = {{131, 13}};
    for (unsigned c = 0; c < 2; c++) {
        const unsigned comp = c == 0 ? 401u : 1u;
        for (unsigned kind = 0; kind < 4; kind++) {
            add_seed(1, one, comp, kind, 0);
            add_seed(1, small, comp, kind, 0);
        }
        add_seed(1, mid, comp, 2, 0);
        add_seed(1, odd, comp, 1, 0);
        add_seed(2, two, comp, 0, 0);
        add_seed(3, three, comp, 2, 0);
        add_seed(1, one, comp, 0, 1); /* RLE */
        add_seed(1, mid, comp, 2, 1);
        add_seed(2, two, comp, 1, 1);
    }
}

/* ---- ce qu'on exige d'une page acceptée -------------------------------------------------------------------------------- */

static unsigned long long n_guard, n_open_err, n_hdr_err, n_refused, n_big, n_trunc, n_row_input, n_encoded, n_decoded, n_streams_ok,
    n_oracle_pages;

static const char *check_geom(const m12w_hdr *h, const m12w_page *p)
{
    const m12w_geom *g = &p->geom;
    if (g->width < M12W_MIN_WIDTH || g->width > M12W_MAX_WIDTH || g->height == 0 || g->height > M12W_MAX_HEIGHT)
        return "dimensions hors plafond acceptées";
    if (g->width != h->width || g->height != h->height || h->bytes_per_line != h->width)
        return "géométrie différente de l'en-tête";
    if (g->video_x != g->width || g->raster_x != 2u * g->width)
        return "VIDEO_X / RASTER_X";
    if (g->video_y % 12u != 0 || g->video_y < g->height || g->video_y - g->height >= 12u || g->raster_y != g->video_y)
        return "VIDEO_Y / RASTER_Y";
    if (g->xd % 128u != 0 || g->xd < g->raster_x || g->xd - g->raster_x >= 128u || g->yd != g->video_y)
        return "XD / YD";
    if (g->row_bytes != g->xd / 8u || g->bitmap_bytes != (size_t)g->row_bytes * g->yd || g->bitmap_bytes > M12W_MAX_BITMAP)
        return "octets du bitmap";
    if (p->copies != h->num_copies || p->source != (h->media_position == 0 ? 7u : h->media_position) ||
        p->mediatype != h->media_type || p->collate != h->collate || p->res_x != h->res_x)
        return "champs recopiés de l'en-tête";
    if (p->res_y != (h->compression == 401 ? 400u : h->res_y))
        return "RESOLUTION_Y";
    if (p->dmpaper != m12w_dmpaper(h->page_w, h->page_h))
        return "DMPAPER";
    return NULL;
}

/* Le bord du bitmap (à droite des 2 bits par pixel, sous la dernière ligne) est entièrement vide. */
static const char *check_bitmap_border(const m12w_page *p, const uint8_t *bm)
{
    const m12w_geom *g = &p->geom;
    for (uint32_t y = 0; y < g->yd; y++) {
        const uint8_t *row = bm + (size_t)y * g->row_bytes;
        if (y >= g->height) {
            for (uint32_t i = 0; i < g->row_bytes; i++)
                if (row[i] != 0)
                    return "bitmap non vide sous la dernière ligne";
        } else {
            for (uint32_t bit = g->raster_x; bit < g->xd; bit++)
                if ((unsigned)(row[bit >> 3] >> (7u - (bit & 7u))) & 1u) /* (unsigned) : gcc -O1, -Wsign-conversion */
                    return "bitmap non vide à droite de la dernière colonne";
        }
    }
    return NULL;
}

static const char *check_chunks(const m12w_page *p, const m12w_buf *out, const uint8_t *bitmap)
{
    size_t pos = 0;
    zw_chunk c;
    if (zw_next(out->data, out->len, &pos, &c) != 1 || c.type != ZJS_START_PAGE || c.size != 172 || c.nitems != 13)
        return "START_PAGE absent ou mal formé";
    if (zw_next(out->data, out->len, &pos, &c) != 1 || c.type != ZJS_JBIG_BIH || c.size != 36 || c.body_len != 20)
        return "BIH absent ou mal formé";
    unsigned char bih[20];
    memcpy(bih, c.body, 20);
    if (zw_u32(bih + 4) != p->geom.xd || zw_u32(bih + 8) != p->geom.yd)
        return "XD / YD du BIH";
    size_t cap = 0, used = 0;
    uint8_t *bid = NULL;
    int rc;
    while ((rc = zw_next(out->data, out->len, &pos, &c)) == 1 && c.type == ZJS_JBIG_BID) {
        if (c.body_len == 0 || c.body_len > ZJS_BID_MAX || c.body_len % 4u != 0 || c.nitems != 0) {
            free(bid);
            return "BID hors de la taille permise";
        }
        if (used + c.body_len > cap) {
            cap = (used + c.body_len) * 2u;
            uint8_t *nb = realloc(bid, cap);
            if (nb == NULL) {
                free(bid);
                return "mémoire du harnais";
            }
            bid = nb;
        }
        memcpy(bid + used, c.body, c.body_len);
        used += c.body_len;
    }
    const char *why = NULL;
    if (rc != 1 || c.type != ZJS_END_JBIG || c.size != 16 || zw_next(out->data, out->len, &pos, &c) != 1 ||
        c.type != ZJS_END_PAGE || c.size != 16 || pos != out->len)
        why = "fin de page absente ou octets en trop";
    if (why == NULL && used == 0)
        why = "aucun BID";
    if (why == NULL && p->geom.bitmap_bytes <= ((size_t)256u << 10)) {
        /* Le décodeur JBIG-KIT, indépendant de notre codeur : un aller-retour exact prouve un JBIG1 valide ET le bon bitmap. */
        struct jbg_dec_state d;
        size_t cnt = 0;
        jbg_dec_init(&d);
        int r = jbg_dec_in(&d, bih, 20, &cnt);
        if (r == JBG_EAGAIN)
            r = jbg_dec_in(&d, bid, used, &cnt);
        if (r != JBG_EOK)
            why = "le décodeur JBIG refuse le flux";
        else if (jbg_dec_getwidth(&d) != p->geom.xd || jbg_dec_getheight(&d) != p->geom.yd ||
                 memcmp(jbg_dec_getimage(&d, 0), bitmap, p->geom.bitmap_bytes) != 0)
            why = "le flux décodé n'est pas le bitmap tramé";
        else
            n_decoded++;
        jbg_dec_free(&d);
    }
    free(bid);
    return why;
}

/* ---- l'oracle : libcups relit ce que notre lecteur a accepté ----------------------------------------------------------- */

typedef struct {
    const uint8_t *d;
    size_t len, pos;
} memsrc;

static ssize_t memsrc_read(void *c, unsigned char *b, size_t n)
{
    memsrc *m = c;
    const size_t left = m->len - m->pos;
    if (n > left)
        n = left;
    memcpy(b, m->d + m->pos, n);
    m->pos += n;
    return (ssize_t)n;
}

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

static void fail(uint64_t idx, uint64_t seed, const uint8_t *buf, size_t len, const char *why)
{
    fprintf(fz_err, "fuzz_raster: cas %llu : %s\n", (unsigned long long)idx, why);
    fz_dump("raster", idx, seed, "ras", buf, len);
    exit(1);
}

#define FAIL(why) fail(idx, seed, buf, len, (why))

/* Relit `buf` avec notre lecteur ET avec libcups, page par page, jusqu'à la première page que nous n'acceptons pas ou ne
 * lisons pas en entier ; tout ce que nous avons lu, libcups le lit pareil. Les flux de l'autre boutisme sont écartés :
 * libcups y retourne les pixels de 12 et 16 bits, ce que le filtre ne lit pas (page.c n'accepte que le gris 8 bits). */
static void oracle_compare(const uint8_t *buf, size_t len, uint64_t idx, uint64_t seed)
{
    uint32_t sync = 0;
    if (len < 4u)
        return;
    memcpy(&sync, buf, sizeof sync);
    if (sync != CUPS_RASTER_SYNC && sync != CUPS_RASTER_SYNCv1 && sync != CUPS_RASTER_SYNCv2)
        return;
    m12w_raster *r = NULL;
    if (m12w_raster_open_mem(buf, len, &r) != M12W_OK)
        return;
    memsrc ms = {buf, len, 0};
    cups_raster_t *o = cupsRasterOpenIO(memsrc_read, &ms, CUPS_RASTER_READ);
    if (o == NULL)
        FAIL("libcups refuse une signature que notre lecteur accepte");
    for (unsigned pg = 0; pg < 8u; pg++) {
        m12w_hdr h;
        int have = 0;
        m12w_page p;
        const char *why = NULL;
        if (m12w_raster_next(r, &h, &have) != M12W_OK || !have || m12w_page_from_hdr(&h, &p, &why) != M12W_OK ||
            p.geom.bitmap_bytes > FZ_BITMAP_CAP)
            break;
        cups_page_header2_t oh;
        if (!cupsRasterReadHeader2(o, &oh))
            FAIL("libcups ne lit pas un en-tête que notre lecteur lit");
        if (!same_header(&h, &oh))
            FAIL("en-tête différent de celui de libcups");
        uint8_t *a = malloc(h.bytes_per_line), *b = malloc(h.bytes_per_line);
        if (a == NULL || b == NULL)
            FAIL("mémoire du harnais");
        int stop = 0;
        for (unsigned y = 0; y < h.height && !stop; y++) {
            if (m12w_raster_row(r, a, h.bytes_per_line) != M12W_OK) {
                stop = 1; /* notre lecteur s'arrête ici : plus rien à comparer */
            } else if (cupsRasterReadPixels(o, b, h.bytes_per_line) != h.bytes_per_line ||
                       memcmp(a, b, h.bytes_per_line) != 0) {
                free(a);
                free(b);
                FAIL("ligne différente de celle de libcups");
            }
        }
        free(a);
        free(b);
        if (stop)
            break;
        n_oracle_pages++;
    }
    cupsRasterClose(o);
    m12w_raster_close(r);
}

static void run_case(const uint8_t *buf, size_t len, size_t chunk, uint64_t idx, uint64_t seed)
{
    m12w_raster *r = NULL;
    oracle_compare(buf, len, idx, seed);
    m12w_err e = m12w_raster_open_mem_chunked(buf, len, chunk, &r);
    if (e != M12W_OK) {
        if (e != M12W_E_TRUNC && e != M12W_E_INPUT)
            FAIL("m12w_raster_open_mem : code de retour inattendu");
        n_open_err++;
        return;
    }
    unsigned pages_ok = 0;
    int clean_end = 0;
    for (unsigned pg = 0; pg < 64u; pg++) {
        m12w_hdr h;
        int have = 0;
        e = m12w_raster_next(r, &h, &have);
        if (e != M12W_OK) {
            if (e != M12W_E_TRUNC && e != M12W_E_INPUT)
                FAIL("m12w_raster_next : code de retour inattendu");
            if (e == M12W_E_INPUT)
                n_guard++;
            n_hdr_err++;
            int again = 0;
            if (m12w_raster_next(r, &h, &again) != e || again != 0)
                FAIL("une erreur d'en-tête n'est pas définitive");
            break;
        }
        if (!have) {
            clean_end = 1;
            break;
        }
        m12w_page p;
        const char *why = NULL;
        e = m12w_page_from_hdr(&h, &p, &why);
        if (e != M12W_OK) {
            if ((e != M12W_E_INPUT && e != M12W_E_RANGE) || why == NULL)
                FAIL("m12w_page_from_hdr : refus sans code permis ou sans raison");
            n_refused++;
            break;
        }
        if ((why = check_geom(&h, &p)) != NULL)
            FAIL(why);
        if (p.geom.bitmap_bytes > FZ_BITMAP_CAP) {
            n_big++;
            break;
        }
        uint8_t *bitmap = malloc(p.geom.bitmap_bytes);
        if (bitmap == NULL)
            FAIL("mémoire du harnais");
        memset(bitmap, 0xA5, p.geom.bitmap_bytes); /* l'appel doit TOUT réécrire */
        e = m12w_encode_bitmap_from_raster(r, &p, bitmap);
        if (e != M12W_OK) {
            free(bitmap);
            if (e != M12W_E_TRUNC && e != M12W_E_INPUT)
                FAIL("m12w_encode_bitmap_from_raster : code de retour inattendu");
            if (e == M12W_E_INPUT)
                n_row_input++;
            else
                n_trunc++;
            int again = 0;
            uint8_t one[1];
            if (m12w_raster_next(r, &h, &again) != e || again != 0 || m12w_raster_row(r, one, h.bytes_per_line) != e)
                FAIL("une erreur de lignes n'est pas définitive");
            break;
        }
        if ((why = check_bitmap_border(&p, bitmap)) != NULL) {
            free(bitmap);
            FAIL(why);
        }
        m12w_buf out;
        m12w_buf_init(&out, M12W_PAGE_BUF_MAX);
        e = m12w_encode_page_chunks(&p, (int)(len & 1u), bitmap, &out);
        if (e != M12W_OK) {
            m12w_buf_free(&out);
            free(bitmap);
            FAIL("m12w_encode_page_chunks a échoué sur une page acceptée");
        }
        why = check_chunks(&p, &out, bitmap);
        m12w_buf_free(&out);
        free(bitmap);
        if (why != NULL)
            FAIL(why);
        n_encoded++;
        pages_ok++;
    }
    if (clean_end && pages_ok > 0)
        n_streams_ok++;
    m12w_raster_close(r);
}

int main(int argc, char **argv)
{
    const fz_args a = fz_parse_args(argc, argv);
    fz_quiet();
    build_seeds();
    size_t cap = 0;
    for (unsigned i = 0; i < nseeds; i++)
        cap = seeds[i].len > cap ? seeds[i].len : cap;
    cap = cap * 4u + 8192u;
    uint8_t *buf = malloc(cap);
    if (buf == NULL)
        return 2;
    static const char *const no_dict[1] = {""};
    unsigned long long untouched = 0;
    for (uint64_t k = 0; k < a.cases; k++) {
        const uint64_t idx = a.first + k;
        fz_rng r;
        fz_seed_case(&r, a.seed, idx);
        const seed_t *s = &seeds[fz_below(&r, nseeds)];
        size_t len = s->len;
        memcpy(buf, s->data, len);
        const uint32_t how = fz_below(&r, 100);
        if (how < 10) {
            untouched++; /* la graine intacte : doit être acceptée en entier (contrôle de non-vacuité plus bas) */
        } else if (how < 45) {
            const unsigned times = 1u + fz_below(&r, 3);
            for (unsigned i = 0; i < times; i++)
                fz_ras_tweak_field(&r, s->raw, s->npages, s->hdr_off, buf, len);
        } else if (how < 70) {
            fz_mutate(&r, buf, &len, cap, no_dict, 0);
        } else if (how < 85) {
            /* coupure : au hasard, ou juste avant/après une frontière (fin de signature, d'en-tête, de page) */
            len = fz_ras_cut(&r, s->raw, s->npages, s->hdr_off, s->page_end, len);
        } else if (s->raw) {
            len = fz_ras_reshape_pages(&r, s->data, s->npages, s->hdr_off, s->page_end, buf, cap);
            if (fz_chance(&r, 40))
                fz_ras_tweak_field(&r, s->raw, s->npages, s->hdr_off, buf, len);
        } else {
            fz_mutate(&r, buf, &len, cap, no_dict, 0);
        }
        const size_t chunk = FZ_RAS_CHUNKS[fz_below(&r, (uint32_t)FZ_RAS_NCHUNKS)];
        struct timespec t0, t1;
        clock_gettime(CLOCK_MONOTONIC, &t0);
        run_case(buf, len, chunk, idx, a.seed);
        clock_gettime(CLOCK_MONOTONIC, &t1);
        /* Aucun flux de quelques Ko ne doit coûter des secondes : c'est ce qui trahirait une allocation démesurée provoquée
         * par un en-tête (le plafond de raster_in) ou une boucle quasi infinie. */
        if ((double)(t1.tv_sec - t0.tv_sec) + (double)(t1.tv_nsec - t0.tv_nsec) / 1e9 > 3.0)
            fail(idx, a.seed, buf, len, "un flux de quelques Ko a pris plus de 3 s");
    }
    free(buf);
    for (unsigned i = 0; i < nseeds; i++)
        free(seeds[i].data);
    printf("fuzz_raster : %llu cas (graine %llu, du cas %llu) : %llu pages encodées (%llu décodées et comparées), %llu flux "
           "complets, refus de page %llu, en-têtes refusés par le plafond %llu, flux/en-tête coupés %llu+%llu+%llu, lignes RLE refusées %llu, "
           "pages relues à l'identique par libcups %llu, trop grands pour le harnais %llu, 0 faute\n",
           (unsigned long long)a.cases, (unsigned long long)a.seed, (unsigned long long)a.first, n_encoded, n_decoded,
           n_streams_ok, n_refused, n_guard, n_open_err, n_hdr_err, n_trunc, n_row_input, n_oracle_pages, n_big);
    /* Non-vacuité : les graines intactes DOIVENT donner des flux complets, et assez de cas doivent atteindre l'encodeur. */
    if (a.cases >= 1000 && (n_streams_ok < untouched || n_encoded < a.cases / 4u || n_oracle_pages < a.cases / 4u ||
                            n_row_input == 0 || n_guard == 0)) {
        fprintf(fz_err,
                "fuzz_raster: harnais vacuant (flux complets %llu pour %llu graines intactes, %llu pages encodées, %llu relues par "
                "libcups, %llu lignes RLE refusées, %llu en-têtes plafonnés)\n",
                n_streams_ok, untouched, n_encoded, n_oracle_pages, n_row_input, n_guard);
        return 1;
    }
    return 0;
}
