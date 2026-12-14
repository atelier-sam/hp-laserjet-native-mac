/* Tampon d'octets extensible et PLAFONNÉ. Le plafond est la barrière contre une entrée qui ferait grossir la
 * mémoire sans fin : on refuse (M12W_E_NOMEM) plutôt que de laisser le système tuer le filtre en pleine page. */
#ifndef M12W_BUF_H
#define M12W_BUF_H

#include <stddef.h>
#include <stdint.h>

#include "errors.h"

typedef struct {
    uint8_t *data;
    size_t len;
    size_t cap;
    size_t max; /* plafond de len, fixé à l'initialisation */
} m12w_buf;

void m12w_buf_init(m12w_buf *b, size_t max);
void m12w_buf_free(m12w_buf *b);
m12w_err m12w_buf_append(m12w_buf *b, const void *p, size_t n);
/* Écritures gros-boutistes explicites : le format est défini octet par octet, jamais par la disposition d'une struct. */
m12w_err m12w_buf_put_u16be(m12w_buf *b, uint16_t v);
m12w_err m12w_buf_put_u32be(m12w_buf *b, uint32_t v);

#endif
