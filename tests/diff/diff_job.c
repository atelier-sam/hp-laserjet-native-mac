/* Aide du différentiel pour `job` : m12w_job_make du vrai C (src/job.c), avec le vrai lecteur de PPD (src/ppdmin.c) et la vraie
 * libcups (cupsParseOptions, cupsGetOption : l'ORACLE des options, D6).
 *
 * Entrée : champ texte du PPD (octets quelconques, la longueur est celle du champ), champ titre et champ options (deux chaînes C :
 * le premier NUL les termine, comme argv).
 * Sortie : u32 code du lecteur de PPD ; s'il vaut M12W_OK : u32 code de job_make, champ journal (ce que le filtre a écrit sur
 * stderr pendant job_make : les lignes « WARNING: » et « ERROR: » exactes), puis si le code de job_make vaut M12W_OK : champ titre
 * assaini, champ des réglages PJL, u32 econo, u32 manual_duplex. Sur un refus, le contenu partiel du travail n'est pas lu : job_make
 * le libère lui-même, personne ne le voit.
 *
 * Le PPD est un PARAMÈTRE du cas, pas un fichier : huit familles de PPD sont écrites ici (celui de HP, aucun gabarit, huit options
 * à gabarit court, huit options dont les gabarits développés dépassent PJL_SETTINGS_MAX, un gabarit refusé, un gabarit qui ne
 * contient qu'un spécificateur inconnu, des conditions `%?…;` sensibles à la casse du choix, des défauts qui ne sont pas les
 * premiers), car c'est la sortie du lecteur de PPD qui nourrit job_make et que les plafonds se touchent par le PPD.
 *
 * Hors du champ de ce banc, par construction : `title == NULL` (job_make le lit comme « »), `options == NULL` (idem), `ppd == NULL`
 * et `job == NULL` (M12W_E_ARG) n'existent pas côté Rust, où l'on passe des tranches et des références. Ils restent gardés par
 * tests/unit/test_job.c.
 *
 * Corpus : un PLAN écrit à la main (chaque famille de PPD contre une liste d'options et de titres : valeurs de pjlDensity bonnes,
 * inconnues, vides, mal citées ; EconoMode sous toutes ses formes ; sides sous toutes ses formes ; `no<option>` ; doublons et casse ;
 * les options qui dépassent le plafond des réglages), puis un tirage à graine fixe (options tirées d'un vocabulaire puis mutées). */
#include <stdio.h>

#include "diff.h"
#include "hp_ppd.h"
#include "job.h"
#include "ppdmin.h"

/* ---- l'oracle ---- */

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    size_t pl, tl, ol;
    const uint8_t *ppd_text = dcur_champ(&c, &pl);
    const uint8_t *title = dcur_champ(&c, &tl);
    const uint8_t *options = dcur_champ(&c, &ol);
    dcur_fin(&c);
    m12w_ppd *ppd = calloc(1, sizeof *ppd);
    if (ppd == NULL)
        diff_die("mémoire insuffisante");
    const m12w_err pe = m12w_ppd_parse((const char *)ppd_text, pl, ppd);
    dbuf_u32(out, (uint32_t)pe);
    if (pe != M12W_OK) {
        free(ppd);
        return;
    }
    char *ts = diff_cstr(title, tl), *os = diff_cstr(options, ol);
    /* Le journal du filtre part sur le FLUX stderr : on le détourne le temps de l'appel vers une mémoire, pour le comparer. */
    char *log = NULL;
    size_t log_len = 0;
    FILE *mem = open_memstream(&log, &log_len);
    if (mem == NULL)
        diff_die("open_memstream impossible");
    FILE *saved = stderr;
    stderr = mem;
    m12w_job job;
    memset(&job, 0xEE, sizeof job); /* job_make doit tout écrire lui-même ; un champ laissé tel quel se verrait */
    const m12w_err je = m12w_job_make(ts, os, ppd, &job);
    stderr = saved;
    (void)fclose(mem);
    dbuf_u32(out, (uint32_t)je);
    dbuf_champ(out, log != NULL ? log : "", log_len);
    if (je == M12W_OK) {
        dbuf_str(out, job.title);
        dbuf_champ(out, job.pjl.data, job.pjl.len);
        dbuf_u32(out, (uint32_t)job.econo);
        dbuf_u32(out, (uint32_t)job.manual_duplex);
        m12w_job_free(&job);
    }
    free(log);
    free(ts);
    free(os);
    free(ppd);
}

