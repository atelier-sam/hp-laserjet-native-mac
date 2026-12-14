#!/usr/bin/env python3
"""banc-differentiel : le même travail passe dans le filtre HP d'origine (x86_64, sous Rosetta) ET dans rastertom12w ;
les deux flux doivent être identiques à l'octet.

POURQUOI en plus du jeu d'or : le jeu d'or rejoue des cas CHOISIS (documents, options, sondes d'en-tête). Ce banc tire
des cas ALÉATOIRES mais reproductibles (graine) sur ce que le jeu d'or couvre mal : toutes les valeurs de gris à toutes
les positions de la tuile 12x12 (bruit), les largeurs et hauteurs aux frontières (multiples de 4, 12, 128, ±1), les pages
assez lourdes pour que le flux JBIG dépasse 65 536 octets et se découpe en plusieurs BID, des travaux de 1 à 3 pages, des
combinaisons d'options, des formats de papier de la table DMPAPER ou à un point près. Un écart est gardé (--garder) avec
l'entrée, les deux flux et la commande, pour être rejoué.

Sert aussi de chronomètre (--chrono) : temps de bout en bout de HP et du filtre natif sur les mêmes pages.

Usage : banc-differentiel.py [--n 600] [--graine 1] [--jobs 4] [--garder DIR] [--rapport FICHIER.json]
        banc-differentiel.py --chrono [--repetitions 5]
        banc-differentiel.py --geler FAMILLE [--max 50] [--gros 10]   (grave des cas identiques dans le jeu d'or : survit à Rosetta)
Code de sortie : 0 = tout identique, 1 = au moins un écart ou un refus inattendu, 78 = environnement incomplet.
"""
import argparse
import concurrent.futures
import gzip
import json
import os
import pathlib
import random
import re
import statistics
import subprocess
import sys
import tempfile
import threading
import time

RACINE = pathlib.Path(__file__).resolve().parents[1]
HP = os.environ.get("FILTRE_HP", "/Library/Printers/hp/laserjet/M11_M12_M13series/hpRaster.bundle/Contents/MacOS/rastertozjs")
PPD = os.environ.get("PPD_M12W", "/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd")
EPILOGUE = b"\x1b%-12345X@PJL EOJ\r\n\x1b%-12345X"
DELAI = 120

# Formats de la table DMPAPER (droits et tournés), plus des formats HORS table et des quasi-formats à un point près.
TAILLES = [(612, 792), (792, 612), (612, 1008), (595, 842), (842, 595), (522, 756), (612, 936), (420, 595), (595, 420),
           (297, 420), (420, 297), (516, 729), (729, 516), (284, 419), (419, 284), (567, 420), (420, 567), (297, 684),
           (279, 540), (499, 709), (459, 649), (312, 624), (624, 312)]
HORS_TABLE = [(596, 842), (612, 935), (500, 700), (1, 1), (0, 0), (2000, 3000)]
LARGEURS = [13, 14, 15, 16, 17, 24, 31, 32, 33, 63, 64, 65, 100, 127, 128, 129, 200, 255, 256, 257, 300, 383, 384, 385,
            511, 512, 513, 640, 800, 1000, 1023, 1024, 1025]
HAUTEURS = [1, 2, 5, 11, 12, 13, 23, 24, 25, 100, 127, 128, 129, 200, 255, 256, 257, 300, 383, 384, 385, 500]
MOTIFS = ["noise", "noise", "sparse", "rampx", "rampy", "blocks", "checker", "uni"]


def environnement():
    return {"PATH": "/usr/bin:/bin", "PPD": PPD, "CUPS_SERVERROOT": "/private/etc/cups", "CUPS_DATADIR": "/usr/share/cups",
            "DEVICE_URI": "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=0000000000000000", "PRINTER": "HP_LaserJet_Pro_M12w"}


def genras():
    for b in (os.environ.get("M12W_BUILD", "build"), "build"):
        p = RACINE / b / "genras"
        if p.exists():
            return p
    sys.exit("banc-differentiel : build/genras absent (make build/genras)")


def filtre_natif():
    return RACINE / os.environ.get("M12W_BUILD", "build") / "rastertom12w"


