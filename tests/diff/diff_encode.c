/* Aide du différentiel pour `encode` : UNE page du raster aux chunks, par les deux fonctions du vrai C (src/encode.c) et, derrière
 * elles, le lecteur d'entrée, le tramage, le bitmap, JBIG et la sérialisation ZjStream :
 *   m12w_encode_bitmap_from_raster  (lignes de gris -> tramage -> bitmap 1 bit)  puis
 *   m12w_encode_page_chunks         (bitmap -> JBIG -> START_PAGE, BIH, BID+, END_JBIG, END_PAGE).
 * C'est le niveau d'agrégation de la mission P3.3 ; jamais job.c (PJL, copies, recto-verso : P3.4).
 *
 * Entrée :
 *   champ  flux     les octets du flux raster (NUL compris)
 *   u32    source   0 tampon mémoire d'un bloc, 1 tampon mémoire par morceaux de `param` octets (0 = sans limite)
 *   u32    param
 *   u32    nops, puis nops x (u32 genre, u32 argument) :
 *            0 NEXT   : m12w_raster_next, puis m12w_page_from_hdr sur l'en-tête rendu ; la page est « courante » si elle est acceptée
 *            1 BITMAP : m12w_encode_bitmap_from_raster sur la page courante (un bitmap neuf, mis à 0 par l'appel)
 *            2 CHUNKS : m12w_encode_page_chunks sur la page courante et le DERNIER bitmap rempli, même incomplet. Argument :
 *                       bit 0 = ECONOMODE ; bits 8 et au-delà = le plafond du tampon de sortie : 0 le plafond standard
 *                       (M12W_PAGE_BUF_MAX) ; 1 à 7 relatif à N, la taille que le C écrit avec le plafond standard (1 : N - 1,
 *                       2 : N, 3 : N + 1, 4 : N / 2, 5 : N - 16, 6 : N - 20, 7 : N - 36) ; 8 et plus : l'octet absolu (n - 8),
 *                       ce qui balaie chaque octet des premiers chunks.
 * Sortie : u32 code de l'ouverture ; si 0, par appel :
 *   NEXT   : u32 code, u32 have, u32 code de m12w_page_from_hdr (0xFFFFFFFF si aucune page n'a été annoncée)
 *   BITMAP : u32 code ; 0xFFFFFF01 s'il n'y a pas de page courante ; 0xFFFFFF02 si le bitmap dépasse 16 Mio (le banc ne le joue pas :
 *            les pages réelles passent par le mode `flux`) ; sinon le BLOB du bitmap, qui est rendu MÊME sur un échec : les lignes
 *            lues avant la coupure sont tramées, tout le reste vaut 0 (c'est « l'erreur au bon endroit »)
 *   CHUNKS : u32 code ; 0xFFFFFF03 s'il n'y a pas de bitmap ; sinon le BLOB du tampon de sortie, rendu même sur un échec (ce qui a
 *            été écrit avant le refus du plafond)
 * Un BLOB est : u32 longueur, u32 FNV-1a 64 bits (poids faible puis fort), u32 « octets inclus » (1 si la longueur ne dépasse pas
 * 12 Mio), puis, si inclus, les octets. Le haché sert aux grosses pages : si le haché diffère, c'est un écart.
 *
 * Mode `flux` (pas de lot) : `diff_encode flux <0|1>` lit un flux raster SUR STDIN (m12w_raster_open_fd) et rend, par page, un
 * enregistrement. Il sert au différentiel triple du jeu d'or (pages entières, jusqu'à 40 Mo de raster) :
 *   page jouée : u32 0, u32 code du bitmap, BLOB du bitmap SANS ses octets, u32 code des chunks, BLOB des chunks AVEC ses octets
 *   page refusée par m12w_page_from_hdr : u32 2, u32 code
 *   fin : u32 1, u32 code de m12w_raster_next (0 à la fin propre du flux)
 * Les chunks de `flux` sont écrits avec ECONOMODE = l'argument (0 ou 1) et le plafond standard.
 *
 * Corpus : un PLAN écrit à la main (les pages des tests/unit, toutes les largeurs de 13 à 40 et les frontières de 4 en 4 / de 64 en 64,
 * toutes les hauteurs autour de la période de 12 et des bandes de 128, les valeurs de gris, les flux coupés à l'octet près, le RLE,
 * deux et trois pages, du bruit qui donne deux et trois BID, le balayage du plafond de sortie sur chaque octet des premiers chunks),
 * puis un tirage à graine fixe : des pages tirées au hasard (rasgen.h, l'écrivain de référence), mutées avec les mêmes fonctions
 * que tests/fuzz/fuzz_raster.c (fuzz.h, D15) et jouées sous un script. */
