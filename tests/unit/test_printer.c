/* Banc de src/printer.c : les durées (clamp, environnement hostile) et l'émetteur d'états (lignes STATE:/INFO:/DEBUG: à
 * l'octet près, anti-rebond, plafond, tableau des raisons, retrait final). Les lignes sont celles de stderr, captées par
 * dup2 : on prouve ce que cupsd lirait, pas un état interne. L'horloge est injectée : aucun test ne dort. Les captures
 * réelles de la M12w (tests/unit/retour-reel/, lancer depuis la racine du dépôt) sont jouées telles quelles. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "printer.h"
#include "test.h"

/* ---------------------------------------------------------------- capture de stderr */

#define OUT_MAX (256u * 1024u)
static char g_out[OUT_MAX];
static FILE *g_cap;
static int g_saved = -1;

static void cap_begin(void)
{
    fflush(stderr);
    g_saved = dup(STDERR_FILENO);
    g_cap = tmpfile();
    if (g_cap == NULL || g_saved < 0 || dup2(fileno(g_cap), STDERR_FILENO) < 0) {
        fprintf(stderr, "capture de stderr impossible\n");
        exit(2);
    }
}

/* Rend ce qui a été écrit sur stderr depuis cap_begin. Les CHECK se font APRÈS : leurs messages iraient dans la capture. */
static const char *cap_end(void)
{
    fflush(stderr);
    (void)dup2(g_saved, STDERR_FILENO);
    close(g_saved);
    rewind(g_cap);
    const size_t n = fread(g_out, 1, OUT_MAX - 1u, g_cap);
    g_out[n] = '\0';
    fclose(g_cap);
    return g_out;
}

static void check_str_at(int line, const char *what, const char *got, const char *want)
{
    t_run++;
    if (strcmp(got, want) != 0) {
        t_fail++;
        fprintf(stderr, "%s:%d: ECHEC (%s)\n--- obtenu ---\n%s--- attendu ---\n%s---\n", __FILE__, line, what, got, want);
    }
}
#define CHECK_STR(what, got, want) check_str_at(__LINE__, what, got, want)

/* La ligne DEBUG du plafond dit la règle telle qu'elle est, et les tests qui suivent la prouvent : un changement qui ne tient plus est
 * refusé EN ENTIER, un plus court peut encore passer (à 199 lignes : trois refusées, une acceptée), le retrait d'une raison posée et
 * le retrait final passent toujours (voir « line_cap »). */
#define CAP_DEBUG_LINE                                                                                                                  \
    "DEBUG: plafond de 200 lignes d'état pour ce travail : un changement qui ne tient plus dans ce qui reste est refusé en entier (un "  \
    "plus court peut encore passer) ; le retrait d'une raison posée (STATE: -) et le retrait final passent toujours\n"

static unsigned count_lines_with(const char *out, const char *prefix)
{
    unsigned n = 0;
    const size_t pl = strlen(prefix);
    for (const char *p = out; *p != '\0';) {
        if (strncmp(p, prefix, pl) == 0)
            n++;
        const char *nl = strchr(p, '\n');
        if (nl == NULL)
            break;
        p = nl + 1;
    }
    return n;
}

static unsigned count_lines(const char *out)
{
    unsigned n = 0;
    for (const char *p = out; *p != '\0'; p++)
        if (*p == '\n')
            n++;
    return n;
}

/* Chaque `STATE: -x-error` retire un `STATE: +x-error` posé avant lui, jamais deux posés à la fois, jamais `STATE: none` ni
 * un signe absent ; `final` : plus rien de posé à la fin. Rend 1 si tout se tient. */
static int state_lines_balanced(const char *out, int final)
{
    char posed[64][64];
    unsigned np = 0;
    for (const char *p = out; *p != '\0';) {
        const char *nl = strchr(p, '\n');
        if (nl == NULL)
            return 0; /* une ligne sans fin n'est pas une ligne de cupsd */
        if (strncmp(p, "STATE: ", 7) == 0) {
            const char sign = p[7];
            if (sign != '+' && sign != '-')
                return 0;
            char r[64];
            const size_t len = (size_t)(nl - (p + 8));
            if (len < 7 || len >= sizeof r || strncmp(p + 8 + len - 6, "-error", 6) != 0)
                return 0;
            memcpy(r, p + 8, len - 6);
            r[len - 6] = '\0';
            for (const char *c = r; *c != '\0'; c++)
                if (!((*c >= 'a' && *c <= 'z') || *c == '-'))
                    return 0;
            unsigned at = np;
            for (unsigned i = 0; i < np; i++)
                if (strcmp(posed[i], r) == 0)
                    at = i;
            if (sign == '+') {
                if (at != np || np >= 64)
                    return 0;
                memcpy(posed[np++], r, strlen(r) + 1u);
            } else {
                if (at == np)
                    return 0;
                memcpy(posed[at], posed[np - 1u], sizeof posed[0]);
                np--;
            }
        }
        p = nl + 1;
    }
    return final ? np == 0 : 1;
}

/* ---------------------------------------------------------------- horloge et outillage */

static long long g_now;
static long long fake_clock(void *ctx)
{
    (void)ctx;
    return g_now;
}

static m12w_durations dur_with_debounce(int debounce_ms)
{
    m12w_durations d;
    for (int i = 0; i < M12W_T_COUNT; i++)
        d.ms[i] = m12w_duration_default((m12w_duration_id)i);
    d.ms[M12W_T_DEBOUNCE_MS] = debounce_ms;
    return d;
}

static void mk(m12w_printer *p, m12w_lang lang)
{
    const m12w_durations d = dur_with_debounce(500);
    m12w_printer_init_with(p, &d, lang, fake_clock, NULL);
}

static void feed_str(m12w_printer *p, const char *s)
{
    m12w_printer_feed((const uint8_t *)s, strlen(s), p);
}

static void frame_dev(char *buf, size_t cap, unsigned code, const char *online)
{
    if (online != NULL)
        snprintf(buf, cap, "@PJL USTATUS DEVICE\r\nCODE=%u\r\nDISPLAY=\"x\"\r\nONLINE=%s\r\n\f", code, online);
    else
        snprintf(buf, cap, "@PJL USTATUS DEVICE\r\nCODE=%u\r\nDISPLAY=\"x\"\r\n\f", code);
}

static void feed_dev(m12w_printer *p, unsigned code, const char *online)
{
    char f[160];
    frame_dev(f, sizeof f, code, online);
    feed_str(p, f);
}

static size_t read_fixture(const char *name, uint8_t *buf, size_t cap)
{
    char path[256];
    snprintf(path, sizeof path, "tests/unit/retour-reel/%s", name);
    FILE *f = fopen(path, "rb");
    if (f == NULL) {
        t_run++;
        t_fail++;
        fprintf(stderr, "%s:%d: ECHEC: fixture %s introuvable (lancer depuis la racine du dépôt)\n", __FILE__, __LINE__, path);
        return 0;
    }
    const size_t n = fread(buf, 1, cap, f);
    fclose(f);
    return n;
}

#define EN_41102 "The printer is waiting for a sheet in the manual feed tray: load one."
#define FR_41102 "L'imprimante attend une feuille dans le bac d'alimentation manuelle : chargez-la."

/* ---------------------------------------------------------------- (a) durées */

static const char *g_fake_env[M12W_T_COUNT];
static const char *g_asked[64];
static unsigned g_asked_n;
static const char *fake_env(const char *name)
{
    if (g_asked_n < 64u)
        g_asked[g_asked_n++] = name;
    for (int i = 0; i < M12W_T_COUNT; i++)
        if (strcmp(name, m12w_duration_env_name((m12w_duration_id)i)) == 0)
            return g_fake_env[i];
    return NULL;
}

static void durations(void)
{
    static const char *const names[M12W_T_COUNT] = {"M12W_T_PROBE_SOFT_MS",     "M12W_T_PROBE_MS", "M12W_T_ATTENTION_PRE_MS",
                                                    "M12W_T_ATTENTION_MID_MS", "M12W_T_CLOSE_MS", "M12W_T_JOBEND_MS",
                                                    "M12W_T_DEBOUNCE_MS"};
    static const int dflt[M12W_T_COUNT] = {5000, 45000, 600000, 600000, 5000, 60000, 500};
    for (int i = 0; i < M12W_T_COUNT; i++) {
        CHECK(strcmp(m12w_duration_env_name((m12w_duration_id)i), names[i]) == 0);
        CHECK_EQ(m12w_duration_default((m12w_duration_id)i), dflt[i]);
    }
    CHECK(m12w_duration_env_name(M12W_T_COUNT) == NULL);
    CHECK(m12w_duration_env_name((m12w_duration_id)-1) == NULL);
    CHECK_EQ(m12w_duration_default(M12W_T_COUNT), 0);

    /* lisible : borné (jamais 0, jamais infini) ; illisible : le défaut */
    static const struct {
        const char *text;
        int want;
    } parse[] = {
        {"0", 50},        {"1", 50},           {"49", 50},      {"50", 50},       {"51", 51},       {"500", 500},
        {"600000", 600000}, {"3600000", 3600000}, {"3600001", 3600000}, {"99999999", 3600000},
        {"99999999999999999999999999999999999999", 3600000}, /* déborde tout entier : plafond, pas de comportement indéfini */
        {"-0", 50},       {"-1", 50},          {"-500", 50},    {"-99999999999999999999999999", 50},
        {"007", 50},      {"000000000000000000000000600", 600},
        /* illisible */
        {"", 777},        {"-", 777},          {"abc", 777},    {"12x", 777},     {"x12", 777},     {" 12", 777},
        {"12 ", 777},     {"+5", 777},         {"1e3", 777},    {"0x10", 777},    {"1.5", 777},     {"1,5", 777},
        {"--5", 777},     {"5-", 777},         {"\n500", 777},  {"500\n", 777},   {"\xef\xbc\x95", 777} /* « ５ » pleine largeur */,
    };
    for (size_t i = 0; i < sizeof parse / sizeof parse[0]; i++) {
        const int got = m12w_duration_parse(parse[i].text, 777);
        if (got != parse[i].want)
            fprintf(stderr, "durée « %s » : %d au lieu de %d\n", parse[i].text, got, parse[i].want);
        CHECK_EQ(got, parse[i].want);
    }
    CHECK_EQ(m12w_duration_parse(NULL, 777), 777);
    /* quoi qu'on lui donne, le résultat est le défaut OU dans [plancher, plafond] */
    for (int v = -70; v <= 3600100; v += 977) {
        char t[32];
        snprintf(t, sizeof t, "%d", v);
        const int got = m12w_duration_parse(t, 777);
        CHECK(got >= M12W_T_FLOOR_MS && got <= M12W_T_CEIL_MS);
    }

    /* chargement par une fonction d'environnement : seules les sept variables sont demandées, chacune pour sa durée */
    memset(g_fake_env, 0, sizeof g_fake_env);
    g_asked_n = 0;
    m12w_durations d;
    m12w_durations_load(&d, fake_env);
    CHECK_EQ(g_asked_n, M12W_T_COUNT);
    for (int i = 0; i < M12W_T_COUNT; i++) {
        CHECK(strcmp(g_asked[i], names[i]) == 0);
        CHECK_EQ(d.ms[i], dflt[i]);
    }
    for (int i = 0; i < M12W_T_COUNT; i++)
        g_fake_env[i] = "1234";
    m12w_durations_load(&d, fake_env);
    for (int i = 0; i < M12W_T_COUNT; i++)
        CHECK_EQ(d.ms[i], 1234);
    g_fake_env[M12W_T_CLOSE_MS] = "0";
    g_fake_env[M12W_T_JOBEND_MS] = "illisible";
    g_fake_env[M12W_T_PROBE_MS] = "99999999999";
    m12w_durations_load(&d, fake_env);
    CHECK_EQ(d.ms[M12W_T_CLOSE_MS], M12W_T_FLOOR_MS);
    CHECK_EQ(d.ms[M12W_T_JOBEND_MS], 60000);
    CHECK_EQ(d.ms[M12W_T_PROBE_MS], M12W_T_CEIL_MS);
    CHECK_EQ(d.ms[M12W_T_DEBOUNCE_MS], 1234);

    /* sans fonction : la vraie variable d'environnement */
    (void)setenv("M12W_T_CLOSE_MS", "321", 1);
    m12w_durations_load(&d, NULL);
    CHECK_EQ(d.ms[M12W_T_CLOSE_MS], 321);
    CHECK_EQ(d.ms[M12W_T_PROBE_MS], 45000);
    (void)unsetenv("M12W_T_CLOSE_MS");
    m12w_durations_load(&d, NULL);
    CHECK_EQ(d.ms[M12W_T_CLOSE_MS], 5000);
}

/* ---------------------------------------------------------------- (b) captures réelles */

/* La séquence réelle d'un travail manuel de 2 pages (26/10) : INFO STATUS 10209 TRUE, DEVICE 10023 TRUE, JOB START, DEVICE
 * 41102 ONLINE=FALSE. Seul 41102 se voit ; 10209 (repos de la M12w) dit une ligne DEBUG ; 10023 est
 * « prêt » et n'a rien à retirer ; JOB START ne dit rien d'un état. */
#define REAL_A_EN                                                                                                    \
    "DEBUG: état ignoré : code 10209, imprimante en ligne\n"                                                         \
    "STATE: +media-needed-error\n"                                                                                   \
    "INFO: " EN_41102 "\n"
#define REAL_A_FR                                                                                                    \
    "DEBUG: état ignoré : code 10209, imprimante en ligne\n"                                                         \
    "STATE: +media-needed-error\n"                                                                                   \
    "INFO: " FR_41102 "\n"
#define FINAL_41102 "STATE: -media-needed-error\nINFO:\n"

static void real_capture_job(void)
{
    uint8_t cap[512];
    const size_t n = read_fixture("essai-A-manuel-JOB-START-41102.bin", cap, sizeof cap);
    CHECK_EQ(n, 207);
    for (int lang = 0; lang < 2; lang++) {
        m12w_printer p;
        g_now = 1000;
        mk(&p, lang == 0 ? M12W_LANG_EN : M12W_LANG_FR);
        cap_begin();
        m12w_printer_feed(cap, n, &p);
        char got[4096];
        snprintf(got, sizeof got, "%s", cap_end());
        CHECK_STR("pose", got, lang == 0 ? REAL_A_EN : REAL_A_FR);
        cap_begin();
        m12w_printer_finish(&p);
        snprintf(got, sizeof got, "%s", cap_end());
        CHECK_STR("retrait", got, FINAL_41102);
        char whole[256];
        snprintf(whole, sizeof whole, "%s%s", lang == 0 ? REAL_A_EN : REAL_A_FR, FINAL_41102);
        CHECK(state_lines_balanced(whole, 1)); /* la pose et le retrait se répondent */
    }

    /* la sortie ne dépend pas du découpage : une coupe à CHAQUE position, puis un octet à la fois */
    char want[4096];
    for (size_t cut = 0; cut <= n; cut++) {
        m12w_printer p;
        g_now = 1000;
        mk(&p, M12W_LANG_EN);
        cap_begin();
        m12w_printer_feed(cap, cut, &p);
        m12w_printer_feed(cap + cut, n - cut, &p);
        snprintf(want, sizeof want, "%s", cap_end());
        if (strcmp(want, REAL_A_EN) != 0) {
            fprintf(stderr, "coupe à %zu : sortie différente\n", cut);
            CHECK_STR("coupe", want, REAL_A_EN);
        } else {
            t_run++;
        }
    }
    {
        m12w_printer p;
        g_now = 1000;
        mk(&p, M12W_LANG_EN);
        cap_begin();
        for (size_t i = 0; i < n; i++)
            m12w_printer_feed(cap + i, 1, &p);
        snprintf(want, sizeof want, "%s", cap_end());
        CHECK_STR("un octet à la fois", want, REAL_A_EN);
    }
}

