/* LA CONVERSATION AVEC L'IMPRIMANTE (PLAN.md « Architecture ») : ce que le canal retour du backend veut dire, et ce qu'on en
 * montre à CUPS. Quatre choses, aucune ne parle au système de fichiers ni au réseau :
 *   (a) les DURÉES nommées, avec leurs défauts, surchargeables par `M12W_T_<NOM>` pour les bancs seulement, bornées ;
 *   (b) l'ÉMETTEUR D'ÉTATS : traduit un évènement de l'analyseur (src/ustatus.c) en lignes `STATE:` / `INFO:` de cupsd, via
 *       la table (src/states.c) et l'enregistreur (src/log.c) ;
 *   (c) la POLITIQUE D'ATTENTE AVANT ENVOI (P2) : la sonde (l'imprimante répond-elle MAINTENANT ?) puis l'attente d'une
 *       intervention (papier, porte, bourrage) ou le refus immédiat d'une panne. Les attentes se font par une POMPE et un test
 *       d'arrêt qu'on leur donne (emit.c en fournit une vraie, les bancs une fausse avec une fausse horloge) : ce module ne lit
 *       aucun descripteur et ne dort jamais lui-même ;
 *   (d) LA POLITIQUE EN COURS DE TRAVAIL ET APRÈS (P3) : l'attente aux frontières (entre deux pages, après la PAUSE du
 *       recto-verso), le jugement d'une panne fatale, les messages des écritures bornées (src/emit.c ne fait que borner), et
 *       l'attente du JOB END après l'épilogue, à deux régimes. Même principe : une pompe et un arrêt donnés, aucun descripteur.
 *
 * Entrée : les octets du fd 3, par le puits d'emit.c (m12w_printer_feed). Sortie : stderr, par m12w_log_state_set/clear et
 * m12w_log_info. Aucun texte venu de l'imprimante (DISPLAY, NAME) n'atteint ces lignes : ce qu'on écrit est la raison et le
 * texte CONSTANT de la table, choisis par le code.
 *
 * Règles de l'émetteur :
 *   - on n'écrit qu'au CHANGEMENT : un état identique à celui qui est affiché ne produit rien, quel que soit le nombre de
 *     trames qui le répètent ;
 *   - ANTI-REBOND : un changement qui arrive moins de T_DEBOUNCE_MS après la dernière écriture est DIFFÉRÉ, pas perdu ; le
 *     dernier état différé s'écrit dès que le délai est écoulé (au tick suivant) OU dès que le canal retour se ferme
 *     (m12w_printer_closed : plus aucune trame ne viendra le remplacer), et s'il redevient l'état affiché avant cela, rien
 *     n'est écrit du tout (A, B, A : silence) ;
 *   - on ne retire que ce que NOUS avons posé : jamais `STATE: none`, jamais une raison posée par le backend ;
 *   - au plus M12W_PRINTER_REASONS_MAX raisons posées à la fois (tableau fixe, aucun malloc) : une de plus est REFUSÉE ;
 *   - au plus M12W_PRINTER_LINES_MAX lignes d'état par travail, puis UNE ligne `DEBUG:` et le silence ; seul le retrait
 *     final (m12w_printer_finish) passe outre : sans lui la raison resterait affichée après la fin du travail.
 * Un m12w_printer ne se copie pas après m12w_printer_init* : l'analyseur qu'il contient garde un pointeur sur lui. */
#ifndef M12W_PRINTER_H
#define M12W_PRINTER_H

#include <stddef.h>
#include <stdint.h>

#include "log.h"
#include "states.h"
#include "ustatus.h"

/* ---- (a) durées ---- */

