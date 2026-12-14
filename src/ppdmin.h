/* Lecteur PPD MINIMAL (PLAN.md §1) : on ne lit que ce que HP lit pour la M12w, et rien d'autre.
 *   *cupsPJL <option>: "<gabarit>"        le gabarit PJL de l'option (voir pjl.h)
 *   *Default<option>: <choix>             le choix par défaut
 *   *<option> <choix>[/texte]: "..."      un choix valide
 * POURQUOI pas l'API `ppd*` de libcups : dépréciée en CUPS 2.x, sortie de libcups en CUPS 3 (libppd). Ce lecteur ne
 * dépend que de la libc. Grammaire et bornes : docs/FORMAT-ZJS-M12W.md §6. Le fichier est une entrée à borner même s'il
 * vient du PPD de la file : un PPD abîmé ne doit ni boucler ni déborder. */
#ifndef M12W_PPDMIN_H
#define M12W_PPDMIN_H

#include <stddef.h>

#include "errors.h"

#define M12W_PPD_MAX_BYTES (1u << 20) /* taille du fichier : 1 Mio (celui de HP fait 70 Ko) */
#define M12W_PPD_LINE_MAX 4096u       /* au-delà, la fin de ligne est ignorée */
#define M12W_PPD_MAX_PJL 8u           /* options à gabarit PJL */
#define M12W_PPD_MAX_CHOICES 16u      /* choix retenus par option */
#define M12W_PPD_NAME_MAX 48u         /* octets d'un nom d'option ou de choix, NUL compris */
#define M12W_PPD_TMPL_MAX 256u        /* octets d'un gabarit, NUL compris */

typedef struct {
    char name[M12W_PPD_NAME_MAX];                           /* pjlDensity */
    char tmpl[M12W_PPD_TMPL_MAX];                           /* @PJL SET DENSITY = %s%n */
    char deflt[M12W_PPD_NAME_MAX];                          /* choix par défaut, orthographe du PPD */
    char choices[M12W_PPD_MAX_CHOICES][M12W_PPD_NAME_MAX];
    unsigned nchoices;
} m12w_ppd_pjl;

typedef struct {
    m12w_ppd_pjl pjl[M12W_PPD_MAX_PJL]; /* dans l'ordre du PPD : c'est l'ordre des lignes dans le flux */
    unsigned npjl;
} m12w_ppd;

/* M12W_E_IO (fichier illisible), M12W_E_RANGE (trop gros, trop d'options ou de choix, gabarit trop long),
 * M12W_E_PPD (nom ou choix hors [A-Za-z0-9_.+-], option en double, sans choix ou sans défaut valide). */
m12w_err m12w_ppd_load(const char *path, m12w_ppd *ppd);
m12w_err m12w_ppd_parse(const char *text, size_t len, m12w_ppd *ppd);

/* Le choix de l'option dont le nom égale `value` (insensible à la casse), dans l'orthographe du PPD ; NULL sinon. */
const char *m12w_ppd_find_choice(const m12w_ppd_pjl *opt, const char *value);

#endif