static void real_capture_others(void)
{
    uint8_t cap[256];
    char got[2048];
    m12w_printer p;

    /* repos : 10209 TRUE est inconnu, une ligne DEBUG ; rien à retirer */
    size_t n = read_fixture("repos-10209.bin", cap, sizeof cap);
    CHECK_EQ(n, 56);
    g_now = 1000;
    mk(&p, M12W_LANG_FR);
    cap_begin();
    m12w_printer_feed(cap, n, &p);
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("repos", got, "DEBUG: état ignoré : code 10209, imprimante en ligne\n");

    /* la réponse à INFO STATUS après un travail : 41102 FALSE, même état affiché que par une trame DEVICE */
    n = read_fixture("etat-41102-apres-travail.bin", cap, sizeof cap);
    CHECK_EQ(n, 63);
    mk(&p, M12W_LANG_FR);
    cap_begin();
    m12w_printer_feed(cap, n, &p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("41102 après travail", got, "STATE: +media-needed-error\nINFO: " FR_41102 "\n");
    cap_begin();
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("retrait", got, FINAL_41102);

    /* deux réponses INFO STATUS dont une périmée : le même 10209 deux fois = UNE ligne */
    n = read_fixture("deux-INFO-STATUS-dont-une-perimee.bin", cap, sizeof cap);
    CHECK_EQ(n, 112);
    mk(&p, M12W_LANG_EN);
    cap_begin();
    m12w_printer_feed(cap, n, &p);
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("deux 10209", got, "DEBUG: état ignoré : code 10209, imprimante en ligne\n");

    /* réponses dans l'ordre inverse : PAGECOUNT n'est pas un état, puis INFO STATUS */
    n = read_fixture("pagecount-puis-info-status.bin", cap, sizeof cap);
    CHECK_EQ(n, 83);
    mk(&p, M12W_LANG_EN);
    cap_begin();
    m12w_printer_feed(cap, n, &p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("pagecount puis info status", got, "DEBUG: état ignoré : code 10209, imprimante en ligne\n");
    CHECK_EQ(p.parser.count.frames, 1);

    /* des trames qui ne sont pas des états : aucune ligne. PAGECOUNT seul n'est aucune trame ; la réponse à ECHO en est une (P2),
     * mais pas un état : elle ne produit ni STATE: ni INFO: ni DEBUG:, quel que soit le jeton. */
    static const struct {
        const char *name;
        unsigned long frames;
    } silent[] = {{"pagecount-seul-sans-trame-d-etat.bin", 0}, {"echo-jeton-avec-pagecount-perime.bin", 1}};
    for (size_t i = 0; i < 2; i++) {
        n = read_fixture(silent[i].name, cap, sizeof cap);
        CHECK(n > 0);
        mk(&p, M12W_LANG_EN);
        cap_begin();
        m12w_printer_feed(cap, n, &p);
        m12w_printer_finish(&p);
        snprintf(got, sizeof got, "%s", cap_end());
        CHECK_STR(silent[i].name, got, "");
        CHECK_EQ(p.parser.count.frames, silent[i].frames);
    }
}

/* ---------------------------------------------------------------- (b) comportement de l'émetteur */

static void change_only_and_replace(void)
{
    m12w_printer p;
    char got[4096];
    g_now = 10000;
    mk(&p, M12W_LANG_EN);

    /* mille trames identiques = une pose */
    cap_begin();
    for (int i = 0; i < 1000; i++)
        feed_dev(&p, 41102, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("1000 fois 41102", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.lines, 2);

    /* même raison, autre texte (recto-verso manuel) : le texte seul change, la raison n'est pas reposée */
    g_now += 500;
    cap_begin();
    feed_dev(&p, 40120, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("même raison, autre texte", got,
              "INFO: Manual duplex: flip the printed stack and load it again in the manual feed tray.\n");

    /* autre raison : retrait, pose, texte, dans cet ordre */
    g_now += 500;
    cap_begin();
    feed_dev(&p, 40021, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("autre raison", got,
              "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n");

    /* « prêt » retire ce que NOUS avions posé et efface le message ; rien d'autre */
    g_now += 500;
    cap_begin();
    feed_dev(&p, 10023, "TRUE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("prêt", got, "STATE: -cover-open-error\nINFO:\n");

    /* prêt à nouveau : plus rien à retirer */
    g_now += 500;
    cap_begin();
    feed_dev(&p, 10001, "TRUE");
    feed_dev(&p, 10003, "TRUE");
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("prêt sur prêt", got, "");

    /* chaque raison de la table, avec son texte, en anglais ET en français */
    static const struct {
        unsigned code;
        const char *reason;
    } each[] = {{40021, "cover-open"},   {40060, "other"},         {40120, "media-needed"}, {40600, "toner-empty"},
                {41003, "media-empty"},  {41150, "media-needed"},  {42001, "media-jam"},    {42005, "cover-open"},
                {50005, "connecting-to-device"}};
    for (int lang = 0; lang < 2; lang++) {
        for (size_t i = 0; i < sizeof each / sizeof each[0]; i++) {
            mk(&p, lang == 0 ? M12W_LANG_EN : M12W_LANG_FR);
            g_now = 5000;
            cap_begin();
            feed_dev(&p, each[i].code, "FALSE");
            snprintf(got, sizeof got, "%s", cap_end());
            const m12w_state st = m12w_state_lookup(each[i].code, M12W_USTATUS_ONLINE_FALSE, lang == 0 ? M12W_LANG_EN : M12W_LANG_FR);
            char want[512];
            snprintf(want, sizeof want, "STATE: +%s-error\nINFO: %s\n", each[i].reason, st.text);
            CHECK(st.known == 1 && strcmp(st.reason, each[i].reason) == 0);
            CHECK_STR("table", got, want);
        }
    }
    cap_begin();
    m12w_printer_finish(&p);
    (void)cap_end();
}

static void unknown_codes(void)
{
    m12w_printer p;
    char got[4096];
    g_now = 1000;
    mk(&p, M12W_LANG_EN);

    /* famille 41 hors table : media-needed, avec « (code N) » écrit par nous */
    cap_begin();
    feed_dev(&p, 41300, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("41300", got,
              "STATE: +media-needed-error\nINFO: The printer is waiting for paper: check the paper tray. (code 41300)\n");
    g_now += 500;
    cap_begin();
    feed_dev(&p, 40099, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("40099", got,
              "STATE: -media-needed-error\nSTATE: +other-error\nINFO: The printer reports an error that needs attention: "
              "turn it off, then on again. (code 40099)\n");
    g_now += 500;
    cap_begin();
    feed_dev(&p, 12345, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("12345 hors ligne", got, "INFO: Printer offline (code 12345)\n");
    cap_begin();
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("retrait", got, "STATE: -other-error\nINFO:\n");

    /* en ligne ou sans indication, code inconnu : une ligne DEBUG, JAMAIS un état ; et un état posé n'est pas effacé */
    mk(&p, M12W_LANG_EN);
    g_now = 1000;
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now += 500;
    feed_dev(&p, 10209, "TRUE");
    feed_dev(&p, 10209, "TRUE");
    feed_dev(&p, 12345, "TRUE");
    feed_dev(&p, 12345, NULL);
    feed_dev(&p, 12345, NULL);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("ignorés", got,
              "STATE: +media-needed-error\nINFO: " EN_41102 "\n"
              "DEBUG: état ignoré : code 10209, imprimante en ligne\n"
              "DEBUG: état ignoré : code 12345, imprimante en ligne\n"
              "DEBUG: état ignoré : code 12345, sans indication de ligne\n");
    cap_begin();
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("retrait", got, FINAL_41102);

    /* fatal : même affichage, avec la raison de la table ; la sortie 1 n'est pas ici */
    mk(&p, M12W_LANG_FR);
    cap_begin();
    feed_dev(&p, 50003, "FALSE");
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("50003", got,
              "STATE: +connecting-to-device-error\nINFO: Erreur interne de l'imprimante : éteignez-la puis rallumez-la.\n"
              "STATE: -connecting-to-device-error\nINFO:\n");
}

/* Un code inconnu répété ne s'écrit qu'une fois ; après un AUTRE état entre-temps, le revoir est un fait nouveau. */
static void unknown_code_repeated_after_a_known_state(void)
{
    m12w_printer p;
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 10209, "TRUE");
    feed_dev(&p, 10209, "TRUE");
    g_now = 2000;
    feed_dev(&p, 41102, "FALSE");
    g_now = 3000;
    feed_dev(&p, 10209, "TRUE");
    feed_dev(&p, 10209, "TRUE");
    const char *out = cap_end();
    CHECK_EQ(count_lines_with(out, "DEBUG: état ignoré : code 10209"), 2);
    CHECK_EQ(count_lines_with(out, "STATE: "), 1);
}

static void jobs_and_pages_say_nothing(void)
{
    m12w_printer p;
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_str(&p, "@PJL USTATUS JOB\r\nSTART\r\n\f");
    feed_str(&p, "@PJL USTATUS JOB\r\nEND\r\nPAGES=2\r\nRESULT=OK\r\n\f");
    feed_str(&p, "@PJL USTATUS JOB\r\nCANCELED\r\nRESULT=USER_CANCELED\r\n\f");
    feed_str(&p, "@PJL USTATUS PAGE\r\nPAGES=3\r\n\f");
    m12w_printer_finish(&p);
    CHECK_STR("JOB et PAGE", cap_end(), "");

    /* Une trame JOB ou PAGE qui PORTERAIT un CODE n'est pas un état : l'analyseur la remet avec son code, c'est ici qu'on la
     * laisse passer sans rien afficher, et sans retirer l'état affiché (une trame « prêt » d'un autre genre ne le défait pas). */
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    feed_str(&p, "@PJL USTATUS JOB\r\nCODE=10001\r\nONLINE=TRUE\r\nSTART\r\n\f");
    feed_str(&p, "@PJL USTATUS PAGE\r\nCODE=40021\r\nONLINE=FALSE\r\nPAGES=1\r\n\f");
    g_now = 9000;
    m12w_printer_tick(&p);
    CHECK_STR("JOB/PAGE avec CODE", cap_end(), "STATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.stats.deferred, 0);
    CHECK_EQ(p.shown.active, 1);
}

/* ---------------------------------------------------------------- anti-rebond */

static void debounce(void)
{
    m12w_printer p;
    char got[4096];

    /* A écrit à t=1000 ; B arrive à t=1100 : différé. Il s'écrit au premier tick après t=1500, pas avant. */
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 1100;
    feed_dev(&p, 40021, "FALSE");
    g_now = 1499;
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("avant le délai", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.stats.deferred, 1);
    cap_begin();
    g_now = 1500;
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("au délai", got, "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n");
    CHECK_EQ(p.has_pending, 0); /* le différé écrit est consommé */
    cap_begin();
    m12w_printer_tick(&p);
    m12w_printer_tick(&p);
    CHECK_STR("une seule fois", cap_end(), "");

    /* Cinquante trames identiques à l'état affiché, dans le délai : rien n'est différé (ce n'est pas un changement). */
    g_now = 30000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    for (int i = 0; i < 50; i++) {
        g_now += 5;
        feed_dev(&p, 41102, "FALSE");
    }
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("identiques", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.stats.deferred, 0);
    CHECK_EQ(p.has_pending, 0);

    /* A, B, A à moins de 500 ms : silence total, le différé est annulé par le retour à l'état affiché */
    g_now = 10000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 10100;
    feed_dev(&p, 10023, "TRUE");
    g_now = 10200;
    feed_dev(&p, 41102, "FALSE");
    g_now = 20000;
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("A, B, A", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n");

    /* le dernier différé gagne : B puis C dans la fenêtre, seul C s'écrit */
    g_now = 30000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 30050;
    feed_dev(&p, 40021, "FALSE");
    g_now = 30100;
    feed_dev(&p, 42000, "FALSE");
    g_now = 30600;
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("B puis C", got,
              "STATE: +media-needed-error\nINFO: " EN_41102 "\n"
              "STATE: -media-needed-error\nSTATE: +media-jam-error\nINFO: Paper jam at the input: remove the jammed sheet.\n");

    /* un différé échu est écrit AVANT les évènements de l'arrivage suivant, et n'écrase pas ce qui vient ensuite */
    g_now = 40000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 40100;
    feed_dev(&p, 40021, "FALSE");
    g_now = 41000;
    feed_dev(&p, 10023, "TRUE"); /* échu : le capot s'écrit, puis « prêt » est trop proche de cette écriture : différé */
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("échu avant l'arrivage", got,
              "STATE: +media-needed-error\nINFO: " EN_41102 "\n"
              "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n");
    g_now = 41500;
    cap_begin();
    m12w_printer_feed(NULL, 0, &p); /* n == 0 : le temps a passé */
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("n == 0 vaut tick", got, "STATE: -cover-open-error\nINFO:\n");

    /* la fin de travail oublie ce qui était différé : rien n'est écrit en plus du retrait */
    g_now = 50000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 50010;
    feed_dev(&p, 40021, "FALSE");
    m12w_printer_finish(&p);
    g_now = 99999;
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("fin avec un différé", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n" FINAL_41102);

    /* le délai vient de la durée configurée, ici le plancher */
    {
        const m12w_durations d = dur_with_debounce(50);
        g_now = 60000;
        m12w_printer_init_with(&p, &d, M12W_LANG_EN, fake_clock, NULL);
        cap_begin();
        feed_dev(&p, 41102, "FALSE");
        g_now = 60049;
        feed_dev(&p, 40021, "FALSE");
        g_now = 60050;
        m12w_printer_tick(&p);
        snprintf(got, sizeof got, "%s", cap_end());
        CHECK_EQ(count_lines_with(got, "STATE: +"), 2);
    }
}

/* ---------------------------------------------------------------- plafond de lignes */

static void line_cap(void)
{
    m12w_printer p;
    g_now = 0;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    /* deux états qui alternent, chaque changement après le délai : 2 lignes la première fois, puis 3 par changement. Le 67e
     * remplit exactement le plafond (2 + 66 × 3 = 200) ; le 68e (3 lignes de plus) est refusé EN ENTIER. */
    for (int i = 0; i < 67; i++) {
        g_now += 500;
        feed_dev(&p, i % 2 == 0 ? 41102 : 40021, "FALSE");
    }
    const unsigned lines_before = p.lines;
    CHECK_EQ(lines_before, 200);
    for (int i = 0; i < 1000; i++) {
        g_now += 500;
        feed_dev(&p, i % 2 == 0 ? 40021 : 41102, "FALSE");
    }
    const char *out = cap_end();
    CHECK_EQ(p.lines, 200);
    CHECK_EQ(count_lines_with(out, "STATE:") + count_lines_with(out, "INFO:"), 200);
    CHECK_EQ(count_lines_with(out, "DEBUG:"), 1);
    CHECK(strstr(out, CAP_DEBUG_LINE) != NULL);
    CHECK(p.stats.suppressed >= 500); /* un changement sur deux est une vraie tentative : l'autre est l'état déjà affiché */
    CHECK(state_lines_balanced(out, 0));
    CHECK(!state_lines_balanced(out, 1)); /* media-needed est encore posé : le retrait final reste à écrire */
    /* ce qui est posé à la fin est le 67e état (41102, media-needed) : le retrait final passe outre le plafond */
    cap_begin();
    m12w_printer_finish(&p);
    char got[256];
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("retrait hors plafond", got, FINAL_41102);

    /* la pose isolée d'une raison est retenue par le plafond comme le reste, mais le retrait ne l'est jamais */
    mk(&p, M12W_LANG_EN);
    p.lines = M12W_PRINTER_LINES_MAX;
    cap_begin();
    CHECK_EQ(m12w_printer_pose(&p, "media-needed"), 1);
    CHECK_EQ(p.nposed, 0);
    m12w_printer_retract(&p, "media-needed");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("pose retenue", got, CAP_DEBUG_LINE);

    /* Le plafond compte les lignes DU changement : à 199, un changement de 3 lignes ne tient pas et est refusé en entier (ni le
     * retrait de l'ancienne raison, ni la pose de la nouvelle, ni le texte), une pose d'une ligne tient, et le retrait d'une
     * raison que nous avons posée passe quand même le plafond atteint. */
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    p.lines = 199;
    g_now = 2000;
    feed_dev(&p, 40021, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(p.lines, 199);
    CHECK_EQ(count_lines_with(got, "STATE: -"), 0);
    CHECK_EQ(count_lines_with(got, "STATE: +"), 1); /* le seul de la première annonce */
    CHECK_EQ(count_lines_with(got, "DEBUG: plafond"), 1);
    CHECK_STR("affichage inchangé", p.shown.reason, "media-needed");
    cap_begin();
    const int pose_aa = m12w_printer_pose(&p, "aa");
    const unsigned lines_after_aa = p.lines;
    const int pose_bb = m12w_printer_pose(&p, "bb");
    m12w_printer_retract(&p, "aa");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(pose_aa, 0);
    CHECK_EQ(lines_after_aa, 200);
    CHECK_EQ(pose_bb, 1);
    CHECK_STR("retrait au plafond", got, "STATE: +aa-error\nSTATE: -aa-error\n");
}

/* ---------------------------------------------------------------- canal retour fermé */

/* Un canal fermé n'a plus de trame à venir : l'anti-rebond n'a plus d'objet, et le changement d'état DIFFÉRÉ s'écrit tout de suite
 * (m12w_printer_closed). Sans cela le dernier état lu n'était jamais affiché : deux trames lues d'un bloc, la seconde dans le délai,
 * puis la fin de fichier (rouge intermittent de tests/e2e/test_states.py, test_nine_distinct_states_in_a_row). */
static void channel_closed(void)
{
    m12w_printer p;
    char got[4096];

    /* LE cas qui rougissait : deux trames dans la MÊME lecture, la seconde tombe dans le délai (différée), puis la fermeture. Un tick
     * dans le délai n'écrit rien : seule la fermeture fait paraître la seconde. */
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    char two[320];
    char f1[160], f2[160];
    frame_dev(f1, sizeof f1, 12345, "FALSE");
    frame_dev(f2, sizeof f2, 41102, "FALSE");
    snprintf(two, sizeof two, "%s%s", f1, f2);
    cap_begin();
    feed_str(&p, two);
    CHECK_EQ(p.has_pending, 1);
    g_now = 1010;
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("deux trames, avant la fermeture", got, "STATE: +other-error\nINFO: Printer offline (code 12345)\n");
    cap_begin();
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("deux trames, à la fermeture", got,
              "STATE: -other-error\nSTATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.has_pending, 0);
    CHECK_STR("l'affichage est le dernier état lu", p.shown.reason, "media-needed");
    CHECK_EQ(p.closed, 1);
    CHECK_EQ(p.stats.deferred, 1);
    cap_begin();
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("retrait final de la dernière raison", got, FINAL_41102);

    /* la fermeture PENDANT les 500 ms d'anti-rebond (un réveil au repos y perdait encore le dernier changement) : B arrive à 100 ms de
     * l'écriture de A, la fermeture à 200 ms ; le délai n'est pas échu et B s'écrit quand même */
    g_now = 5000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 5100;
    feed_dev(&p, 40021, "FALSE");
    g_now = 5200;
    m12w_printer_tick(&p); /* le réveil au repos, lui, n'écrit rien dans le délai */
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("dans le délai, un réveil seul", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.has_pending, 1);
    cap_begin();
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("dans le délai, à la fermeture", got,
              "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n");
    CHECK_STR("affichage", p.shown.reason, "cover-open");

    /* idempotente : une seconde fermeture, mille autres, n'écrivent rien de plus ; après la fermeture rien n'est plus différé */
    cap_begin();
    for (int i = 0; i < 1000; i++)
        m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("fermetures répétées", got, "");
    g_now = 5210;
    cap_begin();
    feed_dev(&p, 10023, "TRUE"); /* 10 ms après la dernière écriture : avant la fermeture il aurait été différé */
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("après la fermeture, écrit tout de suite", got, "STATE: -cover-open-error\nINFO:\n");
    CHECK_EQ(p.has_pending, 0);
    CHECK_EQ(p.stats.deferred, 1); /* le seul différé est celui de B */

    /* rien de différé : aucune ligne (c'est le cas du jeu d'or, `3</dev/null`, et de tout travail sans changement d'état en cours) */
    g_now = 7000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("rien de différé, rien d'affiché", got, "");
    CHECK_EQ(p.lines, 0);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    feed_dev(&p, 41102, "FALSE");
    (void)cap_end();
    cap_begin();
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("rien de différé, un état affiché", got, "");

    /* A, B, A dans le délai : le différé a été annulé par le retour à l'état affiché, la fermeture n'a rien à écrire */
    g_now = 8000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 8100;
    feed_dev(&p, 10023, "TRUE");
    g_now = 8200;
    feed_dev(&p, 41102, "FALSE");
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("A, B, A puis la fermeture", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n");

    /* après `finish` (qui a tout retiré et jeté le différé), la fermeture n'écrit rien : jamais une raison posée APRÈS le retrait final */
    g_now = 9000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 9010;
    feed_dev(&p, 40021, "FALSE");
    m12w_printer_finish(&p);
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("fermeture après le retrait final", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n" FINAL_41102);
    CHECK(state_lines_balanced(got, 1));

    /* un retour à « prêt » différé s'écrit aussi : le dernier état lu est « prêt », l'écran doit le dire (et non « bac manuel ») */
    g_now = 11000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 11100;
    feed_dev(&p, 10023, "TRUE");
    CHECK_EQ(p.has_pending, 1);
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("différé « prêt » écrit", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n" FINAL_41102);
    CHECK_EQ(p.shown.active, 0);

    /* PLAFOND : le différé écrit à la fermeture est budgété comme toute ligne. Il lui faut 3 lignes (STATE: -, STATE: +, INFO:). */
    for (unsigned lines = 195; lines <= 200; lines++) {
        g_now = 20000;
        mk(&p, M12W_LANG_EN);
        cap_begin();
        feed_dev(&p, 41102, "FALSE");
        p.lines = lines;
        g_now = 20100;
        feed_dev(&p, 40021, "FALSE"); /* différé */
        CHECK_EQ(p.has_pending, 1);
        m12w_printer_closed(&p);
        snprintf(got, sizeof got, "%s", cap_end());
        CHECK_EQ(p.has_pending, 0);
        CHECK(p.lines <= M12W_PRINTER_LINES_MAX); /* jamais une 201e ligne */
        if (lines + 3u <= M12W_PRINTER_LINES_MAX) {
            CHECK_EQ(p.lines, lines + 3u);
            CHECK_STR("sous le plafond, le différé s'écrit", p.shown.reason, "cover-open");
            CHECK_EQ(count_lines_with(got, "DEBUG:"), 0);
        } else {
            CHECK_EQ(p.lines, lines); /* refusé EN ENTIER : ni retrait, ni pose, ni texte */
            CHECK_STR("au plafond, l'affichage reste", p.shown.reason, "media-needed");
            CHECK_EQ(count_lines_with(got, "STATE: -"), 0);
            CHECK_EQ(count_lines_with(got, "STATE: +"), 1); /* le seul de la première annonce */
            CHECK_EQ(count_lines_with(got, "DEBUG: plafond"), 1);
        }
        CHECK(state_lines_balanced(got, 0));
    }

    /* à 199 : le différé de 3 lignes est refusé, la ligne DEBUG le dit UNE fois (une seconde fermeture ne la répète pas), et le
     * retrait final passe quand même le plafond : l'écran n'est jamais laissé avec une raison posée */
    g_now = 30000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    p.lines = 199;
    g_now = 30100;
    feed_dev(&p, 40021, "FALSE");
    m12w_printer_closed(&p);
    m12w_printer_closed(&p);
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(count_lines_with(got, "DEBUG: plafond"), 1);
    CHECK_EQ(count_lines_with(got, "STATE: +"), 1);
    CHECK_EQ(count_lines_with(got, "STATE: -"), 1); /* le retrait final seulement */
    CHECK(state_lines_balanced(got, 1));
    CHECK_EQ(p.stats.suppressed, 1);

    /* à 199 un différé d'UNE ligne (même raison, texte autre : un code inconnu de la même famille) tient : il passe à 200 */
    g_now = 40000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 12345, "FALSE");
    p.lines = 199;
    g_now = 40100;
    feed_dev(&p, 12346, "FALSE");
    CHECK_EQ(p.has_pending, 1);
    m12w_printer_closed(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(p.lines, 200);
    CHECK_STR("une ligne à 199", got, "STATE: +other-error\nINFO: Printer offline (code 12345)\nINFO: Printer offline (code 12346)\n");
}

/* ---------------------------------------------------------------- tableau des raisons */

static void reasons_table(void)
{
    m12w_printer p;
    char got[4096];
    g_now = 0;
    mk(&p, M12W_LANG_EN);
    static const char *const eight[M12W_PRINTER_REASONS_MAX] = {"aa", "bb", "cc", "dd", "ee", "ff", "gg", "hh"};
    cap_begin();
    for (unsigned i = 0; i < M12W_PRINTER_REASONS_MAX; i++)
        CHECK_EQ(m12w_printer_pose(&p, eight[i]), 0);
    CHECK_EQ(m12w_printer_pose(&p, "aa"), 0); /* déjà posée : pas de seconde ligne */
    CHECK_EQ(p.nposed, 8);
    CHECK_EQ(m12w_printer_pose(&p, "ii"), -1); /* la 9e : refusée, sans plantage */
    CHECK_EQ(m12w_printer_pose(&p, "jj"), -1);
    CHECK_EQ(p.nposed, 8);
    CHECK_EQ(p.stats.refused, 2);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("huit", got,
              "STATE: +aa-error\nSTATE: +bb-error\nSTATE: +cc-error\nSTATE: +dd-error\nSTATE: +ee-error\nSTATE: +ff-error\n"
              "STATE: +gg-error\nSTATE: +hh-error\n"
              "DEBUG: raison d'état refusée : trop de raisons posées à la fois\n");

    /* retirer en libère une ; une raison jamais posée par nous n'est jamais retirée */
    cap_begin();
    m12w_printer_retract(&p, "dd");
    m12w_printer_retract(&p, "dd");
    m12w_printer_retract(&p, "connecting-to-device"); /* le mot du backend USB : jamais à nous */
    m12w_printer_retract(&p, NULL);
    CHECK_EQ(m12w_printer_pose(&p, "ii"), 0);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("retrait exact", got, "STATE: -dd-error\nSTATE: +ii-error\n");

    /* fin : tout, une fois, dans l'ordre inverse de la pose, sans « none » */
    cap_begin();
    m12w_printer_finish(&p);
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("finish", got,
              "STATE: -ii-error\nSTATE: -hh-error\nSTATE: -gg-error\nSTATE: -ff-error\nSTATE: -ee-error\n"
              "STATE: -cc-error\nSTATE: -bb-error\nSTATE: -aa-error\n");
    CHECK(strstr(got, "none") == NULL);

    /* une raison qui pourrait injecter une ligne ou un second mot est refusée, rien n'est écrit */
    static const char *const bad[] = {"",        "Media",       "media needed",    "x\nSTATE: +evil", "x\r\n",
                                      "-x",      "x_y",         "x1",              "x;y",             "é",
                                      "media-needed-error\n",   "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"};
    mk(&p, M12W_LANG_EN);
    cap_begin();
    for (size_t i = 0; i < sizeof bad / sizeof bad[0]; i++)
        CHECK_EQ(m12w_printer_pose(&p, bad[i]), -1);
    CHECK_EQ(m12w_printer_pose(&p, NULL), -1);
    CHECK_EQ(p.nposed, 0);
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(count_lines_with(got, "STATE:"), 0);
    CHECK_EQ(count_lines_with(got, "DEBUG:"), 1); /* une ligne, pas une par refus */
    CHECK_EQ(count_lines(got), 1);
}

/* ---------------------------------------------------------------- hostilité */

static void hostile_input(void)
{
    m12w_printer p;
    char got[4096];
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    /* un titre piégé dans une trame JOB, un DISPLAY qui cherche à fabriquer une ligne STATE: et un texte à lui, une trame qui
     * commence mal : rien de tout cela n'atteint stderr */
    feed_str(&p, "@PJL USTATUS JOB\r\nSTART\r\nNAME=\"x CODE=40021\"\r\n\f");
    feed_str(&p, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"ZZ-SECRET-ZZ\r\nSTATE: +evil-error\r\nINFO: pwned\"\r\nONLINE=TRUE\r\n\f");
    feed_str(&p, "@PJL USTATUS DEVICE\r\nDISPLAY=\"CODE=40021\"\r\nONLINE=FALSE\r\n\f");
    feed_str(&p, "@PJL USTATUS DEVICE\r\nCODE=41102\r\nDISPLAY=\"ZZ-SECRET-ZZ\"\r\nONLINE=FALSE\r\n\f");
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("hostile", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n" FINAL_41102);
    CHECK(strstr(got, "SECRET") == NULL && strstr(got, "evil") == NULL && strstr(got, "pwned") == NULL);
}

/* ---------------------------------------------------------------- langue et environnement */

static void environment(void)
{
    static const struct {
        const char *all, *msg, *lang;
        m12w_lang want;
    } cases[] = {
        {NULL, NULL, NULL, M12W_LANG_EN},        {"fr_FR.UTF-8", NULL, NULL, M12W_LANG_FR}, {NULL, "fr", NULL, M12W_LANG_FR},
        {NULL, NULL, "fr_CA.UTF-8", M12W_LANG_FR}, {"C", NULL, "fr_FR", M12W_LANG_EN},       {"", "", "fr", M12W_LANG_FR},
        {NULL, "en_US", "fr", M12W_LANG_EN},     {"POSIX", NULL, NULL, M12W_LANG_EN},      {"frr", NULL, NULL, M12W_LANG_EN},
    };
    for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        (void)unsetenv("LC_ALL");
        (void)unsetenv("LC_MESSAGES");
        (void)unsetenv("LANG");
        if (cases[i].all != NULL)
            (void)setenv("LC_ALL", cases[i].all, 1);
        if (cases[i].msg != NULL)
            (void)setenv("LC_MESSAGES", cases[i].msg, 1);
        if (cases[i].lang != NULL)
            (void)setenv("LANG", cases[i].lang, 1);
        m12w_printer p;
        m12w_printer_init(&p);
        CHECK_EQ(p.lang, cases[i].want);
    }
    (void)unsetenv("LC_ALL");
    (void)unsetenv("LC_MESSAGES");
    (void)unsetenv("LANG");

    /* les durées de l'environnement arrivent dans le printer, bornées */
    (void)setenv("M12W_T_DEBOUNCE_MS", "0", 1);
    (void)setenv("M12W_T_CLOSE_MS", "250", 1);
    m12w_printer p;
    m12w_printer_init(&p);
    CHECK_EQ(p.dur.ms[M12W_T_DEBOUNCE_MS], M12W_T_FLOOR_MS);
    CHECK_EQ(p.dur.ms[M12W_T_CLOSE_MS], 250);
    CHECK_EQ(p.dur.ms[M12W_T_JOBEND_MS], 60000);
    CHECK(p.clock != NULL);
    (void)unsetenv("M12W_T_DEBOUNCE_MS");
    (void)unsetenv("M12W_T_CLOSE_MS");
}

/* ---------------------------------------------------------------- bruit : invariants sur des millions d'octets */

static uint64_t g_rng = 0x9e3779b97f4a7c15ull;
static uint32_t rnd(void)
{
    g_rng ^= g_rng << 13;
    g_rng ^= g_rng >> 7;
    g_rng ^= g_rng << 17;
    return (uint32_t)(g_rng >> 32);
}

/* Des trames valides et du bruit, découpés au hasard, l'horloge qui avance au hasard : quoi qu'il arrive, tout ce qui sort est
 * une ligne bien formée de cupsd, les STATE: se retirent un à un, le plafond tient, et aucun INFO: ne porte autre chose que
 * le texte constant de la table (éventuellement suivi de « (code N) »). */
static void noise(void)
{
    static const unsigned codes[] = {10001, 10023, 10209, 41102, 41104, 41002, 40021, 40120, 40600, 42000, 42005,
                                     50003, 40060, 41300, 40099, 12345, 0,     99999, 41100, 41199, 42001};
    static const char *const online[] = {"TRUE", "FALSE", NULL};
    static const char *const garbage[] = {"@PJL USTATUS JOB\r\nSTART\r\n\f", "@PJL USTATUS PAGE\r\nPAGES=4\r\n\f", "\f\f\f",
                                          "\r\n\r\n", "@PJL INFO PAGECOUNT\r\n427\r\n\f", "CODE=41102\r\nONLINE=FALSE\r\n\f"};
    m12w_printer p;
    g_now = 0;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    for (unsigned step = 0; step < 60000u; step++) {
        char f[200];
        const uint32_t r = rnd();
        if (r % 7u == 0u) {
            snprintf(f, sizeof f, "%s", garbage[(r >> 8) % (sizeof garbage / sizeof garbage[0])]);
        } else if (r % 7u == 1u) {
            for (size_t i = 0; i < 40; i++)
                f[i] = (char)(rnd() % 255u + 1u);
            f[40] = '\0';
        } else {
            frame_dev(f, sizeof f, codes[(r >> 8) % (sizeof codes / sizeof codes[0])], online[(r >> 20) % 3u]);
        }
        const size_t len = strlen(f);
        size_t at = 0;
        while (at < len) {
            size_t piece = 1u + (rnd() % 17u);
            if (piece > len - at)
                piece = len - at;
            m12w_printer_feed((const uint8_t *)f + at, piece, &p);
            at += piece;
        }
        g_now += (long long)(rnd() % 900u);
        if (rnd() % 5u == 0u)
            m12w_printer_feed(NULL, 0, &p);
    }
    m12w_printer_finish(&p);
    const char *out = cap_end();
    CHECK(strlen(out) < OUT_MAX - 1u);
    CHECK(state_lines_balanced(out, 1));
    CHECK(p.lines <= M12W_PRINTER_LINES_MAX);
    CHECK(count_lines_with(out, "STATE:") + count_lines_with(out, "INFO:") <= M12W_PRINTER_LINES_MAX + 2u);
    CHECK_EQ(count_lines(out), count_lines_with(out, "STATE: ") + count_lines_with(out, "INFO:") + count_lines_with(out, "DEBUG: "));

    /* chaque message INFO: est un texte constant de la table, pour un des codes joués, avec ou sans « (code N) » */
    int all_known = 1;
    for (const char *line = out; *line != '\0';) {
        const char *nl = strchr(line, '\n');
        if (strncmp(line, "INFO: ", 6) == 0) {
            char text[256];
            const size_t len = (size_t)(nl - (line + 6));
            memcpy(text, line + 6, len < sizeof text ? len : sizeof text - 1u);
            text[len < sizeof text ? len : sizeof text - 1u] = '\0';
            int found = 0;
            for (size_t c = 0; c < sizeof codes / sizeof codes[0] && !found; c++)
                for (unsigned o = 0; o < 3u && !found; o++) {
                    const m12w_state st = m12w_state_lookup(codes[c], o == 0 ? M12W_USTATUS_ONLINE_TRUE
                                                                         : o == 1 ? M12W_USTATUS_ONLINE_FALSE
                                                                                  : M12W_USTATUS_ONLINE_UNKNOWN,
                                                            M12W_LANG_EN);
                    if (st.reason == NULL || st.text == NULL)
                        continue;
                    char want[256];
                    if (st.known)
                        snprintf(want, sizeof want, "%s", st.text);
                    else
                        snprintf(want, sizeof want, "%s (code %u)", st.text, st.code);
                    found = strcmp(want, text) == 0;
                }
            if (!found) {
                fprintf(stderr, "INFO: inattendu : %s\n", text);
                all_known = 0;
            }
        }
        line = nl + 1;
    }
    CHECK(all_known);
}

/* ---------------------------------------------------------------- bords trouvés par la mutation */

static long long g_step;
static long long step_clock(void *ctx)
{
    (void)ctx;
    const long long v = g_now;
    g_now += g_step; /* l'heure passe ENTRE deux lectures de l'horloge : ce que la vraie horloge fait pendant un traitement */
    return v;
}

static void clock_and_pending_edges(void)
{
    m12w_printer p;
    char got[4096];

    /* L'horloge par défaut est la monotone d'emit.c : elle avance (sinon l'anti-rebond ne s'écoulerait jamais). */
    const m12w_durations d = dur_with_debounce(500);
    m12w_printer_init_with(&p, &d, M12W_LANG_EN, NULL, NULL);
    CHECK(p.clock != NULL);
    const long long a = p.clock(p.clock_ctx);
    usleep(40 * 1000);
    const long long b = p.clock(p.clock_ctx);
    CHECK(b - a >= 30 && b - a < 2000);

    /* pose() est une écriture comme une autre pour l'anti-rebond : un état qui la suit de près est DIFFÉRÉ. */
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    CHECK_EQ(m12w_printer_pose(&p, "aa"), 0);
    g_now = 1100;
    feed_dev(&p, 41102, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("après pose()", got, "STATE: +aa-error\n");
    CHECK_EQ(p.stats.deferred, 1);
    cap_begin();
    g_now = 1500;
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("tick après pose()", got, "STATE: +media-needed-error\nINFO: " EN_41102 "\n");

    /* Retirer à la main la raison AFFICHÉE : le même état annoncé de nouveau la REPOSE (shown ne la décrit plus). */
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    m12w_printer_retract(&p, "media-needed");
    g_now = 2000;
    feed_dev(&p, 41102, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("retrait puis réannonce", got,
              "STATE: +media-needed-error\nINFO: " EN_41102 "\nSTATE: -media-needed-error\nINFO:\n"
              "STATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.nposed, 1);

    /* Un changement différé que NOTRE écriture directe a dépassé est oublié, pas écrit plus tard à contretemps : A à 1000, B
     * différé à 1200, puis C arrive quand le délai vient de s'écouler pendant le traitement même (l'horloge avance de 100 à
     * chaque lecture) : C s'écrit, B ne revient jamais. */
    g_step = 0;
    g_now = 1000;
    const m12w_durations d5 = dur_with_debounce(500);
    m12w_printer_init_with(&p, &d5, M12W_LANG_EN, step_clock, NULL);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 1200;
    feed_dev(&p, 40021, "FALSE");
    CHECK_EQ(p.has_pending, 1);
    g_now = 1450;
    g_step = 100;
    feed_dev(&p, 42000, "FALSE");
    g_step = 0;
    g_now = 9000;
    m12w_printer_tick(&p);
    m12w_printer_tick(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(count_lines_with(got, "STATE: +cover-open"), 0);
    CHECK_EQ(count_lines_with(got, "STATE: +media-jam-error"), 1);
    CHECK_EQ(count_lines_with(got, "STATE: "), 3); /* +media-needed, -media-needed, +media-jam */
    CHECK_EQ(p.has_pending, 0);
}

/* Pose les raisons données à la main, sans que leurs lignes aillent sur la vraie stderr du banc. */
static void pose_quiet(m12w_printer *p, const char *const *names, unsigned n)
{
    int bad = 0;
    cap_begin();
    for (unsigned i = 0; i < n; i++)
        bad += m12w_printer_pose(p, names[i]) != 0; /* les CHECK après cap_end : leurs messages iraient dans la capture */
    const unsigned written = count_lines_with(cap_end(), "STATE: +");
    CHECK_EQ(bad, 0);
    CHECK_EQ(written, n);
}

static void table_full_through_events(void)
{
    m12w_printer p;
    char got[4096];
    static const char *const seven[] = {"aa", "bb", "cc", "dd", "ee", "ff", "gg"};

    /* 7 posées à la main + 1 par un état : le tableau est plein ; un AUTRE état remplace celui-là, sa place est libérée avant. */
    g_now = 0;
    mk(&p, M12W_LANG_EN);
    pose_quiet(&p, seven, 7);
    g_now = 1000;
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    CHECK_EQ(p.nposed, 8);
    g_now = 2000;
    feed_dev(&p, 40021, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("remplacement à tableau plein", got,
              "STATE: +media-needed-error\nINFO: " EN_41102 "\n"
              "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n");
    CHECK_EQ(p.nposed, 8);
    CHECK_EQ(p.stats.refused, 0);

    /* Tableau plein de huit raisons à la main dont celle de l'état : l'état n'a pas besoin d'une place de plus, son texte
     * s'affiche et aucune ligne STATE: n'est écrite (la raison l'est déjà). */
    g_now = 0;
    mk(&p, M12W_LANG_EN);
    static const char *const cover_and_seven[] = {"cover-open", "aa", "bb", "cc", "dd", "ee", "ff", "gg"};
    pose_quiet(&p, cover_and_seven, 8);
    g_now = 1000;
    cap_begin();
    feed_dev(&p, 40021, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("raison déjà posée", got, "INFO: The printer cover is open: close it.\n");
    CHECK_EQ(p.nposed, 8);
    CHECK_EQ(p.stats.refused, 0);

    /* Tableau plein de huit raisons à la main, état d'une neuvième : REFUSÉ en entier (ni STATE: ni INFO:), une ligne DEBUG,
     * rien ne déborde du tableau ; une place libérée, le même état s'affiche à l'annonce suivante. */
    g_now = 0;
    mk(&p, M12W_LANG_EN);
    static const char *const eight[] = {"aa", "bb", "cc", "dd", "ee", "ff", "gg", "hh"};
    pose_quiet(&p, eight, 8);
    g_now = 1000;
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now = 2000;
    feed_dev(&p, 41102, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("refus", got, "DEBUG: raison d'état refusée : trop de raisons posées à la fois\n");
    CHECK_EQ(p.stats.refused, 2);
    CHECK_EQ(p.nposed, 8);
    CHECK_EQ(p.shown.active, 0);
    cap_begin();
    m12w_printer_retract(&p, "aa");
    g_now = 3000;
    feed_dev(&p, 41102, "FALSE");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("place libérée", got, "STATE: -aa-error\nSTATE: +media-needed-error\nINFO: " EN_41102 "\n");
    CHECK_EQ(p.nposed, 8);
    cap_begin();
    m12w_printer_finish(&p);
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(count_lines_with(got, "STATE: -"), 8);
    CHECK_EQ(count_lines_with(got, "INFO:"), 1);
    CHECK_EQ(p.nposed, 0);
}

/* ---------------------------------------------------------------- l'enregistreur (src/log.c) : les lignes que cupsd lit */

/* ---------------------------------------------------------------- (c) la sonde et l'attente d'intervention */

#define TOK "1a2b-3c4d5e6f-0"
#define ECHO_OURS "@PJL ECHO " TOK "\r\n\f"
#define ECHO_STALE "@PJL ECHO 1a2b-3c4d5e6f-1\r\n\f"
#define ECHO_OURS_LINE ECHO_OURS
#define ECHO_STALE_LINE ECHO_STALE

/* Une pompe SCRIPTÉE et une horloge factice : aucune attente n'est réelle. Le script dit à quel instant (ms) arrivent quels octets
 * (ou que le canal se ferme) ; la pompe avance l'horloge de la durée demandée, ou jusqu'à la prochaine arrivée si elle tombe
 * avant. Elle compte ses appels, vérifie que chaque délai demandé est dans [1, M12W_WAIT_STEP_MS] (jamais d'attente sans borne)
 * et coupe tout emballement (un test qui boucle échoue au lieu de pendre). */
typedef struct {
    long long at;
    const char *bytes; /* NULL : le canal se ferme */
    size_t n;
} arrival;

static struct {
    const arrival *script;
    size_t nscript, next;
    unsigned calls, bad_wait, zero_waits;
    int overrun;
    long long stop_at;            /* > 0 : l'arrêt est demandé dès que l'horloge l'atteint */
    long long base;               /* l'horloge au PREMIER appel de la pompe : les dates du script en sont relatives */
    long long len_before_soft;    /* octets de stderr à l'entrée de la dernière attente avant l'instant `watch_at` */
    long long len_after_soft;     /* ... et à l'entrée de la première attente à partir de cet instant */
    long long watch_at;
    int seen_after;
} g_pump;

static long long stderr_len(void)
{
    fflush(stderr);
    return (long long)lseek(STDERR_FILENO, 0, SEEK_CUR);
}

static void pump_reset(const arrival *script, size_t n)
{
    memset(&g_pump, 0, sizeof g_pump);
    g_pump.script = script;
    g_pump.nscript = n;
    g_pump.base = -1;
}

static int fake_pump(void *ctx, int timeout_ms)
{
    m12w_printer *p = ctx;
    g_pump.calls++;
    if (g_pump.base < 0)
        g_pump.base = g_now;
    if (timeout_ms == 0)
        g_pump.zero_waits++; /* le rafraîchissement d'une frontière : un tour qui ne dort pas */
    else if (timeout_ms < 1 || timeout_ms > M12W_WAIT_STEP_MS)
        g_pump.bad_wait++;
    if (g_pump.watch_at > 0) {
        if (g_now < g_pump.watch_at)
            g_pump.len_before_soft = stderr_len();
        else if (!g_pump.seen_after) {
            g_pump.seen_after = 1;
            g_pump.len_after_soft = stderr_len();
        }
    }
    if (g_pump.calls > 3000000u) {
        g_pump.overrun = 1;
        return -1;
    }
    const long long until = g_now + timeout_ms;
    if (g_pump.next < g_pump.nscript && g_pump.base + g_pump.script[g_pump.next].at <= until) {
        const arrival *a = &g_pump.script[g_pump.next++];
        if (g_pump.base + a->at > g_now)
            g_now = g_pump.base + a->at;
        if (a->bytes == NULL)
            return -1;
        m12w_printer_feed((const uint8_t *)a->bytes, a->n, p);
        return 1;
    }
    g_now = until;
    m12w_printer_feed(NULL, 0, p); /* le temps a passé : un changement différé dont l'heure est venue s'écrit */
    return 0;
}

/* Une pompe qui nourrit l'imprimante PUIS annonce la fin du canal dans le même appel (un contrat que le vrai `m12w_emit_pump`
 * ne produit pas aujourd'hui, mais que la sonde ne doit pas supposer : elle relit la réponse avant de conclure à la fermeture). */
static int g_other_on_close;
static int feed_then_close_pump(void *ctx, int timeout_ms)
{
    (void)timeout_ms;
    const char *f = g_other_on_close ? ECHO_STALE_LINE : ECHO_OURS_LINE;
    m12w_printer_feed((const uint8_t *)f, strlen(f), ctx);
    return -1;
}

static int fake_stop(void)
{
    return g_pump.stop_at > 0 && g_now >= g_pump.stop_at;
}


#define ARR(at, str) {(at), (str), sizeof(str) - 1u}
#define ARR_CLOSE(at) {(at), NULL, 0}

static const char *const SOFT_LINE = "INFO: l'imprimante ne répond pas encore : attente de sa réponse (au plus 45 s)\n";
static const char *const HARD_LINE = "ERROR: l'imprimante ne répond pas (aucune réponse en 45 s) : vérifiez qu'elle est allumée et reliée à ce Mac, "
                                     "éteignez-la puis rallumez-la, puis relancez l'impression\n";

/* Un m12w_printer armé du jeton de banc, aux durées par défaut (soft 5 s, hard 45 s, intervention 10 minutes, rebond 500 ms). */
static void mk_probe(m12w_printer *p)
{
    mk(p, M12W_LANG_EN);
    CHECK_EQ(m12w_printer_set_token(p, TOK), 0);
    g_now = 1000000; /* un instant quelconque : seules les différences comptent */
}

static void tokens(void)
{
    m12w_printer p;
    mk(&p, M12W_LANG_EN);
    CHECK(p.proof_echo == M12W_PROBE_BY_ECHO);
    CHECK(m12w_printer_token(&p) == NULL); /* rien d'armé : aucune ligne d'écho à écrire */

    /* le jeton généré : [0-9a-f-], 1 à 40 octets, différent à chaque armement */
    char seen[8][M12W_ECHO_TOKEN_MAX + 1u];
    for (int i = 0; i < 8; i++) {
        m12w_printer_arm(&p);
        const char *t = m12w_printer_token(&p);
        CHECK(t != NULL);
        if (t == NULL)
            continue;
        const size_t n = strlen(t);
        CHECK(n >= 1 && n <= M12W_ECHO_TOKEN_MAX);
        for (size_t k = 0; k < n; k++)
            CHECK((t[k] >= '0' && t[k] <= '9') || (t[k] >= 'a' && t[k] <= 'f') || t[k] == '-');
        snprintf(seen[i], sizeof seen[i], "%s", t);
        for (int j = 0; j < i; j++)
            CHECK(strcmp(seen[i], seen[j]) != 0);
        CHECK_EQ(p.echo_seen, 0);
    }
    /* il commence par le pid : deux processus voisins ne s'écrasent pas */
    char pid[32];
    snprintf(pid, sizeof pid, "%x-", (unsigned)getpid());
    CHECK(strncmp(m12w_printer_token(&p), pid, strlen(pid)) == 0);

    /* la preuve par trame : aucun jeton, rien d'armé */
    m12w_printer q;
    mk(&q, M12W_LANG_EN);
    q.proof_echo = 0;
    m12w_printer_arm(&q);
    CHECK(m12w_printer_token(&q) == NULL);
    CHECK_EQ(q.token_set, 0);
    /* ... et même un jeton posé à la main ne ressort pas : c'est `token()` qui dit à l'émetteur s'il y a une ligne d'écho à
     * écrire, et en mode trame il n'y en a aucune */
    CHECK_EQ(m12w_printer_set_token(&q, "ab-1"), 0);
    CHECK(m12w_printer_token(&q) == NULL);

    /* set_token : la forme exacte, rien d'autre */
    mk(&p, M12W_LANG_EN);
    char forty[M12W_ECHO_TOKEN_MAX + 2u];
    memset(forty, 'a', sizeof forty);
    forty[M12W_ECHO_TOKEN_MAX] = '\0';
    CHECK_EQ(m12w_printer_set_token(&p, forty), 0);
    forty[M12W_ECHO_TOKEN_MAX] = 'a';
    forty[M12W_ECHO_TOKEN_MAX + 1u] = '\0';
    CHECK_EQ(m12w_printer_set_token(&p, forty), -1); /* 41 octets */
    CHECK(strlen(m12w_printer_token(&p)) == M12W_ECHO_TOKEN_MAX); /* un refus laisse l'ancien jeton */
    static const char *const BAD[] = {"", "a b", "a\r\nb", "a\"b", "é", "a;b", "a.b", "a/b", "@PJL", "a\tb"};
    for (size_t i = 0; i < sizeof BAD / sizeof BAD[0]; i++)
        CHECK_EQ(m12w_printer_set_token(&p, BAD[i]), -1);
    CHECK_EQ(m12w_printer_set_token(&p, NULL), -1);
    CHECK_EQ(m12w_printer_set_token(&p, "Abc_9-Z"), 0);
    CHECK_EQ(m12w_printer_set_token(&p, "m12w-jeton-0001"), 0);
    CHECK_EQ(m12w_printer_set_token(&p, "x"), 0);

    /* un nouveau jeton oublie la réponse déjà vue */
    feed_str(&p, "@PJL ECHO x\r\n\f");
    CHECK_EQ(p.echo_seen, 1);
    CHECK_EQ(m12w_printer_set_token(&p, "y"), 0);
    CHECK_EQ(p.echo_seen, 0);
}

/* La capture RÉELLE : l'écho de « m12w-jeton-0001 » précédé d'un PAGECOUNT périmé, d'un bloc et un octet à la fois. */
static void echo_real_capture(void)
{
    uint8_t cap[256];
    const size_t n = read_fixture("echo-jeton-avec-pagecount-perime.bin", cap, sizeof cap);
    CHECK_EQ(n, 55);
    m12w_printer p;
    for (int mode = 0; mode < 3; mode++) {
        mk(&p, M12W_LANG_EN);
        CHECK_EQ(m12w_printer_set_token(&p, "m12w-jeton-0001"), 0);
        cap_begin();
        if (mode == 0) {
            m12w_printer_feed(cap, n, &p);
        } else {
            for (size_t i = 0; i < n; i++)
                m12w_printer_feed(cap + i, 1, &p);
        }
        const char *out = cap_end();
        CHECK_STR("l'écho ne dit rien d'un état", out, "");
        CHECK_EQ(p.echo_seen, 1);
        CHECK_EQ(p.echo_other, 0);
        CHECK_EQ(p.frame_seen, 0); /* l'écho n'est pas une trame d'état */
        CHECK_EQ(p.att_cls, M12W_STATE_INFO);
    }
    /* un autre jeton : la même capture est une réponse périmée */
    mk(&p, M12W_LANG_EN);
    CHECK_EQ(m12w_printer_set_token(&p, "m12w-jeton-0002"), 0);
    m12w_printer_feed(cap, n, &p);
    CHECK_EQ(p.echo_seen, 0);
    CHECK_EQ(p.echo_other, 1);
    /* aucun jeton armé : rien ne passe pour une réponse */
    mk(&p, M12W_LANG_EN);
    m12w_printer_feed(cap, n, &p);
    CHECK_EQ(p.echo_seen, 0);
    CHECK_EQ(p.echo_other, 1);
}

static void probe_answers(void)
{
    m12w_printer p;
    static const arrival A[] = {ARR(80, ECHO_OURS)};
    mk_probe(&p);
    pump_reset(A, 1);
    cap_begin();
    const long long t0 = g_now;
    const m12w_probe_result r = m12w_printer_probe(&p, fake_pump, &p, fake_stop);
    const long long took = g_now - t0;
    const char *out = cap_end();
    CHECK_EQ(r, M12W_PROBE_ANSWERED);
    CHECK_EQ(took, 80);
    CHECK_STR("une réponse rapide ne dit rien", out, "");
    CHECK_EQ(g_pump.bad_wait, 0);
    CHECK_EQ(p.echo_seen, 1);

    /* la réponse est arrivée PENDANT l'écriture du préambule, avant que la sonde ne commence : aucune attente */
    mk_probe(&p);
    pump_reset(NULL, 0);
    feed_str(&p, ECHO_OURS);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    out = cap_end();
    CHECK_STR("déjà répondu", out, "");
    CHECK_EQ(g_pump.calls, 0);

    /* la réponse arrive lentement, après le message « ne répond pas encore » : il est effacé */
    static const arrival SLOW[] = {ARR(7000, ECHO_OURS)};
    mk_probe(&p);
    pump_reset(SLOW, 1);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    out = cap_end();
    char want[512];
    snprintf(want, sizeof want, "%sINFO:\n", SOFT_LINE);
    CHECK_STR("lente : INFO puis effacé", out, want);
    CHECK_EQ(p.info_set, 0);
    CHECK_EQ(p.probe_info, 0);

    /* à 4999 ms : pas encore de message ; à 5000 : le message ; la réponse à 5001 l'efface */
    static const arrival EDGE[] = {ARR(4999, ECHO_OURS)};
    mk_probe(&p);
    pump_reset(EDGE, 1);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    out = cap_end();
    CHECK_STR("juste avant le seuil doux", out, "");
}

static void probe_mute(void)
{
    m12w_printer p;
    mk_probe(&p);
    pump_reset(NULL, 0);
    g_pump.watch_at = g_now + 5000;
    cap_begin();
    const long long t0 = g_now;
    const m12w_probe_result r = m12w_printer_probe(&p, fake_pump, &p, fake_stop);
    const long long took = g_now - t0;
    const long long len_before = g_pump.len_before_soft, len_after = g_pump.len_after_soft;
    const char *out = cap_end();
    CHECK_EQ(r, M12W_PROBE_SILENT);
    CHECK_EQ(took, 45000);
    char want[1024];
    snprintf(want, sizeof want, "%s%s", SOFT_LINE, HARD_LINE);
    CHECK_STR("muette : un INFO doux puis une ERROR", out, want);
    CHECK_EQ(count_lines_with(out, "INFO:"), 1);
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    CHECK_EQ(count_lines_with(out, "STATE:"), 0);
    CHECK_EQ(g_pump.bad_wait, 0);
    CHECK_EQ(g_pump.overrun, 0);
    CHECK_EQ(len_before, 0);                              /* rien n'est écrit avant 5000 ms */
    CHECK_EQ(len_after, (long long)strlen(SOFT_LINE));    /* le message doux est écrit à 5000 ms, pas plus tard */
    CHECK(g_pump.calls >= 45000 / M12W_WAIT_STEP_MS);     /* par pas bornés, pas d'un seul bloc de 45 s */
    CHECK(p.probe_info == 1);
    cap_begin();
    m12w_printer_finish(&p);
    CHECK_STR("finish efface le message doux", cap_end(), "INFO:\n"); /* l'ERROR n'est pas un message d'état : rien d'autre à retirer */
    CHECK_EQ(p.info_set, 0);

    /* le plafond de lignes retient le message doux comme tout le reste (jamais l'ERROR : elle dit pourquoi on sort) */
    mk_probe(&p);
    p.lines = M12W_PRINTER_LINES_MAX;
    pump_reset(NULL, 0);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "INFO:"), 0);
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    CHECK_EQ(p.info_set, 0);
    CHECK_EQ(p.probe_info, 0);

    /* les durées sont celles du printer, pas des constantes de la sonde */
    m12w_durations d = dur_with_debounce(500);
    d.ms[M12W_T_PROBE_SOFT_MS] = 300;
    d.ms[M12W_T_PROBE_MS] = 1000;
    m12w_printer_init_with(&p, &d, M12W_LANG_EN, fake_clock, NULL);
    CHECK_EQ(m12w_printer_set_token(&p, TOK), 0);
    pump_reset(NULL, 0);
    g_now = 5000;
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    out = cap_end();
    CHECK_EQ(g_now, 6000);
    CHECK_STR("durées courtes",
              out,
              "INFO: l'imprimante ne répond pas encore : attente de sa réponse (au plus 1 s)\n"
              "ERROR: l'imprimante ne répond pas (aucune réponse en 1 s) : vérifiez qu'elle est allumée et reliée à ce Mac, "
              "éteignez-la puis rallumez-la, puis relancez l'impression\n");

    /* seuil doux >= seuil dur : l'erreur seule, pas de message doux qui précède de zéro seconde */
    d.ms[M12W_T_PROBE_SOFT_MS] = 2000;
    d.ms[M12W_T_PROBE_MS] = 1000;
    m12w_printer_init_with(&p, &d, M12W_LANG_EN, fake_clock, NULL);
    CHECK_EQ(m12w_printer_set_token(&p, TOK), 0);
    pump_reset(NULL, 0);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "INFO:"), 0);
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);

    /* le plancher : 50 ms partout */
    d = dur_with_debounce(500);
    d.ms[M12W_T_PROBE_SOFT_MS] = M12W_T_FLOOR_MS;
    d.ms[M12W_T_PROBE_MS] = M12W_T_FLOOR_MS;
    m12w_printer_init_with(&p, &d, M12W_LANG_EN, fake_clock, NULL);
    CHECK_EQ(m12w_printer_set_token(&p, TOK), 0);
    pump_reset(NULL, 0);
    g_now = 0;
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    (void)cap_end();
    CHECK_EQ(g_now, M12W_T_FLOOR_MS);
    CHECK_EQ(g_pump.bad_wait, 0);
}

/* L'échéance dure ne bouge pas : la réponse qui la précède d'une ms passe, celle qui la suit est trop tard. */
/* Le message doux est REMPLACÉ par un INFO d'état (l'imprimante parle avant de répondre à l'écho) : la réponse à l'écho ne doit
 * pas effacer, en croyant retirer son message doux, le texte d'état qui a pris sa place. */
static void probe_soft_info_replaced_by_state(void)
{
    m12w_printer p;
    static const arrival A[] = {
        ARR(6000, "@PJL USTATUS DEVICE\r\nCODE=41102\r\nDISPLAY=\"x\"\r\nONLINE=FALSE\r\n\f"),
        ARR(8000, ECHO_OURS),
    };
    mk_probe(&p);
    pump_reset(A, 2);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    const char *out = cap_end();
    CHECK(strncmp(out, SOFT_LINE, strlen(SOFT_LINE)) == 0);
    CHECK_EQ(count_lines_with(out, "STATE: +media-needed"), 1);
    CHECK_EQ(count_lines_with(out, "INFO:"), 2); /* le doux, puis le texte d'état : aucun INFO: vide à la réponse */
    CHECK(strstr(out, "INFO:\n") == NULL);
    CHECK_EQ(p.probe_info, 0);
    CHECK_EQ(p.info_set, 1);
    cap_begin();
    m12w_printer_finish(&p);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "STATE: -media-needed"), 1);
    CHECK(strstr(out, "INFO:\n") != NULL); /* finish retire le texte d'état : c'est lui qui efface, une seule fois */
}

/* Trouvé par le fuzz du printer (fuzz_printer, graine 1, cas 32444). Quand le plafond de lignes refuse l'effacement du message
 * doux, le message RESTE affiché : le drapeau « c'est notre message doux » doit donc rester levé (il ne dit rien de plus que la
 * vérité), et le retrait final, lui, passe le plafond et l'efface. Avant, le drapeau tombait avant que l'effacement soit permis :
 * le filtre croyait avoir retiré un texte qui était toujours à l'écran. Aucun octet du fil ne change ; c'est l'état interne qui
 * mentait. */
static void probe_soft_message_kept_by_the_cap_stays_ours(void)
{
    m12w_printer p;
    const char *out;

    /* (a) la réponse arrive lente, mais il ne reste qu'une ligne sous le plafond : le doux la prend, l'effacement ne passe pas */
    static const arrival SLOW[] = {ARR(7000, ECHO_OURS)};
    mk_probe(&p);
    p.lines = M12W_PRINTER_LINES_MAX - 1u;
    pump_reset(SLOW, 1);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "INFO: l'imprimante ne répond pas encore"), 1);
    CHECK_EQ(count_lines_with(out, "INFO:\n"), 0);       /* l'effacement est retenu par le plafond */
    CHECK_EQ(count_lines_with(out, "DEBUG: plafond"), 1); /* ... et la ligne DEBUG le dit, une fois */
    CHECK_EQ(p.lines, M12W_PRINTER_LINES_MAX);
    CHECK_EQ(p.info_set, 1);   /* le texte est toujours à l'écran */
    CHECK_EQ(p.probe_info, 1); /* ... et c'est toujours notre message doux */
    cap_begin();
    m12w_printer_finish(&p);
    out = cap_end();
    CHECK_STR("le retrait final passe le plafond", out, "INFO:\n");
    CHECK_EQ(p.info_set, 0);

    /* (b) la forme trouvée par le fuzz : une première sonde muette laisse le message doux (et l'ERROR) ; la seconde sonde, qui
     * trouve le canal fermé, veut l'effacer et le plafond le retient (le drapeau n'est pas retombé pour autant) */
    mk_probe(&p);
    p.lines = M12W_PRINTER_LINES_MAX - 1u;
    pump_reset(NULL, 0);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "INFO: l'imprimante ne répond pas encore"), 1);
    CHECK_EQ(p.probe_info, 1);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, NULL, NULL, NULL), M12W_PROBE_CLOSED);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "INFO:\n"), 0);
    CHECK_EQ(p.info_set, 1);
    CHECK_EQ(p.probe_info, 1);

    /* (c) sans plafond en cause, rien ne change : l'effacement passe et le drapeau retombe avec lui */
    mk_probe(&p);
    pump_reset(SLOW, 1);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "INFO:\n"), 1);
    CHECK_EQ(p.info_set, 0);
    CHECK_EQ(p.probe_info, 0);
}

/* Le retrait public de la raison AFFICHÉE emporte aussi le texte qui l'accompagnait : avant, `STATE: -raison` partait et le message
 * INFO: restait à l'écran sans aucun état derrière (relevé par fuzz_printer ; le filtre n'appelle pas retract, mais l'interface le
 * permet). Une raison qui n'est pas celle de l'affichage ne touche pas au message. Sous le plafond, l'effacement est une ligne comme
 * une autre : refusé, le texte reste et les drapeaux le disent encore (finish l'efface). */
static void retract_clears_the_info_of_the_shown_reason(void)
{
    m12w_printer p;
    char got[512];

    /* (a) l'état est affiché avec son texte ; le retrait écrit STATE: - puis INFO: vide, une fois, et c'est compté */
    g_now = 1000;
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    (void)cap_end();
    CHECK_EQ(p.info_set, 1);
    const unsigned lines_a = p.lines;
    cap_begin();
    m12w_printer_retract(&p, "media-needed");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("(a) retrait de la raison affichée", got, "STATE: -media-needed-error\nINFO:\n");
    CHECK_EQ(p.info_set, 0);
    CHECK_EQ(p.shown.active, 0);
    CHECK_EQ(p.lines, lines_a + 1u);
    cap_begin();
    m12w_printer_retract(&p, "media-needed"); /* une seconde fois : plus rien à retirer, plus rien à écrire */
    m12w_printer_finish(&p);
    CHECK_STR("(a) ni second retrait ni finish n'ont plus rien à dire", cap_end(), "");

    /* (b) une AUTRE raison (posée par le banc) : le message de l'état affiché reste */
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    CHECK_EQ(m12w_printer_pose(&p, "aa"), 0);
    (void)cap_end();
    cap_begin();
    m12w_printer_retract(&p, "aa");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("(b) une autre raison", got, "STATE: -aa-error\n");
    CHECK_EQ(p.info_set, 1);
    CHECK_EQ(p.shown.active, 1);

    /* (c) le message « ne répond pas encore » est AFFICHÉ par-dessus l'état (sonde muette lancée après l'état) : le retrait l'efface
     * aussi, et le drapeau retombe avec lui */
    mk_probe(&p);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    pump_reset(NULL, 0);
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    (void)cap_end();
    CHECK_EQ(p.probe_info, 1);
    CHECK_EQ(p.shown.active, 1);
    cap_begin();
    m12w_printer_retract(&p, "media-needed");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("(c) le message doux par-dessus l'état", got, "STATE: -media-needed-error\nINFO:\n");
    CHECK_EQ(p.info_set, 0);
    CHECK_EQ(p.probe_info, 0);

    /* (d) à une ligne du plafond l'effacement passe (199 -> 200) ; au plafond, STATE: - passe (un retrait ne se refuse jamais) mais
     * l'effacement du texte est refusé : DEBUG une fois, le texte et ses drapeaux restent, finish l'efface */
    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    (void)cap_end();
    p.lines = M12W_PRINTER_LINES_MAX - 1u;
    cap_begin();
    m12w_printer_retract(&p, "media-needed");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_STR("(d) une ligne sous le plafond", got, "STATE: -media-needed-error\nINFO:\n");
    CHECK_EQ(p.lines, M12W_PRINTER_LINES_MAX);
    CHECK_EQ(p.info_set, 0);

    mk(&p, M12W_LANG_EN);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    (void)cap_end();
    p.lines = M12W_PRINTER_LINES_MAX;
    p.probe_info = 1; /* le texte affiché est le message doux : le drapeau doit survivre au refus comme le texte */
    cap_begin();
    m12w_printer_retract(&p, "media-needed");
    snprintf(got, sizeof got, "%s", cap_end());
    CHECK_EQ(count_lines_with(got, "STATE: -media-needed-error"), 1);
    CHECK_EQ(count_lines_with(got, "INFO:"), 0);
    CHECK_EQ(count_lines_with(got, "DEBUG: plafond"), 1);
    CHECK_EQ(p.lines, M12W_PRINTER_LINES_MAX);
    CHECK_EQ(p.info_set, 1);
    CHECK_EQ(p.probe_info, 1);
    CHECK_EQ(p.shown.active, 0);
    cap_begin();
    m12w_printer_finish(&p);
    CHECK_STR("(d) finish efface ce que le plafond a retenu", cap_end(), "INFO:\n");
    CHECK_EQ(p.info_set, 0);
}

static void probe_deadline_edges(void)
{
    m12w_printer p;
    static const arrival JUST_BEFORE[] = {ARR(44999, ECHO_OURS)};
    static const arrival AT[] = {ARR(45000, ECHO_OURS)};
    static const arrival JUST_AFTER[] = {ARR(45001, ECHO_OURS)};
    static const arrival LATE[] = {ARR(60000, ECHO_OURS)};
    const struct {
        const arrival *a;
        m12w_probe_result want;
    } C[] = {{JUST_BEFORE, M12W_PROBE_ANSWERED}, {AT, M12W_PROBE_ANSWERED}, {JUST_AFTER, M12W_PROBE_SILENT}, {LATE, M12W_PROBE_SILENT}};
    for (size_t i = 0; i < sizeof C / sizeof C[0]; i++) {
        mk_probe(&p);
        pump_reset(C[i].a, 1);
        cap_begin();
        const long long t0 = g_now;
        const m12w_probe_result r = m12w_printer_probe(&p, fake_pump, &p, fake_stop);
        const long long took = g_now - t0;
        const char *out = cap_end();
        CHECK_EQ(r, C[i].want);
        if (C[i].want == M12W_PROBE_SILENT) {
            CHECK_EQ(took, 45000);
            CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
            CHECK_EQ(p.echo_seen, 0); /* la réponse tardive n'a même pas été lue */
        } else {
            CHECK_EQ(count_lines_with(out, "ERROR:"), 0);
        }
    }
}

static void probe_chatty_and_stale(void)
{
    m12w_printer p;
    /* Un canal BAVARD : une trame d'état toutes les 10 ms et l'écho d'un AUTRE travail toutes les 30 ms, pendant plus que
     * l'échéance. Aucune de ces arrivées ne repousse l'échéance ni ne vaut réponse. */
    static arrival chatter[12000];
    size_t n = 0;
    for (long long t = 10; n + 2 < 12000 && t <= 70000; t += 10) {
        chatter[n++] = (arrival)ARR(t, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"x\"\r\nONLINE=TRUE\r\n\f");
        if (t % 30 == 0)
            chatter[n++] = (arrival)ARR(t, ECHO_STALE);
    }
    mk_probe(&p);
    pump_reset(chatter, n);
    cap_begin();
    const long long t0 = g_now;
    const m12w_probe_result r = m12w_printer_probe(&p, fake_pump, &p, fake_stop);
    const long long took = g_now - t0;
    const char *out = cap_end();
    CHECK_EQ(r, M12W_PROBE_SILENT);
    CHECK(took >= 45000 && took <= 45010);
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    CHECK_EQ(count_lines_with(out, "INFO: l'imprimante ne répond pas encore"), 1);
    CHECK_EQ(p.echo_seen, 0);
    CHECK(p.echo_other > 1000);
    CHECK_EQ(p.frame_seen, 1); /* des trames d'état sont venues : en mode écho, elles ne prouvent rien */
    CHECK_EQ(g_pump.overrun, 0);

    /* l'écho d'un AUTRE jeton ne sauve pas la sonde, quelle que soit sa ressemblance avec le nôtre ; le bon passe */
    static const arrival NEAR[] = {
        ARR(100, "@PJL ECHO 1a2b-3c4d5e6f-00\r\n\f"), /* le nôtre plus un caractère */
        ARR(200, "@PJL ECHO 1a2b-3c4d5e6f-\r\n\f"),   /* le nôtre moins un caractère */
        ARR(300, "@PJL ECHO 1A2B-3C4D5E6F-0\r\n\f"),  /* la casse change le jeton */
        ARR(400, "@PJL ECHO 1a2b-3c4d5e6f-0x\r\n\f"),
        ARR(500, "@PJL ECHO a1a2b-3c4d5e6f-0\r\n\f"),
        ARR(600, "@PJL ECHO\r\n\f"),
        ARR(700, ECHO_STALE),
        ARR(800, ECHO_OURS),
    };
    mk_probe(&p);
    pump_reset(NEAR, sizeof NEAR / sizeof NEAR[0]);
    cap_begin();
    const long long t1 = g_now;
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    CHECK_EQ(g_now - t1, 800);
    CHECK_STR("seul le bon jeton répond", cap_end(), "");
    CHECK_EQ(p.echo_other, 6); /* les six autres jetons ; « @PJL ECHO » sans jeton n'est pas un écho du tout */

    /* un INFO STATUS (et un PAGECOUNT périmé) ne répondent pas à notre écho */
    static const arrival FRAMES[] = {
        ARR(50, "@PJL INFO PAGECOUNT\r\n427\r\n\f"),
        ARR(100, "@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"Normal\"\r\nONLINE=TRUE\r\n\f"),
        ARR(150, "@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"Normal\"\r\nONLINE=TRUE\r\n\f"),
    };
    mk_probe(&p);
    pump_reset(FRAMES, 3);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    (void)cap_end();
    CHECK_EQ(p.echo_seen, 0);
}

static void probe_closed_and_stopped(void)
{
    m12w_printer p;
    /* le canal se ferme avant le seuil doux : continuer comme avant, sans rien écrire */
    static const arrival EARLY[] = {ARR_CLOSE(120)};
    mk_probe(&p);
    pump_reset(EARLY, 1);
    cap_begin();
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_CLOSED);
    const long long took = g_now - t0;
    CHECK_STR("fermé tôt", cap_end(), "");
    CHECK_EQ(took, 120);

    /* après le seuil doux : le message est effacé, ce n'est pas une panne */
    static const arrival AFTER_SOFT[] = {ARR_CLOSE(6000)};
    mk_probe(&p);
    pump_reset(AFTER_SOFT, 1);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_CLOSED);
    char want[256];
    snprintf(want, sizeof want, "%sINFO:\n", SOFT_LINE);
    CHECK_STR("fermé après le seuil doux", cap_end(), want);

    /* la réponse et la fermeture dans la même lecture : la réponse compte */
    static const arrival BOTH[] = {ARR(100, ECHO_OURS), ARR_CLOSE(100)};
    mk_probe(&p);
    pump_reset(BOTH, 2);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    CHECK_STR("réponse puis fermeture", cap_end(), "");

    /* ... et le cas le plus serré : UNE SEULE lecture qui livre la réponse et annonce la fermeture (rendre -1 après avoir
     * nourri l'imprimante) : la réponse reçue compte, c'est la relecture de la réponse à la fermeture qui la sauve */
    mk_probe(&p);
    pump_reset(NULL, 0);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, feed_then_close_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    CHECK_STR("une lecture : réponse et fermeture", cap_end(), "");
    /* témoin : la même fermeture avec la réponse d'un AUTRE jeton n'est pas une réponse */
    mk_probe(&p);
    pump_reset(NULL, 0);
    g_other_on_close = 1;
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, feed_then_close_pump, &p, fake_stop), M12W_PROBE_CLOSED);
    (void)cap_end();
    g_other_on_close = 0;

    /* pas de pompe : pas de canal */
    mk_probe(&p);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, NULL, NULL, NULL), M12W_PROBE_CLOSED);
    CHECK_STR("sans pompe", cap_end(), "");

    /* arrêt demandé : tout de suite, sans rien écrire */
    mk_probe(&p);
    pump_reset(NULL, 0);
    g_pump.stop_at = g_now; /* déjà demandé à l'entrée */
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_STOPPED);
    CHECK_STR("arrêt à l'entrée", cap_end(), "");
    CHECK_EQ(g_pump.calls, 0);

    /* arrêt en cours d'attente, avant et après le seuil doux */
    mk_probe(&p);
    pump_reset(NULL, 0);
    g_pump.stop_at = g_now + 1234;
    cap_begin();
    const long long t1 = g_now;
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_STOPPED);
    CHECK_STR("arrêt avant le seuil doux", cap_end(), "");
    CHECK(g_now - t1 >= 1234 && g_now - t1 < 1234 + M12W_WAIT_STEP_MS); /* vu au pas près */

    mk_probe(&p);
    pump_reset(NULL, 0);
    g_pump.stop_at = g_now + 8000;
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_STOPPED);
    m12w_printer_finish(&p);
    snprintf(want, sizeof want, "%sINFO:\n", SOFT_LINE);
    CHECK_STR("arrêt après le seuil doux : finish efface le message", cap_end(), want);

    /* l'arrêt qui arrive en même temps que la réponse : la réponse (vue d'abord) ne se perd pas, aucune ERROR */
    mk_probe(&p);
    pump_reset(NULL, 0);
    feed_str(&p, ECHO_OURS);
    g_pump.stop_at = g_now;
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    (void)cap_end();
}

