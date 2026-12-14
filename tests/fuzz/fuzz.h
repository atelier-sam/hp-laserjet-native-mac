/* Cadre de fuzz sans dépendance (pas de libFuzzer : celui d'Apple clang n'en a pas, et on veut le même banc sur Linux).
 * Fuzz par MUTATION À GRAINE FIXE : chaque cas a sa propre graine (graine globale + numéro du cas), donc n'importe quel
 * cas se rejoue seul (`fuzz_x 1 <graine> <numéro>`) sans rejouer les précédents. Une faute écrit l'entrée fautive dans
 * `fuzz-fail-<nom>-<cas>.<ext>`, dit comment la rejouer, et sort en 1. Les fautes que l'on cherche sont celles d'ASan et
 * d'UBSan (compilés SANS récupération : une erreur d'exécution arrête le programme) et les invariants de chaque harnais. */
#ifndef M12W_FUZZ_H
#define M12W_FUZZ_H

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Les messages « ERROR: » / « WARNING: » du filtre (log.c, par le flux `stderr`) noieraient le compte rendu à chaque cas :
 * fz_quiet() détourne le FLUX stderr vers /dev/null et garde le vrai dans fz_err, pour les fautes du harnais. Le
 * descripteur 2 reste intact : les rapports d'ASan et d'UBSan, qui y écrivent directement, ne sont pas perdus. */
static FILE *fz_err;

static inline void fz_quiet(void)
{
    fz_err = stderr;
    FILE *devnull = fopen("/dev/null", "w");
    if (devnull != NULL)
        stderr = devnull;
}

typedef struct {
    uint64_t s;
} fz_rng;

static inline uint64_t fz_splitmix(uint64_t *x)
{
    uint64_t z = (*x += 0x9E3779B97F4A7C15ull);
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
    return z ^ (z >> 31);
}

static inline void fz_seed_case(fz_rng *r, uint64_t seed, uint64_t idx)
{
    uint64_t x = seed ^ (idx * 0xD1B54A32D192ED03ull);
    r->s = fz_splitmix(&x) | 1u; /* xorshift ne démarre pas de l'état nul */
}

/* xorshift64* */
static inline uint64_t fz_next(fz_rng *r)
{
    uint64_t x = r->s;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    r->s = x;
    return x * 0x2545F4914F6CDD1Dull;
}

static inline uint32_t fz_below(fz_rng *r, uint32_t n)
{
    return n == 0 ? 0 : (uint32_t)((fz_next(r) >> 33) % n);
}

/* Probabilité de p pour cent. */
static inline int fz_chance(fz_rng *r, uint32_t p)
{
    return fz_below(r, 100) < p;
}

/* Valeurs qui font déborder ou franchir un plafond : bornes de largeur (12/13, 20000/20001), de hauteur (30000/30001),
 * de bande (127/128/129), de BID (65535/65536), signes et mots de 32 bits. */
static const uint32_t FZ_INTERESTING[] = {0,     1,     2,      3,      4,      7,          8,          11,
                                           12,    13,    14,     15,     16,     31,         32,         63,
                                           64,    65,    100,    127,    128,    129,        255,        256,
                                           257,   400,   401,    600,    1200,   4095,       4096,       4097,
                                           65535, 65536, 20000,  20001,  30000,  30001,      0x7FFFFFFFu, 0x80000000u,
                                           0xFFFFFFFEu, 0xFFFFFFFFu};
#define FZ_NINTERESTING (sizeof FZ_INTERESTING / sizeof FZ_INTERESTING[0])

static inline uint32_t fz_interesting(fz_rng *r)
{
    return FZ_INTERESTING[fz_below(r, (uint32_t)FZ_NINTERESTING)];
}

static inline void fz_put_u32(uint8_t *p, uint32_t v)
{
    memcpy(p, &v, 4); /* ordre natif : c'est celui d'un en-tête raster RaS3 écrit par libcups */
}

