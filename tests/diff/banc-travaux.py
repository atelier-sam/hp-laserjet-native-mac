#!/usr/bin/env python3
"""banc-travaux : fabrique les travaux ALÉATOIRES du banc différentiel (tools/banc-differentiel.py) au format du jeu d'or, pour que
`cargo xtask differentiel travail` les rejoue contre le binaire C ET contre le Rust.

POURQUOI un script à part et non une copie : le tirage des cas (formats, motifs, copies, options, recto-verso manuel) est CELUI du
banc, avec sa graine ; le réécrire ici ferait deux tirages qui divergent au premier ajout. Ce script ne fait que CHARGER ce fichier
(il n'est pas importable par son nom, un trait d'union y est), appeler `cas_aleatoire` et `fabriquer`, et écrire le résultat.

Sortie, par cas, dans le dossier donné (même disposition que tests/golden/entrees/<famille>/) :
    <nom>.cmd      nom, options, copies, utilisateur, titre, séparés par des tabulations (la ligne que run-golden.sh lit)
    <nom>.ras.gz   le flux raster CUPS, compressé (gzip -dc le rend ; niveau 1 : la vitesse compte, pas la taille)
Aucune sortie de filtre HP : ce banc compare le Rust au C, pas à HP (HP n'est pas là sur toutes les machines ; le triple de HP est
celui du jeu d'or, gelé).

Usage : banc-travaux.py --sortie DOSSIER [--n 500] [--graine 1] [--premier 0] [--impairs]
        (--premier I : les cas I à I+N-1 du même tirage, pour fabriquer un grand banc par morceaux sans le garder en entier sur le disque)
        (--impairs : N travaux recto-verso manuel à nombre IMPAIR de pages (1, 3 ou 5), que le banc de tools/ ne tire jamais parce que le
         filtre de HP PLANTE dessus (docs/FORMAT-ZJS-M12W.md §6) : leur flux n'est pas gelé, ils ne se comparent qu'au filtre natif ; c'est
         le seul témoin de la page blanche émise en tête)
        (build/genras doit exister : `make build/genras` ; M12W_BUILD change le dossier de build)
Code de sortie : 0 = fait, 78 = environnement incomplet (genras absent)."""
import argparse
import gzip
import importlib.util
import pathlib
import random
import re
import sys

RACINE = pathlib.Path(__file__).resolve().parents[2]


def charger_banc():
    chemin = RACINE / "tools" / "banc-differentiel.py"
    spec = importlib.util.spec_from_file_location("banc_differentiel", chemin)
    if spec is None or spec.loader is None:
        sys.exit(f"banc-travaux : {chemin} ne se charge pas")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def en_recto_verso_impair(cas, graine, i):
    """Le travail `cas` rendu recto-verso manuel avec un nombre IMPAIR de pages. Tiré d'un générateur à part (comme `en_recto_verso` du
    banc), donc stable pour un couple (graine, i)."""
    d = random.Random(f"recto-verso-impair-{graine}-{i}")
    cible = d.choice([1, 3, 3, 5])
    pages = list(cas["pages"])
    while len(pages) < cible:
        modele = pages[d.randrange(len(pages))]
        pages.append(re.sub(r"seed=\d+", f"seed={d.randrange(1 << 16)}", modele))
    options = [o for o in cas["options"].split() if not o.startswith(("sides=", "Duplex="))]
    options.insert(d.randrange(len(options) + 1), d.choice(["sides=two-sided-long-edge", "sides=two-sided-short-edge"]))
    return dict(cas, pages=pages[:cible], options=" ".join(options), nom=cas["nom"].removesuffix("-rv") + "-rvi")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--sortie", required=True, help="dossier où écrire <nom>.cmd et <nom>.ras.gz (créé s'il manque)")
    ap.add_argument("--n", type=int, default=500)
    ap.add_argument("--graine", type=int, default=1)
    ap.add_argument("--premier", type=int, default=0, help="indice du premier cas du tirage (défaut 0)")
    ap.add_argument("--impairs", action="store_true", help="recto-verso manuel à nombre impair de pages (HP plante : non gelé)")
    args = ap.parse_args()
    if args.n < 1:
        sys.exit("banc-travaux : --n doit être >= 1")
    if args.premier < 0:
        sys.exit("banc-travaux : --premier doit être >= 0")
    banc = charger_banc()
    try:
        banc.genras()
    except SystemExit as e:
        print(e, file=sys.stderr)
        return 78
    sortie = pathlib.Path(args.sortie)
    sortie.mkdir(parents=True, exist_ok=True)
    for i in range(args.premier, args.premier + args.n):
        cas = banc.cas_aleatoire(args.graine, i)
        if args.impairs:
            cas = en_recto_verso_impair(cas, args.graine, i)
        nom = cas["nom"]
        champs = [nom, cas["options"], cas["copies"], "sam", cas["titre"]]
        if any("\t" in c or "\n" in c for c in champs):
            sys.exit(f"banc-travaux : le cas {nom} a une tabulation ou un saut de ligne dans un champ")
        ras = banc.fabriquer(cas)
        with open(sortie / f"{nom}.ras.gz", "wb") as brut:
            with gzip.GzipFile(filename="", mode="wb", fileobj=brut, mtime=0, compresslevel=1) as g:
                g.write(ras)
        (sortie / f"{nom}.cmd").write_text("\t".join(champs) + "\n", encoding="utf-8")
    print(f"banc-travaux : {args.n} travaux (graine {args.graine}, cas {args.premier} à {args.premier + args.n - 1}) dans {sortie}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
