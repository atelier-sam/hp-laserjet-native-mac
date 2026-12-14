#include "ppdmin.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

/* Un nom d'option ou de choix : [A-Za-z0-9_.+-], 1 à 47 octets. Ces valeurs finissent dans le flux PJL (%s) : tout autre
 * caractère (guillemet, retour à la ligne, ESC, %…) est refusé ici, une fois pour toutes. */
static int token_ok(const char *s, size_t n)
{
    if (n == 0 || n >= M12W_PPD_NAME_MAX)
        return 0;
    for (size_t i = 0; i < n; i++) {
        const char c = s[i];
        const int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' ||
                       c == '.' || c == '+' || c == '-';
        if (!ok)
            return 0;
    }
    return 1;
}

/* Ligne suivante de `text` (LF, CRLF ou CR seul) dans `line` (cap octets, NUL compris) ; le surplus d'une ligne trop
 * longue est lu et jeté. 0 = plus de ligne. Les NUL du fichier sont rendus par une espace : une ligne = une chaîne C. */
static int next_line(const char *text, size_t len, size_t *pos, char *line, size_t cap)
{
    if (*pos >= len)
        return 0;
    size_t n = 0;
    while (*pos < len && text[*pos] != '\n' && text[*pos] != '\r') {
        if (n + 1 < cap)
            line[n++] = text[*pos] == '\0' ? ' ' : text[*pos];
        (*pos)++;
    }
    line[n] = '\0';
    if (*pos < len && text[*pos] == '\r')
        (*pos)++;
    if (*pos < len && text[*pos] == '\n')
        (*pos)++;
    return 1;
}

static const char *skip_blanks(const char *s)
{
    while (*s == ' ' || *s == '\t')
        s++;
    return s;
}

/* Longueur du mot qui commence en `s` : jusqu'à une espace, une tabulation, « / », « : » ou la fin de ligne. */
static size_t word_len(const char *s)
{
    size_t n = 0;
    while (s[n] != '\0' && s[n] != ' ' && s[n] != '\t' && s[n] != '/' && s[n] != ':')
        n++;
    return n;
}

static int starts_with(const char *line, const char *prefix)
{
    return strncmp(line, prefix, strlen(prefix)) == 0;
}

/* Passe 1 : `*cupsPJL <option>: "<gabarit>"` -> une entrée de ppd->pjl, dans l'ordre du fichier. */
static m12w_err read_cups_pjl(const char *line, m12w_ppd *ppd)
{
    const char *name = skip_blanks(line + strlen("*cupsPJL"));
    const size_t nlen = word_len(name);
    if (!token_ok(name, nlen))
        return M12W_E_PPD;
    for (unsigned i = 0; i < ppd->npjl; i++)
        if (strlen(ppd->pjl[i].name) == nlen && strncmp(ppd->pjl[i].name, name, nlen) == 0)
            return M12W_E_PPD; /* deux gabarits pour la même option */
    if (ppd->npjl >= M12W_PPD_MAX_PJL)
        return M12W_E_RANGE;
    const char *p = skip_blanks(name + nlen);
    if (*p != ':')
        return M12W_E_PPD;
    p = skip_blanks(p + 1);
    const char *last = strrchr(p, '"');
    if (*p != '"' || last == p)
        return M12W_E_PPD;
    const size_t tlen = (size_t)(last - p) - 1u;
    if (tlen >= M12W_PPD_TMPL_MAX)
        return M12W_E_RANGE;
    m12w_ppd_pjl *o = &ppd->pjl[ppd->npjl];
    memset(o, 0, sizeof *o);
    memcpy(o->name, name, nlen);
    memcpy(o->tmpl, p + 1, tlen);
    ppd->npjl++;
    return M12W_OK;
}

/* Passe 2, pour l'option `o` : `*Default<option>: <choix>` et `*<option> <choix>[/texte]: "..."`. */
static m12w_err read_option_line(const char *line, m12w_ppd_pjl *o)
{
    const size_t nlen = strlen(o->name);
    if (starts_with(line, "*Default") && strncmp(line + strlen("*Default"), o->name, nlen) == 0 &&
        line[strlen("*Default") + nlen] == ':') {
        const char *v = skip_blanks(line + strlen("*Default") + nlen + 1);
        const size_t vlen = word_len(v);
        if (!token_ok(v, vlen))
            return M12W_E_PPD;
        memcpy(o->deflt, v, vlen);
        o->deflt[vlen] = '\0';
        return M12W_OK;
    }
    if (line[0] == '*' && strncmp(line + 1, o->name, nlen) == 0 && (line[1 + nlen] == ' ' || line[1 + nlen] == '\t')) {
        const char *c = skip_blanks(line + 1 + nlen);
        const size_t clen = word_len(c);
        if (!token_ok(c, clen))
            return M12W_E_PPD;
        if (o->nchoices >= M12W_PPD_MAX_CHOICES)
            return M12W_E_RANGE;
        memcpy(o->choices[o->nchoices], c, clen);
        o->choices[o->nchoices][clen] = '\0';
        o->nchoices++;
    }
    return M12W_OK;
}

const char *m12w_ppd_find_choice(const m12w_ppd_pjl *opt, const char *value)
{
    if (opt == NULL || value == NULL)
        return NULL;
    for (unsigned i = 0; i < opt->nchoices; i++)
        if (strcasecmp(opt->choices[i], value) == 0)
            return opt->choices[i];
    return NULL;
}

m12w_err m12w_ppd_parse(const char *text, size_t len, m12w_ppd *ppd)
{
    if (ppd == NULL || (text == NULL && len != 0))
        return M12W_E_ARG;
    memset(ppd, 0, sizeof *ppd);
    if (len > M12W_PPD_MAX_BYTES)
        return M12W_E_RANGE;
    char line[M12W_PPD_LINE_MAX];
    size_t pos = 0;
    m12w_err e;
    while (next_line(text, len, &pos, line, sizeof line))
        if (starts_with(line, "*cupsPJL") && (line[8] == ' ' || line[8] == '\t') &&
            (e = read_cups_pjl(line, ppd)) != M12W_OK)
            return e;
    for (unsigned i = 0; i < ppd->npjl; i++) {
        m12w_ppd_pjl *o = &ppd->pjl[i];
        pos = 0;
        while (next_line(text, len, &pos, line, sizeof line))
            if ((e = read_option_line(line, o)) != M12W_OK)
                return e;
        /* Un défaut absent des choix, ou une option sans choix, ferait écrire au hasard : refus plutôt que deviner. */
        if (o->nchoices == 0 || o->deflt[0] == '\0' || m12w_ppd_find_choice(o, o->deflt) == NULL)
            return M12W_E_PPD;
    }
    return M12W_OK;
}

m12w_err m12w_ppd_load(const char *path, m12w_ppd *ppd)
{
    if (path == NULL || ppd == NULL)
        return M12W_E_ARG;
    FILE *f = fopen(path, "rb");
    if (f == NULL)
        return M12W_E_IO;
    char *text = malloc((size_t)M12W_PPD_MAX_BYTES + 1u);
    if (text == NULL) {
        fclose(f);
        return M12W_E_NOMEM;
    }
    const size_t n = fread(text, 1, (size_t)M12W_PPD_MAX_BYTES + 1u, f);
    const int bad = ferror(f);
    fclose(f);
    m12w_err e = bad ? M12W_E_IO : m12w_ppd_parse(text, n, ppd); /* n > MAX : parse répond M12W_E_RANGE */
    free(text);
    return e;
}