/* ---- les PPD ---- */

static void put_opt(dbuf *t, const char *name, const char *tmpl, const char *deflt, const char *const *choices, unsigned nch)
{
    char line[1024];
    (void)snprintf(line, sizeof line, "*cupsPJL %s: \"%s\"\n", name, tmpl);
    dbuf_str(t, line);
    (void)snprintf(line, sizeof line, "*Default%s: %s\n", name, deflt);
    dbuf_str(t, line);
    for (unsigned i = 0; i < nch; i++) {
        (void)snprintf(line, sizeof line, "*%s %s/%s: \"\"\n", name, choices[i], choices[i]);
        dbuf_str(t, line);
    }
}

#define LONG47 "Bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" /* 47 octets */
#define N_PPD 10u

static void build_ppd(uint32_t id, dbuf *t)
{
    static const char *const ABC[] = {"A", "B", "C"};
    static const char *const AB47[] = {"A", LONG47};
    static const char *const MODES[] = {"Fast", "Slow", "slow"};
    static const char *const DENS[] = {"1", "2", "3", "4", "5"};
    dbuf_str(t, "*PPD-Adobe: \"4.3\"\n");
    char name[32], tmpl[256];
    switch (id) {
    case 0: /* celui de HP */
        dbuf_put(t, HP, sizeof HP - 1u);
        break;
    case 1: /* aucun gabarit */
        break;
    case 2: /* huit options à gabarit court : le maximum du lecteur */
        for (unsigned i = 0; i < 8; i++) {
            (void)snprintf(name, sizeof name, "pjlO%u", i);
            (void)snprintf(tmpl, sizeof tmpl, "@PJL SET O%u = %%s%%n", i);
            put_opt(t, name, tmpl, "A", ABC, 3);
        }
        break;
    case 3: /* huit options dont le gabarit répète 12 fois la valeur : 8 x (12 x 47 + 16) dépasse 4 096 */
        for (unsigned i = 0; i < 8; i++) {
            (void)snprintf(name, sizeof name, "pjlK%u", i);
            (void)snprintf(tmpl, sizeof tmpl, "@PJL SET K%u = %%s%%s%%s%%s%%s%%s%%s%%s%%s%%s%%s%%s%%n", i);
            put_opt(t, name, tmpl, "A", AB47, 2);
        }
        break;
    case 4: /* HP, plus une option dont le gabarit ouvrirait un second travail */
        dbuf_put(t, HP, sizeof HP - 1u);
        put_opt(t, "pjlBad", "@PJL EOJ%n@PJL JOB NAME=X%n", "A", ABC, 3);
        break;
    case 5: /* le gabarit de la densité a un spécificateur inconnu */
        put_opt(t, "pjlDensity", "@PJL SET DENSITY = %x%n", "3", DENS, 5);
        put_opt(t, "pjlJamRecovery", "@PJL SET JAMRECOVERY = %s%n", "False", (const char *const[]){"True", "False"}, 2);
        break;
    case 6: /* des conditions : la casse de la valeur ne compte pas, l'orthographe rendue est celle du PPD */
        put_opt(t, "pjlMode", "@PJL SET MODE = %?Fast:F;%?slow:S;%?SLOW:SS;%?FAST:ff;%n", "Fast", MODES, 3);
        put_opt(t, "pjlDensity", "@PJL SET DENSITY = %s%n", "3", DENS, 5);
        break;
    case 7: /* des défauts qui ne sont pas les premiers choix */
        put_opt(t, "pjlDensity", "@PJL SET DENSITY = %s%n", "5", DENS, 5);
        put_opt(t, "pjlJamRecovery", "@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n", "True",
                (const char *const[]){"False", "True"}, 2);
        break;
    case 8: /* un nom d'option en minuscules : cupsGetOption ne tient pas compte de la casse de la clé */
        put_opt(t, "pjldensity", "@PJL SET DENSITY = %s%n", "3", DENS, 5);
        break;
    case 9: /* un gabarit qui n'écrit rien, puis un autre qui écrit */
        put_opt(t, "pjlNothing", "", "A", ABC, 3);
        put_opt(t, "pjlDensity", "@PJL SET DENSITY = %s%n", "3", DENS, 5);
        break;
    default:
        diff_die("famille de PPD inconnue");
    }
}

