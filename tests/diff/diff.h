/* diff.h : le cadre commun des aides du DIFFÉRENTIEL C/Rust (docs/dev/RUST-ARCHITECTURE.md, « Méthode du différentiel »).
 *
 * Une aide est un exécutable EN MODE LOT : un seul processus joue des centaines de milliers de cas, une entrée par
 * enregistrement, une sortie par enregistrement (lancer un processus par cas coûterait des heures). Elle contient deux choses :
 *   - l'ORACLE : l'appel du vrai code C (les .o de src/, et la vraie libcups pour les options) sur un enregistrement d'entrée ;
 *   - le GÉNÉRATEUR : les cas, produits dans le cadre de tests/fuzz/fuzz.h (même graine par cas, mêmes mutations, même
 *     dictionnaire d'idées) : aucune seconde chaîne de fuzz. Les premiers cas sont un corpus écrit à la main (dont ceux de
 *     tests/unit/), les suivants sont tirés à graine fixe.
 *
 * Modes (argv[1]) :
 *   protocole                       imprime « m12w-diff <version> <module> » : xtask vérifie qu'il parle à la bonne aide ;
 *   serie                           lit des enregistrements d'entrée sur stdin, écrit un enregistrement de sortie chacun ;
 *   paires <cas> <graine> <premier> écrit, pour chaque cas, l'enregistrement d'entrée PUIS la sortie du C. Un seul flux : le
 *                                   Rust n'a qu'à rejouer chaque entrée et comparer à la sortie qui la suit.
 *
 * Format d'un enregistrement (identique pour l'entrée et la sortie ; le texte de référence est en tête de
 * docs/dev/RUST-ARCHITECTURE.md) : un entier u32 petit-boutiste N, puis N octets de charge utile. Dans la charge utile : un entier
 * est un u32 petit-boutiste ; un « champ » est un u32 de longueur suivi de ces octets. Jamais de séparateur : des octets
 * quelconques, NUL compris, passent sans ambiguïté. Un flux qui finit au milieu d'un enregistrement est une faute. */
#ifndef M12W_DIFF_H
#define M12W_DIFF_H

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "fuzz.h"

#define DIFF_PROTOCOLE 1u
/* Une charge utile au-delà de ceci est une faute du flux (un entier de longueur corrompu), pas un cas : 64 Mio. */
#define DIFF_RECORD_MAX (64u << 20)

typedef struct {
    uint8_t *p;
    size_t len, cap;
} dbuf;

static inline void diff_die(const char *msg)
{
    fprintf(fz_err != NULL ? fz_err : stderr, "diff: %s\n", msg);
    exit(2);
}

static inline void dbuf_reserve(dbuf *b, size_t extra)
{
    if (extra > SIZE_MAX - b->len)
        diff_die("dbuf : taille hors limites");
    const size_t need = b->len + extra;
    if (need <= b->cap)
        return;
    size_t cap = b->cap != 0 ? b->cap : 256u;
    while (cap < need)
        cap *= 2u;
    uint8_t *q = realloc(b->p, cap);
    if (q == NULL)
        diff_die("dbuf : mémoire insuffisante");
    b->p = q;
    b->cap = cap;
}

static inline void dbuf_put(dbuf *b, const void *src, size_t n)
{
    if (n == 0)
        return;
    dbuf_reserve(b, n);
    memcpy(b->p + b->len, src, n);
    b->len += n;
}

static inline void dbuf_u32(dbuf *b, uint32_t v)
{
    const uint8_t le[4] = {(uint8_t)v, (uint8_t)(v >> 8), (uint8_t)(v >> 16), (uint8_t)(v >> 24)};
    dbuf_put(b, le, 4);
}

/* Un entier de 64 bits : deux u32 petit-boutistes, le HAUT d'abord (le même ordre que le `put64` de diff_spool.c et que l'`u64` de xtask). */
static inline void dbuf_u64(dbuf *b, uint64_t v)
{
    dbuf_u32(b, (uint32_t)(v >> 32));
    dbuf_u32(b, (uint32_t)v);
}

