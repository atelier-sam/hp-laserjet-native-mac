/* GÉNÉRÉ par tools/gen-tables.py depuis data/seuils-fastres*.json : NE PAS ÉDITER (make check-generated). */
#ifndef M12W_HALFTONE_TABLES_H
#define M12W_HALFTONE_TABLES_H

#include <stdint.h>

#define M12W_TUILE 12

/* seuils[y][x][0..2] = s1 >= s2 >= s3 ; niveau = (g < s1) + (g < s2) + (g < s3). Un tableau par
   valeur de cupsCompression : 401 = mode 600x400, 1 = mode 600x600 (« 1200 »). */
extern const uint8_t m12w_seuils_cc1[M12W_TUILE][M12W_TUILE][3];
extern const uint8_t m12w_seuils_cc401[M12W_TUILE][M12W_TUILE][3];

#endif
