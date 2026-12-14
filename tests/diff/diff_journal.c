/* Aide du différentiel pour `journal` : les lignes que src/log.c écrit sur le flux `stderr`, capturées octet pour octet.
 *
 * POURQUOI open_memstream : log.c écrit par fwrite/fprintf sur `stderr`, la variable ; fuzz.h réaffecte déjà ce flux
 * (fz_quiet). On l'oriente ici, cas par cas, vers une mémoire, ce qui rend les octets EXACTS de la ligne (retour à la ligne
 * compris), sans intermédiaire.
 *
 * Entrée : u32 op, puis selon l'op
 *   0 ERROR, 1 WARNING, 2 INFO, 3 DEBUG : champ message (jamais de NUL : une chaîne C n'en a pas)
 *   4 INFO vide                         : rien
 *   5 PAGE                              : u32 numéro, u32 copies
 *   6 STATE +, 7 STATE -, 8 raison_valide : champ raison (jamais de NUL)
 * Sortie : u32 retour (0 ; pour 6 et 7 : 0 ou 0xFFFFFFFF = -1 ; pour 8 : 0 ou 1), champ (les octets écrits sur stderr).
 * Le message est passé par « %s » : le test porte sur l'assainissement et la troncature de log.c, pas sur printf. */
#define _GNU_SOURCE
#include "diff.h"
#include "log.h"

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    const uint32_t op = dcur_u32(&c);
    char *capt = NULL;
    size_t capn = 0;
    FILE *saved = stderr;
    FILE *ms = open_memstream(&capt, &capn);
    if (ms == NULL)
        diff_die("open_memstream a échoué");
    stderr = ms;
    uint32_t retour = 0;
    switch (op) {
    case 0:
    case 1:
    case 2:
    case 3:
    case 6:
    case 7:
    case 8: {
        size_t len;
        const uint8_t *m = dcur_champ(&c, &len);
        dcur_fin(&c);
        if (memchr(m, 0, len) != NULL)
            diff_die("le champ contient un NUL : hors du domaine du C (une chaîne s'arrête au NUL)");
        char *s = diff_cstr(m, len);
        if (op == 0)
            m12w_log_error("%s", s);
        else if (op == 1)
            m12w_log_warn("%s", s);
        else if (op == 2)
            m12w_log_info("%s", s);
        else if (op == 3)
            m12w_log_debug("%s", s);
        else if (op == 6)
            retour = (uint32_t)m12w_log_state_set(s);
        else if (op == 7)
            retour = (uint32_t)m12w_log_state_clear(s);
        else
            retour = (uint32_t)m12w_log_reason_valid(s);
        free(s);
        break;
    }
    case 4:
        dcur_fin(&c);
        m12w_log_info_clear();
        break;
    case 5: {
        const uint32_t number = dcur_u32(&c), copies = dcur_u32(&c);
        dcur_fin(&c);
        m12w_log_page(number, copies);
        break;
    }
    default:
        diff_die("op de journal inconnue");
    }
    stderr = saved;
    fclose(ms); /* fclose vide le tampon et publie capt/capn */
    dbuf_u32(out, retour);
    dbuf_champ(out, capt, capn);
    free(capt);
}

typedef struct {
    uint32_t op;
    const char *texte;
    uint32_t a, b;
} corpus_t;

