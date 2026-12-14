#include "pjl.h"

#include <string.h>
#include <strings.h>

#define UEL "\033%-12345X" /* Universal Exit Language : ESC % - 1 2 3 4 5 X */

void m12w_pjl_sanitize_title(const char *in, char *out)
{
    size_t n = 0;
    if (in == NULL) {
        out[0] = '\0';
        return;
    }
    for (; in[n] != '\0' && n < M12W_TITLE_MAX; n++) {
        const unsigned char c = (unsigned char)in[n];
        out[n] = (c < 0x20 || c == 0x7f) ? ' ' : (char)c;
    }
    /* Coupé au plafond au milieu d'un caractère UTF-8 (l'octet suivant en est une suite) : on retire le caractère
     * incomplet plutôt que d'envoyer des octets orphelins. La copie est 1 pour 1, donc out[i] suit in[i]. */
    if (in[n] != '\0' && ((unsigned char)in[n] & 0xC0u) == 0x80u) {
        while (n > 0 && ((unsigned char)out[n - 1] & 0xC0u) == 0x80u)
            n--;
        if (n > 0 && ((unsigned char)out[n - 1] & 0xC0u) == 0xC0u)
            n--;
    }
    out[n] = '\0';
}

static int control(unsigned char c)
{
    return c < 0x20 || c == 0x7f;
}

m12w_err m12w_pjl_expand(const char *tmpl, const char *choice, m12w_buf *out)
{
    if (tmpl == NULL || choice == NULL || out == NULL)
        return M12W_E_ARG;
    for (const char *t = tmpl; *t != '\0'; t++) {
        m12w_err e;
        if (control((unsigned char)*t))
            return M12W_E_PPD;
        if (*t != '%') {
            e = m12w_buf_append(out, t, 1);
        } else {
            t++;
            if (*t == 's') {
                e = m12w_buf_append(out, choice, strlen(choice));
            } else if (*t == 'n') {
                e = m12w_buf_append(out, "\r\n", 2);
            } else if (*t == '?') {
                const char *name = t + 1;
                const char *colon = strchr(name, ':');
                const char *semi = colon != NULL ? strchr(colon, ';') : NULL;
                if (colon == NULL || semi == NULL)
                    return M12W_E_PPD;
                const size_t name_len = (size_t)(colon - name);
                const char *text = colon + 1;
                const size_t text_len = (size_t)(semi - text);
                for (size_t i = 0; i < text_len; i++)
                    if (text[i] == '%' || control((unsigned char)text[i]))
                        return M12W_E_PPD;
                e = M12W_OK;
                if (name_len == strlen(choice) && strncasecmp(name, choice, name_len) == 0)
                    e = m12w_buf_append(out, text, text_len);
                t = semi;
            } else {
                return M12W_E_PPD; /* « %x » inconnu, ou « % » en fin de gabarit */
            }
        }
        if (e != M12W_OK)
            return e;
    }
    return M12W_OK;
}

static int name_char(char ch)
{
    return (ch >= 'A' && ch <= 'Z') || (ch >= '0' && ch <= '9') || ch == '_';
}

static int value_char(char ch)
{
    return name_char(ch) || (ch >= 'a' && ch <= 'z');
}

/* « @PJL SET NOM = VALEUR » sans son CR LF. */
static int setting_line_ok(const char *s, size_t n)
{
    static const char head[] = "@PJL SET ";
    const size_t hl = sizeof head - 1;
    if (n < hl || memcmp(s, head, hl) != 0)
        return 0;
    size_t k = hl;
    while (k < n && name_char(s[k]))
        k++;
    if (k == hl || n - k < 4 || memcmp(s + k, " = ", 3) != 0) /* 4 = " = " plus au moins un caractère de valeur */
        return 0;
    for (k += 3; k < n; k++)
        if (!value_char(s[k]))
            return 0;
    return 1;
}

m12w_err m12w_pjl_check_settings(const char *s, size_t n)
{
    if (n != 0 && s == NULL)
        return M12W_E_ARG;
    size_t pos = 0;
    while (pos < n) {
        size_t end = pos;
        while (end + 1 < n && !(s[end] == '\r' && s[end + 1] == '\n'))
            end++;
        if (end + 1 >= n) /* pas de CR LF final : la ligne se prolongerait dans la suite du préambule */
            return M12W_E_PPD;
        if (!setting_line_ok(s + pos, end - pos))
            return M12W_E_PPD;
        pos = end + 2;
    }
    return M12W_OK;
}

static m12w_err put_str(m12w_buf *b, const char *s)
{
    return m12w_buf_append(b, s, strlen(s));
}

m12w_err m12w_pjl_preamble(m12w_buf *b, const char *title, const char *settings, size_t settings_len)
{
    m12w_err e;
    if ((e = put_str(b, UEL "@PJL USTATUS JOB=ON\r\n@PJL USTATUS PAGE=ON\r\n@PJL USTATUS DEVICE=ON\r\n"
                         "@PJL INFO STATUS\r\n@PJL JOB NAME=")) != M12W_OK ||
        (e = put_str(b, title)) != M12W_OK || (e = put_str(b, "\r\n")) != M12W_OK ||
        (e = m12w_buf_append(b, settings, settings_len)) != M12W_OK)
        return e;
    return put_str(b, "@PJL ENTER LANGUAGE=ZJS\r\n");
}

m12w_err m12w_pjl_epilogue(m12w_buf *b)
{
    return put_str(b, UEL "@PJL EOJ\r\n" UEL);
}
