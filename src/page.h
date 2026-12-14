/* Géométrie d'une page : la SEULE place où VIDEO_X/Y, RASTER_X/Y et XD/YD se calculent. halftone et jbigw consomment
 * cette struct sans rien recalculer (docs/FORMAT-ZJS-M12W.md §4). P2 y ajoute DMPAPER et les champs de l'en-tête CUPS. */
#ifndef M12W_PAGE_H
#define M12W_PAGE_H

#include <stddef.h>
#include <stdint.h>

#include "errors.h"
#include "halftone.h"
#include "raster_in.h"

#define M12W_MIN_WIDTH 13u                      /* pixels (cupsWidth) : voir m12w_geom_make */
#define M12W_MAX_WIDTH 20000u                   /* pixels (cupsWidth) */
#define M12W_MAX_HEIGHT 30000u                  /* pixels (cupsHeight) */
#define M12W_MAX_BITMAP ((size_t)256u << 20)    /* octets du bitmap 1 bit d'une page : 256 Mio */
#define M12W_JBIG_BAND 128u                     /* lignes par bande JBIG (L0 du BIH) : XD est un multiple de 128 */
#define M12W_PAD_Y 12u                          /* VIDEO_Y est arrondi au multiple de 12 (hauteur de la tuile) */

typedef struct {
    uint32_t width, height;      /* cupsWidth, cupsHeight : pixels gris d'entrée */
    uint32_t video_x, video_y;   /* VIDEO_X, VIDEO_Y */
    uint32_t raster_x, raster_y; /* RASTER_X (= 2 x VIDEO_X : 2 bits par pixel), RASTER_Y */
    uint32_t xd, yd;             /* dimensions du bitmap JBIG, en bits x lignes */
    uint32_t row_bytes;          /* xd / 8 */
    size_t bitmap_bytes;         /* row_bytes x yd */
} m12w_geom;

/* M12W_E_RANGE si la largeur est < M12W_MIN_WIDTH, si la hauteur est nulle, si une dimension dépasse un plafond, ou si le
 * bitmap dépasse M12W_MAX_BITMAP.
 * POURQUOI un plancher de largeur : à 1 px de large, sur un pixel BLANC, le filtre HP écrit des points noirs parasites dans
 * la colonne de gauche des lignes 1 à 11 de la bande (jeu d'or : sondes/dim-1x1) ; des essais non gelés à 1, 2, 3 et 12 px
 * en montrent aussi, indépendamment de la valeur du pixel. À 13 px (sondes/dim-13x7) et au-delà, le flux est celui du
 * modèle, à l'octet. Ce n'est pas une règle de tramage à imiter mais un défaut de HP sur des pages d'un demi-millimètre :
 * on refuse (docs/FORMAT-ZJS-M12W.md : entrée non mesurée = refus) au lieu de reproduire des parasites. La plus petite page réelle (A6)
 * fait plus de 2 400 px de large à 600 dpi. */
m12w_err m12w_geom_make(uint32_t cups_width, uint32_t cups_height, m12w_geom *g);

/* Code DMPAPER du format (docs/FORMAT-ZJS-M12W.md §5) : ÉGALITÉ EXACTE entre le PageSize entier de l'en-tête (points) et
 * la table, formats tournés compris ; 0 pour tout autre format (HP écrit 0 et l'imprimante décide). */
uint32_t m12w_dmpaper(uint32_t page_w, uint32_t page_h);

/* Tout ce que START_PAGE et le tramage tirent de l'en-tête d'une page. */
typedef struct {
    m12w_geom geom;
    m12w_seuils tuile;   /* table de tramage du mode */
    uint32_t dmpaper;    /* DMPAPER */
    uint32_t copies;     /* DMCOPIES = NumCopies de l'en-tête (l'argument `copies` d'argv est ignoré, comme chez HP) */
    uint32_t source;     /* DMDEFAULTSOURCE = MediaPosition, 0 devenant 7 */
    uint32_t mediatype;  /* DMMEDIATYPE = cupsMediaType */
    uint32_t collate;    /* DMCOLLATE (utilisé par START_DOC, pour la 1re page) */
    uint32_t res_x;      /* RESOLUTION_X = HWResolution[0] */
    uint32_t res_y;      /* RESOLUTION_Y : 400 en mode 401, HWResolution[1] en mode 1 */
} m12w_page;

/* Valide l'en-tête et le traduit. Le périmètre accepté est celui qu'on a mesuré (§1) : gris 8 bits chunky, une ligne de
 * cupsWidth octets, cupsCompression 401 ou 1. Tout le reste : M12W_E_INPUT (ou M12W_E_RANGE pour les dimensions) et
 * `*why` pointe sur la raison, une chaîne statique pour le « ERROR: » de cupsd. */
m12w_err m12w_page_from_hdr(const m12w_hdr *h, m12w_page *p, const char **why);

#endif
