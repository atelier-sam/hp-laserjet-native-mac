#!/usr/bin/env python3
"""garde-memoire.py : lance une commande sous un PLAFOND de mémoire (résidente ou en empreinte) et un DÉLAI, et la tue au-delà (D26).

    python3 -I tools/garde-memoire.py [--rapport FICHIER.json] [--intervalle S] LIMITE_MO DELAI_S -- commande [args...]

(LIMITE_MO entier en Mo ; DELAI_S en secondes, décimal permis : un test de délai n'attend pas une seconde entière.)

POURQUOI ce garde existe (docs/dev/RUST-ARCHITECTURE.md, D26) : un test de chantier sans plafond mémoire a fait paniquer le Mac
(51 puis 84 Go résidents, 10/11/2026) et tout ce qui tournait dessus avec lui. Un plafond posé « en pensant à le poser » finit
oublié ; il est donc dans le Makefile (`$(GARDE)`), devant chaque lancement lourd, et un test (`tests/diff/test_garde_memoire.py`)
lit `make -n` pour que la porte rougisse si une ligne cargo/xtask n'a plus le sien.

CE QU'IL FAIT
- La commande tourne dans sa PROPRE session (donc son propre groupe de processus) : le garde ne peut tuer qu'elle et ses
  descendants, jamais un voisin ni lui-même.
- Toutes les `intervalle` secondes (0,25 par défaut), il somme la mémoire de l'ARBRE de la commande : les membres de son groupe ET
  ses descendants par `ppid`. Pour CHAQUE processus il lit DEUX choses et garde la plus grande : la mémoire résidente (RSS, `ps`) et
  l'EMPREINTE physique (`phys_footprint` de `proc_pid_rusage`, libproc), qui compte aussi les pages que macOS a compressées ou
  envoyées au swap. Le RSS seul se laisse tromper : mesuré le 10/11/2026 sur un Mac au swap presque plein, un faux qui tenait
  256 Mo n'avait jamais plus de 39 Mo résidents aux instants de mesure (143 Mo au mieux selon l'essai), son empreinte était de
  260 Mo. Un gourmand que le système comprime ne s'annonce plus que par son empreinte, juste au moment où il fait le plus de
  mal ; le garde ne se fie donc pas au RSS seul. Si libproc est illisible pour un processus, c'est son RSS qui compte (le garde
  voit moins, il ne voit jamais plus mal). Les descendants comptent parce qu'un garde peut en contenir un autre
  (Makefile : un garde global autour de `make`, un garde par ligne dedans) : l'enfant du garde intérieur est dans un AUTRE groupe,
  qu'un décompte « par groupe » seul ne verrait pas, et le plafond global serait alors de façade.
- Au-delà de LIMITE_MO ou de DELAI_S, il envoie SIGKILL à chaque groupe de l'arbre (`killpg`, jamais un `kill` par numéro de
  processus : un numéro se réattribue), puis recommence tant que l'arbre n'est pas vide (un `make` qui fait des petits entre
  l'instantané et le coup).
- Si le garde lui-même reçoit SIGINT, SIGTERM ou SIGHUP, il tue l'arbre avant de sortir : sans cela, la session séparée survivrait
  à Ctrl-C et deviendrait exactement le processus fou qu'on voulait empêcher.
- `ps` aveugle (échec trois fois de suite) : il tue et le dit. Un garde qui ne voit plus ne laisse pas continuer.
- Quand la commande finit d'elle-même, ce qui reste dans son groupe (orphelins) est tué et compté dans le rapport : « aucun
  processus orphelin à la fin » est une propriété mesurée, pas un espoir.

CODES DE SORTIE (distincts selon la raison, pour que la porte et l'humain sachent POURQUOI)
  le code de la commande, tel quel, si elle a fini d'elle-même (tuée par un signal N : 128+N) ;
  97  plafond de mémoire dépassé, arbre tué ;
  98  délai dépassé, arbre tué ;
  99  le garde lui-même : mauvais usage, commande introuvable, `ps` aveugle, arrêt par signal.
  Une commande qui sortirait elle-même avec 97, 98 ou 99 est rendue en 96 (le code réel est dans le rapport, `code_commande`) :
  sans cela sa sortie se confondrait avec une décision du garde.

RAPPORT (--rapport FICHIER.json, écrit à la fin, atomiquement) : commande, limite_mo, delai_s, pic_mo (la lecture COMPARÉE au
plafond : somme, sur l'arbre, de la plus grande des deux lectures de chaque processus), pic_rss_mo (la somme des RSS seuls, qui
était la lecture d'origine de ce garde et reste celle des chiffres des documents antérieurs), duree_s, raison
(`fin` | `memoire` | `delai` | `aveugle` | `signal` | `lancement`), code_commande, code_garde, orphelins_tues.
Une ligne `GARDE: ...` résume la même chose sur stderr (jamais sur stdout : la sortie de la commande reste la sienne).
"""

