/* Aide du différentiel pour `states` : la table des codes d'état de l'imprimante et le choix de la langue (src/states.c), jouées sur le
 * vrai C. Fonctions pures : aucune horloge, aucun environnement (les trois variables de langue sont des ARGUMENTS).
 *
 * Entrée : u32 genre, puis selon le genre :
 *   0 LOOKUP : u32 code, u32 online (0 inconnu, 1 faux, 2 vrai), u32 langue (0 en, 1 fr)
 *   1 TABLE  : rien
 *   2 LANG   : trois valeurs facultatives (LC_ALL, LC_MESSAGES, LANG), chacune u32 présent (0 = NULL) puis, si présent, un champ
 *   3 BLOC   : u32 premier code, u32 nombre de codes : chaque code × 3 valeurs de ONLINE × 2 langues, dans cet ordre (code, online, langue)
 * Sortie :
 *   LOOKUP : u32 raison présente puis son champ, u32 classe, u32 texte présent puis son champ, u32 known, u32 code
 *   TABLE  : u32 nombre d'entrées puis, par entrée : u32 lo, u32 hi, raison (présente + champ), u32 classe, champ texte_fr, champ texte_en
 *   LANG   : u32 langue
 *   BLOC   : la suite des sorties LOOKUP, bout à bout
 *
 * Corpus : 100 000 codes (0 à 99 999) par blocs de 100 × 3 × 2, puis 100 000, UINT_MAX et les voisins des bornes de la table ; la table
 * entière ; le PRODUIT de 13 valeurs de langue sur les trois arguments (2 197 cas), dont NULL, vide, « fr », « fr_FR.UTF-8 », « fr@euro »,
 * « FR », « fra », « fr-FR », « C », « POSIX », « français » et une valeur très longue. Le tirage rejoue ensuite des codes autour des bornes
 * de la table et des combinaisons de langue. */
#include <limits.h>

#include "diff.h"
#include "states.h"

enum { K_LOOKUP = 0, K_TABLE = 1, K_LANG = 2, K_BLOC = 3 };

static void put_opt(dbuf *out, const char *s)
{
    dbuf_u32(out, s != NULL ? 1u : 0u);
    if (s != NULL)
        dbuf_str(out, s);
}

static void put_lookup(dbuf *out, unsigned code, unsigned online, unsigned lang)
{
    const m12w_state st = m12w_state_lookup(code, (m12w_ustatus_online)online, (m12w_lang)lang);
    put_opt(out, st.reason);
    dbuf_u32(out, (uint32_t)st.cls);
    put_opt(out, st.text);
    dbuf_u32(out, (uint32_t)st.known);
    dbuf_u32(out, st.code);
}

static const char *get_opt(dcur *c, char **owned)
{
    if (dcur_u32(c) == 0) {
        *owned = NULL;
        return NULL;
    }
    size_t n;
    const uint8_t *p = dcur_champ(c, &n);
    *owned = diff_cstr(p, n);
    return *owned;
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t kind = dcur_u32(&c);
    if (kind == K_LOOKUP) {
        const uint32_t code = dcur_u32(&c), online = dcur_u32(&c), lang = dcur_u32(&c);
        if (online > 2u || lang > 1u)
            diff_die("états : online ou langue hors de l'énumération");
        put_lookup(out, code, online, lang);
    } else if (kind == K_TABLE) {
        size_t count = 0;
        const m12w_state_entry *t = m12w_states_table(&count);
        dbuf_u32(out, (uint32_t)count);
        for (size_t i = 0; i < count; i++) {
            dbuf_u32(out, t[i].lo);
            dbuf_u32(out, t[i].hi);
            put_opt(out, t[i].reason);
            dbuf_u32(out, (uint32_t)t[i].cls);
            dbuf_str(out, t[i].text_fr);
            dbuf_str(out, t[i].text_en);
        }
    } else if (kind == K_LANG) {
        char *own[3];
        const char *v[3];
        for (unsigned i = 0; i < 3; i++)
            v[i] = get_opt(&c, &own[i]);
        dbuf_u32(out, (uint32_t)m12w_lang_choose(v[0], v[1], v[2]));
        for (unsigned i = 0; i < 3; i++)
            free(own[i]);
    } else if (kind == K_BLOC) {
        const uint32_t first = dcur_u32(&c), count = dcur_u32(&c);
        for (uint32_t k = 0; k < count; k++)
            for (unsigned o = 0; o < 3; o++)
                for (unsigned l = 0; l < 2; l++)
                    put_lookup(out, first + k, o, l);
    } else {
        diff_die("états : genre d'appel inconnu");
    }
    dcur_fin(&c);
}

/* ---- le plan à la main ---- */

#define BLOC 100u
#define N_BLOCS (100000u / BLOC) /* 1 000 */

static const char *const LANGS[] = {NULL,   "",        "fr",   "fr_FR.UTF-8", "fr@euro", "FR",   "fra",
                                    "fr-FR", "C",      "POSIX", "en_US",       "fran\xc3\xa7" "ais",
                                    /* une valeur longue qui commence par « fr_ » : seul le préfixe compte */
                                    "fr_FR.UTF-8@euro.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"};
