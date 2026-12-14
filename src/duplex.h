/* Ordre d'émission du recto-verso MANUEL (`sides=two-sided-long-edge|short-edge`), mesuré sur le filtre HP
 * (docs/FORMAT-ZJS-M12W.md §6, jeu d'or « duplex » et banc différentiel) :
 *   - les pages PAIRES, de la dernière à la 2e ;
 *   - un chunk PAUSE (l'utilisateur retourne la pile) ;
 *   - les pages IMPAIRES, de la 1re à la dernière.
 * Bord long et bord court donnent le même flux. Pour un nombre IMPAIR de pages le filtre HP plante (jeu d'or : non gelé) ;
 * nous complétons par une page blanche numérotée N+1, donc la PREMIÈRE émise (verso de la dernière feuille). Fonction
 * pure, sans entrée-sortie : l'ordre se prouve à part de l'émission. */
#ifndef M12W_DUPLEX_H
#define M12W_DUPLEX_H

#include <stddef.h>

#include "errors.h"

/* Entrée du plan qui marque la PAUSE. */
#define M12W_DUPLEX_PAUSE ((size_t)-1)

/* Nombre d'entrées du plan pour `pages` pages lues : pages + (pages impaire ? 1 : 0) + 1 (la PAUSE). 0 si pages == 0 ou
 * si le calcul déborderait. */
size_t m12w_duplex_plan_len(size_t pages);

/* Écrit dans `order` (capacité `cap`) l'ordre d'émission : indices de page à partir de 0, M12W_DUPLEX_PAUSE entre les deux
 * passes. L'indice `pages` désigne la page blanche, présente seulement quand `pages` est impair. *count = nombre
 * d'entrées écrites. M12W_E_ARG si pages == 0 ou pointeur NULL, M12W_E_RANGE si `cap` est trop petit. */
m12w_err m12w_duplex_plan(size_t pages, size_t *order, size_t cap, size_t *count);

#endif
