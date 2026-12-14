/* ÉMISSION page-atomique du flux ZjStream (PLAN.md §1, §3) :
 *  - le préambule PJL part avec la 1re page COMPLÈTE, jamais avant : une entrée qui échoue avant la fin de la 1re page
 *    ne laisse AUCUN octet sur la sortie (HP, lui, écrit au fil de la lecture et laisse un travail PJL à moitié envoyé) ;
 *  - une page n'est écrite qu'entière ; une erreur ensuite se clôt proprement (END_DOC + épilogue PJL) ;
 *  - sauf si l'écriture elle-même a été coupée au milieu d'un élément (backend mort ou SIGTERM pendant une page) : le
 *    flux est alors `torn` et plus RIEN n'y est ajouté, car l'imprimante lirait END_DOC et l'épilogue comme la suite des
 *    données de la page coupée (chaque chunk annonce sa taille). Un flux dont aucun octet n'est parti n'est pas `started` ;
 *  - le canal retour du backend (descripteur 3 : états USTATUS de l'imprimante) est vidé par poll() entre et pendant les
 *    écritures, sans fil : ne rien lire peut bloquer le backend USB quand l'imprimante parle. Les octets lus vont au PUITS
 *    (m12w_emit_set_back_sink) ; ce module est un TRANSPORT : il ne décide de rien, ce que les octets veulent dire est l'affaire
 *    du puits (src/printer.c) ;
 *  - SIGTERM de cupsd = un drapeau, regardé entre deux pages ; une écriture déjà commencée n'est pas abandonnée tant que
 *    le backend avale (elle finit son chunk), et renonce après 2 s sans progrès ; SIGPIPE est ignoré : un backend mort
 *    devient M12W_E_IO ;
 *  - LA PORTE (P2, m12w_emit_set_gate) : sur un canal retour VIVANT, le préambule part en DEUX écritures, coupées juste après
 *    `@PJL INFO STATUS` ; entre les deux, une ligne `@PJL ECHO <jeton>` (la preuve de vie) puis la porte, qui décide si le
 *    travail part. Ce module ne décide de rien (la politique d'attente est dans src/printer.c, le branchement dans main) ; il
 *    ne fait que couper au bon endroit, appeler la porte et ne plus écrire un octet quand elle refuse (pas même un UEL
 *    isolé : le flux n'est alors pas `started`, donc rien ne le clôt). Sans porte, ou canal absent/fermé/en fin de fichier,
 *    le préambule part en UN SEUL write, octet pour octet celui de HP (le jeu d'or tourne avec `3</dev/null`) ;
 *  - LES BORNES D'ÉCRITURE (P3) : aucune écriture ne bloque sans fin. `set_stall_ms` (D2) : si, pendant une écriture bloquée,
 *    aucun octet n'est accepté pendant ce délai, elle rend M12W_E_TIMEOUT (le flux est alors `torn` si une partie du tampon
 *    était partie). `set_close_ms` : l'épilogue (END_DOC + PJL) est écrit en ce délai AU PLUS, par poll, SANS signal d'horloge : un
 *    backend qui n'avale plus ne fait pas mourir le filtre par signal, il fait échouer la clôture. `set_abort` : une panne
 *    FATALE de l'imprimante arrête une écriture BLOQUÉE tout de suite (jamais une écriture qui avance). Ce module ne juge pas
 *    ce que ces échéances veulent dire : les durées et les messages sont dans src/printer.c, le branchement dans main. */
#ifndef M12W_EMIT_H
#define M12W_EMIT_H

#include <stddef.h>
#include <stdint.h>

#include "buf.h"
#include "errors.h"
#include "job.h"
#include "page.h"

/* Ce que le puits reçoit. `n > 0` : `n` octets du canal retour, dans l'ordre, découpés comme read() les a rendus (rien ne
 * garantit qu'une trame arrive d'un bloc). `n == 0` (et `data == NULL`) : aucun octet n'est venu, seule l'horloge a avancé
 * (poll() s'est réveillé sur son délai) ; le puits en profite pour ses échéances. Le puits ne bloque pas et n'écrit pas dans
 * le canal. */
typedef void (*m12w_back_sink_fn)(const uint8_t *data, size_t n, void *ctx);
/* Le canal retour vient d'être jugé FERMÉ (fin de fichier, HUP, erreur, descripteur invalide, ou jamais ouvert en lecture) : plus
 * aucun octet ne viendra. Appelée UNE seule fois par canal, au moment où le descripteur est lâché, après les derniers octets remis
 * au puits. Le puits en profite pour ce qu'il retenait en attendant la suite (src/printer.c : le changement d'état différé par
 * l'anti-rebond). Ne bloque pas et n'écrit pas dans le canal. */
