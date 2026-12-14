#include "jbigw.h"

#include <stdlib.h>
#include <string.h>

#include "buf.h"
#include "jbig.h"
#include "page.h"

/* Réglages mesurés sur le filtre HP (BIH de toutes les captures) : voir docs/FORMAT-ZJS-M12W.md §4. */
#define HP_JBIG_ORDER (JBG_ILEAVE | JBG_SMID)                       /* 0x03 */
#define HP_JBIG_OPTIONS (JBG_LRLTWO | JBG_TPDON | JBG_TPBON | JBG_DPON) /* 0x5c */

typedef struct {
    m12w_buf flux; /* tout ce que le codeur émet, BIH compris */
    int echec;     /* le rappel de JBIG-KIT ne peut pas renvoyer d'erreur : on la retient ici */
} sink;

static void recueillir(unsigned char *start, size_t len, void *ctx)
{
    sink *s = ctx;
    if (s->echec)
        return;
    if (m12w_buf_append(&s->flux, start, len) != M12W_OK)
        s->echec = 1;
}

m12w_err m12w_jbig_encode(const uint8_t *bitmap, uint32_t xd, uint32_t yd, m12w_jbig_out *out)
{
    if (bitmap == NULL || out == NULL || xd == 0 || yd == 0 || xd % M12W_JBIG_BAND != 0)
        return M12W_E_ARG;
    out->bid = NULL;
    out->bid_len = 0;
    memset(out->bih, 0, sizeof out->bih);

    const size_t taille_bitmap = (size_t)(xd / 8u) * yd;
    sink s;
    s.echec = 0;
    m12w_buf_init(&s.flux, taille_bitmap + ((size_t)1 << 20));

    struct jbg_enc_state enc;
    unsigned char *plans[1] = {(unsigned char *)bitmap}; /* JBIG-KIT ne modifie pas le bitmap d'entrée */
    jbg_enc_init(&enc, xd, yd, 1, plans, recueillir, &s);
    jbg_enc_options(&enc, HP_JBIG_ORDER, HP_JBIG_OPTIONS, M12W_JBIG_BAND, 0, 0);
    jbg_enc_out(&enc);
    jbg_enc_free(&enc);

    if (s.echec || s.flux.len < M12W_JBIG_BIH_LEN) {
        m12w_buf_free(&s.flux);
        return M12W_E_JBIG;
    }
    memcpy(out->bih, s.flux.data, M12W_JBIG_BIH_LEN);
    out->bid_len = s.flux.len - M12W_JBIG_BIH_LEN;
    /* On garde le tampon tel quel et on décale : évite une copie de plusieurs Mo. */
    memmove(s.flux.data, s.flux.data + M12W_JBIG_BIH_LEN, out->bid_len);
    out->bid = s.flux.data;
    return M12W_OK;
}

void m12w_jbig_free(m12w_jbig_out *out)
{
    if (out == NULL)
        return;
    free(out->bid);
    out->bid = NULL;
    out->bid_len = 0;
}