static inline void dbuf_champ(dbuf *b, const void *src, size_t n)
{
    if (n > UINT32_MAX)
        diff_die("champ trop long");
    dbuf_u32(b, (uint32_t)n);
    dbuf_put(b, src, n);
}

static inline void dbuf_str(dbuf *b, const char *s)
{
    dbuf_champ(b, s, strlen(s));
}

static inline void dbuf_clear(dbuf *b)
{
    b->len = 0;
}

/* Lecteur d'une charge utile : toute lecture hors des bornes est une faute du flux, jamais un débordement. */
typedef struct {
    const uint8_t *p;
    size_t len, pos;
} dcur;

static inline uint32_t dcur_u32(dcur *c)
{
    if (c->len - c->pos < 4u)
        diff_die("enregistrement d'entrée tronqué (entier)");
    const uint8_t *q = c->p + c->pos;
    c->pos += 4u;
    return (uint32_t)q[0] | ((uint32_t)q[1] << 8) | ((uint32_t)q[2] << 16) | ((uint32_t)q[3] << 24);
}

static inline uint64_t dcur_u64(dcur *c)
{
    const uint64_t hi = dcur_u32(c);
    return (hi << 32) | dcur_u32(c);
}

static inline const uint8_t *dcur_champ(dcur *c, size_t *n)
{
    const uint32_t len = dcur_u32(c);
    if (c->len - c->pos < len)
        diff_die("enregistrement d'entrée tronqué (champ)");
    const uint8_t *q = c->p + c->pos;
    c->pos += len;
    *n = len;
    return q;
}

static inline void dcur_fin(const dcur *c)
{
    if (c->pos != c->len)
        diff_die("enregistrement d'entrée : octets en trop après le dernier champ");
}

/* Une copie NUL-terminée d'un champ, pour le passer à une fonction C qui attend une chaîne. Libérer avec free(). */
static inline char *diff_cstr(const uint8_t *p, size_t n)
{
    char *s = malloc(n + 1u);
    if (s == NULL)
        diff_die("mémoire insuffisante");
    if (n != 0)
        memcpy(s, p, n);
    s[n] = '\0';
    return s;
}

/* Lit un enregistrement. 0 = fin propre du flux (aucun octet), 1 = un enregistrement lu. */
static inline int diff_read_record(FILE *in, dbuf *b)
{
    uint8_t h[4];
    const size_t got = fread(h, 1, 4, in);
    if (got == 0 && feof(in))
        return 0;
    if (got != 4)
        diff_die("flux d'entrée tronqué dans un en-tête d'enregistrement");
    const uint32_t n = (uint32_t)h[0] | ((uint32_t)h[1] << 8) | ((uint32_t)h[2] << 16) | ((uint32_t)h[3] << 24);
    if (n > DIFF_RECORD_MAX)
        diff_die("enregistrement d'entrée démesuré (longueur corrompue ?)");
    dbuf_clear(b);
    dbuf_reserve(b, n);
    if (n != 0 && fread(b->p, 1, n, in) != n)
        diff_die("flux d'entrée tronqué dans une charge utile");
    b->len = n;
    return 1;
}

static inline void diff_write_record(FILE *out, const uint8_t *p, size_t n)
{
    if (n > UINT32_MAX)
        diff_die("enregistrement de sortie démesuré");
    const uint8_t h[4] = {(uint8_t)n, (uint8_t)(n >> 8), (uint8_t)(n >> 16), (uint8_t)(n >> 24)};
    if (fwrite(h, 1, 4, out) != 4 || (n != 0 && fwrite(p, 1, n, out) != n))
        diff_die("écriture impossible sur la sortie (xtask a fermé le tube ?)");
}

typedef struct {
    const char *nom;
    /* L'oracle : une entrée -> une sortie. Ne doit JAMAIS échouer sur une entrée bien formée, quel que soit son contenu. */
    void (*oracle)(const uint8_t *in, size_t n, dbuf *out);
    /* Le cas numéro `idx` (graine `seed`) : remplit `in`. Les premiers `idx` sont le corpus écrit à la main. */
    void (*cas)(uint64_t idx, uint64_t seed, dbuf *in);
} diff_module;

