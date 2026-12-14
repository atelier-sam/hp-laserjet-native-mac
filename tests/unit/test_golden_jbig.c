/* Banc de P1 : rejoue le JEU D'OR sur la chaîne trame -> bitmap -> JBIG -> chunks et exige l'octet près.
 *
 * Pour chaque cas monopage de tests/golden/entrees/<famille>/ : lit le raster gelé, trame chaque ligne, encode, puis
 * compare BIH + BID + END_JBIG à ceux de captures/hp-<famille>/<cas>.zjs (la sortie du filtre HP d'origine).
 * Ne couvre PAS l'enveloppe (PJL, START_PAGE : P2) ; c'est la partie qui dépend de chaque bit de l'image.
 *
 * Un cas est SAUTÉ, avec sa raison comptée et affichée, s'il sort du périmètre de P1 : plusieurs pages, mode que le
 * filtre refuse (cupsCompression hors {1, 401}), entrée non gris 8 bits. Aucun saut silencieux ; zéro cas comparé = échec.
 *
 * Usage : test_golden_jbig [racine du dépôt]   (défaut : « . », donc à lancer depuis la racine, comme `make test`) */
#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "buf.h"
#include "halftone.h"
#include "jbigw.h"
#include "page.h"
#include "test.h"
#include "zjs.h"

#define ENTETE_RASTER 1800u /* « 3SaR » + cups_page_header2_t (1796 octets) */
#define MAX_RASTER ((size_t)512 << 20)

