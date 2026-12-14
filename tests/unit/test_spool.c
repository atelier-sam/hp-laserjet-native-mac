/* Réserve bornée de pages encodées (src/spool.c) : contenu intact et dans l'ordre, plafonds exacts, aucune modification
 * en cas de refus, libération idempotente. */
#include <stdlib.h>
#include <string.h>

#include "spool.h"
#include "test.h"

int main(void)
{
    m12w_spool s;
    m12w_spool_init(&s, 100, 1000);
    CHECK_EQ(s.count, 0);
    CHECK(m12w_spool_get(&s, 0) == NULL);

    /* Contenu copié (l'appelant réutilise son tampon d'une page à l'autre) et rendu dans l'ordre. */
    uint8_t buf[8];
    memset(buf, 0xAA, sizeof buf);
    CHECK_EQ(m12w_spool_add(&s, buf, 8), M12W_OK);
    memset(buf, 0xBB, sizeof buf);
    CHECK_EQ(m12w_spool_add(&s, buf, 3), M12W_OK);
    CHECK_EQ(s.count, 2);
    CHECK_EQ(s.bytes, 11);
    const m12w_spool_page *p0 = m12w_spool_get(&s, 0), *p1 = m12w_spool_get(&s, 1);
    CHECK(p0 != NULL && p1 != NULL);
    if (p0 != NULL && p1 != NULL) {
        CHECK_EQ(p0->len, 8);
        CHECK_EQ(p1->len, 3);
        CHECK(p0->data[0] == 0xAA && p0->data[7] == 0xAA);
        CHECK(p1->data[0] == 0xBB && p1->data[2] == 0xBB);
    }
    CHECK(m12w_spool_get(&s, 2) == NULL);
    CHECK(m12w_spool_get(&s, (size_t)-1) == NULL);

    /* Arguments invalides. */
    CHECK_EQ(m12w_spool_add(&s, buf, 0), M12W_E_ARG); /* une page encodée n'est jamais vide */
    CHECK_EQ(m12w_spool_add(&s, NULL, 4), M12W_E_ARG);
    CHECK_EQ(m12w_spool_add(NULL, buf, 4), M12W_E_ARG);
    CHECK_EQ(s.count, 2);

    /* Plafond d'octets : pile à 1000 passe, un octet de plus est refusé sans rien changer. */
    uint8_t *big = malloc(1000);
    CHECK(big != NULL);
    memset(big, 0x5A, 1000);
    CHECK_EQ(m12w_spool_add(&s, big, 990), M12W_E_RANGE); /* 11 + 990 = 1001 */
    CHECK_EQ(s.count, 2);
    CHECK_EQ(s.bytes, 11);
    CHECK_EQ(m12w_spool_add(&s, big, 989), M12W_OK); /* 11 + 989 = 1000 */
    CHECK_EQ(s.bytes, 1000);
    CHECK_EQ(m12w_spool_add(&s, big, 1), M12W_E_RANGE);
    CHECK_EQ(m12w_spool_add(&s, big, (size_t)-1), M12W_E_RANGE); /* pas de débordement dans la somme */
    CHECK_EQ(s.count, 3);
    m12w_spool_free(&s);
    CHECK(s.pages == NULL && s.count == 0 && s.bytes == 0);
    m12w_spool_free(&s); /* idempotent */
    m12w_spool_free(NULL);

    /* Plafond de pages, tableau qui grandit par paliers : 100 pages entrent, la 101e est refusée. */
    m12w_spool_init(&s, 100, 1u << 20);
    int ok = 1;
    for (unsigned i = 0; i < 100; i++) {
        buf[0] = (uint8_t)i;
        ok &= m12w_spool_add(&s, buf, 1) == M12W_OK;
    }
    CHECK(ok);
    CHECK_EQ(s.count, 100);
    CHECK_EQ(m12w_spool_add(&s, buf, 1), M12W_E_RANGE);
    CHECK_EQ(s.count, 100);
    ok = 1;
    for (unsigned i = 0; i < 100; i++) {
        const m12w_spool_page *p = m12w_spool_get(&s, i);
        ok &= p != NULL && p->len == 1 && p->data[0] == (uint8_t)i;
    }
    CHECK(ok);
    m12w_spool_free(&s);

    /* Plafonds nuls : tout est refusé. */
    m12w_spool_init(&s, 0, 100);
    CHECK_EQ(m12w_spool_add(&s, buf, 1), M12W_E_RANGE);
    m12w_spool_free(&s);
    m12w_spool_init(&s, 10, 0);
    CHECK_EQ(m12w_spool_add(&s, buf, 1), M12W_E_RANGE);
    m12w_spool_free(&s);

    /* Les plafonds de production : la valeur documentée n'est pas dépassable par un seul ajout absurde. */
    m12w_spool_init(&s, M12W_SPOOL_PAGES_MAX, M12W_SPOOL_BYTES_MAX);
    CHECK_EQ(m12w_spool_add(&s, big, 1000), M12W_OK);
    CHECK_EQ(m12w_spool_add(&s, big, M12W_SPOOL_BYTES_MAX), M12W_E_RANGE);
    m12w_spool_free(&s);
    free(big);
    T_DONE();
}
