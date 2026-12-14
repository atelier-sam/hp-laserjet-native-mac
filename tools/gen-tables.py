#!/usr/bin/env python3
"""gen-tables : produit src/halftone_tables.{h,c} à partir des tables de seuils mesurées (data/seuils-fastres*.json).

POURQUOI un générateur plutôt que des nombres recopiés dans le C : les seuils sont une MESURE (extraire-seuils.py,
prouvée à 0 bit d'écart sur le filtre HP) ; les recopier à la main laisserait une faute de frappe se faire passer pour
une règle de HP. Le .c généré est commité (le filtre se compile sans Python), et `--verifier` (appelé par
`make check-generated`) échoue si le .c ou le .h dérive des JSON.

Modèle (voir extraire-seuils.py) : pour un pixel gris g (0 = noir) en position (x mod 12, y mod 12),
    niveau = (g < s1) + (g < s2) + (g < s3)       avec s1 >= s2 >= s3 = seuils[y][x]
Les tableaux C sont donc indexés [y][x][3].

Usage : gen-tables.py [--racine <dossier du dépôt>]                    écrit src/halftone_tables.{h,c}
        gen-tables.py --verifier src/halftone_tables.c [--racine …]   compare, code 1 si dérive
"""
import argparse
import json
import os
import sys

MODES_ATTENDUS = (1, 401)          # cupsCompression : 1 = 600x600 (« 1200 »), 401 = 600x400
FICHIERS = ("data/seuils-fastres600.json", "data/seuils-fastres1200.json")
TUILE = 12
ENTETE = "/* GÉNÉRÉ par tools/gen-tables.py depuis data/seuils-fastres*.json : NE PAS ÉDITER (make check-generated). */\n"


class ErreurTable(Exception):
    pass


def lire_table(chemin: str) -> tuple[int, list]:
    with open(chemin, "r", encoding="utf-8") as fh:
        d = json.load(fh)
    for cle in ("mode_cupsCompression", "tuile_largeur", "tuile_hauteur", "seuils"):
        if cle not in d:
            raise ErreurTable(f"{chemin}: clé « {cle} » absente")
    mode = d["mode_cupsCompression"]
    if mode not in MODES_ATTENDUS:
        raise ErreurTable(f"{chemin}: mode_cupsCompression {mode!r} hors {MODES_ATTENDUS}")
    if d["tuile_largeur"] != TUILE or d["tuile_hauteur"] != TUILE:
        raise ErreurTable(f"{chemin}: tuile {d['tuile_largeur']}x{d['tuile_hauteur']} != {TUILE}x{TUILE}")
    s = d["seuils"]
    if not (isinstance(s, list) and len(s) == TUILE):
        raise ErreurTable(f"{chemin}: seuils doit avoir {TUILE} lignes")
    for y, ligne in enumerate(s):
        if not (isinstance(ligne, list) and len(ligne) == TUILE):
            raise ErreurTable(f"{chemin}: ligne {y} doit avoir {TUILE} colonnes")
        for x, cell in enumerate(ligne):
            ok = (isinstance(cell, list) and len(cell) == 3
                  and all(type(v) is int and 0 <= v <= 255 for v in cell))
            if not ok:
                raise ErreurTable(f"{chemin}: seuils[{y}][{x}] = {cell!r} : trois entiers 0..255 attendus")
            if not cell[0] >= cell[1] >= cell[2]:
                raise ErreurTable(f"{chemin}: seuils[{y}][{x}] = {cell!r} : s1 >= s2 >= s3 attendu")
    return mode, s


def charger(racine: str) -> dict:
    tables = {}
    for f in FICHIERS:
        mode, s = lire_table(os.path.join(racine, f))
        if mode in tables:
            raise ErreurTable(f"mode {mode} défini deux fois")
        tables[mode] = s
    if sorted(tables) != sorted(MODES_ATTENDUS):
        raise ErreurTable(f"modes trouvés {sorted(tables)} != attendus {sorted(MODES_ATTENDUS)}")
    return tables


def nom_c(mode: int) -> str:
    return f"m12w_seuils_cc{mode}"


def generer_h() -> str:
    lignes = [ENTETE, "#ifndef M12W_HALFTONE_TABLES_H\n#define M12W_HALFTONE_TABLES_H\n\n#include <stdint.h>\n\n",
              f"#define M12W_TUILE {TUILE}\n\n",
              "/* seuils[y][x][0..2] = s1 >= s2 >= s3 ; niveau = (g < s1) + (g < s2) + (g < s3). Un tableau par\n"
              "   valeur de cupsCompression : 401 = mode 600x400, 1 = mode 600x600 (« 1200 »). */\n"]
    for mode in sorted(MODES_ATTENDUS):
        lignes.append(f"extern const uint8_t {nom_c(mode)}[M12W_TUILE][M12W_TUILE][3];\n")
    lignes.append("\n#endif\n")
    return "".join(lignes)


def generer_c(tables: dict) -> str:
    out = [ENTETE, '#include "halftone_tables.h"\n']
    for mode in sorted(tables):
        out.append(f"\nconst uint8_t {nom_c(mode)}[M12W_TUILE][M12W_TUILE][3] = {{\n")
        for ligne in tables[mode]:
            out.append("    {" + ", ".join("{%d, %d, %d}" % tuple(c) for c in ligne) + "},\n")
        out.append("};\n")
    return "".join(out)


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--racine", default=os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")))
    ap.add_argument("--verifier", metavar="HALFTONE_TABLES_C")
    a = ap.parse_args(argv[1:])
    try:
        tables = charger(a.racine)
    except (ErreurTable, OSError, ValueError) as e:
        sys.stderr.write(f"gen-tables: {e}\n")
        return 65
    voulu_c, voulu_h = generer_c(tables), generer_h()
    if a.verifier:
        chemin_c = a.verifier if os.path.isabs(a.verifier) else os.path.join(a.racine, a.verifier)
        chemin_h = os.path.splitext(chemin_c)[0] + ".h"
        ko = 0
        for chemin, voulu in ((chemin_c, voulu_c), (chemin_h, voulu_h)):
            try:
                with open(chemin, "r", encoding="utf-8") as fh:
                    present = fh.read()
            except OSError as e:
                sys.stderr.write(f"gen-tables: {chemin}: {e.strerror}\n")
                ko += 1
                continue
            if present != voulu:
                sys.stderr.write(f"gen-tables: {chemin} dérive de data/*.json ; relancer tools/gen-tables.py\n")
                ko += 1
        if ko == 0:
            print("check-generated: tables de tramage conformes aux JSON")
        return 1 if ko else 0
    for nom, contenu in (("halftone_tables.c", voulu_c), ("halftone_tables.h", voulu_h)):
        os.makedirs(os.path.join(a.racine, "src"), exist_ok=True)
        with open(os.path.join(a.racine, "src", nom), "w", encoding="utf-8", newline="\n") as fh:
            fh.write(contenu)
    print("gen-tables: src/halftone_tables.{h,c} écrits")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
