/* Table code d'état de l'imprimante -> raison IPP, classe et texte, et choix de la langue. Fonctions PURES : rien n'est lu
 * dans l'environnement (les valeurs de `LC_ALL`, `LC_MESSAGES` et `LANG` sont passées en argument), rien n'est écrit.
 *
 * Les FAITS (quels codes, quelle raison) viennent de la table du filtre HP rastertozjs (extraite pour l'interopérabilité,
 * voir la mémoire reference-m12w-table-des-etats-du-filtre-hp-…) ; les TEXTES sont les nôtres, écrits ici, en français et en
 * anglais. Un texte décrit l'action à faire sans citer un bouton que personne n'a vérifié sur la M12w (jamais « Go »).
 * Rien de ce que l'imprimante envoie (DISPLAY, NAME) n'entre dans ces textes : la clé est le CODE, le texte est une constante.
 *
 * La raison est la clé IPP SANS le suffixe `-error` (`media-needed`…) : l'enregistreur ajoute le suffixe et n'accepte que les
 * caractères [a-z-], d'où la forme figée de ces chaînes. */
#ifndef M12W_STATES_H
#define M12W_STATES_H

#include <stddef.h>

#include "ustatus.h"

typedef enum {
    M12W_STATE_INFO,        /* prêt, ou ignoré : rien à afficher en erreur */
    M12W_STATE_RECOVERABLE, /* l'imprimante attend une intervention : on affiche, on attend dans la borne */
    M12W_STATE_FATAL        /* rien à attendre : échec immédiat */
} m12w_state_class;

typedef enum { M12W_LANG_EN = 0, M12W_LANG_FR } m12w_lang;

/* Résultat de m12w_state_lookup. */
typedef struct {
    const char *reason; /* `media-needed`, `media-empty`, `cover-open`, `toner-empty`, `media-jam`, `connecting-to-device`,
                           `other` ; NULL pour « prêt » et pour « ignoré » */
    m12w_state_class cls;
    const char *text; /* constante (UTF-8, sans contrôle) ; NULL si l'état est ignoré (known == 0 et reason == NULL) */
    int known;        /* 1 : le code est dans la table ; 0 : il vient d'une règle de famille ou du fourre-tout */
    unsigned code;    /* le code demandé, rendu tel quel : si `known == 0` et `reason != NULL`, l'APPELANT écrit « text (code N) » */
} m12w_state;

/* Une ligne de la table : plage de codes (bornes comprises), raison, classe, textes. */
typedef struct {
    unsigned lo, hi; /* lo == hi : un seul code */
    const char *reason;
    m12w_state_class cls;
    const char *text_fr, *text_en;
} m12w_state_entry;

/* Ce que devient un code :
 *   1. dans la table : l'entrée, quel que soit ONLINE ;
 *   2. sinon, ONLINE=TRUE : classe INFO, `known = 0`, aucune raison (l'appelant écrira une ligne DEBUG:) ;
 *   3. sinon (ONLINE=FALSE ou inconnu), par famille : 41xxx -> `media-needed` récupérable ; 40xxx et 50xxx -> `other` FATAL ;
 *   4. sinon ONLINE=FALSE -> `other` récupérable (« imprimante hors ligne ») ; ONLINE inconnu -> INFO, `known = 0`.
 * 10209 (le repos de la M12w, ONLINE=TRUE) n'est PAS dans la table : il passe par la règle 2, faute de preuve de ce qu'il dit. */
m12w_state m12w_state_lookup(unsigned code, m12w_ustatus_online online, m12w_lang lang);

/* La table elle-même, en lecture seule, triée par `lo` et sans recouvrement (le banc le vérifie). */
const m12w_state_entry *m12w_states_table(size_t *count);

/* Langue d'après les valeurs de `LC_ALL`, `LC_MESSAGES` et `LANG` (NULL = variable absente) : la PREMIÈRE NON VIDE décide ;
 * « fr », « fr_FR.UTF-8 », « fr_CA », « fr@euro »… -> français ; tout le reste (en, C, POSIX, inconnue) et « aucune
 * variable » -> anglais. C'est la règle POSIX : LC_ALL=C l'emporte sur LANG=fr_FR. */
m12w_lang m12w_lang_choose(const char *lc_all, const char *lc_messages, const char *lang);

#endif
