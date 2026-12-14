"""install.sh face à la quarantaine de macOS et à un binaire qui ne répond pas (mission 5, suite de la mesure T5).

La mesure (docs/dev/MESURE-GATEKEEPER.md) a établi qu'un binaire non notarisé qui porte `com.apple.quarantine` est SUSPENDU par macOS
au premier lancement, qui attend une réponse humaine : l'auto-test d'install.sh (le binaire lancé sans argument) restait figé, sans
un mot. Ce que ce fichier verrouille :
  1. un binaire qui porte la quarantaine est REFUSÉ avant d'être lancé (code 78, message qui dit la cause et les voies légitimes),
     sans rien écrire : ni file, ni dossier, ni commande qui modifie CUPS ; le même arbre sans l'attribut s'installe ;
  2. l'installeur ne retire JAMAIS la quarantaine lui-même (aucun `xattr -d/-c/-w/-r`, aucun `spctl` dans ses scripts) ;
  3. l'auto-test est BORNÉ (20 s, réglable en test) : au dépassement, CE pid exact est arrêté (TERM puis KILL), jamais un autre
     (pas de `pkill`), le code est 69 et rien n'est écrit. La mort de l'enfant est PROUVÉE (pid écrit par le faux binaire, `kill -0`
     échoue après), et la preuve elle-même est éprouvée : un mutant qui ne tue pas laisse l'enfant vivant.
La quarantaine est posée par un VRAI `xattr -w` sur le binaire de test (fichier temporaire de l'hôte, sans privilège). Sans `xattr` ou si
l'écriture échoue (hors macOS), le test est SAUTÉ EN CLAIR avec sa raison, jamais en silence."""
import os
import re
import shutil
import subprocess
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_install import FILE, FILTRE_STUB, INSTALL, LIB, RACINE, Banc, ecrire, lire, systeme_sans_python  # noqa: E402
from test_install_sans_hp import Fixtures, code_sans_commentaire  # noqa: E402

# La forme réelle de l'attribut posé par un navigateur : drapeaux ; date (hexadécimal) ; application ; identifiant.
VALEUR_QUARANTAINE = "0083;5f000000;Safari;11111111-2222-3333-4444-555555555555"
CODE_QUARANTAINE = 78
CODE_PAS_DE_REPONSE = 69


def sauter(test, raison):
    """Saut EN CLAIR : la raison va sur la sortie d'erreur ET dans le résultat."""
    message = "SAUT %s : %s" % (test.id(), raison)
    sys.stderr.write(message + "\n")
    raise unittest.SkipTest(message)


def xattr_de_l_hote():
    return shutil.which("xattr")


def poser_quarantaine(test, chemin):
    """Pose la quarantaine par un VRAI `xattr -w`, puis la relit : sans xattr ou sans écriture possible, le test est sauté en clair."""
    xattr = xattr_de_l_hote()
    if xattr is None:
        sauter(test, "xattr est absent du PATH de l'hôte (macOS seulement) : la quarantaine ne peut pas être posée, le refus n'est pas éprouvé ici")
    r = subprocess.run([xattr, "-w", "com.apple.quarantine", VALEUR_QUARANTAINE, chemin], capture_output=True, text=True)
    if r.returncode != 0:
        sauter(test, "xattr -w com.apple.quarantine a échoué (%s) : le refus n'est pas éprouvé ici" % r.stderr.strip())
    lu = subprocess.run([xattr, "-p", "com.apple.quarantine", chemin], capture_output=True, text=True)
    if lu.returncode != 0 or lu.stdout.strip() != VALEUR_QUARANTAINE:
        sauter(test, "l'attribut écrit ne se relit pas (%r) : le refus n'est pas éprouvé ici" % (lu.stdout + lu.stderr))


def retirer_quarantaine(chemin):
    """Réservé au TEST (contrôle positif : le même arbre, sans l'attribut). Les scripts du dépôt, eux, ne le font jamais."""
    subprocess.run([xattr_de_l_hote(), "-d", "com.apple.quarantine", chemin], check=True, capture_output=True)