# --------------------------------------------------------------------------------------------------------------------
# Cas

def cas_aleatoire(graine, i):
    """Un travail : (nom, [spec de page], options CUPS, copies argv, titre). Reproductible par (graine, i)."""
    r = random.Random(graine * 1_000_003 + i)
    mode = r.choice([401, 401, 1])
    npages = r.choices([1, 2, 3], [70, 20, 10])[0]
    lourd = r.random() < 0.12  # des pages assez grosses pour découper le flux JBIG en plusieurs BID (> 65 536 octets)
    pleine = i % 100 == 7      # et, tous les cent cas, une pleine page A4 à 600 dpi (la forme réelle d'un travail)
    pages = []
    taille = r.choice(TAILLES) if r.random() < 0.85 else r.choice(HORS_TABLE)
    for k in range(npages):
        if pleine and k == 0:
            w, h = 4758, r.choice([6817, 6816, 6828])
        elif lourd and k == 0:
            w, h = r.choice([1000, 1500, 2000, 2480]), r.choice([700, 1000, 1500])
        else:
            w, h = r.choice(LARGEURS), r.choice(HAUTEURS)
        motif = r.choice(["noise", "blocks", "sparse"]) if (lourd or pleine) and k == 0 else r.choice(MOTIFS)
        spec = f"{w}x{h}:comp={mode},resx=600,resy={600},pw={taille[0]},ph={taille[1]},seed={r.randrange(1 << 16)}"
        if motif == "uni":
            spec += f",fill={r.choice([0, 255, 128, r.randrange(256)])}"
        else:
            spec += f",pattern={motif}"
        spec += f",copies={r.choice([1, 1, 1, 2, 3, 99, 65535, 4294967295])}"
        spec += f",pos={r.choice([0, 0, 0, 1, 2, 3, 4, 5, 6, 7])},mtype={r.choice([0, 0, 1, 2, 5, 10, 14, 20])}"
        spec += f",collate={r.choice([0, 1])}"
        pages.append(spec)
    opts = []
    if r.random() < 0.4:
        opts.append(f"pjlDensity={r.choice([1, 2, 3, 4, 5, 5, 1])}")
    if r.random() < 0.3:
        opts.append(f"pjlJamRecovery={r.choice(['True', 'False', 'true', 'false'])}")
    if r.random() < 0.3:
        opts.append(r.choice(["EconoMode=True", "EconoMode=False", "EconoMode=true", "EconoMode"]))
    if r.random() < 0.15:
        opts.append(r.choice(["MediaType=LabelsPaper", "PageSize=A4", "Resolutions=600x600dpi", "foo=bar", "StraightPath=True",
                              "sides=one-sided", "Duplex=None", "Orientation=3"]))
    if r.random() < 0.05:
        opts.append("pjlDensity=9")  # valeur hors PPD : les deux filtres retombent sur le défaut
    r.shuffle(opts)
    cas = {"nom": f"banc-{graine}-{i:04d}", "pages": pages, "options": " ".join(opts), "copies": str(r.choice([1, 1, 2, 5, 9])),
           "titre": r.choice(["essai", "document.pdf", "Rapport trimestriel 2026", "é à ç € – test", "a" * 70])}
    return en_recto_verso(cas, graine, i)


def en_recto_verso(cas, graine, i):
    """Un travail sur sept devient un recto-verso manuel. Tiré d'un générateur À PART : les travaux recto seul restent ceux
    qui avaient été tirés avant l'ajout du recto-verso (mêmes (graine, i), mêmes octets). Le filtre HP plante pour un nombre
    IMPAIR de pages (docs/FORMAT-ZJS-M12W.md §6) : le banc ne tire que des nombres PAIRS (2, 4, parfois 6), pages de formes
    différentes comprises, ce qui exerce l'ordre pair-inversé / PAUSE / impair sur des pages de tailles et de réglages mêlés."""
    d = random.Random(f"recto-verso-{graine}-{i}")
    if d.random() >= 1 / 7:
        return cas
    cible = d.choice([2, 2, 2, 4, 4, 6])
    pages = list(cas["pages"])
    while len(pages) < cible:
        modele = pages[d.randrange(len(pages))]
        pages.append(re.sub(r"seed=\d+", f"seed={d.randrange(1 << 16)}", modele))
    cas = dict(cas, pages=pages[:cible])
    options = [o for o in cas["options"].split() if not o.startswith(("sides=", "Duplex="))]
    options.insert(d.randrange(len(options) + 1), d.choice(["sides=two-sided-long-edge", "sides=two-sided-short-edge"]))
    cas["options"] = " ".join(options)
    cas["nom"] += "-rv"
    return cas


