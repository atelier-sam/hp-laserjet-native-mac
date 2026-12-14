/* Table des états (src/states.c) et choix de la langue : les faits de la table HP, les règles de famille, le fourre-tout, les
 * bornes des plages, les textes (présents, sans contrôle, sans bouton non vérifié), la matrice de langue. Aucun accès à
 * l'environnement : tout est passé en argument, comme le contrat de states.h l'exige. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "errors.h"
#include "states.h"
#include "test.h"

#define UNK M12W_USTATUS_ONLINE_UNKNOWN
#define ON_T M12W_USTATUS_ONLINE_TRUE
#define ON_F M12W_USTATUS_ONLINE_FALSE
#define INFO M12W_STATE_INFO
#define REC M12W_STATE_RECOVERABLE
#define FATAL M12W_STATE_FATAL

static int same_reason(const char *a, const char *b)
{
    if (a == NULL || b == NULL)
        return a == b;
    return strcmp(a, b) == 0;
}

/* Un état attendu : raison (NULL = prêt ou ignoré), classe, connu ou non. */
static void expect_state(unsigned code, m12w_ustatus_online on, const char *reason, m12w_state_class cls, int known, int line)
{
    for (int l = 0; l < 2; l++) {
        const m12w_state s = m12w_state_lookup(code, on, l == 0 ? M12W_LANG_EN : M12W_LANG_FR);
        t_run++;
        if (!same_reason(s.reason, reason) || s.cls != cls || s.known != known || s.code != code) {
            t_fail++;
            fprintf(stderr, "%s:%d: ECHEC: code %u online=%d : reason=%s cls=%d known=%d (attendu %s %d %d)\n", __FILE__, line, code,
                    (int)on, s.reason != NULL ? s.reason : "NULL", (int)s.cls, s.known, reason != NULL ? reason : "NULL", (int)cls,
                    known);
        }
    }
}
#define EXPECT_STATE(code, on, reason, cls, known) expect_state((code), (on), (reason), (cls), (known), __LINE__)

/* Les faits repris de la table HP : dans la table, ONLINE n'y change rien. */
static void table_facts(void)
{
    static const m12w_ustatus_online ONS[] = {UNK, ON_T, ON_F};
    for (size_t i = 0; i < 3; i++) {
        const m12w_ustatus_online on = ONS[i];
        /* prêt : aucune raison */
        EXPECT_STATE(10001, on, NULL, INFO, 1);
        EXPECT_STATE(10003, on, NULL, INFO, 1);
        EXPECT_STATE(10023, on, NULL, INFO, 1);
        EXPECT_STATE(40021, on, "cover-open", REC, 1);
        EXPECT_STATE(40120, on, "media-needed", REC, 1); /* recto-verso manuel */
        EXPECT_STATE(40121, on, "media-needed", REC, 1);
        EXPECT_STATE(40131, on, "media-needed", REC, 1);
        EXPECT_STATE(40600, on, "toner-empty", REC, 1);
        for (unsigned c = 41100; c <= 41199; c++)
            EXPECT_STATE(c, on, "media-needed", REC, 1);
        for (unsigned c = 41002; c <= 41004; c++)
            EXPECT_STATE(c, on, "media-empty", REC, 1);
        for (unsigned c = 42000; c <= 42004; c++) /* 42000/2/4 entrée, 42001/3 sortie : même raison */
            EXPECT_STATE(c, on, "media-jam", REC, 1);
        EXPECT_STATE(42005, on, "cover-open", REC, 1);
        EXPECT_STATE(50003, on, "connecting-to-device", FATAL, 1);
        EXPECT_STATE(50005, on, "connecting-to-device", FATAL, 1);
        EXPECT_STATE(50007, on, "connecting-to-device", FATAL, 1);
        for (unsigned c = 40050; c <= 40072; c++) /* four et moteur de la TRM */
            EXPECT_STATE(c, on, "other", FATAL, 1);
    }
}

