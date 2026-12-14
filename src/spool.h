/* Réserve BORNÉE de pages déjà encodées (chunks START_PAGE … END_PAGE), pour le recto-verso manuel.
 *
 * POURQUOI : en recto-verso manuel la 1re page émise est la DERNIÈRE page paire (docs/FORMAT-ZJS-M12W.md §6) : rien ne
 * peut partir avant la fin de l'entrée, et il faut garder tout le travail. Les pages sont gardées ENCODÉES (un texte
 * A4 pèse quelques Kio, une page de bruit quelques Mio) plutôt que brutes (32 Mio). HP en fait autant, dans un fichier
 * temporaire. Les deux plafonds ci-dessous sont la barrière contre une entrée qui ferait grossir la mémoire sans fin :
 * au-delà, on refuse (M12W_E_RANGE) AVANT d'avoir écrit un octet, plutôt que de laisser le système tuer le filtre en
 * pleine impression. */
#ifndef M12W_SPOOL_H
#define M12W_SPOOL_H

#include <stddef.h>
#include <stdint.h>

#include "errors.h"

#define M12W_SPOOL_PAGES_MAX 10000u
#define M12W_SPOOL_BYTES_MAX ((size_t)256u << 20)

typedef struct {
    uint8_t *data;
    size_t len;
} m12w_spool_page;

typedef struct {
    m12w_spool_page *pages;
    size_t count;     /* pages stockées */
    size_t cap;       /* capacité du tableau `pages` */
    size_t bytes;     /* total des octets stockés */
    size_t max_pages; /* plafonds fixés à l'initialisation */
    size_t max_bytes;
} m12w_spool;

void m12w_spool_init(m12w_spool *s, size_t max_pages, size_t max_bytes);
/* Copie `len` octets (> 0) à la suite. M12W_E_RANGE si un plafond serait dépassé (rien n'est alors stocké),
 * M12W_E_NOMEM si l'allocation échoue, M12W_E_ARG si `len` est nul ou `data` NULL. */
m12w_err m12w_spool_add(m12w_spool *s, const uint8_t *data, size_t len);
/* Page d'indice i (0 = la première ajoutée), ou NULL hors de [0, count). */
const m12w_spool_page *m12w_spool_get(const m12w_spool *s, size_t i);
void m12w_spool_free(m12w_spool *s);

#endif