def fabriquer(cas):
    return subprocess.run([str(genras()), *cas["pages"]], capture_output=True, check=True).stdout


# --------------------------------------------------------------------------------------------------------------------
# Exécution

def lancer(argv, ras, jusqu_a_eoj):
    """Fait tourner un filtre comme cupsd (fd 3 et 4 sur /dev/null). Rend (code, sortie, durée, stderr).
    jusqu_a_eoj : HP ne se termine pas seul (il attend le canal retour) ; on arrête NOTRE processus à l'épilogue.

    Les deux filtres sont servis PAREIL : un fil écrit l'entrée d'un seul write() (le noyau la découpe), le fil principal
    lit la sortie. Pas de communicate() : il écrit l'entrée par morceaux de 512 octets (select.PIPE_BUF) — 63 000 tours
    pour une page A4 de 32 Mo, ~0,1 s de pur bruit de banc qui aurait été mis au compte du filtre natif —, et il ferme
    stdin lui-même, ce qui s'attend pour toujours avec un fil qui y écrit (le banc l'a fait : 4 filtres suspendus)."""
    t0 = time.monotonic()
    with tempfile.TemporaryFile() as err_f:
        p = subprocess.Popen(["/bin/bash", "-c", 'exec "$@" 3</dev/null 4</dev/null', "banc", *argv], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL if jusqu_a_eoj else err_f, env=environnement())

        def nourrir():
            try:
                p.stdin.write(ras)
                p.stdin.close()
            except (BrokenPipeError, ValueError, OSError):
                pass

        threading.Thread(target=nourrir, daemon=True).start()
        sortie = bytearray()
        fin = None
        while time.monotonic() - t0 < DELAI:
            bloc = os.read(p.stdout.fileno(), 1 << 20)
            if not bloc:
                break
            sortie += bloc
            if jusqu_a_eoj and sortie.endswith(EPILOGUE):
                fin = time.monotonic()
                break
        duree = (fin if fin is not None else time.monotonic()) - t0
        if jusqu_a_eoj or p.poll() is None:
            p.kill()  # HP attend le canal retour pour toujours ; un natif encore vivant après la fin de sortie est suspect
        p.wait()
        p.stdout.close()
        if jusqu_a_eoj:
            code = 0 if fin is not None else 1
        else:
            code = p.returncode
        err_f.seek(0)
        erreur = err_f.read().decode("utf-8", "replace")
    return code, bytes(sortie), duree, erreur


def comparer(cas, ras):
    argv = ["1", "sam", cas["titre"], cas["copies"], cas["options"]]
    c_hp, hp, t_hp, _ = lancer([HP, *argv], ras, True)
    c_nat, nat, t_nat, err = lancer([str(filtre_natif()), *argv], ras, False)
    res = {"nom": cas["nom"], "octets_hp": len(hp), "octets_natif": len(nat), "t_hp": t_hp, "t_natif": t_nat}
    if c_hp != 0:
        res["etat"] = "HP_ECHEC"
        res["detail"] = f"HP n'a pas fini (code {c_hp}, {len(hp)} octets)"
    elif c_nat != 0 and not nat:
        res["etat"] = "REFUS"
        res["detail"] = err.strip().splitlines()[-1] if err.strip() else f"code {c_nat}"
    elif nat == hp:
        res["etat"] = "IDENTIQUE"
    else:
        res["etat"] = "ECART"
        n = min(len(hp), len(nat))
        premier = next((k for k in range(n) if hp[k] != nat[k]), n)
        res["detail"] = f"premier octet différent : {premier} (HP {len(hp)} octets, natif {len(nat)}, code {c_nat})"
    res["_hp"], res["_nat"] = hp, nat
    return res