/* ---- le plan à la main ---- */

static const char *const HAND_OPTIONS[] = {
    "", " ", "pjlDensity=1", "pjlDensity=3", "pjlDensity=5", "pjlDensity=0", "pjlDensity=6", "pjlDensity=9", "pjlDensity=-1",
    "pjlDensity=", "pjlDensity", "nopjlDensity", "NOpjlDensity", "pjldensity=2", "PJLDENSITY=4", "pjlDensity=\"3\"", "pjlDensity='4'",
    "pjlDensity=3,4", "pjlDensity=3 pjlDensity=4", "pjlDensity=4 pjlDensity=3", "pjlDensity=abc", "pjlDensity=\"unterminated",
    "pjlDensity=1 pjlJamRecovery=True", "pjlJamRecovery=True", "pjlJamRecovery=true", "pjlJamRecovery=TRUE", "pjlJamRecovery=False",
    "pjlJamRecovery=false", "pjlJamRecovery=on", "pjlJamRecovery=off", "pjlJamRecovery=1", "pjlJamRecovery", "nopjlJamRecovery",
    "pjlJamRecovery=", "pjlJamRecovery=Tru", "pjlJamRecovery=Truee", "pjlJamRecovery=True,False",
    "EconoMode", "EconoMode=True", "EconoMode=true", "EconoMode=TRUE", "EconoMode=False", "EconoMode=false", "EconoMode=FALSE",
    "EconoMode=fAlSe", "EconoMode=0", "EconoMode=1", "EconoMode=", "EconoMode=\"false\"", "EconoMode='False'", "EconoMode=falsee",
    "EconoMode=fals", "noEconoMode", "econoMode=true", "ECONOMODE=False", "econoMode", "EconoMode EconoMode=false",
    "EconoMode=false EconoMode=true", "EconoMode=true EconoMode=false",
    "sides=one-sided", "sides=two-sided-long-edge", "sides=two-sided-short-edge", "sides=TWO-SIDED-LONG-EDGE",
    "sides=Two-Sided-Short-Edge", "sides=two-sided-long-edge2", "sides=two-sided-long", "sides=two-sided-short", "sides=", "sides",
    "nosides", "SIDES=two-sided-short-edge", "sides=\"two-sided-long-edge\"", "sides='two-sided-short-edge'",
    "sides=one-sided,two-sided-long-edge", "sides=two-sided-long-edge sides=one-sided", "sides=one-sided sides=two-sided-long-edge",
    "sides=\"two-sided-long-edge", "sides=two-sided-long-edge ", " sides=two-sided-short-edge",
    "pjlO0=B pjlO1=C pjlO2=A", "pjlO0=b pjlO7=c", "pjlO3=Z", "pjlK0=Bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    "pjlK0=B pjlK1=B pjlK2=B pjlK3=B pjlK4=B pjlK5=B pjlK6=B pjlK7=B", "pjlK0=B pjlK1=B pjlK2=B pjlK3=B pjlK4=B pjlK5=B pjlK6=B",
    "pjlK0=B pjlK1=B pjlK2=B pjlK3=B", "pjlK0=B pjlK1=B pjlK2=B pjlK3=B pjlK4=B", "pjlK0=B pjlK1=B pjlK2=B pjlK3=B pjlK4=B pjlK5=B",
    "pjlBad=A", "pjlBad=B", "pjlMode=Fast", "pjlMode=fast", "pjlMode=FAST", "pjlMode=Slow", "pjlMode=slow", "pjlMode=SLOW", "pjlMode=x",
    "pjlNothing=B", "pjlDensity=2 pjlNothing=B",
    "PageSize=A4 Resolution=600dpi copies=3 foo=bar", "media=a4 print-quality=5 job-uuid=urn:uuid:1234",
    "pjlDensity=4 EconoMode=true sides=two-sided-long-edge pjlJamRecovery=True foo=bar",
    "{a=b} pjlDensity=2", "a={b c} sides=two-sided-short-edge", "a='b c' EconoMode=false",
    "\t pjlDensity=4\n sides=two-sided-long-edge\r\n", "\xC3\xA9=1 pjlDensity=2", "pjlDensity=\xC3\xA9",
};
#define N_HAND_OPTIONS (sizeof HAND_OPTIONS / sizeof HAND_OPTIONS[0])

