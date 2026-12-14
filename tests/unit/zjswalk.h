/* Lecteur de chunks ZjStream pour les tests : relit ce que le filtre a écrit, indépendamment de zjs.c (qui l'écrit), pour
 * qu'un test ne valide pas un défaut avec le même défaut. */
#ifndef M12W_ZJSWALK_H
#define M12W_ZJSWALK_H

#include <stddef.h>
#include <stdint.h>

typedef struct {
    uint32_t size, type, nitems, itembytes;
    const uint8_t *items; /* nitems x 12 octets */
    const uint8_t *body;  /* charge utile brute après les items (BIH, BID) */
    size_t body_len;
} zw_chunk;

static inline uint32_t zw_u32(const uint8_t *p)
{
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | (uint32_t)p[3];
}

static inline uint16_t zw_u16(const uint8_t *p)
{
    return (uint16_t)((p[0] << 8) | p[1]);
}

/* Lit le chunk à `*pos` ; 0 = fin de flux propre, 1 = un chunk lu, -1 = flux incohérent (taille, "ZZ", débordement). */
static inline int zw_next(const uint8_t *d, size_t len, size_t *pos, zw_chunk *c)
{
    if (*pos == len)
        return 0;
    if (len - *pos < 16)
        return -1;
    const uint8_t *p = d + *pos;
    c->size = zw_u32(p);
    c->type = zw_u32(p + 4);
    c->nitems = zw_u32(p + 8);
    c->itembytes = zw_u16(p + 12);
    if (p[14] != 'Z' || p[15] != 'Z' || c->size < 16 || c->size > len - *pos || c->itembytes != 12 * c->nitems ||
        16u + c->itembytes > c->size)
        return -1;
    c->items = p + 16;
    c->body = p + 16 + c->itembytes;
    c->body_len = c->size - 16u - c->itembytes;
    *pos += c->size;
    return 1;
}

/* Valeur de l'item `i` d'un chunk, et son type. */
static inline uint32_t zw_item_value(const zw_chunk *c, unsigned i)
{
    return zw_u32(c->items + 12u * i + 8);
}
static inline unsigned zw_item_type(const zw_chunk *c, unsigned i)
{
    return zw_u16(c->items + 12u * i + 4);
}

#endif