static void probe_by_frame_fallback(void)
{
    /* La garde P5 : sans l'écho (M12W_PROBE_BY_ECHO à 0), toute trame d'état valide répond, et aucun jeton n'est à écrire. */
    m12w_printer p;
    static const arrival F[] = {ARR(40, ECHO_OURS), ARR(90, "@PJL INFO STATUS\r\nCODE=10209\r\nONLINE=TRUE\r\n\f")};
    mk(&p, M12W_LANG_EN);
    p.proof_echo = 0;
    m12w_printer_arm(&p);
    CHECK(m12w_printer_token(&p) == NULL);
    g_now = 500;
    pump_reset(F, 2);
    cap_begin();
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    CHECK_EQ(g_now - t0, 90); /* l'écho ne répond pas dans ce mode ; la trame d'état, si */
    (void)cap_end();
    CHECK_EQ(p.frame_seen, 1);

    /* et muette, elle échoue de même */
    mk(&p, M12W_LANG_EN);
    p.proof_echo = 0;
    pump_reset(NULL, 0);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_SILENT);
    (void)cap_end();
}

/* ---- l'attente d'une intervention, avant le premier octet de travail ---- */

static void attention_go(void)
{
    m12w_printer p;
    mk_probe(&p);
    pump_reset(NULL, 0);
    cap_begin();
    /* aucun état lu : on ne devine pas */
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_STR("aucun état", cap_end(), "");
    CHECK_EQ(g_pump.calls, 0);

    /* prêt (connu, ou inconnu en ligne) : on y va */
    static const unsigned READY[][2] = {{10001, 1}, {10003, 1}, {10023, 1}, {10209, 1}, {12345, 1}};
    for (size_t i = 0; i < sizeof READY / sizeof READY[0]; i++) {
        mk_probe(&p);
        pump_reset(NULL, 0);
        cap_begin();
        feed_dev(&p, READY[i][0], "TRUE");
        CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
        const char *out = cap_end();
        CHECK_EQ(count_lines_with(out, "ERROR:"), 0);
        CHECK_EQ(g_pump.calls, 0);
    }
    /* un état inconnu SANS indication de ligne : on ne devine pas non plus */
    mk_probe(&p);
    pump_reset(NULL, 0);
    cap_begin();
    feed_dev(&p, 12345, NULL);
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    (void)cap_end();
}