typedef void (*m12w_back_closed_fn)(void *ctx);

struct m12w_emit;
/* Demandée à chaque tour d'une écriture BLOQUÉE (la sortie n'accepte rien) : 1 = abandonner l'écriture, l'imprimante est en
 * panne et attendre ne sert à rien. Rend la main vite et n'écrit pas dans le canal. */
typedef int (*m12w_abort_fn)(void *ctx);
/* La porte entre les deux écritures du préambule. M12W_OK : le travail part ; autre code : il ne part pas et ce code est
 * rendu par m12w_emit_begin (la porte a déjà dit pourquoi à cupsd : `gate_refused` l'indique à l'appelant, qui ne le redit
 * pas). Elle peut appeler m12w_emit_pump (c'est son rôle : attendre la réponse de l'imprimante). */
typedef m12w_err (*m12w_gate_fn)(struct m12w_emit *e, void *ctx);

typedef struct m12w_emit {
    int out_fd;   /* sortie vers le backend */
    int back_fd;  /* canal retour, -1 s'il n'existe pas ou s'il est fermé */
    int started;  /* 1 dès qu'au moins un octet du préambule est parti (write() l'a accepté), tant que le flux n'est pas clos */
    int torn;     /* 1 si une écriture a été coupée après avoir fait partir une partie de son tampon : le flux est au milieu d'un élément */
    m12w_back_sink_fn sink; /* le puits du canal retour, NULL = les octets lus sont jetés (ils sont lus quand même) */
    void *sink_ctx;
    m12w_back_closed_fn on_closed; /* prévenu une fois que le canal retour est fermé, NULL = personne */
    void *on_closed_ctx;
    m12w_gate_fn gate;      /* la porte, NULL = préambule en un seul write (comportement de HP) */
    void *gate_ctx;
    const char *gate_token; /* le jeton de la ligne d'écho, NULL = pas de ligne d'écho (la porte attend alors une trame d'état) */
    int gate_refused;       /* 1 si la porte a refusé le travail (elle a déjà expliqué) : m12w_emit_begin a rendu son code */
    int stall_ms;           /* D2 : délai sans octet accepté qui fait échouer une écriture bloquée ; 0 = pas de borne (avant P3) */
    int close_ms;           /* durée totale de l'écriture de l'épilogue ; 0 = pas de borne */
    m12w_abort_fn abort_fn; /* NULL = jamais d'abandon sur panne */
    void *abort_ctx;
    int aborted;            /* 1 si abort_fn a arrêté une écriture : l'appelant a DÉJÀ expliqué la panne, il ne la redit pas */
    int limit_hit_ms;       /* le délai (stall_ms ou close_ms) qui vient d'expirer, 0 sinon : de quoi écrire le message */
} m12w_emit;

void m12w_emit_init(m12w_emit *e, int out_fd, int back_fd);
/* Branche (ou débranche, fn == NULL) le puits du canal retour. À faire avant la première écriture. */
void m12w_emit_set_back_sink(m12w_emit *e, m12w_back_sink_fn fn, void *ctx);
/* Branche (ou débranche, fn == NULL) l'appel de fermeture du canal retour (m12w_back_closed_fn). À faire avant la première écriture. */
void m12w_emit_set_back_closed(m12w_emit *e, m12w_back_closed_fn fn, void *ctx);
/* Installe la porte (voir l'en-tête du fichier). `echo_token` : NULL ou un jeton bien formé (m12w_echo_token_valid), copié
 * par référence et qui doit survivre à m12w_emit_begin ; un jeton mal formé fait refuser m12w_emit_begin (M12W_E_ARG) AVANT
 * le premier octet : ce qui part sur le fil est toujours un jeton que l'analyseur relira. À faire avant m12w_emit_begin. */
void m12w_emit_set_gate(m12w_emit *e, const char *echo_token, m12w_gate_fn fn, void *ctx);
/* Les bornes d'écriture (voir l'en-tête du fichier). `ms` <= 0 : pas de borne. À poser avant la première écriture ; elles valent
 * pour toutes les écritures qui suivent (préambule, pages, PAUSE), l'épilogue ayant la sienne. Une écriture qui expire rend
 * M12W_E_TIMEOUT, `limit_hit_ms` dit laquelle. */
