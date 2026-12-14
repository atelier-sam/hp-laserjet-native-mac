/* Aide du différentiel pour `raster` : le lecteur d'entrée du vrai C (src/raster_in.c), joué sur un flux ET un SCRIPT d'appels.
 *
 * Entrée :
 *   champ  flux          les octets du flux raster (NUL compris)
 *   u32    source        0 tampon mémoire d'un seul bloc (m12w_raster_open_mem)
 *                        1 tampon mémoire par morceaux de `param` octets (m12w_raster_open_mem_chunked ; 0 = sans limite)
 *                        2 descripteur d'un fichier régulier (m12w_raster_open_fd) ; `param` = le rang du remplissage où la
 *                          fonction `stop` rend non nul (0 = jamais). Le fichier est lu par blocs de min(65 536, reste) octets,
 *                          donc le Nième appel de `stop` est le Nième remplissage, celui de la fin de flux compris
 *                        3 descripteur d'un DOSSIER : read() y échoue (EISDIR), c'est le M12W_E_IO du lecteur
 *   u32    param
 *   u32    nops, puis nops x (u32 genre, u32 argument) :
 *            0 NEXT : m12w_raster_next
 *            1 ROW  : m12w_raster_row ; l'argument est la LONGUEUR demandée : 0xFFFFFFFF = cupsBytesPerLine de la dernière page
 *                     annoncée (1 s'il n'y en a pas eu), 0xFFFFFFFE = cette valeur + 1, 0xFFFFFFFD = cette valeur - 1 (1 s'il
 *                     n'y en a pas), toute autre valeur (au plus 2 Mio) = elle-même. « La dernière page annoncée » : le
 *                     dernier NEXT qui a rendu have = 1 ; un NEXT qui échoue ou rend la fin propre ne la change pas.
 * Sortie : u32 code de l'ouverture ; si OK, par appel : NEXT -> u32 code, u32 have, et SI have les 16 champs de m12w_hdr en u32
 *   (dans l'ordre de la structure) ; ROW -> u32 code, et SI OK un champ de `len` octets (la ligne). Enfin u32 « nombre d'appels
 *   de stop » (0 pour les sources mémoire) : il prouve que le Rust fait exactement les mêmes remplissages que le C.
 *
 * Les cas 0..NHAND-1 sont écrits à la main. D'abord les BASES (flux + script), chacune jouée sous huit façons de recevoir les
 * octets (d'un bloc, un par un, trois par trois, sept par sept, 395 par 395, par descripteur, arrêt au 1er remplissage, arrêt
 * au 2e) : les flux valides de rasgen.h dans les trois formes (brut, RLE, PWG), les décalages de champs, les deux boutismes, la
 * v1 de 420 octets, les signatures étrangères, les entêtes à champs absurdes (cupsBytesPerLine 0x7FFFFFFF et 1 Mio + 1, hauteur
 * 2^32 - 1, bits par pixel qui débordent), le RLE malformé, les ordres de pixels illisibles, les erreurs d'appel et leur
 * ordre. Puis les BALAYAGES de coupures à tous les octets (brut et RLE). Ensuite : un tirage à graine fixe dans le cadre de
 * tests/fuzz/fuzz.h (les graines de rasgen.h comme tests/fuzz/fuzz_raster.c, mutées de la même façon). */
#include <fcntl.h>
#include <stddef.h>
#include <unistd.h>

#define FZ_RASTER_GEN /* tweak_field, reshape_pages, coupures et CHUNKS : tests/fuzz/fuzz.h (D15), une seule copie */
#include "diff.h"
#include "raster_in.h"
#include "rasgen.h"

#define SYNC_V3 0x52615333u
#define SYNC_V1 0x52615374u
#define SYNC_V2 0x52615332u
#define HDR_V2 1796u
#define HDR_V1 420u

_Static_assert(sizeof(cups_page_header2_t) == HDR_V2, "la structure d'en-tête CUPS fait 1796 octets");

enum { OP_NEXT = 0, OP_ROW = 1 };
enum { SRC_MEM = 0, SRC_CHUNK = 1, SRC_FILE = 2, SRC_DIR = 3 };
#define ROW_BPL 0xFFFFFFFFu
#define ROW_BPL_PLUS 0xFFFFFFFEu
#define ROW_BPL_MINUS 0xFFFFFFFDu
#define ROW_LIT_MAX (1u << 21)
#define NOPS_MAX (1u << 20)

/* ---- l'oracle ---- */

static unsigned g_calls, g_stop_at;

static int stop_cb(void)
{
    g_calls++;
    return g_stop_at != 0 && g_calls >= g_stop_at;
}

static void put_hdr(dbuf *out, const m12w_hdr *h)
{
    dbuf_u32(out, h->width);
    dbuf_u32(out, h->height);
    dbuf_u32(out, h->bits_color);
    dbuf_u32(out, h->bits_pixel);
    dbuf_u32(out, h->bytes_per_line);
    dbuf_u32(out, h->color_order);
    dbuf_u32(out, h->color_space);
    dbuf_u32(out, h->compression);
    dbuf_u32(out, h->res_x);
    dbuf_u32(out, h->res_y);
    dbuf_u32(out, h->page_w);
    dbuf_u32(out, h->page_h);
    dbuf_u32(out, h->num_copies);
    dbuf_u32(out, h->media_position);
    dbuf_u32(out, h->media_type);
    dbuf_u32(out, h->collate);
}

static void oracle(const uint8_t *p, size_t n, dbuf *out)
{
    dcur c = {p, n, 0};
    size_t sl;
    const uint8_t *stream = dcur_champ(&c, &sl);
    const uint32_t mode = dcur_u32(&c), param = dcur_u32(&c), nops = dcur_u32(&c);
    if (nops > NOPS_MAX)
        diff_die("trop d'appels dans un script");
    uint32_t *ops = malloc(((size_t)nops * 2u + 1u) * sizeof *ops);
    if (ops == NULL)
        diff_die("mémoire insuffisante");
    for (uint32_t i = 0; i < nops; i++) {
        ops[2u * i] = dcur_u32(&c);
        ops[2u * i + 1u] = dcur_u32(&c);
    }
    dcur_fin(&c);

    g_calls = 0;
    g_stop_at = 0;
    m12w_raster *r = NULL;
    FILE *tf = NULL;
    int dirfd = -1;
    m12w_err e;
    switch (mode) {
    case SRC_MEM:
        e = m12w_raster_open_mem(stream, sl, &r);
        break;
    case SRC_CHUNK:
        e = m12w_raster_open_mem_chunked(stream, sl, param, &r);
        break;
    case SRC_FILE: {
        tf = tmpfile();
        if (tf == NULL || (sl != 0 && fwrite(stream, 1, sl, tf) != sl) || fflush(tf) != 0 || lseek(fileno(tf), 0, SEEK_SET) != 0)
            diff_die("fichier temporaire impossible");
        g_stop_at = param;
        e = m12w_raster_open_fd(fileno(tf), stop_cb, &r);
        break;
    }
    case SRC_DIR:
        dirfd = open(".", O_RDONLY);
        if (dirfd < 0)
            diff_die("dossier courant illisible");
        e = m12w_raster_open_fd(dirfd, stop_cb, &r);
        break;
    default:
        diff_die("source de raster inconnue");
        e = M12W_E_ARG;
    }
    dbuf_u32(out, (uint32_t)e);
    if (e == M12W_OK) {
        uint32_t cur_bpl = 0;
        uint8_t *row = NULL;
        size_t rowcap = 0;
        for (uint32_t i = 0; i < nops; i++) {
            const uint32_t kind = ops[2u * i], arg = ops[2u * i + 1u];
            if (kind == OP_NEXT) {
                m12w_hdr h;
                memset(&h, 0xA5, sizeof h);
                int have = 7; /* le lecteur DOIT l'écrire, même sur une erreur */
                const m12w_err ne = m12w_raster_next(r, &h, &have);
                dbuf_u32(out, (uint32_t)ne);
                dbuf_u32(out, (uint32_t)have);
                if (have == 1) {
                    put_hdr(out, &h);
                    cur_bpl = h.bytes_per_line;
                }
            } else if (kind == OP_ROW) {
                uint32_t len;
                if (arg == ROW_BPL)
                    len = cur_bpl != 0 ? cur_bpl : 1u;
                else if (arg == ROW_BPL_PLUS)
                    len = cur_bpl + 1u;
                else if (arg == ROW_BPL_MINUS)
                    len = cur_bpl != 0 ? cur_bpl - 1u : 1u;
                else
                    len = arg;
                if (len > ROW_LIT_MAX && len != cur_bpl + 1u)
                    diff_die("longueur de ligne démesurée dans un script");
                const size_t need = (len > cur_bpl ? len : cur_bpl) + 16u;
                if (need > rowcap) {
                    free(row);
                    row = malloc(need);
                    if (row == NULL)
                        diff_die("mémoire insuffisante");
                    rowcap = need;
                }
                memset(row, 0xA5, len);
                const m12w_err re = m12w_raster_row(r, row, len);
                dbuf_u32(out, (uint32_t)re);
                if (re == M12W_OK)
                    dbuf_champ(out, row, len);
            } else {
                diff_die("genre d'appel inconnu");
            }
        }
        free(row);
        m12w_raster_close(r);
    }
    dbuf_u32(out, g_calls);
    if (tf != NULL)
        fclose(tf);
    if (dirfd >= 0)
        close(dirfd);
    free(ops);
}

