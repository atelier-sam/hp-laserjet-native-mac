#include "halftone.h"

#include <string.h>

m12w_seuils m12w_halftone_table(uint32_t cups_compression)
{
    switch (cups_compression) {
    case 401: return m12w_seuils_cc401;
    case 1:   return m12w_seuils_cc1;
    default:  return NULL;
    }
}

m12w_err m12w_halftone_row(m12w_seuils tuile, uint32_t y, const uint8_t *gray, uint32_t width, uint8_t *out,
                           size_t out_bytes)
{
    if (tuile == NULL || gray == NULL || out == NULL)
        return M12W_E_ARG;
    if (((size_t)width + 3u) / 4u > out_bytes)
        return M12W_E_RANGE;
    memset(out, 0, out_bytes);
    const uint8_t(*case_y)[3] = tuile[y % M12W_TUILE];
    /* Un pixel dont la valeur n'est inférieure à aucun seuil de la rangée donne le niveau 0 : (g < s0) + (g < s1) + (g < s2)
     * est nul dès que g >= max(s0, s1, s2). Avec `limite` = le plus grand seuil de TOUTE la rangée de tuile (12 cases), un bloc
     * dont le minimum atteint `limite` est tout à 0 et se saute : exact par construction, pas une approximation. Le blanc pur
     * (255) en est le cas particulier (un seuil est un uint8, donc <= 255), mais une page « presque blanche » (fond à 250, PDF au
     * fond légèrement teinté) et surtout une page de texte (marges, interlignes, et dans une ligne les vides entre caractères)
     * en profitent aussi. Blocs de 64 pixels = 16 octets de sortie : sauter un bloc ne coupe jamais un octet en deux. */
    unsigned limite = 0;
    for (unsigned c = 0; c < M12W_TUILE; c++)
        for (unsigned k = 0; k < 3; k++)
            limite = case_y[c][k] > limite ? case_y[c][k] : limite;
    uint32_t tx = 0; /* x mod 12 tenu à la main : pas de division dans la boucle chaude */
    uint32_t x = 0;
    while (x < width) {
        const uint32_t fin = width - x > 64u ? x + 64u : width;
        unsigned mini = 255;
        for (uint32_t i = x; i < fin; i++)
            mini = gray[i] < mini ? gray[i] : mini;
        if (mini >= limite) {
            tx = (tx + (fin - x)) % M12W_TUILE;
            x = fin;
            continue;
        }
        for (; x < fin; x++) {
            const unsigned g = gray[x];
            const uint8_t *s = case_y[tx];
            const unsigned niveau = (unsigned)((g < s[0]) + (g < s[1]) + (g < s[2]));
            out[x >> 2] = (uint8_t)(out[x >> 2] | (niveau << (6u - 2u * (x & 3u))));
            if (++tx == M12W_TUILE)
                tx = 0;
        }
    }
    return M12W_OK;
}
