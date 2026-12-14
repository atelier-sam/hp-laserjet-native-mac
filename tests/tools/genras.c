/* genras : écrit sur stdout un flux raster CUPS décrit en ligne de commande, pour les tests de bout en bout.
 * Option « -m ras3|ras2 » (avant les pages) : lignes brutes (défaut) ou compressées en RLE, deux signatures que le filtre doit lire.
 * Une page = un argument « LxH[:clé=val,…] ». Clés : fill, comp, resx, resy, pw, ph, copies, pos, mtype, collate, cs,
 * bpc, bpp, bpl, seed, pattern (bars|grad|noise|sparse|rampx|rampy|blocks|checker). Les motifs « noise » et suivants
 * sont des fonctions pures de (x, y, seed) : le même appel redonne le même raster, sur toute machine. Valeurs par défaut = une page A4 grise 8 bits en mode 600x400, comme cgpdftoraster. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "rasgen.h"

static uint8_t bars(unsigned x, unsigned y)
{
    return (uint8_t)(((x / 16u + y / 16u) & 1u) ? 0x00 : 0xFF);
}
static uint8_t grad(unsigned x, unsigned y)
{
    return (uint8_t)(x * 3u + y * 5u);
}

/* Mélangeur 32 bits (lowbias32) : un pixel ne dépend que de (x, y, graine), jamais de l'ordre de lecture. */
static uint32_t mix(uint32_t a, uint32_t b, uint32_t c)
{
    uint32_t h = a * 0x9E3779B1u ^ b * 0x85EBCA77u ^ c * 0xC2B2AE3Du;
    h ^= h >> 16;
    h *= 0x7feb352dU;
    h ^= h >> 15;
    h *= 0x846ca68bU;
    h ^= h >> 16;
    return h;
}
static uint8_t noise(const rasgen_page *p, unsigned x, unsigned y)
{
    return (uint8_t)(mix(x, y, p->seed) >> 24);
}
static uint8_t sparse(const rasgen_page *p, unsigned x, unsigned y)
{
    const uint32_t h = mix(x, y, p->seed);
    return (h & 0x1F) == 0 ? (uint8_t)(h >> 24) : 0xFF; /* ~3 % de pixels non blancs */
}
static uint8_t rampx(const rasgen_page *p, unsigned x, unsigned y)
{
    (void)y;
    return (uint8_t)((x + p->seed) & 0xFF); /* les 256 niveaux, en colonnes */
}
static uint8_t rampy(const rasgen_page *p, unsigned x, unsigned y)
{
    (void)x;
    return (uint8_t)((y + p->seed) & 0xFF);
}
static uint8_t blocks(const rasgen_page *p, unsigned x, unsigned y)
{
    const uint32_t h = mix(x / 16u, y / 16u, p->seed); /* aplats de 16 px, 60 % de blanc : ressemble à de la mise en page */
    return (h & 7) < 5 ? 0xFF : (uint8_t)(h >> 24);
}
static uint8_t checker(const rasgen_page *p, unsigned x, unsigned y)
{
    const unsigned s = p->seed % 7u + 1u;
    return (uint8_t)((((x / s) + (y / s)) & 1u) ? 0x00 : 0xFF);
}

static int parse_page(const char *spec, rasgen_page *p)
{
    unsigned w, h;
    int used = 0;
    if (sscanf(spec, "%ux%u%n", &w, &h, &used) != 2)
        return -1;
    *p = rasgen_default(w, h);
    const char *s = spec + used;
    if (*s == '\0')
        return 0;
    if (*s != ':')
        return -1;
    char *copy = strdup(s + 1);
    if (copy == NULL)
        return -1;
    int rc = 0;
    for (char *save = NULL, *kv = strtok_r(copy, ",", &save); kv != NULL && rc == 0; kv = strtok_r(NULL, ",", &save)) {
        char *eq = strchr(kv, '=');
        if (eq == NULL) {
            rc = -1;
            break;
        }
        *eq++ = '\0';
        const unsigned long v = strtoul(eq, NULL, 10);
        if (!strcmp(kv, "fill")) p->fill = (uint8_t)v;
        else if (!strcmp(kv, "comp")) p->compression = (unsigned)v;
        else if (!strcmp(kv, "resx")) p->res_x = (unsigned)v;
        else if (!strcmp(kv, "resy")) p->res_y = (unsigned)v;
        else if (!strcmp(kv, "pw")) p->page_w = (unsigned)v;
        else if (!strcmp(kv, "ph")) p->page_h = (unsigned)v;
        else if (!strcmp(kv, "copies")) p->copies = (unsigned)v;
        else if (!strcmp(kv, "pos")) p->media_position = (unsigned)v;
        else if (!strcmp(kv, "mtype")) p->media_type = (unsigned)v;
        else if (!strcmp(kv, "collate")) p->collate = (unsigned)v;
        else if (!strcmp(kv, "cs")) p->color_space = (int)v;
        else if (!strcmp(kv, "bpc")) p->bits_color = (unsigned)v;
        else if (!strcmp(kv, "bpp")) p->bits_pixel = (unsigned)v;
        else if (!strcmp(kv, "bpl")) p->bytes_per_line = (unsigned)v;
        else if (!strcmp(kv, "seed")) p->seed = (unsigned)v;
        else if (!strcmp(kv, "pattern")) {
            p->pixel = !strcmp(eq, "bars") ? bars : !strcmp(eq, "grad") ? grad : NULL;
            p->pixel2 = !strcmp(eq, "noise") ? noise : !strcmp(eq, "sparse") ? sparse : !strcmp(eq, "rampx") ? rampx :
                        !strcmp(eq, "rampy") ? rampy : !strcmp(eq, "blocks") ? blocks : !strcmp(eq, "checker") ? checker : NULL;
            if (p->pixel == NULL && p->pixel2 == NULL && strcmp(eq, "white") != 0)
                rc = -1;
        }
        else rc = -1;
    }
    free(copy);
    return rc;
}

int main(int argc, char **argv)
{
    cups_mode_t mode = CUPS_RASTER_WRITE;
    int first = 1;
    if (argc > 2 && !strcmp(argv[1], "-m")) {
        if (!strcmp(argv[2], "ras2"))
            mode = CUPS_RASTER_WRITE_COMPRESSED;
        else if (strcmp(argv[2], "ras3") != 0) {
            fprintf(stderr, "genras: mode inconnu « %s » (ras3 ou ras2)\n", argv[2]);
            return 2;
        }
        first = 3;
    }
    if (argc <= first) {
        fprintf(stderr, "usage: genras [-m ras3|ras2] LxH[:clé=val,…] …\n");
        return 2;
    }
    rasgen_page *pages = calloc((size_t)argc, sizeof *pages);
    if (pages == NULL)
        return 2;
    for (int i = first; i < argc; i++)
        if (parse_page(argv[i], &pages[i - first]) != 0) {
            fprintf(stderr, "genras: page invalide « %s »\n", argv[i]);
            return 2;
        }
    rasgen_buf out = {0};
    if (rasgen_make_mode(&out, pages, (unsigned)(argc - first), mode) != 0)
        return 2;
    size_t off = 0;
    while (off < out.len) {
        const ssize_t w = write(STDOUT_FILENO, out.data + off, out.len - off);
        if (w <= 0)
            return 2;
        off += (size_t)w;
    }
    rasgen_free(&out);
    free(pages);
    return 0;
}
