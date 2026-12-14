"""Tests du garde mémoire (tools/garde-memoire.py, D26).

POURQUOI ces tests sont dans la porte : le garde est ce qui empêche un test emballé de refaire paniquer le Mac (51 puis 84 Go
résidents, 10/11/2026). Un garde qui ne tue pas, tue trop tard, tue un voisin ou rend le mauvais code serait pire que pas de
garde, parce qu'on s'y fierait.

RÈGLES de ce fichier (feedback « un test sans plafond mémoire »)
- Chaque faux processus gourmand a un PLAFOND DUR PROPRE (`plafond_dur_mo`) : s'il n'est pas tué par le garde, il s'arrête de
  lui-même et sort avec 3, ce qui fait échouer le test net. Aucun test ne peut donc grossir sans borne, même si le garde est cassé.
- Chaque lancement de processus a un délai dur NOMME (`BORNE_DURE_S`) : un test qui pend échoue, il ne bloque pas la porte.
- Seuls les processus lancés ici sont tués, par leur numéro exact (`proc.kill()`), jamais par un motif de nom.
"""

import importlib.util
import json
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

RACINE = Path(__file__).resolve().parents[2]
GARDE = RACINE / "tools" / "garde-memoire.py"

# Délai dur de TOUT lancement de ce fichier : au-delà, le test échoue au lieu de pendre.
BORNE_DURE_S = 30
# Le garde de ces tests regarde souvent : un test de rapidité n'a pas à attendre 0,25 s entre deux mesures.
INTERVALLE_S = "0.05"
# Plafond des faux gourmands : assez bas pour que le test soit léger, assez haut pour que le Python de base (~10 Mo) n'y compte pas.
LIMITE_MO = 64
# Le faux grossit de PAS_MO tous les PAUSE_S : 8 Mo / 20 ms = 400 Mo/s au mieux (mesuré sur cette machine : `time.sleep(0.02)` en
# dure 150, soit ~50 Mo/s), soit au plus ~30 Mo entre deux mesures du garde : le dépassement reste très loin de 2 x LIMITE_MO.
PAS_MO = 8
PAUSE_S = 0.02



