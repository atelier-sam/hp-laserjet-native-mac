#!/usr/bin/env python3
"""gen-raster-pages : fabrique un raster CUPS (RaS3) de plusieurs pages à partir d'un modèle d'une page.

POURQUOI : le recto-verso manuel ne se mesure que sur un job de N pages DISTINCTES (sinon impossible de voir quelle
page sort à quelle place). Les captures de recto-verso du premier jour n'ont pas gardé leur entrée ; celles-ci en ont
une, gelée avec la sortie HP (tests/golden/).

Usage : gen-raster-pages.py modele.ras sortie.ras fond1,fond2,...
  fond = « m » (pixels du modèle) ou un niveau de gris 0..255 appliqué à toute la page.
"""
import sys


def main(argv: list[str]) -> int:
    if len(argv) != 4:
        sys.stderr.write(__doc__)
        return 64
    modele, sortie, fonds = argv[1], argv[2], argv[3].split(",")
    with open(modele, "rb") as fh:
        raw = fh.read()
    sync, hdr, px = raw[:4], raw[4:1800], raw[1800:]
    if sync != b"3SaR":
        sys.stderr.write("gen-raster-pages: modèle RaS3 petit-boutiste (3SaR) attendu\n")
        return 65
    sortie_octets = bytearray(sync)
    for f in fonds:
        if f == "m":
            page = px
        else:
            niveau = int(f)
            if not 0 <= niveau <= 255:
                sys.stderr.write("gen-raster-pages: niveau hors 0..255 : %s\n" % f)
                return 65
            page = bytes([niveau]) * len(px)
        sortie_octets += hdr + page
    with open(sortie, "wb") as fh:
        fh.write(sortie_octets)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