static inline int diff_main(int argc, char **argv, const diff_module *m)
{
    fz_quiet(); /* le flux stderr du filtre (log.c) va à /dev/null ; nos diagnostics passent par fz_err */
    static char tampon[1 << 16];
    (void)setvbuf(stdout, tampon, _IOFBF, sizeof tampon);
    if (argc == 2 && strcmp(argv[1], "protocole") == 0) {
        printf("m12w-diff %u %s\n", DIFF_PROTOCOLE, m->nom);
        return 0;
    }
    dbuf in = {0}, out = {0};
    if (argc == 2 && strcmp(argv[1], "serie") == 0) {
        while (diff_read_record(stdin, &in)) {
            dbuf_clear(&out);
            m->oracle(in.p, in.len, &out);
            diff_write_record(stdout, out.p, out.len);
        }
        return fflush(stdout) == 0 ? 0 : 2;
    }
    if (argc == 5 && strcmp(argv[1], "paires") == 0) {
        const uint64_t cases = strtoull(argv[2], NULL, 10), seed = strtoull(argv[3], NULL, 10),
                       first = strtoull(argv[4], NULL, 10);
        for (uint64_t k = 0; k < cases; k++) {
            dbuf_clear(&in);
            dbuf_clear(&out);
            m->cas(first + k, seed, &in);
            m->oracle(in.p, in.len, &out);
            diff_write_record(stdout, in.p, in.len);
            diff_write_record(stdout, out.p, out.len);
        }
        return fflush(stdout) == 0 ? 0 : 2;
    }
    fprintf(fz_err, "usage : %s protocole | serie | paires <cas> <graine> <premier>\n", argv[0]);
    return 64;
}

/* Le PLAN du corpus écrit à la main : une liste de n-uplets d'entiers, remplie UNE fois (par la première demande), puis lue par
 * numéro de cas. Le sens des huit entiers est propre à chaque aide ; ce qui est commun, c'est que les boucles imbriquées qui
 * énumèrent les cas vivent à un seul endroit et que le numéro d'un cas ne dépend que d'elles (donc n'importe quel cas se rejoue
 * seul : `paires 1 <graine> <numéro>`). */
#define DIFF_PLAN_W 8u
typedef struct {
    uint32_t v[DIFF_PLAN_W];
} diff_item;
typedef struct {
    diff_item *p;
    size_t n, cap;
} diff_plan;

static inline diff_item *diff_plan_add(diff_plan *pl)
{
    if (pl->n == pl->cap) {
        const size_t cap = pl->cap != 0 ? pl->cap * 2u : 256u;
        diff_item *q = realloc(pl->p, cap * sizeof *q);
        if (q == NULL)
            diff_die("plan : mémoire insuffisante");
        pl->p = q;
        pl->cap = cap;
    }
    memset(&pl->p[pl->n], 0, sizeof pl->p[pl->n]);
    return &pl->p[pl->n++];
}

/* Les octets `n` d'un motif reproductible : un octet sur `densite`/256 vaut un octet tiré, les autres valent `fond`. Sert aux
 * bitmaps et aux charges utiles dont le contenu compte moins que sa FORME (longueur, compressibilité). */
static inline void diff_fill(uint8_t *p, size_t n, uint64_t seed, unsigned densite, uint8_t fond)
{
    fz_rng r;
    fz_seed_case(&r, seed, 0x5EEDu);
    for (size_t i = 0; i < n; i++) {
        const uint64_t v = fz_next(&r);
        p[i] = (unsigned)((v >> 40) & 0xFFu) < densite ? (uint8_t)(v >> 8) : fond;
    }
}

/* Un octet jamais nul, pour les entrées qui sont des chaînes C : un NUL dans un message ou une raison de journal n'existe pas
 * côté C (la chaîne s'arrête là), donc le générateur n'en tire pas (docs/dev/RUST-ARCHITECTURE.md, « Différences voulues »). */
static inline void diff_sans_nul(uint8_t *p, size_t n)
{
    for (size_t i = 0; i < n; i++)
        if (p[i] == 0)
            p[i] = 0x01;
}

#endif
