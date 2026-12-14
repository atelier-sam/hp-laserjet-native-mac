#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "emit.h"
#include "test.h"
#include "zjs.h"
#include "zjswalk.h"

/* WHY : un test qui attend un lecteur absent attend sans fin (build/test_emit, 2 jours dans poll, 24-26/10) ; garde = 10 × ~10 s. */
#define TEST_GUARD_S 100u

static m12w_job make_job(const char *title)
{
    m12w_job j;
    memset(&j, 0, sizeof j);
    snprintf(j.title, sizeof j.title, "%s", title);
    m12w_buf_init(&j.pjl, M12W_PJL_SETTINGS_MAX);
    static const char s[] = "@PJL SET DENSITY = 3\r\n";
    (void)m12w_buf_append(&j.pjl, s, sizeof s - 1);
    return j;
}

static m12w_page make_page(void)
{
    m12w_page p;
    memset(&p, 0, sizeof p);
    p.collate = 1;
    return p;
}

/* Vide un descripteur non bloquant dans un tampon (suffisant pour des écritures plus petites que le tuyau). */
static size_t slurp(int fd, uint8_t *buf, size_t cap)
{
    size_t n = 0;
    for (;;) {
        const ssize_t r = read(fd, buf + n, cap - n);
        if (r <= 0)
            break;
        n += (size_t)r;
    }
    return n;
}

static void set_nonblock(int fd)
{
    const int fl = fcntl(fd, F_GETFL);
    (void)fcntl(fd, F_SETFL, fl | O_NONBLOCK);
}

static void write_small(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    CHECK_EQ(e.started, 0);

    static const uint8_t data[] = "bonjour";
    CHECK_EQ(m12w_emit_write(&e, data, 7), M12W_OK);
    CHECK_EQ(m12w_emit_write(&e, NULL, 0), M12W_OK);
    CHECK_EQ(m12w_emit_write(NULL, data, 7), M12W_E_ARG);
    CHECK_EQ(m12w_emit_write(&e, NULL, 3), M12W_E_ARG);
    uint8_t got[64];
    CHECK_EQ(slurp(p[0], got, sizeof got), 7);
    CHECK(memcmp(got, "bonjour", 7) == 0);
    close(p[0]);
    close(p[1]);
}

static void begin_page_finish(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    m12w_buf pagebuf;
    m12w_buf_init(&pagebuf, 1024);
    CHECK_EQ(zjs_put_chunk(&pagebuf, ZJS_END_PAGE, NULL, 0), M12W_OK);

    /* sans préambule, pas de page : on ne livre jamais une page avant le début du flux */
    CHECK_EQ(m12w_emit_page(&e, &pagebuf), M12W_E_ARG);
    /* et finir sans rien avoir écrit ne produit AUCUN octet */
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
    uint8_t got[2048];
    CHECK_EQ(slurp(p[0], got, sizeof got), 0);

    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(e.started, 1);
    CHECK_EQ(m12w_emit_page(&e, &pagebuf), M12W_OK);
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
    CHECK_EQ(e.started, 0);
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK); /* deuxième fin : sans effet */

    const size_t n = slurp(p[0], got, sizeof got);
    static const char pre[] = "\033%-12345X@PJL USTATUS JOB=ON\r\n@PJL USTATUS PAGE=ON\r\n@PJL USTATUS DEVICE=ON\r\n"
                              "@PJL INFO STATUS\r\n@PJL JOB NAME=essai\r\n@PJL SET DENSITY = 3\r\n"
                              "@PJL ENTER LANGUAGE=ZJS\r\n";
    static const char epi[] = "\033%-12345X@PJL EOJ\r\n\033%-12345X";
    CHECK_EQ(n, (sizeof pre - 1) + 4 + 28 + 16 + 16 + (sizeof epi - 1)); /* préambule, JZJZ, START_DOC, END_PAGE, END_DOC, épilogue */
    CHECK(memcmp(got, pre, sizeof pre - 1) == 0);
    CHECK(memcmp(got + sizeof pre - 1, "JZJZ", 4) == 0);
    size_t pos = sizeof pre - 1 + 4;
    zw_chunk c;
    CHECK_EQ(zw_next(got, n - (sizeof epi - 1), &pos, &c), 1);
    CHECK_EQ(c.type, ZJS_START_DOC);
    CHECK_EQ(c.size, 28);
    CHECK_EQ(zw_item_type(&c, 0), ZJS_DMCOLLATE);
    CHECK_EQ(zw_item_value(&c, 0), 1);
    CHECK_EQ(zw_next(got, n - (sizeof epi - 1), &pos, &c), 1);
    CHECK_EQ(c.type, ZJS_END_PAGE);
    CHECK_EQ(zw_next(got, n - (sizeof epi - 1), &pos, &c), 1);
    CHECK_EQ(c.type, ZJS_END_DOC);
    CHECK_EQ(zw_next(got, n - (sizeof epi - 1), &pos, &c), 0);
    CHECK(memcmp(got + n - (sizeof epi - 1), epi, sizeof epi - 1) == 0);

    m12w_buf_free(&pagebuf);
    m12w_job_free(&j);
    close(p[0]);
    close(p[1]);
}

/* Un titre assaini ne peut pas faire sortir un autre travail PJL : rien d'autre que « JOB NAME=<titre> » avant ENTER. */
static void hostile_title_stays_a_name(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    char title[256];
    m12w_pjl_sanitize_title("x\r\n@PJL SET DENSITY = 5\r\n\033%-12345X@PJL EOJ", title);
    m12w_job j = make_job(title);
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    uint8_t got[2048];
    const size_t n = slurp(p[0], got, sizeof got);
    got[n < sizeof got ? n : sizeof got - 1] = '\0';
    int lines = 0, uel = 0;
    for (size_t i = 0; i < n; i++) {
        lines += got[i] == '\n';
        uel += got[i] == 0x1b;
    }
    CHECK_EQ(lines, 7); /* 3 USTATUS + INFO + JOB + réglage + ENTER : le titre n'a ajouté aucune ligne */
    CHECK_EQ(uel, 1);   /* un seul UEL, celui du début */
    m12w_job_free(&j);
    close(p[0]);
    close(p[1]);
}

/* Un gros envoi, un lecteur lent dans un autre processus : tout arrive, dans l'ordre. */
static void large_transfer(void)
{
    int data[2], res[2];
    CHECK_EQ(pipe(data), 0);
    CHECK_EQ(pipe(res), 0);
    const pid_t kid = fork();
    if (kid == 0) {
        close(data[1]);
        close(res[0]);
        uint8_t buf[1000];
        unsigned long long sum = 0, len = 0;
        ssize_t r;
        while ((r = read(data[0], buf, sizeof buf)) > 0) {
            for (ssize_t i = 0; i < r; i++)
                sum = sum * 31u + buf[i] + (len + (unsigned long long)i) % 251u;
            len += (unsigned long long)r;
            if (len < 200000)
                usleep(50); /* lecteur plus lent que l'écrivain au début : le tuyau se remplit */
        }
        char out[64];
        const int n = snprintf(out, sizeof out, "%llu %llu", len, sum);
        (void)write(res[1], out, (size_t)n);
        _exit(0);
    }
    close(data[0]);
    close(res[1]);
    const size_t N = 1500000;
    uint8_t *big = malloc(N);
    CHECK(big != NULL);
    unsigned long long sum = 0;
    for (size_t i = 0; i < N; i++) {
        big[i] = (uint8_t)(i * 7u + (i >> 8));
        sum = sum * 31u + big[i] + i % 251u;
    }
    m12w_emit e;
    m12w_emit_init(&e, data[1], -1);
    CHECK_EQ(m12w_emit_write(&e, big, N), M12W_OK);
    close(data[1]);
    char line[64] = "";
    const ssize_t r = read(res[0], line, sizeof line - 1);
    CHECK(r > 0);
    unsigned long long glen = 0, gsum = 0;
    CHECK_EQ(sscanf(line, "%llu %llu", &glen, &gsum), 2);
    CHECK_EQ(glen, N);
    CHECK(gsum == sum);
    int st = 0;
    CHECK(waitpid(kid, &st, 0) == kid && WIFEXITED(st));
    free(big);
    close(res[0]);
}

/* Le canal retour : on le vide, il ne bloque pas l'écriture, et sa fermeture ne fait pas tourner poll() à vide. */
static void back_channel(void)
{
    int out[2], back[2];
    CHECK_EQ(pipe(out), 0);
    CHECK_EQ(pipe(back), 0);
    set_nonblock(out[0]);
    set_nonblock(back[0]);
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    /* l'imprimante parle plus qu'un tuyau n'en tient : sans drain, le backend resterait bloqué */
    uint8_t status[4000];
    memset(status, 'S', sizeof status);
    const ssize_t w = write(back[1], status, sizeof status);
    CHECK_EQ(w, 4000);
    static const uint8_t data[] = "page";
    CHECK_EQ(m12w_emit_write(&e, data, 4), M12W_OK);
    uint8_t rest[8];
    CHECK_EQ(read(back[0], rest, sizeof rest) < 0 && errno == EAGAIN, 1); /* vidé par l'écriture */
    CHECK_EQ(e.back_fd, back[0]);

    /* fermeture côté backend : le canal est abandonné, l'écriture réussit quand même */
    close(back[1]);
    CHECK_EQ(m12w_emit_write(&e, data, 4), M12W_OK);
    CHECK_EQ(e.back_fd, -1);

    /* descripteur invalide : abandonné aussi */
    m12w_emit e2;
    m12w_emit_init(&e2, out[1], 99);
    CHECK_EQ(m12w_emit_write(&e2, data, 4), M12W_OK);
    CHECK_EQ(e2.back_fd, -1);
    close(back[0]);
    close(out[0]);
    close(out[1]);
}

/* Backend mort : EPIPE devient M12W_E_IO, le filtre ne meurt pas de SIGPIPE. */
static void broken_pipe(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    close(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    static const uint8_t data[] = "x";
    CHECK_EQ(m12w_emit_write(&e, data, 1), M12W_E_IO);
    close(p[1]);

    /* sortie fermée avant même l'écriture */
    m12w_emit_init(&e, 99, -1);
    CHECK_EQ(m12w_emit_write(&e, data, 1), M12W_E_IO);

    /* un préambule dont AUCUN octet n'est parti ne laisse pas de flux à clore : finish n'écrit rien (un END_DOC seul, sans
     * préambule, serait lui-même un flux fautif) */
    CHECK(pipe(p) == 0);
    close(p[0]);
    m12w_emit_init(&e, p[1], -1);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_IO);
    CHECK_EQ(e.started, 0);
    CHECK_EQ(e.torn, 0);
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
    m12w_job_free(&j);
    close(p[1]);
}

/* ---- ce qu'un flux coupé laisse derrière lui -------------------------------------------------------------------------
 * Deux états à ne pas confondre. Coupé ENTRE deux éléments (rien de la page en cours n'est parti) : le flux est propre,
 * finish le clôt (END_DOC + épilogue). Coupé AU MILIEU d'un élément (`torn`) : le début d'un chunk est parti, l'imprimante
 * attend le reste de ses données ; y ajouter END_DOC et l'épilogue en ferait des données de page, donc finish n'écrit
 * RIEN. Le drapeau d'arrêt d'emit.c est global et sans retour : chaque scénario tourne dans son propre processus. */

static int in_child(void (*fn)(void))
{
    (void)fflush(NULL);
    const pid_t kid = fork();
    if (kid == 0) {
        (void)alarm(TEST_GUARD_S); /* l'alarme ne passe pas par fork : sans elle un scénario figé survivrait à son parent */
        t_run = 0;
        t_fail = 0;
        fn();
        (void)fflush(NULL);
        _exit(t_fail != 0 ? 1 : 0);
    }
    int st = 0;
    CHECK(waitpid(kid, &st, 0) == kid);
    return WIFEXITED(st) ? WEXITSTATUS(st) : 99;
}

/* Remplit le tuyau jusqu'à EAGAIN ; rend le nombre d'octets entrés. L'extrémité d'écriture repasse en bloquant. */
static size_t fill_pipe(int wfd)
{
    static uint8_t chunk[4096];
    size_t total = 0;
    int fl = fcntl(wfd, F_GETFL);
    (void)fcntl(wfd, F_SETFL, fl | O_NONBLOCK);
    for (;;) {
        const ssize_t w = write(wfd, chunk, sizeof chunk);
        if (w <= 0)
            break;
        total += (size_t)w;
    }
    (void)fcntl(wfd, F_SETFL, fl & ~O_NONBLOCK);
    return total;
}

