#include "zjs.h"

#include <string.h>

#define CHUNK_HEADER 16u
#define ITEM_SIZE 12u
#define ITEM_FLAG 0x0100u

static m12w_err put_header(m12w_buf *b, uint32_t total, uint32_t type, uint32_t nitems)
{
    static const uint8_t zz[2] = {'Z', 'Z'};
    m12w_err e = m12w_buf_put_u32be(b, total);
    if (e == M12W_OK) e = m12w_buf_put_u32be(b, type);
    if (e == M12W_OK) e = m12w_buf_put_u32be(b, nitems);
    if (e == M12W_OK) e = m12w_buf_put_u16be(b, (uint16_t)(nitems * ITEM_SIZE)); /* octets d'items */
    if (e == M12W_OK) e = m12w_buf_append(b, zz, sizeof zz);
    return e;
}

m12w_err zjs_put_signature(m12w_buf *b)
{
    static const uint8_t sig[4] = {'J', 'Z', 'J', 'Z'};
    return m12w_buf_append(b, sig, sizeof sig);
}

m12w_err zjs_put_chunk(m12w_buf *b, uint32_t type, const zjs_item *items, size_t nitems)
{
    if (nitems > 0 && items == NULL)
        return M12W_E_ARG;
    if (nitems > 64) /* un chunk réel en porte 13 ; le champ « octets d'items » est un uint16 */
        return M12W_E_RANGE;
    m12w_err e = put_header(b, CHUNK_HEADER + (uint32_t)nitems * ITEM_SIZE, type, (uint32_t)nitems);
    for (size_t i = 0; e == M12W_OK && i < nitems; i++) {
        e = m12w_buf_put_u32be(b, ITEM_SIZE);
        if (e == M12W_OK) e = m12w_buf_put_u16be(b, items[i].type);
        if (e == M12W_OK) e = m12w_buf_put_u16be(b, ITEM_FLAG);
        if (e == M12W_OK) e = m12w_buf_put_u32be(b, items[i].value);
    }
    return e;
}

m12w_err zjs_put_payload_chunk(m12w_buf *b, uint32_t type, const uint8_t *data, size_t len)
{
    if ((len > 0 && data == NULL) || len % 4u != 0 || len > ZJS_BID_MAX)
        return M12W_E_ARG;
    m12w_err e = put_header(b, CHUNK_HEADER + (uint32_t)len, type, 0);
    if (e == M12W_OK) e = m12w_buf_append(b, data, len);
    return e;
}

m12w_err zjs_put_bid(m12w_buf *b, const uint8_t *data, size_t len)
{
    static const uint8_t zeros[4] = {0, 0, 0, 0};
    if (len > 0 && data == NULL)
        return M12W_E_ARG;
    for (size_t off = 0; off < len;) {
        size_t n = len - off < ZJS_BID_MAX ? len - off : ZJS_BID_MAX;
        const size_t pad = (4u - n % 4u) % 4u; /* seul le dernier chunk peut ne pas être un multiple de 4 */
        m12w_err e = put_header(b, CHUNK_HEADER + (uint32_t)(n + pad), ZJS_JBIG_BID, 0);
        if (e == M12W_OK) e = m12w_buf_append(b, data + off, n);
        if (e == M12W_OK) e = m12w_buf_append(b, zeros, pad);
        if (e != M12W_OK)
            return e;
        off += n;
    }
    return M12W_OK;
}