def garder(dossier, cas, ras, res):
    d = pathlib.Path(dossier) / cas["nom"]
    d.mkdir(parents=True, exist_ok=True)
    (d / "entree.ras").write_bytes(ras)
    (d / "hp.zjs").write_bytes(res["_hp"])
    (d / "natif.zjs").write_bytes(res["_nat"])
    (d / "cmd.json").write_text(json.dumps({k: cas[k] for k in ("pages", "options", "copies", "titre")}, ensure_ascii=False, indent=1))


# --------------------------------------------------------------------------------------------------------------------
# Modes

def banc(args):
    cas_liste = [cas_aleatoire(args.graine, i) for i in range(args.n)]
    stats = {}
    ecarts = []
    gelables = []
    debut = time.monotonic()

    def tache(cas):
        ras = fabriquer(cas)
        return cas, ras, comparer(cas, ras)

    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as ex:
        for k, (cas, ras, res) in enumerate(ex.map(tache, cas_liste), 1):
            stats[res["etat"]] = stats.get(res["etat"], 0) + 1
            if res["etat"] != "IDENTIQUE":
                ecarts.append(res)
                print(f"{res['etat']:9} {res['nom']}  {res.get('detail', '')}  options='{cas['options']}' pages={cas['pages']}", flush=True)
                if args.garder:
                    garder(args.garder, cas, ras, res)
            else:
                gelables.append((cas, ras, res))
            if k % 50 == 0:
                print(f"  … {k}/{args.n} ({time.monotonic() - debut:.0f} s)", flush=True)
    identiques = stats.get("IDENTIQUE", 0)
    print(f"banc-differentiel : {identiques}/{args.n} identiques, " + ", ".join(f"{v} {k}" for k, v in sorted(stats.items()) if k != "IDENTIQUE")
          + f"  [{time.monotonic() - debut:.0f} s, graine {args.graine}]")
    octets = sum(r["octets_natif"] for _, _, r in gelables)
    print(f"  {octets / 1e6:.1f} Mo de flux comparés ; dont {sum(1 for _, _, r in gelables if r['octets_natif'] > 65536 + 4000)} cas > 64 Kio")
    if args.rapport:
        pathlib.Path(args.rapport).write_text(json.dumps({"graine": args.graine, "n": args.n, "stats": stats,
                                                          "ecarts": [{k: v for k, v in e.items() if not k.startswith("_")} for e in ecarts]},
                                                         ensure_ascii=False, indent=1))
    if args.geler:
        geler(args, gelables)
    return 0 if identiques == args.n else 1