static uint8_t g_drain[1 << 20];

/* Rien n'est parti et un arrêt est demandé : pas de flux, rien à clore, rien d'écrit. */
static void scenario_stop_before_any_byte(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    const size_t filled = fill_pipe(p[1]);
    CHECK(raise(SIGTERM) == 0);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_STOP);
    CHECK_EQ(e.started, 0);
    CHECK_EQ(e.torn, 0);
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
    CHECK_EQ(slurp(p[0], g_drain, sizeof g_drain), filled); /* pas un octet de plus que ce que le test y avait mis */
    m12w_job_free(&j);
}

/* Arrêt entre deux éléments : le flux est propre, finish le clôt par END_DOC + épilogue. */
static void scenario_stop_between_elements(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    (void)slurp(p[0], g_drain, sizeof g_drain);
    (void)fill_pipe(p[1]);
    CHECK(raise(SIGTERM) == 0);
    m12w_buf page;
    m12w_buf_init(&page, 64);
    CHECK_EQ(zjs_put_chunk(&page, ZJS_END_PAGE, NULL, 0), M12W_OK);
    CHECK_EQ(m12w_emit_page(&e, &page), M12W_E_STOP); /* le tuyau est plein : pas un octet de la page n'est parti */
    CHECK_EQ(e.started, 1);
    CHECK_EQ(e.torn, 0);
    (void)slurp(p[0], g_drain, sizeof g_drain); /* l'imprimante se remet à lire */
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
    CHECK_EQ(e.started, 0);
    static const char epi[] = "\033%-12345X@PJL EOJ\r\n\033%-12345X";
    const size_t n = slurp(p[0], g_drain, sizeof g_drain);
    CHECK_EQ(n, 16 + (sizeof epi - 1)); /* END_DOC, épilogue : rien d'autre */
    size_t pos = 0;
    zw_chunk c;
    CHECK_EQ(zw_next(g_drain, 16, &pos, &c), 1);
    CHECK_EQ(c.type, ZJS_END_DOC);
    CHECK(memcmp(g_drain + 16, epi, sizeof epi - 1) == 0);
    m12w_buf_free(&page);
    m12w_job_free(&j);
}

/* SIGTERM pendant l'écriture d'une page vers un backend qui n'avale plus : la page est coupée, le flux est `torn`, finish
 * refuse et n'écrit rien (l'imprimante lirait END_DOC et l'épilogue comme la suite de la page). */
static void scenario_stop_in_the_middle_of_a_page(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    const pid_t me = getpid();
    if (fork() == 0) {
        usleep(300 * 1000);
        kill(me, SIGTERM);
        _exit(0);
    }
    static uint8_t big[300000];
    memset(big, 7, sizeof big);
    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    CHECK_EQ(m12w_emit_write(&e, big, sizeof big), M12W_E_STOP);
    clock_gettime(CLOCK_MONOTONIC, &t1);
    const double s = (double)(t1.tv_sec - t0.tv_sec) + (double)(t1.tv_nsec - t0.tv_nsec) / 1e9;
    /* La grâce (STOP_GRACE_MS, 2 s) se compte depuis le DERNIER octet accepté (write_all : `now - last_progress`), pas depuis le
     * signal : le tuyau est plein dès le début de l'appel, SIGTERM arrive à 0,3 s, et l'appel rend la main à ≈ 2,0 s (pas à 2,3 s).
     * BAS 1,98 s : un abandon au signal (0,3 s) ou au tour de poll (1 s) est le défaut visé. Pas de borne à 2,0 pile : write_all
     * compte en millisecondes ENTIÈRES (m12w_now_ms tronque), donc l'appel peut rendre la main à 1,9996 s de l'horloge de ce test.
     * Avec `> 2.0` il rougissait 2 fois sur 20 à vide (1,99995 s et 1,99987 s, le 27/10), 1 fois sur 20 sous charge.
     * HAUT 10 s : ne prouve que « pas indéfiniment » (sans la grâce, la boucle de poll() tourne tant que le tuyau reste plein, et la
     * garde de 100 s du programme ne dirait pas quel scénario). 2 s de retard pour un processus qui ne fait que dormir dans poll()
     * est déjà énorme ; 10 s ne dépend plus de la charge de la machine. */
    CHECK_BETWEEN(s, 1.98, 10.0);
    CHECK_EQ(e.torn, 1);
    CHECK_EQ(e.started, 1);
    (void)slurp(p[0], g_drain, sizeof g_drain);
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_IO);
    CHECK_EQ(e.started, 0);
    CHECK_EQ(slurp(p[0], g_drain, sizeof g_drain), 0); /* finish n'a rien ajouté */
    m12w_job_free(&j);
}

/* SIGTERM pendant l'écriture d'une page, mais le backend CONTINUE d'avaler (lentement) : la page en cours est finie, le
 * flux reste propre, et c'est à l'appelant, entre deux éléments, de s'arrêter (il voit le drapeau). Rien n'est coupé. */
static void scenario_stop_while_the_backend_keeps_reading(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    const pid_t reader = fork();
    if (reader == 0) {
        close(p[1]);
        uint8_t buf[1000];
        while (read(p[0], buf, sizeof buf) > 0)
            usleep(10 * 1000); /* ~100 Ko/s : les 400 Ko durent ~3,5 s, bien plus que le délai de grâce (2 s) : c'est l'ABSENCE de
                                * progrès qui fait renoncer, pas le temps écoulé depuis le signal */
        _exit(0);
    }
    close(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    const pid_t me = getpid();
    if (fork() == 0) {
        usleep(100 * 1000);
        kill(me, SIGTERM);
        _exit(0);
    }
    static uint8_t big[400000];
    CHECK_EQ(m12w_emit_write(&e, big, sizeof big), M12W_OK);
    CHECK_EQ(m12w_emit_stop_requested(), 1); /* le signal est bien arrivé pendant l'envoi */
    CHECK_EQ(e.torn, 0);
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK); /* et le flux se clôt */
    close(p[1]);
    int st = 0;
    (void)waitpid(reader, &st, 0);
    m12w_job_free(&j);
}

/* Le backend meurt en plein milieu d'un envoi : EPIPE après une écriture partielle, même état `torn`. */
static void scenario_backend_dies_in_the_middle_of_a_page(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    const pid_t reader = fork();
    if (reader == 0) {
        close(p[1]);
        usleep(200 * 1000);
        uint8_t buf[100];
        (void)read(p[0], buf, sizeof buf);
        _exit(0); /* ferme le tuyau : l'écrivain, bloqué sur un tuyau plein, reçoit EPIPE */
    }
    close(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    static uint8_t big[300000];
    CHECK_EQ(m12w_emit_write(&e, big, sizeof big), M12W_E_IO);
    CHECK_EQ(e.torn, 1);
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_IO);
    CHECK_EQ(e.started, 0);
    int st = 0;
    (void)waitpid(reader, &st, 0);
    m12w_job_free(&j);
}

/* Une limite de taille de fichier rend les coupures déterministes : le préambule est coupé en deux (torn), ou la limite
 * tombe pile entre deux éléments (propre, mais l'épilogue ne peut plus partir : finish le dit). */
static off_t file_size(int fd)
{
    return lseek(fd, 0, SEEK_END);
}

static void limit_file_size(rlim_t bytes)
{
    struct rlimit rl = {bytes, bytes};
    CHECK_EQ(setrlimit(RLIMIT_FSIZE, &rl), 0);
}

static void scenario_file_limit_cuts_the_preamble(void)
{
    (void)signal(SIGXFSZ, SIG_IGN);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    const int fd = fileno(f);
    limit_file_size(100);
    m12w_emit e;
    m12w_emit_init(&e, fd, -1);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_IO);
    CHECK_EQ(e.torn, 1);
    CHECK_EQ(e.started, 1); /* 100 octets sont partis : un flux existe, coupé */
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_IO);
    CHECK_EQ(file_size(fd), 100);
    m12w_job_free(&j);
}

static void scenario_file_limit_between_elements(void)
{
    (void)signal(SIGXFSZ, SIG_IGN);
    FILE *probe = tmpfile(), *f = tmpfile();
    CHECK(probe != NULL && f != NULL);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    m12w_emit e;
    m12w_emit_init(&e, fileno(probe), -1);
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    const off_t preamble = file_size(fileno(probe));
    CHECK(preamble > 0);
    limit_file_size((rlim_t)preamble); /* le préambule tient pile, rien de plus */
    m12w_emit_init(&e, fileno(f), -1);
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    m12w_buf page;
    m12w_buf_init(&page, 64);
    CHECK_EQ(zjs_put_chunk(&page, ZJS_END_PAGE, NULL, 0), M12W_OK);
    CHECK_EQ(m12w_emit_page(&e, &page), M12W_E_IO);
    CHECK_EQ(e.torn, 0); /* pas un octet de la page : coupure entre deux éléments */
    CHECK_EQ(e.started, 1);
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_IO); /* l'épilogue est tenté (le flux est propre) et ne peut pas partir */
    CHECK_EQ(e.started, 0);
    CHECK_EQ(file_size(fileno(f)), preamble);
    m12w_buf_free(&page);
    m12w_job_free(&j);
}

/* Arrêt demandé (le drapeau est levé AVANT le poll : aucun poll n'est interrompu), tuyau de sortie plein, et le backend parle
 * sans cesse sur le canal retour : chaque poll() rend « prêt » grâce au canal, jamais 0 ni EINTR. Rien du tampon n'est parti : l'arrêt
 * doit être vu au premier réveil du canal, pas après la fin du bavardage (revue terminale, 11/11/2026 : le drapeau n'était relu
 * que sur EINTR et sur poll()==0, SIGTERM restait ignoré tant que l'imprimante parlait). */
static void scenario_stop_while_the_back_channel_keeps_talking(void)
{
    int out[2], back[2];
    CHECK_EQ(pipe(out), 0);
    CHECK_EQ(pipe(back), 0);
    set_nonblock(out[0]);
    set_nonblock(back[0]);
    (void)fill_pipe(out[1]);
    const pid_t kid = fork();
    if (kid == 0) {
        (void)alarm(15); /* le fils ne survit jamais à un banc qui échoue */
        close(back[0]);
        for (int i = 0; i < 60; i++) { /* 600 ms de bavardage, un octet toutes les 10 ms */
            (void)!write(back[1], "x", 1);
            usleep(10 * 1000);
        }
        _exit(0);
    }
    close(back[1]);
    CHECK(raise(SIGTERM) == 0);
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    static const uint8_t more[100];
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, more, sizeof more), M12W_E_STOP);
    const long long dt = m12w_now_ms() - t0;
    /* Le seuil est large exprès (re-revue, 11/11/2026 : 300 ms dépendait de l'ordonnancement sur une machine chargée) : le défaut
     * visé rend la main après la fin du bavardage (0,6 s) plus un poll entier, soit plus de 1,6 s (5,5 s mesurés), jamais sous 1 s. */
    CHECK_BELOW(dt, 1000);
    CHECK_EQ(e.torn, 0);  /* pas un octet du tampon n'est parti */
    (void)kill(kid, SIGKILL);
    int st = 0;
    (void)waitpid(kid, &st, 0);
}

static void cut_streams(void)
{
    CHECK_EQ(in_child(scenario_stop_while_the_back_channel_keeps_talking), 0);
    CHECK_EQ(in_child(scenario_stop_before_any_byte), 0);
    CHECK_EQ(in_child(scenario_stop_between_elements), 0);
    CHECK_EQ(in_child(scenario_stop_in_the_middle_of_a_page), 0);
    CHECK_EQ(in_child(scenario_stop_while_the_backend_keeps_reading), 0);
    CHECK_EQ(in_child(scenario_backend_dies_in_the_middle_of_a_page), 0);
    CHECK_EQ(in_child(scenario_file_limit_cuts_the_preamble), 0);
    CHECK_EQ(in_child(scenario_file_limit_between_elements), 0);
}

