/* Analyseur des trames d'état que l'imprimante renvoie sur le canal retour du backend (descripteur 3) : `@PJL USTATUS
 * DEVICE|JOB|PAGE` et la réponse à `@PJL INFO STATUS`. Une trame = une ligne d'en-tête, des lignes `CLE=valeur` (fin de
 * ligne CR LF), puis FF (0x0C) :
 *
 *     @PJL INFO STATUS CR LF  CODE=41102 CR LF  DISPLAY="Normal" CR LF  ONLINE=FALSE CR LF  FF
 *
 * LE CANAL RETOUR EST UNE ENTRÉE NON FIABLE (audit-avant.md, exigence 1). L'imprimante y renvoie `NAME=`, le titre choisi par
 * l'utilisateur du document, et `DISPLAY=`, un texte localisé et libre. Donc :
 *   - `CODE=`, `ONLINE=`, `PAGES=` et `RESULT=` ne comptent que s'ils COMMENCENT une ligne ; `NAME=` et `DISPLAY=` ne sont
 *     JAMAIS lus ni copiés. Le seul texte qu'un évènement porte est le JETON d'une réponse `@PJL ECHO` (voir plus bas) : une
 *     suite de [0-9A-Za-z_-] d'au plus 40 octets, jamais écrite nulle part, seulement comparée au jeton que NOUS avons envoyé ;
 *   - la mémoire est bornée d'avance : un tampon de ligne fixe, aucun `malloc`, au plus 32 lignes lues par trame. Une ligne
 *     trop longue est JETÉE jusqu'au CR LF suivant, jamais tronquée en une ligne qui aurait l'air valide ;
 *   - ce que l'analyseur ne reconnaît pas est rejeté ou ignoré, jamais deviné : une valeur illisible, ou une clé répétée avec
 *     une valeur différente, fait rejeter la trame entière (aucun état fabriqué sous une ambiguïté) ;
 *   - le résultat ne dépend pas du découpage de l'entrée : un octet à la fois donne la même chose qu'un bloc.
 * Une instance = une structure, sans état global : plusieurs analyseurs coexistent, et P1 branche celui-ci sur le lecteur du
 * descripteur 3 d'emit.c par un puits `(fn, ctx)`. */
#ifndef M12W_USTATUS_H
#define M12W_USTATUS_H

#include <stddef.h>
#include <stdint.h>

#define M12W_USTATUS_LINE_MAX 128u /* octets d'une ligne (CR LF exclus) ; au-delà : jetée jusqu'au CR LF suivant */
#define M12W_USTATUS_LINES_MAX 32u /* lignes lues par trame, l'en-tête exclu ; les suivantes sont ignorées */
#define M12W_USTATUS_CODE_MAX 99999u /* `CODE=` : 1 à 5 chiffres */
#define M12W_ECHO_TOKEN_MAX 40u /* octets du jeton d'une réponse `@PJL ECHO` ; au-delà, la trame est rejetée */

typedef enum {
    M12W_USTATUS_DEVICE = 1, /* @PJL USTATUS DEVICE */
    M12W_USTATUS_INFO_STATUS, /* réponse à @PJL INFO STATUS */
    M12W_USTATUS_JOB,        /* @PJL USTATUS JOB : début, fin ou annulation d'un travail */
    M12W_USTATUS_PAGE,       /* @PJL USTATUS PAGE */
    M12W_USTATUS_ECHO        /* réponse à `@PJL ECHO <jeton>` : `@PJL ECHO <jeton> CR LF FF`, rien d'autre (mesuré le 26/10) */
} m12w_ustatus_kind;

typedef enum { M12W_USTATUS_ONLINE_UNKNOWN = 0, M12W_USTATUS_ONLINE_FALSE, M12W_USTATUS_ONLINE_TRUE } m12w_ustatus_online;

typedef enum {
    M12W_USTATUS_PHASE_NONE = 0,
    M12W_USTATUS_PHASE_START,
    M12W_USTATUS_PHASE_END,
    M12W_USTATUS_PHASE_CANCELED
} m12w_ustatus_phase;