static uint32_t le32(const uint8_t *p)
{
    return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static uint32_t be32(const uint8_t *p)
{
    return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | (uint32_t)p[3];
}

/* Lit toute la sortie d'une commande (ou un fichier si `fichier`) dans un tampon plafonné. */
static uint8_t *lire(FILE *f, size_t *len)
{
    m12w_buf b;
    m12w_buf_init(&b, MAX_RASTER);
    uint8_t blk[65536];
    size_t r;
    while ((r = fread(blk, 1, sizeof blk, f)) > 0)
        if (m12w_buf_append(&b, blk, r) != M12W_OK) {
            m12w_buf_free(&b);
            return NULL;
        }
    *len = b.len;
    if (b.data == NULL) { /* fichier vide : renvoyer un pointeur valide pour distinguer de l'échec */
        b.data = malloc(1);
    }
    return b.data;
}

static uint8_t *lire_fichier(const char *chemin, size_t *len)
{
    FILE *f = fopen(chemin, "rb");
    if (f == NULL)
        return NULL;
    uint8_t *d = lire(f, len);
    fclose(f);
    return d;
}

/* Un nom de fichier n'entre dans une ligne de commande que s'il ne contient que des caractères sûrs. */
static int nom_sur(const char *s)
{
    if (*s == '\0')
        return 0;
    for (; *s; s++) {
        const char c = *s;
        const int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' ||
                       c == '-' || c == '_' || c == '+' || c == '=' || c == '/';
        if (!ok)
            return 0;
    }
    return 1;
}

static uint8_t *lire_gz(const char *chemin, size_t *len)
{
    if (!nom_sur(chemin))
        return NULL;
    char cmd[2048];
    if (snprintf(cmd, sizeof cmd, "gzip -dc '%s'", chemin) >= (int)sizeof cmd)
        return NULL;
    FILE *p = popen(cmd, "r");
    if (p == NULL)
        return NULL;
    uint8_t *d = lire(p, len);
    if (pclose(p) != 0) {
        free(d);
        return NULL;
    }
    return d;
}

/* Cherche dans le flux HP le premier train BIH..END_JBIG. 0 = trouvé, 1 = absent/illisible, 2 = plusieurs pages. */
static int tranche_jbig(const uint8_t *z, size_t n, size_t *deb, size_t *fin)
{
    size_t o = 0;
    while (o + 4 <= n && memcmp(z + o, "JZJZ", 4) != 0)
        o++;
    if (o + 4 > n)
        return 1;
    o += 4;
    int pages = 0;
    *deb = *fin = 0;
    while (o + 16 <= n && z[o] != 0x1B) {
        const uint32_t taille = be32(z + o), type = be32(z + o + 4);
        if (taille < 16 || o + taille > n || z[o + 14] != 'Z' || z[o + 15] != 'Z')
            return 1;
        if (type == ZJS_JBIG_BIH) {
            if (++pages > 1)
                return 2;
            *deb = o;
        } else if (type == ZJS_END_JBIG && pages == 1 && *fin == 0) {
            *fin = o + taille;
        }
        o += taille;
    }
    return pages == 1 && *fin > *deb ? 0 : 1;
}

enum { SAUT_PAGES, SAUT_MODE, SAUT_ENTREE, SAUT_GEOM, SAUT_ATTENDU, NB_SAUTS };
static const char *const RAISON[NB_SAUTS] = {"plusieurs pages", "mode refuse (cupsCompression)", "entree non gris 8 bits",
                                             "geometrie refusee (largeur < 13 ou hors plafonds)", "sortie HP multipage ou illisible"};
/* Cas du jeu d'or que la geometrie refuse : sondes/dim-1x1 (HP y ecrit des parasites, voir page.h). Un autre cas saute pour
   cette raison serait un plafond mal regle, pas un refus voulu : le compte est donc verifie exactement. */
enum { REFUS_GEOM_ATTENDUS = 1 };

/* 0 = identique, 1 = écart, 2 = erreur d'infrastructure, 10+raison = sauté. */
static int cas(const char *racine, const char *fam, const char *nom)
{
    char chemin_ras[1024], chemin_zjs[1024];
    snprintf(chemin_ras, sizeof chemin_ras, "%s/tests/golden/entrees/%s/%s.ras.gz", racine, fam, nom);
    snprintf(chemin_zjs, sizeof chemin_zjs, "%s/captures/hp-%s/%s.zjs", racine, fam, nom);

    size_t lras = 0, lzjs = 0;
    uint8_t *ras = lire_gz(chemin_ras, &lras);
    uint8_t *zjs = lire_fichier(chemin_zjs, &lzjs);
    int rc = 2;
    m12w_buf mien;
    m12w_buf_init(&mien, MAX_RASTER);
    uint8_t *bitmap = NULL;
    m12w_jbig_out jo;
    memset(&jo, 0, sizeof jo);
    if (ras == NULL || zjs == NULL || lras < ENTETE_RASTER || memcmp(ras, "3SaR", 4) != 0)
        goto fin;

    /* offsets dans cups_page_header2_t (+4 pour l'octet de synchronisation) */
    const uint32_t w = le32(ras + 4 + 372), h = le32(ras + 4 + 376);
    const uint32_t bits_couleur = le32(ras + 4 + 384), bits_pixel = le32(ras + 4 + 388);
    const uint32_t octets_ligne = le32(ras + 4 + 392), ordre = le32(ras + 4 + 396), comp = le32(ras + 4 + 404);
    if (bits_couleur != 8 || bits_pixel != 8 || ordre != 0 || octets_ligne != w) { rc = 10 + SAUT_ENTREE; goto fin; }
    m12w_seuils tuile = m12w_halftone_table(comp);
    if (tuile == NULL) { rc = 10 + SAUT_MODE; goto fin; }
    m12w_geom g;
    if (m12w_geom_make(w, h, &g) != M12W_OK) { rc = 10 + SAUT_GEOM; goto fin; }
    if ((size_t)w * h + ENTETE_RASTER != lras) { rc = 10 + SAUT_PAGES; goto fin; }
    size_t deb, fin_att;
    const int t = tranche_jbig(zjs, lzjs, &deb, &fin_att);
    if (t != 0) { rc = 10 + SAUT_ATTENDU; goto fin; }

    bitmap = calloc(g.bitmap_bytes, 1);
    if (bitmap == NULL)
        goto fin;
    for (uint32_t y = 0; y < h; y++)
        if (m12w_halftone_row(tuile, y, ras + ENTETE_RASTER + (size_t)y * w, w, bitmap + (size_t)y * g.row_bytes,
                              g.row_bytes) != M12W_OK)
            goto fin;
    if (m12w_jbig_encode(bitmap, g.xd, g.yd, &jo) != M12W_OK)
        goto fin;
    if (zjs_put_payload_chunk(&mien, ZJS_JBIG_BIH, jo.bih, M12W_JBIG_BIH_LEN) != M12W_OK ||
        zjs_put_bid(&mien, jo.bid, jo.bid_len) != M12W_OK || zjs_put_chunk(&mien, ZJS_END_JBIG, NULL, 0) != M12W_OK)
        goto fin;
    rc = (mien.len == fin_att - deb && memcmp(mien.data, zjs + deb, mien.len) == 0) ? 0 : 1;
    if (rc == 1) {
        size_t i = 0;
        const size_t m = mien.len < fin_att - deb ? mien.len : fin_att - deb;
        while (i < m && mien.data[i] == zjs[deb + i])
            i++;
        fprintf(stderr, "  %s/%s : nos %zu octets vs HP %zu ; 1er ecart a l'octet %zu\n", fam, nom, mien.len,
                fin_att - deb, i);
    }
fin:
    m12w_jbig_free(&jo);
    free(bitmap);
    m12w_buf_free(&mien);
    free(ras);
    free(zjs);
    return rc;
}

int main(int argc, char **argv)
{
    const char *racine = argc > 1 ? argv[1] : ".";
    char dir[1024];
    snprintf(dir, sizeof dir, "%s/tests/golden/entrees", racine);
    DIR *d = opendir(dir);
    if (d == NULL) {
        fprintf(stderr, "test_golden_jbig: %s introuvable (lancer depuis la racine du depot)\n", dir);
        return 1;
    }
    int compares = 0, sauts[NB_SAUTS] = {0};
    struct dirent *fe;
    while ((fe = readdir(d)) != NULL) {
        if (fe->d_name[0] == '.' || strcmp(fe->d_name, "duplex") == 0 || !nom_sur(fe->d_name))
            continue;
        char sous[1024];
        /* Retour contrôlé : un chemin trop long fait ÉCHOUER le test (un jeu d'or sauté en silence serait un test vert qui
           ne compare rien) ; gcc -Werror=format-truncation l'exige aussi, d_name pouvant faire 255 octets. */
        if (snprintf(sous, sizeof sous, "%s/%s", dir, fe->d_name) >= (int)sizeof sous) {
            fprintf(stderr, "test_golden_jbig: chemin trop long : %s/%s\n", dir, fe->d_name);
            return 1;
        }
        DIR *sd = opendir(sous);
        if (sd == NULL)
            continue;
        int fam_ok = 0, fam_ecart = 0;
        struct dirent *ce;
        while ((ce = readdir(sd)) != NULL) {
            const size_t l = strlen(ce->d_name);
            /* '.' initial écarté comme pour les familles : les fichiers « ._x » (AppleDouble) qu'un tar de Mac sème
               ne sont pas des cas du jeu d'or. */
            if (l <= 4 || ce->d_name[0] == '.' || strcmp(ce->d_name + l - 4, ".cmd") != 0 || !nom_sur(ce->d_name))
                continue;
            char nom[256];
            snprintf(nom, sizeof nom, "%.*s", (int)(l - 4), ce->d_name);
            const int r = cas(racine, fe->d_name, nom);
            t_run++;
            if (r == 0) { compares++; fam_ok++; }
            else if (r >= 10) { sauts[r - 10]++; t_run--; }
            else { t_fail++; fam_ecart++; if (r == 2) fprintf(stderr, "  %s/%s : infrastructure (lecture, memoire)\n", fe->d_name, nom); }
        }
        closedir(sd);
        printf("  %-12s %3d identiques, %d ecart(s)\n", fe->d_name, fam_ok, fam_ecart);
    }
    closedir(d);
    for (int i = 0; i < NB_SAUTS; i++)
        if (sauts[i])
            printf("  saute (%s) : %d\n", RAISON[i], sauts[i]);
    CHECK(compares > 0); /* un banc qui ne compare rien ne prouve rien */
    CHECK_EQ(sauts[SAUT_GEOM], REFUS_GEOM_ATTENDUS);
    T_DONE();
}
