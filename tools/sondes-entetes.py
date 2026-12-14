#!/usr/bin/env python3
"""sondes-entetes : modifie UN champ à la fois de l'en-tête d'un raster CUPS, fait passer le
résultat dans le filtre HP d'origine, et affiche ce qui change dans le flux ZjStream.

POURQUOI : le binaire HP n'a pas de source. Pour savoir d'où vient chaque champ du flux
(en-tête raster ? option du PPD ? argument de copies ?) on procède par différences : un
champ qui n'a aucun effet n'a pas besoin d'être imité, un champ qui en a un doit l'être
exactement. Chaque sonde garde sa capture dans captures/hp-sondes/ (rejouable, comparable).

Usage : sondes-entetes.py base.ras dossier_sortie
  base.ras : un vrai raster de cette imprimante (cupsfilter), de préférence petit (A6).
"""
import os
import re
import struct
import subprocess
import sys

ici = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, ici)
import zjsdump  # noqa: E402

# offsets dans cups_page_header2_t (little-endian), cups/raster.h
OFF = {
    "Collate": 264, "Duplex": 272, "HWResX": 276, "HWResY": 280, "ImagingBBox0": 284, "ImagingBBox1": 288,
    "ImagingBBox2": 292, "ImagingBBox3": 296, "Margins0": 312, "Margins1": 316, "ManualFeed": 320,
    "MediaPosition": 324, "MediaWeight": 328, "MirrorPrint": 332, "NegativePrint": 336, "NumCopies": 340,
    "Orientation": 344, "OutputFaceUp": 348, "PageSizeW": 352, "PageSizeH": 356, "TraySwitch": 364,
    "Tumble": 368, "cupsWidth": 372, "cupsHeight": 376, "cupsMediaType": 380, "cupsBitsPerColor": 384,
    "cupsBitsPerPixel": 388, "cupsBytesPerLine": 392, "cupsColorOrder": 396, "cupsColorSpace": 400,
    "cupsCompression": 404, "cupsRowCount": 408, "cupsRowFeed": 412, "cupsRowStep": 416,
    "cupsNumColors": 420, "cupsPageSizeW": 428, "cupsPageSizeH": 432,
}


def charger(chemin):
    raw = open(chemin, "rb").read()
    return bytearray(raw[:1800]), raw[1800:]


def u32(h, nom):
    return struct.unpack_from("<I", h, 4 + OFF[nom])[0]


def poser(h, nom, val):
    # les champs cupsPageSize sont des float, tous les autres des entiers 32 bits
    struct.pack_into("<f" if isinstance(val, float) else "<I", h, 4 + OFF[nom], val)


def resume(zjs):
    """Dictionnaire {champ: valeur} du flux + empreinte de l'image."""
    lignes = zjsdump.decode(open(zjs, "rb").read(), sans_image=True)
    d = {}
    for l in lignes:
        m = re.match(r"\s+ITEM (\S+)\s+0x\w+ flag=\S+ valeur=(\d+)", l)
        if m:
            d[m.group(1)] = int(m.group(2))
        m = re.match(r"\s+BIH .*XD=(\d+) YD=(\d+)", l)
        if m:
            d["XD"], d["YD"] = int(m.group(1)), int(m.group(2))
        m = re.match(r"PJL\s+@PJL SET (\w+) = (\w+)", l)
        if m:
            d[m.group(1)] = m.group(2)
    return d


def jouer(nom, h, pixels, options, copies, sortie):
    ras = os.path.join(sortie, nom + ".ras")
    open(ras, "wb").write(bytes(h) + pixels)
    zjs = os.path.join(sortie, nom + ".zjs")
    r = subprocess.run([os.path.join(ici, "capture-hp.sh"), zjs, ras, options, str(copies)],
                       capture_output=True, text=True)
    os.remove(ras)  # volumineux, reconstructible depuis la base et la sonde
    if r.returncode != 0:
        return None
    for ext in (".err",):
        p = os.path.join(sortie, nom + ext)
        if os.path.exists(p):
            os.remove(p)
    return resume(zjs)