/* Le corpus écrit à la main : les formes de log.h, puis les pièges de l'assainissement. */
static const corpus_t CORPUS[] = {
    {0, "", 0, 0},
    {0, "plain", 0, 0},
    {1, "plain", 0, 0},
    {2, "plain", 0, 0},
    {3, "plain", 0, 0},
    {0, "a\r\nERROR: faux", 0, 0},
    {2, "\033[31mrouge\033[0m", 0, 0},
    {2, "tab\there", 0, 0},
    {2, "del\x7f" "x", 0, 0},
    {2, "\x1f\x20\x7e\x7f\x80\xff", 0, 0},
    {1, "%s %d %n %x", 0, 0},
    {1, "% ", 0, 0},
    {2, "\xC3\xA9t\xC3\xA9", 0, 0},
    {2, "\xC3", 0, 0},
    {2, "\xFF\xFE\xFD", 0, 0},
    {2, "\xE2\x82", 0, 0},
    {2, "\xF0\x9F\x98\x80", 0, 0},
    {0, "ERROR: déjà préfixé", 0, 0},
    {4, "", 0, 0},
    {5, "", 0, 0},
    {5, "", 1, 1},
    {5, "", 12, 3},
    {5, "", 0xFFFFFFFFu, 0xFFFFFFFFu},
    {5, "", 0x80000000u, 0},
    {6, "media-needed", 0, 0},
    {7, "media-needed", 0, 0},
    {6, "connecting-to-device", 0, 0},
    {6, "a", 0, 0},
    {6, "a-", 0, 0},
    {6, "", 0, 0},
    {6, "-x", 0, 0},
    {6, "x y", 0, 0},
    {6, "x\ny", 0, 0},
    {6, "X", 0, 0},
    {6, "x1", 0, 0},
    {6, "x_y", 0, 0},
    {6, "x+y", 0, 0},
    {6, "\xC3\xA9", 0, 0},
    {7, "", 0, 0},
    {7, "-", 0, 0},
    {7, "a b", 0, 0},
    {8, "media-needed", 0, 0},
    {8, "", 0, 0},
    {8, "-", 0, 0},
    {8, "a", 0, 0},
    {8, "Z", 0, 0},
    {8, "toner-low-report-extra", 0, 0},
};
#define NCORPUS (sizeof CORPUS / sizeof CORPUS[0])

/* Longueurs de part et d'autre du plafond de msg[1024] de log.c (1023 octets utiles) et de la raison (47). */
static const size_t LONGUEURS_MSG[] = {1019, 1020, 1021, 1022, 1023, 1024, 1025, 1026, 1030, 1099, 1100, 1101, 2048, 3000};
static const size_t LONGUEURS_RAISON[] = {45, 46, 47, 48, 49, 100};

static const char *const WORDS[] = {"page", "imprimante", "bourrage", "papier", "toner", "travail", "annulé", "ok", "PPD", "10",
                                    "Hello", "world", "STATE:", "+", "-", ":", "=", "'", "\"", "é"};
static const char *const DICT[] = {"\r\n", "\n", "\r", "\033", "\033[31m", "\x7f", "\t", "\x01", "\x1f", "%s", "%n", "%d", "ERROR: ",
                                   "INFO:", "STATE: +x-error", "\xC3\xA9", "\xE2\x82\xAC", "\xF0\x9F\x98\x80", "\xC3", "\x80",
                                   "\xFF", "\\", "'", "\"", " "};
static const char *const REASON_DICT[] = {"media-needed", "-", "a", "z", "A", "0", "_", " ", "\n", "x-y", "-error", "+", "\xC3\xA9"};

#define BUF 4200u

