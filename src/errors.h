/* Codes d'erreur internes. Chaque module renvoie M12W_OK ou un de ces codes ; main.c les traduit en message
 * « ERROR: » sur stderr et en code de sortie. Un code, jamais un errno brut : le message dit CE QUI est refusé. */
#ifndef M12W_ERRORS_H
#define M12W_ERRORS_H

typedef enum {
    M12W_OK = 0,
    M12W_E_ARG,    /* appel invalide : un bug de l'appelant, pas une entrée hostile */
    M12W_E_RANGE,  /* dimension ou valeur hors des plafonds documentés (docs/FORMAT-ZJS-M12W.md §8) */
    M12W_E_NOMEM,  /* allocation refusée, ou tampon au-delà de son plafond */
    M12W_E_IO,     /* lecture ou écriture impossible */
    M12W_E_JBIG,   /* le codeur JBIG a échoué ou rendu un flux incohérent */
    M12W_E_PPD,    /* PPD illisible, incohérent, ou gabarit *cupsPJL refusé */
    M12W_E_INPUT,  /* entrée raster hors du périmètre mesuré (docs/FORMAT-ZJS-M12W.md §1) */
    M12W_E_TRUNC,  /* flux raster tronqué : en-tête ou lignes manquantes */
    M12W_E_STOP,   /* arrêt demandé (SIGTERM de cupsd) */
    M12W_E_TIMEOUT /* attente bornée arrivée à échéance : imprimante muette, ou qui n'avale plus rien */
} m12w_err;

static inline const char *m12w_strerror(m12w_err e)
{
    switch (e) {
    case M12W_OK:      return "ok";
    case M12W_E_ARG:   return "appel invalide";
    case M12W_E_RANGE: return "valeur hors des plafonds";
    case M12W_E_NOMEM: return "mémoire insuffisante";
    case M12W_E_IO:    return "erreur d'entrée-sortie";
    case M12W_E_JBIG:  return "échec de l'encodage JBIG";
    case M12W_E_PPD:   return "PPD refusé";
    case M12W_E_INPUT: return "entrée hors du périmètre mesuré";
    case M12W_E_TRUNC: return "flux raster tronqué";
    case M12W_E_STOP:  return "arrêt demandé";
    case M12W_E_TIMEOUT: return "délai dépassé";
    }
    return "erreur inconnue";
}

#endif