#include <unistd.h>

#define FZ_RASTER_GEN /* tweak_field, reshape_pages, coupures : tests/fuzz/fuzz.h (D15), une seule copie */
#include "diff.h"
#include "encode.h"
#include "rasgen.h"

enum { OP_NEXT = 0, OP_BITMAP = 1, OP_CHUNKS = 2 };
enum { SRC_MEM = 0, SRC_CHUNK = 1 };

#define C_AUCUNE_PAGE 0xFFFFFF01u
#define C_TROP_GROS 0xFFFFFF02u
#define C_PAS_DE_BITMAP 0xFFFFFF03u
#define AUCUNE 0xFFFFFFFFu
#define BLOB_MAX (12u << 20)
#define BITMAP_LOT_MAX ((size_t)16u << 20)
#define NOPS_MAX (1u << 16)

/* ---- l'oracle ---- */

static uint64_t fnv64(const uint8_t *p, size_t n)
{
    uint64_t h = 0xCBF29CE484222325ull;
    for (size_t i = 0; i < n; i++)
        h = (h ^ p[i]) * 0x100000001B3ull;
    return h;
}

static void put_blob(dbuf *out, const uint8_t *p, size_t n, int avec_octets)
{
    const uint64_t h = fnv64(p, n);
    const int inclus = avec_octets && n <= BLOB_MAX;
    dbuf_u32(out, (uint32_t)n);
    dbuf_u32(out, (uint32_t)h);
    dbuf_u32(out, (uint32_t)(h >> 32));
    dbuf_u32(out, inclus ? 1u : 0u);
    if (inclus)
        dbuf_put(out, p, n);
}

typedef struct {
    m12w_raster *r;
    int page_ok;
    m12w_page page;
    uint8_t *bitmap;
    int bitmap_ok;
} etat;

static void etat_vider(etat *s)
{
    free(s->bitmap);
    s->bitmap = NULL;
    s->bitmap_ok = 0;
    s->page_ok = 0;
}

static m12w_err jouer_next(etat *s, dbuf *out)
{
    etat_vider(s);
    m12w_hdr h;
    int have = 0;
    memset(&h, 0, sizeof h);
    const m12w_err e = m12w_raster_next(s->r, &h, &have);
    dbuf_u32(out, (uint32_t)e);
    dbuf_u32(out, e == M12W_OK && have ? 1u : 0u);
    if (e != M12W_OK || !have) {
        dbuf_u32(out, AUCUNE);
        return e;
    }
    const char *why = NULL;
    memset(&s->page, 0, sizeof s->page);
    const m12w_err pe = m12w_page_from_hdr(&h, &s->page, &why);
    dbuf_u32(out, (uint32_t)pe);
    s->page_ok = pe == M12W_OK;
    return M12W_OK;
}

/* Le bitmap de la page courante. `lot` : 1 dans le mode par lots (plafond de 16 Mio, octets inclus), 0 en mode flux. */
static m12w_err jouer_bitmap(etat *s, dbuf *out, int lot)
{
    if (!s->page_ok) {
        dbuf_u32(out, C_AUCUNE_PAGE);
        return M12W_OK;
    }
    if (lot && s->page.geom.bitmap_bytes > BITMAP_LOT_MAX) {
        dbuf_u32(out, C_TROP_GROS);
        return M12W_OK;
    }
    free(s->bitmap);
    s->bitmap = malloc(s->page.geom.bitmap_bytes);
    if (s->bitmap == NULL)
        diff_die("mémoire insuffisante pour le bitmap");
    const m12w_err e = m12w_encode_bitmap_from_raster(s->r, &s->page, s->bitmap);
    s->bitmap_ok = 1;
    dbuf_u32(out, (uint32_t)e);
    put_blob(out, s->bitmap, s->page.geom.bitmap_bytes, lot);
    return e;
}

static size_t taille_standard(const etat *s, int econo)
{
    m12w_buf b;
    m12w_buf_init(&b, M12W_PAGE_BUF_MAX);
    (void)m12w_encode_page_chunks(&s->page, econo, s->bitmap, &b);
    const size_t n = b.len;
    m12w_buf_free(&b);
    return n;
}

