#include <string.h>

#include "halftone.h"
#include "test.h"

/* Référence naïve de la définition (une division par pixel, rien d'optimisé) : la fonction rapide doit la redire. */
static unsigned niveau(m12w_seuils t, uint32_t x, uint32_t y, unsigned g)
{
    const uint8_t *s = t[y % 12][x % 12];
    return (unsigned)((g < s[0]) + (g < s[1]) + (g < s[2]));
}

static unsigned lire(const uint8_t *row, uint32_t x)
{
    /* (unsigned) explicite : gcc -O1 ne prouve pas que le décalage reste positif et refuse l'int & 3u (-Wsign-conversion). */
    return (unsigned)(row[x / 4] >> (6 - 2 * (x % 4))) & 3u;
}

/* Le raccourci « ligne sans pixel sous la limite » doit redire la définition : un fond (blanc ou presque) et UN pixel de
 * toute valeur, à toute position (dont les frontières des blocs de 64 et la queue), dans les deux tables, ne peut pas
 * être manqué. Les fonds 250 et 240 sont ceux qui tombent juste au-dessus ou au-dessous de la limite de certaines rangées. */
static void raccourci_presque_blanc(void)
{
    static const uint8_t fonds[] = {255, 254, 250, 245, 240, 200};
    for (int m = 0; m < 2; m++) {
        m12w_seuils t = m12w_halftone_table(m ? 1u : 401u);
        static const uint32_t largeurs[] = {13, 15, 16, 17, 63, 64, 65, 127, 128, 129};
        for (size_t wi = 0; wi < sizeof largeurs / sizeof largeurs[0]; wi++) {
            const uint32_t w = largeurs[wi];
            int ok = 1;
            for (size_t bi = 0; bi < sizeof fonds; bi++)
                for (uint32_t pos = 0; pos < w; pos++)
                    for (unsigned g = 0; g < 256; g++) {
                        uint8_t gray[130], out[40];
                        memset(gray, fonds[bi], sizeof gray);
                        gray[pos] = (uint8_t)g;
                        memset(out, 0xAA, sizeof out); /* une sortie obsolète doit être remise à zéro */
                        const uint32_t y = (pos * 5u + g) % 24u;
                        if (m12w_halftone_row(t, y, gray, w, out, sizeof out) != M12W_OK) { ok = 0; continue; }
                        for (uint32_t x = 0; x < w; x++)
                            ok &= lire(out, x) == niveau(t, x, y, gray[x]);
                        for (size_t i = (w + 3u) / 4u; i < sizeof out; i++)
                            ok &= out[i] == 0;
                    }
            CHECK(ok);
        }
        /* la ligne blanche d'une sortie sale : tout à zéro */
        uint8_t blanc[128], out[40];
        memset(blanc, 255, sizeof blanc);
        memset(out, 0x55, sizeof out);
        CHECK_EQ(m12w_halftone_row(t, 3, blanc, 100, out, sizeof out), M12W_OK);
        int zeros = 1;
        for (size_t i = 0; i < sizeof out; i++)
            zeros &= out[i] == 0;
        CHECK(zeros);
    }
}

int main(void)
{
    raccourci_presque_blanc();
    CHECK(m12w_halftone_table(401) == m12w_seuils_cc401);
    CHECK(m12w_halftone_table(1) == m12w_seuils_cc1);
    CHECK(m12w_halftone_table(0) == NULL);
    CHECK(m12w_halftone_table(2) == NULL);
    CHECK(m12w_halftone_table(400) == NULL);
    CHECK(m12w_halftone_table(0xFFFFFFFFu) == NULL);

    for (int m = 0; m < 2; m++) {
        m12w_seuils t = m12w_halftone_table(m ? 1u : 401u);

        /* noir = niveau 3 partout, blanc = niveau 0 partout, quelle que soit la case */
        uint8_t noir[48], blanc[48], out[12];
        memset(noir, 0, sizeof noir);
        memset(blanc, 255, sizeof blanc);
        for (uint32_t y = 0; y < 12; y++) {
            CHECK_EQ(m12w_halftone_row(t, y, noir, 48, out, sizeof out), M12W_OK);
            int tout3 = 1;
            for (uint32_t x = 0; x < 48; x++) tout3 &= lire(out, x) == 3;
            CHECK(tout3);
            CHECK_EQ(m12w_halftone_row(t, y, blanc, 48, out, sizeof out), M12W_OK);
            int tout0 = 1;
            for (size_t i = 0; i < sizeof out; i++) tout0 &= out[i] == 0;
            CHECK(tout0);
        }

        /* égalité avec la référence sur toutes les valeurs de gris, toutes les cases, des largeurs non multiples de 4 */
        int ok = 1;
        uint8_t ligne[53];
        for (unsigned g = 0; g < 256 && ok; g++) {
            memset(ligne, (int)g, sizeof ligne);
            for (uint32_t y = 0; y < 13 && ok; y++) {
                uint8_t r[15];
                if (m12w_halftone_row(t, y, ligne, 53, r, sizeof r) != M12W_OK) { ok = 0; break; }
                for (uint32_t x = 0; x < 53; x++) ok &= lire(r, x) == niveau(t, x, y, g);
                for (uint32_t x = 53; x < 56; x++) ok &= lire(r, x) == 0;   /* remplissage du dernier octet */
                ok &= r[14] == 0;                                           /* octet de remplissage au-delà de la ligne */
            }
        }
        CHECK(ok);

        /* ordre des bits : le pixel 0 occupe les 2 bits de poids fort */
        uint8_t un[4] = {255, 255, 255, 255}, r1[1];
        un[0] = 0;
        CHECK_EQ(m12w_halftone_row(t, 0, un, 4, r1, 1), M12W_OK);
        CHECK_EQ(r1[0], 0xC0);
        un[0] = 255; un[3] = 0;
        CHECK_EQ(m12w_halftone_row(t, 0, un, 4, r1, 1), M12W_OK);
        CHECK_EQ(r1[0], 0x03);

        /* périodicité 12 en x et en y */
        uint8_t degrade[60], ra[15], rb[15];
        for (unsigned i = 0; i < 60; i++) degrade[i] = (uint8_t)(i * 4);
        memset(degrade + 12, degrade[0], 12); /* deux colonnes de tuile de même gris */
        CHECK_EQ(m12w_halftone_row(t, 5, degrade, 60, ra, sizeof ra), M12W_OK);
        CHECK_EQ(m12w_halftone_row(t, 17, degrade, 60, rb, sizeof rb), M12W_OK);
        CHECK(memcmp(ra, rb, sizeof ra) == 0);
    }

    /* contrats d'erreur */
    uint8_t g1[8] = {0}, o1[2];
    m12w_seuils t = m12w_halftone_table(401);
    CHECK_EQ(m12w_halftone_row(t, 0, g1, 8, o1, 1), M12W_E_RANGE);   /* 8 px = 2 octets, 1 donné */
    CHECK_EQ(m12w_halftone_row(t, 0, g1, 8, o1, 2), M12W_OK);
    CHECK_EQ(m12w_halftone_row(NULL, 0, g1, 8, o1, 2), M12W_E_ARG);
    CHECK_EQ(m12w_halftone_row(t, 0, NULL, 8, o1, 2), M12W_E_ARG);
    CHECK_EQ(m12w_halftone_row(t, 0, g1, 8, NULL, 2), M12W_E_ARG);
    CHECK_EQ(m12w_halftone_row(t, 0, g1, 0, o1, 2), M12W_OK);        /* largeur 0 : ligne vide, tout à 0 */
    CHECK(o1[0] == 0 && o1[1] == 0);
    T_DONE();
}