/* Plages sans recouvrement : le premier code de part et d'autre de chaque borne. */
static void range_bounds(void)
{
    /* 41100 à 41199 : alimentation manuelle ; autour, la règle de famille 41xxx (connue = 0) */
    EXPECT_STATE(41099, ON_F, "media-needed", REC, 0);
    EXPECT_STATE(41100, ON_F, "media-needed", REC, 1);
    EXPECT_STATE(41199, ON_F, "media-needed", REC, 1);
    EXPECT_STATE(41200, ON_F, "media-needed", REC, 0);
    /* 41002 à 41004 : plus de papier ; 41001 et 41005 retombent sur la famille 41xxx */
    EXPECT_STATE(41001, ON_F, "media-needed", REC, 0);
    EXPECT_STATE(41002, ON_F, "media-empty", REC, 1);
    EXPECT_STATE(41003, ON_F, "media-empty", REC, 1);
    EXPECT_STATE(41004, ON_F, "media-empty", REC, 1);
    EXPECT_STATE(41005, ON_F, "media-needed", REC, 0);
    EXPECT_STATE(41000, ON_F, "media-needed", REC, 0);
    EXPECT_STATE(41999, ON_F, "media-needed", REC, 0);
    /* 40050 à 40072 : four / moteur, définitifs ; 40049 et 40073 sont des 40xxx inconnus, définitifs aussi */
    EXPECT_STATE(40049, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40050, ON_F, "other", FATAL, 1);
    EXPECT_STATE(40072, ON_F, "other", FATAL, 1);
    EXPECT_STATE(40073, ON_F, "other", FATAL, 0);
    /* codes isolés : leurs voisins ne sont pas dans la table */
    EXPECT_STATE(40020, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40022, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40119, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40122, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40130, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40132, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40599, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40601, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40000, ON_F, "other", FATAL, 0);
    EXPECT_STATE(40999, ON_F, "other", FATAL, 0);
    EXPECT_STATE(39999, ON_F, "other", REC, 0); /* hors famille : le fourre-tout */
    EXPECT_STATE(50002, ON_F, "other", FATAL, 0);
    EXPECT_STATE(50004, ON_F, "other", FATAL, 0);
    EXPECT_STATE(50006, ON_F, "other", FATAL, 0);
    EXPECT_STATE(50008, ON_F, "other", FATAL, 0);
    EXPECT_STATE(50000, ON_F, "other", FATAL, 0);
    EXPECT_STATE(50999, ON_F, "other", FATAL, 0);
    EXPECT_STATE(51000, ON_F, "other", REC, 0);
    EXPECT_STATE(49999, ON_F, "other", REC, 0);
    /* 42xxx : pas de règle de famille (seuls 42000-42005 sont dans la table) ; 42006 retombe sur le fourre-tout (voir fallback) */
}