typedef enum {
    M12W_T_PROBE_SOFT_MS,     /* sonde sans réponse : INFO « l'imprimante ne répond pas encore »                    (5 000) */
    M12W_T_PROBE_MS,          /* sonde sans réponse : échec, sortie 1, aucun octet de travail parti                (45 000) */
    M12W_T_ATTENTION_PRE_MS,  /* intervention demandée AVANT le premier octet (papier, porte, bourrage)           (600 000) */
    M12W_T_ATTENTION_MID_MS,  /* intervention à une frontière ; aucun octet accepté pendant un tampon ; JOB END   (600 000) */
    M12W_T_CLOSE_MS,          /* écriture de END_DOC + épilogue                                                     (5 000) */
    M12W_T_JOBEND_MS,         /* attente du JOB END après l'épilogue, sans état récupérable actif                  (60 000) */
    M12W_T_DEBOUNCE_MS,       /* un changement d'état n'est pas écrit plus d'une fois dans ce délai                    (500) */
    M12W_T_COUNT
} m12w_duration_id;

#define M12W_T_FLOOR_MS 50      /* plancher : une durée à 0 ou négative ne SUPPRIME pas l'attente, elle devient 50 ms */
#define M12W_T_CEIL_MS 3600000  /* plafond : une valeur énorme ne la rend pas infinie, elle devient une heure */

typedef struct {
    int ms[M12W_T_COUNT];
} m12w_durations;

/* Nom de la variable d'environnement qui surcharge la durée (« M12W_T_PROBE_SOFT_MS »), défaut, ou NULL / 0 hors bornes. */
const char *m12w_duration_env_name(m12w_duration_id id);
int m12w_duration_default(m12w_duration_id id);

/* Lecture PURE d'une valeur : des chiffres décimaux, précédés d'un `-` éventuel, RIEN d'autre (ni espace, ni `+`, ni `0x`, ni
 * `1e3`, ni texte vide) ; tout le reste est illisible et rend `dflt`. Une valeur lisible est bornée à
 * [M12W_T_FLOOR_MS, M12W_T_CEIL_MS] : 0 et les négatives donnent le plancher, une valeur qui déborde donne le plafond. */
int m12w_duration_parse(const char *text, int dflt);

/* Lit les sept durées par `env(nom)` (NULL = getenv). Une variable absente laisse le défaut. */
typedef const char *(*m12w_env_fn)(const char *name);
void m12w_durations_load(m12w_durations *d, m12w_env_fn env);

/* ---- (b) l'émetteur d'états ---- */

#define M12W_PRINTER_REASONS_MAX 8u
#define M12W_PRINTER_LINES_MAX 200u
#define M12W_PRINTER_TEXT_MAX 192u /* la plus longue ligne de la table + « (code 99999) » */

/* Horloge en millisecondes, monotone ; injectable pour que les bancs fassent avancer le temps sans dormir. */
typedef long long (*m12w_clock_fn)(void *ctx);

/* Ce qui est affiché dans la file : rien (active == 0), ou une raison et son texte. */
typedef struct {
    int active;
    char reason[M12W_REASON_MAX + 1u];
    char text[M12W_PRINTER_TEXT_MAX];
} m12w_printer_view;

typedef struct {
    unsigned long deferred;   /* changements différés par l'anti-rebond (un même état peut y compter plusieurs fois) */
    unsigned long suppressed; /* changements non écrits parce que le plafond de lignes était atteint */
    unsigned long refused;    /* raisons refusées : invalide, ou le tableau des raisons posées est plein */
} m12w_printer_stats;