/* ---- construction des scripts et des cas ---- */

typedef struct {
    dbuf b;
    uint32_t n;
} script;

static void op(script *s, uint32_t kind, uint32_t arg)
{
    dbuf_u32(&s->b, kind);
    dbuf_u32(&s->b, arg);
    s->n++;
}

static void op_next(script *s)
{
    op(s, OP_NEXT, 0);
}

static void op_row(script *s, uint32_t spec)
{
    op(s, OP_ROW, spec);
}

static void op_rows(script *s, unsigned k)
{
    for (unsigned i = 0; i < k; i++)
        op(s, OP_ROW, ROW_BPL);
}

/* `pages` fois : NEXT puis `rows` lignes ; puis un dernier NEXT (la fin propre, ou ce qui reste). */
static void sc_pages(script *s, unsigned pages, unsigned rows)
{
    for (unsigned i = 0; i < pages; i++) {
        op_next(s);
        op_rows(s, rows);
    }
    op_next(s);
}

static void emit_case(dbuf *in, const uint8_t *stream, size_t len, uint32_t source, uint32_t param, const script *s)
{
    dbuf_champ(in, stream, len);
    dbuf_u32(in, source);
    dbuf_u32(in, param);
    dbuf_u32(in, s->n);
    dbuf_put(in, s->b.p, s->b.len);
}

/* ---- construction de flux ---- */

static void swap4(uint8_t *p)
{
    uint8_t t = p[0];
    p[0] = p[3];
    p[3] = t;
    t = p[1];
    p[1] = p[2];
    p[2] = t;
}

static void put_u32n(uint8_t *p, uint32_t v)
{
    memcpy(p, &v, sizeof v); /* ordre natif, comme libcups */
}

static cups_page_header2_t hdr_make(unsigned w, unsigned ht, unsigned bpl)
{
    cups_page_header2_t h;
    memset(&h, 0, sizeof h);
    h.cupsWidth = w;
    h.cupsHeight = ht;
    h.cupsBitsPerColor = 8;
    h.cupsBitsPerPixel = 8;
    h.cupsBytesPerLine = bpl;
    h.cupsColorSpace = CUPS_CSPACE_W;
    h.cupsColorOrder = CUPS_ORDER_CHUNKED;
    h.HWResolution[0] = 600;
    h.HWResolution[1] = 600;
    h.PageSize[0] = 595;
    h.PageSize[1] = 842;
    h.NumCopies = 1;
    return h;
}

/* [signature] puis l'en-tête de `hdr_len` octets ; `swapped` retourne tous les mots de 32 bits. */
static void st_head(dbuf *st, int with_sync, uint32_t sync, const cups_page_header2_t *h, size_t hdr_len, int swapped)
{
    uint8_t buf[4 + HDR_V2];
    memset(buf, 0, sizeof buf);
    put_u32n(buf, sync);
    memcpy(buf + 4, h, hdr_len);
    if (swapped) {
        swap4(buf);
        for (size_t w = 0; w < hdr_len; w += 4)
            swap4(buf + 4 + w);
    }
    if (with_sync)
        dbuf_put(st, buf, 4 + hdr_len);
    else
        dbuf_put(st, buf + 4, hdr_len);
}

/* `rows` lignes brutes de `bpl` octets : un dégradé distinct par ligne et par `salt`. */
static void st_rows(dbuf *st, unsigned rows, unsigned bpl, unsigned salt)
{
    for (unsigned y = 0; y < rows; y++)
        for (unsigned x = 0; x < bpl; x++) {
            const uint8_t b = (uint8_t)(x * 7u + y * 13u + salt);
            dbuf_put(st, &b, 1);
        }
}

static void st_bytes(dbuf *st, const void *p, size_t n)
{
    dbuf_put(st, p, n);
}

/* Une page de 8 colonnes en RLE (RaS2 natif) : l'en-tête puis `n` octets de données. */
static void rle_stream(dbuf *st, unsigned rows, const uint8_t *data, size_t n)
{
    const cups_page_header2_t h = hdr_make(8, rows, 8);
    st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
    st_bytes(st, data, n);
}

static void rg_page(rasgen_page *pg, unsigned w, unsigned ht, unsigned comp, uint8_t (*px)(unsigned, unsigned))
{
    *pg = rasgen_default(w, ht);
    pg->compression = comp;
    pg->pixel = px;
    pg->res_y = comp == 401 ? 400 : 600;
}

static uint8_t px_grad(unsigned x, unsigned y)
{
    return (uint8_t)(x * 7u + y * 13u);
}

static uint8_t px_bars(unsigned x, unsigned y)
{
    return (uint8_t)(((x / 8u + y / 8u) & 1u) ? 0x00 : 0xFF);
}

static uint8_t px_noise(unsigned x, unsigned y)
{
    uint32_t h = (x * 0x9E3779B1u) ^ (y * 0x85EBCA77u) ^ 0xC2B2AE3Du;
    h ^= h >> 15;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12;
    return (uint8_t)(h >> 8);
}

/* La forme des deux pages du test « roundtrip » de tests/unit/test_raster_in.c (gris 8 bits : une ligne = une largeur en octets).
 * Écrite UNE fois ici : les marques des coupures de frontière (hand(), plus bas) en sont CALCULÉES, jamais recopiées en littéral
 * (un littéral faux a laissé 60 octets de tas non écrit dans l'entrée de neuf cas : voir coupe()). */
#define TWO_W1 40u
#define TWO_H1 5u
#define TWO_W2 20u
#define TWO_H2 3u

