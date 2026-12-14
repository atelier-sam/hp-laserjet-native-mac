#!/usr/bin/env python3
"""extraire-seuils : retrouve la matrice de tramage du filtre HP à partir d'une capture
faite sur le raster à 256 bandes (gen-raster-gris.py), puis PROUVE qu'elle suffit.

MODÈLE (mesuré le 23/10/2026 sur la M12w, mode 600x400) : chaque pixel d'entrée (gris 8 bits,
0 = noir) devient un niveau v de 0 à 3, écrit sur 2 bits (VIDEO_BPP = 2, RASTER_X = 2 x VIDEO_X) :
    v = (g < s1) + (g < s2) + (g < s3)       avec s1 >= s2 >= s3 propres à la position
        (x mod TW, y mod TH) dans une tuile TW x TH. La courbe de tonalité de HP est ABSORBÉE
dans les seuils : on n'a donc pas à la connaître séparément.

PREUVE : la prédiction est comparée bit à bit à l'image JBIG décodée de la capture, sur toute
la page. Un seul bit d'écart => échec (code 3). Une matrice qui « ressemble » ne suffit pas.

Prérequis : numpy, `jbgtopbm` (brew install jbigkit) ; ce sont des outils de DÉVELOPPEMENT,
le filtre livré n'en dépend pas.

Usage : extraire-seuils.py capture.zjs raster-bandes.ras sortie.json [hauteur_de_bande=24]
"""
import json
import os
import re
import struct
import subprocess
import sys
import tempfile

import numpy as np

ici = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, ici)
import zjs_extraire_jbig  # noqa: E402  (voir le shim en bas de ce fichier)


def decoder_pbm(zjs_octets):
    jbg = zjs_extraire_jbig.extraire(zjs_octets)
    with tempfile.TemporaryDirectory() as d:
        a, b = os.path.join(d, "x.jbg"), os.path.join(d, "x.pbm")
        open(a, "wb").write(jbg)
        subprocess.run(["jbgtopbm", a, b], check=True, capture_output=True)
        pbm = open(b, "rb").read()
    m = re.match(rb"P4\s+(\d+)\s+(\d+)\s", pbm)
    w, h = int(m.group(1)), int(m.group(2))
    rowb = (w + 7) // 8
    bits = np.unpackbits(np.frombuffer(pbm[m.end():], dtype=np.uint8)[:rowb * h].reshape(h, rowb), axis=1)[:, :w]
    return bits


def lire_raster(chemin):
    raw = open(chemin, "rb").read()
    w, h = struct.unpack_from("<II", raw, 4 + 372)
    comp = struct.unpack_from("<I", raw, 4 + 404)[0]
    img = np.frombuffer(raw, dtype=np.uint8, offset=1800)[:w * h].reshape(h, w)
    return img, comp


def main(argv):
    if len(argv) < 4:
        sys.stderr.write(__doc__)
        return 64
    zjs, ras, sortie = argv[1], argv[2], argv[3]
    bande = int(argv[4]) if len(argv) > 4 else 24
    img, comp = lire_raster(ras)
    H, W = img.shape
    bits = decoder_pbm(open(zjs, "rb").read())
    # niveau v (0..3) relu depuis les paires de bits
    v = (bits[:H, 0:2 * W:2].astype(np.int16) << 1) | bits[:H, 1:2 * W:2]

    # 1. plus petite tuile (TW, TH) sous laquelle CHAQUE bande est strictement périodique
    tuile = None
    for th in (1, 2, 3, 4, 6, 8, 12, 24):
        if bande % th:
            continue
        for tw in (1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48):
            ok = True
            for g in range(256):
                b = v[g * bande:(g + 1) * bande, :]
                if not (np.array_equal(b[:-th, :], b[th:, :]) and np.array_equal(b[:, :-tw], b[:, tw:])):
                    ok = False
                    break
            if ok:
                tuile = (tw, th)
                break
        if tuile:
            break
    if not tuile:
        sys.stderr.write("extraire-seuils: aucune tuile périodique trouvée (le tramage n'est pas une matrice simple)\n")
        return 3
    tw, th = tuile

    # 2. seuils par position : s_k = nombre de niveaux de gris g pour lesquels v >= k
    seuils = np.zeros((th, tw, 3), dtype=int)
    for y in range(th):
        for x in range(tw):
            col = np.array([v[g * bande + y, x] for g in range(256)])
            if np.any(np.diff(col) > 0):
                sys.stderr.write("extraire-seuils: position (%d,%d) non monotone en g\n" % (x, y))
                return 3
            for k in (1, 2, 3):
                seuils[y, x, k - 1] = int((col >= k).sum())

    # 3. PREUVE sur toute la page d'entrée fournie (le raster à bandes), puis sur n'importe quelle
    #    autre page via compare-modele.py
    ty = np.arange(H) % th
    tx = np.arange(W) % tw
    pred = ((img < seuils[ty][:, tx, 0]).astype(np.int16) + (img < seuils[ty][:, tx, 1]) + (img < seuils[ty][:, tx, 2]))
    ecarts = int((pred != v).sum())
    if ecarts:
        sys.stderr.write("extraire-seuils: la matrice ne reproduit PAS la capture (%d pixels différents)\n" % ecarts)
        return 3

    json.dump({"mode_cupsCompression": comp, "tuile_largeur": tw, "tuile_hauteur": th,
               "seuils": seuils.tolist(),
               "preuve": "prédiction == capture sur %dx%d pixels (0 écart)" % (W, H)},
              open(sortie, "w"), indent=1)
    print("ok : tuile %dx%d pixels, mode cupsCompression=%d, preuve %dx%d sans écart -> %s" % (tw, th, comp, W, H, sortie))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
