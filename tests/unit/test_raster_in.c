#include <fcntl.h>
#include <stddef.h>
#include <signal.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include "rasgen.h"
#include "raster_in.h"
#include "test.h"

static uint8_t gradient(unsigned x, unsigned y)
{
    return (uint8_t)(x * 7u + y * 13u);
}

static void roundtrip(void)
{
    rasgen_buf b = {0};
    rasgen_page pg[2] = {rasgen_default(40, 5), rasgen_default(20, 3)};
    pg[0].pixel = gradient;
    pg[0].page_w = 612;
    pg[0].page_h = 792;
    pg[0].res_y = 400;
    pg[0].compression = 401;
    pg[0].copies = 3;
    pg[0].media_position = 2;
    pg[0].media_type = 4;
    pg[0].collate = 1;
    pg[1].fill = 0x00;
    pg[1].compression = 1;
    CHECK_EQ(rasgen_make(&b, pg, 2), 0);

    m12w_raster *r = NULL;
    CHECK_EQ(m12w_raster_open_mem(b.data, b.len, &r), M12W_OK);
    m12w_hdr h;
    int have = 0;
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 1);
    CHECK_EQ(h.width, 40);
    CHECK_EQ(h.height, 5);
    CHECK_EQ(h.bits_color, 8);
    CHECK_EQ(h.bits_pixel, 8);
    CHECK_EQ(h.bytes_per_line, 40);
    CHECK_EQ(h.color_order, 0);
    CHECK_EQ(h.color_space, 0);
    CHECK_EQ(h.compression, 401);
    CHECK_EQ(h.res_x, 600);
    CHECK_EQ(h.res_y, 400);
    CHECK_EQ(h.page_w, 612);
    CHECK_EQ(h.page_h, 792);
    CHECK_EQ(h.num_copies, 3);
    CHECK_EQ(h.media_position, 2);
    CHECK_EQ(h.media_type, 4);
    CHECK_EQ(h.collate, 1);
    int rows_ok = 1;
    for (unsigned y = 0; y < 5; y++) {
        uint8_t row[40];
        rows_ok &= m12w_raster_row(r, row, sizeof row) == M12W_OK;
        for (unsigned x = 0; x < 40; x++)
            rows_ok &= row[x] == gradient(x, y);
    }
    CHECK(rows_ok);

    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 1);
    CHECK_EQ(h.width, 20);
    CHECK_EQ(h.compression, 1);
    uint8_t row[20];
    CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_OK);
    for (unsigned y = 1; y < 3; y++)
        CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_OK);

    /* fin propre : plus une page, pas une erreur */
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 0);
    m12w_raster_close(r);
    rasgen_free(&b);
}