static void jouer_chunks(const etat *s, uint32_t arg, dbuf *out)
{
    if (!s->bitmap_ok) {
        dbuf_u32(out, C_PAS_DE_BITMAP);
        return;
    }
    const int econo = (int)(arg & 1u);
    const uint32_t sel = arg >> 8;
    size_t max = M12W_PAGE_BUF_MAX;
    if (sel >= 1u && sel <= 7u) {
        static const size_t MOINS[8] = {0, 1, 0, 0, 0, 16, 20, 36};
        const size_t n = taille_standard(s, econo);
        if (sel == 3u)
            max = n + 1u;
        else if (sel == 4u)
            max = n / 2u;
        else
            max = n > MOINS[sel] ? n - MOINS[sel] : 0u;
    } else if (sel >= 8u) {
        max = (size_t)sel - 8u;
    }
    m12w_buf b;
    m12w_buf_init(&b, max);
    const m12w_err e = m12w_encode_page_chunks(&s->page, econo, s->bitmap, &b);
    dbuf_u32(out, (uint32_t)e);
    put_blob(out, b.data != NULL ? b.data : (const uint8_t *)"", b.len, 1);
    m12w_buf_free(&b);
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

    etat s;
    memset(&s, 0, sizeof s);
    m12w_err e;
    switch (mode) {
    case SRC_MEM:
        e = m12w_raster_open_mem(stream, sl, &s.r);
        break;
    case SRC_CHUNK:
        e = m12w_raster_open_mem_chunked(stream, sl, param, &s.r);
        break;
    default:
        diff_die("source de raster inconnue");
        e = M12W_E_ARG;
    }
    dbuf_u32(out, (uint32_t)e);
    if (e == M12W_OK) {
        for (uint32_t i = 0; i < nops; i++) {
            const uint32_t kind = ops[2u * i], arg = ops[2u * i + 1u];
            if (kind == OP_NEXT)
                (void)jouer_next(&s, out);
            else if (kind == OP_BITMAP)
                (void)jouer_bitmap(&s, out, 1);
            else if (kind == OP_CHUNKS)
                jouer_chunks(&s, arg, out);
            else
                diff_die("genre d'appel inconnu");
        }
        etat_vider(&s);
        m12w_raster_close(s.r);
    }
    free(ops);
}

/* ---- le mode flux : un flux raster sur stdin, un enregistrement par page ---- */

static int mode_flux(int econo)
{
    fz_quiet();
    etat s;
    memset(&s, 0, sizeof s);
    m12w_err e = m12w_raster_open_fd(0, NULL, &s.r);
    dbuf rec = {0};
    if (e != M12W_OK) {
        dbuf_u32(&rec, 1);
        dbuf_u32(&rec, (uint32_t)e);
        diff_write_record(stdout, rec.p, rec.len);
        return fflush(stdout) == 0 ? 0 : 2;
    }
    for (;;) {
        dbuf_clear(&rec);
        dbuf tmp = {0};
        e = jouer_next(&s, &tmp);
        dcur t = {tmp.p, tmp.len, 0};
        (void)dcur_u32(&t);
        const uint32_t have = dcur_u32(&t), pe = dcur_u32(&t);
        free(tmp.p);
        if (e != M12W_OK || !have) {
            dbuf_u32(&rec, 1);
            dbuf_u32(&rec, (uint32_t)e);
            diff_write_record(stdout, rec.p, rec.len);
            break;
        }
        if (!s.page_ok) {
            dbuf_u32(&rec, 2);
            dbuf_u32(&rec, pe);
            diff_write_record(stdout, rec.p, rec.len);
            continue;
        }
        dbuf_u32(&rec, 0);
        dbuf bm = {0};
        (void)jouer_bitmap(&s, &bm, 0);
        dbuf_put(&rec, bm.p, bm.len);
        free(bm.p);
        jouer_chunks(&s, (uint32_t)(econo & 1), &rec);
        diff_write_record(stdout, rec.p, rec.len);
    }
    free(rec.p);
    etat_vider(&s);
    m12w_raster_close(s.r);
    return fflush(stdout) == 0 ? 0 : 2;
}

/* ---- les pages d'un cas ---- */

typedef struct {
    unsigned w, h, comp, kind, param;
    unsigned copies, media_pos, media_type, page_w, page_h, res_x, res_y;
} spec;

enum { K_CONST, K_GRAD, K_BARS, K_NOISE, K_TEXT, K_CHECK, K_RAMP, K_FEW, N_KINDS };

static uint32_t mix(uint32_t a, uint32_t b, uint32_t c)
{
    uint32_t h = a * 0x9E3779B1u ^ b * 0x85EBCA77u ^ c * 0xC2B2AE3Du;
    h ^= h >> 15;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12;
    h *= 0x297A2D39u;
    return h ^ (h >> 15);
}

