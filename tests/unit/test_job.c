#include <stdio.h>
#include <string.h>

#include "hp_ppd.h"
#include "job.h"
#include "test.h"

static m12w_ppd g_ppd;

/* Ce que le travail écrit en réglages PJL pour ces options, ou NULL si le travail est refusé. */
static int job_for(const char *title, const char *opts, m12w_job *j)
{
    return m12w_job_make(title, opts, &g_ppd, j) == M12W_OK;
}

static int pjl_is(const m12w_job *j, const char *want)
{
    return j->pjl.len == strlen(want) && memcmp(j->pjl.data, want, j->pjl.len) == 0;
}

#define DEFAULTS "@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = OFF\r\n"

static void defaults(void)
{
    m12w_job j;
    CHECK(job_for("titre", "", &j));
    CHECK(pjl_is(&j, DEFAULTS));
    CHECK(strcmp(j.title, "titre") == 0);
    CHECK_EQ(j.econo, 0);
    CHECK_EQ(j.manual_duplex, 0);
    m12w_job_free(&j);

    /* options absentes ou vides : mêmes valeurs par défaut du PPD */
    CHECK(job_for("t", NULL, &j));
    CHECK(pjl_is(&j, DEFAULTS));
    m12w_job_free(&j);
    CHECK(job_for(NULL, "", &j));
    CHECK(strcmp(j.title, "") == 0);
    m12w_job_free(&j);
}

static void pjl_options(void)
{
    m12w_job j;
    CHECK(job_for("t", "pjlDensity=5", &j));
    CHECK(pjl_is(&j, "@PJL SET DENSITY = 5\r\n@PJL SET JAMRECOVERY = OFF\r\n"));
    m12w_job_free(&j);
    CHECK(job_for("t", "pjlJamRecovery=True pjlDensity=1", &j));
    CHECK(pjl_is(&j, "@PJL SET DENSITY = 1\r\n@PJL SET JAMRECOVERY = AUTO\r\n"));
    m12w_job_free(&j);
    /* nom d'option sans casse ? cupsGetOption est sensible à la casse sur la clé, pas sur le choix */
    CHECK(job_for("t", "pjlJamRecovery=true", &j));
    CHECK(pjl_is(&j, "@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = AUTO\r\n"));
    m12w_job_free(&j);
    /* valeur inconnue du PPD : avertissement, défaut du PPD, le travail passe quand même */
    CHECK(job_for("t", "pjlDensity=9", &j));
    CHECK(pjl_is(&j, DEFAULTS));
    m12w_job_free(&j);
    CHECK(job_for("t", "pjlDensity=", &j));
    CHECK(pjl_is(&j, DEFAULTS));
    m12w_job_free(&j);
    /* « no<option> » : cupsParseOptions rend l'option avec la valeur « false » */
    CHECK(job_for("t", "nopjlJamRecovery", &j));
    CHECK(pjl_is(&j, DEFAULTS));
    m12w_job_free(&j);
    /* citations */
    CHECK(job_for("t", "pjlDensity='4' foo='a b c'", &j));
    CHECK(pjl_is(&j, "@PJL SET DENSITY = 4\r\n@PJL SET JAMRECOVERY = OFF\r\n"));
    m12w_job_free(&j);
    /* injection par la VALEUR : seul un choix du PPD est écrit, jamais le texte reçu */
    CHECK(job_for("t", "pjlDensity=3\\ \\@PJL\\ JOB\\ NAME=pirate", &j));
    CHECK(pjl_is(&j, DEFAULTS));
    m12w_job_free(&j);
}

static void econo(void)
{
    const char *on[] = {"EconoMode", "EconoMode=true", "EconoMode=True", "EconoMode=1", "EconoMode=on", "EconoMode=oui",
                        "EconoMode=", "EconoMode=FALSEE",
                        "econoMode=true" /* cupsGetOption ignore la casse du NOM d'option */};
    const char *off[] = {"EconoMode=false", "EconoMode=False", "EconoMode=FALSE", "noEconoMode", ""};
    m12w_job j;
    for (size_t i = 0; i < sizeof on / sizeof on[0]; i++) {
        CHECK(job_for("t", on[i], &j));
        if (j.econo != 1)
            fprintf(stderr, "econo attendu pour « %s »\n", on[i]);
        CHECK_EQ(j.econo, 1);
        m12w_job_free(&j);
    }
    for (size_t i = 0; i < sizeof off / sizeof off[0]; i++) {
        CHECK(job_for("t", off[i], &j));
        if (j.econo != 0)
            fprintf(stderr, "pas d'econo attendu pour « %s »\n", off[i]);
        CHECK_EQ(j.econo, 0);
        m12w_job_free(&j);
    }
}