/* Une mutation de buf[0..*len) (capacité cap). `dict` : fragments qui ont un sens pour le format fuzzé (mots-clés,
 * spécificateurs), insérés tels quels : sans eux, des octets au hasard n'atteignent presque jamais les branches utiles. */
static inline void fz_mutate_once(fz_rng *r, uint8_t *buf, size_t *len, size_t cap, const char *const *dict, size_t ndict)
{
    static const uint8_t SPECIAL[] = {0x00, 0xFF, 0x7F, 0x80, 0x1B, '%', '"', '\n', '\r', '\t', ' ', ':', ';', '/', '*', '\\', '\'', '{', '}', '='};
    size_t n = *len;
    switch (fz_below(r, ndict > 0 ? 10 : 9)) {
    case 0: /* un bit */
        if (n > 0)
            buf[fz_below(r, (uint32_t)n)] ^= (uint8_t)(1u << fz_below(r, 8));
        break;
    case 1: /* un octet quelconque */
        if (n > 0)
            buf[fz_below(r, (uint32_t)n)] = (uint8_t)fz_next(r);
        break;
    case 2: /* un octet remarquable */
        if (n > 0)
            buf[fz_below(r, (uint32_t)n)] = SPECIAL[fz_below(r, (uint32_t)sizeof SPECIAL)];
        break;
    case 3: /* un mot de 32 bits remarquable, à n'importe quel décalage */
        if (n >= 4)
            fz_put_u32(buf + fz_below(r, (uint32_t)(n - 3)), fz_interesting(r));
        break;
    case 4: /* retrait d'une plage */
        if (n > 1) {
            const size_t at = fz_below(r, (uint32_t)n);
            size_t cut = 1u + fz_below(r, 16);
            if (cut > n - at)
                cut = n - at;
            memmove(buf + at, buf + at + cut, n - at - cut);
            *len = n - cut;
        }
        break;
    case 5: /* insertion d'octets au hasard */
        if (n < cap) {
            const size_t at = fz_below(r, (uint32_t)n + 1u);
            size_t add = 1u + fz_below(r, 16);
            if (add > cap - n)
                add = cap - n;
            memmove(buf + at + add, buf + at, n - at);
            for (size_t i = 0; i < add; i++)
                buf[at + i] = (uint8_t)fz_next(r);
            *len = n + add;
        }
        break;
    case 6: /* duplication d'une plage */
        if (n > 0 && n < cap) {
            const size_t from = fz_below(r, (uint32_t)n);
            size_t cnt = 1u + fz_below(r, 64);
            if (cnt > n - from)
                cnt = n - from;
            if (cnt > cap - n)
                cnt = cap - n;
            const size_t at = fz_below(r, (uint32_t)n + 1u);
            uint8_t tmp[64];
            memcpy(tmp, buf + from, cnt);
            memmove(buf + at + cnt, buf + at, n - at);
            memcpy(buf + at, tmp, cnt);
            *len = n + cnt;
        }
        break;
    case 7: /* coupure */
        if (n > 0)
            *len = fz_below(r, (uint32_t)n);
        break;
    case 8: /* recopie d'une plage sur une autre */
        if (n > 1) {
            const size_t a = fz_below(r, (uint32_t)n), b = fz_below(r, (uint32_t)n);
            size_t cnt = 1u + fz_below(r, 32);
            if (cnt > n - a)
                cnt = n - a;
            if (cnt > n - b)
                cnt = n - b;
            memmove(buf + b, buf + a, cnt);
        }
        break;
    default: { /* un fragment du dictionnaire */
        const char *w = dict[fz_below(r, (uint32_t)ndict)];
        size_t wl = strlen(w);
        if (n < cap && wl > 0) {
            if (wl > cap - n)
                wl = cap - n;
            const size_t at = fz_below(r, (uint32_t)n + 1u);
            memmove(buf + at + wl, buf + at, n - at);
            memcpy(buf + at, w, wl);
            *len = n + wl;
        }
        break;
    }
    }
}