static uint8_t pixel(const rasgen_page *pg, unsigned x, unsigned y)
{
    const unsigned kind = pg->seed & 0xFu, param = pg->seed >> 8;
    switch (kind) {
    case K_CONST:
        return (uint8_t)param;
    case K_GRAD:
        return (uint8_t)(x * 3u + y * 5u + param);
    case K_BARS:
        return (uint8_t)((((x / (1u + (param & 15u))) + (y / (1u + ((param >> 4) & 15u)))) & 1u) ? 0u : 255u);
    case K_NOISE:
        return (uint8_t)(mix(x, y, param) >> 7);
    case K_TEXT: {
        /* des lignes de texte : un blanc de fond, des glyphes sombres de 5 x 7 pixels par cellule de 8 x 14, une cellule sur six vide */
        const unsigned cx = x / 8u, cy = y / 14u, lx = x % 8u, ly = y % 14u;
        if (mix(cx, cy, param) % 6u == 0 || lx >= 5u || ly >= 7u)
            return 255u;
        return (uint8_t)((mix(x, y, param + 1u) >> 9) % 3u == 0 ? 255u : (mix(x, y, param + 2u) >> 8) % 64u);
    }
    case K_CHECK:
        return (uint8_t)(((x + y) & 1u) ? 255u : 0u);
    case K_RAMP:
        return (uint8_t)(x * (1u + (param & 7u)));
    default: /* K_FEW */
        return mix(x, y, param) % 64u == 0 ? (uint8_t)(mix(x, y, param + 3u) >> 8) : (uint8_t)255u;
    }
}

static spec spec_defaut(unsigned w, unsigned h, unsigned comp, unsigned kind, unsigned param)
{
    spec s = {w, h, comp, kind, param, 1, 0, 0, 595, 842, 600, comp == 401u ? 400u : 600u};
    return s;
}

/* Un flux de `n` pages. `compressed` : l'écriture RLE de libcups ; sinon brute (alors hdr_off / page_end disent où sont les
 * en-têtes et les fins de page, pour les mutations de fuzz.h). */
static void make_stream(dbuf *st, const spec *sp, unsigned n, int compressed, size_t *hdr_off, size_t *page_end)
{
    rasgen_page pages[FZ_RAS_MAXPG];
    if (n > FZ_RAS_MAXPG)
        diff_die("trop de pages");
    for (unsigned i = 0; i < n; i++) {
        pages[i] = rasgen_default(sp[i].w, sp[i].h);
        pages[i].compression = sp[i].comp;
        pages[i].res_x = sp[i].res_x;
        pages[i].res_y = sp[i].res_y;
        pages[i].copies = sp[i].copies;
        pages[i].media_position = sp[i].media_pos;
        pages[i].media_type = sp[i].media_type;
        pages[i].page_w = sp[i].page_w;
        pages[i].page_h = sp[i].page_h;
        pages[i].pixel2 = pixel;
        pages[i].seed = sp[i].kind | (sp[i].param << 8);
    }
    rasgen_buf rb = {0};
    if (rasgen_make_mode(&rb, pages, n, compressed ? CUPS_RASTER_WRITE_COMPRESSED : CUPS_RASTER_WRITE) != 0)
        diff_die("rasgen a échoué");
    dbuf_put(st, rb.data, rb.len);
    rasgen_free(&rb);
    size_t off = 4u;
    for (unsigned i = 0; i < n; i++) {
        hdr_off[i] = compressed && i > 0 ? 0 : off;
        off += FZ_RAS_HDR + (size_t)sp[i].w * sp[i].h;
        page_end[i] = compressed ? 0 : off;
    }
}

/* ---- les scripts ---- */

typedef struct {
    uint32_t v[3 * 64];
    unsigned n;
} script;

static void sop(script *s, uint32_t kind, uint32_t arg)
{
    if (s->n * 2u + 2u > sizeof s->v / sizeof s->v[0])
        diff_die("script trop long");
    s->v[2u * s->n] = kind;
    s->v[2u * s->n + 1u] = arg;
    s->n++;
}

static void emit_case(dbuf *in, const uint8_t *stream, size_t len, uint32_t source, uint32_t param, const script *s)
{
    dbuf_champ(in, stream, len);
    dbuf_u32(in, source);
    dbuf_u32(in, param);
    dbuf_u32(in, s->n);
    for (unsigned i = 0; i < s->n; i++) {
        dbuf_u32(in, s->v[2u * i]);
        dbuf_u32(in, s->v[2u * i + 1u]);
    }
}

