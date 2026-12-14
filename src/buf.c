#include "buf.h"

#include <stdlib.h>
#include <string.h>

void m12w_buf_init(m12w_buf *b, size_t max)
{
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
    b->max = max;
}

void m12w_buf_free(m12w_buf *b)
{
    free(b->data);
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
}

m12w_err m12w_buf_append(m12w_buf *b, const void *p, size_t n)
{
    if (n == 0)
        return M12W_OK;
    if (p == NULL)
        return M12W_E_ARG;
    if (n > b->max - b->len) /* b->len <= b->max est un invariant : pas de soustraction négative */
        return M12W_E_NOMEM;
    size_t need = b->len + n;
    if (need > b->cap) {
        size_t cap = b->cap ? b->cap : 4096;
        while (cap < need) {
            if (cap > b->max / 2) { /* doubler dépasserait le plafond : on s'arrête pile au besoin */
                cap = need;
                break;
            }
            cap *= 2;
        }
        uint8_t *nd = realloc(b->data, cap);
        if (nd == NULL)
            return M12W_E_NOMEM;
        b->data = nd;
        b->cap = cap;
    }
    memcpy(b->data + b->len, p, n);
    b->len = need;
    return M12W_OK;
}

m12w_err m12w_buf_put_u16be(m12w_buf *b, uint16_t v)
{
    const uint8_t o[2] = {(uint8_t)(v >> 8), (uint8_t)v};
    return m12w_buf_append(b, o, sizeof o);
}

m12w_err m12w_buf_put_u32be(m12w_buf *b, uint32_t v)
{
    const uint8_t o[4] = {(uint8_t)(v >> 24), (uint8_t)(v >> 16), (uint8_t)(v >> 8), (uint8_t)v};
    return m12w_buf_append(b, o, sizeof o);
}