void m12w_emit_set_stall_ms(m12w_emit *e, int ms);
void m12w_emit_set_close_ms(m12w_emit *e, int ms);
/* Branche (ou débranche, fn == NULL) l'abandon sur panne : demandé à chaque tour d'une écriture bloquée, jamais tant que la sortie
 * accepte des octets. Une écriture abandonnée rend M12W_E_IO et lève `aborted`. */
void m12w_emit_set_abort(m12w_emit *e, m12w_abort_fn fn, void *ctx);
/* 1 si l'URI du périphérique (DEVICE_URI) est celle d'un backend dont le canal retour parle PJL avec une vraie imprimante :
 * `usb:` ou `socket:`. NULL, vide, `ipp:`, `dnssd:`, `lpd:`… : 0, et rien ne change (ni sonde, ni écho, ni attente). */
int m12w_emit_uri_probes(const char *device_uri);
/* 1 si le canal retour est VIVANT, jugé sans bloquer et AVANT d'écrire le moindre octet d'écho : descripteur ouvert, ni
 * POLLNVAL ni POLLHUP ni POLLERR, lisible (pas ouvert en écriture seule), et si des octets attendent, une lecture en rend (ils vont au puits : ce sont des octets
 * périmés, pas une panne). Une lecture qui rend 0 est la fin de fichier : pas de canal (`3</dev/null`, backend sans retour).
 * Un canal jugé mort est lâché (back_fd = -1). Exportée pour les tests. */
int m12w_emit_channel_alive(m12w_emit *e);
/* Horloge monotone en millisecondes : la même que mesure les échéances d'écriture, exportée pour que les autres modules
 * (printer) ne comptent pas le temps autrement. */
long long m12w_now_ms(void);
/* Attend au plus `timeout_ms` (négatif = 0 : jamais sans borne) que le canal retour parle et vide UNE lecture vers le puits.
 * Rend 1 si des octets ont été lus, 0 si rien n'est venu (délai, ou signal : l'appelant regarde m12w_emit_stop_requested),
 * -1 s'il n'y a plus de canal à surveiller (absent, fin de fichier, HUP, descripteur invalide, lecture en erreur : ce n'est
 * pas une panne, le descripteur est lâché et plus jamais interrogé). Ne touche pas à la sortie. */
int m12w_emit_pump(m12w_emit *e, int timeout_ms);
/* Installe les gestionnaires (SIGPIPE ignoré, SIGTERM -> drapeau). À appeler une fois, par main. */
void m12w_emit_install_signals(void);
/* 1 si cupsd a demandé l'arrêt. */
int m12w_emit_stop_requested(void);

/* Écrit toute la mémoire donnée, en vidant le canal retour (TOUJOURS jusqu'au bout, même si le puits ne veut plus rien :
 * sinon le backend USB se bloque). M12W_E_IO si la sortie est fermée ou en erreur (ou si l'abandon sur panne l'a arrêtée),
 * M12W_E_STOP si SIGTERM est arrivé pendant l'attente, M12W_E_TIMEOUT si `stall_ms` s'est écoulé sans qu'un octet soit
 * accepté. Une erreur APRÈS qu'une partie du tampon est partie marque le flux `torn`. */
m12w_err m12w_emit_write(m12w_emit *e, const uint8_t *p, size_t n);
/* Préambule PJL + signature + START_DOC (DMCOLLATE de la 1re page) : à appeler avec la 1re page déjà complète. En un seul
 * write, ou en deux si la porte est posée ET le canal vivant (voir l'en-tête). Si la porte refuse : son code est rendu, rien
 * de plus n'est écrit, `started` reste à 0 et `gate_refused` à 1. */
m12w_err m12w_emit_begin(m12w_emit *e, const m12w_job *job, const m12w_page *first);
/* Une page déjà encodée (chunks START_PAGE … END_PAGE). */
m12w_err m12w_emit_page(m12w_emit *e, const m12w_buf *chunks);
/* Chunk PAUSE (type 11) : l'imprimante s'arrête et attend que l'utilisateur retourne la pile (recto-verso manuel). */
m12w_err m12w_emit_pause(m12w_emit *e);
/* END_DOC + épilogue PJL, en `close_ms` au plus (M12W_E_TIMEOUT sinon : le backend n'avale plus). Sans effet si rien n'est
 * parti (aucun octet pour un travail sans page) ; refusé (M12W_E_IO, rien n'est écrit) si le flux est `torn`. Dans tous les
 * cas le flux est clos ensuite (`started` retombe à 0). */
m12w_err m12w_emit_finish(m12w_emit *e);

#endif
