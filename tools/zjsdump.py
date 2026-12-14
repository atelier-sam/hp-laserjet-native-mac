#!/usr/bin/env python3
"""zjsdump : décode un flux ZjStream (Zenographics) en texte comparable.

POURQUOI : le filtre HP `rastertozjs` est un binaire x86_64 sans source. Pour le
remplacer on compare, octet par octet, son enveloppe (PJL, chunks, items) avec celle
du filtre natif. Un hexdump ne se compare pas à l'oeil ; ce décodeur sort une ligne
par chunk / item, stable, que `diff` sait lire.

Format (relevé sur la sortie réelle de la M12w, recoupé avec foo2zjs/zjs.h, GPL) :

    <préambule PJL, terminé par "@PJL ENTER LANGUAGE=ZJS\\r\\n">
    "JZJZ"
    chunk* :   u32 BE taille totale (en-tête de 16 octets compris)
               u32 BE type
               u32 BE nombre d'items
               u16 BE octets réservés aux items
               "ZZ"
               contenu : items (12 octets chacun : u32 taille, u16 type, u16 0x0100, u32 valeur)
                         ou octets bruts (BIH, BID)
    <fin PJL : "\\x1b%-12345X@PJL EOJ\\r\\n\\x1b%-12345X">

Usage : zjsdump.py fichier.zjs [--sans-image]   (--sans-image : n'affiche pas les octets BID)
Code retour 2 si le flux est malformé (jamais d'exception muette : un flux faux doit se voir).
"""
import struct
import sys

CHUNK_TYPES = {
    0: "START_DOC", 1: "END_DOC", 2: "START_PAGE", 3: "END_PAGE",
    4: "JBIG_BIH", 5: "JBIG_BID", 6: "END_JBIG", 7: "SIGNATURE",
    8: "RAW_IMAGE", 9: "START_PLANE", 10: "END_PLANE", 11: "2600N_PAUSE", 12: "2600N",
}
ITEM_TYPES = {
    0: "PAGECOUNT", 1: "DMCOLLATE", 2: "DMDUPLEX", 3: "DMPAPER", 4: "DMCOPIES",
    5: "DMDEFAULTSOURCE", 6: "DMMEDIATYPE", 7: "NBIE", 8: "RESOLUTION_X",
    9: "RESOLUTION_Y", 10: "OFFSET_X", 11: "OFFSET_Y", 12: "RASTER_X", 13: "RASTER_Y",
    14: "COLLATE", 15: "QUANTITY", 16: "VIDEO_BPP", 17: "VIDEO_X", 18: "VIDEO_Y",
    19: "INTERLACE", 20: "PLANE", 21: "PALETTE", 22: "RET", 23: "ECONOMODE",
}
PJL_END = b"@PJL ENTER LANGUAGE=ZJS\r\n"
SIGNATURE = b"JZJZ"


class ZjsError(Exception):
    """Flux ZjStream malformé : message avec l'offset fautif."""


def _u32(b, o):
    return struct.unpack_from(">I", b, o)[0]


def _u16(b, o):
    return struct.unpack_from(">H", b, o)[0]


def decode(data, sans_image=False):
    """Rend la liste de lignes décrivant `data` ; lève ZjsError si malformé."""
    out = []
    p = data.find(PJL_END)
    if p < 0:
        raise ZjsError("préambule PJL '@PJL ENTER LANGUAGE=ZJS' introuvable")
    pjl_debut = data[:p + len(PJL_END)]
    for ligne in pjl_debut.replace(b"\x1b", b"<ESC>").split(b"\r\n"):
        if ligne:
            out.append("PJL  " + ligne.decode("latin1"))
    o = p + len(PJL_END)
    if data[o:o + 4] != SIGNATURE:
        raise ZjsError("signature JZJZ attendue à l'offset %d" % o)
    o += 4
    while o < len(data):
        if data[o:o + 1] == b"\x1b":  # fin de flux : retour PJL
            break
        if o + 16 > len(data):
            raise ZjsError("en-tête de chunk tronqué à l'offset %d" % o)
        taille, typ, nitems, rsvd, sig = struct.unpack_from(">IIIH2s", data, o)
        if sig != b"ZZ":
            raise ZjsError("signature ZZ attendue à l'offset %d" % (o + 14))
        if taille < 16 or o + taille > len(data):
            raise ZjsError("taille de chunk %d invalide à l'offset %d" % (taille, o))
        nom = CHUNK_TYPES.get(typ, "TYPE_%d" % typ)
        out.append("CHUNK %-11s taille=%d items=%d rsvd=%d" % (nom, taille, nitems, rsvd))
        corps = data[o + 16:o + taille]
        if nitems:
            if rsvd != nitems * 12 or len(corps) < rsvd:
                raise ZjsError("items incohérents dans %s à l'offset %d" % (nom, o))
            for i in range(nitems):
                isz, ityp, flag, val = struct.unpack_from(">IHHI", corps, i * 12)
                if isz != 12:
                    raise ZjsError("item de taille %d (12 attendus) dans %s" % (isz, nom))
                out.append("  ITEM %-16s 0x%04x flag=0x%04x valeur=%d (0x%x)" % (
                    ITEM_TYPES.get(ityp, "TYPE_0x%x" % ityp), ityp, flag, val, val))
            reste = corps[rsvd:]
            if reste:
                out.append("  EXTRA %d octets : %s" % (len(reste), reste[:32].hex()))
        elif typ == 4:  # JBIG_BIH : en-tête T.82 de 20 octets
            if len(corps) != 20:
                raise ZjsError("BIH de %d octets (20 attendus)" % len(corps))
            dl, d, pl, _r, xd, yd, l0, mx, my, ordre, opts = struct.unpack(">BBBBIIIBBBB", corps)
            out.append("  BIH DL=%d D=%d P=%d XD=%d YD=%d L0=%d MX=%d MY=%d order=0x%02x options=0x%02x" % (
                dl, d, pl, xd, yd, l0, mx, my, ordre, opts))
        elif typ == 5:  # JBIG_BID : données d'image
            if sans_image:
                out.append("  BID %d octets (non affichés)" % len(corps))
            else:
                out.append("  BID %d octets : %s%s" % (len(corps), corps[:48].hex(), "..." if len(corps) > 48 else ""))
        elif corps:
            out.append("  DATA %d octets : %s" % (len(corps), corps[:32].hex()))
        o += taille
    queue = data[o:]
    for ligne in queue.replace(b"\x1b", b"<ESC>").split(b"\r\n"):
        if ligne:
            out.append("PJL  " + ligne.decode("latin1"))
    return out


def main(argv):
    args = [a for a in argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        sys.stderr.write(__doc__)
        return 64
    try:
        with open(args[0], "rb") as f:
            data = f.read()
        for ligne in decode(data, sans_image="--sans-image" in argv):
            print(ligne)
    except (ZjsError, OSError) as e:
        sys.stderr.write("zjsdump: %s\n" % e)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