/* La page courante, jouée en entier : NEXT, BITMAP, CHUNKS sans ECONOMODE puis avec. */
static void sc_page(script *s, uint32_t sel0, uint32_t sel1)
{
    sop(s, OP_NEXT, 0);
    sop(s, OP_BITMAP, 0);
    sop(s, OP_CHUNKS, 0u | (sel0 << 8));
    sop(s, OP_CHUNKS, 1u | (sel1 << 8));
}

/* ---- le plan à la main ---- */

/* Un cas du plan : v[0] largeur, v[1] hauteur, v[2] mode (401/1), v[3] motif, v[4] paramètre du motif, v[5] variante, v[6] extra,
 * v[7] nombre de pages (0 = 1) :
 *   0 le script complet NEXT, BITMAP, CHUNKS(0), CHUNKS(1), par page, puis un NEXT de fin
 *   1 le flux coupé de `extra` octets avant la fin
 *   2 écriture RLE de libcups
 *   3 un plafond de sortie absolu `extra` (l'octet qui refuse), brut
 *   4 un plafond relatif `extra` (1 à 7), brut
 *   5 source par morceaux de `extra` octets
 *   6 BITMAP appelé deux fois (le second ne trouve plus de ligne), puis CHUNKS
 *   7 CHUNKS sans bitmap, puis NEXT, BITMAP sans CHUNKS, CHUNKS */
static diff_plan plan;

static void add(unsigned w, unsigned h, unsigned comp, unsigned kind, unsigned param, unsigned variant, unsigned extra, unsigned npages)
{
    diff_item *it = diff_plan_add(&plan);
    it->v[0] = w;
    it->v[1] = h;
    it->v[2] = comp;
    it->v[3] = kind;
    it->v[4] = param;
    it->v[5] = variant;
    it->v[6] = extra;
    it->v[7] = npages;
}