#define N_LANGS (sizeof LANGS / sizeof LANGS[0])
#define N_LANG_CASES (N_LANGS * N_LANGS * N_LANGS)

/* Les codes spéciaux : hors de la plage de 0 à 99 999, extrêmes de 32 bits, voisins des bornes de chaque entrée de la table. */
static const uint32_t SPECIAL[] = {100000u, 100001u, 109999u, 999999u, 41000u * 100u, 4294967295u, 4294967294u, 2147483648u, 2147483647u,
                                   65535u,  65536u,  40999u, 41000u, 41999u, 42000u, 42999u, 43000u, 49999u, 50000u, 50999u, 51000u,
                                   39999u,  10000u,  10999u, 11000u, 9999u};
#define N_SPECIAL (sizeof SPECIAL / sizeof SPECIAL[0])

static void table_neighbours(uint32_t *out, size_t *n)
{
    size_t count = 0;
    const m12w_state_entry *t = m12w_states_table(&count);
    size_t k = 0;
    for (size_t i = 0; i < count; i++) {
        out[k++] = t[i].lo == 0 ? 0 : t[i].lo - 1u;
        out[k++] = t[i].lo;
        out[k++] = t[i].lo + 1u;
        out[k++] = t[i].hi - 1u;
        out[k++] = t[i].hi;
        out[k++] = t[i].hi + 1u;
    }
    *n = k;
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    if (idx < N_BLOCS) { /* les codes 0 à 99 999 par blocs */
        dbuf_u32(in, K_BLOC);
        dbuf_u32(in, (uint32_t)idx * BLOC);
        dbuf_u32(in, BLOC);
        return;
    }
    idx -= N_BLOCS;
    if (idx < N_SPECIAL) { /* un code hors plage, sur les 3 × 2 combinaisons */
        dbuf_u32(in, K_BLOC);
        dbuf_u32(in, SPECIAL[idx]);
        dbuf_u32(in, 1);
        return;
    }
    idx -= N_SPECIAL;
    if (idx == 0) {
        dbuf_u32(in, K_TABLE);
        return;
    }
    idx -= 1;
    if (idx < N_LANG_CASES) { /* le produit des 13 valeurs de langue */
        dbuf_u32(in, K_LANG);
        for (unsigned a = 0; a < 3; a++) {
            const char *s = LANGS[(idx / (a == 0 ? N_LANGS * N_LANGS : a == 1 ? N_LANGS : 1u)) % N_LANGS];
            dbuf_u32(in, s != NULL ? 1u : 0u);
            if (s != NULL)
                dbuf_str(in, s);
        }
        return;
    }
    idx -= N_LANG_CASES;
    /* le tirage : un LOOKUP sur un code remarquable ou tiré, ou un LANG de valeurs tirées */
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    if (fz_chance(&r, 70)) {
        uint32_t code;
        const uint32_t k = fz_below(&r, 100);
        if (k < 50) {
            uint32_t nb[512];
            size_t n;
            table_neighbours(nb, &n);
            code = nb[fz_below(&r, (uint32_t)n)];
        } else if (k < 75) {
            code = fz_below(&r, 100000);
        } else if (k < 90) {
            code = fz_interesting(&r);
        } else {
            code = (uint32_t)fz_next(&r);
        }
        dbuf_u32(in, K_LOOKUP);
        dbuf_u32(in, code);
        dbuf_u32(in, fz_below(&r, 3));
        dbuf_u32(in, fz_below(&r, 2));
    } else {
        dbuf_u32(in, K_LANG);
        for (unsigned a = 0; a < 3; a++) {
            if (fz_chance(&r, 25)) {
                dbuf_u32(in, 0);
                continue;
            }
            dbuf_u32(in, 1);
            char tmp[48];
            const uint32_t t = fz_below(&r, 6);
            if (t == 0) {
                dbuf_str(in, LANGS[1u + fz_below(&r, (uint32_t)N_LANGS - 1u)]);
            } else if (t == 1) { /* « fr » suivi d'un octet tiré : le séparateur compte, rien d'autre */
                (void)snprintf(tmp, sizeof tmp, "fr%c", (char)(1u + fz_below(&r, 126)));
                dbuf_str(in, tmp);
            } else if (t == 2) {
                (void)snprintf(tmp, sizeof tmp, "%c%c%c", (char)(1u + fz_below(&r, 126)), (char)(1u + fz_below(&r, 126)), "_.@-x"[fz_below(&r, 5)]);
                dbuf_str(in, tmp);
            } else if (t == 3) {
                dbuf_str(in, "f");
            } else if (t == 4) {
                dbuf_str(in, "fr_XX");
            } else {
                dbuf_u32(in, 0); /* un champ vide : la valeur est présente mais vide */
            }
        }
    }
}

int main(int argc, char **argv)
{
    static const diff_module m = {"states", oracle, cas};
    return diff_main(argc, argv, &m);
}