/* SIGTERM de cupsd pendant une écriture bloquée (imprimante qui n'avale plus) : on rend la main sous deux secondes. */
static void stop_while_stalled(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[1]);
    uint8_t chunk[4096];
    memset(chunk, 0, sizeof chunk);
    while (write(p[1], chunk, sizeof chunk) > 0) /* remplit le tuyau jusqu'à EAGAIN */
        ;
    set_nonblock(p[1]);
    const int fl = fcntl(p[1], F_GETFL);
    (void)fcntl(p[1], F_SETFL, fl & ~O_NONBLOCK); /* écriture bloquante comme avec le vrai backend */

    m12w_emit_install_signals();
    CHECK_EQ(m12w_emit_stop_requested(), 0);
    const pid_t parent = getpid();
    const pid_t kid = fork();
    if (kid == 0) {
        usleep(300 * 1000);
        kill(parent, SIGTERM);
        _exit(0);
    }
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    uint8_t more[100000];
    memset(more, 1, sizeof more);
    struct timespec t0, t1;
    clock_gettime(CLOCK_MONOTONIC, &t0);
    const m12w_err err = m12w_emit_write(&e, more, sizeof more);
    clock_gettime(CLOCK_MONOTONIC, &t1);
    const double s = (double)(t1.tv_sec - t0.tv_sec) + (double)(t1.tv_nsec - t0.tv_nsec) / 1e9;
    CHECK_EQ(err, M12W_E_STOP);
    CHECK_BELOW(s, 2.5);
    CHECK_EQ(m12w_emit_stop_requested(), 1);
    int st = 0;
    (void)waitpid(kid, &st, 0);
    close(p[0]);
    close(p[1]);
}

/* ---- le puits du canal retour, la pompe et l'horloge exportée (P1) ---- */

typedef struct {
    uint8_t bytes[200000];
    size_t n;
    unsigned calls;      /* appels avec n > 0 */
    unsigned idle;       /* appels avec n == 0 : le temps a passé sans octet */
    size_t biggest;      /* le plus gros morceau reçu d'un coup */
    int idle_bad_args;   /* un appel n == 0 avec data != NULL */
} sink_rec;

static void rec_sink(const uint8_t *data, size_t n, void *ctx)
{
    sink_rec *r = ctx;
    if (n == 0) {
        r->idle++;
        if (data != NULL)
            r->idle_bad_args = 1;
        return;
    }
    r->calls++;
    if (n > r->biggest)
        r->biggest = n;
    if (r->n + n <= sizeof r->bytes)
        memcpy(r->bytes + r->n, data, n);
    r->n += n;
}

static long long elapsed_ms(long long t0)
{
    return m12w_now_ms() - t0;
}

static void now_is_monotonic(void)
{
    const long long a = m12w_now_ms();
    const long long b = m12w_now_ms();
    CHECK(b >= a);
    usleep(30 * 1000);
    const long long c = m12w_now_ms();
    CHECK_BETWEEN(c - b, 25, 5000); /* l'unité : des ms (30 s en µs = 30 000, en s = 0) ; le haut n'a pas à tenir sous charge */
}

/* Ce que le backend écrit sur le canal retour arrive au puits tel quel, dans l'ordre, pendant une écriture ; le puits NULL
 * jette sans que le backend se bloque. */
static void sink_gets_the_bytes(void)
{
    int out[2], back[2];
    CHECK_EQ(pipe(out), 0);
    CHECK_EQ(pipe(back), 0);
    set_nonblock(out[0]);
    set_nonblock(back[0]);
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    CHECK(e.sink == NULL);
    static sink_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);

    /* 60 000 octets d'un motif connu, plus de choses que n'en lit un tour ; l'écriture de 300 Ko fait assez de tours */
    uint8_t pat[60000];
    for (size_t i = 0; i < sizeof pat; i++)
        pat[i] = (uint8_t)((i * 7u + 3u) & 0xffu);
    CHECK_EQ(write(back[1], pat, sizeof pat), (ssize_t)sizeof pat);
    const size_t N = 300000;
    uint8_t *big = malloc(N);
    memset(big, 0x5a, N);
    int res[2];
    CHECK_EQ(pipe(res), 0);
    const pid_t kid = fork();
    if (kid == 0) { /* le lecteur de la sortie : vide `out` jusqu'à EOF */
        close(res[0]);
        close(out[1]);
        int fl = fcntl(out[0], F_GETFL);
        (void)fcntl(out[0], F_SETFL, fl & ~O_NONBLOCK);
        uint8_t buf[8192];
        size_t total = 0;
        for (;;) {
            const ssize_t r = read(out[0], buf, sizeof buf);
            if (r <= 0)
                break;
            total += (size_t)r;
        }
        (void)write(res[1], &total, sizeof total);
        _exit(0);
    }
    close(res[1]);
    close(out[0]);
    CHECK_EQ(m12w_emit_write(&e, big, N), M12W_OK);
    close(out[1]);
    size_t total = 0;
    CHECK_EQ(read(res[0], &total, sizeof total), (ssize_t)sizeof total);
    CHECK_EQ(total, N); /* la sortie n'a pas été touchée par la lecture du canal */
    int st = 0;
    CHECK(waitpid(kid, &st, 0) == kid && WIFEXITED(st));
    CHECK_EQ(rec.n, sizeof pat);
    CHECK(rec.n == sizeof pat && memcmp(rec.bytes, pat, sizeof pat) == 0);
    CHECK(rec.biggest <= 4096u && rec.calls >= 15u);
    CHECK_EQ(rec.idle_bad_args, 0);
    free(big);
    close(res[0]);
    close(back[1]);
    close(back[0]);
}

/* Un puits retiré : les octets sont lus (le backend ne se bloque pas) et jetés. */
static void no_sink_still_drains(void)
{
    int out[2], back[2];
    CHECK_EQ(pipe(out), 0);
    CHECK_EQ(pipe(back), 0);
    set_nonblock(out[0]);
    set_nonblock(back[0]);
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    static sink_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    m12w_emit_set_back_sink(&e, NULL, NULL);
    uint8_t junk[3000];
    memset(junk, 'J', sizeof junk);
    CHECK_EQ(write(back[1], junk, sizeof junk), (ssize_t)sizeof junk);
    CHECK_EQ(m12w_emit_pump(&e, 200), 1);
    uint8_t rest[8];
    CHECK_EQ(read(back[0], rest, sizeof rest) < 0 && errno == EAGAIN, 1);
    CHECK_EQ(rec.n, 0);
    CHECK_EQ(rec.calls + rec.idle, 0);
    close(out[0]);
    close(out[1]);
    close(back[0]);
    close(back[1]);
}

/* Un écrivain bloqué (la sortie est pleine) laisse poll() se réveiller sur son délai : le puits est prévenu que le temps passe
 * (n == 0), c'est ce qui permet à l'anti-rebond d'écrire un état différé alors que plus rien ne vient. */
static void idle_while_blocked(void)
{
    int out[2], back[2];
    CHECK_EQ(pipe(out), 0);
    CHECK_EQ(pipe(back), 0);
    set_nonblock(out[1]);
    uint8_t filler[4096];
    memset(filler, 'F', sizeof filler);
    size_t filled = 0;
    for (;;) { /* on remplit le tuyau jusqu'à EAGAIN */
        const ssize_t w = write(out[1], filler, sizeof filler);
        if (w <= 0)
            break;
        filled += (size_t)w;
    }
    CHECK(filled > 0);
    const int fl = fcntl(out[1], F_GETFL);
    (void)fcntl(out[1], F_SETFL, fl & ~O_NONBLOCK);
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    static sink_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    const pid_t kid = fork();
    if (kid == 0) { /* libère la sortie après 1,4 s */
        usleep(1400 * 1000);
        uint8_t buf[8192];
        set_nonblock(out[0]);
        while (read(out[0], buf, sizeof buf) > 0)
            ;
        _exit(0);
    }
    const long long t0 = m12w_now_ms();
    static const uint8_t data[] = "tail";
    CHECK_EQ(m12w_emit_write(&e, data, 4), M12W_OK);
    const long long dt = elapsed_ms(t0);
    CHECK_BETWEEN(dt, 1200, 3500);
    CHECK(rec.idle >= 1u && rec.idle <= 3u);
    CHECK_EQ(rec.calls, 0);
    CHECK_EQ(rec.idle_bad_args, 0);
    int st = 0;
    (void)waitpid(kid, &st, 0);
    close(out[0]);
    close(out[1]);
    close(back[0]);
    close(back[1]);
}

/* Le canal retour est lu PENDANT que la sortie est presque pleine : poll() annonce « écrivable » avec la place d'un PIPE_BUF
 * seulement, et un write() plus gros bloquerait dans le noyau, canal retour non surveillé (défaut de l'ancien WRITE_CHUNK de
 * 4096 sous macOS, où PIPE_BUF = 512). Ici l'état arrive 300 ms après le début de l'écriture ; le lecteur de la sortie
 * n'ouvre le tuyau qu'à 1,5 s : le puits doit avoir reçu l'état bien avant. */
typedef struct {
    long long first_ms;
    unsigned calls;
} stamp_rec;

static void stamp_sink(const uint8_t *data, size_t n, void *ctx)
{
    (void)data;
    stamp_rec *r = ctx;
    if (n > 0 && r->calls++ == 0)
        r->first_ms = m12w_now_ms();
}

static void back_channel_read_while_output_nearly_full(void)
{
    int out[2], back[2];
    CHECK_EQ(pipe(out), 0);
    CHECK_EQ(pipe(back), 0);
    set_nonblock(out[1]);
    uint8_t blk[512];
    memset(blk, 'F', sizeof blk);
    while (write(out[1], blk, sizeof blk) > 0)
        ; /* plein */
    uint8_t take[PIPE_BUF + 88];
    set_nonblock(out[0]);
    CHECK(read(out[0], take, sizeof take) > 0); /* un peu de place : POLLOUT, mais moins qu'un write() de 4096 */
    const int fl = fcntl(out[1], F_GETFL);
    (void)fcntl(out[1], F_SETFL, fl & ~O_NONBLOCK); /* écriture bloquante comme avec le vrai backend */
    const pid_t kid = fork();
    if (kid == 0) {
        alarm(15); /* le fils ne survit jamais à un banc qui échoue */
        usleep(300 * 1000);
        static const char frame[] = "@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\n\f";
        (void)!write(back[1], frame, sizeof frame - 1);
        close(back[0]);
        close(back[1]);
        close(out[1]); /* sinon sa propre copie du bout d'écriture l'empêche de voir la fin du flux */
        usleep(1200 * 1000); /* la sortie reste bouchée jusqu'à 1,5 s */
        int f2 = fcntl(out[0], F_GETFL);
        (void)fcntl(out[0], F_SETFL, f2 & ~O_NONBLOCK);
        uint8_t buf[8192];
        while (read(out[0], buf, sizeof buf) > 0)
            ;
        _exit(0);
    }
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    static stamp_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, stamp_sink, &rec);
    static uint8_t more[20000];
    memset(more, 2, sizeof more);
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, more, sizeof more), M12W_OK);
    const long long done = elapsed_ms(t0);
    CHECK_EQ(rec.calls, 1);
    CHECK_BETWEEN(rec.first_ms - t0, 250, 1000);
    CHECK_ATLEAST(done, 1300);
    close(out[1]);
    int st = 0;
    (void)waitpid(kid, &st, 0);
    close(out[0]);
    close(back[0]);
    close(back[1]);
}

/* Combien de fois SIGUSR1 a été reçu : le test du signal juge que le retour du pump est DÛ au signal, pas à autre chose. */
static volatile sig_atomic_t usr1_seen;

static void got_usr1(int sig)
{
    (void)sig;
    usr1_seen++;
}

/* Test du signal (voir pump_contract) : délai demandé au pump, LONG exprès ; il est jugé « rendu avant la moitié de ce délai ». */
#define PUMP_LONG_MS 10000
#define PUMP_ATTEMPTS 3 /* un retour prompt sur AU MOINS une tentative : voir pump_contract, point 2 */

/* Une tentative : un fils envoie UN SIGUSR1 au père 150 ms après que le père lui a dit « go » (tuyau), le père appelle aussitôt
 * m12w_emit_pump(PUMP_LONG_MS). Rend le retour du pump dans *ret, la durée dans *dt_ms, le nombre de signaux reçus dans *seen ;
 * 0 si le montage a tenu, -1 si pipe() ou fork() a échoué. Le fils est toujours tué et attendu avant le retour. */