static void fallback(void)
{
    /* le repos de la M12w : 10209, ONLINE=TRUE — pas mappé « prêt » (non prouvé), il tombe dans le fourre-tout ignoré */
    EXPECT_STATE(10209, ON_T, NULL, INFO, 0);
    {
        const m12w_state s = m12w_state_lookup(10209, ON_T, M12W_LANG_FR);
        CHECK(s.text == NULL); /* rien à écrire : l'appelant n'écrit qu'un DEBUG: */
    }
    /* code inconnu : ONLINE=FALSE -> « hors ligne » récupérable ; ONLINE=TRUE -> ignoré ; ONLINE inconnu -> rien de fabriqué */
    EXPECT_STATE(10209, ON_F, "other", REC, 0);
    EXPECT_STATE(10209, UNK, NULL, INFO, 0);
    EXPECT_STATE(30016, ON_F, "other", REC, 0);
    EXPECT_STATE(30016, ON_T, NULL, INFO, 0);
    EXPECT_STATE(35000, ON_F, "other", REC, 0);
    EXPECT_STATE(0, ON_F, "other", REC, 0);
    EXPECT_STATE(0, ON_T, NULL, INFO, 0);
    EXPECT_STATE(99999, ON_F, "other", REC, 0);
    EXPECT_STATE(42006, ON_F, "other", REC, 0);
    EXPECT_STATE(10000, ON_F, "other", REC, 0);
    EXPECT_STATE(10002, ON_F, "other", REC, 0);
    EXPECT_STATE(10004, ON_F, "other", REC, 0);
    EXPECT_STATE(10022, ON_F, "other", REC, 0);
    EXPECT_STATE(10024, ON_F, "other", REC, 0);

    /* imprimante en ligne : AUCUNE règle de famille ne s'applique, un code inconnu n'abat pas le travail */
    EXPECT_STATE(40022, ON_T, NULL, INFO, 0);
    EXPECT_STATE(50004, ON_T, NULL, INFO, 0);
    EXPECT_STATE(41200, ON_T, NULL, INFO, 0);
    EXPECT_STATE(41001, ON_T, NULL, INFO, 0);
    /* … ONLINE inconnu : les familles s'appliquent (rien ne dit qu'elle va bien), pas le « hors ligne » générique */
    EXPECT_STATE(41200, UNK, "media-needed", REC, 0);
    EXPECT_STATE(40022, UNK, "other", FATAL, 0);
    EXPECT_STATE(50004, UNK, "other", FATAL, 0);
    EXPECT_STATE(42006, UNK, NULL, INFO, 0);

    /* texte du fourre-tout : constant, sans le code (l'appelant l'ajoute), et le code est rendu */
    const m12w_state s = m12w_state_lookup(12345, ON_F, M12W_LANG_FR);
    CHECK(s.text != NULL && strstr(s.text, "hors ligne") != NULL);
    CHECK(strchr(s.text, '(') == NULL && strstr(s.text, "12345") == NULL);
    CHECK_EQ(s.code, 12345u);
    const m12w_state e = m12w_state_lookup(12345, ON_F, M12W_LANG_EN);
    CHECK(e.text != NULL && strstr(e.text, "offline") != NULL);
}

/* Rejoue la table par une écriture indépendante (listes explicites, autre forme que le tableau de states.c) sur TOUS les codes
 * de 0 à 99999 et quelques-uns au-delà, pour les trois valeurs de ONLINE. */
static void oracle(unsigned c, m12w_ustatus_online on, const char **reason, m12w_state_class *cls, int *known)
{
    *known = 1;
    if (c == 10001 || c == 10003 || c == 10023) {
        *reason = NULL;
        *cls = INFO;
    } else if (c == 40021 || c == 42005) {
        *reason = "cover-open";
        *cls = REC;
    } else if (c >= 40050 && c <= 40072) {
        *reason = "other";
        *cls = FATAL;
    } else if (c == 40120 || c == 40121 || c == 40131) {
        *reason = "media-needed";
        *cls = REC;
    } else if (c == 40600) {
        *reason = "toner-empty";
        *cls = REC;
    } else if (c >= 41002 && c <= 41004) {
        *reason = "media-empty";
        *cls = REC;
    } else if (c >= 41100 && c <= 41199) {
        *reason = "media-needed";
        *cls = REC;
    } else if (c >= 42000 && c <= 42004) {
        *reason = "media-jam";
        *cls = REC;
    } else if (c == 50003 || c == 50005 || c == 50007) {
        *reason = "connecting-to-device";
        *cls = FATAL;
    } else {
        *known = 0;
        if (on == ON_T) {
            *reason = NULL;
            *cls = INFO;
        } else if (c / 1000u == 41u) {
            *reason = "media-needed";
            *cls = REC;
        } else if (c / 1000u == 40u || c / 1000u == 50u) {
            *reason = "other";
            *cls = FATAL;
        } else if (on == ON_F) {
            *reason = "other";
            *cls = REC;
        } else {
            *reason = NULL;
            *cls = INFO;
        }
    }
}

static int text_clean(const char *t)
{
    if (t == NULL || t[0] == '\0')
        return 0;
    for (const unsigned char *p = (const unsigned char *)t; *p != '\0'; p++)
        if (*p < 0x20 || *p == 0x7f)
            return 0;
    return 1;
}