/* Les deux pages du test « roundtrip » de tests/unit/test_raster_in.c, écrites par libcups dans le mode demandé. */
static void rasgen_two(dbuf *st, cups_mode_t mode, size_t *first_len)
{
    rasgen_page pg[2];
    rg_page(&pg[0], TWO_W1, TWO_H1, 401, px_grad);
    pg[0].page_w = 612;
    pg[0].page_h = 792;
    pg[0].copies = 3;
    pg[0].media_position = 2;
    pg[0].media_type = 4;
    pg[0].collate = 1;
    rg_page(&pg[1], TWO_W2, TWO_H2, 1, NULL);
    pg[1].fill = 0x00;
    rasgen_buf b = {0}, f = {0};
    if (rasgen_make_mode(&b, pg, 2, mode) != 0 || rasgen_make_mode(&f, pg, 1, mode) != 0)
        diff_die("rasgen a échoué");
    dbuf_put(st, b.data, b.len);
    if (first_len != NULL)
        *first_len = f.len;
    rasgen_free(&b);
    rasgen_free(&f);
}

/* Une page de 17 x 3 écrite par libcups, seule : le flux des balayages de coupures. */
static void rasgen_small(dbuf *st, cups_mode_t mode, uint8_t (*px)(unsigned, unsigned))
{
    rasgen_page pg;
    rg_page(&pg, 17, 3, 401, px);
    rasgen_buf b = {0};
    if (rasgen_make_mode(&b, &pg, 1, mode) != 0)
        diff_die("rasgen a échoué");
    dbuf_put(st, b.data, b.len);
    rasgen_free(&b);
}

/* ---- le corpus à la main : les BASES ---- */

#define NVAR 8u

/* Un flux (page de 40 x 5 puis 20 x 3) au bpl du FLUX NATIF, dont on peut abîmer un mot de 32 bits. */
static void two_pages_raw(dbuf *st, size_t *hdr2_at)
{
    size_t first = 0;
    rasgen_two(st, CUPS_RASTER_WRITE, &first);
    if (hdr2_at != NULL)
        *hdr2_at = first;
}

static void poke(dbuf *st, size_t off, uint32_t v)
{
    if (off + 4u > st->len)
        diff_die("poke hors du flux");
    put_u32n(st->p + off, v);
}

static void swap_stream(dbuf *st, size_t hdr_at)
{
    swap4(st->p);
    for (size_t w = 0; w < HDR_V2; w += 4)
        swap4(st->p + hdr_at + w);
}

static const size_t OFF_BPL = offsetof(cups_page_header2_t, cupsBytesPerLine);
static const size_t OFF_HEIGHT = offsetof(cups_page_header2_t, cupsHeight);

/* Les bases dont le flux dépasse le mégaoctet : elles ne se jouent pas un octet à la fois. */
static int base_heavy(unsigned k);
#define NBASE 108u