typedef enum {
    M12W_USTATUS_RESULT_NONE = 0,
    M12W_USTATUS_RESULT_OK,
    M12W_USTATUS_RESULT_USER_CANCELED,
    M12W_USTATUS_RESULT_HOST_CANCELED,
    M12W_USTATUS_RESULT_RESOURCE_CANCELED,
    M12W_USTATUS_RESULT_OTHER /* RESULT= présent mais d'une autre valeur : jamais lu comme un succès */
} m12w_ustatus_result;

/* Une trame close par FF et acceptée. Aucun champ texte hors `token`, exprès. */
typedef struct {
    m12w_ustatus_kind kind;
    int has_code; /* 1 si un `CODE=` valide a été lu : toujours 1 pour DEVICE et INFO_STATUS (sans code, la trame est rejetée) */
    unsigned code; /* 0 à 99999 ; 0 si !has_code */
    m12w_ustatus_online online;
    m12w_ustatus_phase job_phase;
    m12w_ustatus_result result;
    int pages; /* `PAGES=` (0 à 99999), -1 si absent ou illisible */
    /* Pour ECHO seulement (vide sinon) : le jeton de l'en-tête, terminé par 0. Une réponse dont le jeton est vide, plus long que
     * M12W_ECHO_TOKEN_MAX, ou qui sort de [0-9A-Za-z_-] est REJETÉE (aucun évènement, `malformed` +1) : on ne compare jamais
     * une chaîne dont on ne connaît pas la forme. Les lignes d'une trame ECHO après l'en-tête ne sont pas lues. */
    char token[M12W_ECHO_TOKEN_MAX + 1u];
} m12w_ustatus_event;

typedef void (*m12w_ustatus_sink)(const m12w_ustatus_event *ev, void *ctx);

/* Compteurs observables (tests, et `DEBUG:` de P1) : saturent, ne rebouclent pas. */
typedef struct {
    unsigned long frames;          /* trames acceptées, donc évènements émis */
    unsigned long malformed;       /* trames rejetées : valeur illisible ou ambiguë, code absent, trame abandonnée par un nouvel en-tête */
    unsigned long discarded_lines; /* lignes plus longues que M12W_USTATUS_LINE_MAX, ou coupées par un FF avant leur CR LF */
} m12w_ustatus_counters;

/* Tout est dans la structure ; les champs sont à l'analyseur, seul `count` se lit de l'extérieur. */
typedef struct {
    m12w_ustatus_sink sink;
    void *ctx;
    m12w_ustatus_counters count;

    uint8_t line[M12W_USTATUS_LINE_MAX];
    size_t line_len;
    unsigned char pending_cr; /* un CR vient d'arriver : il fait partie de la ligne si un autre octet que LF le suit */
    unsigned char overflow;   /* la ligne en cours a dépassé le tampon : on la jette jusqu'au CR LF */

    unsigned char in_frame;
    unsigned char bad; /* la trame en cours est ambiguë ou illisible : elle sera rejetée à son FF */
    unsigned lines;    /* lignes de la trame en cours, l'en-tête exclu */
    m12w_ustatus_event ev;
} m12w_ustatus;

/* `sink` peut être NULL (les compteurs tournent quand même). Il est appelé depuis m12w_ustatus_feed, une fois par trame
 * acceptée, quand le FF la clôt. */
/* 1 si `tok[0..n)` est un jeton d'écho bien formé : 1 à M12W_ECHO_TOKEN_MAX octets de [0-9A-Za-z_-], rien d'autre. UNE seule
 * définition pour ce que nous ÉCRIVONS (src/emit.c, src/printer.c) et ce que nous LISONS (l'analyseur) : un jeton que nous
 * mettons sur le fil est toujours un jeton que nous reconnaissons au retour, et un octet quelconque n'y passe jamais. */
int m12w_echo_token_valid(const uint8_t *tok, size_t n);

void m12w_ustatus_init(m12w_ustatus *u, m12w_ustatus_sink sink, void *ctx);

/* Consomme `n` octets quelconques (0x00 et 8 bits compris), par morceaux de n'importe quelle taille. */
void m12w_ustatus_feed(m12w_ustatus *u, const void *data, size_t n);

#endif