static void build_plan(void)
{
    if (plan.n != 0)
        return;
    static const unsigned MODES[2] = {401, 1};
    /* les largeurs : de 13 à 40 une à une, puis les frontières de quart d'octet, de bloc de 64 et d'octet de bitmap */
    static const unsigned W1[] = {41, 47, 48, 49, 63, 64, 65, 66, 127, 128, 129, 130, 255, 256, 257, 300, 640};
    for (unsigned m = 0; m < 2; m++)
        for (unsigned h = 1; h <= 13; h += 12)
            for (unsigned w = 13; w <= 40; w++)
                add(w, h, MODES[m], w % 2u ? K_NOISE : K_TEXT, w, 0, 0, 0);
    for (unsigned m = 0; m < 2; m++)
        for (unsigned k = 0; k < sizeof W1 / sizeof W1[0]; k++)
            for (unsigned p = 0; p < 2; p++)
                add(W1[k], 13, MODES[m], p ? K_NOISE : K_GRAD, W1[k], 0, 0, 0);
    /* les hauteurs : la période de 12, les bandes de 128 */
    static const unsigned H1[] = {1, 2, 11, 12, 13, 23, 24, 25, 100, 127, 128, 129, 130, 255, 256, 257, 300};
    for (unsigned m = 0; m < 2; m++)
        for (unsigned k = 0; k < sizeof H1 / sizeof H1[0]; k++) {
            add(40, H1[k], MODES[m], K_GRAD, 3, 0, 0, 0);
            add(100, H1[k], MODES[m], K_NOISE, k, 0, 0, 0);
            add(60, H1[k], MODES[m], K_TEXT, k, 0, 0, 0);
        }
    /* les gris particuliers (la page entière d'un gris : 0, 1, 127, 128, 254, 255) */
    static const unsigned GV[] = {0, 1, 127, 128, 254, 255};
    for (unsigned m = 0; m < 2; m++)
        for (unsigned g = 0; g < sizeof GV / sizeof GV[0]; g++)
            for (unsigned h = 12; h <= 130; h += 118) {
                add(13, h, MODES[m], K_CONST, GV[g], 0, 0, 0);
                add(100, h, MODES[m], K_CONST, GV[g], 0, 0, 0);
                add(640, h, MODES[m], K_CONST, GV[g], 0, 0, 0);
            }
    /* tous les motifs, deux tailles, les deux modes */
    for (unsigned m = 0; m < 2; m++)
        for (unsigned k = 0; k < N_KINDS; k++) {
            add(90, 30, MODES[m], k, 5u + k, 0, 0, 0);
            add(200, 50, MODES[m], k, 9u + k, 0, 0, 0);
        }
    /* le raster qui s'arrête : coupé de 1, 2, w - 1, w, w + 1, 3 w, d'une page entière moins un octet, de l'en-tête */
    static const unsigned CUTS[] = {1, 2, 3, 49, 50, 51, 150, 999, 1000, 1001, 1799, 1800, 1801, 1802, 1803};
    for (unsigned m = 0; m < 2; m++)
        for (unsigned k = 0; k < sizeof CUTS / sizeof CUTS[0]; k++) {
            add(50, 20, MODES[m], K_NOISE, k, 1, CUTS[k], 0);
            add(50, 20, MODES[m], K_NOISE, k, 1, CUTS[k], 2);
        }
    /* le RLE de libcups */
    for (unsigned m = 0; m < 2; m++)
        for (unsigned k = 0; k < N_KINDS; k++)
            add(70, 26, MODES[m], k, 7u + k, 2, 0, 0);
    /* le plafond de sortie : chaque octet des premiers chunks pour la plus petite page, puis une page moyenne */
    for (unsigned m = 0; m < 2; m++) {
        for (unsigned e = 0; e < 320; e++)
            add(13, 1, MODES[m], K_NOISE, 1, 3, e, 0);
        for (unsigned e = 0; e < 460; e += (e < 260u ? 1u : 7u))
            add(40, 30, MODES[m], K_BARS, 0x23, 3, e, 0);
        for (unsigned r = 1; r <= 7; r++) {
            add(13, 1, MODES[m], K_NOISE, 1, 4, r, 0);
            add(100, 30, MODES[m], K_NOISE, 2, 4, r, 0);
            add(300, 40, MODES[m], K_NOISE, 3, 4, r, 0);
            add(700, 400, MODES[m], K_NOISE, 4, 4, r, 0);
        }
    }
    /* un flux livré par morceaux de toutes tailles */
    static const unsigned CH[] = {1, 3, 7, 395, 1796, 4096};
    for (unsigned k = 0; k < sizeof CH / sizeof CH[0]; k++)
        add(60, 30, MODES[k % 2u], K_TEXT, k, 5, CH[k], 0);
    /* les appels dans un autre ordre */
    for (unsigned m = 0; m < 2; m++) {
        add(40, 12, MODES[m], K_NOISE, 2, 6, 0, 0);
        add(40, 12, MODES[m], K_NOISE, 3, 7, 0, 0);
    }
    /* deux et trois pages, de formes différentes (la seconde ne dépend pas de la première) */
    for (unsigned m = 0; m < 2; m++) {
        add(40, 24, MODES[m], K_NOISE, 1, 0, 0, 2);
        add(17, 13, MODES[m], K_TEXT, 2, 0, 0, 2);
        add(64, 12, MODES[m], K_GRAD, 3, 0, 0, 3);
        add(200, 30, MODES[m], K_BARS, 0x31, 0, 0, 3);
        add(40, 24, MODES[m], K_NOISE, 1, 2, 0, 2);
    }
    /* les pages des tests de tests/unit/test_encode.c : 100 x 30 en barres (8 px), 2000 x 1500 d'un gris uni, 50 x 20 noir */
    for (unsigned m = 0; m < 2; m++) {
        add(100, 30, MODES[m], K_BARS, 0x77, 0, 0, 0);
        add(2000, 1500, MODES[m], K_CONST, 0x80, 0, 0, 0);
        add(50, 20, MODES[m], K_CONST, 0, 0, 0, 0);
    }
    /* du bruit assez grand pour plusieurs BID (le bitmap tramé de bruit se compresse peu) */
    for (unsigned m = 0; m < 2; m++) {
        add(700, 400, MODES[m], K_NOISE, 21, 0, 0, 0);
        add(1200, 600, MODES[m], K_NOISE, 22, 0, 0, 0);
    }
}