/* Remplit le flux et le script de la base `k`. */
static void base(unsigned k, dbuf *st, script *s)
{
    cups_page_header2_t h;
    size_t n1 = 0;
    switch (k) {
    /* --- flux valides --- */
    case 0:
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        op_next(s), op_rows(s, 5), op_next(s), op_rows(s, 3), op_next(s), op_next(s);
        break;
    case 1:
        rasgen_two(st, CUPS_RASTER_WRITE_COMPRESSED, NULL);
        op_next(s), op_rows(s, 5), op_next(s), op_rows(s, 3), op_next(s), op_next(s);
        break;
    case 2:
        rasgen_two(st, CUPS_RASTER_WRITE_PWG, NULL);
        op_next(s), op_rows(s, 5), op_next(s), op_rows(s, 3), op_next(s);
        break;
    case 3: /* lecture partielle : le reste de la page 1 est sauté par la page suivante */
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        op_next(s), op_rows(s, 2), op_next(s), op_rows(s, 1), op_next(s);
        break;
    case 4:
        rasgen_two(st, CUPS_RASTER_WRITE_COMPRESSED, NULL);
        op_next(s), op_rows(s, 2), op_next(s), op_rows(s, 1), op_next(s);
        break;
    case 5: /* aucune ligne lue : on saute des pages entières */
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        op_next(s), op_next(s), op_next(s);
        break;
    case 6:
        rasgen_two(st, CUPS_RASTER_WRITE_COMPRESSED, NULL);
        op_next(s), op_next(s), op_next(s);
        break;
    case 7: /* v1 : en-tête de 420 octets, natif puis retourné */
    case 8:
        h = hdr_make(16, 4, 16);
        st_head(st, 1, SYNC_V1, &h, HDR_V1, k == 8);
        st_rows(st, 4, 16, 0);
        sc_pages(s, 1, 4);
        break;
    case 9: /* un champ = une valeur distincte (test_raster_ref.c, field_offsets) */
    case 10:
    case 11:
    case 12:
    case 13:
    case 14:
        h = hdr_make(101, 2, 105);
        h.cupsBitsPerColor = 103;
        h.cupsBitsPerPixel = 104;
        h.cupsColorSpace = (cups_cspace_t)107;
        h.cupsCompression = 108;
        h.HWResolution[0] = 109;
        h.HWResolution[1] = 110;
        h.PageSize[0] = 111;
        h.PageSize[1] = 112;
        h.NumCopies = 113;
        h.MediaPosition = 114;
        h.cupsMediaType = 115;
        h.Collate = 116;
        if (k <= 10) {
            st_head(st, 1, SYNC_V3, &h, HDR_V2, k == 10);
            st_rows(st, 2, 105, 3);
        } else if (k <= 12) {
            st_head(st, 1, SYNC_V1, &h, HDR_V1, k == 12);
            st_rows(st, 2, 105, 3);
        } else {
            static const uint8_t two_rows[] = {0x01, 104, 0x07}; /* 2 lignes, 105 pixels de 0x07 */
            st_head(st, 1, SYNC_V2, &h, HDR_V2, k == 14);
            st_bytes(st, two_rows, sizeof two_rows);
        }
        sc_pages(s, 1, 2);
        break;
    /* --- flux vides, courts, étrangers --- */
    case 15:
        op_next(s), op_row(s, ROW_BPL), op_next(s), op_row(s, 0);
        break;
    case 16:
    case 17:
    case 18:
    { /* la signature seule, sans aucun en-tête derrière */
        const uint32_t sy = k == 16 ? SYNC_V3 : k == 17 ? SYNC_V1 : SYNC_V2;
        uint8_t b[4];
        memcpy(b, &sy, 4);
        st_bytes(st, b, 4);
        op_next(s), op_next(s), op_row(s, ROW_BPL);
        break;
    }
    case 19:
    case 20:
    case 21: {
        const uint32_t sy = k == 19 ? SYNC_V3 : k == 20 ? SYNC_V1 : SYNC_V2;
        uint8_t b[4];
        memcpy(b, &sy, 4);
        swap4(b);
        st_bytes(st, b, 4);
        op_next(s), op_next(s);
        break;
    }
    case 22:
        st_bytes(st, "RaS", 3);
        op_next(s);
        break;
    case 23:
        st_bytes(st, "PAS DU RASTER, DU TEXTE", 23);
        op_next(s), op_row(s, 4);
        break;
    case 24:
        st_bytes(st, "UNIR\0\0\0\0", 8);
        op_next(s);
        break;
    case 25:
        st_bytes(st, "RINU\0\0\0\0", 8);
        op_next(s);
        break;
    case 26:
        st_bytes(st, "%PDF-1.7", 8);
        op_next(s);
        break;
    case 27:
        st_bytes(st, "RaS4\0\0\0\0", 8);
        op_next(s);
        break;
    case 28:
        st_bytes(st, "PwgR\0\0\0\0", 8);
        op_next(s);
        break;
    /* --- champs d'en-tête absurdes --- */
    case 29: /* cupsBytesPerLine nul, hauteur non nulle : TRUNC */
        h = hdr_make(8, 4, 0);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        op_next(s), op_next(s);
        break;
    case 30: /* hauteur nulle */
        h = hdr_make(8, 0, 8);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        op_next(s), op_row(s, ROW_BPL);
        break;
    case 31:
        h = hdr_make(8, 0, 0);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        op_next(s);
        break;
    case 32: /* cupsBytesPerLine 0x7FFFFFFF : refusé, définitif */
    case 33: /* 0xFFFFFFFF */
    case 35: /* 1 Mio + 1 */
        h = hdr_make(40, 5, k == 32 ? 0x7FFFFFFFu : k == 33 ? 0xFFFFFFFFu : (1u << 20) + 1u);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 5, 40, 0);
        op_next(s), op_next(s), op_row(s, ROW_BPL), op_row(s, 4);
        break;
    case 34: /* 1 Mio exactement : accepté ; aucune ligne derrière */
        h = hdr_make(40, 2, 1u << 20);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        op_next(s), op_row(s, ROW_BPL), op_next(s);
        break;
    case 36: /* le refus par le plafond passe AVANT le refus « aucune ligne » */
    case 37:
        h = hdr_make(40, 0, k == 36 ? 0x7FFFFFFFu : (1u << 20) + 1u);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        op_next(s), op_next(s);
        break;
    case 38: /* flux retourné, cupsBytesPerLine 0x7FFFFFFF */
        two_pages_raw(st, NULL);
        poke(st, 4u + OFF_BPL, 0x7FFFFFFFu);
        swap_stream(st, 4u);
        op_next(s), op_next(s);
        break;
    case 39: /* page 2 seulement, brute */
        two_pages_raw(st, &n1);
        poke(st, n1 + OFF_BPL, 0x7FFFFFFFu);
        sc_pages(s, 1, 5);
        op_next(s);
        break;
    case 40: /* page 2 seulement, RLE */
    case 41:
        rasgen_two(st, CUPS_RASTER_WRITE_COMPRESSED, &n1);
        poke(st, n1 + OFF_BPL, k == 40 ? 0xFFFFFFFFu : 0x2D4E233Du);
        sc_pages(s, 1, 5);
        op_next(s), op_row(s, ROW_BPL);
        break;
    case 42: /* hauteur 2^32 - 1, brut : la page est annoncée, rien ne lui alloue de place ; sauter la page va jusqu'à la fin */
        h = hdr_make(40, 0xFFFFFFFFu, 40);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 3, 40, 1);
        op_next(s), op_rows(s, 3), op_row(s, ROW_BPL), op_next(s), op_row(s, ROW_BPL), op_next(s);
        break;
    case 43: { /* hauteur 2^32 - 1, RLE : des groupes de 256 lignes */
        static const uint8_t g[] = {0xFF, 0x27, 0x55};
        h = hdr_make(40, 0xFFFFFFFFu, 40);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        for (unsigned i = 0; i < 4; i++)
            st_bytes(st, g, sizeof g);
        op_next(s), op_rows(s, 3), op_next(s), op_row(s, ROW_BPL);
        break;
    }
    case 44: /* hauteur 2^32 - 1 ET 1 Mio par ligne : 2^52 octets à sauter, il n'y en a que quelques Ko */
        h = hdr_make(40, 0xFFFFFFFFu, 1u << 20);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 2, 64, 0);
        op_next(s), op_next(s);
        break;
    case 45: /* hauteur 2^32 - 1, rien lu, on saute tout */
        h = hdr_make(40, 0xFFFFFFFFu, 40);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 2, 40, 0);
        op_next(s), op_next(s), op_next(s);
        break;
    case 46: { /* hauteur 2^32 - 1, 2,5 Mio de données : le saut tourne par pas de 1 Mio */
        h = hdr_make(40, 0xFFFFFFFFu, 40);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 65536, 40, 2);
        op_next(s), op_row(s, ROW_BPL), op_next(s), op_next(s);
        break;
    }
    case 47: /* hauteur 2^32 - 1 dans l'autre boutisme, 2e page */
        two_pages_raw(st, &n1);
        poke(st, n1 + OFF_HEIGHT, 0xFFFFFFFFu);
        sc_pages(s, 1, 5);
        op_next(s), op_row(s, ROW_BPL), op_next(s);
        break;
    case 48: /* largeur 0 : le lecteur l'accepte (page.c la refusera) */
        h = hdr_make(0, 2, 8);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 2, 8, 0);
        sc_pages(s, 1, 2);
        break;
    case 49: /* 1 octet par ligne, 1 ligne : brut puis RLE */
        h = hdr_make(1, 1, 1);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 1, 1, 9);
        sc_pages(s, 1, 1);
        break;
    case 50: {
        static const uint8_t g[] = {0x00, 0x00, 0x66};
        h = hdr_make(1, 1, 1);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, g, sizeof g);
        sc_pages(s, 1, 1);
        break;
    }
    /* --- bits par pixel : (bits + 7) / 8 à 32 bits, puis borné par la ligne --- */
    case 51:
    case 52:
    case 53:
    case 54:
    case 55:
    case 56:
    case 57:
    case 58:
    case 59:
    case 60:
    case 61:
    case 62: {
        static const uint32_t BITS[] = {8, 16, 24, 32, 0, 1, 7, 9, 64, 0xFFFFFFF8u, 0xFFFFFFF9u, 0xFFFFFFFFu};
        /* trois groupes de 12 octets par ligne : littéral de 4 pixels de 3 octets, course, course d'un seul pixel */
        static const uint8_t data[] = {0x00, 0xFD, 1, 2,  3, 4,  5,    6,    7,  8,  9,  10, 11, 12, /* 4 px littéraux (bpp 3) */
                                       0x01, 0x03, 0xAA, 0xBB, 0xCC, 0xDD,                             /* 4 px répétés */
                                       0x00, 0x01, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xA0, 0xB0, 0xC0};
        h = hdr_make(12, 4, 12);
        h.cupsBitsPerPixel = BITS[k - 51u];
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, data, sizeof data);
        sc_pages(s, 1, 4);
        break;
    }
    /* --- RLE écrit à la main (test_raster_ref.c, rle_malformed) --- */
    case 63: {
        static const uint8_t d[] = {0x03, 0x07, 0x55};
        rle_stream(st, 4, d, sizeof d);
        sc_pages(s, 1, 4);
        break;
    }
    case 64: {
        static const uint8_t d[] = {0x00, 0xF9, 1, 2, 3, 4, 5, 6, 7, 8};
        rle_stream(st, 1, d, sizeof d);
        sc_pages(s, 1, 1);
        break;
    }
    case 65: {
        static const uint8_t d[] = {0x00, 0x0F, 0x55};
        rle_stream(st, 4, d, sizeof d);
        sc_pages(s, 1, 2);
        op_row(s, ROW_BPL);
        break;
    }
    case 66: {
        static const uint8_t d[] = {0x00, 0xF0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17};
        rle_stream(st, 4, d, sizeof d);
        sc_pages(s, 1, 2);
        break;
    }
    case 67: {
        static const uint8_t d[] = {0x09, 0x07, 0x55};
        rle_stream(st, 4, d, sizeof d);
        sc_pages(s, 1, 2);
        break;
    }
    case 68: {
        static const uint8_t d[] = {0x03};
        rle_stream(st, 4, d, sizeof d);
        sc_pages(s, 1, 2);
        break;
    }
    case 69: {
        static const uint8_t d[] = {0x03, 0x07};
        rle_stream(st, 4, d, sizeof d);
        sc_pages(s, 1, 2);
        break;
    }
    case 70: {
        static const uint8_t d[] = {0x00, 0xF9, 1, 2, 3};
        rle_stream(st, 4, d, sizeof d);
        sc_pages(s, 1, 2);
        break;
    }
    case 71: { /* deux groupes de deux lignes : une ligne lue, la page suivante saute les trois autres */
        static const uint8_t d[] = {0x01, 0x07, 0x11, 0x01, 0x07, 0x22};
        rle_stream(st, 4, d, sizeof d);
        op_next(s), op_row(s, ROW_BPL), op_next(s), op_next(s);
        break;
    }
    case 72: { /* sauter une page malformée */
        static const uint8_t d[] = {0x00, 0x0F, 0x55};
        rle_stream(st, 4, d, sizeof d);
        op_next(s), op_next(s), op_next(s), op_row(s, ROW_BPL);
        break;
    }
    case 73: { /* course exactement à la taille de la ligne, puis littéral exact, puis des courses d'un pixel */
        static const uint8_t d[] = {0x00, 0x07, 0x55, 0x00, 0xF9, 1, 2, 3, 4, 5, 6, 7, 8, 0x00, 0x00, 1, 0x00, 0x00, 2,
                                    0x00, 0x00, 3, 0x00, 0x00, 4, 0x00, 0x00, 5, 0x00, 0x00, 6, 0x00, 0x00, 7, 0x00, 0x00, 8};
        rle_stream(st, 3, d, sizeof d);
        sc_pages(s, 1, 3);
        break;
    }
    case 74: { /* littéral de 3 pixels + course de 5 */
        static const uint8_t d[] = {0x00, 0xFE, 1, 2, 3, 0x04, 0x99};
        rle_stream(st, 1, d, sizeof d);
        sc_pages(s, 1, 1);
        break;
    }
    case 75: { /* littéral de 129 pixels (octet 0x80) dans une ligne de 8 : refusé ; 2 pixels (0xFF) ; une course de 128 */
        static const uint8_t d[] = {0x00, 0x80};
        rle_stream(st, 1, d, sizeof d);
        sc_pages(s, 1, 1);
        break;
    }
    case 76: { /* 256 répétitions pour 256 lignes : accepté ; 255 lignes : refusé ; 257 lignes : une ligne manque */
        static const uint8_t d[] = {0xFF, 0x07, 0x42};
        h = hdr_make(8, 256, 8);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, d, sizeof d);
        op_next(s), op_rows(s, 3), op_next(s), op_row(s, ROW_BPL);
        break;
    }
    case 77: {
        static const uint8_t d[] = {0xFF, 0x07, 0x42};
        h = hdr_make(8, 255, 8);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, d, sizeof d);
        op_next(s), op_row(s, ROW_BPL), op_next(s);
        break;
    }
    case 78: {
        static const uint8_t d[] = {0xFF, 0x07, 0x42, 0x00, 0x07, 0x43};
        h = hdr_make(8, 257, 8);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, d, sizeof d);
        op_next(s), op_rows(s, 4), op_next(s), op_next(s);
        break;
    }
    case 79: { /* RLE à pixels de 3 octets (bpl 10, bpp 3 : 3 pixels ne tiennent pas, un littéral de 4 non plus) */
        static const uint8_t d[] = {0x00, 0x02, 1, 2, 3, 0x00, 0xFE, 1, 2, 3, 4, 5, 6, 7, 8, 9};
        h = hdr_make(10, 2, 10);
        h.cupsBitsPerPixel = 24;
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, d, sizeof d);
        sc_pages(s, 1, 2);
        break;
    }
    /* --- ordre des pixels illisible --- */
    case 80:
    case 81:
    case 82:
    case 83:
        h = hdr_make(8, 4, 8);
        h.cupsColorOrder = (cups_order_t)(k == 80 ? 1 : k == 81 ? 2 : k == 82 ? 3 : 0x7FFFFFFF);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 4, 8, 0);
        op_next(s), op_row(s, ROW_BPL), op_next(s), op_row(s, ROW_BPL);
        break;
    case 84: /* plans séparés : sauter la page sans l'avoir lue */
        h = hdr_make(8, 4, 8);
        h.cupsColorOrder = CUPS_ORDER_PLANAR;
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 4, 8, 0);
        op_next(s), op_next(s), op_row(s, ROW_BPL);
        break;
    case 85: /* plans séparés, RLE */
        h = hdr_make(8, 4, 8);
        h.cupsColorOrder = CUPS_ORDER_BANDED;
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_rows(st, 4, 8, 0);
        op_next(s), op_row(s, 0), op_row(s, 3), op_row(s, ROW_BPL), op_next(s);
        break;
    /* --- erreurs d'appel, leur ordre, ce qui est définitif et ce qui ne l'est pas --- */
    case 86: /* une ligne AVANT la première page : TRUNC, non définitif */
        h = hdr_make(8, 4, 8);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 4, 8, 0);
        op_row(s, ROW_BPL), op_row(s, 0), op_next(s), op_row(s, ROW_BPL);
        break;
    case 87: /* mauvaises longueurs : ARG sans condamner le flux */
        h = hdr_make(8, 4, 8);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 4, 8, 0);
        op_next(s), op_row(s, 7), op_row(s, ROW_BPL_PLUS), op_row(s, ROW_BPL_MINUS), op_row(s, 0), op_row(s, 4096), op_rows(s, 4),
            op_row(s, 7), op_row(s, ROW_BPL), op_next(s);
        break;
    case 88: /* une ligne manque : erreur définitive, puis l'ordre ARG / sticky */
        h = hdr_make(8, 4, 8);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 1, 8, 0);
        op_next(s), op_row(s, ROW_BPL), op_row(s, ROW_BPL), op_row(s, ROW_BPL), op_row(s, 0), op_row(s, 7), op_next(s);
        break;
    case 89: /* après la fin de la page : TRUNC non définitif, la page suivante se lit */
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        op_next(s), op_rows(s, 5), op_row(s, ROW_BPL), op_row(s, ROW_BPL), op_next(s), op_rows(s, 3), op_row(s, ROW_BPL), op_next(s),
            op_row(s, ROW_BPL);
        break;
    case 90: { /* octets en trop après la dernière page : 1, 100, 1795 ; puis 1796 octets nuls (cupsBytesPerLine 0) */
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        static const uint8_t z[1796] = {0};
        st_bytes(st, z, 100);
        sc_pages(s, 2, 5);
        op_next(s);
        break;
    }
    case 91: {
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        static const uint8_t z[1796] = {0};
        st_bytes(st, z, 1);
        sc_pages(s, 2, 5);
        op_next(s);
        break;
    }
    case 92: {
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        static const uint8_t z[1796] = {0};
        st_bytes(st, z, 1795);
        sc_pages(s, 2, 5);
        break;
    }
    case 93: {
        rasgen_two(st, CUPS_RASTER_WRITE, NULL);
        static const uint8_t z[1796] = {0};
        st_bytes(st, z, 1796);
        sc_pages(s, 2, 5);
        op_next(s);
        break;
    }
    case 94: /* un seul en-tête sans ligne : fin de flux, ni page ni fin propre */
        h = hdr_make(8, 4, 8);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        op_next(s), op_row(s, ROW_BPL), op_next(s);
        break;
    case 95: /* une page plate en RLE (5 lignes par groupe), lue en travers des groupes puis sautée */
    {
        static const uint8_t d[] = {0x04, 0x07, 0x21, 0x04, 0x07, 0x22, 0x01, 0x07, 0x23};
        h = hdr_make(8, 12, 8);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, d, sizeof d);
        h = hdr_make(8, 2, 8);
        st_head(st, 0, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, d + 6, 3);
        op_next(s), op_rows(s, 3), op_next(s), op_rows(s, 2), op_next(s);
        break;
    }
    case 96: /* la même, RLE de lignes lues avant un saut qui tombe pile sur une frontière de groupe */
    {
        static const uint8_t d[] = {0x04, 0x07, 0x21, 0x04, 0x07, 0x22};
        h = hdr_make(8, 10, 8);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        st_bytes(st, d, sizeof d);
        op_next(s), op_rows(s, 5), op_next(s), op_next(s);
        break;
    }
    /* --- signatures relues sous un autre nom : le bon flux, la mauvaise longueur d'en-tête --- */
    case 97: /* un flux RaS3 dont la signature dit RaSt (v1) : l'en-tête de 420 octets mange le début du bon */
        two_pages_raw(st, NULL);
        put_u32n(st->p, SYNC_V1);
        sc_pages(s, 2, 5);
        break;
    case 98: /* un flux RaSt dont la signature dit RaS3 */
        h = hdr_make(16, 4, 16);
        st_head(st, 1, SYNC_V1, &h, HDR_V1, 0);
        st_rows(st, 4, 16, 0);
        put_u32n(st->p, SYNC_V3);
        sc_pages(s, 1, 4);
        break;
    case 99: /* un flux brut qui se prétend compressé : les lignes sont lues comme du RLE */
        two_pages_raw(st, NULL);
        put_u32n(st->p, SYNC_V2);
        sc_pages(s, 2, 5);
        break;
    case 100: /* un flux compressé qui se prétend brut */
        rasgen_two(st, CUPS_RASTER_WRITE_COMPRESSED, NULL);
        put_u32n(st->p, SYNC_V3);
        sc_pages(s, 2, 5);
        break;
    /* --- gros flux : arrêts aux remplissages 3, 4, 5 sont dans les cas dédiés après les bases --- */
    case 101: { /* 200 Ko bruts : plusieurs remplissages de 64 Kio, lecture partielle puis saut */
        h = hdr_make(100, 2000, 100);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 2000, 100, 5);
        op_next(s), op_rows(s, 40), op_next(s), op_next(s);
        break;
    }
    case 102: { /* 200 Ko en RLE de bruit : des groupes littéraux */
        rasgen_page pg;
        rg_page(&pg, 100, 2000, 401, px_noise);
        rasgen_buf b = {0};
        if (rasgen_make_mode(&b, &pg, 1, CUPS_RASTER_WRITE_COMPRESSED) != 0)
            diff_die("rasgen a échoué");
        st_bytes(st, b.data, b.len);
        rasgen_free(&b);
        op_next(s), op_rows(s, 40), op_next(s), op_next(s);
        break;
    }
    case 103: { /* 200 Ko, la page entière lue */
        h = hdr_make(100, 2000, 100);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 2000, 100, 5);
        op_next(s), op_rows(s, 2000), op_next(s);
        break;
    }
    case 104: /* un en-tête qui tombe à cheval sur la frontière de 64 Kio : 65 536 - 900 octets de page puis la suivante */
    {
        h = hdr_make(1000, 63, 1000);
        st_head(st, 1, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 63, 1000, 0);
        h = hdr_make(1000, 2, 1000);
        st_head(st, 0, SYNC_V3, &h, HDR_V2, 0);
        st_rows(st, 2, 1000, 1);
        op_next(s), op_rows(s, 63), op_next(s), op_rows(s, 2), op_next(s);
        break;
    }
    case 105: /* une ligne de 1 Mio en RLE : la ligne décodée la plus grande, une course de 128 pixels à la fois */
    {
        h = hdr_make(1u << 20, 1, 1u << 20);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        const uint8_t g1[] = {0x00};
        st_bytes(st, g1, 1);
        for (unsigned i = 0; i < (1u << 20) / 128u; i++) {
            const uint8_t seg[] = {0x7F, (uint8_t)i};
            st_bytes(st, seg, sizeof seg);
        }
        op_next(s), op_row(s, ROW_BPL), op_next(s);
        break;
    }
    case 106: /* 1 Mio exactement en RLE, flux coupé au milieu du dernier segment */
    {
        h = hdr_make(1u << 20, 1, 1u << 20);
        st_head(st, 1, SYNC_V2, &h, HDR_V2, 0);
        const uint8_t g1[] = {0x00};
        st_bytes(st, g1, 1);
        for (unsigned i = 0; i < (1u << 20) / 128u - 1u; i++) {
            const uint8_t seg[] = {0x7F, (uint8_t)i};
            st_bytes(st, seg, sizeof seg);
        }
        op_next(s), op_row(s, ROW_BPL), op_next(s);
        break;
    }
    case 107: /* un en-tête de page 2 mal coupé après une page 1 complète en v1 */
        h = hdr_make(16, 4, 16);
        st_head(st, 1, SYNC_V1, &h, HDR_V1, 0);
        st_rows(st, 4, 16, 0);
        st_head(st, 0, SYNC_V1, &h, HDR_V1, 0);
        st_rows(st, 2, 16, 0);
        sc_pages(s, 2, 4);
        op_next(s);
        break;
    default:
        diff_die("base de raster inconnue");
    }
}