static void attention_waits_then_resolves(void)
{
    m12w_printer p;
    char f[160];
    /* papier absent (41102), rétabli à 3 s : la file voit la pose, puis le retrait, et le travail part */
    static const arrival A[] = {ARR(3000, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"Pret\"\r\nONLINE=TRUE\r\n\f")};
    mk_probe(&p);
    pump_reset(A, 1);
    cap_begin();
    frame_dev(f, sizeof f, 41102, "FALSE");
    feed_str(&p, f);
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    const long long took = g_now - t0;
    const char *out = cap_end();
    CHECK_EQ(took, 3000);
    CHECK_STR("papier absent puis rétabli", out,
              "STATE: +media-needed-error\nINFO: " EN_41102 "\nSTATE: -media-needed-error\nINFO:\n");
    CHECK(state_lines_balanced(out, 1));
    CHECK_EQ(g_pump.bad_wait, 0);

    /* le dernier état lu décide : [récupérable][prêt] déjà là à l'entrée, on y va sans attendre */
    mk_probe(&p);
    pump_reset(NULL, 0);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    g_now += 600;
    feed_dev(&p, 10001, "TRUE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_pump.calls, 0);
    (void)cap_end();

    /* et [prêt][récupérable] : on attend */
    static const arrival R[] = {ARR(500, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\f")};
    mk_probe(&p);
    pump_reset(R, 1);
    cap_begin();
    feed_dev(&p, 10001, "TRUE");
    g_now += 600;
    feed_dev(&p, 40021, "FALSE");
    const long long t1 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_now - t1, 500);
    out = cap_end();
    CHECK(strstr(out, "STATE: +cover-open-error\n") != NULL);
    CHECK(state_lines_balanced(out, 1));

    /* une famille non listée de 41xxx attend aussi, avec son code dans le texte */
    mk_probe(&p);
    static const arrival R2[] = {ARR(100, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\f")};
    pump_reset(R2, 1);
    cap_begin();
    feed_dev(&p, 41999, "FALSE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    out = cap_end();
    CHECK(strstr(out, "(code 41999)") != NULL);
}

static void attention_times_out(void)
{
    m12w_printer p;
    mk_probe(&p);
    pump_reset(NULL, 0);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_TIMEOUT);
    const long long took = g_now - t0;
    m12w_printer_finish(&p);
    const char *out = cap_end();
    CHECK_EQ(took, 600000);
    CHECK_EQ(g_pump.bad_wait, 0);
    CHECK_EQ(g_pump.overrun, 0);
    CHECK_STR("jamais rétabli", out,
              "STATE: +media-needed-error\nINFO: " EN_41102 "\n"
              "ERROR: intervention non faite après 10 minutes : " EN_41102 " ; le travail est abandonné, relancez-le une fois "
              "l'imprimante prête\n"
              "STATE: -media-needed-error\nINFO:\n");
    CHECK(state_lines_balanced(out, 1));

    /* le français suit la langue du travail ; la durée suit le réglage */
    m12w_durations d = dur_with_debounce(500);
    d.ms[M12W_T_ATTENTION_PRE_MS] = 90000;
    m12w_printer_init_with(&p, &d, M12W_LANG_FR, fake_clock, NULL);
    pump_reset(NULL, 0);
    g_now = 10;
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_TIMEOUT);
    out = cap_end();
    CHECK_EQ(g_now, 90010);
    CHECK(strstr(out, "intervention non faite après 90 s : " FR_41102) != NULL);

    /* un état qui CHANGE en restant récupérable ne repousse pas l'échéance */
    static arrival flip[20000];
    size_t n = 0;
    for (long long t = 100; n < 20000 && t <= 700000; t += 100)
        flip[n++] = (arrival)ARR(t, (t / 100) % 2 ? "@PJL USTATUS DEVICE\r\nCODE=40021\r\nONLINE=FALSE\r\n\f"
                                                   : "@PJL USTATUS DEVICE\r\nCODE=41002\r\nONLINE=FALSE\r\n\f");
    mk_probe(&p);
    pump_reset(flip, n);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    const long long t1 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_TIMEOUT);
    CHECK(g_now - t1 >= 600000 && g_now - t1 <= 600100);
    m12w_printer_finish(&p);
    out = cap_end();
    CHECK(state_lines_balanced(out, 1));
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    CHECK(count_lines(out) <= 2 + M12W_PRINTER_LINES_MAX + 4); /* le plafond de lignes tient aussi ici */

    /* le dernier instant : un rétablissement à la limite passe, une ms après est trop tard */
    static const arrival AT_LIMIT[] = {ARR(600000, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\f")};
    static const arrival PAST[] = {ARR(600001, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\f")};
    mk_probe(&p);
    pump_reset(AT_LIMIT, 1);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    (void)cap_end();
    mk_probe(&p);
    pump_reset(PAST, 1);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_TIMEOUT);
    (void)cap_end();

    /* revue Codex du 05/11 : un code INCONNU sans indication de ligne, après un « papier absent », ne libère pas l'attente. Il ne
     * dit pas que l'imprimante est rétablie, et l'affichage garde l'erreur (note_ignored). Avant le correctif l'envoi repartait à
     * 1 s avec « media-needed-error » encore affiché. */
    static const arrival UNKNOWN_NO_LINE[] = {ARR(1000, "@PJL USTATUS DEVICE\r\nCODE=12345\r\n\f")};
    mk_probe(&p);
    pump_reset(UNKNOWN_NO_LINE, 1);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    const long long t2 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_TIMEOUT);
    CHECK_EQ(g_now - t2, 600000);
    m12w_printer_finish(&p);
    out = cap_end();
    CHECK(state_lines_balanced(out, 1));
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    CHECK(strstr(out, "intervention non faite après 10 minutes : " EN_41102) != NULL);

    /* en revanche un code inconnu que l'imprimante dit EN LIGNE reste une preuve de disponibilité : l'attente se libère */
    static const arrival UNKNOWN_ONLINE[] = {ARR(1000, "@PJL USTATUS DEVICE\r\nCODE=12345\r\nONLINE=TRUE\r\n\f")};
    mk_probe(&p);
    pump_reset(UNKNOWN_ONLINE, 1);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    const long long t3 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_now - t3, 1000);
    (void)cap_end();
}

static void attention_fatal(void)
{
    m12w_printer p;
    const m12w_state fatal = m12w_state_lookup(50003, M12W_USTATUS_ONLINE_FALSE, M12W_LANG_EN);
    CHECK(fatal.cls == M12W_STATE_FATAL);
    mk_probe(&p);
    pump_reset(NULL, 0);
    cap_begin();
    feed_dev(&p, 50003, "FALSE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_FATAL);
    m12w_printer_finish(&p);
    const char *out = cap_end();
    char want[512];
    snprintf(want, sizeof want,
             "STATE: +connecting-to-device-error\nINFO: %s\n"
             "ERROR: l'imprimante signale une panne qu'attendre ne règle pas : %s ; le travail est abandonné\n"
             "STATE: -connecting-to-device-error\nINFO:\n",
             fatal.text, fatal.text);
    CHECK_STR("panne", out, want);
    CHECK_EQ(g_pump.calls, 0); /* tout de suite */

    /* une famille entière : 40xxx non listé et 50xxx non listé sont fatals, leur code est dit */
    static const unsigned FAMILIES[] = {40999, 50999, 40050, 40072, 50007};
    for (size_t i = 0; i < sizeof FAMILIES / sizeof FAMILIES[0]; i++) {
        mk_probe(&p);
        pump_reset(NULL, 0);
        cap_begin();
        feed_dev(&p, FAMILIES[i], "FALSE");
        CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_FATAL);
        out = cap_end();
        CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
        CHECK_EQ(g_pump.calls, 0);
    }

    /* récupérable, puis fatale pendant l'attente : refus dès l'arrivée de la panne, pas à la fin du délai */
    static const arrival W[] = {ARR(2000, "@PJL USTATUS DEVICE\r\nCODE=50003\r\nONLINE=FALSE\r\n\f")};
    mk_probe(&p);
    pump_reset(W, 1);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_FATAL);
    CHECK_EQ(g_now - t0, 2000);
    (void)cap_end();

    /* fatale puis rétablie dans la même rafale : le DERNIER état décide */
    mk_probe(&p);
    pump_reset(NULL, 0);
    cap_begin();
    feed_dev(&p, 50003, "FALSE");
    g_now += 600;
    feed_dev(&p, 10001, "TRUE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    (void)cap_end();
}

static void attention_closed_and_stopped(void)
{
    m12w_printer p;
    /* canal fermé pendant l'attente : on ne saura plus rien, on envoie comme avant (ni erreur ni message) */
    static const arrival C[] = {ARR_CLOSE(1500)};
    mk_probe(&p);
    pump_reset(C, 1);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_now - t0, 1500);
    const char *out = cap_end();
    CHECK_EQ(count_lines_with(out, "ERROR:"), 0);
    cap_begin();
    m12w_printer_finish(&p);
    (void)cap_end();

    /* pas de pompe : même chose */
    mk_probe(&p);
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    CHECK_EQ(m12w_printer_wait_attention(&p, NULL, NULL, NULL), M12W_ATTENTION_GO);
    (void)cap_end();

    /* arrêt demandé : à l'entrée et pendant l'attente, sans ERROR */
    mk_probe(&p);
    pump_reset(NULL, 0);
    g_pump.stop_at = g_now + 5000;
    cap_begin();
    feed_dev(&p, 41102, "FALSE");
    const long long t1 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_STOPPED);
    CHECK(g_now - t1 >= 5000 && g_now - t1 < 5000 + M12W_WAIT_STEP_MS);
    m12w_printer_finish(&p);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "ERROR:"), 0);
    CHECK(state_lines_balanced(out, 1));

    mk_probe(&p);
    pump_reset(NULL, 0);
    g_pump.stop_at = g_now;
    cap_begin();
    feed_dev(&p, 50003, "FALSE");
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_STOPPED); /* l'arrêt prime sur la panne */
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "ERROR:"), 0);
    CHECK_EQ(g_pump.calls, 0);
}