static void emit_plan(const diff_item *it, dbuf *in)
{
    const unsigned w = it->v[0], h = it->v[1], comp = it->v[2], kind = it->v[3], param = it->v[4], variant = it->v[5], extra = it->v[6];
    const unsigned np = it->v[7] != 0 ? it->v[7] : 1u;
    spec sp[FZ_RAS_MAXPG];
    sp[0] = spec_defaut(w, h, comp, kind, param);
    sp[1] = spec_defaut(w + 7u, h + 5u, comp, (kind + 1u) % N_KINDS, param + 1u);
    sp[2] = spec_defaut(w / 2u + 13u, h / 2u + 1u, comp, (kind + 3u) % N_KINDS, param + 2u);
    sp[1].copies = 3;
    sp[1].media_type = 2;
    sp[2].media_pos = 1;
    sp[2].page_w = 612;
    sp[2].page_h = 792;
    dbuf st = {0};
    size_t ho[FZ_RAS_MAXPG], pe[FZ_RAS_MAXPG];
    make_stream(&st, sp, np, variant == 2, ho, pe);
    script sc = {{0}, 0};
    uint32_t source = SRC_MEM, param_src = 0;
    switch (variant) {
    case 3:
        sop(&sc, OP_NEXT, 0);
        sop(&sc, OP_BITMAP, 0);
        sop(&sc, OP_CHUNKS, (extra + 8u) << 8);
        sop(&sc, OP_CHUNKS, 1u | ((extra + 8u) << 8));
        break;
    case 4:
        sop(&sc, OP_NEXT, 0);
        sop(&sc, OP_BITMAP, 0);
        sop(&sc, OP_CHUNKS, extra << 8);
        sop(&sc, OP_CHUNKS, 1u | (extra << 8));
        break;
    case 6:
        sop(&sc, OP_NEXT, 0);
        sop(&sc, OP_BITMAP, 0);
        sop(&sc, OP_BITMAP, 0);
        sop(&sc, OP_CHUNKS, 0);
        break;
    case 7:
        sop(&sc, OP_NEXT, 0);
        sop(&sc, OP_CHUNKS, 0);
        sop(&sc, OP_NEXT, 0);
        sop(&sc, OP_BITMAP, 0);
        sop(&sc, OP_NEXT, 0);
        sop(&sc, OP_CHUNKS, 1);
        break;
    default:
        for (unsigned p = 0; p < np; p++)
            sc_page(&sc, 0, 0);
        sop(&sc, OP_NEXT, 0);
        break;
    }
    size_t len = st.len;
    if (variant == 1)
        len = extra < len ? len - extra : 0u;
    if (variant == 5) {
        source = SRC_CHUNK;
        param_src = extra;
    }
    emit_case(in, st.p, len, source, param_src, &sc);
    free(st.p);
    (void)ho;
    (void)pe;
}

/* ---- le tirage ---- */

/* Vrai si la mutation a fabriqué une page acceptée dont le bitmap dépasse `max` octets : on rejoue alors la graine intacte, pour
 * que le tirage ne passe pas son temps à tramer et encoder des pages de 8 Mo dont le raster est de toute façon coupé. */
static int page_trop_grosse(const uint8_t *buf, size_t len, size_t max)
{
    m12w_raster *r = NULL;
    if (m12w_raster_open_mem(buf, len, &r) != M12W_OK)
        return 0;
    int trop = 0;
    for (unsigned guard = 0; guard < 64u && !trop; guard++) {
        m12w_hdr h;
        int have = 0;
        if (m12w_raster_next(r, &h, &have) != M12W_OK || !have)
            break;
        m12w_page pg;
        const char *why = NULL;
        if (m12w_page_from_hdr(&h, &pg, &why) == M12W_OK && pg.geom.bitmap_bytes > max)
            trop = 1;
    }
    m12w_raster_close(r);
    return trop;
}

static unsigned tirer_dim(fz_rng *r, int largeur)
{
    const uint32_t x = fz_below(r, 100);
    if (largeur)
        return x < 45 ? 13u + fz_below(r, 58u) : x < 85 ? 70u + fz_below(r, 190u) : x < 97 ? 260u + fz_below(r, 440u) : 13u + fz_below(r, 700u);
    return x < 50 ? 1u + fz_below(r, 40u) : x < 80 ? 1u + fz_below(r, 140u) : x < 95 ? 11u + fz_below(r, 3u) + 12u * fz_below(r, 12u) : 120u + fz_below(r, 140u);
}

