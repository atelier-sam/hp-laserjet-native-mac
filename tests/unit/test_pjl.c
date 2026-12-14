#include <string.h>

#include "pjl.h"
#include "test.h"

static int expand_is(const char *tmpl, const char *choice, const char *want)
{
    m12w_buf b;
    m12w_buf_init(&b, 1024);
    const m12w_err e = m12w_pjl_expand(tmpl, choice, &b);
    const int ok = e == M12W_OK && b.len == strlen(want) && (b.len == 0 || memcmp(b.data, want, b.len) == 0);
    m12w_buf_free(&b);
    return ok;
}

static m12w_err expand_err(const char *tmpl, const char *choice)
{
    m12w_buf b;
    m12w_buf_init(&b, 1024);
    const m12w_err e = m12w_pjl_expand(tmpl, choice, &b);
    m12w_buf_free(&b);
    return e;
}

static void title_cases(void)
{
    char out[M12W_TITLE_MAX + 1];

    m12w_pjl_sanitize_title("essai", out);
    CHECK(strcmp(out, "essai") == 0);
    m12w_pjl_sanitize_title(NULL, out);
    CHECK(strcmp(out, "") == 0);
    m12w_pjl_sanitize_title("", out);
    CHECK(strcmp(out, "") == 0);

    /* injection : retour à la ligne, ESC (UEL), tabulation, DEL, NUL ne passent pas */
    m12w_pjl_sanitize_title("a\r\n@PJL SET DENSITY = 5\r\n", out);
    CHECK(strchr(out, '\r') == NULL && strchr(out, '\n') == NULL);
    CHECK(strcmp(out, "a  @PJL SET DENSITY = 5  ") == 0);
    m12w_pjl_sanitize_title("x\033%-12345X@PJL EOJ\ty\x7f", out);
    CHECK(strchr(out, '\033') == NULL && strchr(out, '\t') == NULL && strchr(out, 0x7f) == NULL);

    /* UTF-8 intact quand il tient */
    m12w_pjl_sanitize_title("caf\xC3\xA9 \xE2\x82\xAC", out);
    CHECK(strcmp(out, "caf\xC3\xA9 \xE2\x82\xAC") == 0);

    /* plafond de 255 octets */
    char long_in[600];
    memset(long_in, 'a', sizeof long_in - 1);
    long_in[sizeof long_in - 1] = '\0';
    m12w_pjl_sanitize_title(long_in, out);
    CHECK_EQ(strlen(out), M12W_TITLE_MAX);

    /* coupe au milieu d'un caractère : le caractère incomplet disparaît en entier */
    char in[300];
    memset(in, 'a', 254);
    memcpy(in + 254, "\xC3\xA9zz", 5); /* é à cheval sur le plafond */
    m12w_pjl_sanitize_title(in, out);
    CHECK_EQ(strlen(out), 254);
    memset(in, 'a', 255);
    memcpy(in + 255, "\xC3\xA9", 3); /* le caractère commence juste après le plafond : rien à retirer */
    m12w_pjl_sanitize_title(in, out);
    CHECK_EQ(strlen(out), 255);
    memset(in, 'a', 253);
    memcpy(in + 253, "\xF0\x9F\x98\x80zz", 7); /* émoji sur 4 octets, coupé après 2 octets */
    m12w_pjl_sanitize_title(in, out);
    CHECK_EQ(strlen(out), 253);
}

static m12w_err check(const char *s)
{
    return m12w_pjl_check_settings(s, strlen(s));
}

/* Un gabarit n'a droit qu'à des lignes « @PJL SET NOM = VALEUR » : le reste du PJL ouvrirait un second travail, ou changerait
 * l'imprimante pour de bon. */
static void settings_check(void)
{
    CHECK_EQ(check(""), M12W_OK);
    CHECK_EQ(m12w_pjl_check_settings(NULL, 0), M12W_OK);
    CHECK_EQ(m12w_pjl_check_settings(NULL, 3), M12W_E_ARG);
    CHECK_EQ(check("@PJL SET DENSITY = 3\r\n"), M12W_OK);
    CHECK_EQ(check("@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = AUTO\r\n"), M12W_OK);
    CHECK_EQ(check("@PJL SET A1_B = x_9\r\n"), M12W_OK);

    /* ce qui n'est pas SET, ou qui y ressemble sans y être */
    const char *bad[] = {
        "@PJL EOJ\r\n",
        "@PJL EOJ\r\n@PJL JOB NAME=INJECTED\r\n",
        "@PJL SET DENSITY = 3\r\n@PJL EOJ\r\n",
        "@PJL DEFAULT DENSITY = 5\r\n",
        "@PJL ENTER LANGUAGE=ZJS\r\n",
        "@PJL FSDELETE NAME=\"0:/x\"\r\n",
        "@PJL INFO STATUS\r\n",
        "@pjl SET DENSITY = 3\r\n",         /* la casse compte */
        "@PJL  SET DENSITY = 3\r\n",        /* deux espaces */
        "@PJL SET density = 3\r\n",         /* nom en minuscules */
        "@PJL SET = 3\r\n",                 /* nom vide */
        "@PJL SET  = 3\r\n",                /* nom vide, deux espaces */
        "@PJL SET DENSITY =3\r\n",          /* gabarit exact : " = " */
        "@PJL SET DENSITY:=33\r\n",         /* quatre caractères après le nom, mais pas " = " */
        "@PJL SET DENSITY  = 3\r\n",        /* deux espaces avant le signe */
        "@PJL SET DENSITY = 33\n",           /* LF seul, valeur plus longue qu'un caractère */
        "@PJL SET DENSITY = \r\n",          /* valeur vide */
        "@PJL SET DENSITY = 3 4\r\n",       /* espace dans la valeur */
        "@PJL SET DENSITY = 3;\r\n",
        "@PJL SET DENSITY = 3\r",            /* CR sans LF */
        "@PJL SET DENSITY = 3\n",            /* LF sans CR */
        "@PJL SET DENSITY = 3",               /* pas de fin de ligne */
        "@PJL SET DENSITY = 3\r\n@PJL SET",  /* seconde ligne tronquée */
        "\r\n",                             /* ligne vide */
        "@PJL SET DENSITY = 3\r\n\r\n",
        "x@PJL SET DENSITY = 3\r\n",
        "@PJL SET DENSITY = 3\r\n\033%-12345X",
    };
    for (size_t i = 0; i < sizeof bad / sizeof bad[0]; i++) {
        if (check(bad[i]) != M12W_E_PPD)
            fprintf(stderr, "refus attendu pour le cas %zu : « %s »\n", i, bad[i]);
        CHECK_EQ(check(bad[i]), M12W_E_PPD);
    }
    /* un octet NUL au milieu ne cache rien derrière lui : la longueur fait foi, pas la fin de chaîne */
    static const char nul[] = "@PJL SET DENSITY = 3\r\n\0@PJL EOJ\r\n";
    CHECK_EQ(m12w_pjl_check_settings(nul, sizeof nul - 1), M12W_E_PPD);
}