static inline void fz_mutate(fz_rng *r, uint8_t *buf, size_t *len, size_t cap, const char *const *dict, size_t ndict)
{
    const unsigned times = 1u + fz_below(r, 4);
    for (unsigned i = 0; i < times; i++)
        fz_mutate_once(r, buf, len, cap, dict, ndict);
}

typedef struct {
    uint64_t cases, seed, first;
} fz_args;

/* Arguments : [cas = 500000] [graine = 1] [premier cas = 0]. */
static inline fz_args fz_parse_args(int argc, char **argv)
{
    fz_args a = {500000u, 1u, 0u};
    if (argc > 1)
        a.cases = strtoull(argv[1], NULL, 10);
    if (argc > 2)
        a.seed = strtoull(argv[2], NULL, 10);
    if (argc > 3)
        a.first = strtoull(argv[3], NULL, 10);
    return a;
}

/* Conserve l'entrée fautive pour la rejouer, et dit sur stderr comment. */
static inline void fz_dump(const char *name, uint64_t idx, uint64_t seed, const char *ext, const void *data, size_t len)
{
    char path[256];
    snprintf(path, sizeof path, "fuzz-fail-%s-%llu.%s", name, (unsigned long long)idx, ext);
    FILE *f = fopen(path, "wb");
    if (f != NULL) {
        if (len > 0)
            (void)fwrite(data, 1, len, f);
        fclose(f);
    }
    fprintf(fz_err, "fuzz_%s: entrée conservée dans %s ; rejouer : fuzz_%s 1 %llu %llu\n", name, path, name,
            (unsigned long long)seed, (unsigned long long)idx);
}

/* ---- le générateur de flux raster (D15), partagé par fuzz_raster.c et tests/diff/diff_raster.c ---------------------------------
 * Avant la mission 8, ces mutations existaient en DEUX copies (`static` dans fuzz_raster.c, recopiées dans diff_raster.c) : deux
 * copies qui dérivent sans qu'une porte le voie. Elles sont ici, et chaque appelant fournit SEULEMENT la forme de sa graine
 * (le décalage de l'en-tête de chaque page d'un flux brut et la fin de chaque page), pas une structure imposée. Réservé à qui
 * définit FZ_RASTER_GEN avant d'inclure ce fichier : il tire <cups/raster.h>, dont les autres fuzzers n'ont pas besoin. */
#ifdef FZ_RASTER_GEN
#include <cups/raster.h>
#include <stddef.h>

#define FZ_RAS_SYNC 4u    /* octets de la signature d'un flux */
#define FZ_RAS_HDR 1796u  /* octets d'un en-tête de page v2/v3 */
#define FZ_RAS_MAXPG 4u   /* pages d'un flux remanié, et de chaque graine */

static const size_t FZ_RAS_FIELDS[] = {
    offsetof(cups_page_header2_t, cupsWidth),        offsetof(cups_page_header2_t, cupsHeight),
    offsetof(cups_page_header2_t, cupsBitsPerColor), offsetof(cups_page_header2_t, cupsBitsPerPixel),
    offsetof(cups_page_header2_t, cupsBytesPerLine), offsetof(cups_page_header2_t, cupsColorOrder),
    offsetof(cups_page_header2_t, cupsColorSpace),   offsetof(cups_page_header2_t, cupsCompression),
    offsetof(cups_page_header2_t, HWResolution[0]),  offsetof(cups_page_header2_t, HWResolution[1]),
    offsetof(cups_page_header2_t, PageSize[0]),      offsetof(cups_page_header2_t, PageSize[1]),
    offsetof(cups_page_header2_t, NumCopies),        offsetof(cups_page_header2_t, MediaPosition),
    offsetof(cups_page_header2_t, cupsMediaType),    offsetof(cups_page_header2_t, Collate),
};
#define FZ_RAS_NFIELDS (sizeof FZ_RAS_FIELDS / sizeof FZ_RAS_FIELDS[0])