def vivant(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def ligne_de_commande(pid):
    return subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()


class BancAutotest(Fixtures, Banc):
    """Un monde de test où le binaire factice laisse des traces de son lancement."""

    def setUp(self):
        super().setUp()
        self.env.pop("M12W_TEST_DELAI_AUTOTEST", None)
        self.lance = os.path.join(self.tmp, "binaire-lance")
        self.pidfile = os.path.join(self.tmp, "binaire-pid")
        self.ecrire_binaire(self.binaire_temoin())

    def binaire_temoin(self):
        """Fait ce que fait le vrai (usage sur la sortie d'erreur, sortie 1) ET écrit un fichier : preuve qu'il a été LANCÉ."""
        return "#!/bin/sh\n: > '%s'\n" % self.lance + FILTRE_STUB[len("#!/bin/sh\n"):]

    def binaire_dormeur(self, secondes):
        """Écrit son pid puis REMPLACE le shell par `sleep` : le pid noté est celui du processus que l'installeur a lancé et doit arrêter."""
        return "#!/bin/sh\necho $$ > '%s'\nexec sleep %d\n" % (self.pidfile, secondes)

    def pid_note(self):
        return int(lire(self.pidfile).strip())

    def filet_de_securite(self, pid, ligne):
        """Nettoyage du TEST seulement : n'arrête QUE ce pid-là, et seulement s'il porte encore la ligne de commande du faux binaire."""
        def tuer():
            if vivant(pid) and ligne_de_commande(pid) == ligne:
                os.kill(pid, 9)
        self.addCleanup(tuer)

    def assert_aucun_temporaire(self):
        restes = [n for n in os.listdir(self.tmp) if n.startswith("install-m12w.")]
        self.assertEqual(restes, [], "le dossier temporaire de l'installeur n'a pas été retiré")

    def assert_rien_ecrit(self):
        self.assert_rien_installe()
        self.assert_aucune_modification()
        self.assert_aucun_temporaire()


# ============================================================================================================================
class TestQuarantaine(BancAutotest):
    def test_controle_positif_sans_quarantaine_le_binaire_est_lance_et_l_installation_reussit(self):
        r = self.installe()
        self.assertIn("OK : file « %s » prête" % FILE, r.stdout)
        self.assertTrue(os.path.exists(self.lance), "le binaire n'a pas été lancé : le témoin ne prouverait rien")

    def test_refuse_un_binaire_en_quarantaine_sans_le_lancer_et_sans_rien_ecrire(self):
        poser_quarantaine(self, self.binaire)
        r = self.installer()
        self.assertEqual(r.returncode, CODE_QUARANTAINE, r.stdout + r.stderr)
        # le message dit la cause, ne l'attribue pas à autre chose, et nomme les voies légitimes
        for morceau in ("com.apple.quarantine", VALEUR_QUARANTAINE, self.binaire, "téléchargement", "notarisé", "SUSPENDU",
                        "make", "paquet signé", "docs/INSTALL.md", "Rien n'a été modifié"):
            self.assertIn(morceau, r.stderr)
        self.assertNotIn("command not found", r.stderr)
        # AVANT toute exécution : le binaire n'a pas été lancé (c'est tout le but : un lancement serait suspendu par macOS)
        self.assertFalse(os.path.exists(self.lance), "le binaire en quarantaine a été lancé")
        self.assert_rien_ecrit()
        # contrôle positif : le MÊME arbre, la seule différence étant l'attribut (retiré par le test, jamais par un script)
        retirer_quarantaine(self.binaire)
        self.vider_journal()
        r = self.installe()
        self.assertIn("OK : file « %s » prête" % FILE, r.stdout)
        self.assertTrue(os.path.exists(self.lance), "sans quarantaine le binaire doit être lancé par l'auto-test")

    def test_a_blanc_refuse_aussi_et_ne_lance_pas_le_binaire(self):
        poser_quarantaine(self, self.binaire)
        r = self.installer("--a-blanc")
        self.assertEqual(r.returncode, CODE_QUARANTAINE, r.stdout + r.stderr)
        self.assertIn("com.apple.quarantine", r.stderr)
        self.assertFalse(os.path.exists(self.lance), "--a-blanc a lancé un binaire en quarantaine")
        self.assert_rien_ecrit()
        # contrôle positif : sans l'attribut, --a-blanc lance bien le binaire (c'est l'auto-test) et réussit sans rien écrire
        retirer_quarantaine(self.binaire)
        r = self.installer("--a-blanc")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(os.path.exists(self.lance), "--a-blanc exécute le binaire : le témoin doit le voir")
        self.assert_rien_installe()

    def test_le_binaire_par_defaut_du_depot_est_controle_comme_celui_de_binaire(self):
        racine = self.arbre("1.0.0\n")
        os.makedirs(os.path.join(racine, "build", "livre"))
        defaut = os.path.join(racine, "build", "livre", "rastertom12w")
        shutil.copy(self.binaire, defaut)  # shutil.copy ne copie pas les attributs étendus : on pose celui-ci à part
        poser_quarantaine(self, defaut)
        script = os.path.join(racine, "packaging", "install.sh")
        r = self.lancer(script)
        self.assertEqual(r.returncode, CODE_QUARANTAINE, r.stdout + r.stderr)
        self.assertIn(defaut, r.stderr)
        self.assertFalse(os.path.exists(self.lance))
        self.assert_rien_ecrit()

    def test_la_quarantaine_d_un_autre_fichier_ne_bloque_pas(self):
        """Seul le BINAIRE compte : le PPD ou le dépôt en quarantaine ne change rien à l'auto-test (qui ne lance que le binaire)."""
        ppd = os.path.join(self.tmp, "autre.ppd")
        shutil.copy(os.path.join(RACINE, "packaging", "m12w-natif.ppd"), ppd)
        poser_quarantaine(self, ppd)
        r = self.installer("--ppd", ppd)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(os.path.exists(self.lance))

    def test_sans_xattr_dans_le_path_pas_de_controle_et_pas_d_erreur(self):
        """Hors macOS (Linux, conteneur de test) `xattr` n'existe pas et la quarantaine non plus : le contrôle est sauté, l'installation passe."""
        dossier = os.path.join(self.tmp, "systeme-sans-xattr")
        os.makedirs(dossier)
        source = systeme_sans_python()
        for nom in os.listdir(source):
            if nom != "xattr":
                os.symlink(os.path.join(source, nom), os.path.join(dossier, nom))
        env = dict(self.env, PATH=self.bin + os.pathsep + dossier)
        sans = subprocess.run(["/bin/bash", "-c", "command -v xattr"], capture_output=True, text=True, env=env)
        self.assertNotEqual(sans.returncode, 0, "xattr est encore dans le PATH du test : il ne prouverait rien")
        r = self.installer(PATH=env["PATH"])
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)

    def test_aucun_contournement_dans_les_scripts(self):
        """L'installeur ne retire, n'écrit ni ne contourne JAMAIS la quarantaine ou Gatekeeper : la décision reste à l'utilisateur."""
        interdits = [r"\bxattr\b[^|\n]*\s-[a-zA-Z]*[dcwr]\b", r"\bxattr\b[^|\n]*\s--", r"\bspctl\b", r"\bpkill\b", r"\bkillall\b",
                     r"\bpgrep\b", r"\btimeout\b", r"\bperl\b", r"\bcodesign\b[^|\n]*(--sign|-s\b|--remove|--force)"]
        # le détecteur voit ce qu'il doit voir (contrôle positif : un échantillon fautif est reconnu par chaque motif)
        fautifs = ["xattr -d com.apple.quarantine f", "xattr -cr dossier", "xattr -w com.apple.quarantine v f", "xattr --clear f",
                   "spctl --master-disable", "pkill sleep", "killall x", "pgrep -f x", "timeout 20 cmd", "perl -e alarm",
                   "codesign -s - f"]
        for motif in interdits:
            with self.subTest(motif=motif):
                self.assertTrue(any(re.search(motif, f) for f in fautifs), "le motif ne reconnaît aucun échantillon fautif : %s" % motif)
        for nom in ("install.sh", "lib-m12w.sh", "uninstall.sh"):
            code = code_sans_commentaire(os.path.join(RACINE, "packaging", nom))
            for motif in interdits:
                with self.subTest(script=nom, motif=motif):
                    self.assertIsNone(re.search(motif, code), "%s contient un geste interdit (%s)" % (nom, motif))
        # et la lecture, elle, est bien là : le contrôle existe dans le code (sans quoi l'absence d'écriture ne dirait rien)
        self.assertRegex(code_sans_commentaire(LIB), r"xattr -p com\.apple\.quarantine")