static void sweep(void)
{
    static const m12w_ustatus_online ONS[] = {UNK, ON_T, ON_F};
    unsigned long bad = 0, with_text = 0;
    static const unsigned EXTRA[] = {100000u, 123456u, 4294967295u, 2147483648u};
    for (unsigned long k = 0; k < 100000ul + sizeof EXTRA / sizeof EXTRA[0]; k++) {
        const unsigned c = k < 100000ul ? (unsigned)k : EXTRA[k - 100000ul];
        for (size_t i = 0; i < 3; i++) {
            const char *reason;
            m12w_state_class cls;
            int known;
            oracle(c, ONS[i], &reason, &cls, &known);
            for (int l = 0; l < 2; l++) {
                const m12w_state s = m12w_state_lookup(c, ONS[i], l == 0 ? M12W_LANG_EN : M12W_LANG_FR);
                if (!same_reason(s.reason, reason) || s.cls != cls || s.known != known || s.code != c)
                    bad++;
                /* un texte pour tout ce qui s'affiche ; aucun pour ce qui est ignoré */
                const int shown = reason != NULL || known; /* raison posée, ou « prêt » connu */
                if (shown != (s.text != NULL))
                    bad++;
                if (shown) {
                    with_text++;
                    if (!text_clean(s.text))
                        bad++;
                }
                if (s.reason == NULL && s.cls != INFO)
                    bad++; /* pas de raison : jamais une erreur */
                if (s.reason != NULL && s.cls == INFO)
                    bad++; /* une raison est toujours une attente ou un échec */
            }
        }
    }
    CHECK_EQ(bad, 0);
    CHECK(with_text > 0);
}

static int valid_utf8(const char *s)
{
    const unsigned char *p = (const unsigned char *)s;
    while (*p != '\0') {
        if (*p < 0x80) {
            p++;
        } else if (*p >= 0xC2 && *p <= 0xDF && (p[1] & 0xC0) == 0x80) {
            p += 2;
        } else if (*p >= 0xE0 && *p <= 0xEF && (p[1] & 0xC0) == 0x80 && (p[2] & 0xC0) == 0x80) {
            p += 3;
        } else {
            return 0; /* les textes n'ont pas d'émoji : un octet isolé ou une séquence de 4 octets serait une faute */
        }
    }
    return 1;
}

/* Ni « Go », ni bouton, ni « appuyez » : le guide M11-M13 ne parle d'aucun bouton Go (BRIEF décision 2). */
static int mentions_a_button(const char *t)
{
    static const char *const BAD[] = {"Go ", " Go", "GO ", "bouton", "button", "Bouton", "Button", "appuy", "press", "Press", "Appuy"};
    for (size_t i = 0; i < sizeof BAD / sizeof BAD[0]; i++)
        if (strstr(t, BAD[i]) != NULL)
            return 1;
    size_t n = strlen(t);
    if (n >= 2 && strcmp(t + n - 2, "Go") == 0)
        return 1;
    return 0;
}

static int reason_charset_ok(const char *r)
{
    const size_t n = strlen(r);
    if (n == 0 || n > 32)
        return 0;
    for (size_t i = 0; i < n; i++)
        if (!((r[i] >= 'a' && r[i] <= 'z') || r[i] == '-'))
            return 0;
    return r[0] != '-' && r[n - 1] != '-' && strstr(r, "--") == NULL;
}

