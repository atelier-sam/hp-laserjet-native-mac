#!/usr/bin/env python3
"""zjs-extraire-jbig : sort d'un flux ZjStream le train JBIG1 (BIH + BID concaténés) d'une page.

POURQUOI : `jbgtopbm` (JBIG-KIT) sait relire ce train tel quel, ce qui permet de VOIR l'image
que le filtre a réellement envoyée (et de la comparer pixel à pixel avec celle de notre filtre).

Usage : zjs-extraire-jbig.py flux.zjs sortie.jbg
"""
import struct
import sys


def extraire(data):
    o = data.find(b"JZJZ")
    if o < 0:
        raise ValueError("signature JZJZ introuvable")
    o += 4
    morceaux = []
    while o < len(data) and data[o] != 0x1B:
        taille, typ, _n, _r, sig = struct.unpack_from(">IIIH2s", data, o)
        if sig != b"ZZ" or taille < 16:
            raise ValueError("chunk invalide à l'offset %d" % o)
        if typ in (4, 5):  # BIH puis BID : à la suite, dans l'ordre du flux
            morceaux.append(data[o + 16:o + taille])
        o += taille
    return b"".join(morceaux)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.stderr.write(__doc__)
        sys.exit(64)
    try:
        jbg = extraire(open(sys.argv[1], "rb").read())
    except (ValueError, OSError, struct.error) as e:
        sys.stderr.write("zjs-extraire-jbig: %s\n" % e)
        sys.exit(2)
    open(sys.argv[2], "wb").write(jbg)