static void sides(void)
{
    m12w_job j;
    CHECK(job_for("t", "sides=two-sided-long-edge", &j));
    CHECK_EQ(j.manual_duplex, 1);
    m12w_job_free(&j);
    CHECK(job_for("t", "sides=two-sided-short-edge", &j));
    CHECK_EQ(j.manual_duplex, 1);
    m12w_job_free(&j);
    CHECK(job_for("t", "sides=TWO-SIDED-LONG-EDGE", &j));
    CHECK_EQ(j.manual_duplex, 1);
    m12w_job_free(&j);
    CHECK(job_for("t", "sides=one-sided", &j));
    CHECK_EQ(j.manual_duplex, 0);
    m12w_job_free(&j);
    /* Duplex= du PPD n'a aucun effet sur le flux (docs §6) : ce n'est pas un recto-verso manuel */
    CHECK(job_for("t", "Duplex=DuplexNoTumble", &j));
    CHECK_EQ(j.manual_duplex, 0);
    m12w_job_free(&j);
}

static void title(void)
{
    m12w_job j;
    CHECK(job_for("a\r\n@PJL SET DENSITY = 5\r\n", "", &j));
    CHECK(strchr(j.title, '\r') == NULL && strchr(j.title, '\n') == NULL);
    m12w_job_free(&j);
}

/* Un gabarit à spécificateurs TOUS connus peut quand même écrire du PJL qui n'est pas un réglage de ce travail : le travail
 * est refusé en entier (revue Codex, 23/10 : « @PJL EOJ%n@PJL JOB NAME=INJECTED%n » passait). */
static void refused_non_setting_template(void)
{
    const char *tmpls[] = {
        "@PJL EOJ%n@PJL JOB NAME=INJECTED%n",
        "@PJL SET A = %s%n@PJL EOJ%n",
        "@PJL DEFAULT A = %s%n",
        "@PJL SET A = %s",                    /* sans fin de ligne : se collerait au ENTER LANGUAGE du préambule */
        "@PJL SET A = %s%n%n",
        "%n",
    };
    for (size_t i = 0; i < sizeof tmpls / sizeof tmpls[0]; i++) {
        char ppd[256];
        (void)snprintf(ppd, sizeof ppd, "*cupsPJL a: \"%s\"\n*Defaulta: 1\n*a 1/1: \"\"\n", tmpls[i]);
        m12w_ppd bad;
        CHECK_EQ(m12w_ppd_parse(ppd, strlen(ppd), &bad), M12W_OK);
        m12w_job j;
        const m12w_err e = m12w_job_make("t", "", &bad, &j);
        if (e != M12W_E_PPD)
            fprintf(stderr, "travail refusé attendu pour le gabarit « %s »\n", tmpls[i]);
        CHECK_EQ(e, M12W_E_PPD);
        CHECK(j.pjl.data == NULL && j.pjl.len == 0);
    }
}

static void refused_template(void)
{
    /* un gabarit à spécificateur inconnu fait refuser le travail ENTIER, et ne laisse rien à libérer */
    m12w_ppd bad;
    const char ppd[] = "*cupsPJL a: \"@PJL SET A = %z\"\n*Defaulta: 1\n*a 1/1: \"\"\n";
    CHECK_EQ(m12w_ppd_parse(ppd, strlen(ppd), &bad), M12W_OK);
    m12w_job j;
    CHECK_EQ(m12w_job_make("t", "", &bad, &j), M12W_E_PPD);
    CHECK(j.pjl.data == NULL && j.pjl.len == 0);

    /* les réglages développés dépassent le plafond (127 x « %s » avec un choix de 47 caractères = 6 Kio) : refus net */
    char choice[48];
    memset(choice, 'c', 47);
    choice[47] = '\0';
    char tmpl[300] = "";
    for (int i = 0; i < 127; i++)
        strcat(tmpl, "%s");
    char big[800];
    snprintf(big, sizeof big, "*cupsPJL a: \"%s\"\n*Defaulta: %s\n*a %s/x: \"\"\n", tmpl, choice, choice);
    m12w_ppd many;
    CHECK_EQ(m12w_ppd_parse(big, strlen(big), &many), M12W_OK);
    CHECK_EQ(m12w_job_make("t", "", &many, &j), M12W_E_NOMEM);
    CHECK(j.pjl.data == NULL && j.pjl.len == 0);

    CHECK_EQ(m12w_job_make("t", "", NULL, &j), M12W_E_ARG);
    CHECK_EQ(m12w_job_make("t", "", &g_ppd, NULL), M12W_E_ARG);
}

int main(void)
{
    CHECK_EQ(m12w_ppd_parse(HP, strlen(HP), &g_ppd), M12W_OK);
    defaults();
    pjl_options();
    econo();
    sides();
    title();
    refused_non_setting_template();
    refused_template();
    T_DONE();
}