static const char *const HAND_TITLES[] = {
    "", "essai", "document.pdf", "Rapport trimestriel 2026", "\xC3\xA9 \xC3\xA0 \xC3\xA7 \xE2\x82\xAC \xE2\x80\x93 test", "a\r\n@PJL EOJ",
    "x\033%-12345X@PJL EOJ\ty\x7f",
    ("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
     "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
};
#define N_HAND_TITLES (sizeof HAND_TITLES / sizeof HAND_TITLES[0])

/* ---- l'émission d'une entrée ---- */

/* v[0] famille de PPD, v[1] numéro d'options, v[2] numéro de titre. */
static void emit(const diff_item *it, dbuf *in)
{
    dbuf t = {0};
    build_ppd(it->v[0], &t);
    dbuf_champ(in, t.p, t.len);
    free(t.p);
    dbuf_str(in, HAND_TITLES[it->v[2] % N_HAND_TITLES]);
    dbuf_str(in, HAND_OPTIONS[it->v[1] % N_HAND_OPTIONS]);
}

static diff_plan plan;

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    for (uint32_t ppd = 0; ppd < N_PPD; ppd++)
        for (uint32_t o = 0; o < N_HAND_OPTIONS; o++) {
            diff_item *it = diff_plan_add(&plan);
            it->v[0] = ppd;
            it->v[1] = o;
            it->v[2] = (o + ppd) % (uint32_t)N_HAND_TITLES;
        }
    /* chaque titre une fois, avec le PPD de HP et sans option */
    for (uint32_t k = 0; k < N_HAND_TITLES; k++) {
        diff_item *it = diff_plan_add(&plan);
        it->v[0] = 0;
        it->v[1] = 0;
        it->v[2] = k;
    }
}

/* ---- le tirage ---- */

static const char *const NAMES[] = {"pjlDensity", "pjlJamRecovery", "EconoMode", "sides", "pjldensity", "pjlO0", "pjlO1", "pjlO7", "pjlK0",
                                    "pjlK1", "pjlK2", "pjlK3", "pjlK4", "pjlK5", "pjlK6", "pjlK7", "pjlBad", "pjlMode", "pjlNothing", "foo",
                                    "PageSize", "Resolution", "copies", "print-quality", "a", "no"};
static const char *const VALS[] = {"1", "2", "3", "4", "5", "0", "6", "9", "True", "False", "true", "false", "TRUE", "FALSE", "on", "off",
                                   "A", "B", "C", "a", "b", "c", "Z", "Fast", "fast", "Slow", "slow", "SLOW", "x", "", "two-sided-long-edge",
                                   "two-sided-short-edge", "one-sided", "Two-Sided-Long-Edge", "two-sided-long", "a b", "'a b'", "\"a b\"",
                                   LONG47, "3,4", "{x=1 y=2}", "\xC3\xA9", "\"unterminated", "'unterminated", "\\"};
static const char *const SEPS[] = {" ", " ", " ", " ", "  ", "\t", "\n", "\r\n"};
static const char *const DICT[] = {"pjlDensity=", "pjlJamRecovery=", "EconoMode=", "EconoMode", "noEconoMode", "sides=", "no", "NO", "=", " ",
                                   "\t", "\"", "'", "\\", "{", "}", ",", "true", "false", "two-sided-long-edge", "\xC3\xA9", "\xFF", "\x01"};
#define N_DICT (sizeof DICT / sizeof DICT[0])

