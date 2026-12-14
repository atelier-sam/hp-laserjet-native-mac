/* Ordre du recto-verso manuel (src/duplex.c) : pages paires à rebours, PAUSE, pages impaires ; page blanche N+1 quand N
 * est impair. Les vecteurs de départ viennent du filtre HP (jeu d'or « duplex » : 2 et 4 pages) ; le reste est une
 * propriété vérifiée pour toute taille de 1 à 3000 pages. */
#include <stdlib.h>
#include <string.h>

#include "duplex.h"
#include "test.h"

#define P M12W_DUPLEX_PAUSE

static void expect(size_t pages, const size_t *want, size_t n)
{
    size_t order[64], count = 0;
    CHECK_EQ(m12w_duplex_plan(pages, order, 64, &count), M12W_OK);
    CHECK_EQ(count, n);
    CHECK_EQ(m12w_duplex_plan_len(pages), n);
    for (size_t i = 0; i < n && i < count; i++)
        CHECK_EQ(order[i], want[i]);
}

int main(void)
{
    /* Mesuré chez HP (captures/hp-duplex/recto-verso-{2,4}-long.zjs) : 2 pages = 2, PAUSE, 1 ; 4 pages = 4, 2, PAUSE, 1, 3.
     * Indices à partir de 0. */
    expect(2, (const size_t[]){1, P, 0}, 3);
    expect(4, (const size_t[]){3, 1, P, 0, 2}, 5);
    expect(6, (const size_t[]){5, 3, 1, P, 0, 2, 4}, 7);
    /* Nombre impair (HP plante) : la page blanche porte l'indice `pages` et passe la première. */
    expect(1, (const size_t[]){1, P, 0}, 3);
    expect(3, (const size_t[]){3, 1, P, 0, 2}, 5);
    expect(5, (const size_t[]){5, 3, 1, P, 0, 2, 4}, 7);

    /* Propriétés pour toute taille : chaque page lue y figure une fois, la blanche seulement si N est impair, une seule
     * PAUSE, toutes les paires (numéros) avant elle en ordre décroissant, toutes les impaires après en ordre croissant. */
    size_t *order = malloc(3010 * sizeof *order);
    CHECK(order != NULL);
    for (size_t pages = 1; pages <= 3000 && order != NULL; pages++) {
        size_t count = 0;
        CHECK_EQ(m12w_duplex_plan(pages, order, 3010, &count), M12W_OK);
        const size_t even_total = pages + (pages & 1u);
        if (count != even_total + 1u) {
            CHECK_EQ(count, even_total + 1u);
            continue;
        }
        size_t pause_at = (size_t)-1, seen = 0, prev_even = (size_t)-1, prev_odd = 0;
        int ok = 1;
        for (size_t k = 0; k < count; k++) {
            if (order[k] == P) {
                ok &= pause_at == (size_t)-1;
                pause_at = k;
                continue;
            }
            ok &= order[k] < even_total; /* indice valide, blanche comprise (indice `pages`, seulement si impair) */
            ok &= (order[k] != pages) || (pages & 1u);
            seen++;
            const size_t number = order[k] + 1u; /* numéro de page à partir de 1 */
            if (pause_at == (size_t)-1) {
                ok &= number % 2u == 0u;                        /* avant la PAUSE : que des paires */
                ok &= prev_even == (size_t)-1 || number < prev_even; /* à rebours */
                prev_even = number;
            } else {
                ok &= number % 2u == 1u;                        /* après : que des impaires */
                ok &= number > prev_odd;                        /* en ordre direct */
                prev_odd = number;
            }
        }
        ok &= pause_at == even_total / 2u; /* autant de paires que d'impaires : la PAUSE est au milieu */
        ok &= seen == even_total;
        CHECK(ok);
        if (!ok)
            break;
    }
    free(order);

    /* Refus nets. */
    size_t o[8], c = 99;
    CHECK_EQ(m12w_duplex_plan(0, o, 8, &c), M12W_E_ARG);
    CHECK_EQ(m12w_duplex_plan(2, NULL, 8, &c), M12W_E_ARG);
    CHECK_EQ(m12w_duplex_plan(2, o, 8, NULL), M12W_E_ARG);
    CHECK_EQ(m12w_duplex_plan(4, o, 4, &c), M12W_E_RANGE); /* il faut 5 entrées */
    CHECK_EQ(m12w_duplex_plan(4, o, 5, &c), M12W_OK);
    CHECK_EQ(m12w_duplex_plan_len(0), 0);
    CHECK_EQ(m12w_duplex_plan_len((size_t)-1), 0); /* le calcul déborderait */
    CHECK_EQ(m12w_duplex_plan_len((size_t)-2), 0);
    CHECK_EQ(m12w_duplex_plan(((size_t)-1), o, 8, &c), M12W_E_RANGE);
    T_DONE();
}
