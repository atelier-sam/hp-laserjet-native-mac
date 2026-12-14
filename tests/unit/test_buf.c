#include <string.h>

#include "buf.h"
#include "test.h"

int main(void)
{
    m12w_buf b;
    m12w_buf_init(&b, 100);
    CHECK_EQ(m12w_buf_append(&b, "abc", 3), M12W_OK);
    CHECK_EQ(m12w_buf_append(&b, NULL, 0), M12W_OK); /* rien à ajouter : NULL toléré */
    CHECK_EQ(m12w_buf_append(&b, NULL, 1), M12W_E_ARG);
    CHECK_EQ(b.len, 3);
    CHECK(memcmp(b.data, "abc", 3) == 0);

    /* gros-boutiste explicite */
    CHECK_EQ(m12w_buf_put_u32be(&b, 0x01020304u), M12W_OK);
    CHECK_EQ(m12w_buf_put_u16be(&b, 0xA1B2u), M12W_OK);
    CHECK(memcmp(b.data + 3, "\x01\x02\x03\x04\xA1\xB2", 6) == 0);
    CHECK_EQ(b.len, 9);

    /* plafond : on remplit pile à 100, le octet suivant est refusé et la longueur ne bouge pas */
    uint8_t pad[91];
    memset(pad, 7, sizeof pad);
    CHECK_EQ(m12w_buf_append(&b, pad, sizeof pad), M12W_OK);
    CHECK_EQ(b.len, 100);
    CHECK_EQ(m12w_buf_append(&b, "x", 1), M12W_E_NOMEM);
    CHECK_EQ(b.len, 100);
    CHECK_EQ(m12w_buf_put_u16be(&b, 1), M12W_E_NOMEM);
    m12w_buf_free(&b);
    CHECK(b.data == NULL && b.len == 0);

    /* croissance par doublement sur de gros volumes, contenu préservé */
    m12w_buf_init(&b, (size_t)1 << 24);
    for (uint32_t i = 0; i < 100000; i++)
        if (m12w_buf_put_u32be(&b, i) != M12W_OK) { CHECK(0); break; }
    CHECK_EQ(b.len, 400000);
    int ok = 1;
    for (uint32_t i = 0; i < 100000 && ok; i++)
        ok = b.data[4u * i + 3] == (uint8_t)i && b.data[4u * i] == (uint8_t)(i >> 24);
    CHECK(ok);
    /* un ajout qui dépasserait le plafond d'un seul coup est refusé sans toucher à l'existant */
    CHECK_EQ(m12w_buf_append(&b, b.data, ((size_t)1 << 24) - 399999), M12W_E_NOMEM);
    CHECK_EQ(b.len, 400000);
    m12w_buf_free(&b);

    /* plafond minuscule : un ajout plus grand que le plafond est refusé d'emblée */
    m12w_buf_init(&b, 2);
    CHECK_EQ(m12w_buf_append(&b, "abc", 3), M12W_E_NOMEM);
    CHECK_EQ(m12w_buf_append(&b, "ab", 2), M12W_OK);
    m12w_buf_free(&b);
    m12w_buf_free(&b); /* double free sans effet */
    T_DONE();
}
