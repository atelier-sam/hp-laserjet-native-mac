#!/usr/bin/env python3
"""verifier_universel : ce que le binaire universel (arm64 + x86_64, signé ad hoc) EST, lu dans le fichier et pas cru sur parole.

Contrôles (P3.6c) :
  - `lipo -info` : exactement les deux tranches arm64 et x86_64 ;
  - `otool -arch T -L` : pour chaque tranche, libSystem SEULEMENT (aucune bibliothèque tierce, aucune libc++) ;
  - `otool -arch T -l` : pour chaque tranche, le `LC_BUILD_VERSION` est macOS (plateforme 1) avec `minos` = le plancher D7 (27.0) ;
  - `codesign` : signature AD HOC (`Signature=adhoc`), vérifiable (`--verify --strict`), AUCUNE autorité ni équipe (aucune identité) ;
  - `lipo -detailed_info` : la taille de chaque tranche, pour le rapport.

Ce que ce script NE prouve PAS : que la tranche x86_64 tourne sur un Intel réel (elle est jouée sous Rosetta : « testé sous Rosetta,
pas sur Intel réel », docs/dev/RUST-ARCHITECTURE.md R14), ni qu'elle est signée Developer ID / notarisée (PR-C, geste de Sam).

Usage : verifier_universel.py <binaire universel> [--plancher 27.0] [--rapport FICHIER.txt]
Code de sortie : 0 = tout tient, 1 = au moins un contrôle échoue, 78 = outil Apple absent.
"""
import argparse
import re
import subprocess
import sys

TRANCHES = ("arm64", "x86_64")
PLANCHER_DEFAUT = "27.0"
LIBSYSTEM = "/usr/lib/libSystem.B.dylib"


def lancer(*argv):
    try:
        r = subprocess.run(argv, capture_output=True, text=True, timeout=60, check=False)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise SystemExit(f"verifier_universel : {argv[0]} ne se lance pas ({e})") from None
    return r.returncode, r.stdout, r.stderr


def tranches_de(sortie_lipo_info):
    """`lipo -info` : « Architectures in the fat file: F are: x86_64 arm64 » (épais) ou « Non-fat file: F is architecture: arm64 » (mince)."""
    m = re.search(r"(?:are|is architecture):\s*(.+)$", sortie_lipo_info.strip(), re.M)
    return sorted(m.group(1).split()) if m else []


def dylibs_de(sortie_otool_l_majuscule):
    """Les bibliothèques liées, d'après `otool -L` : les lignes indentées « \\t/chemin (compatibility version …) »."""
    trouvees = []
    for ligne in sortie_otool_l_majuscule.splitlines():
        if ligne[:1] in ("\t", " "):
            m = re.match(r"\s+(\S+)\s+\(compatibility", ligne)
            if m:
                trouvees.append(m.group(1))
    return trouvees


def build_version_de(sortie_otool_l_minuscule):
    """Tous les LC_BUILD_VERSION d'une tranche : [(plateforme, minos, sdk)]."""
    return re.findall(r"cmd LC_BUILD_VERSION\s+cmdsize\s+\d+\s+platform\s+(\d+)\s+minos\s+([\d.]+)\s+sdk\s+([\d.]+)", sortie_otool_l_minuscule)


def signature_de(sortie_codesign):
    """(adhoc ?, identité ou équipe présente ?) d'après `codesign -dvv` (qui écrit sur stderr)."""
    adhoc = bool(re.search(r"^Signature=adhoc$", sortie_codesign, re.M))
    identite = bool(re.search(r"^(Authority|TeamIdentifier=(?!not set))", sortie_codesign, re.M))
    return adhoc, identite


def verifier(binaire, plancher):
    """Rend (lignes de rapport, liste des échecs)."""
    rapport, echecs = [], []

    def note(texte):
        rapport.append(texte)

    code, sortie, _ = lancer("lipo", "-info", binaire)
    tranches = tranches_de(sortie)
    note(f"lipo -info : {sortie.strip()}")
    if code != 0 or tranches != sorted(TRANCHES):
        echecs.append(f"tranches {tranches} au lieu de {sorted(TRANCHES)}")

    _, detail, _ = lancer("lipo", "-detailed_info", binaire)
    for m in re.finditer(r"architecture (\S+)\s+cputype .*?size (\d+)", detail, re.S):
        note(f"tranche {m.group(1)} : {m.group(2)} octets")

    for t in TRANCHES:
        code, sortie, _ = lancer("otool", "-arch", t, "-L", binaire)
        libs = dylibs_de(sortie)
        note(f"otool -arch {t} -L : {', '.join(libs) if libs else '(aucune)'}")
        if code != 0 or libs != [LIBSYSTEM]:
            echecs.append(f"{t} : bibliothèques liées {libs}, attendu seulement {LIBSYSTEM}")
        code, sortie, _ = lancer("otool", "-arch", t, "-l", binaire)
        versions = build_version_de(sortie)
        note(f"otool -arch {t} -l : LC_BUILD_VERSION {versions}")
        if code != 0 or len(versions) != 1:
            echecs.append(f"{t} : {len(versions)} LC_BUILD_VERSION, attendu exactement 1")
        else:
            plateforme, minos, _sdk = versions[0]
            if plateforme != "1" or minos != plancher:
                echecs.append(f"{t} : plateforme {plateforme} minos {minos}, attendu macOS (1) minos {plancher}")

    code, _, err = lancer("codesign", "--verify", "--strict", "--verbose=2", binaire)
    note(f"codesign --verify --strict : code {code}")
    if code != 0:
        echecs.append(f"la signature ne se vérifie pas : {err.strip()}")
    _, _, err = lancer("codesign", "-dvv", binaire)
    adhoc, identite = signature_de(err)
    note(f"codesign -dvv : adhoc={adhoc}, identité ou équipe présente={identite}")
    if not adhoc:
        echecs.append("la signature n'est pas ad hoc")
    if identite:
        echecs.append("une identité de signature ou une équipe est présente (seul `codesign -s -` est permis dans cette mission)")
    return rapport, echecs


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("binaire")
    ap.add_argument("--plancher", default=PLANCHER_DEFAUT)
    ap.add_argument("--rapport")
    args = ap.parse_args(argv)
    rapport, echecs = verifier(args.binaire, args.plancher)
    texte = "\n".join(rapport)
    print(texte)
    if args.rapport:
        with open(args.rapport, "w", encoding="utf-8") as f:
            f.write(texte + "\n")
    if echecs:
        print("binaire universel : NE TIENT PAS", *echecs, sep="\n  - ")
        return 1
    print(f"binaire universel : tient (arm64 + x86_64, libSystem seulement, minos {args.plancher} aux deux tranches, signature ad hoc)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