static void put_flipped(fz_rng *r, dbuf *b, const char *s)
{
    for (; *s != '\0'; s++) {
        char ch = *s;
        if (fz_chance(r, 25)) {
            if (ch >= 'a' && ch <= 'z')
                ch = (char)(ch - 'a' + 'A');
            else if (ch >= 'A' && ch <= 'Z')
                ch = (char)(ch - 'A' + 'a');
        }
        dbuf_put(b, &ch, 1);
    }
}

static void gen_options(fz_rng *r, dbuf *o)
{
    const uint32_t cls = fz_below(r, 100);
    const unsigned items = cls < 8 ? 8u + fz_below(r, 12) : (cls < 60 ? 1u + fz_below(r, 4) : fz_below(r, 3));
    for (unsigned i = 0; i < items; i++) {
        if (i > 0)
            dbuf_str(o, SEPS[fz_below(r, (uint32_t)(sizeof SEPS / sizeof SEPS[0]))]);
        const char *nm = NAMES[fz_below(r, (uint32_t)(sizeof NAMES / sizeof NAMES[0]))];
        switch (fz_below(r, 10)) {
        case 0: /* booléen nu */
            put_flipped(r, o, nm);
            break;
        case 1: /* contraire */
            dbuf_str(o, fz_chance(r, 70) ? "no" : "NO");
            put_flipped(r, o, nm);
            break;
        case 2: /* nom= (valeur vide) */
            put_flipped(r, o, nm);
            dbuf_str(o, "=");
            break;
        default:
            put_flipped(r, o, nm);
            dbuf_str(o, "=");
            put_flipped(r, o, VALS[fz_below(r, (uint32_t)(sizeof VALS / sizeof VALS[0]))]);
            break;
        }
    }
}

static void gen_title(fz_rng *r, dbuf *t)
{
    const uint32_t cls = fz_below(r, 100);
    const uint32_t n = cls < 70 ? fz_below(r, 30) : (cls < 90 ? 240u + fz_below(r, 30) : fz_below(r, 700));
    for (uint32_t i = 0; i < n; i++) {
        const uint32_t k = fz_below(r, 100);
        if (k < 80) {
            const char ch = (char)(0x20 + fz_below(r, 0x5F));
            dbuf_put(t, &ch, 1);
        } else if (k < 90) {
            const char ch = (char)(1u + fz_below(r, 0x1F)); /* jamais de NUL : le titre est une chaîne C, le premier NUL la coupe */
            dbuf_put(t, &ch, 1);
        } else if (k < 97) {
            static const char *const SEQ[] = {"\xC3\xA9", "\xE2\x82\xAC", "\xF0\x9F\x98\x80", "\xE2\x82", "\x80", "\xFF"};
            dbuf_str(t, SEQ[fz_below(r, 6)]);
        } else {
            const char ch = (char)(0x80u + fz_below(r, 0x80));
            dbuf_put(t, &ch, 1);
        }
    }
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    build_plan();
    if (idx < plan.n) {
        emit(&plan.p[idx], in);
        return;
    }
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    dbuf ppd = {0}, title = {0}, opts = {0};
    const uint32_t p = fz_below(&r, 100);
    build_ppd(p < 30 ? 0u : (p < 40 ? 7u : fz_below(&r, N_PPD)), &ppd);
    gen_title(&r, &title);
    gen_options(&r, &opts);
    if (fz_chance(&r, 35)) {
        size_t len = opts.len;
        const size_t cap = opts.len + 64u;
        uint8_t *buf = malloc(cap);
        if (buf == NULL)
            diff_die("mémoire insuffisante");
        if (opts.len != 0)
            memcpy(buf, opts.p, opts.len);
        fz_mutate(&r, buf, &len, cap, DICT, N_DICT);
        opts.len = 0;
        dbuf_put(&opts, buf, len);
        free(buf);
    }
    dbuf_champ(in, ppd.p, ppd.len);
    dbuf_champ(in, title.p, title.len);
    dbuf_champ(in, opts.p, opts.len);
    free(ppd.p);
    free(title.p);
    free(opts.p);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"job", oracle, cas};
    return diff_main(argc, argv, &m);
}
