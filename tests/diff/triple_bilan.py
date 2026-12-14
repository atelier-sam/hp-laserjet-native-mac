#!/usr/bin/env python3
"""triple_bilan : lit les rapports JSON de tools/banc-differentiel.py et dit si le TRIPLE HP = C = Rust tient.

Le banc compare un filtre natif au filtre HP d'origine (x86_64, sous Rosetta), cas par cas. Le triple s'obtient en le jouant
deux fois sur la MÊME graine : une fois avec le C (M12W_BUILD=build), une fois avec le Rust (M12W_BUILD=build/rust). Si les deux
passes sont identiques à HP sur les mêmes n cas, les trois flux sont identiques entre eux (l'égalité est transitive : chaque cas
est le même travail, fabriqué par le MÊME `genras`, donc les mêmes octets d'entrée).

Ce script ne relance rien : il ne fait que LIRE, et refuse un bilan qui ne prouve pas ce qu'il prétend.

Usage : triple_bilan.py bilan  C.json RUST.json [--minimum 600]
        triple_bilan.py temoin TEMOIN.json      (le témoin à octet retourné doit être rouge sur CHAQUE cas)
Code de sortie : 0 = tient, 1 = ne tient pas, 2 = rapport illisible.
"""
import argparse
import json
import sys


def lire(chemin):
    try:
        with open(chemin, encoding="utf-8") as f:
            rapport = json.load(f)
    except (OSError, ValueError) as e:
        raise SystemExit(f"triple_bilan : rapport illisible ({chemin}) : {e}") from None
    for cle in ("graine", "n", "stats", "ecarts"):
        if cle not in rapport:
            raise SystemExit(f"triple_bilan : rapport sans « {cle} » ({chemin})")
    return rapport


def bilan(c, rust, minimum):
    """Rend la liste des raisons pour lesquelles le triple NE tient PAS (vide = il tient)."""
    raisons = []
    if c["graine"] != rust["graine"]:
        raisons.append(f"graines différentes (C {c['graine']}, Rust {rust['graine']}) : ce ne sont pas les mêmes cas")
    if c["n"] != rust["n"]:
        raisons.append(f"nombres de cas différents (C {c['n']}, Rust {rust['n']})")
    for nom, r in (("C", c), ("Rust", rust)):
        if r["n"] < minimum:
            raisons.append(f"{nom} : {r['n']} cas joués, moins que le minimum {minimum}")
        identiques = r["stats"].get("IDENTIQUE", 0)
        if identiques != r["n"]:
            autres = ", ".join(f"{v} {k}" for k, v in sorted(r["stats"].items()) if k != "IDENTIQUE")
            raisons.append(f"{nom} : {identiques}/{r['n']} identiques à HP ({autres or 'compte incohérent'})")
        if r["ecarts"]:
            raisons.append(f"{nom} : {len(r['ecarts'])} écart(s) listé(s), le premier : {r['ecarts'][0].get('nom', '?')}")
    return raisons


def temoin(rapport):
    """Le témoin (un octet retourné dans le flux Rust) doit être vu comme ECART sur chaque cas, et sur rien d'autre."""
    n = rapport["n"]
    if n < 1:
        return ["le témoin n'a joué aucun cas"]
    rouges = rapport["stats"].get("ECART", 0)
    autres = {k: v for k, v in rapport["stats"].items() if k != "ECART"}
    raisons = []
    if rouges != n:
        raisons.append(f"{rouges}/{n} cas rouges seulement : le banc ne voit pas un octet retourné")
    if autres:
        raisons.append(f"états autres que ECART : {autres} (le témoin doit être rouge pour la BONNE raison)")
    return raisons


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sous = ap.add_subparsers(dest="mode", required=True)
    b = sous.add_parser("bilan")
    b.add_argument("c")
    b.add_argument("rust")
    b.add_argument("--minimum", type=int, default=600)
    t = sous.add_parser("temoin")
    t.add_argument("rapport")
    args = ap.parse_args(argv)
    if args.mode == "bilan":
        c, rust = lire(args.c), lire(args.rust)
        raisons = bilan(c, rust, args.minimum)
        if raisons:
            print("triple HP = C = Rust : NE TIENT PAS", *raisons, sep="\n  - ")
            return 1
        print(f"triple HP = C = Rust : {c['n']}/{c['n']} cas identiques aux deux passes, graine {c['graine']} "
              f"(minimum {args.minimum}), aucun écart")
        return 0
    rapport = lire(args.rapport)
    raisons = temoin(rapport)
    if raisons:
        print("témoin du triple : PAS rouge comme attendu", *raisons, sep="\n  - ")
        return 1
    print(f"témoin du triple : rouge comme attendu, {rapport['n']}/{rapport['n']} cas vus comme ECART (un octet retourné côté Rust)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
