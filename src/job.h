/* Le travail : ce que dit la ligne de commande de cupsd (titre, options) combiné au PPD, avant toute page.
 * C'est ici, et nulle part ailleurs, que les options du travail deviennent des octets PJL (docs/FORMAT-ZJS-M12W.md §6). */
#ifndef M12W_JOB_H
#define M12W_JOB_H

#include <stddef.h>

#include "buf.h"
#include "errors.h"
#include "pjl.h"
#include "ppdmin.h"

#define M12W_PJL_SETTINGS_MAX 4096u /* lignes `@PJL SET …` développées */

typedef struct {
    char title[M12W_TITLE_MAX + 1u]; /* titre assaini (pjl.h) */
    m12w_buf pjl;                    /* lignes de réglage PJL, chacune terminée par CR LF, dans l'ordre du PPD */
    int econo;                       /* valeur de ECONOMODE : 1 si l'option EconoMode est présente et différente de « false » */
    int manual_duplex;               /* sides=two-sided-long-edge|short-edge : recto-verso manuel (P5) */
} m12w_job;

/* `options` : la chaîne de cupsd (argv[5]), analysée par libcups (cupsParseOptions : citations, « no<option> »).
 * Une valeur de pjlDensity/pjlJamRecovery qui n'est pas un choix du PPD n'est pas un échec : AVERTISSEMENT et choix par
 * défaut du PPD (le travail est imprimable ; docs §6). M12W_E_PPD si un gabarit est refusé. */
m12w_err m12w_job_make(const char *title, const char *options, const m12w_ppd *ppd, m12w_job *job);
void m12w_job_free(m12w_job *job);

#endif