typedef struct {
    m12w_durations dur;
    m12w_lang lang;
    m12w_clock_fn clock;
    void *clock_ctx;
    m12w_ustatus parser;
    char posed[M12W_PRINTER_REASONS_MAX][M12W_REASON_MAX + 1u]; /* ce que NOUS avons posé et pas encore retiré */
    unsigned nposed;
    m12w_printer_view shown;   /* ce qui est affiché par les évènements */
    int info_set;              /* 1 si un message INFO: de nous est affiché (à effacer à la fin) */
    m12w_printer_view pending; /* le dernier changement différé par l'anti-rebond */
    int has_pending;
    int closed;                /* le canal retour est fermé (m12w_printer_closed) : plus d'anti-rebond, plus rien ne sera différé */
    long long last_write_ms;
    int has_written;
    unsigned lines;            /* lignes comptées contre le plafond (hors retrait final) */
    int cap_noted;             /* la ligne DEBUG du plafond est écrite */
    int refused_noted;         /* la ligne DEBUG d'une raison refusée est écrite */
    int has_ignored;           /* le dernier évènement ignoré (pour ne pas écrire deux fois le même DEBUG) */
    unsigned ignored_code;
    m12w_ustatus_online ignored_online;
    m12w_printer_stats stats;
    /* ---- (c) sonde et attente d'intervention ---- */
    int proof_echo;            /* 1 : seule la réponse à NOTRE écho prouve que l'imprimante répond ; 0 : toute trame d'état valide */
    char token[M12W_ECHO_TOKEN_MAX + 1u];
    int token_set;
    int echo_seen;             /* une réponse ECHO au bon jeton est arrivée */
    int frame_seen;            /* une trame d'état valide (DEVICE ou INFO STATUS avec un code) est arrivée */
    unsigned long echo_other;  /* réponses ECHO à un AUTRE jeton, écartées (réponse périmée d'une session précédente) */
    m12w_state_class att_cls;  /* la classe du DERNIER état lu (INFO tant qu'aucun n'est venu : on ne devine pas) */
    char att_text[M12W_PRINTER_TEXT_MAX]; /* son texte constant de la table, vide pour INFO */
    int probe_info;            /* le dernier INFO: écrit par nous est « ne répond pas encore » : à effacer dès la réponse */
    /* ---- (d) frontières et fin du travail ---- */
    int epi_marked;            /* notre épilogue est ENTIÈREMENT écrit (m12w_printer_epilogue_written) : les JOB/PAGE qui suivent comptent */
    long long epi_ms;          /* l'instant de cette marque, à l'horloge du m12w_printer */
    long long progress_ms;     /* l'instant du dernier JOB/PAGE valide reçu APRÈS la marque (0 = aucun) */
    unsigned long early_frames; /* JOB/PAGE reçus AVANT la marque : ils ne libèrent rien (un JOB END d'un travail précédent) */
    unsigned long late_frames;  /* JOB/PAGE reçus après la marque */
    int outcome;               /* 0 = rien, 1 = RESULT=OK, 2 = annulé : le PREMIER verdict reçu après la marque reste */
    m12w_ustatus_result cancel_result; /* qui a annulé (quand outcome == 2) */
    int fatal_said;            /* l'ERROR: d'une panne fatale est déjà écrit : on ne le répète pas */
} m12w_printer;

/* Version du processus : durées de l'environnement (M12W_T_*), langue de LC_ALL > LC_MESSAGES > LANG, horloge d'emit.c. */
void m12w_printer_init(m12w_printer *p);
/* Version des bancs : tout est donné. `clock == NULL` = l'horloge d'emit.c. */
void m12w_printer_init_with(m12w_printer *p, const m12w_durations *d, m12w_lang lang, m12w_clock_fn clock, void *clock_ctx);

/* Le puits du canal retour (signature m12w_back_sink_fn d'emit.h) : `ctx` est le m12w_printer. `n == 0` : le temps a passé,
 * un changement différé dont le délai est écoulé s'écrit. */
void m12w_printer_feed(const uint8_t *data, size_t n, void *ctx);
void m12w_printer_tick(m12w_printer *p);
/* Le canal retour est FERMÉ : plus aucune trame ne peut venir, l'anti-rebond n'a plus d'objet. Le changement DIFFÉRÉ, s'il y en a un,
 * s'écrit tout de suite (sous le plafond de lignes, comme toute ligne) et ce qui arrive ensuite n'est plus différé : l'affichage
 * finit égal au dernier état lu. Idempotente, sans effet si rien n'est différé. emit.c l'appelle (par m12w_emit_set_back_closed) à
 * la fermeture qu'il constate ; les attentes ci-dessous l'appellent quand leur pompe rend -1. Aucun effet sur le flux d'impression. */