from __future__ import annotations

import ctypes
import ctypes.util
import json
import os
import signal
import subprocess
import sys
import time

CODE_MEMOIRE = 97
CODE_DELAI = 98
CODE_GARDE = 99
CODE_COMMANDE_RESERVE = 96  # remplace un code de commande qui tomberait sur 97..99
CODES_RESERVES = (CODE_MEMOIRE, CODE_DELAI, CODE_GARDE)

INTERVALLE_DEFAUT_S = 0.25
# `ps` qui échoue ou rend du vide trois fois de suite = garde aveugle (voir l'en-tête).
AVEUGLE_APRES = 3
# Combien de passes de SIGKILL pour vider un arbre qui se reproduit ; chaque passe attend de quoi laisser le noyau terminer.
PASSES_DE_TUERIE = 40
PAUSE_TUERIE_S = 0.02

# `proc_pid_rusage(pid, RUSAGE_INFO_V0, &ru)` (<libproc.h>, <sys/resource.h>) : la disposition de `struct rusage_info_v0` est celle du SDK
# macOS (un uuid de 16 octets puis des u64) ; `ri_phys_footprint` est le 8e des u64.
RUSAGE_INFO_V0 = 0


class RusageV0(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [
        (nom, ctypes.c_uint64)
        for nom in (
            "user_time",
            "system_time",
            "pkg_idle_wkups",
            "interrupt_wkups",
            "pageins",
            "wired_size",
            "resident_size",
            "phys_footprint",
            "proc_start_abstime",
            "proc_exit_abstime",
        )
    ]


def charger_libproc():
    """libproc, ou None (autre système, bibliothèque absente) : le garde retombe alors sur le seul RSS."""
    for nom in (ctypes.util.find_library("proc"), "/usr/lib/libproc.dylib"):
        if not nom:
            continue
        try:
            lib = ctypes.CDLL(nom, use_errno=True)
            lib.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
            lib.proc_pid_rusage.restype = ctypes.c_int
            return lib
        except (OSError, AttributeError):
            continue
    return None


LIBPROC = charger_libproc()


def empreinte_ko(pid: int, lib=LIBPROC) -> int | None:
    """Empreinte physique de `pid` en Ko (pages résidentes + compressées + swapées de lui), ou None si illisible.

    `lib` ne sert qu'aux tests : une fausse libproc, ou None pour « libproc absente ».
    """
    if lib is None:
        return None
    ru = RusageV0()
    try:
        if lib.proc_pid_rusage(pid, RUSAGE_INFO_V0, ctypes.byref(ru)) != 0:
            return None
    except (AttributeError, ctypes.ArgumentError, OSError):
        return None
    return ru.phys_footprint // 1024


def lire_memoire(membres: list[tuple[int, int, int, int]], empreinte=empreinte_ko) -> tuple[int, int]:
    """(Ko résidents, Ko comparés au plafond) de l'arbre : la plus grande des deux lectures de CHAQUE processus, puis la somme."""
    rss_total = 0
    compare_total = 0
    for pid, _ppid, _pgid, rss in membres:
        rss_total += rss
        e = empreinte(pid)
        compare_total += rss if e is None else max(rss, e)
    return rss_total, compare_total


def usage(message: str) -> int:
    print(f"garde-memoire: {message}", file=sys.stderr)
    print(
        "usage : garde-memoire.py [--rapport FICHIER.json] [--intervalle S] LIMITE_MO DELAI_S -- commande [args...]",
        file=sys.stderr,
    )
    return CODE_GARDE


def instantane() -> list[tuple[int, int, int, int]] | None:
    """(pid, ppid, pgid, rss en Ko) de tous les processus VIVANTS, ou None si `ps` échoue.

    Les zombies sont écartés : un SIGKILL ne les atteint plus, leur mémoire est rendue, et les compter ferait croire à la boucle de
    tuerie que l'arbre n'est jamais vide tant que le garde n'a pas fait son `wait` (mesuré : 5 à 12 s perdues par arrêt).
    """
    try:
        r = subprocess.run(
            ["ps", "-axo", "pid=,ppid=,pgid=,rss=,stat="],
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if r.returncode != 0:
        return None
    lignes = []
    for ligne in r.stdout.splitlines():
        champs = ligne.split()
        if len(champs) != 5:
            continue
        if champs[4].startswith("Z"):
            continue
        try:
            pid, ppid, pgid, rss = (int(c) for c in champs[:4])
        except ValueError:
            continue
        lignes.append((pid, ppid, pgid, rss))
    return lignes or None


def arbre(proc: list[tuple[int, int, int, int]], racine: int) -> list[tuple[int, int, int, int]]:
    """Les processus de l'arbre de `racine` : son groupe (pgid == racine) et tous les descendants par ppid, à tout niveau."""
    enfants: dict[int, list[int]] = {}
    par_pid = {}
    for pid, ppid, pgid, rss in proc:
        par_pid[pid] = (pid, ppid, pgid, rss)
        enfants.setdefault(ppid, []).append(pid)
    vus = {racine}
    pile = [racine]
    while pile:
        for e in enfants.get(pile.pop(), []):
            if e not in vus:
                vus.add(e)
                pile.append(e)
    for pid, _, pgid, _ in proc:
        if pgid == racine:
            vus.add(pid)
    return [par_pid[p] for p in vus if p in par_pid]


def tuer_arbre(racine: int, garde_pgid: int) -> int:
    """SIGKILL à chaque groupe de l'arbre jusqu'à ce qu'il soit vide. Rend le nombre de processus vus vivants à la 1re passe.

    Jamais le groupe du garde lui-même (`garde_pgid`) : un descendant qui aurait rejoint ce groupe ne doit pas l'emporter.
    """
    premiers = None
    for _ in range(PASSES_DE_TUERIE):
        proc = instantane()
        if proc is None:
            # Aveugle : au moins le groupe de la racine, qu'on connaît sans `ps`.
            groupes = {racine}
            vivants = None
        else:
            membres = arbre(proc, racine)
            vivants = len(membres)
            groupes = {pgid for _, _, pgid, _ in membres}
            groupes.add(racine)
        groupes.discard(garde_pgid)
        if premiers is None:
            premiers = vivants if vivants is not None else 0
        for g in groupes:
            try:
                os.killpg(g, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
        if vivants == 0:
            break
        time.sleep(PAUSE_TUERIE_S)
    return premiers or 0


def ecrire_rapport(chemin: str, rapport: dict) -> None:
    """Écriture atomique (fichier voisin puis renommage) : un lecteur ne voit jamais un rapport à moitié écrit."""
    tmp = f"{chemin}.{os.getpid()}.tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(rapport, f, ensure_ascii=False, indent=2, sort_keys=True)
        f.write("\n")
    os.replace(tmp, chemin)


def main(argv: list[str]) -> int:
    if "--" not in argv:
        return usage("séparateur « -- » absent")
    i = argv.index("--")
    options, cmd = argv[:i], argv[i + 1 :]
    if not cmd:
        return usage("aucune commande après « -- »")

    rapport_chemin = None
    intervalle = INTERVALLE_DEFAUT_S
    positionnels = []
    k = 0
    while k < len(options):
        o = options[k]
        if o in ("--rapport", "--intervalle"):
            if k + 1 >= len(options):
                return usage(f"{o} attend une valeur")
            if o == "--rapport":
                rapport_chemin = options[k + 1]
            else:
                try:
                    intervalle = float(options[k + 1])
                except ValueError:
                    return usage("--intervalle attend un nombre de secondes")
            k += 2
        else:
            positionnels.append(o)
            k += 1
    if len(positionnels) != 2:
        return usage("LIMITE_MO et DELAI_S attendus avant « -- »")
    try:
        limite_mo, delai_s = int(positionnels[0]), float(positionnels[1])
    except ValueError:
        return usage("LIMITE_MO est un entier, DELAI_S un nombre de secondes")
    if limite_mo <= 0 or delai_s <= 0 or not 0.005 <= intervalle <= 60:
        return usage("LIMITE_MO et DELAI_S > 0, intervalle entre 0,005 et 60 s")

    garde_pgid = os.getpgrp()
    rapport = {
        "commande": cmd,
        "limite_mo": limite_mo,
        "delai_s": delai_s,
        "pic_mo": 0,
        "pic_rss_mo": 0,
        "duree_s": 0.0,
        "raison": "fin",
        "code_commande": None,
        "code_garde": 0,
        "orphelins_tues": 0,
    }
    debut = time.monotonic()

    def finir(code: int, raison: str) -> int:
        rapport["raison"] = raison
        rapport["code_garde"] = code
        rapport["duree_s"] = round(time.monotonic() - debut, 3)
        details = (
            f"rc={rapport['code_commande']} pic_arbre={rapport['pic_mo']} Mo duree={rapport['duree_s']:.1f} s "
            f"(dont résident seul {rapport['pic_rss_mo']} Mo)"
        )
        if raison == "fin":
            print(f"GARDE: {details} sans dépassement (plafond {limite_mo} Mo, délai {delai_s:g} s)", file=sys.stderr, flush=True)
        else:
            print(f"GARDE: ARRÊT [{raison}] {details} (plafond {limite_mo} Mo, délai {delai_s:g} s)", file=sys.stderr, flush=True)
        if rapport_chemin:
            try:
                ecrire_rapport(rapport_chemin, rapport)
            except OSError as e:
                print(f"garde-memoire: rapport illisible à écrire ({e})", file=sys.stderr)
                return CODE_GARDE if code == 0 else code
        return code

    # Les gestionnaires AVANT le lancement : un SIGTERM entre `Popen` et leur pose tuerait le garde et laisserait le groupe vivant.
    arret = {"signal": None}

    def sur_signal(num, _frame):
        arret["signal"] = num

    for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, sur_signal)

    # close_fds=False : la commande garde EXACTEMENT les descripteurs qu'elle aurait eus sans garde (serveur de jetons de make,
    # canal retour du filtre, redirections) ; seul change son groupe.
    try:
        p = subprocess.Popen(cmd, start_new_session=True, close_fds=False)
    except OSError as e:
        print(f"garde-memoire: commande non lancée : {e}", file=sys.stderr)
        return finir(CODE_GARDE, "lancement")

    raison = None
    aveugle = 0
    while p.poll() is None:
        if arret["signal"] is not None:
            raison = "signal"
            break
        proc = instantane()
        if proc is None:
            aveugle += 1
            if aveugle >= AVEUGLE_APRES:
                raison = "aveugle"
                break
        else:
            aveugle = 0
            ko_rss, ko = lire_memoire(arbre(proc, p.pid))
            rapport["pic_rss_mo"] = max(rapport["pic_rss_mo"], ko_rss // 1024)
            rapport["pic_mo"] = max(rapport["pic_mo"], ko // 1024)
            if ko // 1024 > limite_mo:
                raison = "memoire"
                break
        if time.monotonic() - debut > delai_s:
            raison = "delai"
            break
        time.sleep(intervalle)

    if raison is not None:
        rapport["orphelins_tues"] = tuer_arbre(p.pid, garde_pgid)
        try:
            p.wait(timeout=10)
        except subprocess.TimeoutExpired:
            pass
        rapport["code_commande"] = p.returncode
        if raison == "memoire":
            return finir(CODE_MEMOIRE, raison)
        if raison == "delai":
            return finir(CODE_DELAI, raison)
        return finir(CODE_GARDE, raison)

    rc = p.returncode
    rapport["code_commande"] = rc
    # Ce qui survit à la fin du chef dans son groupe est un orphelin : on le tue et on le compte.
    reste = tuer_arbre(p.pid, garde_pgid)
    rapport["orphelins_tues"] = reste
    code = 128 - rc if rc < 0 else rc
    if code in CODES_RESERVES:
        code = CODE_COMMANDE_RESERVE
    # La raison reste `fin` même si le code n'est pas 0 : le garde n'a rien décidé, la commande a fini d'elle-même.
    return finir(code, "fin")


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