static int pump_signal_attempt(m12w_emit *e, int *ret, long long *dt_ms, int *seen)
{
    int sync[2];
    if (pipe(sync) != 0)
        return -1;
    usr1_seen = 0;
    const pid_t me = getpid();
    const pid_t kid = fork();
    if (kid < 0) {
        close(sync[0]);
        close(sync[1]);
        return -1;
    }
    if (kid == 0) {
        (void)alarm(60); /* le fils ne survit jamais à un banc qui échoue (SIGALRM tue : pas de gestionnaire hérité) */
        char go;
        if (read(sync[0], &go, 1) == 1) {
            usleep(150 * 1000);
            (void)kill(me, SIGUSR1);
        }
        _exit(0);
    }
    /* Le fils ne compte ses 150 ms qu'à partir d'ici : le père TOURNE (il écrit), donc il est à quelques instructions de poll(). */
    int ok = write(sync[1], "g", 1) == 1;
    if (ok) {
        const long long t0 = m12w_now_ms();
        *ret = m12w_emit_pump(e, PUMP_LONG_MS);
        *dt_ms = elapsed_ms(t0);
        *seen = (int)usr1_seen;
    }
    (void)kill(kid, SIGKILL);
    int st = 0;
    (void)waitpid(kid, &st, 0);
    close(sync[0]);
    close(sync[1]);
    return ok ? 0 : -1;
}

/* m12w_emit_pump : rend 1 (octets lus), 0 (rien : délai ou signal), -1 (plus de canal) ; ne dépasse pas son délai. */
static void pump_contract(void)
{
    int back[2];
    CHECK_EQ(pipe(back), 0);
    m12w_emit e;
    m12w_emit_init(&e, -1, back[0]);
    static sink_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);

    /* silence : le délai est tenu, ni trop tôt ni trop tard, et le puits est prévenu du temps qui passe */
    long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_pump(&e, 150), 0);
    long long dt = elapsed_ms(t0);
    CHECK_BETWEEN(dt, 140, 700);
    CHECK_EQ(rec.idle, 1);
    CHECK_EQ(rec.calls, 0);

    /* un délai nul ou négatif ne bloque jamais */
    t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_pump(&e, 0), 0);
    CHECK_EQ(m12w_emit_pump(&e, -1), 0);
    CHECK_EQ(m12w_emit_pump(&e, -100000), 0);
    CHECK_BELOW(elapsed_ms(t0), 500); /* trois appels : le défaut visé (un tour de poll d'une seconde chacun, ou l'attente du délai) coûte 2 s au moins */

    /* des octets : rendus d'un coup, dans l'ordre */
    static const uint8_t frame[] = "@PJL INFO STATUS\r\nCODE=10209\r\n\f";
    CHECK_EQ(write(back[1], frame, sizeof frame - 1), (ssize_t)(sizeof frame - 1));
    t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_pump(&e, 5000), 1);
    CHECK_BELOW(elapsed_ms(t0), 2500); /* des octets prêts : le défaut visé attend le délai demandé (5 s) */
    CHECK_EQ(rec.n, sizeof frame - 1);
    CHECK(memcmp(rec.bytes, frame, sizeof frame - 1) == 0);

    /* plus qu'un tampon : plusieurs appels, chaque lecture au plus 4096 octets, rien ne se perd ni ne se mélange */
    uint8_t pat[10000];
    for (size_t i = 0; i < sizeof pat; i++)
        pat[i] = (uint8_t)((i * 31u) & 0xffu);
    CHECK_EQ(write(back[1], pat, sizeof pat), (ssize_t)sizeof pat);
    memset(&rec, 0, sizeof rec);
    unsigned rounds = 0;
    while (rec.n < sizeof pat && rounds++ < 10u)
        CHECK_EQ(m12w_emit_pump(&e, 1000), 1);
    CHECK_EQ(rec.n, sizeof pat);
    CHECK(memcmp(rec.bytes, pat, sizeof pat) == 0);
    CHECK_EQ(rounds, 3);
    CHECK(rec.biggest <= 4096u);

    /* un signal interrompt l'attente : 0 tout de suite, l'appelant regarde l'arrêt demandé.
     *
     * WHY ce montage. L'ancienne version envoyait UN SIGUSR1 depuis un fils fraîchement forké, 150 ms plus tard, et exigeait un retour
     * dans [100 ; 2000[ ms. Mesuré sous charge : 5 042 ms pour 5 000 demandées (rouge à la première passe, vert 3 fois sur 3 seul).
     * Un pump qui a attendu son délai ENTIER n'a reçu aucun signal pendant poll() ; lecture la plus simple : le signal est tombé
     * AVANT que le père y entre (hors de poll() un signal n'interrompt rien), le noyau ayant fait tourner le fils pendant que le
     * père attendait un processeur après le fork. Le défaut serait dans le test, pas dans le pump (le chiffre seul ne le prouve pas ;
     * le montage ci-dessous rend la question sans objet). Ici :
     *  1. le fils ne compte ses 150 ms qu'au « go » que le père lui écrit (tuyau) juste avant d'appeler le pump : le père tourne à ce
     *     moment-là, donc il est à quelques instructions de poll() ; l'ordre dans lequel le noyau sert père et fils après le fork ne
     *     peut plus faire tomber le signal avant poll() ;
     *  2. il reste l'intervalle entre ce « go » et l'entrée dans poll() : si le noyau garde le père hors du processeur plus de
     *     150 ms PILE là, le signal est perdu et le pump dort son délai. On rejoue donc (PUMP_ATTEMPTS) et l'on exige UN retour prompt.
     *     Un pump défectueux (poll() relancé après EINTR, ou délai dormi) ne rend jamais la main avant son délai, à AUCUNE tentative ;
     *     un pump correct n'échoue que si ce défaut d'ordonnancement se répète à chaque tentative ;
     *  3. le délai demandé est LONG (PUMP_LONG_MS) et la borne en est la moitié : ce qui est jugé n'est plus « le fils a été servi en
     *     moins de N ms » mais « le pump a rendu la main bien avant son délai » ;
     *  4. le gestionnaire compte ses passages : le retour est dû au signal, pas à autre chose.
     * Plus de borne basse : elle ne jugeait que le retard du fils. Que le pump TIENNE son délai sans signal, c'est le premier cas de
     * cette fonction (150 ms, borne basse 140). */
    struct sigaction sa, old;
    memset(&sa, 0, sizeof sa);
    sigemptyset(&sa.sa_mask);
    sa.sa_handler = got_usr1; /* sans SA_RESTART : poll() rend EINTR */
    CHECK_EQ(sigaction(SIGUSR1, &sa, &old), 0);
    int prompt = 0;
    long long tries_ms[PUMP_ATTEMPTS] = {0};
    for (int k = 0; k < PUMP_ATTEMPTS && !prompt; k++) {
        int ret = -9, seen = 0;
        long long took = 0;
        CHECK_EQ(pump_signal_attempt(&e, &ret, &took, &seen), 0);
        tries_ms[k] = took;
        CHECK_EQ(ret, 0); /* délai écoulé ou signal : jamais -1 (« plus de canal ») ni 1 (« octets lus ») */
        prompt = took < PUMP_LONG_MS / 2 && seen >= 1;
    }
    if (!prompt) {
        fprintf(stderr, "%s:%d: ECHEC: aucun retour du pump avant %d ms en %d tentatives (durées en ms :", __FILE__, __LINE__,
                PUMP_LONG_MS / 2, PUMP_ATTEMPTS);
        for (int k = 0; k < PUMP_ATTEMPTS; k++)
            fprintf(stderr, " %lld", tries_ms[k]);
        fprintf(stderr, ")\n");
    }
    CHECK(prompt);
    /* Le seul SIGUSR1 envoyé est arrivé (le fils est attendu) ; on l'ignore tout de même AVANT de rendre l'action d'origine, sans
     * quoi un signal encore en attente, avec l'action par défaut, tuerait le programme de test. */
    struct sigaction ign;
    memset(&ign, 0, sizeof ign);
    sigemptyset(&ign.sa_mask);
    ign.sa_handler = SIG_IGN;
    CHECK_EQ(sigaction(SIGUSR1, &ign, NULL), 0);
    CHECK_EQ(sigaction(SIGUSR1, &old, NULL), 0);
    CHECK(e.back_fd == back[0]); /* un signal n'est pas une panne du canal */

    /* le backend écrit puis ferme : les octets d'abord, la fin ensuite, et plus jamais d'interrogation */
    memset(&rec, 0, sizeof rec);
    CHECK_EQ(write(back[1], frame, sizeof frame - 1), (ssize_t)(sizeof frame - 1));
    close(back[1]);
    CHECK_EQ(m12w_emit_pump(&e, 1000), 1);
    CHECK_EQ(rec.n, sizeof frame - 1);
    CHECK_EQ(m12w_emit_pump(&e, 1000), -1);
    CHECK_EQ(e.back_fd, -1);
    t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_pump(&e, 5000), -1); /* plus de canal : ne dort pas */
    CHECK_BELOW(elapsed_ms(t0), 1000); /* le défaut visé dort le délai demandé (5 s) */
    close(back[0]);

    /* descripteur invalide, ou aucun canal */
    m12w_emit bad;
    m12w_emit_init(&bad, -1, 99);
    CHECK_EQ(m12w_emit_pump(&bad, 100), -1);
    CHECK_EQ(bad.back_fd, -1);
    m12w_emit none;
    m12w_emit_init(&none, -1, -1);
    CHECK_EQ(m12w_emit_pump(&none, 100), -1);
    CHECK_EQ(m12w_emit_pump(NULL, 100), -1);
}

/* Un canal qui parle sans arrêt ne fait pas dépasser le délai de la pompe : elle rend la main après une lecture. */
static void pump_with_chatty_channel(void)
{
    int back[2];
    CHECK_EQ(pipe(back), 0);
    set_nonblock(back[1]);
    m12w_emit e;
    m12w_emit_init(&e, -1, back[0]);
    static sink_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    uint8_t chunk[4096];
    memset(chunk, 'C', sizeof chunk);
    for (int i = 0; i < 8; i++)
        (void)write(back[1], chunk, sizeof chunk);
    const long long t0 = m12w_now_ms();
    for (int i = 0; i < 8; i++)
        CHECK_EQ(m12w_emit_pump(&e, 10000), 1);
    CHECK_BELOW(elapsed_ms(t0), 5000); /* huit appels, octets prêts : le défaut visé attend le délai demandé (10 s) à chacun */
    CHECK_EQ(rec.n, 8u * 4096u);
    close(back[0]);
    close(back[1]);
}

/* ---- P2 : la porte entre les deux écritures du préambule --------------------------------------------------------------
 * La sortie est un fichier (ce qui est déjà parti se relit à tout instant, pread) et le canal retour un tuyau dont l'autre
 * bout reste ouvert (= un canal VIVANT) ou non. Le flux de RÉFÉRENCE est celui d'un m12w_emit sans porte : le préambule de HP,
 * en un seul write. */

/* Premier indice de `needle` dans h[0..n), ou -1 ; memmem n'est pas partout (Linux veut _GNU_SOURCE). */
static long find_bytes(const uint8_t *h, size_t n, const char *needle)
{
    const size_t m = strlen(needle);
    for (size_t i = 0; i + m <= n; i++)
        if (memcmp(h + i, needle, m) == 0)
            return (long)i;
    return -1;
}

static size_t count_bytes(const uint8_t *h, size_t n, const char *needle)
{
    const size_t m = strlen(needle);
    size_t c = 0;
    for (size_t i = 0; i + m <= n; i++)
        if (memcmp(h + i, needle, m) == 0)
            c++;
    return c;
}

#define GATE_TOKEN "ab12-cd34-0"
#define GATE_ECHO "@PJL ECHO " GATE_TOKEN "\r\n"
#define INFO_STATUS "@PJL INFO STATUS\r\n"

typedef struct {
    int out_fd;
    unsigned calls;
    m12w_err verdict;
    uint8_t seen[4096]; /* ce qui était DÉJÀ parti quand la porte a été appelée */
    size_t seen_n;
    int token_ok;       /* l'émetteur avait posé le bon jeton avant d'appeler */
    int started_at_call;
} gate_spy;