static int base_heavy(unsigned k)
{
    return k == 46 || k == 101 || k == 102 || k == 103 || k == 105 || k == 106;
}

/* Les huit façons de recevoir les octets, pour la base. */
static void variant(unsigned v, int heavy, uint32_t *source, uint32_t *param)
{
    static const uint32_t CHUNK[] = {0, 1, 3, 7, 395};
    switch (v) {
    case 0:
        *source = SRC_MEM, *param = 0;
        break;
    case 1:
    case 2:
    case 3:
    case 4:
        *source = SRC_CHUNK, *param = heavy ? 4093u + 64u * v : CHUNK[v];
        break;
    case 5:
        *source = SRC_FILE, *param = 0;
        break;
    case 6:
        *source = SRC_FILE, *param = 1;
        break;
    default:
        *source = SRC_FILE, *param = 2;
        break;
    }
}

/* Les cas dédiés après les bases : le chemin descripteur sur de gros flux (arrêt au Nième remplissage), l'erreur d'E/S. */
#define N_STOPS 5u
#define N_AFTER (3u * N_STOPS + 1u)

/* Les balayages de coupures : un flux d'une page de 17 x 3 en brut puis en RLE, coupé à TOUS les octets. */
#define SWEEP_LEN_RAW (4u + HDR_V2 + 17u * 3u)