static void empty_and_garbage(void)
{
    m12w_raster *r = NULL;
    m12w_hdr h;
    int have = 1;

    /* flux vide : fin propre, zéro page (c'est main qui en fait une erreur) */
    CHECK_EQ(m12w_raster_open_mem((const uint8_t *)"", 0, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 0);
    m12w_raster_close(r);

    /* signature seule (4 octets) : la page manque, mais rien n'est coupé en route */
    have = 1;
    CHECK_EQ(m12w_raster_open_mem((const uint8_t *)"RaS3", 4, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 0);
    m12w_raster_close(r);

    /* signature coupée : un flux tronqué, pas un flux vide */
    CHECK_EQ(m12w_raster_open_mem((const uint8_t *)"RaS", 3, &r), M12W_E_TRUNC);

    /* pas du raster : refusé à l'ouverture, sans fuite (voir make sanitize) */
    CHECK_EQ(m12w_raster_open_mem((const uint8_t *)"PAS DU RASTER, DU TEXTE", 23, &r), M12W_E_INPUT);

    /* une ligne demandée sur un flux vide : tronqué, pas un plantage */
    uint8_t row[4];
    CHECK_EQ(m12w_raster_open_mem((const uint8_t *)"", 0, &r), M12W_OK);
    CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_E_TRUNC);
    m12w_raster_close(r);
}

static void truncations(void)
{
    rasgen_buf b = {0};
    rasgen_page pg = rasgen_default(50, 8);
    pg.pixel = gradient;
    CHECK_EQ(rasgen_make(&b, &pg, 1), 0);
    const size_t total = b.len;
    CHECK(total > 1796); /* signature 4 + en-tête 1796 + lignes */

    /* l'en-tête coupé à tous les endroits : jamais une fin propre ni un succès */
    int bad = 0;
    for (size_t cut = 5; cut < 1800 && cut < total; cut += 97) {
        m12w_raster *r = NULL;
        m12w_hdr h;
        int have = 1;
        if (m12w_raster_open_mem(b.data, cut, &r) != M12W_OK) {
            bad++;
            continue;
        }
        const m12w_err e = m12w_raster_next(r, &h, &have);
        if (!(e == M12W_E_TRUNC && have == 0))
            bad++;
        m12w_raster_close(r);
    }
    CHECK_EQ(bad, 0);

    /* lignes coupées : l'en-tête passe, la lecture des lignes rend M12W_E_TRUNC avant la fin de la page */
    m12w_raster *r = NULL;
    m12w_hdr h;
    int have = 0;
    CHECK_EQ(m12w_raster_open_mem(b.data, total - 60, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 1);
    unsigned ok_rows = 0;
    uint8_t row[50];
    m12w_err e = M12W_OK;
    for (unsigned y = 0; y < 8 && e == M12W_OK; y++) {
        e = m12w_raster_row(r, row, sizeof row);
        if (e == M12W_OK)
            ok_rows++;
    }
    CHECK_EQ(e, M12W_E_TRUNC);
    CHECK(ok_rows < 8);
    m12w_raster_close(r);
    rasgen_free(&b);
}

static void args(void)
{
    m12w_raster *r = NULL;
    uint8_t row[4];
    CHECK_EQ(m12w_raster_open_mem(NULL, 5, &r), M12W_E_ARG);
    CHECK_EQ(m12w_raster_open_mem((const uint8_t *)"", 0, NULL), M12W_E_ARG);
    CHECK_EQ(m12w_raster_open_fd(-1, NULL, &r), M12W_E_ARG);
    CHECK_EQ(m12w_raster_open_fd(0, NULL, NULL), M12W_E_ARG);
    CHECK_EQ(m12w_raster_next(NULL, NULL, NULL), M12W_E_ARG);
    CHECK_EQ(m12w_raster_row(NULL, row, 4), M12W_E_ARG);
    m12w_raster_close(NULL);

    CHECK_EQ(m12w_raster_open_mem((const uint8_t *)"", 0, &r), M12W_OK);
    CHECK_EQ(m12w_raster_row(r, NULL, 4), M12W_E_ARG);
    CHECK_EQ(m12w_raster_row(r, row, 0), M12W_E_ARG);
    m12w_raster_close(r);
}

/* Le chemin descripteur : le même flux par un tuyau (cas de cupsd). */
static void from_fd(void)
{
    rasgen_buf b = {0};
    rasgen_page pg = rasgen_default(30, 4);
    pg.pixel = gradient;
    CHECK_EQ(rasgen_make(&b, &pg, 1), 0);

    int fds[2];
    CHECK_EQ(pipe(fds), 0);
    const pid_t kid = fork();
    if (kid == 0) {
        close(fds[0]);
        size_t off = 0;
        while (off < b.len) {
            const size_t n = b.len - off < 100 ? b.len - off : 100; /* petites écritures : lectures partielles */
            const ssize_t w = write(fds[1], b.data + off, n);
            if (w <= 0)
                _exit(1);
            off += (size_t)w;
        }
        _exit(0);
    }
    close(fds[1]);
    m12w_raster *r = NULL;
    m12w_hdr h;
    int have = 0;
    CHECK_EQ(m12w_raster_open_fd(fds[0], NULL, &r), M12W_OK);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 1);
    CHECK_EQ(h.width, 30);
    uint8_t row[30];
    int ok = 1;
    for (unsigned y = 0; y < 4; y++) {
        ok &= m12w_raster_row(r, row, sizeof row) == M12W_OK;
        for (unsigned x = 0; x < 30; x++)
            ok &= row[x] == gradient(x, y);
    }
    CHECK(ok);
    CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
    CHECK_EQ(have, 0);
    m12w_raster_close(r);
    close(fds[0]);
    int st = 0;
    CHECK(waitpid(kid, &st, 0) == kid && WIFEXITED(st) && WEXITSTATUS(st) == 0);
    rasgen_free(&b);
}

/* Plafond de cupsBytesPerLine : un champ absurde est refusé sans qu'aucun octet soit alloué. Il doit l'être quel que soit
 * l'ordre des octets du flux, la page où il se trouve et la façon dont les octets arrivent (le champ peut tomber à cheval
 * sur deux remplissages) ; et ne jamais refuser un flux valide. Le cas d'un flux compressé est dans test_raster_ref.c. */
static void put_u32(uint8_t *p, uint32_t v)
{
    memcpy(p, &v, sizeof v);
}

static void swap4(uint8_t *p)
{
    uint8_t t = p[0];
    p[0] = p[3];
    p[3] = t;
    t = p[1];
    p[1] = p[2];
    p[2] = t;
}

/* Fait du flux natif un flux d'ordre inverse : la signature et chaque mot de 32 bits de l'en-tête à `hdr_at`. */
static void swap_header(uint8_t *stream, size_t hdr_at)
{
    swap4(stream);
    for (size_t w = 0; w < sizeof(cups_page_header2_t); w += 4)
        swap4(stream + hdr_at + w);
}

static void huge_bytes_per_line(void)
{
    rasgen_buf b = {0};
    rasgen_page pg[2] = {rasgen_default(40, 5), rasgen_default(20, 3)};
    CHECK_EQ(rasgen_make(&b, pg, 2), 0);
    const size_t bpl1 = 4 + offsetof(cups_page_header2_t, cupsBytesPerLine);
    const size_t hdr2 = 4 + sizeof(cups_page_header2_t) + 40 * 5;
    const size_t bpl2 = hdr2 + offsetof(cups_page_header2_t, cupsBytesPerLine);
    CHECK_EQ(b.len, hdr2 + sizeof(cups_page_header2_t) + 20 * 3);
    uint8_t *w = malloc(b.len);
    CHECK(w != NULL);

    static const size_t chunks[] = {0, 1, 3, 7, 391, 392, 396, 400, 5000}; /* le champ coupé de toutes les façons */
    for (size_t c = 0; c < sizeof chunks / sizeof chunks[0]; c++) {
        m12w_raster *r = NULL;
        m12w_hdr h;
        int have = 1;

        /* 1re page, ordre natif : refusée, et le flux reste refusé */
        memcpy(w, b.data, b.len);
        put_u32(w + bpl1, 0x7FFFFFFFu);
        CHECK_EQ(m12w_raster_open_mem_chunked(w, b.len, chunks[c], &r), M12W_OK);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
        CHECK_EQ(have, 0);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
        m12w_raster_close(r);

        /* 2e page seulement : la 1re se lit, ses lignes aussi, puis la 2e est refusée */
        memcpy(w, b.data, b.len);
        put_u32(w + bpl2, 0xFFFFFFFFu);
        CHECK_EQ(m12w_raster_open_mem_chunked(w, b.len, chunks[c], &r), M12W_OK);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
        CHECK_EQ(have, 1);
        uint8_t row[40];
        for (int y = 0; y < 5; y++)
            CHECK_EQ(m12w_raster_row(r, row, sizeof row), M12W_OK);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
        m12w_raster_close(r);

        /* le plafond lui-même passe, un octet de plus non */
        memcpy(w, b.data, b.len);
        put_u32(w + bpl1, M12W_RASTER_LINE_MAX);
        CHECK_EQ(m12w_raster_open_mem_chunked(w, b.len, chunks[c], &r), M12W_OK);
        have = 0;
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
        CHECK_EQ(have, 1);
        CHECK_EQ(h.bytes_per_line, M12W_RASTER_LINE_MAX);
        m12w_raster_close(r);
        put_u32(w + bpl1, M12W_RASTER_LINE_MAX + 1u);
        CHECK_EQ(m12w_raster_open_mem_chunked(w, b.len, chunks[c], &r), M12W_OK);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
        m12w_raster_close(r);

        /* flux à l'ordre d'octets inverse : le même refus, et un flux valide reste lisible */
        memcpy(w, b.data, b.len);
        swap_header(w, 4);
        CHECK_EQ(m12w_raster_open_mem_chunked(w, b.len, chunks[c], &r), M12W_OK);
        have = 0;
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_OK);
        CHECK_EQ(have, 1);
        CHECK_EQ(h.width, 40);
        CHECK_EQ(h.bytes_per_line, 40);
        m12w_raster_close(r);
        const uint32_t huge_be = __builtin_bswap32(0x7FFFFFFFu);
        put_u32(w + bpl1, huge_be);
        CHECK_EQ(m12w_raster_open_mem_chunked(w, b.len, chunks[c], &r), M12W_OK);
        CHECK_EQ(m12w_raster_next(r, &h, &have), M12W_E_INPUT);
        m12w_raster_close(r);
    }
    free(w);
    rasgen_free(&b);
}

int main(void)
{
    roundtrip();
    empty_and_garbage();
    truncations();
    args();
    from_fd();
    huge_bytes_per_line();
    T_DONE();
}
