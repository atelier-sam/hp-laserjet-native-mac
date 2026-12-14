/* Une page, du raster aux chunks ZjStream : lignes de gris -> tramage -> bitmap 1 bit -> JBIG1 -> START_PAGE, BIH, BID+,
 * END_JBIG, END_PAGE. Rien n'est écrit sur la sortie : la page est construite ENTIÈRE dans un tampon, et c'est emit qui
 * la livre (émission page-atomique, PLAN.md §1). */
#ifndef M12W_ENCODE_H
#define M12W_ENCODE_H

#include <stdint.h>

#include "buf.h"
#include "errors.h"
#include "page.h"
#include "raster_in.h"

/* Plafond d'un tampon de page encodée : le bitmap lui-même plus 1 Mio (JBIG ne peut pas grossir au-delà, voir jbigw). */
#define M12W_PAGE_BUF_MAX (M12W_MAX_BITMAP + ((size_t)1u << 20))

/* Lit les p->geom.height lignes de la page courante et remplit `bitmap` (p->geom.bitmap_bytes octets, mis à 0 d'abord).
 * M12W_E_TRUNC si le flux s'arrête avant la dernière ligne. */
m12w_err m12w_encode_bitmap_from_raster(m12w_raster *r, const m12w_page *p, uint8_t *bitmap);

/* Ajoute à `out` les chunks de la page pour ce bitmap. `econo` = valeur de ECONOMODE (0 ou 1). */
m12w_err m12w_encode_page_chunks(const m12w_page *p, int econo, const uint8_t *bitmap, m12w_buf *out);

#endif
