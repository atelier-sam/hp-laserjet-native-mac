/* Mini-cadre de tests sans dépendance : CHECK compte et rapporte, T_DONE() résume et fixe le code de sortie. Un test
 * qui échoue ne s'arrête pas (on voit tous les écarts d'un coup) mais le programme sort en 1. */
#ifndef M12W_TEST_H
#define M12W_TEST_H

#include <stdio.h>

static int t_run, t_fail;

#define CHECK(cond)                                                                                         \
    do {                                                                                                    \
        t_run++;                                                                                            \
        if (!(cond)) {                                                                                      \
            t_fail++;                                                                                       \
            fprintf(stderr, "%s:%d: ECHEC: %s\n", __FILE__, __LINE__, #cond);                                \
        }                                                                                                   \
    } while (0)

/* Égalité d'entiers avec les deux valeurs affichées en cas d'échec. */
#define CHECK_EQ(a, b)                                                                                      \
    do {                                                                                                    \
        const unsigned long long t_a = (unsigned long long)(a), t_b = (unsigned long long)(b);               \
        t_run++;                                                                                            \
        if (t_a != t_b) {                                                                                   \
            t_fail++;                                                                                       \
            fprintf(stderr, "%s:%d: ECHEC: %s == %s (%llu != %llu)\n", __FILE__, __LINE__, #a, #b, t_a, t_b); \
        }                                                                                                   \
    } while (0)

/* Une durée mesurée à l'horloge, avec sa valeur affichée en cas d'échec : un rouge dit alors de quel côté il est tombé (trop tôt =
 * le contrat est violé ; trop tard = il l'est aussi, OU la machine est chargée). `v` n'est évalué qu'une fois. Bornes : [lo ; hi[. */
#define CHECK_BETWEEN(v, lo, hi)                                                                            \
    do {                                                                                                    \
        const double t_v = (double)(v), t_lo = (double)(lo), t_hi = (double)(hi);                            \
        t_run++;                                                                                            \
        if (!(t_v >= t_lo && t_v < t_hi)) {                                                                 \
            t_fail++;                                                                                       \
            fprintf(stderr, "%s:%d: ECHEC: %s dans [%g ; %g[ (mesuré : %g)\n", __FILE__, __LINE__, #v, t_lo, t_hi, t_v); \
        }                                                                                                   \
    } while (0)

#define CHECK_BELOW(v, hi) CHECK_BETWEEN(v, -1e300, hi)
#define CHECK_ATLEAST(v, lo) CHECK_BETWEEN(v, lo, 1e300)

#define T_DONE()                                                                                            \
    do {                                                                                                    \
        printf("%s: %d verifications, %d echec(s)\n", __FILE__, t_run, t_fail);                              \
        return t_fail ? 1 : 0;                                                                              \
    } while (0)

#endif
