#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "hp_ppd.h"
#include "ppdmin.h"
#include "test.h"

static m12w_err parse(const char *s, m12w_ppd *p)
{
    return m12w_ppd_parse(s, strlen(s), p);
}

static void hp_cases(void)
{
    m12w_ppd p;
    CHECK_EQ(parse(HP, &p), M12W_OK);
    CHECK_EQ(p.npjl, 2);
    CHECK(strcmp(p.pjl[0].name, "pjlDensity") == 0);
    CHECK(strcmp(p.pjl[0].tmpl, "@PJL SET DENSITY = %s%n") == 0);
    CHECK(strcmp(p.pjl[0].deflt, "3") == 0);
    CHECK_EQ(p.pjl[0].nchoices, 5);
    CHECK(strcmp(p.pjl[1].name, "pjlJamRecovery") == 0);
    CHECK(strcmp(p.pjl[1].deflt, "False") == 0);
    CHECK_EQ(p.pjl[1].nchoices, 2);
    CHECK(strcmp(p.pjl[1].tmpl, "@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n") == 0);

    CHECK(strcmp(m12w_ppd_find_choice(&p.pjl[1], "true"), "True") == 0); /* orthographe du PPD rendue */
    CHECK(m12w_ppd_find_choice(&p.pjl[0], "6") == NULL);
    CHECK(m12w_ppd_find_choice(&p.pjl[0], "") == NULL);
    CHECK(m12w_ppd_find_choice(&p.pjl[0], NULL) == NULL);
    CHECK(m12w_ppd_find_choice(NULL, "1") == NULL);
}

static void real_ppd_if_present(void)
{
    /* Le PPD réel de la file HP, quand cette machine l'a : même résultat que le sous-ensemble. */
    m12w_ppd p;
    const m12w_err e = m12w_ppd_load("/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd", &p);
    if (e == M12W_E_IO)
        return; /* machine sans la file HP (Linux, intégration continue) : rien à vérifier ici */
    CHECK_EQ(e, M12W_OK);
    CHECK_EQ(p.npjl, 2);
    CHECK(strcmp(p.pjl[0].name, "pjlDensity") == 0 && strcmp(p.pjl[0].deflt, "3") == 0 && p.pjl[0].nchoices == 5);
    CHECK(strcmp(p.pjl[1].name, "pjlJamRecovery") == 0 && strcmp(p.pjl[1].deflt, "False") == 0 && p.pjl[1].nchoices == 2);
}

static void format_cases(void)
{
    m12w_ppd p;
    /* fins de ligne CRLF et CR seul */
    char *crlf = strdup(HP);
    CHECK(crlf != NULL);
    if (crlf != NULL) {
        char *out = malloc(strlen(HP) * 2 + 1);
        CHECK(out != NULL);
        if (out != NULL) {
            size_t n = 0;
            for (const char *s = HP; *s; s++) {
                if (*s == '\n')
                    out[n++] = '\r';
                out[n++] = *s;
            }
            out[n] = '\0';
            CHECK_EQ(parse(out, &p), M12W_OK);
            CHECK_EQ(p.npjl, 2);
            size_t m = 0;
            for (size_t i = 0; i < n; i++)
                if (out[i] != '\n')
                    out[m++] = out[i]; /* il ne reste que des CR : fins de ligne de l'ancien Mac OS */
            out[m] = '\0';
            CHECK_EQ(parse(out, &p), M12W_OK);
            CHECK_EQ(p.npjl, 2);
            CHECK_EQ(p.pjl[0].nchoices, 5);
            free(out);
        }
        free(crlf);
    }
    /* aucun gabarit PJL : valide, rien à écrire */
    CHECK_EQ(parse("*PPD-Adobe: \"4.3\"\n*DefaultPageSize: A4\n", &p), M12W_OK);
    CHECK_EQ(p.npjl, 0);
    CHECK_EQ(parse("", &p), M12W_OK);
    /* option déclarée après son gabarit ou avant : l'ordre du fichier ne change pas le résultat */
    CHECK_EQ(parse("*DefaultpjlDensity: 2\n*pjlDensity 1/1: \"\"\n*pjlDensity 2/2: \"\"\n"
                   "*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n", &p), M12W_OK);
    CHECK(strcmp(p.pjl[0].deflt, "2") == 0 && p.pjl[0].nchoices == 2);
    /* une option au nom plus long qui commence pareil n'est pas confondue */
    CHECK_EQ(parse("*cupsPJL pjl: \"x%s\"\n*Defaultpjl: a\n*pjl a/a: \"\"\n*pjlDensity 9/9: \"\"\n", &p), M12W_OK);
    CHECK_EQ(p.pjl[0].nchoices, 1);
    /* ligne démesurée ignorée sans déborder */
    char *big = malloc(100000);
    CHECK(big != NULL);
    if (big != NULL) {
        memset(big, 'x', 99999);
        big[99999] = '\0';
        char *both = malloc(100000 + sizeof HP);
        CHECK(both != NULL);
        if (both != NULL) {
            snprintf(both, 100000 + sizeof HP, "*Junk: %s\n%s", big, HP);
            CHECK_EQ(parse(both, &p), M12W_OK);
            CHECK_EQ(p.npjl, 2);
            free(both);
        }
        free(big);
    }
}