def charger_garde():
    """Le module du garde (son nom a un tiret : pas d'`import` ordinaire), pour tester ses fonctions de lecture sans lancer de commande."""
    spec = importlib.util.spec_from_file_location("garde_memoire", GARDE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# Le faux gourmand (tests/diff/gourmand_temoin.py) : pid et mémoire tenue écrits dans le dossier du test, plafond dur propre.
TEMOIN = RACINE / "tests" / "diff" / "gourmand_temoin.py"

# Un dormeur : il écrit son pid et attend. Sa propre borne : il sort de lui-même après `duree` secondes.
DORMEUR = r"""
import os, sys, time
open(os.path.join(sys.argv[1], sys.argv[2] + ".pid"), "w").write(str(os.getpid()))
time.sleep(float(sys.argv[3]))
"""


def vivant(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def lire_pid(dossier: str, nom: str, borne_s: float = 10.0) -> int:
    """Attend (borné) que le faux ait écrit son pid."""
    chemin = Path(dossier) / f"{nom}.pid"
    fin = time.monotonic() + borne_s
    while time.monotonic() < fin:
        if chemin.exists() and chemin.read_text().strip():
            return int(chemin.read_text().strip())
        time.sleep(0.01)
    raise AssertionError(f"{nom} n'a pas écrit son pid en {borne_s} s")


def attendre_mort(pid: int, borne_s: float = 10.0) -> bool:
    fin = time.monotonic() + borne_s
    while time.monotonic() < fin:
        if not vivant(pid):
            return True
        time.sleep(0.01)
    return not vivant(pid)


def commande_garde(limite_mo, delai_s, cmd, rapport=None):
    c = [sys.executable, "-I", str(GARDE), "--intervalle", INTERVALLE_S]
    if rapport:
        c += ["--rapport", str(rapport)]
    return c + [str(limite_mo), str(delai_s), "--"] + cmd


def lancer_garde(limite_mo, delai_s, cmd, rapport=None):
    """Lance le garde, rend (code, stderr) ; échoue si le garde lui-même pend."""
    r = subprocess.run(
        commande_garde(limite_mo, delai_s, cmd, rapport),
        capture_output=True,
        text=True,
        timeout=BORNE_DURE_S,
        check=False,
    )
    return r.returncode, r.stderr


def gourmand(dossier, plafond_dur_mo=None, nom="gourmand"):
    plafond = plafond_dur_mo if plafond_dur_mo is not None else 4 * LIMITE_MO
    return [sys.executable, "-I", str(TEMOIN), str(plafond), str(PAS_MO), str(PAUSE_S), dossier, nom]


class GardeMemoire(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.dossier = self._tmp.name
        self.rapport = os.path.join(self.dossier, "rapport.json")
        self._a_tuer = []
        self.addCleanup(self._tmp.cleanup)
        self.addCleanup(self._nettoyer)

    def _nettoyer(self):
        # Seulement ce que CE fichier a lancé, par numéro exact.
        for p in self._a_tuer:
            if p.poll() is None:
                p.kill()
                p.wait(timeout=BORNE_DURE_S)

    def _rapport(self):
        return json.loads(Path(self.rapport).read_text())

    # --- tue AVANT 2 x le plafond ---------------------------------------------------------------------------------------

    def test_un_gourmand_est_tue_avant_deux_fois_le_plafond(self):
        code, err = lancer_garde(LIMITE_MO, BORNE_DURE_S, gourmand(self.dossier), self.rapport)
        self.assertEqual(code, 97, f"le garde devait rendre 97 (mémoire), pas {code} : {err}")
        tenu = int((Path(self.dossier) / "gourmand.mo").read_text())
        self.assertGreater(tenu, LIMITE_MO // 2, "le faux n'a pas grossi : le test ne prouve rien")
        self.assertLess(tenu, 2 * LIMITE_MO, f"tué trop tard : le faux tenait {tenu} Mo pour un plafond de {LIMITE_MO} Mo")
        r = self._rapport()
        self.assertEqual(r["raison"], "memoire")
        self.assertEqual(r["code_garde"], 97)
        self.assertGreater(r["pic_mo"], LIMITE_MO)
        self.assertLess(r["pic_mo"], 2 * LIMITE_MO)
        self.assertIn("GARDE: ARRÊT [memoire]", err)
        self.assertTrue(attendre_mort(lire_pid(self.dossier, "gourmand")), "le faux gourmand a survécu au garde")

    # --- délai --------------------------------------------------------------------------------------------------------

    def test_un_dormeur_est_tue_au_delai(self):
        cmd = [sys.executable, "-I", "-c", DORMEUR, self.dossier, "dormeur", str(BORNE_DURE_S)]
        debut = time.monotonic()
        code, err = lancer_garde(1024, 0.5, cmd, self.rapport)
        duree = time.monotonic() - debut
        self.assertEqual(code, 98, err)
        self.assertLess(duree, 10, "le délai de 0,5 s n'a été honoré qu'après 10 s")
        r = self._rapport()
        self.assertEqual((r["raison"], r["code_garde"]), ("delai", 98))
        self.assertTrue(attendre_mort(lire_pid(self.dossier, "dormeur")))

    # --- une commande saine ---------------------------------------------------------------------------------------------

    def test_une_commande_saine_rend_son_propre_code(self):
        for voulu in (0, 1, 7, 42):
            with self.subTest(code=voulu):
                code, err = lancer_garde(1024, BORNE_DURE_S, [sys.executable, "-I", "-c", f"raise SystemExit({voulu})"], self.rapport)
                self.assertEqual(code, voulu, err)
                r = self._rapport()
                self.assertEqual((r["raison"], r["code_commande"]), ("fin", voulu))
                self.assertIn("sans dépassement", err)

    def test_un_code_reserve_de_la_commande_ne_se_confond_pas_avec_le_garde(self):
        for reserve in (97, 98, 99):
            with self.subTest(code=reserve):
                code, _ = lancer_garde(1024, BORNE_DURE_S, [sys.executable, "-I", "-c", f"raise SystemExit({reserve})"], self.rapport)
                self.assertEqual(code, 96)
                self.assertEqual(self._rapport()["code_commande"], reserve)

    def test_une_commande_tuee_par_un_signal_rend_128_plus_le_signal(self):
        code, _ = lancer_garde(1024, BORNE_DURE_S, [sys.executable, "-I", "-c", "import os, signal; os.kill(os.getpid(), signal.SIGABRT)"])
        self.assertEqual(code, 128 + int(signal.SIGABRT))

    def test_la_sortie_de_la_commande_reste_la_sienne(self):
        r = subprocess.run(
            commande_garde(1024, BORNE_DURE_S, [sys.executable, "-I", "-c", "print('bonjour')"]),
            capture_output=True,
            text=True,
            timeout=BORNE_DURE_S,
            check=False,
        )
        self.assertEqual(r.stdout, "bonjour\n", "le garde n'écrit rien sur stdout")
        self.assertIn("GARDE:", r.stderr)

    # --- le voisin survit ---------------------------------------------------------------------------------------------

    def test_un_voisin_hors_du_groupe_survit(self):
        voisin = subprocess.Popen(
            [sys.executable, "-I", "-c", DORMEUR, self.dossier, "voisin", str(BORNE_DURE_S)],
            start_new_session=True,
        )
        self._a_tuer.append(voisin)
        lire_pid(self.dossier, "voisin")
        code, err = lancer_garde(LIMITE_MO, BORNE_DURE_S, gourmand(self.dossier), self.rapport)
        self.assertEqual(code, 97, err)
        self.assertIsNone(voisin.poll(), "le garde a tué un processus qui n'était pas à lui")
        self.assertTrue(vivant(voisin.pid))

    def test_un_voisin_du_meme_parent_survit(self):
        # Même parent (ce test), même groupe que CE test, mais pas descendant du garde : il doit survivre aussi.
        voisin = subprocess.Popen([sys.executable, "-I", "-c", DORMEUR, self.dossier, "voisin2", str(BORNE_DURE_S)])
        self._a_tuer.append(voisin)
        lire_pid(self.dossier, "voisin2")
        code, _ = lancer_garde(LIMITE_MO, BORNE_DURE_S, gourmand(self.dossier))
        self.assertEqual(code, 97)
        self.assertIsNone(voisin.poll())

    # --- gardes imbriqués ----------------------------------------------------------------------------------------------

    def test_le_garde_exterieur_voit_le_groupe_du_garde_interieur(self):
        # Le Makefile met un garde global autour de `make`, et un garde par ligne dedans : le gourmand est dans la session du
        # garde INTÉRIEUR, à laquelle un décompte « par groupe » seul n'aurait pas accès.
        interieur = commande_garde(100000, BORNE_DURE_S, gourmand(self.dossier))
        code, err = lancer_garde(LIMITE_MO, BORNE_DURE_S, interieur, self.rapport)
        self.assertEqual(code, 97, f"le garde extérieur n'a pas vu le gourmand de l'intérieur : {err}")
        tenu = int((Path(self.dossier) / "gourmand.mo").read_text())
        self.assertLess(tenu, 2 * LIMITE_MO)
        self.assertTrue(attendre_mort(lire_pid(self.dossier, "gourmand")), "le gourmand du garde intérieur a survécu")

    # --- orphelins et signaux -------------------------------------------------------------------------------------------

    def test_un_orphelin_laisse_par_une_commande_saine_est_tue_et_compte(self):
        pere = (
            "import subprocess, sys; "
            f"subprocess.Popen([sys.executable, '-I', '-c', {DORMEUR!r}, {self.dossier!r}, 'orphelin', '{BORNE_DURE_S}'])"
        )
        code, err = lancer_garde(1024, BORNE_DURE_S, [sys.executable, "-I", "-c", pere], self.rapport)
        self.assertEqual(code, 0, err)
        self.assertGreaterEqual(self._rapport()["orphelins_tues"], 1)
        self.assertTrue(attendre_mort(lire_pid(self.dossier, "orphelin")), "l'orphelin a survécu à la fin de la commande")

    def test_un_signal_recu_par_le_garde_tue_le_groupe(self):
        garde = subprocess.Popen(
            commande_garde(1024, BORNE_DURE_S, [sys.executable, "-I", "-c", DORMEUR, self.dossier, "dormeur", str(BORNE_DURE_S)], self.rapport),
            stderr=subprocess.PIPE,
            text=True,
        )
        self._a_tuer.append(garde)
        pid = lire_pid(self.dossier, "dormeur")
        garde.send_signal(signal.SIGTERM)
        garde.wait(timeout=BORNE_DURE_S)
        garde.stderr.close()
        self.assertEqual(garde.returncode, 99)
        self.assertEqual(self._rapport()["raison"], "signal")
        self.assertTrue(attendre_mort(pid), "SIGTERM au garde a laissé la commande en vie")

    # --- mauvais usage ------------------------------------------------------------------------------------------------

    def test_une_commande_introuvable_rend_99(self):
        code, err = lancer_garde(1024, BORNE_DURE_S, ["/nulle/part/n-existe-pas"], self.rapport)
        self.assertEqual(code, 99, err)
        self.assertEqual(self._rapport()["raison"], "lancement")

    def test_un_mauvais_usage_rend_99(self):
        for args in ([], ["1024", "10"], ["1024", "10", "--"], ["abc", "10", "--", "true"], ["0", "10", "--", "true"]):
            with self.subTest(args=args):
                r = subprocess.run(
                    [sys.executable, "-I", str(GARDE)] + args,
                    capture_output=True,
                    text=True,
                    timeout=BORNE_DURE_S,
                    check=False,
                )
                self.assertEqual(r.returncode, 99, r.stderr)


class LectureDeLaMemoire(unittest.TestCase):
    """La lecture de l'EMPREINTE, deuxième regard du garde : le RSS seul se laisse tromper quand macOS comprime ou swape un gourmand.

    Mesuré le 10/11/2026, Mac au swap presque plein : le faux de `garde-temoin` tenait 256 Mo, le garde n'a jamais vu plus de 39 Mo
    de RSS aux instants de mesure et ne l'a pas tué (le faux s'est arrêté seul sur son plafond dur, code 3). Aucun de ces tests ne
    dépend de la pression de la machine : ils posent la RÈGLE, et le témoin du Makefile la rejoue en vrai.
    """

    def setUp(self):
        self.garde = charger_garde()

    def test_la_plus_grande_des_deux_lectures_de_chaque_processus_compte(self):
        # pid 1 : 100 Ko résidents, 50 d'empreinte (RSS plus grand) ; pid 2 : 10 Ko résidents, 400 d'empreinte (compressé).
        membres = [(1, 0, 1, 100), (2, 1, 1, 10)]
        empreintes = {1: 50, 2: 400}
        rss, compare = self.garde.lire_memoire(membres, empreinte=empreintes.get)
        self.assertEqual(rss, 110, "le RSS seul reste lu (les chiffres d'avant ce garde)")
        self.assertEqual(compare, 100 + 400, "par processus la plus grande, puis la somme")

    def test_une_empreinte_illisible_laisse_le_rss_de_ce_processus(self):
        membres = [(1, 0, 1, 100), (2, 1, 1, 10)]
        rss, compare = self.garde.lire_memoire(membres, empreinte=lambda pid: None)
        self.assertEqual((rss, compare), (110, 110))

    def test_sans_libproc_l_empreinte_est_illisible_et_pas_une_erreur(self):
        self.assertIsNone(self.garde.empreinte_ko(os.getpid(), lib=None))

    def test_un_processus_qui_n_existe_pas_n_a_pas_d_empreinte(self):
        self.assertIsNone(self.garde.empreinte_ko(2**30 + 12345))

    def test_l_empreinte_d_un_processus_vivant_voit_ce_qu_il_tient(self):
        # Un fils qui tient 48 Mo de pages INCOMPRESSIBLES (os.urandom) : qu'elles soient résidentes, comprimées ou swapées, son
        # empreinte les compte. Plafond dur propre : il dort au plus BORNE_DURE_S secondes puis sort.
        code = (
            "import os, sys, time\n"
            "blocs = [os.urandom(1 << 20) for _ in range(48)]\n"
            "print('pret', flush=True)\n"
            f"time.sleep({BORNE_DURE_S})\n"
        )
        fils = subprocess.Popen([sys.executable, "-I", "-c", code], stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(fils.stdout.readline().strip(), "pret")
            ko = self.garde.empreinte_ko(fils.pid)
            self.assertIsNotNone(ko, "libproc devrait lire un fils du même utilisateur")
            self.assertGreaterEqual(ko // 1024, 44, f"l'empreinte ({ko // 1024} Mo) ne voit pas les 48 Mo tenus")
        finally:
            fils.kill()
            fils.wait(timeout=BORNE_DURE_S)
            fils.stdout.close()


# Les cibles du périmètre Rust dont les lignes lourdes doivent porter le garde ; chaque commit qui en ajoute une l'ajoute ici.
CIBLES_LOURDES = ["portes-rust-corps", "differentiel", "differentiel-bilan", "build-rust", "triple", "triple-temoin", "bench", "build-rust-x86", "test-rust-x86", "universel", "perf", "e2e-rust", "test-rust"]


class GardeDansLeMakefile(unittest.TestCase):
    """Le garde est dans le Makefile (D26) : il ne dépend d'aucune bonne volonté."""

    @staticmethod
    def _make(*args, timeout=BORNE_DURE_S):
        # MAKEFLAGS & co. effacés : ce test tourne lui-même sous un `make` dont le serveur de jetons n'est pas pour le fils.
        env = {k: v for k, v in os.environ.items() if k not in ("MAKEFLAGS", "MFLAGS", "MAKELEVEL", "MAKEOVERRIDES")}
        return subprocess.run(
            ["make", "--no-print-directory", *args],
            cwd=RACINE,
            capture_output=True,
            text=True,
            timeout=timeout,
            env=env,
            check=False,
        )

    def test_le_temoin_du_makefile_est_arrete_par_son_garde(self):
        # Contrôle positif : la cible `garde-temoin` fait grossir un faux sous le garde EXACT que les cibles lourdes utilisent
        # (`$(GARDE)`), avec un plafond de 64 Mo et un faux plafonné à 256 Mo. Elle DOIT échouer, en 97 (mémoire).
        r = self._make("garde-temoin", "GARDE_MO_TEMOIN=64")
        self.assertNotEqual(r.returncode, 0, "la cible témoin a réussi : le garde du Makefile ne tue rien")
        self.assertIn("GARDE: ARRÊT [memoire]", r.stderr)
        self.assertIn("Error 97", r.stderr)

    @staticmethod
    def lignes_lourdes_sans_garde(sortie_make: str) -> list[str]:
        """Les lignes de `make -n` qui lancent cargo, xtask, unittest ou un banc sans passer par le garde."""
        return [
            ligne.strip()
            for ligne in sortie_make.splitlines()
            if any(m in ligne for m in ("cargo", "xtask", "unittest", "banc-differentiel.py")) and "garde-memoire.py" not in ligne
        ]

    def test_le_detecteur_de_ligne_sans_garde_en_voit_une(self):
        # Contrôle positif du test suivant : un détecteur qui ne voit rien serait vert pour toujours.
        sortie = (
            "cd rust && python3 -I tools/garde-memoire.py 2048 1800 -- cargo test\n"
            "cd rust && cargo xtask verifier\n"
            "python3 -m unittest discover -s tests/e2e\n"
            "cc -o build/x src/x.c\n"
        )
        self.assertEqual(
            self.lignes_lourdes_sans_garde(sortie),
            ["cd rust && cargo xtask verifier", "python3 -m unittest discover -s tests/e2e"],
        )

    def test_toute_ligne_lourde_des_cibles_du_perimetre_passe_par_le_garde(self):
        # `make -n` affiche les recettes sans les jouer. Toute ligne qui lance cargo, xtask, unittest ou un banc doit passer par le
        # garde : la porte rougit le jour où quelqu'un ajoute une ligne lourde sans plafond.
        sans_garde = []
        for cible in CIBLES_LOURDES:
            r = self._make("-n", cible)
            self.assertEqual(r.returncode, 0, f"make -n {cible} : {r.stderr}")
            self.assertIn("garde-memoire.py", r.stdout, f"{cible} : aucune ligne ne passe par le garde")
            sans_garde += [f"[{cible}] {ligne}" for ligne in self.lignes_lourdes_sans_garde(r.stdout)]
        self.assertEqual(sans_garde, [], "lignes lourdes sans garde mémoire :\n" + "\n".join(sans_garde))


if __name__ == "__main__":
    unittest.main()