def main(argv):
    if len(argv) not in (3, 4):
        sys.stderr.write(__doc__)
        return 64
    base, sortie = argv[1], argv[2]
    os.makedirs(sortie, exist_ok=True)
    h0, px0 = charger(base)
    w, hh = u32(h0, "cupsWidth"), u32(h0, "cupsHeight")
    ref = jouer("base", h0, px0, "PageSize=A6", 1, sortie)
    print("base : %dx%d" % (w, hh), {k: v for k, v in ref.items() if k in ("DMPAPER", "DMCOPIES", "DMDEFAULTSOURCE", "RASTER_X", "RASTER_Y", "VIDEO_X", "VIDEO_Y", "XD", "YD")})

    def sonde(nom, champs=None, options="PageSize=A6", copies=1, pixels=None, hdr=None):
        h = bytearray(hdr if hdr is not None else h0)
        for k, v in (champs or {}).items():
            poser(h, k, v)
        res = jouer(nom, h, pixels if pixels is not None else px0, options, copies, sortie)
        if res is None:
            print("%-34s ÉCHEC du filtre" % nom)
            return
        diff = {k: (ref.get(k), res.get(k)) for k in set(ref) | set(res) if ref.get(k) != res.get(k)}
        print("%-34s %s" % (nom, diff if diff else "aucun changement"))

    if len(argv) == 4 and argv[3] == "lot3":
        return lot3(sonde)
    if len(argv) == 4 and argv[3] in ("lot2", "lot2-fin"):
        return lot2(sonde, h0, px0, w, hh, ref, seulement_fin=argv[3] == "lot2-fin")
    # 1. d'où viennent les copies, la source papier, le format ?
    for v in (0, 1, 2, 3, 5):
        sonde("MediaPosition=%d" % v, {"MediaPosition": v})
    sonde("NumCopies=3(en-tete)", {"NumCopies": 3})
    sonde("copies-argv=3", copies=3)
    sonde("NumCopies=2+argv=3", {"NumCopies": 2}, copies=3)
    sonde("ManualFeed=1", {"ManualFeed": 1})
    sonde("option-PageSize=Letter", options="PageSize=Letter")
    sonde("sans-option", options="")
    sonde("option-Custom.200x300", options="PageSize=Custom.200x300")
    sonde("entete-PageSize=Letter", {"PageSizeW": 612, "PageSizeH": 792})
    sonde("entete-PageSize=A4", {"PageSizeW": 595, "PageSizeH": 842})
    sonde("entete-PageSize=500x500", {"PageSizeW": 500, "PageSizeH": 500})
    # 2. champs « décoratifs » : ont-ils un effet ?
    sonde("Duplex=1", {"Duplex": 1})
    sonde("Duplex=1+Tumble=1", {"Duplex": 1, "Tumble": 1})
    sonde("Collate=1", {"Collate": 1})
    sonde("Orientation=1", {"Orientation": 1})
    sonde("Orientation=3", {"Orientation": 3})
    sonde("MirrorPrint=1", {"MirrorPrint": 1})
    sonde("NegativePrint=1", {"NegativePrint": 1})
    sonde("MediaWeight=100", {"MediaWeight": 100})
    sonde("HWRes=300x300", {"HWResX": 300, "HWResY": 300})
    sonde("HWRes=1200x1200", {"HWResX": 1200, "HWResY": 1200})
    sonde("Margins=0", {"Margins0": 0, "Margins1": 0})
    sonde("ImagingBBox=0", {"ImagingBBox0": 0, "ImagingBBox1": 0, "ImagingBBox2": 0, "ImagingBBox3": 0})
    sonde("OutputFaceUp=1", {"OutputFaceUp": 1})
    sonde("TraySwitch=1", {"TraySwitch": 1})
    # 3. règle d'arrondi des dimensions : pages blanches de tailles voulues (en-tête mis à jour)
    blanc = lambda W, H: b"\xff" * (W * H)  # noqa: E731
    for (W, H) in ((2275, 3300), (2275, 3301), (2275, 3311), (2275, 3312), (2275, 3313), (2276, 3300), (2281, 3300),
                   (2283, 3300), (2288, 3300), (2300, 3300), (2304, 3300), (2305, 3300), (1000, 1000), (13, 7), (1, 1),
                   (2275, 24), (2275, 25)):
        sonde("dim-%dx%d" % (W, H), {"cupsWidth": W, "cupsHeight": H, "cupsBytesPerLine": W, "cupsRowCount": 0},
              pixels=blanc(W, H))
    return 0