static size_t sweep_rle_len(void)
{
    dbuf st = {0};
    rasgen_small(&st, CUPS_RASTER_WRITE_COMPRESSED, px_grad);
    const size_t n = st.len;
    free(st.p);
    return n;
}

#define N_BOUNDARY 24u /* les coupures autour des frontières de deux pages */

/* TOUTE troncature d'un flux d'entrée passe par ici. POURQUOI : `st.len = n` avec `n` au-delà de ce que l'écrivain a produit ne
 * coupe rien, elle ÉTEND le flux sur des octets de tas jamais écrits : l'entrée de ces cas changeait d'une exécution à l'autre
 * (neuf cas de la famille des frontières, 4602 à 4607 et 4611 à 4613) sans que la sortie bouge, ce qui est exactement un banc
 * qui ment sans le dire. Une coupe au-delà de la fin est donc une faute du GÉNÉRATEUR, et elle arrête tout. */
static void coupe(dbuf *st, size_t n)
{
    if (n > st->len)
        diff_die("coupe au-delà de la fin du flux : octets de tas non écrits dans l'entrée");
    st->len = n;
}

/* Les octets en trop après la fin d'un flux complet : une valeur FIXE (0xA5, ni un NUL ni un octet de signature ou d'en-tête
 * plausible), de sorte que l'entrée du cas soit la même à chaque exécution. */
