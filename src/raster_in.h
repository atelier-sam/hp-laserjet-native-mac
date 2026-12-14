/* Lecteur d'ENTRÉE raster CUPS, écrit ici et non délégué à libcups (cupsRasterOpenIO / ReadHeader2 / ReadPixels).
 *
 * POURQUOI : libcups alloue cupsBytesPerLine octets (jusqu'à 2 Gio, remis à zéro sur de la mémoire recyclée) dès qu'un
 * en-tête est lu, et dans un flux compressé (RaS2) il lit par blocs EN AVANCE : l'en-tête d'une page lui arrive avant que
 * nous ayons rien pu y contrôler. Aucun garde posé autour de son rappel de lecture ne tient (mesuré : des en-têtes de
 * page 2 à plusieurs Gio passaient), et macOS n'applique pas RLIMIT_AS. Lire nous-mêmes borne l'allocation avant qu'elle
 * ait lieu, rend les troncatures exactes à l'octet, et nous sort de l'API raster de libcups, que CUPS 3 change.
 * libcups reste, dans les TESTS seulement, l'écrivain de référence (tests/unit/rasgen.h) et l'oracle de relecture.
 *
 * Périmètre : signatures RaS3 (v3, brut), RaSt (v1, brut, en-tête de 420 octets) et RaS2 (v2, compressé), dans les deux
 * boutismes (le PWG raster est du RaS2 gros-boutiste). Le raster Apple (UNIR) et tout autre flux sont refusés. Seuls les
 * pixels en ordre « chunky » sont lus ; les autres ordres sont lisibles en en-tête, pas en lignes. */
#ifndef M12W_RASTER_IN_H
#define M12W_RASTER_IN_H

#include <stddef.h>
#include <stdint.h>

#include "errors.h"

/* Les champs de l'en-tête de page CUPS que le filtre lit (cups_page_header2_t), en entiers fixes. */
typedef struct {
    uint32_t width, height;           /* cupsWidth, cupsHeight */
    uint32_t bits_color, bits_pixel;  /* cupsBitsPerColor, cupsBitsPerPixel */
    uint32_t bytes_per_line;          /* cupsBytesPerLine */
    uint32_t color_order, color_space;/* cupsColorOrder (0 = chunky), cupsColorSpace (0 = gris) */
    uint32_t compression;             /* cupsCompression : 401 = 600x400, 1 = 600x600 (champ propre à HP, pas une compression) */
    uint32_t res_x, res_y;            /* HWResolution */
    uint32_t page_w, page_h;          /* PageSize, en points ENTIERS (la table DMPAPER compare sans tolérance) */
    uint32_t num_copies;              /* NumCopies */
    uint32_t media_position;          /* MediaPosition */
    uint32_t media_type;              /* cupsMediaType */
    uint32_t collate;                 /* Collate */
} m12w_hdr;

/* Plafond d'un champ cupsBytesPerLine : au-delà, l'en-tête est refusé (M12W_E_INPUT) sans qu'aucun octet soit alloué. Le
 * filtre n'accepte de toute façon que cupsBytesPerLine == cupsWidth <= 20000 ; 1 Mio borne la ligne du décodeur RLE. */
#define M12W_RASTER_LINE_MAX (1u << 20)

typedef struct m12w_raster m12w_raster;

/* Ouvre un flux raster. Lit la signature tout de suite : flux vide = ouverture réussie sans page (c'est main qui en fait une
 * erreur) ; 1 à 3 octets = M12W_E_TRUNC ; autre chose qu'une signature CUPS = M12W_E_INPUT.
 * `stop` (peut être NULL) : appelé avant chaque lecture bloquante ; s'il rend non nul, la lecture s'interrompt en
 * M12W_E_STOP. Sur un descripteur, la lecture attend par poll() de 1 s au plus, pour qu'un SIGTERM la libère. */
m12w_err m12w_raster_open_fd(int fd, int (*stop)(void), m12w_raster **out);
m12w_err m12w_raster_open_mem(const uint8_t *data, size_t len, m12w_raster **out);
/* Comme open_mem, mais chaque remplissage livre au plus `chunk` octets (0 = sans limite) : un tube qui livre par petits
 * morceaux. Réservé aux tests et au fuzz. */
m12w_err m12w_raster_open_mem_chunked(const uint8_t *data, size_t len, size_t chunk, m12w_raster **out);

/* Page suivante : *have = 1 et `h` rempli, ou *have = 0 à la fin PROPRE du flux (aucun octet restant). Les lignes que
 * l'appelant n'a pas lues de la page précédente sont sautées. Erreurs :
 *   M12W_E_TRUNC : en-tête ou lignes coupés, ou en-tête complet sans ligne (cupsBytesPerLine ou cupsHeight nul) ;
 *   M12W_E_INPUT : cupsBytesPerLine > M12W_RASTER_LINE_MAX, ordre des pixels non lisible, ligne RLE qui déborde ;
 *   M12W_E_STOP, M12W_E_IO, M12W_E_NOMEM.
 * Toute erreur de flux est définitive : tous les appels suivants rendent la même. */
m12w_err m12w_raster_next(m12w_raster *r, m12w_hdr *h, int *have);
/* Lit la ligne suivante de la page courante dans `row`. `len` doit valoir exactement cupsBytesPerLine (M12W_E_ARG sinon). */
m12w_err m12w_raster_row(m12w_raster *r, uint8_t *row, size_t len);
void m12w_raster_close(m12w_raster *r);

#endif