/* Tailles de morceau (0 = d'un bloc) dans lesquelles un lecteur reçoit les octets : un tube rend rarement ce qu'on lui demande. */
static const size_t FZ_RAS_CHUNKS[] = {0, 0, 0, 1, 2, 3, 5, 7, 13, 64, 396, 1796};
#define FZ_RAS_NCHUNKS (sizeof FZ_RAS_CHUNKS / sizeof FZ_RAS_CHUNKS[0])

/* Un mot de l'en-tête (de la page tirée d'un flux brut, ou de la 1re page d'un flux compressé : `raw` = 0) remplacé par une valeur
 * de bord. `hdr_off[i]` : décalage de l'en-tête de la page i. Sept fois sur dix, une largeur modifiée emporte avec elle les octets
 * par ligne : l'en-tête reste COHÉRENT, sinon la page est refusée tout de suite et le reste du chemin n'est jamais atteint avec
 * ces largeurs. cupsBytesPerLine prend toutes les valeurs, 0x7FFFFFFF comprise : raster_in doit la refuser sans rien allouer. */
static inline void fz_ras_tweak_field(fz_rng *r, int raw, unsigned npages, const size_t *hdr_off, uint8_t *buf, size_t len)
{
    const size_t hdr = hdr_off[raw ? fz_below(r, npages) : 0];
    const size_t f = FZ_RAS_FIELDS[fz_below(r, (uint32_t)FZ_RAS_NFIELDS)];
    if (hdr + f + 4u > len)
        return;
    const uint32_t v = fz_interesting(r);
    fz_put_u32(buf + hdr + f, v);
    if (f == offsetof(cups_page_header2_t, cupsWidth) && fz_chance(r, 70))
        fz_put_u32(buf + hdr + offsetof(cups_page_header2_t, cupsBytesPerLine), v);
}

/* Mutation structurelle d'un flux brut : retire, duplique ou permute des pages entières de la graine `data`. `buf` ne doit pas
 * recouvrir `data`. Rend la nouvelle longueur. */
static inline size_t fz_ras_reshape_pages(fz_rng *r, const uint8_t *data, unsigned npages, const size_t *hdr_off,
                                          const size_t *page_end, uint8_t *buf, size_t cap)
{
    size_t n = FZ_RAS_SYNC;
    memcpy(buf, data, FZ_RAS_SYNC);
    const unsigned count = 1u + fz_below(r, FZ_RAS_MAXPG);
    for (unsigned i = 0; i < count; i++) {
        const unsigned src = fz_below(r, npages);
        const size_t a = hdr_off[src], b = page_end[src];
        if (n + (b - a) > cap)
            break;
        memcpy(buf + n, data + a, b - a);
        n += b - a;
    }
    return n;
}

/* Une coupure : au hasard, ou (flux brut, sept fois sur dix) juste avant ou après une frontière (fin de signature, d'en-tête, de
 * page). Rend la longueur conservée. */
static inline size_t fz_ras_cut(fz_rng *r, int raw, unsigned npages, const size_t *hdr_off, const size_t *page_end, size_t len)
{
    size_t at = fz_below(r, (uint32_t)len + 1u);
    if (raw && fz_chance(r, 70)) {
        const unsigned pg = fz_below(r, npages);
        const size_t marks[] = {FZ_RAS_SYNC, hdr_off[pg], hdr_off[pg] + FZ_RAS_HDR, page_end[pg]};
        const size_t m = marks[fz_below(r, 4)];
        at = m + fz_below(r, 3) - 1u; /* m-1, m, m+1 */
        if (at > len)
            at = len;
    }
    return at;
}
#endif /* FZ_RASTER_GEN */

#endif
