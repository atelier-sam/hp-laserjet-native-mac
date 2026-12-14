#include "log.h"

#include <stdarg.h>
#include <stdio.h>

/* Une ligne par appel, d'un seul fwrite : deux messages de deux processus ne s'entrelacent pas au milieu d'une ligne. */
static void emit(const char *prefix, const char *fmt, va_list ap) __attribute__((format(printf, 2, 0)));
static void emit(const char *prefix, const char *fmt, va_list ap)
{
    char msg[1024];
    (void)vsnprintf(msg, sizeof msg, fmt, ap);
    for (char *p = msg; *p != '\0'; p++)
        if ((unsigned char)*p < 0x20 || *p == 0x7f)
            *p = '?';
    char line[1100];
    const int n = snprintf(line, sizeof line, "%s%s\n", prefix, msg);
    if (n > 0 && (size_t)n < sizeof line)
        (void)fwrite(line, 1, (size_t)n, stderr);
}

/* Les lignes que ce fichier compose lui-même (STATE:, INFO: vide) passent par le même enregistreur que les autres. */
static void emitf(const char *prefix, const char *fmt, ...) __attribute__((format(printf, 2, 3)));
static void emitf(const char *prefix, const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    emit(prefix, fmt, ap);
    va_end(ap);
}

void m12w_log_error(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    emit("ERROR: ", fmt, ap);
    va_end(ap);
}

void m12w_log_warn(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    emit("WARNING: ", fmt, ap);
    va_end(ap);
}

void m12w_log_info(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    emit("INFO: ", fmt, ap);
    va_end(ap);
}

void m12w_log_debug(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    emit("DEBUG: ", fmt, ap);
    va_end(ap);
}

void m12w_log_info_clear(void)
{
    emitf("INFO:", "%s", ""); /* « %s » et non un format vide : -Wformat-zero-length ; la ligne est « INFO: » seule */
}

void m12w_log_page(unsigned number, unsigned copies)
{
    (void)fprintf(stderr, "PAGE: %u %u\n", number, copies);
}

/* Une raison d'état n'a le droit que de ressembler à `media-needed` : c'est ce qui rend impossible d'y glisser un espace
 * (une seconde raison sur la même ligne), un retour à la ligne (une fausse ligne de journal) ou un signe (`+-x`). */
int m12w_log_reason_valid(const char *reason)
{
    if (reason == NULL || reason[0] == '\0' || reason[0] == '-')
        return 0;
    size_t n = 0;
    for (const char *p = reason; *p != '\0'; p++, n++)
        if (n >= M12W_REASON_MAX || !((*p >= 'a' && *p <= 'z') || *p == '-'))
            return 0;
    return 1;
}

int m12w_log_state_set(const char *reason)
{
    if (!m12w_log_reason_valid(reason))
        return -1;
    emitf("STATE: ", "+%s-error", reason);
    return 0;
}

int m12w_log_state_clear(const char *reason)
{
    if (!m12w_log_reason_valid(reason))
        return -1;
    emitf("STATE: ", "-%s-error", reason);
    return 0;
}
