#!/usr/bin/env python3
"""gen-raster-gris : fabrique un raster CUPS (RaS3, gris 8 bits) à bandes uniformes.

POURQUOI : pour retrouver la matrice de seuils et la courbe de tonalité du filtre HP, il faut
lui présenter CHAQUE niveau de gris 0..255, pas les 17 que sort cgpdftoraster (gamma appliqué).
On part de l'en-tête d'un vrai raster de cette imprimante (même format de page, mêmes champs
CUPS) et on remplace seulement les pixels.

Usage : gen-raster-gris.py modele.ras sortie.ras [hauteur_de_bande=24]
  bande n (n=0..255) : lignes [n*h, (n+1)*h) toutes à la valeur n ; le reste en blanc (255).
"""
import struct
import sys

import numpy as np

modele, sortie = sys.argv[1], sys.argv[2]
bande = int(sys.argv[3]) if len(sys.argv) > 3 else 24
raw = open(modele, "rb").read()
sync, hdr = raw[:4], raw[4:1800]
if sync != b"3SaR":
    sys.exit("gen-raster-gris: modèle en RaS3 petit-boutiste (3SaR) attendu")
w, h = struct.unpack_from("<II", hdr, 372)
bpl, bpc = struct.unpack_from("<II", hdr, 392)[0], struct.unpack_from("<I", hdr, 384)[0]
if bpc != 8 or bpl != w:
    sys.exit("gen-raster-gris: gris 8 bits non compressé attendu (bpc=%d bpl=%d w=%d)" % (bpc, bpl, w))
if 256 * bande > h:
    sys.exit("gen-raster-gris: %d bandes de %d lignes > %d lignes de page" % (256, bande, h))
img = np.full((h, w), 255, dtype=np.uint8)
for n in range(256):
    img[n * bande:(n + 1) * bande, :] = n
open(sortie, "wb").write(sync + hdr + img.tobytes())
print("ok %s : %dx%d, 256 bandes de %d lignes" % (sortie, w, h, bande))
