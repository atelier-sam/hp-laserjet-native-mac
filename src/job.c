#include "job.h"

#include <cups/cups.h>
#include <string.h>
#include <strings.h>

#include "log.h"

m12w_err m12w_job_make(const char *title, const char *options, const m12w_ppd *ppd, m12w_job *job)
{
    if (ppd == NULL || job == NULL)
        return M12W_E_ARG;
    memset(job, 0, sizeof *job);
    m12w_buf_init(&job->pjl, M12W_PJL_SETTINGS_MAX);
    m12w_pjl_sanitize_title(title, job->title);

    cups_option_t *opts = NULL;
    const int nopts = cupsParseOptions(options != NULL ? options : "", 0, &opts);
    m12w_err e = M12W_OK;
    for (unsigned i = 0; i < ppd->npjl && e == M12W_OK; i++) {
        const m12w_ppd_pjl *o = &ppd->pjl[i];
        const char *wanted = cupsGetOption(o->name, nopts, opts);
        const char *choice = wanted != NULL ? m12w_ppd_find_choice(o, wanted) : NULL;
        if (wanted != NULL && choice == NULL)
            m12w_log_warn("%s: valeur « %s » inconnue du PPD, choix par défaut « %s »", o->name, wanted, o->deflt);
        const size_t before = job->pjl.len;
        e = m12w_pjl_expand(o->tmpl, choice != NULL ? choice : o->deflt, &job->pjl);
        if (e == M12W_OK)
            e = m12w_pjl_check_settings(job->pjl.len > before ? (const char *)job->pjl.data + before : NULL,
                                        job->pjl.len - before);
        if (e == M12W_E_PPD)
            m12w_log_error("%s: gabarit *cupsPJL refusé", o->name);
        else if (e == M12W_E_NOMEM)
            m12w_log_error("%s: les réglages PJL dépassent %u octets", o->name, M12W_PJL_SETTINGS_MAX);
    }
    /* EconoMode ne passe pas par le PPD (mesuré : indépendant de lui) : l'option est présente et n'est pas « false ». */
    const char *econo = cupsGetOption("EconoMode", nopts, opts);
    job->econo = econo != NULL && strcasecmp(econo, "false") != 0;
    const char *sides = cupsGetOption("sides", nopts, opts);
    job->manual_duplex = sides != NULL && (strcasecmp(sides, "two-sided-long-edge") == 0 ||
                                           strcasecmp(sides, "two-sided-short-edge") == 0);
    cupsFreeOptions(nopts, opts);
    if (e != M12W_OK)
        m12w_job_free(job);
    return e;
}

void m12w_job_free(m12w_job *job)
{
    if (job != NULL)
        m12w_buf_free(&job->pjl);
}
