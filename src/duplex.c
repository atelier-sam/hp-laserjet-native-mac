#include "duplex.h"

#include <stdint.h>

size_t m12w_duplex_plan_len(size_t pages)
{
    if (pages == 0 || pages > SIZE_MAX - 2u)
        return 0;
    return pages + (pages & 1u) + 1u;
}

m12w_err m12w_duplex_plan(size_t pages, size_t *order, size_t cap, size_t *count)
{
    if (pages == 0 || order == NULL || count == NULL)
        return M12W_E_ARG;
    const size_t len = m12w_duplex_plan_len(pages);
    if (len == 0)
        return M12W_E_RANGE;
    if (cap < len)
        return M12W_E_RANGE;
    const size_t even_total = pages + (pages & 1u); /* nombre de pages après la page blanche éventuelle : toujours pair */
    size_t k = 0;
    /* Numéros de page (à partir de 1) even_total, even_total-2, … 2  ->  indices even_total-1, … 1. */
    for (size_t idx = even_total - 1u;; idx -= 2u) {
        order[k++] = idx;
        if (idx == 1u)
            break;
    }
    order[k++] = M12W_DUPLEX_PAUSE;
    /* Numéros 1, 3, … even_total-1  ->  indices 0, 2, … even_total-2. */
    for (size_t idx = 0; idx < even_total; idx += 2u)
        order[k++] = idx;
    *count = k;
    return M12W_OK;
}