static void cas(uint64_t idx, uint64_t seed, dbuf *in)
{
    build_plan();
    if (idx < plan.n) {
        emit_plan(&plan.p[idx], in);
        return;
    }
    enum { CAPA = 1 << 21 };
    static uint8_t buf[CAPA];
    fz_rng r;
    fz_seed_case(&r, seed, idx);
    const unsigned np = fz_chance(&r, 70) ? 1u : 2u + fz_below(&r, FZ_RAS_MAXPG - 1u);
    spec sp[FZ_RAS_MAXPG];
    static const unsigned PW[] = {595, 842, 612, 792, 420, 297, 1008, 300};
    for (unsigned i = 0; i < np; i++) {
        const unsigned comp = fz_chance(&r, 50) ? 401u : 1u;
        sp[i] = spec_defaut(tirer_dim(&r, 1), tirer_dim(&r, 0), comp, fz_below(&r, N_KINDS), (unsigned)(fz_next(&r) & 0xFFFFFFu));
        sp[i].copies = 1u + fz_below(&r, 5u);
        sp[i].media_pos = fz_below(&r, 5u);
        sp[i].media_type = fz_below(&r, 8u);
        sp[i].page_w = PW[fz_below(&r, (uint32_t)(sizeof PW / sizeof PW[0]))];
        sp[i].page_h = PW[fz_below(&r, (uint32_t)(sizeof PW / sizeof PW[0]))];
        sp[i].res_x = fz_chance(&r, 85) ? 600u : fz_below(&r, 1300u);
        if (comp == 1u)
            sp[i].res_y = fz_chance(&r, 85) ? 600u : fz_below(&r, 1300u);
    }
    const int compressed = fz_chance(&r, 15);
    dbuf st = {0};
    size_t ho[FZ_RAS_MAXPG], pe[FZ_RAS_MAXPG];
    make_stream(&st, sp, np, compressed, ho, pe);
    if (st.len > CAPA / 2u)
        diff_die("flux de graine trop grand");
    size_t len = st.len;
    memcpy(buf, st.p, len);
    static const char *const no_dict[1] = {""};
    const int raw = !compressed;
    const uint32_t how = fz_below(&r, 100);
    if (how < 55) {
        /* la graine intacte */
    } else if (how < 70) {
        const unsigned times = 1u + fz_below(&r, 2);
        for (unsigned i = 0; i < times; i++)
            fz_ras_tweak_field(&r, raw, np, ho, buf, len);
    } else if (how < 75) {
        fz_mutate(&r, buf, &len, CAPA, no_dict, 0);
    } else if (how < 90) {
        len = fz_ras_cut(&r, raw, np, ho, pe, len);
    } else if (raw) {
        len = fz_ras_reshape_pages(&r, st.p, np, ho, pe, buf, CAPA);
        if (fz_chance(&r, 30))
            fz_ras_tweak_field(&r, raw, np, ho, buf, len);
    }
    if (page_trop_grosse(buf, len, (size_t)1u << 20)) {
        len = st.len;
        memcpy(buf, st.p, len);
    }
    uint32_t source = SRC_MEM, param = 0;
    const uint32_t sd = fz_below(&r, 100);
    if (sd >= 60) {
        source = SRC_CHUNK;
        param = (uint32_t)FZ_RAS_CHUNKS[fz_below(&r, (uint32_t)FZ_RAS_NCHUNKS)];
    }
    fz_rng rs;
    fz_seed_case(&rs, seed ^ 0x5CA1AB1E5CA1AB1Eull, idx);
    script sc = {{0}, 0};
    /* un flux abîmé n'a plus de pages utiles après la première ou la deuxième : on ne rejoue pas des appels qui rendent la même faute */
    const unsigned calls = how < 55 ? np : (np < 2u ? np : 1u + fz_below(&rs, 2u));
    for (unsigned p = 0; p < calls; p++) {
        sop(&sc, OP_NEXT, 0);
        if (fz_chance(&rs, 8))
            sop(&sc, OP_CHUNKS, (uint32_t)fz_below(&rs, 2u)); /* sans bitmap, ou avec celui d'avant */
        if (!fz_chance(&rs, 5)) {
            sop(&sc, OP_BITMAP, 0);
            if (fz_chance(&rs, 8))
                sop(&sc, OP_BITMAP, 0);
        }
        const unsigned nch = fz_chance(&rs, 85) ? 1u + fz_below(&rs, 2u) : 0u;
        for (unsigned c = 0; c < nch; c++) {
            const uint32_t k = fz_below(&rs, 100);
            const uint32_t sel = k < 78 ? 0u : k < 90 ? 1u + fz_below(&rs, 7u) : 8u + fz_below(&rs, 300u);
            sop(&sc, OP_CHUNKS, fz_below(&rs, 2u) | (sel << 8));
        }
    }
    sop(&sc, OP_NEXT, 0);
    emit_case(in, buf, len, source, param, &sc);
    free(st.p);
}

int main(int argc, char **argv)
{
    if (argc == 3 && strcmp(argv[1], "flux") == 0)
        return mode_flux(atoi(argv[2]) != 0);
    static const diff_module m = {"encode", oracle, cas};
    return diff_main(argc, argv, &m);
}
