/* Aide du différentiel pour `erreurs` : m12w_strerror du vrai C, pour un code numérique quelconque.
 * Entrée : u32 code.  Sortie : champ (le texte).  Les cas 0 à 299 sont exhaustifs ; ensuite, valeurs aux bornes et tirage. */
#include "diff.h"
#include "errors.h"

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t code = dcur_u32(&c);
    dcur_fin(&c);
    dbuf_str(out, m12w_strerror((m12w_err)code));
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    static const uint32_t BORNES[] = {0x7FFFFFFFu, 0x80000000u, 0xFFFFFFFFu, 0xFFFFFFFEu, 65535u, 65536u, 256u, 255u, 11u, 10u, 9u};
    if (idx < 300u) {
        dbuf_u32(in, (uint32_t)idx);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    uint32_t v;
    switch (fz_below(&r, 4)) {
    case 0:
        v = fz_below(&r, 16);
        break;
    case 1:
        v = BORNES[fz_below(&r, (uint32_t)(sizeof BORNES / sizeof BORNES[0]))];
        break;
    case 2:
        v = fz_interesting(&r);
        break;
    default:
        v = (uint32_t)fz_next(&r);
        break;
    }
    dbuf_u32(in, v);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"erreurs", oracle, cas};
    return diff_main(argc, argv, &m);
}