static size_t file_bytes(int fd, uint8_t *out, size_t cap)
{
    const off_t size = lseek(fd, 0, SEEK_END);
    if (size <= 0 || (size_t)size > cap)
        return 0;
    const ssize_t r = pread(fd, out, (size_t)size, 0);
    return r > 0 ? (size_t)r : 0;
}

static m12w_err spy_gate(m12w_emit *e, void *ctx)
{
    gate_spy *g = ctx;
    g->calls++;
    g->seen_n = file_bytes(g->out_fd, g->seen, sizeof g->seen);
    g->token_ok = e->gate_token != NULL && strcmp(e->gate_token, GATE_TOKEN) == 0;
    g->started_at_call = e->started;
    return g->verdict;
}

/* Le préambule de HP pour ce titre, à l'octet : un m12w_emit sans porte, sans canal retour. */
static size_t reference_stream(const char *title, uint8_t *out, size_t cap)
{
    FILE *f = tmpfile();
    CHECK(f != NULL);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), -1);
    m12w_job j = make_job(title);
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    const size_t n = file_bytes(fileno(f), out, cap);
    m12w_job_free(&j);
    (void)fclose(f);
    return n;
}

static size_t split_of(const uint8_t *ref, size_t n)
{
    const size_t m = sizeof INFO_STATUS - 1u;
    for (size_t i = 0; i + m <= n; i++)
        if (memcmp(ref + i, INFO_STATUS, m) == 0)
            return i + m;
    return 0;
}

/* ref[0..split) + ligne d'écho + ref[split..) */
static size_t with_echo(const uint8_t *ref, size_t n, size_t split, uint8_t *out)
{
    const size_t el = sizeof GATE_ECHO - 1u;
    memcpy(out, ref, split);
    memcpy(out + split, GATE_ECHO, el);
    memcpy(out + split + el, ref + split, n - split);
    return n + el;
}

static void uri_guard(void)
{
    CHECK_EQ(m12w_emit_uri_probes("usb://HP/LaserJet%20Pro%20M12w?serial=ABC"), 1);
    CHECK_EQ(m12w_emit_uri_probes("usb:"), 1);
    CHECK_EQ(m12w_emit_uri_probes("socket://192.0.2.50:9100"), 1);
    CHECK_EQ(m12w_emit_uri_probes("socket:"), 1);
    /* la liste est FERMÉE : tout le reste garde le comportement d'avant (ni sonde, ni écho, ni attente) */
    CHECK_EQ(m12w_emit_uri_probes(NULL), 0);
    CHECK_EQ(m12w_emit_uri_probes(""), 0);
    CHECK_EQ(m12w_emit_uri_probes("ipp://imprimante.local/ipp/print"), 0);
    CHECK_EQ(m12w_emit_uri_probes("ipps://imprimante.local/ipp/print"), 0);
    CHECK_EQ(m12w_emit_uri_probes("dnssd://HP%20LaserJet._ipp._tcp.local./"), 0);
    CHECK_EQ(m12w_emit_uri_probes("lpd://192.0.2.50/queue"), 0);
    CHECK_EQ(m12w_emit_uri_probes("http://x/"), 0);
    CHECK_EQ(m12w_emit_uri_probes("file:///tmp/sortie"), 0);
    CHECK_EQ(m12w_emit_uri_probes("USB://HP/x"), 0); /* cupsd écrit le schéma en minuscules */
    CHECK_EQ(m12w_emit_uri_probes(" usb://HP/x"), 0);
    CHECK_EQ(m12w_emit_uri_probes("usb"), 0); /* le « : » fait partie du schéma */
    CHECK_EQ(m12w_emit_uri_probes("usbx://HP/x"), 0);
    CHECK_EQ(m12w_emit_uri_probes("socket"), 0);
    CHECK_EQ(m12w_emit_uri_probes("sockets://x"), 0);
    CHECK_EQ(m12w_emit_uri_probes("xusb://HP/x"), 0);
}

/* Le canal est-il vivant : chaque forme que fd 3 peut prendre. Un canal jugé mort est lâché (back_fd = -1). */
static void channel_alive_cases(void)
{
    m12w_emit e;
    int p[2];
    m12w_emit_init(&e, -1, -1);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0); /* pas de canal du tout */
    CHECK_EQ(m12w_emit_channel_alive(NULL), 0);

    /* tuyau, écriture ouverte, rien en attente : vivant, et on n'a rien lu ni lâché */
    CHECK_EQ(pipe(p), 0);
    m12w_emit_init(&e, -1, p[0]);
    CHECK_EQ(m12w_emit_channel_alive(&e), 1);
    CHECK_EQ(e.back_fd, p[0]);

    /* des octets périmés en attente : vivant (un canal qui a parlé existe), et ils vont au puits */
    static sink_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    CHECK_EQ(write(p[1], "stale", 5), 5);
    CHECK_EQ(m12w_emit_channel_alive(&e), 1);
    CHECK_EQ(rec.n, 5);
    CHECK(memcmp(rec.bytes, "stale", 5) == 0);
    CHECK_EQ(e.back_fd, p[0]);

    /* l'écriture se ferme alors qu'il n'y a plus rien : mort, lâché */
    close(p[1]);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(e.back_fd, -1);
    close(p[0]);

    /* l'écriture se ferme avec des octets encore en attente : mort quand même (HUP), mais ces octets sont donnés au puits */
    CHECK_EQ(pipe(p), 0);
    m12w_emit_init(&e, -1, p[0]);
    memset(&rec, 0, sizeof rec);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    CHECK_EQ(write(p[1], "tail", 4), 4);
    close(p[1]);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(rec.n, 4);
    close(p[0]);

    /* /dev/null (`3</dev/null`, le jeu d'or) : fin de fichier, ou POLLNVAL sous macOS : pas de canal */
    const int nul = open("/dev/null", O_RDONLY);
    CHECK(nul >= 0);
    m12w_emit_init(&e, -1, nul);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(e.back_fd, -1);
    close(nul);

    /* descripteur fermé ou jamais ouvert */
    m12w_emit_init(&e, -1, 99);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(e.back_fd, -1);

    /* le bout d'ÉCRITURE d'un tuyau (fd 3 ouvert en écriture seule) : aucune réponse n'en viendra, et poll() n'y signale rien
     * sous macOS : il ne doit jamais passer pour vivant */
    CHECK_EQ(pipe(p), 0);
    m12w_emit_init(&e, -1, p[1]);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(e.back_fd, -1);
    close(p[0]);
    close(p[1]);

    /* un fichier vide : fin de fichier, pas de canal ; un fichier qui a du contenu : des octets lus, vivant */
    FILE *f = tmpfile();
    CHECK(f != NULL);
    m12w_emit_init(&e, -1, fileno(f));
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(e.back_fd, -1);
    CHECK_EQ(write(fileno(f), "x", 1), 1);
    CHECK_EQ(lseek(fileno(f), 0, SEEK_SET), 0);
    m12w_emit_init(&e, -1, fileno(f));
    CHECK_EQ(m12w_emit_channel_alive(&e), 1);
    (void)fclose(f);
}

/* ---- l'appel de fermeture du canal retour (P11) ---- */

/* Ce que le puits d'état saura au moment où emit.c le prévient : combien d'octets il a déjà reçus (tous ceux du canal, jamais un
 * octet après), et si le descripteur est déjà lâché (le puits n'a plus de raison d'interroger le canal). */
typedef struct {
    unsigned calls;
    size_t sink_bytes_at_call;
    int back_fd_at_call;
    const sink_rec *rec;
    const m12w_emit *e;
} closed_rec;

static void rec_closed(void *ctx)
{
    closed_rec *c = ctx;
    c->calls++;
    c->sink_bytes_at_call = c->rec != NULL ? c->rec->n : 0u;
    c->back_fd_at_call = c->e != NULL ? c->e->back_fd : -2;
}

/* poll() en erreur autre que EINTR dans m12w_emit_pump : le canal est perdu, et le puits le sait. EINVAL se provoque par une limite de
 * descripteurs à 0 (poll refuse nfds > RLIMIT_NOFILE : macOS et Linux), dans un processus fils pour ne pas la garder. */
static void scenario_pump_poll_error(void)
{
    int back[2];
    CHECK_EQ(pipe(back), 0);
    m12w_emit e;
    m12w_emit_init(&e, -1, back[0]);
    closed_rec cl;
    memset(&cl, 0, sizeof cl);
    cl.e = &e;
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    struct rlimit rl;
    CHECK_EQ(getrlimit(RLIMIT_NOFILE, &rl), 0);
    rl.rlim_cur = 0;
    CHECK_EQ(setrlimit(RLIMIT_NOFILE, &rl), 0);
    CHECK_EQ(m12w_emit_pump(&e, 10), -1);
    CHECK_EQ(cl.calls, 1);
    CHECK_EQ(cl.back_fd_at_call, -1);
    CHECK_EQ(m12w_emit_pump(&e, 10), -1);
    CHECK_EQ(cl.calls, 1);
}

/* La fermeture du canal retour est DITE au puits, une fois, quel que soit l'endroit où elle est constatée : sans cela le changement
 * d'état différé par l'anti-rebond n'avait aucune autre occasion de s'écrire (src/printer.c, m12w_printer_closed). */
static void closed_callback(void)
{
    int out[2], back[2];
    static sink_rec rec;
    closed_rec cl;

    /* fin de fichier APRÈS des octets : les octets d'abord (un tour de pompe), puis la fermeture, une seule fois */
    CHECK_EQ(pipe(out), 0);
    CHECK_EQ(pipe(back), 0);
    set_nonblock(out[0]);
    set_nonblock(back[0]);
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    CHECK(e.on_closed == NULL); /* personne n'est prévenu par défaut */
    memset(&rec, 0, sizeof rec);
    memset(&cl, 0, sizeof cl);
    cl.rec = &rec;
    cl.e = &e;
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    CHECK_EQ(write(back[1], "ab", 2), 2);
    close(back[1]);
    CHECK_EQ(m12w_emit_pump(&e, 200), 1); /* les octets */
    CHECK_EQ(rec.n, 2);
    CHECK_EQ(cl.calls, 0); /* pas encore : le canal n'a pas dit sa fin */
    CHECK_EQ(m12w_emit_pump(&e, 200), -1); /* la fin de fichier */
    CHECK_EQ(cl.calls, 1);
    CHECK_EQ(cl.sink_bytes_at_call, 2); /* après les derniers octets remis au puits */
    CHECK_EQ(cl.back_fd_at_call, -1);   /* le descripteur est déjà lâché */
    CHECK_EQ(m12w_emit_pump(&e, 200), -1);
    CHECK_EQ(m12w_emit_pump(&e, 200), -1);
    CHECK_EQ(cl.calls, 1); /* une seule fois, même si on continue de pomper */
    close(back[0]);

    /* fermeture sans aucun octet (HUP) : prévenu quand même */
    CHECK_EQ(pipe(back), 0);
    set_nonblock(back[0]);
    m12w_emit_init(&e, out[1], back[0]);
    memset(&cl, 0, sizeof cl);
    cl.e = &e;
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    close(back[1]);
    CHECK_EQ(m12w_emit_pump(&e, 200), -1);
    CHECK_EQ(cl.calls, 1);
    CHECK_EQ(cl.back_fd_at_call, -1);
    close(back[0]);

    /* constatée PENDANT une écriture (le backend ferme pendant que la sortie est occupée) : l'écriture réussit, le puits est prévenu */
    CHECK_EQ(pipe(back), 0);
    set_nonblock(back[0]);
    m12w_emit_init(&e, out[1], back[0]);
    memset(&rec, 0, sizeof rec);
    memset(&cl, 0, sizeof cl);
    cl.rec = &rec;
    cl.e = &e;
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    CHECK_EQ(write(back[1], "xyz", 3), 3);
    close(back[1]);
    static const uint8_t data[] = "page";
    for (int i = 0; i < 4 && cl.calls == 0; i++)
        CHECK_EQ(m12w_emit_write(&e, data, 4), M12W_OK);
    CHECK_EQ(cl.calls, 1);
    CHECK_EQ(cl.sink_bytes_at_call, 3);
    CHECK_EQ(e.back_fd, -1);
    CHECK_EQ(m12w_emit_write(&e, data, 4), M12W_OK);
    CHECK_EQ(cl.calls, 1);
    close(back[0]);
    close(out[0]);
    close(out[1]);

    /* descripteur invalide, bout d'écriture d'un tuyau, /dev/null, fichier vide : chacun est jugé fermé par m12w_emit_channel_alive,
     * et le puits en est prévenu une seule fois (le second appel ne voit plus de canal) */
    int p[2];
    m12w_emit_init(&e, -1, 99);
    memset(&cl, 0, sizeof cl);
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(cl.calls, 1);

    CHECK_EQ(pipe(p), 0);
    m12w_emit_init(&e, -1, p[1]);
    memset(&cl, 0, sizeof cl);
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(cl.calls, 1);
    close(p[0]);
    close(p[1]);

    const int nul = open("/dev/null", O_RDONLY);
    CHECK(nul >= 0);
    m12w_emit_init(&e, -1, nul);
    memset(&cl, 0, sizeof cl);
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    CHECK_EQ(m12w_emit_channel_alive(&e), 0);
    CHECK_EQ(cl.calls, 1);
    close(nul);

    /* un descripteur invalide au milieu d'une pompe (POLLNVAL rendu par poll) : prévenu aussi */
    m12w_emit_init(&e, -1, 99);
    memset(&cl, 0, sizeof cl);
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    CHECK_EQ(m12w_emit_pump(&e, 20), -1);
    CHECK_EQ(cl.calls, 1);

    CHECK_EQ(in_child(scenario_pump_poll_error), 0);

    /* un canal VIVANT ne prévient personne, ni pendant les tours de pompe sans octet ni à la lecture d'octets périmés */
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit_init(&e, -1, p[0]);
    memset(&rec, 0, sizeof rec);
    memset(&cl, 0, sizeof cl);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    m12w_emit_set_back_closed(&e, rec_closed, &cl);
    CHECK_EQ(m12w_emit_channel_alive(&e), 1);
    CHECK_EQ(m12w_emit_pump(&e, 20), 0);
    CHECK_EQ(write(p[1], "live", 4), 4);
    CHECK_EQ(m12w_emit_pump(&e, 200), 1);
    CHECK_EQ(m12w_emit_pump(&e, 20), 0);
    CHECK_EQ(cl.calls, 0);
    /* puis il se ferme : prévenu une fois ; débrancher l'appel (NULL) avant la fermeture n'appelle personne */
    m12w_emit_set_back_closed(&e, NULL, NULL);
    close(p[1]);
    CHECK_EQ(m12w_emit_pump(&e, 200), -1);
    CHECK_EQ(cl.calls, 0);
    close(p[0]);

    /* sans appel branché (le défaut), une fermeture reste sans effet de bord : c'est le cas de tous les bancs d'avant P11 */
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit_init(&e, -1, p[0]);
    close(p[1]);
    CHECK_EQ(m12w_emit_pump(&e, 200), -1);
    close(p[0]);
}