static void fill_message(fz_rng *r, uint8_t *buf, size_t *len)
{
    size_t n = 0;
    const uint32_t kind = fz_below(r, 20);
    if (kind < 7) { /* une courte phrase, parfois mutée */
        for (uint32_t i = fz_below(r, 6); i > 0 && n < 200u; i--) {
            const char *w = WORDS[fz_below(r, (uint32_t)(sizeof WORDS / sizeof WORDS[0]))];
            const size_t wl = strlen(w);
            memcpy(buf + n, w, wl);
            n += wl;
            if (fz_chance(r, 80))
                buf[n++] = ' ';
        }
        if (fz_chance(r, 50))
            fz_mutate(r, buf, &n, BUF - 1u, DICT, sizeof DICT / sizeof DICT[0]);
    } else if (kind < 12) { /* des octets au hasard (sans NUL, corrigés plus bas) */
        n = fz_below(r, 90);
        for (size_t i = 0; i < n; i++)
            buf[i] = (uint8_t)fz_next(r);
    } else if (kind < 17) { /* autour du plafond de 1023 octets : le caractère de plusieurs octets tombe sur la coupe */
        static const char *const U[] = {"\xC3\xA9", "\xE2\x82\xAC", "\xF0\x9F\x98\x80", "\r\n", "\033"};
        n = LONGUEURS_MSG[fz_below(r, (uint32_t)(sizeof LONGUEURS_MSG / sizeof LONGUEURS_MSG[0]))];
        memset(buf, 'x', n);
        const size_t at = 1015u + fz_below(r, 12);
        const char *u = U[fz_below(r, 5)];
        if (at + strlen(u) <= n)
            memcpy(buf + at, u, strlen(u));
    } else { /* long et chargé de contrôles */
        n = 1031u + fz_below(r, 1500);
        for (size_t i = 0; i < n; i++)
            buf[i] = fz_chance(r, 10) ? (uint8_t)fz_next(r) : (uint8_t)(0x20u + fz_below(r, 0x5f));
    }
    diff_sans_nul(buf, n);
    *len = n;
}

static void fill_reason(fz_rng *r, uint8_t *buf, size_t *len)
{
    size_t n;
    switch (fz_below(r, 6)) {
    case 0: /* proche du plafond de 47 */
        n = LONGUEURS_RAISON[fz_below(r, (uint32_t)(sizeof LONGUEURS_RAISON / sizeof LONGUEURS_RAISON[0]))];
        for (size_t i = 0; i < n; i++)
            buf[i] = fz_chance(r, 10) ? (uint8_t)'-' : (uint8_t)('a' + (char)fz_below(r, 26));
        break;
    case 1: { /* une raison valide, mutée */
        n = (size_t)snprintf((char *)buf, 64u, "media-needed");
        fz_mutate(r, buf, &n, 120u, REASON_DICT, sizeof REASON_DICT / sizeof REASON_DICT[0]);
        break;
    }
    default: /* court, alphabet [a-z-] avec une chance d'intrus */
        n = fz_below(r, 24);
        for (size_t i = 0; i < n; i++)
            buf[i] = fz_chance(r, 15) ? (uint8_t)'-' : (uint8_t)('a' + (char)fz_below(r, 26));
        if (n > 0 && fz_chance(r, 12))
            buf[fz_below(r, (uint32_t)n)] = (uint8_t)fz_next(r);
        break;
    }
    diff_sans_nul(buf, n);
    *len = n;
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    if (idx < NCORPUS) {
        const corpus_t *k = &CORPUS[idx];
        dbuf_u32(in, k->op);
        if (k->op == 5) {
            dbuf_u32(in, k->a);
            dbuf_u32(in, k->b);
        } else if (k->op != 4) {
            dbuf_str(in, k->texte);
        }
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    uint8_t buf[BUF];
    size_t len = 0;
    const uint32_t d = fz_below(&r, 100);
    if (d < 55) {
        dbuf_u32(in, fz_below(&r, 4));
        fill_message(&r, buf, &len);
        dbuf_champ(in, buf, len);
    } else if (d < 58) {
        dbuf_u32(in, 4);
    } else if (d < 66) {
        dbuf_u32(in, 5);
        dbuf_u32(in, fz_chance(&r, 70) ? fz_below(&r, 1000) : fz_interesting(&r));
        dbuf_u32(in, fz_chance(&r, 70) ? fz_below(&r, 100) : fz_interesting(&r));
    } else {
        dbuf_u32(in, 6u + fz_below(&r, 3)); /* 6, 7 ou 8 */
        fill_reason(&r, buf, &len);
        dbuf_champ(in, buf, len);
    }
}

int main(int argc, char **argv)
{
    static const diff_module m = {"journal", oracle, cas};
    return diff_main(argc, argv, &m);
}