static void expand_cases(void)
{
    CHECK(expand_is("@PJL SET DENSITY = %s%n", "3", "@PJL SET DENSITY = 3\r\n"));
    CHECK(expand_is("@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n", "False", "@PJL SET JAMRECOVERY = OFF\r\n"));
    CHECK(expand_is("@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n", "True", "@PJL SET JAMRECOVERY = AUTO\r\n"));
    CHECK(expand_is("%?False:OFF;%?True:AUTO;", "true", "AUTO")); /* insensible à la casse */
    CHECK(expand_is("%?False:OFF;", "Other", ""));                  /* aucun cas ne correspond : rien */
    CHECK(expand_is("%?Tr:X;", "True", ""));                        /* le nom doit être égal, pas un préfixe */
    CHECK(expand_is("", "x", ""));
    CHECK(expand_is("sans specificateur", "x", "sans specificateur"));

    /* refus : spécificateur inconnu, % final, gabarit conditionnel mal formé, contrôle, % dans un texte */
    CHECK_EQ(expand_err("%x", "1"), M12W_E_PPD);
    CHECK_EQ(expand_err("abc%", "1"), M12W_E_PPD);
    CHECK_EQ(expand_err("%%", "1"), M12W_E_PPD);
    CHECK_EQ(expand_err("%?Nom", "1"), M12W_E_PPD);
    CHECK_EQ(expand_err("%?Nom:texte", "1"), M12W_E_PPD);
    CHECK_EQ(expand_err("a\rb", "1"), M12W_E_PPD);
    CHECK_EQ(expand_err("a\033b", "1"), M12W_E_PPD);
    CHECK_EQ(expand_err("%?A:x%sy;", "A"), M12W_E_PPD);
    CHECK_EQ(expand_err("%?A:x\ny;", "A"), M12W_E_PPD);
    CHECK_EQ(expand_err(NULL, "1"), M12W_E_ARG);

    /* un gabarit refusé n'a rien laissé passer avant le refus d'après la suite : l'appelant jette le tampon, mais le
     * tampon plafonné doit aussi refuser de grossir */
    m12w_buf small;
    m12w_buf_init(&small, 4);
    CHECK_EQ(m12w_pjl_expand("0123456789", "x", &small), M12W_E_NOMEM);
    m12w_buf_free(&small);
}

static void envelope_cases(void)
{
    m12w_buf b;
    m12w_buf_init(&b, 4096);
    const char settings[] = "@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = OFF\r\n";
    CHECK_EQ(m12w_pjl_preamble(&b, "essai", settings, strlen(settings)), M12W_OK);
    static const char want[] = "\033%-12345X@PJL USTATUS JOB=ON\r\n@PJL USTATUS PAGE=ON\r\n@PJL USTATUS DEVICE=ON\r\n"
                               "@PJL INFO STATUS\r\n@PJL JOB NAME=essai\r\n@PJL SET DENSITY = 3\r\n"
                               "@PJL SET JAMRECOVERY = OFF\r\n@PJL ENTER LANGUAGE=ZJS\r\n";
    CHECK_EQ(b.len, sizeof want - 1);
    CHECK(b.len == sizeof want - 1 && memcmp(b.data, want, b.len) == 0);
    m12w_buf_free(&b);

    m12w_buf_init(&b, 4096);
    CHECK_EQ(m12w_pjl_epilogue(&b), M12W_OK);
    static const char tail[] = "\033%-12345X@PJL EOJ\r\n\033%-12345X";
    CHECK_EQ(b.len, sizeof tail - 1);
    CHECK(b.len == sizeof tail - 1 && memcmp(b.data, tail, b.len) == 0);
    m12w_buf_free(&b);

    /* sans réglage */
    m12w_buf_init(&b, 4096);
    CHECK_EQ(m12w_pjl_preamble(&b, "", "", 0), M12W_OK);
    CHECK(strstr((const char *)b.data, "JOB NAME=\r\n@PJL ENTER LANGUAGE=ZJS\r\n") != NULL);
    m12w_buf_free(&b);
}

int main(void)
{
    title_cases();
    expand_cases();
    settings_check();
    envelope_cases();
    T_DONE();
}
