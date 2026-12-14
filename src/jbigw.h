/* Enveloppe de JBIG-KIT 2.1 (third_party/jbig, un appel neutralisé : voir PATCH.md) : bitmap 1 bit -> train JBIG1 tel
 * que HP le produit (BIH docs/FORMAT-ZJS-M12W.md §4 : DL=0 D=0 P=1, bandes de 128 lignes, ordre 0x03, options 0x5c).
 * Le découpage en chunks ZjStream n'est PAS ici (voir zjs.h) : ce module ne connaît ni chunk ni PJL. */
#ifndef M12W_JBIGW_H
#define M12W_JBIGW_H

#include <stddef.h>
#include <stdint.h>

#include "errors.h"

#define M12W_JBIG_BIH_LEN 20u

typedef struct {
    uint8_t bih[M12W_JBIG_BIH_LEN]; /* en-tête de 20 octets */
    uint8_t *bid;                   /* tout le reste du flux, concaténé ; alloué par m12w_jbig_encode */
    size_t bid_len;
} m12w_jbig_out;

/* `bitmap` : yd lignes de xd/8 octets, bit de poids fort = pixel de gauche. xd doit être un multiple de 128 et yd >= 1.
 * Sortie bornée (le bitmap lui-même plus 1 Mio) : au-delà, M12W_E_JBIG plutôt qu'une mémoire sans fin. */
m12w_err m12w_jbig_encode(const uint8_t *bitmap, uint32_t xd, uint32_t yd, m12w_jbig_out *out);
void m12w_jbig_free(m12w_jbig_out *out);

#endif