static void table_invariants(void)
{
    size_t n = 0;
    const m12w_state_entry *t = m12w_states_table(&n);
    CHECK(t != NULL);
    CHECK_EQ(n, 19); /* la table HP : 3 prêts, 40021, four/moteur, 2 plages 401xx, 40600, 41002-4, 41100-99, 6 bourrages/porte, 3 moteur */
    CHECK(m12w_states_table(NULL) == t); /* un pointeur de taille NULL est permis */

    static const char *const REASONS[] = {"media-needed", "media-empty", "cover-open", "toner-empty",
                                          "media-jam",    "connecting-to-device", "other"};
    int seen[7] = {0, 0, 0, 0, 0, 0, 0};
    for (size_t i = 0; i < n; i++) {
        const m12w_state_entry *e = &t[i];
        CHECK(e->lo <= e->hi);
        if (i + 1 < n)
            CHECK(e->hi < t[i + 1].lo); /* trié, sans recouvrement, ni même contiguïté d'une plage sur l'autre */
        CHECK(text_clean(e->text_fr));
        CHECK(text_clean(e->text_en));
        CHECK(valid_utf8(e->text_fr) && valid_utf8(e->text_en));
        CHECK(strcmp(e->text_fr, e->text_en) != 0); /* les deux langues existent vraiment */
        CHECK(!mentions_a_button(e->text_fr) && !mentions_a_button(e->text_en));
        CHECK(strlen(e->text_fr) < 160 && strlen(e->text_en) < 160); /* une ligne INFO: reste lisible */
        if (e->reason == NULL) {
            CHECK_EQ(e->cls, INFO);
        } else {
            CHECK(e->cls != INFO);
            CHECK(reason_charset_ok(e->reason));
            const size_t rl = strlen(e->reason);
            CHECK(!(rl >= 6 && strcmp(e->reason + rl - 6, "-error") == 0)); /* le suffixe est posé par l'enregistreur */
            int found = 0;
            for (size_t k = 0; k < 7; k++)
                if (strcmp(e->reason, REASONS[k]) == 0) {
                    found = 1;
                    seen[k] = 1;
                }
            CHECK(found);
        }
    }
    for (size_t k = 0; k < 7; k++)
        CHECK(seen[k]); /* chaque raison du contrat est portée par au moins une ligne */

    /* les textes de règles de famille et du fourre-tout, vus par lookup : les deux langues, propres, sans bouton */
    static const unsigned FALLBACK_CODES[] = {41200, 40022, 50004, 12345};
    for (size_t i = 0; i < sizeof FALLBACK_CODES / sizeof FALLBACK_CODES[0]; i++) {
        const m12w_state fr = m12w_state_lookup(FALLBACK_CODES[i], ON_F, M12W_LANG_FR);
        const m12w_state en = m12w_state_lookup(FALLBACK_CODES[i], ON_F, M12W_LANG_EN);
        CHECK(text_clean(fr.text) && text_clean(en.text));
        CHECK(valid_utf8(fr.text) && valid_utf8(en.text));
        CHECK(strcmp(fr.text, en.text) != 0);
        CHECK(!mentions_a_button(fr.text) && !mentions_a_button(en.text));
        CHECK(fr.reason != NULL && reason_charset_ok(fr.reason));
    }
}

static void texts_follow_the_language(void)
{
    const m12w_state fr = m12w_state_lookup(41102, ON_F, M12W_LANG_FR);
    const m12w_state en = m12w_state_lookup(41102, ON_F, M12W_LANG_EN);
    CHECK(fr.text != NULL && en.text != NULL);
    CHECK(strstr(fr.text, "bac d'alimentation manuelle") != NULL);
    CHECK(strstr(en.text, "manual feed tray") != NULL);
    /* un français avec accents, en UTF-8 */
    const m12w_state jam = m12w_state_lookup(42000, ON_F, M12W_LANG_FR);
    CHECK(jam.text != NULL && valid_utf8(jam.text));
    /* la table ne renvoie jamais le texte de l'imprimante : le même code donne le même texte, quelle que soit la trame */
    CHECK(m12w_state_lookup(41102, ON_F, M12W_LANG_FR).text == m12w_state_lookup(41102, ON_T, M12W_LANG_FR).text);
}

