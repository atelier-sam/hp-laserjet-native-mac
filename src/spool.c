#include "spool.h"

#include <stdlib.h>
#include <string.h>

#define SPOOL_FIRST_CAP 16u

void m12w_spool_init(m12w_spool *s, size_t max_pages, size_t max_bytes)
{
    memset(s, 0, sizeof *s);
    s->max_pages = max_pages;
    s->max_bytes = max_bytes;
}

m12w_err m12w_spool_add(m12w_spool *s, const uint8_t *data, size_t len)
{
    if (s == NULL || data == NULL || len == 0)
        return M12W_E_ARG;
    /* Comparaisons sans débordement : s->bytes <= max_bytes est un invariant, donc max_bytes - bytes ne s'enroule pas. */
    if (s->count >= s->max_pages || len > s->max_bytes - s->bytes)
        return M12W_E_RANGE;
    if (s->count == s->cap) {
        size_t cap = s->cap == 0 ? SPOOL_FIRST_CAP : s->cap * 2u;
        if (cap > s->max_pages)
            cap = s->max_pages;
        if (cap > SIZE_MAX / sizeof *s->pages)
            return M12W_E_NOMEM;
        m12w_spool_page *np = realloc(s->pages, cap * sizeof *np);
        if (np == NULL)
            return M12W_E_NOMEM;
        s->pages = np;
        s->cap = cap;
    }
    uint8_t *copy = malloc(len);
    if (copy == NULL)
        return M12W_E_NOMEM;
    memcpy(copy, data, len);
    s->pages[s->count].data = copy;
    s->pages[s->count].len = len;
    s->count++;
    s->bytes += len;
    return M12W_OK;
}

const m12w_spool_page *m12w_spool_get(const m12w_spool *s, size_t i)
{
    return (s != NULL && i < s->count) ? &s->pages[i] : NULL;
}

void m12w_spool_free(m12w_spool *s)
{
    if (s == NULL)
        return;
    for (size_t i = 0; i < s->count; i++)
        free(s->pages[i].data);
    free(s->pages);
    s->pages = NULL;
    s->count = s->cap = s->bytes = 0;
}
