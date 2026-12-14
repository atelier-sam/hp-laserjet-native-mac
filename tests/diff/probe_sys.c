/* probe_sys : imprime la DISPOSITION MÉMOIRE des trois structures de la libc que le filtre manipule (struct pollfd, struct
 * sigaction, struct timespec), le stockage de struct jbg_enc_state (JBIG-KIT : le Rust n'en déclare que la taille et l'alignement,
 * pas un champ) et la valeur des constantes que src/ emploie. C'est la moitié C de la preuve de la ratification D5
 * (docs/dev/RUST-ARCHITECTURE.md) : la moitié Rust est rust/m12w-sys/tests/disposition.rs, qui compare ces lignes à size_of,
 * align_of et offset_of de ses propres déclarations.
 *
 * POURQUOI une sonde plutôt qu'un chiffre écrit dans le test : un décalage supposé juste ne casse rien à la compilation, il lit
 * à côté. Ici le compilateur C du système répond, pour la tranche pour laquelle il a compilé : le test de disposition COMPILE la
 * sonde lui-même, avec le `-arch` de sa propre tranche (arm64, ou x86_64 sous Rosetta), donc elle existe dans un export vierge.
 *
 * Une ligne par fait, « nature nom valeur », dans un ordre fixe : le test compare le texte entier. */
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stddef.h>
#include <stdio.h>
#include <sys/types.h>
#include <time.h>

#include "jbig.h"

#define SIZE(t) printf("taille %s %zu\nalignement %s %zu\n", #t, sizeof(struct t), #t, _Alignof(struct t))
#define OFF(t, m) printf("decalage %s.%s %zu\n", #t, #m, offsetof(struct t, m))
/* Un type scalaire des signatures des six fonctions que le filtre déclare à la main (read, write, poll, fcntl, sigaction,
 * clock_gettime) : `nfds_t` de poll, `clockid_t` de clock_gettime, `ssize_t` de read/write, `sigset_t` du masque. Une signature
 * déclarée avec un type d'une autre largeur passerait à la compilation et lirait/écrirait à côté (P3.5b, D5). */
#define TYPE(t) printf("taille_type %s %zu\n", #t, sizeof(t))
#define CONST(c) printf("constante %s %lld\n", #c, (long long)(c))

int main(void)
{
    SIZE(pollfd);
    OFF(pollfd, fd);
    OFF(pollfd, events);
    OFF(pollfd, revents);
    SIZE(timespec);
    OFF(timespec, tv_sec);
    OFF(timespec, tv_nsec);
    SIZE(sigaction);
    OFF(sigaction, sa_handler);
    OFF(sigaction, sa_mask);
    OFF(sigaction, sa_flags);
    SIZE(jbg_enc_state);
    TYPE(nfds_t);
    TYPE(clockid_t);
    TYPE(ssize_t);
    TYPE(size_t);
    TYPE(sigset_t);
    TYPE(int);
    TYPE(short);
    CONST(POLLIN);
    CONST(POLLOUT);
    CONST(POLLERR);
    CONST(POLLHUP);
    CONST(POLLNVAL);
    CONST(SIGPIPE);
    CONST(SIGTERM);
    CONST(SIG_IGN);
    CONST(CLOCK_MONOTONIC);
    CONST(F_GETFD);
    CONST(F_GETFL);
    CONST(O_RDONLY);
    CONST(O_WRONLY);
    CONST(O_ACCMODE);
    CONST(EINTR);
    CONST(EAGAIN);
    CONST(EPIPE);
    CONST(EBADF);
    CONST(EINVAL);
    CONST(SIG_DFL);
    CONST(SA_RESTART);
    CONST(O_RDWR);
    CONST(PIPE_BUF);
    CONST(JBG_SMID);
    CONST(JBG_ILEAVE);
    CONST(JBG_DPON);
    CONST(JBG_TPBON);
    CONST(JBG_TPDON);
    CONST(JBG_LRLTWO);
    return 0;
}