#define EXTRA_FILL 0xA5u

static void rallonge(dbuf *st, size_t extra)
{
    for (size_t i = 0; i < extra; i++) {
        const uint8_t b = (uint8_t)EXTRA_FILL;
        dbuf_put(st, &b, 1);
    }
}

static size_t sweep_total(void)
{
    return (SWEEP_LEN_RAW + 1u) + (sweep_rle_len() + 1u) + N_BOUNDARY;
}

static size_t nhand(void)
{
    return (size_t)NBASE * NVAR + N_AFTER + sweep_total();
}

static void hand(uint64_t k, dbuf *in)
{
    dbuf st = {0};
    script s = {{0}, 0};
    uint32_t source = SRC_MEM, param = 0;
    if (k < (uint64_t)NBASE * NVAR) {
        const unsigned b = (unsigned)(k / NVAR), v = (unsigned)(k % NVAR);
        base(b, &st, &s);
        variant(v, base_heavy(b), &source, &param);
    } else if ((k -= (uint64_t)NBASE * NVAR) < N_AFTER) {
        if (k == N_AFTER - 1u) { /* l'erreur d'E/S : un descripteur de dossier */
            base(0, &st, &s);
            source = SRC_DIR;
        } else { /* l'arrêt au Nième remplissage (3 à 7) des gros flux : brut, RLE, brut lu en entier */
            static const unsigned BASES[3] = {101, 102, 103};
            base(BASES[k / N_STOPS], &st, &s);
            source = SRC_FILE;
            param = 3u + (unsigned)(k % N_STOPS);
        }
    } else if ((k -= N_AFTER) < SWEEP_LEN_RAW + 1u) {
        rasgen_small(&st, CUPS_RASTER_WRITE, px_grad);
        if (st.len != SWEEP_LEN_RAW)
            diff_die("le flux du balayage brut a changé de taille");
        coupe(&st, (size_t)k);
        sc_pages(&s, 1, 3);
        op_next(&s);
    } else if ((k -= SWEEP_LEN_RAW + 1u) < sweep_rle_len() + 1u) {
        rasgen_small(&st, CUPS_RASTER_WRITE_COMPRESSED, px_grad);
        coupe(&st, (size_t)k);
        sc_pages(&s, 1, 3);
        op_next(&s);
    } else {
        k -= sweep_rle_len() + 1u;
        /* deux pages brutes, coupées de part et d'autre de quatre marques (6 décalages chacune, 0 exclu : il redonne la marque) :
         *   marques[0] fin de la page 1                        -d : la dernière ligne de la page 1 est écourtée
         *                                                      +d : 1 à 3 octets de l'en-tête de la page 2 (en-tête tronqué)
         *   marques[1] fin de l'en-tête de la page 2           -d : en-tête tronqué de 1 à 3 octets
         *                                                      +d : 1 à 3 octets de la première ligne de la page 2
         *   marques[2] fin de la 1re LIGNE de la page 2        -d : cette ligne est écourtée
         *                                                      +d : 1 à 3 octets de la 2e ligne
         *   marques[3] fin du flux (les deux pages entières)   -d : la dernière ligne de la page 2 est écourtée
         *                                                      +d : 1 à 3 octets EN TROP après la fin, de valeur fixe (EXTRA_FILL) :
         *                                                      un en-tête de 3e page tronqué, pas une coupe.
         * Toutes les marques viennent de la FORME des pages (TWO_*) ; la dernière est la taille réelle du flux. */
        size_t first = 0;
        two_pages_raw(&st, &first);
        const size_t full = st.len;
        if (full != first + HDR_V2 + (size_t)TWO_W2 * TWO_H2)
            diff_die("le flux des deux pages brutes a changé de taille");
        static const long D[6] = {-3, -2, -1, 1, 2, 3};
        const size_t marks[4] = {first, first + HDR_V2, first + HDR_V2 + TWO_W2, full};
        const long d = D[k % 6u];
        const size_t m = marks[(k / 6u) % 4u];
        if (m == full && d > 0)
            rallonge(&st, (size_t)d);
        else
            coupe(&st, (size_t)((long)m + d));
        sc_pages(&s, 2, 5);
        op_next(&s);
    }
    emit_case(in, st.p, st.len, source, param, &s);
    free(st.p);
    free(s.b.p);
}

/* ---- le tirage ---- */

#define MAX_SEEDS 64u
#define MAX_PG 4u

typedef struct {
    uint8_t *data;
    size_t len;
    unsigned npages;
    unsigned heights[MAX_PG];
    int raw;
    size_t hdr_off[MAX_PG];
    size_t page_end[MAX_PG];
} seed_t;

static seed_t seeds[MAX_SEEDS];
static unsigned nseeds;

typedef struct {
    unsigned w, h, bits_pixel, bpl;
} shape_t;

static void add_seed(const shape_t *sh, unsigned npages, unsigned comp, unsigned kind, int compressed)
{
    if (nseeds >= MAX_SEEDS)
        return;
    rasgen_page pages[MAX_PG];
    for (unsigned i = 0; i < npages; i++) {
        pages[i] = rasgen_default(sh[i].w, sh[i].h);
        pages[i].compression = comp;
        pages[i].res_y = comp == 401 ? 400 : 600;
        pages[i].bits_pixel = sh[i].bits_pixel;
        pages[i].bytes_per_line = sh[i].bpl;
        if (sh[i].bits_pixel > 8)
            pages[i].color_space = CUPS_CSPACE_RGB;
        pages[i].copies = 1u + i;
        pages[i].media_position = kind % 3u;
        pages[i].media_type = kind;
        pages[i].collate = kind & 1u;
        pages[i].page_w = kind % 2u ? 595 : 612;
        pages[i].page_h = kind % 2u ? 842 : 792;
        if (kind == 0)
            pages[i].pixel = px_bars;
        else if (kind == 1)
            pages[i].pixel = px_grad;
        else if (kind == 2)
            pages[i].pixel = px_noise;
        else
            pages[i].fill = 0xFF;
    }
    rasgen_buf rb = {0};
    if (rasgen_make_mode(&rb, pages, npages, compressed ? CUPS_RASTER_WRITE_COMPRESSED : CUPS_RASTER_WRITE) != 0)
        diff_die("rasgen a échoué");
    seed_t *s = &seeds[nseeds++];
    s->data = rb.data;
    s->len = rb.len;
    s->npages = npages;
    s->raw = !compressed;
    size_t off = 4u;
    for (unsigned i = 0; i < npages; i++) {
        s->heights[i] = sh[i].h;
        if (s->raw) {
            const unsigned bpl = sh[i].bpl ? sh[i].bpl : sh[i].w;
            s->hdr_off[i] = off;
            off += HDR_V2 + (size_t)bpl * sh[i].h;
            s->page_end[i] = off;
        }
    }
    if (!s->raw)
        s->hdr_off[0] = 4u;
}

