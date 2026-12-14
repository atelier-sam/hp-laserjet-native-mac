#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "test.h"
#include "zjs.h"

/* Lit un fichier entier ; NULL si absent. Les captures font partie du dépôt : leur absence est un ECHEC, pas un skip. */
static uint8_t *lire_fichier(const char *chemin, size_t *len)
{
    FILE *f = fopen(chemin, "rb");
    if (f == NULL)
        return NULL;
    size_t cap = 1 << 16, n = 0;
    uint8_t *d = malloc(cap);
    while (d != NULL) {
        size_t r = fread(d + n, 1, cap - n, f);
        n += r;
        if (n < cap)
            break;
        uint8_t *nd = realloc(d, cap * 2);
        if (nd == NULL) { free(d); d = NULL; break; }
        d = nd;
        cap *= 2;
    }
    fclose(f);
    *len = n;
    return d;
}

/* memmem n'est pas POSIX (BSD/GNU seulement) : recherche d'une signature de 4 octets, à la main. */
static const uint8_t *trouver_signature(const uint8_t *d, size_t n)
{
    for (size_t i = 0; i + 4 <= n; i++)
        if (d[i] == 'J' && d[i + 1] == 'Z' && d[i + 2] == 'J' && d[i + 3] == 'Z')
            return d + i;
    return NULL;
}