/* Sans porte, ou avec un canal mort : le préambule de HP à l'octet, en un seul write, et la porte n'est jamais appelée. */
static void gate_dead_channel_is_hp_stream(void)
{
    uint8_t ref[4096], got[4096];
    const size_t nref = reference_stream("essai", ref, sizeof ref);
    CHECK(nref > 100);

    /* /dev/null en fd 3 */
    const int nul = open("/dev/null", O_RDONLY);
    FILE *f = tmpfile();
    CHECK(f != NULL && nul >= 0);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), nul);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(spy.calls, 0);
    CHECK_EQ(e.started, 1);
    CHECK_EQ(e.gate_refused, 0);
    const size_t n = file_bytes(fileno(f), got, sizeof got);
    CHECK_EQ(n, nref);
    CHECK(n == nref && memcmp(got, ref, n) == 0); /* strictement égal à la référence : pas un octet de plus */
    CHECK_EQ(count_bytes(got, n, "ECHO"), 0);
    close(nul);
    (void)fclose(f);

    /* pas de descripteur de retour du tout */
    f = tmpfile();
    CHECK(f != NULL);
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit_init(&e, fileno(f), -1);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(spy.calls, 0);
    CHECK_EQ(file_bytes(fileno(f), got, sizeof got), nref);
    CHECK(memcmp(got, ref, nref) == 0);
    (void)fclose(f);

    /* canal retour dont l'écriture est fermée */
    int back[2];
    CHECK_EQ(pipe(back), 0);
    close(back[1]);
    f = tmpfile();
    CHECK(f != NULL);
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(spy.calls, 0);
    CHECK_EQ(file_bytes(fileno(f), got, sizeof got), nref);
    CHECK(memcmp(got, ref, nref) == 0);
    close(back[0]);
    (void)fclose(f);
    m12w_job_free(&j);
}

/* Un canal VIVANT, une porte qui laisse passer : référence + exactement la ligne d'écho, au bon endroit, et le préambule de HP
 * reconstitué à l'identique en ôtant cette ligne. */
static void gate_live_channel_adds_exactly_the_echo(void)
{
    uint8_t ref[4096], want[4096], got[4096];
    const size_t nref = reference_stream("essai", ref, sizeof ref);
    const size_t split = split_of(ref, nref);
    CHECK(split > 0 && split < nref);
    const size_t nwant = with_echo(ref, nref, split, want);

    int back[2];
    CHECK_EQ(pipe(back), 0);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(spy.calls, 1);
    CHECK_EQ(spy.token_ok, 1);
    CHECK_EQ(spy.started_at_call, 0); /* pas de flux commencé tant que la porte n'a pas dit oui */
    CHECK_EQ(e.started, 1);
    CHECK_EQ(e.gate_refused, 0);

    /* à l'appel de la porte, EXACTEMENT l'écriture 1 : le préambule de HP jusqu'à INFO STATUS, puis l'écho, rien d'autre */
    const size_t el = sizeof GATE_ECHO - 1u;
    CHECK_EQ(spy.seen_n, split + el);
    CHECK(spy.seen_n == split + el && memcmp(spy.seen, ref, split) == 0);
    CHECK(spy.seen_n == split + el && memcmp(spy.seen + split, GATE_ECHO, el) == 0);

    /* le flux entier : la référence + la ligne d'écho au bon endroit, rien de différent ailleurs */
    const size_t n = file_bytes(fileno(f), got, sizeof got);
    CHECK_EQ(n, nwant);
    CHECK(n == nwant && memcmp(got, want, n) == 0);

    /* l'identité de concaténation : écriture 1 sans la ligne d'écho, puis écriture 2, redonnent le flux de HP */
    uint8_t cat[4096];
    memcpy(cat, got, split);
    memcpy(cat + split, got + split + el, n - split - el);
    CHECK(memcmp(cat, ref, nref) == 0);
    CHECK_EQ(n - el, nref);

    m12w_job_free(&j);
    close(back[0]);
    close(back[1]);
    (void)fclose(f);
}

/* Octets périmés déjà sur le canal : il vit, l'écho part, les octets vont au puits. */
static void gate_live_channel_with_stale_bytes(void)
{
    uint8_t ref[4096], want[4096], got[4096];
    const size_t nref = reference_stream("essai", ref, sizeof ref);
    const size_t nwant = with_echo(ref, nref, split_of(ref, nref), want);
    int back[2];
    CHECK_EQ(pipe(back), 0);
    CHECK_EQ(write(back[1], "@PJL INFO STATUS\r\nCODE=10001\r\n\f", 32), 32);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    static sink_rec rec;
    memset(&rec, 0, sizeof rec);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_back_sink(&e, rec_sink, &rec);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(spy.calls, 1);
    CHECK_EQ(rec.n, 32);
    const size_t n = file_bytes(fileno(f), got, sizeof got);
    CHECK_EQ(n, nwant);
    CHECK(n == nwant && memcmp(got, want, n) == 0);
    m12w_job_free(&j);
    close(back[0]);
    close(back[1]);
    (void)fclose(f);
}

/* La porte refuse : pas un octet de plus que l'écriture 1 (surtout pas un UEL isolé), rien à clore. */
static void gate_refusal_writes_nothing_more(void)
{
    uint8_t ref[4096], got[4096];
    const size_t nref = reference_stream("essai", ref, sizeof ref);
    const size_t split = split_of(ref, nref);
    const size_t el = sizeof GATE_ECHO - 1u;
    static const m12w_err VERDICTS[] = {M12W_E_TIMEOUT, M12W_E_STOP, M12W_E_IO, M12W_E_ARG};
    for (size_t i = 0; i < sizeof VERDICTS / sizeof VERDICTS[0]; i++) {
        int back[2];
        CHECK_EQ(pipe(back), 0);
        FILE *f = tmpfile();
        CHECK(f != NULL);
        gate_spy spy;
        memset(&spy, 0, sizeof spy);
        spy.out_fd = fileno(f);
        spy.verdict = VERDICTS[i];
        m12w_emit e;
        m12w_emit_init(&e, fileno(f), back[0]);
        m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
        m12w_job j = make_job("essai");
        m12w_page pg = make_page();
        CHECK_EQ(m12w_emit_begin(&e, &j, &pg), VERDICTS[i]);
        CHECK_EQ(spy.calls, 1);
        CHECK_EQ(e.started, 0);
        CHECK_EQ(e.torn, 0);
        CHECK_EQ(e.gate_refused, 1);
        const size_t n = file_bytes(fileno(f), got, sizeof got);
        CHECK_EQ(n, split + el); /* l'écriture 1 et rien d'autre : ni JOB, ni ENTER LANGUAGE, ni signature */
        CHECK(n == split + el && memcmp(got, ref, split) == 0);
        CHECK(n == split + el && memcmp(got + split, GATE_ECHO, el) == 0);
        /* rien à clore : ni END_DOC ni épilogue, donc pas d'UEL isolé */
        CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
        CHECK_EQ(file_bytes(fileno(f), got, sizeof got), split + el);
        /* et page / pause refusées : le flux n'existe pas */
        m12w_buf pagebuf;
        m12w_buf_init(&pagebuf, 64);
        CHECK_EQ(m12w_emit_page(&e, &pagebuf), M12W_E_ARG);
        CHECK_EQ(m12w_emit_pause(&e), M12W_E_ARG);
        m12w_buf_free(&pagebuf);
        CHECK_EQ(file_bytes(fileno(f), got, sizeof got), split + el);
        /* un refus ne colle pas à l'émetteur : la tentative suivante, acceptée, remet le drapeau à zéro */
        spy.verdict = M12W_OK;
        CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
        CHECK_EQ(e.gate_refused, 0);
        CHECK_EQ(e.started, 1);
        m12w_job_free(&j);
        close(back[0]);
        close(back[1]);
        (void)fclose(f);
    }
}

/* Sans jeton (le repli P5 « toute trame répond ») : la coupure et la porte existent, la ligne d'écho non. */
static void gate_without_token_has_no_echo_line(void)
{
    uint8_t ref[4096], got[4096];
    const size_t nref = reference_stream("essai", ref, sizeof ref);
    const size_t split = split_of(ref, nref);
    int back[2];
    CHECK_EQ(pipe(back), 0);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, NULL, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(spy.calls, 1);
    CHECK_EQ(spy.seen_n, split);
    CHECK(spy.seen_n == split && memcmp(spy.seen, ref, split) == 0);
    CHECK_EQ(file_bytes(fileno(f), got, sizeof got), nref);
    CHECK(memcmp(got, ref, nref) == 0);
    m12w_job_free(&j);
    close(back[0]);
    close(back[1]);
    (void)fclose(f);
}

/* Un jeton mal formé ne passe JAMAIS sur le fil : refus avant le premier octet, la porte n'est pas appelée. Témoin positif : un
 * jeton de 40 octets passe. */
