/* Sérialisation ZjStream (docs/FORMAT-ZJS-M12W.md §3). Tout est écrit octet par octet en gros-boutiste : jamais une
 * struct recopiée telle quelle, sinon l'octet exact dépendrait de l'architecture (arm64 / x86_64 / Linux). Ces
 * fonctions construisent dans un m12w_buf ; elles n'écrivent rien sur stdout (c'est le rôle d'emit, P2). */
#ifndef M12W_ZJS_H
#define M12W_ZJS_H

#include <stddef.h>
#include <stdint.h>

#include "buf.h"
#include "errors.h"

/* Types de chunk */
enum {
    ZJS_START_DOC = 0,
    ZJS_END_DOC = 1,
    ZJS_START_PAGE = 2,
    ZJS_END_PAGE = 3,
    ZJS_JBIG_BIH = 4,
    ZJS_JBIG_BID = 5,
    ZJS_END_JBIG = 6,
    ZJS_PAUSE = 11
};

/* Types d'item (ceux que la M12w utilise) */
enum {
    ZJS_DMCOLLATE = 1,
    ZJS_DMPAPER = 3,
    ZJS_DMCOPIES = 4,
    ZJS_DMDEFAULTSOURCE = 5,
    ZJS_DMMEDIATYPE = 6,
    ZJS_NBIE = 7,
    ZJS_RESOLUTION_X = 8,
    ZJS_RESOLUTION_Y = 9,
    ZJS_RASTER_X = 12,
    ZJS_RASTER_Y = 13,
    ZJS_VIDEO_BPP = 16,
    ZJS_VIDEO_X = 17,
    ZJS_VIDEO_Y = 18,
    ZJS_ECONOMODE = 23
};

#define ZJS_BID_MAX 65536u /* octets de données par chunk BID, au plus */

typedef struct {
    uint16_t type;
    uint32_t value;
} zjs_item;

/* « JZJZ », après le PJL `ENTER LANGUAGE=ZJS`. */
m12w_err zjs_put_signature(m12w_buf *b);
/* Chunk fait uniquement d'items (nitems peut être 0 : END_PAGE, END_DOC…). */
m12w_err zjs_put_chunk(m12w_buf *b, uint32_t type, const zjs_item *items, size_t nitems);
/* Chunk à charge utile brute (BIH) : 0 item, charge de `len` octets, len multiple de 4. */
m12w_err zjs_put_payload_chunk(m12w_buf *b, uint32_t type, const uint8_t *data, size_t len);
/* Découpe `data` en chunks BID de ZJS_BID_MAX octets au plus ; le dernier est complété par des 0 à un multiple de 4. */
m12w_err zjs_put_bid(m12w_buf *b, const uint8_t *data, size_t len);

#endif