# ============================================================================================================================
class TestAutotestBorne(BancAutotest):
    def test_controle_positif_un_binaire_lent_mais_dans_le_delai_n_est_pas_arrete(self):
        ecrire(self.binaire, FILTRE_STUB.replace("echo ", "sleep 1\necho ", 1))
        t0 = time.monotonic()
        r = self.installer(M12W_TEST_DELAI_AUTOTEST="10")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertGreaterEqual(time.monotonic() - t0, 1.0, "le binaire lent n'a pas attendu sa seconde : le témoin ne prouverait rien")

    def test_un_binaire_qui_depasse_le_delai_est_arrete_et_son_enfant_est_mort(self):
        ecrire(self.binaire, self.binaire_dormeur(31))
        # contrôle positif de la preuve : `kill -0` voit un processus vivant, puis plus rien une fois arrêté
        temoin = subprocess.Popen(["sleep", "37"])
        self.addCleanup(lambda: (temoin.kill(), temoin.wait()))
        self.assertTrue(vivant(temoin.pid), "kill -0 ne voit pas un processus vivant : la preuve de mort ne vaudrait rien")
        t0 = time.monotonic()
        r = self.installer(M12W_TEST_DELAI_AUTOTEST="1")
        ecoule = time.monotonic() - t0
        pid = self.pid_note()
        self.filet_de_securite(pid, "sleep 31")
        self.assertEqual(r.returncode, CODE_PAS_DE_REPONSE, r.stdout + r.stderr)
        self.assertLess(ecoule, 25, "l'installeur a attendu le sommeil du faux binaire (31 s) au lieu de le borner")
        # le message dit ce qui s'est passé, sans affirmer la cause
        for morceau in ("n'a pas répondu en 1 s", self.binaire, "arrêté", "Rien n'a été modifié", "macOS", "invite", "docs/INSTALL.md"):
            self.assertIn(morceau, r.stderr)
        self.assertNotIn("Terminated", r.stderr, "le shell a laissé son avis de processus tué dans la sortie")
        # LA preuve : l'enfant est mort quand l'installeur rend la main
        self.assertGreater(pid, 1)
        self.assertFalse(vivant(pid), "le faux binaire (pid %d) vit encore après la sortie de l'installeur" % pid)
        self.assert_rien_ecrit()
        # et le processus étranger, lui aussi un `sleep`, n'a pas été touché : on tue CE pid, pas « les sleep »
        self.assertTrue(vivant(temoin.pid), "un processus qui n'était pas le binaire a été arrêté")

    def test_un_binaire_qui_ignore_term_est_tue_par_kill(self):
        ecrire(self.binaire, "#!/bin/sh\ntrap '' TERM\necho $$ > '%s'\nwhile :; do sleep 1; done\n" % self.pidfile)
        r = self.installer(M12W_TEST_DELAI_AUTOTEST="1")
        pid = self.pid_note()
        self.filet_de_securite(pid, ligne_de_commande(pid) if vivant(pid) else "")
        self.assertEqual(r.returncode, CODE_PAS_DE_REPONSE, r.stdout + r.stderr)
        self.assertFalse(vivant(pid), "un binaire qui ignore TERM vit encore : KILL n'a pas suivi")
        self.assert_rien_ecrit()

    def test_la_preuve_de_mort_est_sensible_un_mutant_qui_ne_tue_pas_laisse_l_enfant_vivant(self):
        """Mutant : l'installeur du dépôt dont les `kill` sont neutralisés. Il sort quand même en 69, mais l'enfant vit : la preuve voit la différence."""
        racine = self.arbre("1.0.0\n")
        lib = os.path.join(racine, "packaging", "lib-m12w.sh")
        original = lire(lib)
        mutant, n = re.subn(r"^(\s*)kill -(TERM|KILL) \"\$AUTOTEST_PID\".*$", r"\1: neutralisé", original, flags=re.M)
        self.assertEqual(n, 2, "les deux kill (TERM puis KILL) doivent être trouvés dans lib-m12w.sh pour fabriquer le mutant")
        ecrire(lib, mutant)
        ecrire(self.binaire, self.binaire_dormeur(33))
        r = self.lancer(os.path.join(racine, "packaging", "install.sh"), "--binaire", self.binaire, M12W_TEST_DELAI_AUTOTEST="1")
        pid = self.pid_note()
        self.filet_de_securite(pid, "sleep 33")
        self.assertEqual(r.returncode, CODE_PAS_DE_REPONSE, r.stdout + r.stderr)
        self.assertTrue(vivant(pid), "le mutant aurait dû laisser l'enfant vivant : la preuve de mort ne distinguerait rien")
        self.assertIn("n'a PAS pu être arrêté", r.stderr)

    def test_une_interruption_de_l_installeur_arrete_aussi_l_auto_test(self):
        """Un SIGTERM sur install.sh pendant l'auto-test ne laisse pas un processus suspendu derrière lui."""
        ecrire(self.binaire, self.binaire_dormeur(34))
        proc = subprocess.Popen(["/bin/bash", INSTALL, "--binaire", self.binaire], env=dict(self.env, M12W_TEST_DELAI_AUTOTEST="60"),
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.addCleanup(lambda: proc.poll() is None and (proc.kill(), proc.wait()))
        fin = time.monotonic() + 30
        while not (os.path.exists(self.pidfile) and lire(self.pidfile).strip()):
            self.assertLess(time.monotonic(), fin, "le faux binaire n'a jamais été lancé")
            time.sleep(0.05)
        pid = self.pid_note()
        self.filet_de_securite(pid, "sleep 34")
        self.assertTrue(vivant(pid))
        proc.terminate()
        proc.communicate(timeout=30)
        fin = time.monotonic() + 10
        while vivant(pid) and time.monotonic() < fin:
            time.sleep(0.05)
        self.assertFalse(vivant(pid), "l'auto-test vit encore après un SIGTERM sur l'installeur")
        self.assert_aucun_temporaire()


# ============================================================================================================================
class TestDelaiDeTest(BancAutotest):
    def valeur(self, **env):
        r = subprocess.run(["/bin/bash", "-c", '. "%s" && printf "%%s" "$DELAI_AUTOTEST"' % LIB], capture_output=True, text=True,
                           env=dict(self.env, **env))
        return r

    def test_le_delai_par_defaut_est_20_s(self):
        self.assertEqual(self.valeur().stdout, "20")

    def test_la_variable_de_test_raccourcit_le_delai(self):
        self.assertEqual(self.valeur(M12W_TEST_DELAI_AUTOTEST="3").stdout, "3")

    def test_la_variable_de_test_n_existe_pas_en_production(self):
        env = {k: v for k, v in self.env.items() if k != "M12W_TEST_SANS_ROOT"}
        env["M12W_TEST_DELAI_AUTOTEST"] = "1"
        r = subprocess.run(["/bin/bash", "-c", '. "%s" && printf "%%s" "$DELAI_AUTOTEST"' % LIB], capture_output=True, text=True, env=env)
        self.assertEqual(r.stdout, "20")

    def test_une_valeur_invalide_est_refusee_en_test(self):
        for mauvaise in ("0", "-1", "1.5", "abc", "05"):
            with self.subTest(valeur=mauvaise):
                r = self.valeur(M12W_TEST_DELAI_AUTOTEST=mauvaise)
                self.assertEqual(r.returncode, 64, r.stdout + r.stderr)
                self.assertIn("M12W_TEST_DELAI_AUTOTEST", r.stderr)


if __name__ == "__main__":
    unittest.main()
