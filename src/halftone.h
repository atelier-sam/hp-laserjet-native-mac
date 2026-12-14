/* Tramage de HP, reconstitué et prouvé à 0 bit d'écart (tools/extraire-seuils.py) : pour un pixel gris g (0 = noir)
 * en (x, y), avec les trois seuils s1 >= s2 >= s3 de la case (y mod 12, x mod 12) de la tuile :
 *     niveau = (g < s1) + (g < s2) + (g < s3)        0..3, écrit sur 2 bits (VIDEO_BPP = 2)
 * La courbe de tonalité de HP est absorbée dans les seuils. Deux tuiles : une par cupsCompression (401 et 1). */
#ifndef M12W_HALFTONE_H
#define M12W_HALFTONE_H

#include <stddef.h>
#include <stdint.h>

#include "errors.h"
#include "halftone_tables.h"

typedef const uint8_t (*m12w_seuils)[M12W_TUILE][3]; /* seuils[y][x][0..2] */

/* La tuile du mode (cupsCompression 401 = 600x400, 1 = 600x600) ; NULL pour toute autre valeur : le filtre REFUSE
 * un mode que HP n'a pas été mesuré en train de produire. */
m12w_seuils m12w_halftone_table(uint32_t cups_compression);

/* Trame UNE ligne : `gray` (width octets, ligne y de la page) -> `out` (octets du bitmap, 4 pixels par octet, bit de
 * poids fort d'abord, le niveau d'un pixel occupant ses 2 bits). `out` est d'abord mis à 0 sur out_bytes : le
 * remplissage à droite du bitmap vaut donc 0, comme chez HP. M12W_E_RANGE si out_bytes < ceil(width / 4). */
m12w_err m12w_halftone_row(m12w_seuils tuile, uint32_t y, const uint8_t *gray, uint32_t width, uint8_t *out,
                           size_t out_bytes);

#endif