void m12w_printer_closed(m12w_printer *p);

/* Pose / retire UNE raison (sans `-error`) en dehors des évènements : pour les phases suivantes (sonde, attentes). Rend 0 si
 * la raison est posée (ou l'était déjà), 1 si le plafond de lignes l'a fait taire (rien n'est posé), -1 si elle est refusée
 * (caractère hors [a-z-], ou déjà M12W_PRINTER_REASONS_MAX raisons posées). Un retrait n'écrit que pour une raison posée par
 * nous et n'est jamais retenu par le plafond. */
int m12w_printer_pose(m12w_printer *p, const char *reason);
void m12w_printer_retract(m12w_printer *p, const char *reason);

/* Fin du travail, quelle qu'en soit l'issue : retire TOUT ce que nous avons posé (jamais `STATE: none`), efface notre message
 * INFO:, oublie l'état différé. Sans effet répété. À appeler à UN seul endroit, après la fin de run() (main.c). */
void m12w_printer_finish(m12w_printer *p);

/* ---- (c) la sonde et l'attente d'intervention ---- */

/* QUI PROUVE QUE L'IMPRIMANTE RÉPOND. 1 : seule une réponse `@PJL ECHO <jeton>` au jeton EXACT de ce travail le prouve ; la
 * ligne d'écho est alors écrite dans le flux (une ligne de plus que le filtre HP, sur canal vivant seulement). 0 : toute trame
 * d'état valide le prouve, et le flux n'a pas un octet de plus que celui de HP.
 * POURQUOI 1 : une réponse arrive parfois dans la session SUIVANTE et dans le désordre (mesuré le 26/10 : 5 sondes à vide sur 20
 * ont reçu deux STATUS, 5 seulement un PAGECOUNT) ; « une trame reçue » ne prouve donc pas que l'imprimante répond MAINTENANT.
 * GARDE P5 : l'écho n'est PAS encore mesuré dans un vrai travail (Sam doit être présent). Si cette mesure le condamne, passer
 * cette constante à 0 est le SEUL changement à faire (elle commande la ligne écrite par emit.c ET le jugement de
 * printer_answered ci-dessous) : un commit. */
#ifndef M12W_PROBE_BY_ECHO
#define M12W_PROBE_BY_ECHO 1
#endif
#define M12W_WAIT_STEP_MS 200 /* un tour d'attente ne dépasse pas ceci : l'arrêt demandé (SIGTERM) est vu à ce rythme au pire */

/* Arme le jeton de CE travail : pid, horloge monotone et compteur, en hexadécimal, 40 octets au plus (unique par exécution, donc
 * une réponse périmée d'un travail précédent ne peut pas passer pour la nôtre). À faire AVANT la première écriture : la réponse
 * peut arriver pendant que le préambule part. Sans effet si la preuve n'est pas l'écho. */
void m12w_printer_arm(m12w_printer *p);
/* Pour les bancs : impose le jeton. 0 si accepté, -1 s'il est vide, trop long ou hors de [0-9A-Za-z_-]. */
int m12w_printer_set_token(m12w_printer *p, const char *token);
/* Le jeton à écrire dans le flux, ou NULL (preuve par trame, ou rien d'armé) : alors emit.c n'écrit aucune ligne d'écho. */
const char *m12w_printer_token(const m12w_printer *p);

/* Pompe : attend au plus `timeout_ms` que le canal retour parle et envoie ce qui vient à m12w_printer_feed. Rend 1 si des octets
 * ont été lus, 0 si rien n'est venu (délai ou signal), -1 s'il n'y a plus de canal. Même contrat que m12w_emit_pump. */