static void language_matrix(void)
{
    /* aucune variable, ou toutes vides : anglais */
    CHECK_EQ(m12w_lang_choose(NULL, NULL, NULL), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose("", "", ""), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose("", NULL, ""), M12W_LANG_EN);
    /* la première NON VIDE décide : LC_ALL, puis LC_MESSAGES, puis LANG */
    CHECK_EQ(m12w_lang_choose("fr_FR.UTF-8", NULL, NULL), M12W_LANG_FR);
    CHECK_EQ(m12w_lang_choose("", "fr_FR.UTF-8", NULL), M12W_LANG_FR);
    CHECK_EQ(m12w_lang_choose("", "", "fr_FR.UTF-8"), M12W_LANG_FR);
    CHECK_EQ(m12w_lang_choose(NULL, NULL, "fr_FR.UTF-8"), M12W_LANG_FR);
    CHECK_EQ(m12w_lang_choose("en_US.UTF-8", "fr_FR", "fr_FR"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose("", "en_US.UTF-8", "fr_FR"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose("fr_FR", "en_US", "en_US"), M12W_LANG_FR);
    CHECK_EQ(m12w_lang_choose("", "fr_CA", "en_US"), M12W_LANG_FR);
    /* LC_ALL=C l'emporte sur LANG=fr_FR (POSIX) ; C, POSIX et inconnue : anglais */
    CHECK_EQ(m12w_lang_choose("C", NULL, "fr_FR.UTF-8"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose("", "C", "fr_FR.UTF-8"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose("", "", "C"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose("POSIX", NULL, "fr"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose(NULL, NULL, "de_DE.UTF-8"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose(NULL, NULL, "ja_JP"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose(NULL, NULL, "xx_YY@zz"), M12W_LANG_EN);
    CHECK_EQ(m12w_lang_choose(NULL, NULL, "en"), M12W_LANG_EN);
    /* les écritures du français */
    static const char *const FR[] = {"fr", "fr_FR", "fr_FR.UTF-8", "fr_CA.UTF-8", "fr_BE", "fr.UTF-8", "fr@euro", "fr-FR", "fr_FR@euro"};
    for (size_t i = 0; i < sizeof FR / sizeof FR[0]; i++)
        CHECK_EQ(m12w_lang_choose(NULL, NULL, FR[i]), M12W_LANG_FR);
    /* ce qui commence par « fr » sans être du français, ou ne suit pas la forme des noms de locale : anglais */
    static const char *const NOT_FR[] = {"frr_DE", "fro", "fra", "fr1", "FR", "Fr", "fR", "FR_fr", "f", "r", " fr", "xfr", "english",
                                         "france", "ffr", "\xc3\xa9", "fr\xff"};
    for (size_t i = 0; i < sizeof NOT_FR / sizeof NOT_FR[0]; i++)
        CHECK_EQ(m12w_lang_choose(NULL, NULL, NOT_FR[i]), M12W_LANG_EN);
    /* une valeur énorme ne pose pas de problème (seuls les trois premiers octets sont lus) */
    char big[4096];
    memset(big, 'a', sizeof big - 1);
    big[sizeof big - 1] = '\0';
    CHECK_EQ(m12w_lang_choose(big, NULL, NULL), M12W_LANG_EN);
    memcpy(big, "fr_FR", 5);
    CHECK_EQ(m12w_lang_choose(NULL, NULL, big), M12W_LANG_FR); /* seuls les trois premiers octets comptent : « fr_ » */
}

static void errors_enum(void)
{
    /* M12W_E_TIMEOUT : la dernière valeur, avec son texte ; toutes les valeurs ont un texte, la suivante n'en a pas */
    CHECK(strcmp(m12w_strerror(M12W_E_TIMEOUT), "erreur inconnue") != 0);
    CHECK(M12W_E_TIMEOUT > M12W_E_STOP);
    for (int e = (int)M12W_OK; e <= (int)M12W_E_TIMEOUT; e++) {
        const char *m = m12w_strerror((m12w_err)e);
        CHECK(m != NULL && strcmp(m, "erreur inconnue") != 0);
        for (int f = e + 1; f <= (int)M12W_E_TIMEOUT; f++)
            CHECK(strcmp(m, m12w_strerror((m12w_err)f)) != 0); /* aucun texte en double */
    }
    CHECK(strcmp(m12w_strerror((m12w_err)((int)M12W_E_TIMEOUT + 1)), "erreur inconnue") == 0);
}

int main(void)
{
    table_facts();
    range_bounds();
    fallback();
    sweep();
    table_invariants();
    texts_follow_the_language();
    language_matrix();
    errors_enum();
    T_DONE();
}