static void gate_bad_token_never_reaches_the_wire(void)
{
    static const char *const BAD[] = {"", "a b", "x\r\n@PJL EOJ", "\033%-12345X", "tab\t", "é", "a:b", "0123456789012345678901234567890123456789a"};
    for (size_t i = 0; i < sizeof BAD / sizeof BAD[0]; i++) {
        int back[2];
        CHECK_EQ(pipe(back), 0);
        FILE *f = tmpfile();
        CHECK(f != NULL);
        gate_spy spy;
        memset(&spy, 0, sizeof spy);
        spy.out_fd = fileno(f);
        m12w_emit e;
        m12w_emit_init(&e, fileno(f), back[0]);
        m12w_emit_set_gate(&e, BAD[i], spy_gate, &spy);
        m12w_job j = make_job("essai");
        m12w_page pg = make_page();
        CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_ARG);
        CHECK_EQ(spy.calls, 0);
        CHECK_EQ(e.started, 0);
        CHECK_EQ(lseek(fileno(f), 0, SEEK_END), 0); /* pas un octet */
        m12w_job_free(&j);
        close(back[0]);
        close(back[1]);
        (void)fclose(f);
    }
    /* témoin : le plus long jeton admis part */
    static const char FORTY[] = "0123456789012345678901234567890123456789";
    int back[2];
    CHECK_EQ(pipe(back), 0);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, FORTY, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    CHECK_EQ(spy.calls, 1);
    uint8_t got[4096];
    const size_t n = file_bytes(fileno(f), got, sizeof got);
    CHECK(n > 0 && find_bytes(got, n, "@PJL ECHO 0123456789012345678901234567890123456789\r\n") > 0);
    m12w_job_free(&j);
    close(back[0]);
    close(back[1]);
    (void)fclose(f);
}

/* Un titre qui répète le marqueur n'attire pas la coupure : la première occurrence (celle du préambule) est la bonne. */
static void gate_hostile_title_does_not_move_the_split(void)
{
    uint8_t ref[4096], want[4096], got[4096];
    const char *title = "x @PJL INFO STATUS";
    const size_t nref = reference_stream(title, ref, sizeof ref);
    const size_t split = split_of(ref, nref);
    CHECK(split > 0 && split < 200); /* la 1re occurrence : bien avant le titre */
    const size_t nwant = with_echo(ref, nref, split, want);
    int back[2];
    CHECK_EQ(pipe(back), 0);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    m12w_job j = make_job(title);
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_OK);
    const size_t n = file_bytes(fileno(f), got, sizeof got);
    CHECK_EQ(n, nwant);
    CHECK(n == nwant && memcmp(got, want, n) == 0);
    CHECK_EQ(count_bytes(got, n, "@PJL ECHO "), 1);
    m12w_job_free(&j);
    close(back[0]);
    close(back[1]);
    (void)fclose(f);
}

/* L'écriture 1 coupée au milieu (taille de fichier bornée) : la porte n'est pas appelée, le flux est `torn`. */
static void scenario_gate_write1_cut(void)
{
    (void)signal(SIGXFSZ, SIG_IGN);
    int back[2];
    CHECK_EQ(pipe(back), 0);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    limit_file_size(60);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_IO);
    CHECK_EQ(spy.calls, 0);
    CHECK_EQ(e.torn, 1);
    CHECK_EQ(e.started, 1);
    CHECK_EQ(e.gate_refused, 0);
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_IO); /* coupé : rien n'est ajouté */
    CHECK_EQ(file_size(fileno(f)), 60);
    m12w_job_free(&j);
}

/* L'écriture 1 passe pile, l'écriture 2 ne part pas du tout : pas de flux commencé, rien à clore. */
static void scenario_gate_write2_nothing(void)
{
    (void)signal(SIGXFSZ, SIG_IGN);
    uint8_t ref[4096];
    const size_t nref = reference_stream("essai", ref, sizeof ref);
    const size_t first = split_of(ref, nref) + sizeof GATE_ECHO - 1u;
    int back[2];
    CHECK_EQ(pipe(back), 0);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    limit_file_size((rlim_t)first);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_IO);
    CHECK_EQ(spy.calls, 1);
    CHECK_EQ(e.torn, 0);
    CHECK_EQ(e.started, 0);
    CHECK_EQ(e.gate_refused, 0); /* ce n'est pas la porte qui a refusé */
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
    CHECK_EQ(file_size(fileno(f)), (off_t)first);
    m12w_job_free(&j);
}

/* L'écriture 2 part à moitié : un flux commencé et coupé. */
static void scenario_gate_write2_cut(void)
{
    (void)signal(SIGXFSZ, SIG_IGN);
    uint8_t ref[4096];
    const size_t nref = reference_stream("essai", ref, sizeof ref);
    const size_t first = split_of(ref, nref) + sizeof GATE_ECHO - 1u;
    int back[2];
    CHECK_EQ(pipe(back), 0);
    FILE *f = tmpfile();
    CHECK(f != NULL);
    limit_file_size((rlim_t)first + 10u);
    gate_spy spy;
    memset(&spy, 0, sizeof spy);
    spy.out_fd = fileno(f);
    m12w_emit e;
    m12w_emit_init(&e, fileno(f), back[0]);
    m12w_emit_set_gate(&e, GATE_TOKEN, spy_gate, &spy);
    m12w_job j = make_job("essai");
    m12w_page pg = make_page();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_IO);
    CHECK_EQ(spy.calls, 1);
    CHECK_EQ(e.torn, 1);
    CHECK_EQ(e.started, 1);
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_IO);
    CHECK_EQ(file_size(fileno(f)), (off_t)first + 10);
    m12w_job_free(&j);
}

static void gate_cut_streams(void)
{
    CHECK_EQ(in_child(scenario_gate_write1_cut), 0);
    CHECK_EQ(in_child(scenario_gate_write2_nothing), 0);
    CHECK_EQ(in_child(scenario_gate_write2_cut), 0);
}

/* ---- les bornes d'écriture (P3) : l'échéance mi-tampon (D2), l'épilogue sans signal d'horloge, l'abandon sur panne ----
 * Chaque scénario tourne dans son propre processus (in_child) : un tuyau REMPLI joue le backend qui n'avale plus, un fils joue
 * celui qui lit lentement ou celui qui parle. Les fenêtres de temps sont larges (± 150 ms) : la précision à ± 250 ms se prouve
 * sur le binaire, ici on prouve que la borne existe, qu'elle part du bon instant et qu'un octet accepté la remet à zéro. */

static int g_abort_calls;
static int g_abort_flag;

static int abort_flag_fn(void *ctx)
{
    (void)ctx;
    g_abort_calls++;
    return g_abort_flag;
}

/* Le puits d'un canal retour qui annonce une panne : le moindre octet reçu la lève. */
static void fatal_on_byte_sink(const uint8_t *data, size_t n, void *ctx)
{
    (void)data;
    (void)ctx;
    if (n > 0)
        g_abort_flag = 1;
}

/* Un tuyau de sortie dont le backend ne lit plus rien : plein jusqu'à EAGAIN. Rend le nombre d'octets de remplissage. */
static size_t stalled_output(int p[2])
{
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    return fill_pipe(p[1]);
}

static void scenario_stall_expires(void)
{
    int p[2];
    const size_t filled = stalled_output(p);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_emit_set_stall_ms(&e, 300);
    uint8_t buf[100];
    memset(buf, 7, sizeof buf);
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_E_TIMEOUT);
    const long long dt = elapsed_ms(t0);
    CHECK_BETWEEN(dt, 295, 950); /* haut = sous le tour de poll d'une seconde (H10/H11 sortent à 1002 ms) : 650 ms de marge sous charge */
    CHECK_EQ(e.limit_hit_ms, 300);
    CHECK_EQ(e.torn, 0); /* aucun octet de ce tampon n'est parti : le flux n'est pas coupé au milieu */
    CHECK_EQ(e.aborted, 0);
    CHECK_EQ(slurp(p[0], g_drain, sizeof g_drain), filled);
}

/* Sans borne (stall_ms == 0, le comportement d'avant P3), un backend qui reprend après 1,5 s reçoit le tampon en entier. */
static void scenario_no_bound_waits_for_the_backend(void)
{
    int p[2];
    (void)stalled_output(p);
    const pid_t kid = fork();
    if (kid == 0) {
        close(p[1]); /* sinon la fin de fichier n'arrive jamais : ce fils tient lui-même le bout d'écriture */
        usleep(1500 * 1000);
        for (;;)
            if (read(p[0], g_drain, sizeof g_drain) <= 0)
                break;
        _exit(0);
    }
    set_nonblock(p[0]); /* le fils lit en bloquant : son exemplaire de la description est partagé, on la lui rend */
    (void)fcntl(p[0], F_SETFL, fcntl(p[0], F_GETFL) & ~O_NONBLOCK);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_emit_set_stall_ms(&e, 0);
    uint8_t buf[4000];
    memset(buf, 7, sizeof buf);
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_OK);
    CHECK_ATLEAST(elapsed_ms(t0), 1400);
    close(p[1]);
    int st = 0;
    (void)waitpid(kid, &st, 0);
}

/* Un canal retour TOUJOURS lisible, sans fils ni ordonnanceur : le puits remet lui-même un octet dans le tuyau à chaque lecture
 * (il est appelé par read_back, dans le processus de l'émetteur). poll() trouve donc le canal lisible à CHAQUE tour, sans le moindre
 * tour à vide où l'échéance se jugerait de toute façon. Un fils qui bavardait en boucle faisait la même chose sur une machine
 * calme ; sous charge il n'était plus ordonnancé, des tours à vide apparaissaient et le mutant H12 (l'échéance ne se juge pas
 * quand le tour est réveillé par le canal retour) passait. Ici il ne sort jamais : le garde-fou de durée du banc le coupe. */
static void rearm_sink(const uint8_t *data, size_t n, void *ctx)
{
    (void)data;
    (void)n;
    (void)!write(*(const int *)ctx, "x", 1);
}

/* Un canal retour amorcé d'un octet : avec rearm_sink comme puits il reste lisible tant que l'émetteur le lit. */
static void primed_back(int back[2])
{
    CHECK_EQ(pipe(back), 0);
    CHECK_EQ(write(back[1], "x", 1), 1);
}

/* Un octet accepté remet la borne à zéro : huit lectures du fils, une toutes les 250 ms, font entrer l'écriture en 2 s, soit plus que
 * la borne (1 500 ms), sans qu'AUCUN intervalle sans octet ne l'atteigne. La marge est de 1 250 ms entre deux lectures du fils : ce
 * banc a rougi avec 800 ms de borne (550 ms de marge, le fils lecteur retardé de plus que cela par l'ordonnanceur : une fois sous une
 * charge de 60, puis une fois sur 20 passages sous une charge de 80, le 27/10) ; la borne vaut donc ici six fois l'intervalle du fils.
 * Le canal retour est toujours lisible (rearm_sink) : c'est là que l'échéance se juge sans que le délai de poll ait expiré, et
 * qu'une borne comptée depuis le DÉBUT (et non depuis le dernier octet accepté) se verrait. */
static void scenario_accepted_bytes_reset_the_bound(void)
{
    int p[2], back[2];
    (void)stalled_output(p);
    primed_back(back);
    const pid_t reader = fork();
    if (reader == 0) {
        /* PIPE_BUF + 88 (= 600 sous macOS, où PIPE_BUF vaut 512) : sous Linux le tuyau est fait de pages de PIPE_BUF (4096) et ne libère
         * une place qu'à une page entière lue ; lire 600 octets d'une page pleine ne libérait rien (mesuré : TIMEOUT à 1 500 ms pile). */
        uint8_t b[PIPE_BUF + 88];
#ifdef __linux__
        const int reads = 9; /* une page libérée par lecture, et le reste (104 octets) veut sa propre page : neuf morceaux, neuf places */
#else
        const int reads = 8; /* l'espace libre s'accumule (600 octets par lecture pour des morceaux de 512) : huit lectures suffisent */
#endif
        for (int i = 0; i < reads; i++) {
            usleep(250 * 1000);
            (void)read(p[0], b, sizeof b);
        }
        sleep(30); /* garde son bout de lecture ouvert : pas d'EPIPE, juste un backend qui ne lit plus */
        _exit(0);
    }
    m12w_emit e;
    m12w_emit_init(&e, p[1], back[0]);
    m12w_emit_set_back_sink(&e, rearm_sink, &back[1]);
    m12w_emit_set_stall_ms(&e, 1500);
    uint8_t buf[8 * PIPE_BUF + 104]; /* (4200 sous macOS) neuf morceaux (huit de PIPE_BUF et un reste) : poll() n'annonce POLLOUT qu'avec
                                      * PIPE_BUF d'espace libre, donc huit lectures du fils sont nécessaires sous macOS (neuf sous
                                      * Linux), et la dernière termine l'écriture */
    memset(buf, 7, sizeof buf);
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_OK);
    CHECK_ATLEAST(elapsed_ms(t0), 1600);
    CHECK_EQ(e.limit_hit_ms, 0);
    /* et quand le fils ne lit plus, la borne repart de ce dernier octet accepté */
    (void)fill_pipe(p[1]);
    const long long t1 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, buf, 100), M12W_E_TIMEOUT);
    const long long dt = elapsed_ms(t1);
    CHECK_BETWEEN(dt, 1495, 10000); /* haut large : le défaut visé (borne comptée du début, ou jamais jugée) ne sort pas du tout */
    (void)kill(reader, SIGKILL);
    int st = 0;
    (void)waitpid(reader, &st, 0);
}