typedef int (*m12w_pump_fn)(void *ctx, int timeout_ms);
/* 1 si un arrêt est demandé (SIGTERM). NULL = jamais. */
typedef int (*m12w_stop_fn)(void);

typedef enum {
    M12W_PROBE_ANSWERED = 0, /* l'imprimante répond MAINTENANT : on continue */
    M12W_PROBE_CLOSED,       /* le canal retour s'est fermé pendant l'attente : ce n'est pas une panne, on continue comme avant */
    M12W_PROBE_SILENT,       /* T_PROBE_MS écoulé sans réponse : ERROR écrit, le travail est refusé */
    M12W_PROBE_STOPPED       /* arrêt demandé : rien d'écrit par la sonde */
} m12w_probe_result;

/* La sonde : attend la réponse de l'imprimante. À M12W_T_PROBE_SOFT_MS de silence, UN `INFO:` « l'imprimante ne répond pas
 * encore » (effacé dès la réponse) ; à M12W_T_PROBE_MS, UN `ERROR:` qui dit quoi faire (allumer, brancher, éteindre puis
 * rallumer). Les échéances se mesurent à l'horloge du m12w_printer depuis l'appel : un canal BAVARD (trames qui ne sont pas la
 * réponse, échos d'un autre jeton) ne les repousse pas, et une réponse qui arrive après l'échéance ne sauve pas le travail. */
m12w_probe_result m12w_printer_probe(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop);

typedef enum {
    M12W_ATTENTION_GO = 0,  /* rien à attendre (prêt, état inconnu, canal fermé) : le préambule peut finir de partir */
    M12W_ATTENTION_FATAL,   /* panne qu'attendre ne règle pas : ERROR écrit, le travail est refusé */
    M12W_ATTENTION_TIMEOUT, /* intervention demandée et non faite en M12W_T_ATTENTION_PRE_MS : ERROR écrit, travail refusé */
    M12W_ATTENTION_STOPPED  /* arrêt demandé */
} m12w_attention_result;

/* L'attente AVANT le premier octet de travail, d'après le DERNIER état lu (m12w_printer_feed l'a posé par `STATE: +raison`
 * pour une intervention). Récupérable (papier, porte, bourrage…) : on attend qu'un état sans intervention arrive, au plus
 * M12W_T_ATTENTION_PRE_MS depuis le premier constat ; l'échéance n'est pas repoussée par un état qui change. Fatal : refus tout
 * de suite. Aucun état lu : on ne devine pas, on continue. */
m12w_attention_result m12w_printer_wait_attention(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop);

/* ---- (d) frontières, panne fatale, écritures bornées, fin du travail (P3) ---- */

/* Une durée de ce m12w_printer (celles de M12W_T_*, bornées) : main.c ne porte AUCUN nombre de durée, il demande. */
int m12w_printer_duration_ms(const m12w_printer *p, m12w_duration_id id);
/* 1 si la sonde a eu sa réponse (l'écho au bon jeton, ou une trame d'état selon M12W_PROBE_BY_ECHO) : un canal qui n'a jamais
 * répondu (absent, `/dev/null`, mort) ne sert à rien attendre après l'épilogue. */
int m12w_printer_answered(const m12w_printer *p);

/* 1 si le DERNIER état lu est une panne qu'attendre ne règle pas (50xxx, moteur, four). C'est ce que demande l'abandon d'une
 * écriture bloquée (m12w_emit_set_abort) ; ne dit rien et n'écrit rien. */
int m12w_printer_fatal(const m12w_printer *p);
/* Écrit l'ERROR: de la panne fatale (une seule fois par travail, même appelée deux fois). */
void m12w_printer_say_fatal(m12w_printer *p);
/* L'ERROR: d'une écriture qui a expiré (m12w_emit : `limit_hit_ms` dit après combien de temps). `closing` : c'était l'épilogue
 * (le backend n'avale plus la fin du travail) et non un tampon de page. Dans les deux cas : éteindre puis rallumer. */