def degrade(W, H):
    """Page dont chaque ligne vaut un gris croissant : couvre les 256 niveaux (>= 12 lignes par niveau
    pour une page A6) donc distingue une matrice de tramage d'une autre à partir de l'empreinte du BID."""
    import numpy as np
    return np.repeat((np.arange(H) * 256 // H).astype(np.uint8)[:, None], W, axis=1).tobytes()


def lot2(sonde, h0, px0, w, hh, ref, seulement_fin=False):
    """Bords : tolérance de format, copies extrêmes, sources, modes de résolution, job à deux pages.
    `seulement_fin` rejoue f et g seuls (a à e prennent ~3 min et ont déjà été captées)."""
    if not seulement_fin:
        lot2_bords(sonde, w, hh)
    lot2_hors_perimetre(sonde, h0, px0, w, hh)
    return 0


def lot2_bords(sonde, w, hh):
    # a. tolérance de la reconnaissance du format (en points entiers)
    for (a, b) in ((296, 420), (298, 420), (297, 419), (297, 421), (420, 297), (594, 842), (596, 842), (595, 841),
                   (595, 843), (612, 791), (612, 793), (612, 936), (612, 935), (516, 729), (515, 728), (517, 730)):
        sonde("pagesize-%dx%d" % (a, b), {"PageSizeW": a, "PageSizeH": b})
    # b. copies
    for n in (0, 1, 2, 99, 100, 255, 1000, 65536):
        sonde("copies-entete-%d" % n, {"NumCopies": n})
    # c. source papier
    for n in (6, 7, 8, 9, 10, 11, 12, 100):
        sonde("MediaPosition=%d" % n, {"MediaPosition": n})
    # d. support : passe-t-il tel quel ?
    for n in (0, 1, 3, 4, 5, 257, 273, 1000, 65535):
        sonde("cupsMediaType=%d" % n, {"cupsMediaType": n})
    # e. modes de résolution : qui pilote RESOLUTION_Y et la matrice ?
    g = degrade(w, hh)
    for comp in (401, 1, 0, 2, 400, 402, 999):
        sonde("mode-cupsCompression=%d" % comp, {"cupsCompression": comp}, pixels=g)
    for (rx, ry) in ((600, 600), (300, 300), (1200, 600), (600, 1200), (600, 400), (400, 400), (0, 0)):
        for comp in (401, 1):
            sonde("hwres-%dx%d-comp%d" % (rx, ry, comp), {"HWResX": rx, "HWResY": ry, "cupsCompression": comp})


def lot2_hors_perimetre(sonde, h0, px0, w, hh):
    # f. entrées hors périmètre du PPD : comment réagit le filtre HP ? (informatif, pour fixer notre erreur)
    sonde("cupsBitsPerColor=1", {"cupsBitsPerColor": 1, "cupsBitsPerPixel": 1, "cupsBytesPerLine": (w + 7) // 8},
          pixels=b"\xff" * (((w + 7) // 8) * hh))
    sonde("cupsColorSpace=1(RGB)", {"cupsColorSpace": 1, "cupsBitsPerPixel": 24, "cupsBytesPerLine": w * 3, "cupsNumColors": 3},
          pixels=b"\xff" * (w * 3 * hh))
    # g. job à deux pages : un seul START_DOC, une page chacune
    jouer_deux_pages(h0, px0, "deux-pages", "PageSize=A6")


def lot3(sonde):
    """Format tourné, flottant cupsPageSize, valeurs d'options : ce qui reste à fixer avant d'écrire le code."""
    formats = {"Letter": (612, 792), "Legal": (612, 1008), "A4": (595, 842), "Executive": (522, 756),
               "8.5x13": (612, 936), "A5": (420, 595), "A6": (297, 420), "B5JIS": (516, 729),
               "16K195": (553, 765), "16K184": (522, 737), "16K197": (558, 774), "Postcard": (284, 419),
               "DblPostcard": (567, 420), "Env10": (297, 684), "Monarch": (279, 540), "EnvISOB5": (499, 709),
               "EnvC5": (459, 649), "EnvDL": (312, 624)}
    for nom, (a, b) in formats.items():
        sonde("tourne-%s-%dx%d" % (nom, b, a), {"PageSizeW": b, "PageSizeH": a})
    # le flottant cupsPageSize compte-t-il ? (entiers PageSize = A6 dans tous les cas)
    sonde("cupsPageSize-A4-float", {"cupsPageSizeW": 595.0, "cupsPageSizeH": 842.0})
    sonde("cupsPageSize-Letter-float", {"cupsPageSizeW": 612.0, "cupsPageSizeH": 792.0})
    sonde("cupsPageSize-0", {"cupsPageSizeW": 0.0, "cupsPageSizeH": 0.0})
    # valeurs d'options : bornes, casse, synonymes
    for d in ("0", "1", "5", "6", "7", "9", "10", "-1", "abc", "", "3.5", "03"):
        sonde("pjlDensity=%s" % (d or "vide"), options="PageSize=A6 pjlDensity=%s" % d)
    for j in ("True", "true", "TRUE", "on", "On", "1", "yes", "False", "false", "off", "0", "abc", ""):
        sonde("pjlJamRecovery=%s" % (j or "vide"), options="PageSize=A6 pjlJamRecovery=%s" % j)
    for e in ("True", "true", "TRUE", "on", "1", "yes", "False", "false", "0", "abc", ""):
        sonde("EconoMode=%s" % (e or "vide"), options="PageSize=A6 EconoMode=%s" % e)
    sonde("option-inconnue", options="PageSize=A6 Foo=Bar")
    sonde("options-doublees", options="PageSize=A6 pjlDensity=1 pjlDensity=5")
    sonde("option-booleenne-nue", options="PageSize=A6 EconoMode")
    sonde("option-No-prefixe", options="PageSize=A6 noEconoMode")
    sonde("espaces-multiples", options="PageSize=A6   pjlDensity=4    EconoMode=True")
    sonde("guillemets", options="PageSize=A6 pjlDensity='4'")
    return 0


def jouer_deux_pages(h0, px0, nom, options):
    sortie = os.path.join(ici, "..", "captures", "hp-sondes")
    ras = os.path.join(sortie, nom + ".ras")
    # RaS3 : sync une fois, puis (en-tête + pixels) pour chaque page
    open(ras, "wb").write(b"3SaR" + bytes(h0[4:]) + px0 + bytes(h0[4:]) + px0)
    zjs = os.path.join(sortie, nom + ".zjs")
    r = subprocess.run([os.path.join(ici, "capture-hp.sh"), zjs, ras, options, "1"], capture_output=True, text=True)
    os.remove(ras)
    print("%-34s %s" % (nom, "capture ok" if r.returncode == 0 else "ÉCHEC : " + r.stderr.strip()[:120]))


if __name__ == "__main__":
    sys.exit(main(sys.argv))