/* Un canal retour BAVARD réveille poll() sans que la sortie avance : il ne repousse pas l'échéance. Le canal est lisible à CHAQUE
 * tour (rearm_sink) : l'échéance ne peut se juger que sur un tour réveillé par lui. Un émetteur qui ne l'y juge pas (mutant H12)
 * ne sort jamais, et le garde-fou du banc le coupe : aucune fenêtre de temps serrée à tenir, donc rien qui rougisse sous charge. */
static void scenario_chatty_back_channel_does_not_push_the_bound(void)
{
    int out[2], back[2];
    (void)stalled_output(out);
    primed_back(back);
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    m12w_emit_set_back_sink(&e, rearm_sink, &back[1]);
    m12w_emit_set_stall_ms(&e, 400);
    uint8_t buf[100];
    memset(buf, 7, sizeof buf);
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_E_TIMEOUT);
    const long long dt = elapsed_ms(t0);
    CHECK_BETWEEN(dt, 395, 3000);
    CHECK_EQ(e.limit_hit_ms, 400);
}

/* L'épilogue : borné par close_ms TOTAL, par poll, sans signal ; le processus survit, rien de l'épilogue n'est parti. */
static void scenario_epilogue_is_bounded(void)
{
    int p[2];
    const size_t filled = stalled_output(p);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    e.started = 1; /* un flux commencé : c'est ce que finish clôt */
    m12w_emit_set_close_ms(&e, 300);
    m12w_emit_set_stall_ms(&e, 60000); /* la borne la plus courte l'emporte, et c'est elle que le message citera */
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_TIMEOUT);
    const long long dt = elapsed_ms(t0);
    CHECK_BETWEEN(dt, 295, 950); /* haut = sous le tour de poll d'une seconde (H10/H11 sortent à 1002 ms) : 650 ms de marge sous charge */
    CHECK_EQ(e.limit_hit_ms, 300);
    CHECK_EQ(e.started, 0); /* clos quoi qu'il arrive */
    CHECK_EQ(e.torn, 0);
    CHECK_EQ(slurp(p[0], g_drain, sizeof g_drain), filled); /* pas un octet de END_DOC ni de l'épilogue */
}

/* ... et témoin : un backend qui lit reçoit l'épilogue entier sans que la borne y change rien. */
static void scenario_epilogue_bound_lets_a_reading_backend_through(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    e.started = 1;
    m12w_emit_set_close_ms(&e, 300);
    CHECK_EQ(m12w_emit_finish(&e), M12W_OK);
    const size_t n = slurp(p[0], g_drain, sizeof g_drain);
    CHECK(n > 16);
    CHECK(find_bytes(g_drain, n, "@PJL EOJ") >= 0);
    CHECK_EQ(e.limit_hit_ms, 0);
}

/* Le préambule et la PAUSE passent par la même borne que les pages. */
static void scenario_every_element_is_bounded(void)
{
    int p[2];
    const size_t filled = stalled_output(p);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    m12w_emit_set_stall_ms(&e, 250);
    m12w_job j = make_job("t");
    m12w_page pg = make_page();
    long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_begin(&e, &j, &pg), M12W_E_TIMEOUT);
    CHECK_BELOW(elapsed_ms(t0), 950);
    CHECK_EQ(e.started, 0); /* rien n'est parti : pas de flux à clore */
    e.started = 1;
    t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_pause(&e), M12W_E_TIMEOUT);
    CHECK_BELOW(elapsed_ms(t0), 950);
    m12w_buf pages;
    m12w_buf_init(&pages, 1024);
    CHECK_EQ(m12w_buf_append(&pages, "page", 4), M12W_OK);
    CHECK_EQ(m12w_emit_page(&e, &pages), M12W_E_TIMEOUT);
    m12w_buf_free(&pages);
    CHECK_EQ(slurp(p[0], g_drain, sizeof g_drain), filled);
    m12w_job_free(&j);
}

static void scenario_setters_clamp(void)
{
    m12w_emit e;
    m12w_emit_init(&e, 1, -1);
    CHECK_EQ(e.stall_ms, 0);
    CHECK_EQ(e.close_ms, 0);
    CHECK(e.abort_fn == NULL);
    CHECK_EQ(e.aborted, 0);
    CHECK_EQ(e.limit_hit_ms, 0);
    m12w_emit_set_stall_ms(&e, -5);
    m12w_emit_set_close_ms(&e, -1);
    CHECK_EQ(e.stall_ms, 0);
    CHECK_EQ(e.close_ms, 0);
    m12w_emit_set_stall_ms(&e, 1234);
    m12w_emit_set_close_ms(&e, 56);
    CHECK_EQ(e.stall_ms, 1234);
    CHECK_EQ(e.close_ms, 56);
}

/* L'abandon sur panne n'est JAMAIS demandé tant que la sortie accepte : une panne connue ne coupe pas une écriture qui avance
 * (le prochain tampon complet décidera, F7). */
static void scenario_abort_is_not_asked_while_the_output_accepts(void)
{
    int p[2];
    CHECK_EQ(pipe(p), 0);
    set_nonblock(p[0]);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    g_abort_calls = 0;
    g_abort_flag = 1; /* la panne est CONNUE */
    m12w_emit_set_abort(&e, abort_flag_fn, NULL);
    uint8_t buf[300];
    memset(buf, 7, sizeof buf);
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_OK);
    CHECK_EQ(g_abort_calls, 0);
    CHECK_EQ(e.aborted, 0);
    CHECK_EQ(slurp(p[0], g_drain, sizeof g_drain), sizeof buf);
}

/* ... mais une écriture BLOQUÉE s'arrête en ABORT_POLL_MS (pas au tour de poll d'une seconde) quand la panne est déjà connue. */
static void scenario_abort_cuts_a_blocked_write_at_once(void)
{
    int p[2];
    const size_t filled = stalled_output(p);
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    g_abort_calls = 0;
    g_abort_flag = 1;
    m12w_emit_set_abort(&e, abort_flag_fn, NULL);
    uint8_t buf[100];
    memset(buf, 7, sizeof buf);
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_E_IO);
    CHECK_BELOW(elapsed_ms(t0), 800); /* contre un tour de poll d'une seconde si le plafond d'abandon manque */
    CHECK_EQ(e.aborted, 1);
    CHECK(g_abort_calls >= 1);
    CHECK_EQ(e.limit_hit_ms, 0); /* ce n'est pas une échéance */
    CHECK_EQ(e.torn, 0);
    CHECK_EQ(slurp(p[0], g_drain, sizeof g_drain), filled);
}

/* La panne arrive PAR le canal retour pendant que la sortie est bloquée : l'écriture s'arrête à l'instant, sans attendre de borne. */
static void scenario_abort_when_the_fatal_frame_arrives_while_blocked(void)
{
    int out[2], back[2];
    const size_t filled = stalled_output(out);
    CHECK_EQ(pipe(back), 0);
    const pid_t kid = fork();
    if (kid == 0) {
        usleep(250 * 1000);
        (void)write(back[1], "x", 1);
        sleep(30);
        _exit(0);
    }
    m12w_emit e;
    m12w_emit_init(&e, out[1], back[0]);
    g_abort_calls = 0;
    g_abort_flag = 0;
    m12w_emit_set_back_sink(&e, fatal_on_byte_sink, NULL);
    m12w_emit_set_abort(&e, abort_flag_fn, NULL);
    m12w_emit_set_stall_ms(&e, 60000);
    uint8_t buf[100];
    memset(buf, 7, sizeof buf);
    const long long t0 = m12w_now_ms();
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_E_IO);
    const long long dt = elapsed_ms(t0);
    CHECK_BETWEEN(dt, 240, 900);
    CHECK_EQ(e.aborted, 1);
    (void)kill(kid, SIGKILL);
    int st = 0;
    (void)waitpid(kid, &st, 0);
    CHECK_EQ(slurp(out[0], g_drain, sizeof g_drain), filled);
}

/* Abandon au milieu d'un tampon dont une partie est partie : le flux est coupé (`torn`), et finish n'y ajoute rien. */
static void scenario_abort_in_the_middle_marks_the_stream_torn(void)
{
    int p[2];
    (void)stalled_output(p);
    uint8_t room[PIPE_BUF + 88]; /* 600 sous macOS ; sous Linux il faut une page entière (PIPE_BUF) pour libérer une place */
    CHECK_EQ(read(p[0], room, sizeof room), (ssize_t)sizeof room); /* de la place pour UN chunk de PIPE_BUF, pas deux */
    m12w_emit e;
    m12w_emit_init(&e, p[1], -1);
    g_abort_calls = 0;
    g_abort_flag = 1;
    m12w_emit_set_abort(&e, abort_flag_fn, NULL);
    e.started = 1;
    static uint8_t buf[6 * PIPE_BUF - 72]; /* 3000 sous macOS : plus d'un morceau de PIPE_BUF, quel que soit PIPE_BUF */
    memset(buf, 7, sizeof buf);
    CHECK_EQ(m12w_emit_write(&e, buf, sizeof buf), M12W_E_IO);
    CHECK_EQ(e.aborted, 1);
    CHECK_EQ(e.torn, 1);
    CHECK_EQ(m12w_emit_finish(&e), M12W_E_IO); /* flux coupé : ni END_DOC ni épilogue */
}

static void write_bounds(void)
{
    CHECK_EQ(in_child(scenario_stall_expires), 0);
    CHECK_EQ(in_child(scenario_no_bound_waits_for_the_backend), 0);
    CHECK_EQ(in_child(scenario_accepted_bytes_reset_the_bound), 0);
    CHECK_EQ(in_child(scenario_chatty_back_channel_does_not_push_the_bound), 0);
    CHECK_EQ(in_child(scenario_epilogue_is_bounded), 0);
    CHECK_EQ(in_child(scenario_epilogue_bound_lets_a_reading_backend_through), 0);
    CHECK_EQ(in_child(scenario_every_element_is_bounded), 0);
    CHECK_EQ(in_child(scenario_setters_clamp), 0);
    CHECK_EQ(in_child(scenario_abort_is_not_asked_while_the_output_accepts), 0);
    CHECK_EQ(in_child(scenario_abort_cuts_a_blocked_write_at_once), 0);
    CHECK_EQ(in_child(scenario_abort_when_the_fatal_frame_arrives_while_blocked), 0);
    CHECK_EQ(in_child(scenario_abort_in_the_middle_marks_the_stream_torn), 0);
}


int main(void)
{
    (void)alarm(TEST_GUARD_S);
    m12w_emit_install_signals(); /* sans SIGPIPE ignoré, un test d'EPIPE tuerait le programme de test */
    write_small();
    begin_page_finish();
    hostile_title_stays_a_name();
    large_transfer();
    back_channel();
    now_is_monotonic();
    sink_gets_the_bytes();
    no_sink_still_drains();
    idle_while_blocked();
    back_channel_read_while_output_nearly_full();
    pump_contract();
    pump_with_chatty_channel();
    broken_pipe();
    uri_guard();
    channel_alive_cases();
    closed_callback();
    gate_dead_channel_is_hp_stream();
    gate_live_channel_adds_exactly_the_echo();
    gate_live_channel_with_stale_bytes();
    gate_refusal_writes_nothing_more();
    gate_without_token_has_no_echo_line();
    gate_bad_token_never_reaches_the_wire();
    gate_hostile_title_does_not_move_the_split();
    gate_cut_streams();
    write_bounds();
    cut_streams(); /* avant stop_while_stalled : chaque scénario part d'un drapeau d'arrêt vierge */
    stop_while_stalled(); /* en dernier : le drapeau d'arrêt est global au processus */
    T_DONE();
}