/* La sonde puis l'attente, dans l'ordre du cycle de vie : un état reçu AVANT l'écho est celui qui décide ensuite. */
static void probe_then_attention(void)
{
    m12w_printer p;
    static const arrival A[] = {
        ARR(40, "@PJL INFO STATUS\r\nCODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\f"),
        ARR(90, ECHO_OURS),
        ARR(4000, "@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"Pret\"\r\nONLINE=TRUE\r\n\f"),
    };
    mk_probe(&p);
    pump_reset(A, 3);
    cap_begin();
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    CHECK_EQ(g_now - t0, 90);
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_now - t0, 4000);
    m12w_printer_finish(&p);
    const char *out = cap_end();
    CHECK(strstr(out, "STATE: +media-needed-error\n") != NULL);
    CHECK(strstr(out, "STATE: -media-needed-error\n") != NULL);
    CHECK_EQ(count_lines_with(out, "ERROR:"), 0);
    CHECK(state_lines_balanced(out, 1));

    /* une réponse périmée (INFO STATUS « papier absent » d'une session précédente) puis la réponse à NOTRE écho et un état prêt :
     * l'état qui décide est le dernier lu avant l'écho */
    static const arrival B[] = {
        ARR(30, "@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"),
        ARR(60, "@PJL INFO STATUS\r\nCODE=10209\r\nONLINE=TRUE\r\n\f"),
        ARR(90, ECHO_OURS),
    };
    mk_probe(&p);
    pump_reset(B, 3);
    cap_begin();
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_ANSWERED);
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    (void)cap_end();
}