static void build_seeds(void)
{
    if (nseeds != 0)
        return;
    static const shape_t one[] = {{40, 24, 8, 0}}, small[] = {{13, 12, 8, 0}}, mid[] = {{128, 30, 8, 0}},
                         two[] = {{40, 24, 8, 0}, {17, 13, 8, 0}}, three[] = {{64, 12, 8, 0}, {13, 25, 8, 0}, {200, 8, 8, 0}},
                         odd[] = {{131, 13, 8, 0}}, b16[] = {{5, 9, 16, 10}}, b24[] = {{7, 6, 24, 21}}, b32[] = {{40, 4, 32, 160}},
                         flat[] = {{2, 300, 8, 0}}, big[] = {{256, 20, 8, 0}};
    for (unsigned c = 0; c < 2; c++) {
        const unsigned comp = c == 0 ? 401u : 1u;
        for (unsigned kind = 0; kind < 4; kind++) {
            add_seed(one, 1, comp, kind, 0);
            add_seed(small, 1, comp, kind, 0);
        }
        add_seed(mid, 1, comp, 2, 0);
        add_seed(odd, 1, comp, 1, 0);
        add_seed(two, 2, comp, 0, 0);
        add_seed(three, 3, comp, 2, 0);
        add_seed(one, 1, comp, 0, 1);
        add_seed(mid, 1, comp, 2, 1);
        add_seed(two, 2, comp, 1, 1);
        add_seed(three, 3, comp, 3, 1);
        add_seed(b16, 1, comp, 1, 0);
        add_seed(b24, 1, comp, 2, 1);
        add_seed(b32, 1, comp, 3, 1);
        add_seed(b24, 1, comp, 1, 0);
        add_seed(flat, 1, comp, 3, 1);
        add_seed(big, 1, comp, 1, 1);
    }
}

static void relabel(fz_rng *r, uint8_t *buf, size_t len)
{
    static const uint32_t SY[] = {SYNC_V3, SYNC_V1, SYNC_V2, 0x33536152u, 0x74536152u, 0x32536152u};
    if (len >= 4)
        put_u32n(buf, SY[fz_below(r, (uint32_t)(sizeof SY / sizeof SY[0]))]);
}

/* L'autre boutisme d'un flux brut ou compressé : la signature et les mots de chaque en-tête que l'on connaît. */
static void flip_endian(const seed_t *s, uint8_t *buf, size_t len)
{
    if (len < 4u)
        return;
    swap4(buf);
    const unsigned pages = s->raw ? s->npages : 1u;
    for (unsigned p = 0; p < pages; p++) {
        const size_t at = s->hdr_off[p];
        if (at + HDR_V2 > len)
            break;
        for (size_t w = 0; w < HDR_V2; w += 4)
            swap4(buf + at + w);
    }
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    if (idx < nhand()) {
        hand(idx, in);
        return;
    }
    build_seeds();
    enum { CAPA = 32768 };
    static uint8_t buf[CAPA];
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    const seed_t *s = &seeds[fz_below(&r, nseeds)];
    size_t len = s->len;
    if (len > CAPA / 4u)
        diff_die("graine trop grande");
    memcpy(buf, s->data, len);
    static const char *const no_dict[1] = {""};
    const uint32_t how = fz_below(&r, 100);
    if (how < 10) {
        /* la graine intacte */
    } else if (how < 40) {
        const unsigned times = 1u + fz_below(&r, 3);
        for (unsigned i = 0; i < times; i++)
            fz_ras_tweak_field(&r, s->raw, s->npages, s->hdr_off, buf, len);
    } else if (how < 58) {
        fz_mutate(&r, buf, &len, CAPA, no_dict, 0);
    } else if (how < 72) {
        len = fz_ras_cut(&r, s->raw, s->npages, s->hdr_off, s->page_end, len);
    } else if (how < 80 && s->raw) {
        len = fz_ras_reshape_pages(&r, s->data, s->npages, s->hdr_off, s->page_end, buf, CAPA);
        if (fz_chance(&r, 40))
            fz_ras_tweak_field(&r, s->raw, s->npages, s->hdr_off, buf, len);
    } else if (how < 88) {
        relabel(&r, buf, len);
    } else if (how < 94) {
        flip_endian(s, buf, len);
        if (fz_chance(&r, 30))
            fz_mutate(&r, buf, &len, CAPA, no_dict, 0);
    } else {
        fz_mutate(&r, buf, &len, CAPA, no_dict, 0);
        fz_ras_tweak_field(&r, s->raw, s->npages, s->hdr_off, buf, len);
    }

    /* la source : la plupart du temps la mémoire (d'un bloc ou par morceaux), parfois un descripteur avec un arrêt */
    uint32_t source = SRC_MEM, param = 0;
    const uint32_t sd = fz_below(&r, 100);
    if (sd < 40) {
        source = SRC_MEM;
    } else if (sd < 85) {
        source = SRC_CHUNK;
        param = (uint32_t)FZ_RAS_CHUNKS[fz_below(&r, (uint32_t)FZ_RAS_NCHUNKS)];
    } else if (sd < 99) {
        source = SRC_FILE;
        param = fz_chance(&r, 55) ? 0u : 1u + fz_below(&r, 4);
    } else {
        source = SRC_DIR;
    }

    /* le script : tiré d'un autre générateur, pour que changer de script ne change pas les flux */
    fz_rng rs;
    fz_seed_case(&rs, seed ^ 0x5CA1AB1E5CA1AB1Eull, idx);
    script sc = {{0}, 0};
    const unsigned calls = s->npages + (fz_chance(&rs, 30) ? 1u + fz_below(&rs, 2) : 0u);
    for (unsigned p = 0; p < calls; p++) {
        op_next(&sc);
        const unsigned h = p < s->npages ? s->heights[p] : 3u;
        unsigned rows;
        const uint32_t m = fz_below(&rs, 100);
        if (m < 55)
            rows = h < 40u ? h : 40u;
        else if (m < 72)
            rows = 0;
        else if (m < 85)
            rows = fz_below(&rs, (h < 40u ? h : 40u) + 1u);
        else if (m < 93)
            rows = (h < 40u ? h : 40u) + 1u;
        else
            rows = 1;
        for (unsigned i = 0; i < rows; i++) {
            if (fz_chance(&rs, 6)) {
                static const uint32_t SPEC[] = {0, ROW_BPL_PLUS, ROW_BPL_MINUS, 1, 4096, ROW_BPL};
                op_row(&sc, SPEC[fz_below(&rs, (uint32_t)(sizeof SPEC / sizeof SPEC[0]))]);
            }
            op_row(&sc, ROW_BPL);
        }
    }
    const unsigned extra = 1u + fz_below(&rs, 3);
    for (unsigned i = 0; i < extra; i++)
        op_next(&sc);
    if (fz_chance(&rs, 25))
        op_row(&sc, ROW_BPL);
    emit_case(in, buf, len, source, param, &sc);
    free(sc.b.p);
}

int main(int argc, char **argv)
{
    static const diff_module m = {"raster", oracle, cas};
    return diff_main(argc, argv, &m);
}