void m12w_printer_say_write_timeout(m12w_printer *p, int limit_ms, int closing);

/* L'attente à une FRONTIÈRE (entre deux pages, après la PAUSE du recto-verso) : d'abord on vide ce qui est déjà arrivé sur le
 * canal (l'état lu est celui de MAINTENANT), puis même décision que m12w_printer_wait_attention mais bornée par
 * M12W_T_ATTENTION_MID_MS. Panne fatale : refus tout de suite (FATAL, ERROR écrit). Intervention non faite à l'échéance :
 * TIMEOUT, ERROR écrit ; l'appelant clôt alors proprement le flux (m12w_emit_finish, borné par M12W_T_CLOSE_MS) et sort en 1. */
m12w_attention_result m12w_printer_wait_frontier(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop);

/* À appeler quand notre épilogue est ENTIÈREMENT écrit : vide d'abord ce qui est déjà arrivé (un JOB END d'un travail précédent,
 * lu juste avant, ne doit rien libérer), puis pose la marque. Les JOB/PAGE reçus AVANT ne libèrent rien ; ceux d'APRÈS comptent. */
void m12w_printer_epilogue_written(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx);

typedef enum {
    M12W_JOBEND_DONE = 0,   /* RESULT=OK : le travail est fini, sortie 0 */
    M12W_JOBEND_CANCELED,   /* annulé sur l'imprimante (USER/HOST/RESOURCE_CANCELED) : ERROR écrit, sortie 1 */
    M12W_JOBEND_UNCONFIRMED, /* échéance sans état d'erreur : WARNING écrit, sortie 0 (l'imprimante n'a rien dit de contraire) */
    M12W_JOBEND_FAILED,     /* échéance (ou canal fermé) AVEC un état d'erreur actif : ERROR écrit, sortie 1 */
    M12W_JOBEND_NO_CHANNEL, /* le canal s'est fermé sans verdict ni état d'erreur : WARNING écrit, sortie 0 */
    M12W_JOBEND_STOPPED     /* arrêt demandé (SIGTERM) : rien d'écrit */
} m12w_jobend_result;

/* L'attente du JOB END APRÈS l'épilogue, comptée depuis la marque (m12w_printer_epilogue_written). Deux régimes :
 *   A. un état RÉCUPÉRABLE est actif (le Go se joue ici : papier, porte, PAUSE) : jusqu'à M12W_T_ATTENTION_MID_MS ;
 *   B. sinon : M12W_T_JOBEND_MS, REPARTI À ZÉRO par tout JOB ou PAGE valide reçu après la marque (un document de 50 pages
 *      imprime plus d'une minute), sans jamais dépasser M12W_T_ATTENTION_MID_MS depuis l'épilogue. Quand l'intervention est faite
 *      (A -> B), la fenêtre repart aussi : sans cela un Go pressé à la minute 9 laisserait zéro seconde à l'impression.
 * FORMES MESURÉES le 27/10 (P5, tests/unit/retour-reel/travail-auto-1page.bin) : le JOB END réel est `@PJL USTATUS JOB CR LF END
 * CR LF RESULT=OK CR LF PAGES=1 CR LF FF` (phase sur sa propre ligne, ni NAME= ni ID=) et la trame PAGE `@PJL USTATUS PAGE CR LF 1
 * CR LF FF`. L'analyseur accepte aussi la phase sur l'en-tête (`@PJL USTATUS JOB END`), jamais vue. Un END SANS `RESULT=` (ou d'une
 * autre valeur) n'est ni un succès ni une annulation : il compte comme un signe de vie et l'attente continue (défensif : le vrai END
 * porte RESULT=OK). Jamais capturé : les trames d'un Go qui libère une page tenue, l'annulation depuis l'imprimante. */
m12w_jobend_result m12w_printer_wait_job_end(m12w_printer *p, m12w_pump_fn pump, void *pump_ctx, m12w_stop_fn stop);

#endif