static void log_lines(void)
{
    /* Les lignes exactes, à l'octet : le signe et le suffixe sont posés par l'enregistreur, jamais par l'appelant. */
    cap_begin();
    const int a = m12w_log_state_set("media-needed");
    const int b = m12w_log_state_clear("media-needed");
    m12w_log_info_clear();
    m12w_log_debug("pas pour la file %d", 7);
    m12w_log_info("texte %s", "ok");
    const char *out = cap_end();
    CHECK_EQ(a, 0);
    CHECK_EQ(b, 0);
    CHECK_STR("lignes de l'enregistreur", out,
              "STATE: +media-needed-error\nSTATE: -media-needed-error\nINFO:\nDEBUG: pas pour la file 7\nINFO: texte ok\n");

    /* Refus : rien n'est écrit, -1. Un `-error` déjà collé, un signe, un espace, un retour à la ligne, une majuscule, un chiffre,
     * un octet de contrôle, une raison vide ou NULL ne passent pas. */
    static const char *const bad[] = {
        "", "-", "-x", "+x", "x-error ", "x y", "x\ny", "x\r", "X", "media_needed", "x1", "x\x1b", "é", "x:y", "x=y", "x,y", "x\t",
    };
    cap_begin();
    int refused = 0;
    for (size_t i = 0; i < sizeof bad / sizeof bad[0]; i++) {
        refused += m12w_log_state_set(bad[i]) == -1;
        refused += m12w_log_state_clear(bad[i]) == -1;
        refused += m12w_log_reason_valid(bad[i]) == 0;
    }
    refused += m12w_log_state_set(NULL) == -1;
    refused += m12w_log_state_clear(NULL) == -1;
    refused += m12w_log_reason_valid(NULL) == 0;
    out = cap_end();
    CHECK_EQ(refused, (int)(3 * (sizeof bad / sizeof bad[0])) + 3);
    CHECK_STR("un refus n'écrit rien", out, "");

    /* La borne : 47 caractères passent, 48 non. */
    char r47[M12W_REASON_MAX + 2u];
    memset(r47, 'a', sizeof r47);
    r47[M12W_REASON_MAX] = '\0';
    r47[M12W_REASON_MAX + 1u] = '\0';
    CHECK_EQ(m12w_log_reason_valid(r47), 1);
    r47[M12W_REASON_MAX] = 'a';
    CHECK_EQ(m12w_log_reason_valid(r47), 0);
    cap_begin();
    r47[M12W_REASON_MAX] = '\0';
    CHECK_EQ(m12w_log_state_set(r47), 0);
    out = cap_end();
    CHECK_EQ(strlen(out), 8u + M12W_REASON_MAX + 6u + 1u); /* « STATE: + » 8, la raison, « -error » 6, « \n » 1 */
    CHECK_EQ(count_lines(out), 1u);

    /* Les raisons de la table passent. */
    CHECK_EQ(m12w_log_reason_valid("marker-supply-low"), 1);
    CHECK_EQ(m12w_log_reason_valid("connecting-to-device"), 1);

    /* Le texte libre est neutralisé : aucune fausse ligne de journal par un retour à la ligne glissé dans un message. */
    cap_begin();
    m12w_log_info("a\nSTATE: +evil-error\rb\x1b[31m");
    m12w_log_debug("c\n");
    out = cap_end();
    CHECK_EQ(count_lines(out), 2u);
    CHECK_EQ(count_lines_with(out, "STATE:"), 0u);
    CHECK_STR("contrôles neutralisés", out, "INFO: a?STATE: +evil-error?b?[31m\nDEBUG: c?\n");
}


/* Les pompes de P3 qui ne passent pas par le script : une qui rend une trame de verdict ET annonce la fin du canal dans le même
 * appel, une qui rend toujours des octets (un canal bavard) en comptant ses tours. */
static int feed_jobend_then_close_pump(void *ctx, int timeout_ms)
{
    (void)timeout_ms;
    feed_str(ctx, "@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\n\f");
    return -1;
}

static unsigned g_always_calls;
static int always_bytes_pump(void *ctx, int timeout_ms)
{
    (void)ctx;
    (void)timeout_ms;
    g_always_calls++;
    return 1;
}

#define WARN_60S_AT63 "WARNING: l'imprimante n'a pas confirmé la fin du travail 63 s après l'épilogue : on ne peut pas savoir s'il a été imprimé\n"

/* ---------------------------------------------------------------- P3 : frontières, panne fatale, écritures bornées, fin du travail
 * Même outillage que la sonde : une pompe scriptée et une horloge factice, aucune attente n'est réelle. `at` est relatif au
 * PREMIER tour de pompe, qui est celui de m12w_printer_epilogue_written (la marque) : un `ARR(5000, …)` arrive 5 s après l'épilogue. */

#define DEV_READY "@PJL USTATUS DEVICE\r\nCODE=10001\r\nONLINE=TRUE\r\n\f"
#define DEV_PAPER "@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\n\f"
#define DEV_FATAL "@PJL USTATUS DEVICE\r\nCODE=50003\r\nONLINE=FALSE\r\n\f"
#define JOB_START_FRAME "@PJL USTATUS JOB\r\nSTART\r\n\f"
#define PAGE_FRAME "@PJL USTATUS PAGE\r\nPAGES=1\r\n\f"
#define JOB_END_OK "@PJL USTATUS JOB\r\nEND\r\nNAME=\"x\"\r\nPAGES=1\r\nRESULT=OK\r\n\f"
#define JOB_END_OK_HDR "@PJL USTATUS JOB END\r\nPAGES=1\r\nRESULT=OK\r\n\f"
#define JOB_END_USER "@PJL USTATUS JOB\r\nEND\r\nRESULT=USER_CANCELED\r\n\f"
#define JOB_END_HOST "@PJL USTATUS JOB END\r\nRESULT=HOST_CANCELED\r\n\f"
#define JOB_END_RESOURCE "@PJL USTATUS JOB\r\nEND\r\nRESULT=RESOURCE_CANCELED\r\n\f"
#define JOB_CANCELED_BARE "@PJL USTATUS JOB CANCELED\r\n\f"
#define JOB_CANCELED_BODY "@PJL USTATUS JOB\r\nCANCELED\r\nRESULT=USER_CANCELED\r\n\f"
#define JOB_END_BARE "@PJL USTATUS JOB\r\nEND\r\nPAGES=1\r\n\f"
#define JOB_END_WEIRD "@PJL USTATUS JOB\r\nEND\r\nRESULT=SOMETHING\r\n\f"