static void refusal_cases(void)
{
    m12w_ppd p;
    /* sans défaut, défaut hors choix, sans choix */
    CHECK_EQ(parse("*cupsPJL a: \"%s\"\n*a 1/1: \"\"\n", &p), M12W_E_PPD);
    CHECK_EQ(parse("*cupsPJL a: \"%s\"\n*Defaulta: 9\n*a 1/1: \"\"\n", &p), M12W_E_PPD);
    CHECK_EQ(parse("*cupsPJL a: \"%s\"\n*Defaulta: 1\n", &p), M12W_E_PPD);
    /* doublon, nom ou choix hors du jeu sûr, gabarit sans guillemets */
    CHECK_EQ(parse("*cupsPJL a: \"x\"\n*cupsPJL a: \"y\"\n", &p), M12W_E_PPD);
    CHECK_EQ(parse("*cupsPJL a\"b: \"x\"\n", &p), M12W_E_PPD);
    CHECK_EQ(parse("*cupsPJL a: x\n", &p), M12W_E_PPD);
    CHECK_EQ(parse("*cupsPJL a: \"%s\"\n*Defaulta: 1\n*a 1%x/1: \"\"\n", &p), M12W_E_PPD);
    CHECK_EQ(parse("*cupsPJL : \"x\"\n", &p), M12W_E_PPD);
    /* plafonds : gabarit trop long, trop d'options, trop de choix, fichier trop gros */
    char t[400];
    memset(t, 'a', sizeof t);
    t[sizeof t - 1] = '\0';
    char line[600];
    snprintf(line, sizeof line, "*cupsPJL a: \"%s\"\n", t);
    CHECK_EQ(parse(line, &p), M12W_E_RANGE);
    char many[2048] = "";
    for (int i = 0; i < 9; i++) {
        char one[64];
        snprintf(one, sizeof one, "*cupsPJL o%d: \"x\"\n", i);
        strcat(many, one);
    }
    CHECK_EQ(parse(many, &p), M12W_E_RANGE);
    char choices[2048] = "*cupsPJL a: \"%s\"\n*Defaulta: c0\n";
    for (int i = 0; i < 17; i++) {
        char one[64];
        snprintf(one, sizeof one, "*a c%d/c: \"\"\n", i);
        strcat(choices, one);
    }
    CHECK_EQ(parse(choices, &p), M12W_E_RANGE);
    CHECK_EQ(m12w_ppd_parse(HP, (size_t)M12W_PPD_MAX_BYTES + 1u, &p), M12W_E_RANGE);
    /* appels invalides */
    CHECK_EQ(m12w_ppd_parse(HP, strlen(HP), NULL), M12W_E_ARG);
    CHECK_EQ(m12w_ppd_load(NULL, &p), M12W_E_ARG);
    CHECK_EQ(m12w_ppd_load("/nonexistent/x.ppd", &p), M12W_E_IO);
}

int main(void)
{
    hp_cases();
    real_ppd_if_present();
    format_cases();
    refusal_cases();
    T_DONE();
}