int main(void)
{
    m12w_buf b;
    m12w_buf_init(&b, (size_t)1 << 26);

    /* START_DOC : 28 octets, 1 item DMCOLLATE = 0 (captures/hp-a4-defaut/coins-A4.zjs) */
    static const uint8_t start_doc[28] = {0, 0, 0, 0x1C, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0x0C, 'Z', 'Z',
                                          0, 0, 0, 0x0C, 0, 1, 1, 0, 0, 0, 0, 0};
    zjs_item doc[1] = {{ZJS_DMCOLLATE, 0}};
    CHECK_EQ(zjs_put_chunk(&b, ZJS_START_DOC, doc, 1), M12W_OK);
    CHECK_EQ(b.len, 28);
    CHECK(memcmp(b.data, start_doc, 28) == 0);

    /* chunk sans item */
    b.len = 0;
    static const uint8_t end_page[16] = {0, 0, 0, 0x10, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 'Z', 'Z'};
    CHECK_EQ(zjs_put_chunk(&b, ZJS_END_PAGE, NULL, 0), M12W_OK);
    CHECK_EQ(b.len, 16);
    CHECK(memcmp(b.data, end_page, 16) == 0);

    /* START_PAGE d'une A4 par défaut : mêmes 13 items, mêmes valeurs, même ordre que la capture HP */
    b.len = 0;
    zjs_item page[13] = {{ZJS_DMPAPER, 9},      {ZJS_DMCOPIES, 1},     {ZJS_DMDEFAULTSOURCE, 4}, {ZJS_DMMEDIATYPE, 1},
                         {ZJS_NBIE, 1},         {ZJS_RESOLUTION_X, 600}, {ZJS_RESOLUTION_Y, 400},  {ZJS_RASTER_X, 9516},
                         {ZJS_RASTER_Y, 6828},  {ZJS_VIDEO_BPP, 2},    {ZJS_VIDEO_X, 4758},      {ZJS_VIDEO_Y, 6828},
                         {ZJS_ECONOMODE, 0}};
    CHECK_EQ(zjs_put_signature(&b), M12W_OK);
    CHECK_EQ(zjs_put_chunk(&b, ZJS_START_DOC, doc, 1), M12W_OK);
    CHECK_EQ(zjs_put_chunk(&b, ZJS_START_PAGE, page, 13), M12W_OK);
    CHECK_EQ(b.len, 4 + 28 + 172);
    size_t cap_len = 0;
    uint8_t *cap = lire_fichier("captures/hp-a4-defaut/coins-A4.zjs", &cap_len);
    CHECK(cap != NULL);
    if (cap != NULL) {
        const uint8_t *sig = trouver_signature(cap, cap_len);
        CHECK(sig != NULL && (size_t)(sig - cap) + b.len <= cap_len);
        if (sig != NULL && (size_t)(sig - cap) + b.len <= cap_len)
            CHECK(memcmp(b.data, sig, b.len) == 0); /* signature + START_DOC + START_PAGE : identiques à l'octet */
        free(cap);
    }

    /* BIH : charge de 20 octets */
    b.len = 0;
    uint8_t bih[20];
    memset(bih, 0xAB, sizeof bih);
    CHECK_EQ(zjs_put_payload_chunk(&b, ZJS_JBIG_BIH, bih, sizeof bih), M12W_OK);
    CHECK_EQ(b.len, 36);
    CHECK(b.data[3] == 36 && b.data[7] == 4 && b.data[11] == 0 && b.data[13] == 0);
    CHECK_EQ(zjs_put_payload_chunk(&b, ZJS_JBIG_BIH, bih, 19), M12W_E_ARG); /* pas un multiple de 4 */
    CHECK_EQ(zjs_put_payload_chunk(&b, ZJS_JBIG_BIH, NULL, 4), M12W_E_ARG);

    /* BID : découpe en 65536, dernier chunk complété à 4 */
    static const struct { size_t len; size_t chunks; size_t total; } cas[] = {
        {0, 0, 0},
        {1, 1, 16 + 4},
        {4, 1, 16 + 4},
        {5, 1, 16 + 8},
        {65535, 1, 16 + 65536},
        {65536, 1, 16 + 65536},
        {65537, 2, (16 + 65536) + (16 + 4)},
        {131072, 2, 2 * (16 + 65536)},
        {131073, 3, 2 * (16 + 65536) + (16 + 4)},
    };
    for (size_t i = 0; i < sizeof cas / sizeof cas[0]; i++) {
        uint8_t *data = malloc(cas[i].len ? cas[i].len : 1);
        for (size_t k = 0; k < cas[i].len; k++) data[k] = (uint8_t)(k * 7 + 3);
        b.len = 0;
        CHECK_EQ(zjs_put_bid(&b, data, cas[i].len), M12W_OK);
        CHECK_EQ(b.len, cas[i].total);
        /* on relit les chunks : tailles, type, données préservées dans l'ordre, complétion à 0 */
        size_t o = 0, n = 0, vus = 0;
        int ok = 1;
        while (o + 16 <= b.len) {
            uint32_t taille = (uint32_t)b.data[o] << 24 | (uint32_t)b.data[o + 1] << 16 | (uint32_t)b.data[o + 2] << 8 | (uint32_t)b.data[o + 3];
            ok &= b.data[o + 7] == ZJS_JBIG_BID && b.data[o + 14] == 'Z' && b.data[o + 15] == 'Z';
            ok &= taille >= 16 && taille <= 16 + ZJS_BID_MAX && taille % 4 == 0 && o + taille <= b.len;
            if (!ok) break;
            size_t charge = taille - 16;
            for (size_t k = 0; k < charge; k++) {
                if (vus < cas[i].len) ok &= b.data[o + 16 + k] == data[vus];
                else ok &= b.data[o + 16 + k] == 0;
                vus++;
            }
            o += taille;
            n++;
        }
        CHECK(ok);
        CHECK_EQ(n, cas[i].chunks);
        CHECK_EQ(o, b.len);
        free(data);
    }
    CHECK_EQ(zjs_put_bid(&b, NULL, 5), M12W_E_ARG);

    /* trop d'items pour le champ « octets d'items » (uint16) */
    zjs_item trop[65];
    memset(trop, 0, sizeof trop);
    CHECK_EQ(zjs_put_chunk(&b, ZJS_START_PAGE, trop, 65), M12W_E_RANGE);
    CHECK_EQ(zjs_put_chunk(&b, ZJS_START_PAGE, NULL, 3), M12W_E_ARG);

    /* un tampon plafonné trop petit fait remonter l'erreur au lieu d'écrire un chunk tronqué en silence */
    m12w_buf_free(&b);
    m12w_buf_init(&b, 20);
    CHECK_EQ(zjs_put_chunk(&b, ZJS_START_PAGE, page, 13), M12W_E_NOMEM);
    m12w_buf_free(&b);
    T_DONE();
}