#define WARN_60S "WARNING: l'imprimante n'a pas confirmé la fin du travail 60 s après l'épilogue : on ne peut pas savoir s'il a été imprimé\n"

/* Un m12w_printer armé du jeton de banc, dont on choisit les trois durées de P3 (0 = le défaut). */
static void mk_p3(m12w_printer *p, int pre, int mid, int jobend)
{
    m12w_durations d = dur_with_debounce(500);
    if (pre > 0)
        d.ms[M12W_T_ATTENTION_PRE_MS] = pre;
    if (mid > 0)
        d.ms[M12W_T_ATTENTION_MID_MS] = mid;
    if (jobend > 0)
        d.ms[M12W_T_JOBEND_MS] = jobend;
    m12w_printer_init_with(p, &d, M12W_LANG_EN, fake_clock, NULL);
    CHECK_EQ(m12w_printer_set_token(p, TOK), 0);
    g_now = 1000000;
}

/* La marque de l'épilogue puis l'attente du JOB END ; `pre` : trames lues AVANT la marque (peut être NULL). */
static m12w_jobend_result jobend_run(m12w_printer *p, const arrival *a, size_t n, const char *pre, long long *took, const char **out)
{
    pump_reset(a, n);
    cap_begin();
    if (pre != NULL)
        feed_str(p, pre);
    m12w_printer_epilogue_written(p, fake_pump, p);
    const long long t0 = g_now;
    const m12w_jobend_result r = m12w_printer_wait_job_end(p, fake_pump, p, fake_stop);
    *took = g_now - t0;
    *out = cap_end();
    return r;
}

static void jobend_verdicts(void)
{
    m12w_printer p;
    long long took;
    const char *out;
    /* RESULT=OK, sous les deux formes de la phase : fini, rien d'écrit */
    static const char *const OKS[] = {JOB_END_OK, JOB_END_OK_HDR};
    for (size_t i = 0; i < 2; i++) {
        const arrival a[] = {{3000, OKS[i], strlen(OKS[i])}};
        mk_p3(&p, 0, 0, 0);
        CHECK_EQ(jobend_run(&p, a, 1, NULL, &took, &out), M12W_JOBEND_DONE);
        CHECK_EQ(took, 3000);
        CHECK_STR("JOB END OK", out, "");
        CHECK_EQ(g_pump.bad_wait, 0);
    }
    /* une annulation : qui l'a faite, dans le message ; sortie 1 */
    static const struct {
        const char *frame;
        const char *want;
    } CANCELS[] = {
        {JOB_END_USER, "ERROR: le travail a été annulé depuis l'imprimante (annulation par l'utilisateur) : rien de plus ne sera imprimé\n"},
        {JOB_END_HOST, "ERROR: le travail a été annulé par l'ordinateur : rien de plus ne sera imprimé\n"},
        {JOB_END_RESOURCE, "ERROR: le travail a été annulé par l'imprimante faute de ressources (mémoire) : rien de plus ne sera imprimé\n"},
        {JOB_CANCELED_BODY, "ERROR: le travail a été annulé depuis l'imprimante (annulation par l'utilisateur) : rien de plus ne sera imprimé\n"},
        {JOB_CANCELED_BARE, "ERROR: le travail a été annulé sur l'imprimante : rien de plus ne sera imprimé\n"},
    };
    for (size_t i = 0; i < sizeof CANCELS / sizeof CANCELS[0]; i++) {
        const arrival a[] = {{3000, CANCELS[i].frame, strlen(CANCELS[i].frame)}};
        mk_p3(&p, 0, 0, 0);
        CHECK_EQ(jobend_run(&p, a, 1, NULL, &took, &out), M12W_JOBEND_CANCELED);
        CHECK_EQ(took, 3000);
        CHECK_STR("annulation", out, CANCELS[i].want);
    }
    /* un END sans résultat lisible n'est NI un succès NI une annulation : un signe de vie, l'attente continue (fenêtre de 60 s
     * repartie à son arrivée) */
    static const char *const VAGUE[] = {JOB_END_BARE, JOB_END_WEIRD};
    for (size_t i = 0; i < 2; i++) {
        const arrival a[] = {{3000, VAGUE[i], strlen(VAGUE[i])}};
        mk_p3(&p, 0, 0, 0);
        CHECK_EQ(jobend_run(&p, a, 1, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
        CHECK_EQ(took, 63000);
        CHECK_STR("END vague", out, WARN_60S_AT63);
    }
    /* ... et le vrai verdict qui le suit l'emporte */
    const arrival later[] = {{3000, JOB_END_BARE, sizeof JOB_END_BARE - 1u}, {20000, JOB_END_OK, sizeof JOB_END_OK - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, later, 2, NULL, &took, &out), M12W_JOBEND_DONE);
    CHECK_EQ(took, 20000);
    /* un RESULT= sans la phase END n'est pas un verdict (un JOB START, ou une trame dont on ne lit que le résultat) : signe de vie */
    static const char *const NOT_END[] = {"@PJL USTATUS JOB\r\nSTART\r\nRESULT=OK\r\n\f", "@PJL USTATUS JOB\r\nRESULT=USER_CANCELED\r\n\f",
                                          "@PJL USTATUS PAGE\r\nPAGES=1\r\nRESULT=OK\r\n\f"};
    for (size_t i = 0; i < 3; i++) {
        const arrival a[] = {{3000, NOT_END[i], strlen(NOT_END[i])}};
        mk_p3(&p, 0, 0, 0);
        CHECK_EQ(jobend_run(&p, a, 1, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
        CHECK_EQ(took, 63000);
    }
    /* le PREMIER verdict reste, quel que soit l'ordre dans une même lecture */
    static const char BOTH_OK_FIRST[] = JOB_END_OK JOB_END_USER;
    static const char BOTH_CANCEL_FIRST[] = JOB_END_USER JOB_END_OK;
    const arrival b1[] = {{1000, BOTH_OK_FIRST, sizeof BOTH_OK_FIRST - 1u}};
    const arrival b2[] = {{1000, BOTH_CANCEL_FIRST, sizeof BOTH_CANCEL_FIRST - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, b1, 1, NULL, &took, &out), M12W_JOBEND_DONE);
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, b2, 1, NULL, &took, &out), M12W_JOBEND_CANCELED);
    /* la pompe qui rend la trame ET annonce la fin du canal dans le même appel : le verdict est lu avant la fermeture */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    cap_begin();
    m12w_printer_epilogue_written(&p, fake_pump, &p);
    CHECK_EQ(m12w_printer_wait_job_end(&p, feed_jobend_then_close_pump, &p, fake_stop), M12W_JOBEND_DONE);
    CHECK_STR("verdict puis fermeture", cap_end(), "");
}

static void jobend_before_the_epilogue(void)
{
    m12w_printer p;
    long long took;
    const char *out;
    /* un JOB END (et un PAGE) lus AVANT la marque ne libèrent rien : on attend jusqu'à l'échéance */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    cap_begin();
    feed_str(&p, JOB_END_OK);
    feed_str(&p, PAGE_FRAME);
    m12w_printer_epilogue_written(&p, fake_pump, &p);
    CHECK_EQ(p.early_frames, 2);
    CHECK_EQ(p.late_frames, 0);
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_wait_job_end(&p, fake_pump, &p, fake_stop), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(g_now - t0, 60000); /* et le PAGE d'avant n'a pas repoussé la fenêtre */
    CHECK_STR("avant la marque", cap_end(), WARN_60S);
    /* le même JOB END APRÈS la marque libère : c'est le contrôle positif */
    const arrival a[] = {{1000, JOB_END_OK, sizeof JOB_END_OK - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, a, 1, NULL, &took, &out), M12W_JOBEND_DONE);
    CHECK_EQ(p.late_frames, 1);
    /* une trame DÉJÀ arrivée dans le canal quand l'épilogue finit de partir (non lue) est d'AVANT : la marque la vide d'abord */
    const arrival stale[] = {{0, JOB_END_OK, sizeof JOB_END_OK - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, stale, 1, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 60000);
    CHECK_EQ(p.early_frames, 1);
    CHECK_STR("trame périmée dans le canal", out, WARN_60S);
    /* un canal qui parle sans fin ne retient pas la marque : 64 tours au plus */
    mk_p3(&p, 0, 0, 0);
    g_always_calls = 0;
    m12w_printer_epilogue_written(&p, always_bytes_pump, &p);
    CHECK_EQ(g_always_calls, 64);
    CHECK_EQ(p.epi_marked, 1);
    /* l'attente compte depuis la MARQUE, pas depuis l'entrée dans l'attente : 10 s passées entre les deux sont déjà écoulées */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    cap_begin();
    m12w_printer_epilogue_written(&p, fake_pump, &p);
    const long long marked = g_now;
    g_now += 10000;
    CHECK_EQ(m12w_printer_wait_job_end(&p, fake_pump, &p, fake_stop), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(g_now - marked, 60000);
    (void)cap_end();
    /* attendre sans avoir marqué marque d'abord (l'attente compte depuis son entrée) */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    cap_begin();
    const long long t1 = g_now;
    CHECK_EQ(m12w_printer_wait_job_end(&p, fake_pump, &p, fake_stop), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(g_now - t1, 60000);
    (void)cap_end();
}

static void jobend_regime_b(void)
{
    m12w_printer p;
    long long took;
    const char *out;
    /* l'échéance de 60 s, sans rien : un WARNING, sortie 0 */
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, NULL, 0, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 60000);
    CHECK_STR("échéance", out, WARN_60S);
    CHECK_EQ(g_pump.bad_wait, 0);
    CHECK_EQ(p.stats.deferred, 0);
    /* tout JOB ou PAGE valide reçu APRÈS l'épilogue repart la fenêtre : PAGE à 50 s, JOB START à 100 s, PAGE à 150 s -> 210 s */
    const arrival prog[] = {{50000, PAGE_FRAME, sizeof PAGE_FRAME - 1u},
                            {100000, JOB_START_FRAME, sizeof JOB_START_FRAME - 1u},
                            {150000, PAGE_FRAME, sizeof PAGE_FRAME - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, prog, 3, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 210000);
    CHECK_EQ(p.late_frames, 3);
    CHECK_STR("progression", out, "WARNING: l'imprimante n'a pas confirmé la fin du travail 3 minutes après l'épilogue : on ne peut pas savoir s'il a été imprimé\n");
    /* ... jusqu'à un plafond de T_ATTENTION_MID_MS depuis l'épilogue : un PAGE toutes les 50 s ne tient pas l'attente au-delà */
    arrival endless[14];
    for (size_t i = 0; i < 14; i++) {
        endless[i].at = (long long)(i + 1u) * 50000;
        endless[i].bytes = PAGE_FRAME;
        endless[i].n = sizeof PAGE_FRAME - 1u;
    }
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, endless, 14, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 600000);
    /* le plafond est T_ATTENTION_MID_MS même quand T_JOBEND_MS est plus grand */
    mk_p3(&p, 0, 100000, 300000);
    CHECK_EQ(jobend_run(&p, NULL, 0, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 100000);
    /* une panne fatale à l'échéance : sortie 1, et le texte de la panne */
    const m12w_state fatal = m12w_state_lookup(50003, M12W_USTATUS_ONLINE_FALSE, M12W_LANG_EN);
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, NULL, 0, DEV_FATAL, &took, &out), M12W_JOBEND_FAILED);
    CHECK_EQ(took, 60000);
    char want[512];
    snprintf(want, sizeof want,
             "ERROR: l'imprimante n'a pas confirmé la fin du travail 60 s après l'épilogue et signale : %s ; le travail n'a "
             "peut-être pas été imprimé\n",
             fatal.text);
    CHECK(strstr(out, want) != NULL);
    CHECK_EQ(count_lines_with(out, "WARNING:"), 0);
    /* l'arrêt demandé : rien d'écrit */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    cap_begin();
    m12w_printer_epilogue_written(&p, fake_pump, &p);
    g_pump.stop_at = g_now + 5000;
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_wait_job_end(&p, fake_pump, &p, fake_stop), M12W_JOBEND_STOPPED);
    CHECK_EQ(g_now - t0, 5000);
    CHECK_STR("arrêt", cap_end(), "");
}

static void jobend_regime_a(void)
{
    m12w_printer p;
    long long took;
    const char *out;
    /* un état récupérable actif : on attend jusqu'à T_ATTENTION_MID_MS (10 minutes), pas 60 s ; à l'échéance l'état est l'erreur */
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, NULL, 0, DEV_PAPER, &took, &out), M12W_JOBEND_FAILED);
    CHECK_EQ(took, 600000);
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    CHECK(strstr(out, "ERROR: l'imprimante n'a pas confirmé la fin du travail 10 minutes après l'épilogue et signale : " EN_41102) != NULL);
    CHECK_EQ(g_pump.bad_wait, 0);
    /* le plafond est compté depuis la MARQUE : 100 s passées entre la marque et l'entrée dans l'attente sont déjà écoulées */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    m12w_printer_epilogue_written(&p, fake_pump, &p);
    const long long marked_a = g_now;
    g_now += 100000;
    CHECK_EQ(m12w_printer_wait_job_end(&p, fake_pump, &p, fake_stop), M12W_JOBEND_FAILED);
    CHECK_EQ(g_now - marked_a, 600000);
    (void)cap_end();
    /* le Go à 100 s, puis plus rien : l'impression a 60 s à partir du Go (pas de l'épilogue : sinon l'échéance serait déjà passée) */
    const arrival go100[] = {{100000, DEV_READY, sizeof DEV_READY - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, go100, 1, DEV_PAPER, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 160000);
    /* le Go à la minute 9 et le JOB END cinq secondes après : fini (un Go tardif ne coûte rien) */
    const arrival go540[] = {{540000, DEV_READY, sizeof DEV_READY - 1u}, {545000, JOB_END_OK, sizeof JOB_END_OK - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, go540, 2, DEV_PAPER, &took, &out), M12W_JOBEND_DONE);
    CHECK_EQ(took, 545000);
    /* le Go à 560 s sans JOB END : le plafond de 600 s coupe la fenêtre de 60 s (qui irait à 620 s) */
    const arrival go560[] = {{560000, DEV_READY, sizeof DEV_READY - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, go560, 1, DEV_PAPER, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 600000);
    /* l'intervention apparaît PENDANT l'attente (régime B puis A) : on bascule, l'échéance de 60 s ne tombe pas */
    const arrival paper30[] = {{30000, DEV_PAPER, sizeof DEV_PAPER - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, paper30, 1, NULL, &took, &out), M12W_JOBEND_FAILED);
    CHECK_EQ(took, 600000);
    /* le verdict l'emporte sur l'état : papier absent, puis le JOB END OK (par exemple d'une autre feuille déjà passée) */
    const arrival okpaper[] = {{7000, JOB_END_OK, sizeof JOB_END_OK - 1u}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, okpaper, 1, DEV_PAPER, &took, &out), M12W_JOBEND_DONE);
    CHECK_EQ(took, 7000);
    /* les durées sont celles du m12w_printer, pas des nombres du module */
    mk_p3(&p, 0, 30000, 5000);
    CHECK_EQ(jobend_run(&p, NULL, 0, DEV_PAPER, &took, &out), M12W_JOBEND_FAILED);
    CHECK_EQ(took, 30000);
    mk_p3(&p, 0, 30000, 5000);
    CHECK_EQ(jobend_run(&p, NULL, 0, NULL, &took, &out), M12W_JOBEND_UNCONFIRMED);
    CHECK_EQ(took, 5000);
}

/* P5 (27/10) : les trames RÉELLES d'un travail d'une page, jouées à leurs HEURES par la pompe scriptée (tests/unit/retour-reel/,
 * travail-auto-1page.bin et travail-manuel-page-tenue-41104.bin). Ce que P3 n'avait fait que supposer est maintenant lu sur la machine :
 * le JOB END réel PORTE un RESULT=OK (le verdict est DONE, pas un « signe de vie »), la trame PAGE ne porte pas `PAGES=` (elle ne
 * prolonge pas moins la fenêtre), et la page tenue au bac manuel est 41104, qui se dit comme 41102.
 * Les heures : l'épilogue sort du filtre à 0,24 s du lancement du backend ; PAGE arrive à 6,913 s, JOB END à 6,933 s, et le DEVICE
 * 10209 final à 7,023 s (90 ms APRÈS le JOB END : le filtre est déjà sorti, il appartient à la session suivante). */
static void real_capture_p5(void)
{
    m12w_printer p;
    long long took;
    const char *out;
    uint8_t cap[512];

    size_t n = read_fixture("travail-auto-1page.bin", cap, sizeof cap);
    CHECK_EQ(n, 300);
    /* octets 0..173 : INFO STATUS, ECHO, DEVICE 10023, JOB START (lus avant l'épilogue) ; 174 : PAGE (23) ; 197 : JOB END (44) ;
     * 241 : DEVICE 10209 (59) */
    char pre[256];
    memcpy(pre, cap, 174);
    pre[174] = '\0';
    CHECK(memcmp(cap + 174, "@PJL USTATUS PAGE\r\n1\r\n\f", 23) == 0);
    CHECK(memcmp(cap + 197, "@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\f", 44) == 0);
    const arrival real[] = {{6670, (const char *)cap + 174, 23}, {6690, (const char *)cap + 197, 44}, {6780, (const char *)cap + 241, 59}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, real, 3, pre, &took, &out), M12W_JOBEND_DONE);
    CHECK_EQ(took, 6690); /* le JOB END libère tout de suite, sans attendre le 10209 qui le suit */
    CHECK_STR("travail réel en Auto", out, "DEBUG: état ignoré : code 10209, imprimante en ligne\n");
    CHECK_EQ(g_pump.bad_wait, 0);
    /* sans la trame PAGE (perdue, ou d'une autre version du micrologiciel) : le même verdict, à la même heure */
    const arrival no_page[] = {{6690, (const char *)cap + 197, 44}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, no_page, 1, pre, &took, &out), M12W_JOBEND_DONE);
    CHECK_EQ(took, 6690);
    /* le travail dure plus que la fenêtre de 60 s : les trames de progression la prolongent, le JOB END réel conclut */
    const arrival slow[] = {{50000, (const char *)cap + 174, 23}, {100000, (const char *)cap + 174, 23}, {130000, (const char *)cap + 197, 44}};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, slow, 3, pre, &took, &out), M12W_JOBEND_DONE);
    CHECK_EQ(took, 130000);

    /* la page tenue au bac manuel : l'imprimante ne dit plus rien après 41104 ; à l'échéance de l'intervention, c'est l'état qui
     * est l'erreur (5 minutes ici, c'est la valeur de la mesure ; 10 minutes par défaut) */
    n = read_fixture("travail-manuel-page-tenue-41104.bin", cap, sizeof cap);
    CHECK_EQ(n, 241);
    char held[256];
    memcpy(held, cap, n);
    held[n] = '\0';
    mk_p3(&p, 0, 300000, 0);
    CHECK_EQ(jobend_run(&p, NULL, 0, held, &took, &out), M12W_JOBEND_FAILED);
    CHECK_EQ(took, 300000);
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    CHECK(strstr(out, "STATE: +media-needed-error\nINFO: " EN_41102 "\n") != NULL);
    CHECK(strstr(out, "ERROR: l'imprimante n'a pas confirmé la fin du travail 5 minutes après l'épilogue et signale : " EN_41102) != NULL);
    CHECK_EQ(g_pump.bad_wait, 0);
}

