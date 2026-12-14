#include <stdlib.h>
#include <string.h>

#include "jbig.h"
#include "jbigw.h"
#include "test.h"

static uint32_t be32(const uint8_t *p)
{
    return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | (uint32_t)p[3];
}

/* Décode bih + bid avec le décodeur de JBIG-KIT et rend le bitmap (NULL si échec). Le décodeur est indépendant de
 * notre encodeur : un aller-retour réussi prouve que le flux est du JBIG1 valide, pas seulement identique à lui-même. */
static uint8_t *decoder(const m12w_jbig_out *o, uint32_t *w, uint32_t *h)
{
    struct jbg_dec_state d;
    size_t cnt = 0;
    jbg_dec_init(&d);
    int r = jbg_dec_in(&d, (unsigned char *)o->bih, M12W_JBIG_BIH_LEN, &cnt);
    if (r == JBG_EAGAIN)
        r = jbg_dec_in(&d, o->bid, o->bid_len, &cnt);
    uint8_t *img = NULL;
    if (r == JBG_EOK) {
        *w = (uint32_t)jbg_dec_getwidth(&d);
        *h = (uint32_t)jbg_dec_getheight(&d);
        size_t n = (size_t)(*w / 8u) * *h;
        img = malloc(n);
        if (img != NULL)
            memcpy(img, jbg_dec_getimage(&d, 0), n);
    }
    jbg_dec_free(&d);
    return img;
}

static uint32_t graine = 12345;
static uint8_t alea(void)
{
    graine = graine * 1664525u + 1013904223u;
    return (uint8_t)(graine >> 24);
}

int main(void)
{
    /* trois motifs : blanc, bruit, rayures — et deux tailles (une seule bande, plusieurs bandes de 128 lignes) */
    const uint32_t tailles[][2] = {{128, 12}, {256, 300}, {1024, 129}};
    for (size_t t = 0; t < sizeof tailles / sizeof tailles[0]; t++) {
        const uint32_t xd = tailles[t][0], yd = tailles[t][1];
        const size_t n = (size_t)(xd / 8) * yd;
        uint8_t *bm = malloc(n);
        for (int motif = 0; motif < 3; motif++) {
            for (size_t i = 0; i < n; i++)
                bm[i] = motif == 0 ? 0 : motif == 1 ? alea() : ((i / (xd / 8)) % 4 < 2 ? 0xFF : 0x00);
            m12w_jbig_out o;
            CHECK_EQ(m12w_jbig_encode(bm, xd, yd, &o), M12W_OK);

            /* BIH : DL=0 D=0 P=1, XD, YD, L0=128, MX=MY=0, ordre 0x03, options 0x5c */
            CHECK(o.bih[0] == 0 && o.bih[1] == 0 && o.bih[2] == 1);
            CHECK_EQ(be32(o.bih + 4), xd);
            CHECK_EQ(be32(o.bih + 8), yd);
            CHECK_EQ(be32(o.bih + 12), 128);
            CHECK(o.bih[16] == 0 && o.bih[17] == 0);
            CHECK_EQ(o.bih[18], 0x03);
            CHECK_EQ(o.bih[19], 0x5c);
            CHECK(o.bid_len > 0 && o.bid != NULL);

            uint32_t w = 0, h = 0;
            uint8_t *img = decoder(&o, &w, &h);
            CHECK(img != NULL);
            if (img != NULL) {
                CHECK_EQ(w, xd);
                CHECK_EQ(h, yd);
                CHECK(memcmp(img, bm, n) == 0);
                free(img);
            }
            m12w_jbig_free(&o);
            CHECK(o.bid == NULL && o.bid_len == 0);
        }
        free(bm);
    }

    /* refus d'entrées invalides */
    uint8_t un[16 * 12] = {0};
    m12w_jbig_out o;
    CHECK_EQ(m12w_jbig_encode(NULL, 128, 12, &o), M12W_E_ARG);
    CHECK_EQ(m12w_jbig_encode(un, 128, 12, NULL), M12W_E_ARG);
    CHECK_EQ(m12w_jbig_encode(un, 0, 12, &o), M12W_E_ARG);
    CHECK_EQ(m12w_jbig_encode(un, 128, 0, &o), M12W_E_ARG);
    CHECK_EQ(m12w_jbig_encode(un, 130, 12, &o), M12W_E_ARG); /* xd doit être un multiple de 128 */
    m12w_jbig_free(NULL);                                    /* sans effet */
    T_DONE();
}