def geler(args, gelables):
    """Grave dans le jeu d'or des cas IDENTIQUES et petits : entrée gelée + sortie HP. Survit à la disparition de Rosetta."""
    famille = args.geler
    ent = RACINE / "tests" / "golden" / "entrees" / famille
    cap = RACINE / "captures" / f"hp-{famille}"
    ent.mkdir(parents=True, exist_ok=True)
    cap.mkdir(parents=True, exist_ok=True)
    # Échantillon réparti sur toute l'échelle des tailles (pas les plus petits : ils ne seraient que des pages minuscules).
    gelables = [g for g in gelables if g[0]["nom"].endswith(args.nom_finit_par)]
    eligibles = sorted((g for g in gelables if g[2]["octets_hp"] <= args.taille_max), key=lambda x: x[2]["octets_hp"])
    pas = max(1, len(eligibles) // max(1, args.max))
    choisis = eligibles[::pas][:args.max]
    # Et quelques pages lourdes, au-delà de 64 Kio : seules elles exercent le découpage du flux JBIG en plusieurs BID.
    gros = sorted((g for g in gelables if 66000 <= g[2]["octets_hp"] <= args.taille_gros), key=lambda x: x[2]["octets_hp"])
    choisis += gros[::max(1, len(gros) // max(1, args.gros))][:args.gros]
    n = 0
    for cas, ras, res in choisis:
        nom = cas["nom"]
        # Le jeu d'or rejoue avec UN utilisateur et UN titre : on grave ceux du cas, tels que lancés.
        with gzip.GzipFile(filename="", mode="wb", fileobj=open(ent / f"{nom}.ras.gz", "wb"), mtime=0, compresslevel=9) as g:
            g.write(ras)
        (ent / f"{nom}.cmd").write_text(f"{nom}\t{cas['options']}\t{cas['copies']}\tsam\t{cas['titre']}\n")
        (cap / f"{nom}.zjs").write_bytes(res["_hp"])
        n += 1
    print(f"geler : {n} cas gravés dans la famille « {famille} » (tests/golden/entrees/{famille}, captures/hp-{famille})")


def chrono(args):
    """Temps de bout en bout, séquentiel : les pages du jeu d'or « a4-defaut » (entrées gelées) et deux pages lourdes."""
    entrees = []
    for gz in sorted((RACINE / "tests/golden/entrees/a4-defaut").glob("*.ras.gz")):
        champs = gz.with_suffix("").with_suffix(".cmd").read_text().rstrip("\n").split("\t")
        entrees.append((gz.name[:-7], gzip.decompress(gz.read_bytes()), champs[1], champs[2], champs[4] if len(champs) > 4 else "essai"))
    for nom, spec in (("bruit-A4", "4758x6817:comp=401,resy=600,pw=595,ph=842,pattern=noise,seed=1"),
                      ("blocs-A4-1200", "4758x6817:comp=1,pw=595,ph=842,pattern=blocks,seed=2")):
        ras = subprocess.run([str(genras()), spec], capture_output=True, check=True).stdout
        entrees.append((nom, ras, "PageSize=A4", "1", "essai"))
    print(f"{'page':16} {'HP méd.':>8} {'HP p95':>7} {'natif méd.':>10} {'natif p95':>9} {'rapport méd.':>12}  identique")
    tot_hp = tot_nat = 0.0
    pire = 0.0
    for nom, ras, opts, copies, titre in entrees:
        argv = ["1", "sam", titre, copies, opts]
        t_hp, t_nat = [], []
        id_ok = True
        for _ in range(args.repetitions):  # alternés : une dérive de la machine pèse pareil sur les deux
            _, hp, d1, _ = lancer([HP, *argv], ras, True)
            _, nat, d2, _ = lancer([str(filtre_natif()), *argv], ras, False)
            t_hp.append(d1)
            t_nat.append(d2)
            id_ok &= hp == nat
        p95 = lambda v: sorted(v)[int(0.95 * (len(v) - 1))]
        a, b = statistics.median(t_hp), statistics.median(t_nat)
        tot_hp += a
        tot_nat += b
        print(f"{nom:16} {a:8.3f} {p95(t_hp):7.3f} {b:10.3f} {p95(t_nat):9.3f} {a / b:11.1f}x  {'oui' if id_ok else 'NON'}")
    print(f"{'total (médianes)':16} {tot_hp:8.3f} {'':7} {tot_nat:10.3f} {'':9} {tot_hp / tot_nat:11.1f}x")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--n", type=int, default=600)
    ap.add_argument("--graine", type=int, default=1)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--garder")
    ap.add_argument("--rapport")
    ap.add_argument("--chrono", action="store_true")
    ap.add_argument("--repetitions", type=int, default=5)
    ap.add_argument("--geler")
    ap.add_argument("--max", type=int, default=60)
    ap.add_argument("--taille-max", dest="taille_max", type=int, default=60000)
    ap.add_argument("--gros", type=int, default=10, help="avec --geler : pages > 64 Kio ajoutées (multi-BID)")
    ap.add_argument("--nom-finit-par", dest="nom_finit_par", default="", help="avec --geler : ne grave que les cas dont le nom finit ainsi (« -rv » = recto-verso manuel)")
    ap.add_argument("--taille-gros", dest="taille_gros", type=int, default=300000)
    args = ap.parse_args()
    for chemin, nom in ((HP, "filtre HP"), (PPD, "PPD")):
        if not pathlib.Path(chemin).exists():
            print(f"banc-differentiel : {nom} introuvable ({chemin})", file=sys.stderr)
            return 78
    if not filtre_natif().exists():
        print("banc-differentiel : build/rastertom12w absent (make)", file=sys.stderr)
        return 78
    return chrono(args) if args.chrono else banc(args)


if __name__ == "__main__":
    sys.exit(main())