static void jobend_channel(void)
{
    m12w_printer p;
    long long took;
    const char *out;
    /* le canal se ferme sans verdict ni état d'erreur : on ne peut pas savoir, WARNING, sortie 0 */
    const arrival c7[] = {ARR_CLOSE(7000)};
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, c7, 1, NULL, &took, &out), M12W_JOBEND_NO_CHANNEL);
    CHECK_EQ(took, 7000);
    CHECK_STR("canal fermé", out,
              "WARNING: le canal retour de l'imprimante s'est fermé 7 s après l'épilogue sans confirmer la fin du travail : on ne peut pas savoir s'il a été imprimé\n");
    /* ... avec un état d'erreur actif : sortie 1 */
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(jobend_run(&p, c7, 1, DEV_PAPER, &took, &out), M12W_JOBEND_FAILED);
    CHECK_EQ(took, 7000);
    CHECK(strstr(out, "ERROR: le canal retour de l'imprimante s'est fermé 7 s après l'épilogue et elle signale : " EN_41102) != NULL);
    /* pas de pompe du tout : même chose, tout de suite */
    mk_p3(&p, 0, 0, 0);
    cap_begin();
    m12w_printer_epilogue_written(&p, NULL, NULL);
    CHECK_EQ(m12w_printer_wait_job_end(&p, NULL, NULL, NULL), M12W_JOBEND_NO_CHANNEL);
    CHECK_EQ(count_lines_with(cap_end(), "WARNING:"), 1);
}

static void frontier(void)
{
    m12w_printer p;
    const char *out;
    /* rien à attendre : on y va, après un tour de pompe à 0 ms qui rafraîchit l'état */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    cap_begin();
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_pump.calls, 1);
    CHECK_EQ(g_pump.zero_waits, 1);
    CHECK_STR("frontière libre", cap_end(), "");
    /* l'état est rafraîchi AVANT la décision : une panne déjà arrivée dans le canal refuse tout de suite... */
    static const arrival fresh_fatal[] = {ARR(0, DEV_FATAL)};
    mk_p3(&p, 0, 0, 0);
    pump_reset(fresh_fatal, 1);
    cap_begin();
    const long long t0 = g_now;
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_FATAL);
    CHECK_EQ(g_now - t0, 0);
    out = cap_end();
    CHECK_EQ(count_lines_with(out, "ERROR:"), 1);
    const m12w_state fatal = m12w_state_lookup(50003, M12W_USTATUS_ONLINE_FALSE, M12W_LANG_EN);
    char want[512];
    snprintf(want, sizeof want, "ERROR: l'imprimante signale une panne qu'attendre ne règle pas : %s ; le travail est abandonné\n", fatal.text);
    CHECK(strstr(out, want) != NULL);
    /* ... et on ne le répète pas */
    cap_begin();
    m12w_printer_say_fatal(&p);
    CHECK_STR("une seule fois", cap_end(), "");
    /* ... un état récupérable déjà RÉTABLI dans le canal ne fait pas attendre */
    static const arrival fresh_go[] = {ARR(0, DEV_READY)};
    mk_p3(&p, 0, 0, 0);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    pump_reset(fresh_go, 1);
    const long long t1 = g_now;
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_now - t1, 0);
    (void)cap_end();
    /* l'échéance est T_ATTENTION_MID_MS (30 s ici), pas T_ATTENTION_PRE_MS (100 s) ; le message dit que le travail est clos */
    mk_p3(&p, 100000, 30000, 0);
    pump_reset(NULL, 0);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    const long long t2 = g_now;
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_TIMEOUT);
    CHECK_EQ(g_now - t2, 30000);
    out = cap_end();
    CHECK(strstr(out, "ERROR: intervention non faite après 30 s : " EN_41102 " ; le travail est clos là où il en est, relancez-le une fois l'imprimante prête\n") != NULL);
    CHECK_EQ(g_pump.bad_wait, 0);
    mk_p3(&p, 100000, 30000, 0);
    pump_reset(NULL, 0);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    const long long t3 = g_now;
    CHECK_EQ(m12w_printer_wait_attention(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_TIMEOUT);
    CHECK_EQ(g_now - t3, 100000);
    CHECK(strstr(cap_end(), "le travail est abandonné") != NULL);
    /* l'intervention est faite à 3 s : la frontière s'ouvre */
    static const arrival go3[] = {ARR(3000, DEV_READY)};
    mk_p3(&p, 0, 0, 0);
    pump_reset(go3, 1);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    const long long t4 = g_now;
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(g_now - t4, 3000);
    (void)cap_end();
    /* le canal se ferme à l'instant du rafraîchissement : ce qu'il a dit avant reste vrai (une panne connue refuse encore) */
    static const arrival closed_now[] = {ARR_CLOSE(0)};
    mk_p3(&p, 0, 0, 0);
    pump_reset(closed_now, 1);
    cap_begin();
    feed_str(&p, DEV_FATAL);
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_FATAL);
    (void)cap_end();
    /* la panne fatale arrive pendant l'attente : refus dès son arrivée */
    static const arrival fatal2[] = {ARR(2000, DEV_FATAL)};
    mk_p3(&p, 0, 0, 0);
    pump_reset(fatal2, 1);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    const long long t5 = g_now;
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_FATAL);
    CHECK_EQ(g_now - t5, 2000);
    (void)cap_end();
    /* l'arrêt demandé : rien d'écrit par l'attente */
    mk_p3(&p, 0, 0, 0);
    pump_reset(NULL, 0);
    g_pump.stop_at = g_now + 4000;
    cap_begin();
    feed_str(&p, DEV_PAPER);
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_STOPPED);
    CHECK_EQ(count_lines_with(cap_end(), "ERROR:"), 0);
    /* le canal se ferme : on ne saura plus rien, on continue */
    static const arrival closed[] = {ARR_CLOSE(1500)};
    mk_p3(&p, 0, 0, 0);
    pump_reset(closed, 1);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    CHECK_EQ(m12w_printer_wait_frontier(&p, fake_pump, &p, fake_stop), M12W_ATTENTION_GO);
    CHECK_EQ(count_lines_with(cap_end(), "ERROR:"), 0);
    mk_p3(&p, 0, 0, 0);
    cap_begin();
    feed_str(&p, DEV_PAPER);
    CHECK_EQ(m12w_printer_wait_frontier(&p, NULL, NULL, NULL), M12W_ATTENTION_GO);
    (void)cap_end();
    /* un canal qui parle sans fin ne retient pas le rafraîchissement : 64 tours au plus */
    mk_p3(&p, 0, 0, 0);
    g_always_calls = 0;
    CHECK_EQ(m12w_printer_wait_frontier(&p, always_bytes_pump, &p, NULL), M12W_ATTENTION_GO);
    CHECK_EQ(g_always_calls, 64);
}

static void write_timeouts_and_accessors(void)
{
    m12w_printer p;
    mk_p3(&p, 0, 0, 0);
    cap_begin();
    m12w_printer_say_write_timeout(&p, 600000, 0);
    m12w_printer_say_write_timeout(&p, 5000, 1);
    CHECK_STR("écritures expirées", cap_end(),
              "ERROR: l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la (aucun octet accepté en 10 minutes) : le travail est "
              "interrompu et la dernière page peut être coupée\n"
              "ERROR: l'imprimante n'a pas accepté la fin du travail en 5 s : éteignez puis rallumez l'imprimante, puis relancez l'impression\n");
    /* une durée négative (jamais produite par la configuration, bornée à 50 ms) ne s'écrit pas en millisecondes négatives, INT_MIN compris */
    static const int NEG[] = {-1, -600000, -2147483647 - 1};
    for (size_t i = 0; i < sizeof NEG / sizeof NEG[0]; i++) {
        cap_begin();
        m12w_printer_say_write_timeout(&p, NEG[i], 0);
        m12w_printer_say_write_timeout(&p, NEG[i], 1);
        CHECK_STR("durée négative",
                  cap_end(),
                  "ERROR: l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la (aucun octet accepté en 0 ms) : le travail est "
                  "interrompu et la dernière page peut être coupée\n"
                  "ERROR: l'imprimante n'a pas accepté la fin du travail en 0 ms : éteignez puis rallumez l'imprimante, puis relancez l'impression\n");
    }
    /* les durées se demandent au m12w_printer */
    mk_p3(&p, 111000, 222000, 33000);
    CHECK_EQ(m12w_printer_duration_ms(&p, M12W_T_ATTENTION_PRE_MS), 111000);
    CHECK_EQ(m12w_printer_duration_ms(&p, M12W_T_ATTENTION_MID_MS), 222000);
    CHECK_EQ(m12w_printer_duration_ms(&p, M12W_T_JOBEND_MS), 33000);
    CHECK_EQ(m12w_printer_duration_ms(&p, M12W_T_CLOSE_MS), 5000);
    CHECK_EQ(m12w_printer_duration_ms(&p, M12W_T_COUNT), 0);
    /* « a répondu » : seul l'écho au bon jeton le dit (M12W_PROBE_BY_ECHO) */
    mk_p3(&p, 0, 0, 0);
    CHECK_EQ(m12w_printer_answered(&p), 0);
    cap_begin();
    feed_dev(&p, 10001, "TRUE");
    CHECK_EQ(m12w_printer_answered(&p), M12W_PROBE_BY_ECHO ? 0 : 1);
    feed_str(&p, ECHO_OURS);
    CHECK_EQ(m12w_printer_answered(&p), 1);
    /* « panne fatale » suit le DERNIER état lu */
    CHECK_EQ(m12w_printer_fatal(&p), 0);
    feed_dev(&p, 50003, "FALSE");
    CHECK_EQ(m12w_printer_fatal(&p), 1);
    g_now += 600;
    feed_dev(&p, 10001, "TRUE");
    CHECK_EQ(m12w_printer_fatal(&p), 0);
    feed_dev(&p, 41102, "FALSE");
    CHECK_EQ(m12w_printer_fatal(&p), 0); /* récupérable n'est pas fatal */
    (void)cap_end();
}

/* ---------------------------------------------------------------- fermeture vue par une attente */

/* Une pompe de banc minimale, comme celles des autres bancs : elle ne rappelle RIEN (ni m12w_printer_closed ni emit.c) et rend -1 dès le
 * premier appel. C'est donc chaque ATTENTE du filtre qui doit dire la fermeture au différé (pump_turn) : sonde, intervention, frontière,
 * épilogue, JOB END. Sans cela un banc ou une pompe qui ne passe pas par emit.c perdrait le dernier état lu, comme avant P11. */
static unsigned g_closed_pump_calls;
static int closed_pump(void *ctx, int timeout_ms)
{
    (void)ctx;
    (void)timeout_ms;
    g_closed_pump_calls++;
    return -1;
}

/* Une pompe qui n'a rien reçu et ne dit rien : le canal est ouvert, aucun octet, le temps ne passe pas */
static int idle_pump(void *ctx, int timeout_ms)
{
    (void)ctx;
    (void)timeout_ms;
    return 0;
}

#define COVER_AFTER_MEDIA "STATE: -media-needed-error\nSTATE: +cover-open-error\nINFO: The printer cover is open: close it.\n"

/* A (bac manuel) est écrit ; B (capot ouvert) arrive 100 ms plus tard, dans le délai de 500 ms : différé. */
static void two_frames_second_deferred(m12w_printer *p)
{
    mk_probe(p);
    feed_dev(p, 41102, "FALSE");
    g_now += 100;
    feed_dev(p, 40021, "FALSE");
}

static void closed_through_every_wait(void)
{
    m12w_printer p;
    const char *out;

    for (int with_pump = 1; with_pump >= 0; with_pump--) {
        m12w_pump_fn pump = with_pump ? closed_pump : NULL;

        /* sonde */
        cap_begin();
        two_frames_second_deferred(&p);
        CHECK_EQ(p.has_pending, 1);
        g_closed_pump_calls = 0;
        CHECK_EQ(m12w_printer_probe(&p, pump, NULL, NULL), M12W_PROBE_CLOSED);
        out = cap_end();
        CHECK(strstr(out, COVER_AFTER_MEDIA) != NULL);
        CHECK_EQ(p.has_pending, 0);
        CHECK_EQ(p.closed, 1);
        CHECK_EQ(g_closed_pump_calls, with_pump ? 1u : 0u);
        CHECK(state_lines_balanced(out, 0));

        /* attente d'intervention avant le premier octet */
        cap_begin();
        two_frames_second_deferred(&p);
        g_closed_pump_calls = 0;
        CHECK_EQ(m12w_printer_wait_attention(&p, pump, NULL, NULL), M12W_ATTENTION_GO);
        out = cap_end();
        CHECK(strstr(out, COVER_AFTER_MEDIA) != NULL);
        CHECK_EQ(p.has_pending, 0);
        CHECK_EQ(p.closed, 1);
        CHECK(state_lines_balanced(out, 0));

        /* attente à une frontière : le tour de vidage voit déjà la fermeture */
        cap_begin();
        two_frames_second_deferred(&p);
        g_closed_pump_calls = 0;
        CHECK_EQ(m12w_printer_wait_frontier(&p, pump, NULL, NULL), M12W_ATTENTION_GO);
        out = cap_end();
        CHECK(strstr(out, COVER_AFTER_MEDIA) != NULL);
        CHECK_EQ(p.has_pending, 0);
        CHECK_EQ(p.closed, 1);
        CHECK(state_lines_balanced(out, 0));

        /* l'épilogue : un tour de vidage, sans autre attente */
        cap_begin();
        two_frames_second_deferred(&p);
        g_closed_pump_calls = 0;
        m12w_printer_epilogue_written(&p, pump, NULL);
        out = cap_end();
        CHECK(strstr(out, COVER_AFTER_MEDIA) != NULL);
        CHECK_EQ(p.has_pending, 0);
        CHECK_EQ(p.closed, 1);
        CHECK(state_lines_balanced(out, 0));

        /* l'attente du JOB END : l'épilogue a été marqué par une pompe qui ne dit rien (son vidage ne voit donc pas la fermeture), c'est
         * la BOUCLE d'attente qui la voit. Elle conclut sans canal (WARNING), le dernier état est affiché quand même */
        cap_begin();
        two_frames_second_deferred(&p);
        g_closed_pump_calls = 0;
        m12w_printer_epilogue_written(&p, with_pump ? idle_pump : NULL, NULL);
        CHECK_EQ(p.has_pending, with_pump ? 1 : 0);
        (void)m12w_printer_wait_job_end(&p, pump, NULL, NULL);
        out = cap_end();
        CHECK(strstr(out, COVER_AFTER_MEDIA) != NULL);
        CHECK_EQ(p.has_pending, 0);
        CHECK_EQ(p.closed, 1);
        CHECK(state_lines_balanced(out, 0));
        cap_begin();
        m12w_printer_finish(&p);
        CHECK_STR("retrait final de la dernière raison lue", cap_end(), "STATE: -cover-open-error\nINFO:\n");
    }

    /* témoin : un canal OUVERT ne ferme rien. Le tour de pompe qui rend 0 (le temps passe, avant le délai) ne lâche pas le différé, et le
     * filtre n'est pas déclaré fermé */
    cap_begin();
    two_frames_second_deferred(&p);
    pump_reset(NULL, 0);
    g_pump.stop_at = g_now + 200; /* l'attente s'arrête à 200 ms : B (écrit à 500 ms) n'est toujours que différé */
    CHECK_EQ(m12w_printer_probe(&p, fake_pump, &p, fake_stop), M12W_PROBE_STOPPED);
    out = cap_end();
    CHECK(strstr(out, "STATE: +cover-open-error") == NULL);
    CHECK_EQ(p.has_pending, 1);
    CHECK_EQ(p.closed, 0);
    cap_begin();
    m12w_printer_finish(&p);
    (void)cap_end();
}

int main(void)
{
    alarm(120); /* aucun banc ne dort : s'il pend, c'est un défaut, pas une attente */
    log_lines();
    durations();
    real_capture_job();
    real_capture_others();
    change_only_and_replace();
    unknown_codes();
    unknown_code_repeated_after_a_known_state();
    jobs_and_pages_say_nothing();
    debounce();
    line_cap();
    channel_closed();
    reasons_table();
    hostile_input();
    environment();
    clock_and_pending_edges();
    table_full_through_events();
    noise();
    tokens();
    echo_real_capture();
    probe_answers();
    probe_mute();
    probe_soft_info_replaced_by_state();
    probe_soft_message_kept_by_the_cap_stays_ours();
    retract_clears_the_info_of_the_shown_reason();
    probe_deadline_edges();
    probe_chatty_and_stale();
    probe_closed_and_stopped();
    probe_by_frame_fallback();
    attention_go();
    attention_waits_then_resolves();
    attention_times_out();
    attention_fatal();
    attention_closed_and_stopped();
    probe_then_attention();
    jobend_verdicts();
    jobend_before_the_epilogue();
    jobend_regime_b();
    jobend_regime_a();
    real_capture_p5();
    jobend_channel();
    frontier();
    write_timeouts_and_accessors();
    closed_through_every_wait();
    T_DONE();
}
