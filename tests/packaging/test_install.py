"""install.sh / uninstall.sh, sans privilège et sans vraie CUPS : un faux CUPS (fakecups.py) tient les files, un dossier
temporaire tient /Library/Printers et /etc/cups/ppd. Ce que ces tests verrouillent, par ordre d'importance :
  1. la file HP d'origine n'est JAMAIS modifiée : aucune commande qui modifie CUPS ne la nomme (journal du faux CUPS), son
     état est identique après install, après uninstall et après un échec, et une dérive de son état est détectée ;
  2. on ne touche jamais ce qui n'est pas à nous : file existante étrangère, dossier sans marqueur, travaux en attente ;
  3. un échec ne laisse rien derrière lui (retour arrière de ce que le passage a créé) ;
  4. relançable : installer deux fois, désinstaller deux fois ;
  5. le garde-fou `muter` refuse tout ce qui sort de la liste fermée ou qui vise la file HP.
Les vraies preuves (cupsd, root) sont dans packaging/systeme/verifier.sh, à lancer par Sam.

Depuis l'installeur v2 (T4), le monde de test n'a PLUS python3 : le PATH que reçoivent les scripts est un dossier de liens vers les
exécutables du système SAUF python* et les vraies commandes CUPS (système_sans_python). Ce que ça prouve est vérifié par un contrôle
positif (tests/packaging/test_install_sans_hp.py : python3 absent du PATH des scripts, présent dans celui de l'hôte)."""
import atexit
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ICI = os.path.dirname(os.path.abspath(__file__))
RACINE = os.path.normpath(os.path.join(ICI, "..", ".."))
INSTALL = os.path.join(RACINE, "packaging", "install.sh")
UNINSTALL = os.path.join(RACINE, "packaging", "uninstall.sh")
LIB = os.path.join(RACINE, "packaging", "lib-m12w.sh")
FAKECUPS = os.path.join(ICI, "fakecups.py")

HP = "HP_LaserJet_Pro_M12w"
FILE = "HP_LaserJet_Pro_M12w_natif"
COMMANDES_QUI_MODIFIENT = ("lpadmin", "cancel", "cupsenable", "cupsdisable", "cupsaccept", "cupsreject", "lp")
URI_HP = "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=SERIE123"
# Ce que le dossier d'installation contient après install.sh. MIGRÉ au commit « uninstall.sh copié » : il ne contenait que le marqueur,
# l'empreinte de la file HP et le binaire ; il porte maintenant aussi uninstall.sh et lib-m12w.sh (la désinstallation sans le dépôt), et depuis la
# v0.2.0 diagnostic.sh (le paquet .pkg le pose : le diagnostic se lance sans clone).
CONTENU_DOSSIER = [".pilote-hp-m12w", "diagnostic.sh", "hp-avant.txt", "lib-m12w.sh", "rastertom12w", "uninstall.sh"]

# Le bloc des bacs tel que le PPD de HP le livre. (Il servait à derive-ppd.py, retiré : l'installeur ne lit plus le PPD de HP. La
# constante reste, c'est le PPD de la file HP du faux CUPS, que test_verifier.py importe aussi.)
BLOC_BACS_HP = (
    '*OpenUI *InputSlot/Media Source: PickOne\n'
    '*OrderDependency: 10 AnySetup *InputSlot\n'
    '*DefaultInputSlot: Manual\n'
    '*InputSlot Manual/Manual Feed: "<</MediaPosition 4>>setpagedevice"\n'
    '*CloseUI: *InputSlot\n'
)

PPD_HP = (
    '*PPD-Adobe: "4.3"\n'
    '*NickName: "HP LaserJet Pro M12w, 1.1"\n'
    '*ShortNickName: "HP LaserJet M12w"\n'
    '*cupsFilter: "application/vnd.cups-command 100 {hp}/usbink"\n'
    '*cupsCommands: "ReportLevels"\n'
    '*cupsFilter: "application/vnd.cups-raster 100 {hp}/rastertozjs"\n'
    '*cupsPJL pjlDensity: "@PJL SET DENSITY = %s%n"\n'
    '*DefaultpjlDensity: 3\n'
    + BLOC_BACS_HP
)
# Ce qu'on ne laisse PAS dans le PATH des scripts : python (le but du test), et les vraies commandes CUPS (un script qui en appellerait une
# sans doublure toucherait le CUPS du Mac qui lance les tests : « introuvable » est la bonne issue).
EXCLUS_DU_SYSTEME = re.compile(r"^(python|pip|pydoc|idle|2to3|lp|cancel|cups|ipp)")  # « lp » : lp, lpr, lpadmin, lpstat, lpinfo, lpoptions…
_systeme_sans_python = None


def systeme_sans_python():
    """Un dossier de liens vers les exécutables de /usr/bin /bin /usr/sbin /sbin, sans python* ni CUPS. Créé une fois par processus."""
    global _systeme_sans_python
    if _systeme_sans_python is None:
        racine = tempfile.mkdtemp(prefix="systeme-sans-python-m12w.")
        atexit.register(shutil.rmtree, racine, True)
        for source in ("/usr/bin", "/bin", "/usr/sbin", "/sbin"):  # le premier dossier gagne, comme dans un PATH
            if not os.path.isdir(source):
                continue
            for nom in sorted(os.listdir(source)):
                lien = os.path.join(racine, nom)
                if EXCLUS_DU_SYSTEME.match(nom) or os.path.lexists(lien):
                    continue
                chemin = os.path.join(source, nom)
                if os.path.isfile(chemin) and os.access(chemin, os.X_OK):
                    os.symlink(chemin, lien)
        _systeme_sans_python = racine
    return _systeme_sans_python


def lire(chemin):
    with open(chemin) as fh:
        return fh.read()


def ecrire(chemin, texte):
    with open(chemin, "w") as fh:
        fh.write(texte)


FILTRE_STUB = "#!/bin/sh\necho 'usage: rastertom12w job utilisateur titre copies options [fichier]' >&2\nexit 1\n"


class Banc(unittest.TestCase):
    """Un monde neuf par test : Library/Printers, /etc/cups/ppd, faux CUPS avec la file HP, binaire factice.

    avec_python : faux (défaut) = les scripts tournent dans un PATH SANS python3 ; TestVerifier le met à vrai (son écouteur est en Python).
    avec_file_hp : faux = le Mac n'a jamais eu le pilote HP (aucune file HP, aucun PPD de HP)."""

    avec_python = False
    avec_file_hp = True

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="test-install-m12w.")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        t = self.tmp
        self.imp = os.path.join(t, "Library", "Printers")
        self.ppd = os.path.join(t, "ppd")
        self.fake = os.path.join(t, "fake")
        self.bin = os.path.join(t, "bin")
        self.hpdir = os.path.join(self.imp, "hp")
        self.dossier = os.path.join(self.imp, "pilote-hp-m12w")
        for d in (self.imp, self.ppd, self.fake, self.bin, self.hpdir, os.path.join(t, "build")):
            os.makedirs(d)
        for cmd in ("lpstat", "lpoptions", "lpinfo", "lpadmin", "cancel", "lp", "cupsenable", "cupsdisable", "cupsaccept", "cupsreject"):
            lanceur = os.path.join(self.bin, cmd)
            with open(lanceur, "w") as fh:
                fh.write('#!/bin/sh\nexec "%s" -I "%s" %s "$@"\n' % (sys.executable, FAKECUPS, cmd))
            os.chmod(lanceur, 0o755)
        # `uname` sans argument répond « Darwin » (réglable par FAKE_UNAME) : les scripts sont faits pour macOS, et ces tests
        # doivent donner le même résultat sur le Mac et sous Linux, où le vrai `uname` ferait refuser tout (code 77).
        lanceur = os.path.join(self.bin, "uname")
        with open(lanceur, "w") as fh:
            fh.write('#!/bin/sh\n[ $# -gt 0 ] && exec /usr/bin/uname "$@"\necho "${FAKE_UNAME:-Darwin}"\n')
        os.chmod(lanceur, 0o755)
        with open(os.path.join(self.hpdir, "rastertozjs"), "wb") as fh:
            fh.write(b"binaire HP factice\n")
        self.ppd_hp = os.path.join(self.ppd, HP + ".ppd")
        with open(self.ppd_hp, "w") as fh:
            fh.write(PPD_HP.format(hp=self.hpdir))
        self.binaire = os.path.join(t, "build", "rastertom12w")
        self.ecrire_binaire(FILTRE_STUB)
        self.env = dict(os.environ, M12W_TEST_SANS_ROOT="1", M12W_RACINE_IMPRESSION=self.imp, M12W_PPD_DIR=self.ppd,
                        FAKECUPS_DIR=self.fake, TMPDIR=t)
        if self.avec_python:
            self.env["PATH"] = self.bin + os.pathsep + os.environ["PATH"]
            self.env.pop("M12W_PATH_TEL_QUEL", None)
        else:
            # python3 ABSENT, et la bibliothèque ne le ramène pas par /usr/bin (M12W_PATH_TEL_QUEL, honoré en test seulement)
            self.env["PATH"] = self.bin + os.pathsep + systeme_sans_python()
            self.env["M12W_PATH_TEL_QUEL"] = "1"
        self.env.pop("FAKECUPS_LPINFO", None)
        self.env.pop("FAKECUPS_ECHEC", None)
        self.env.pop("FAKECUPS_DERIVE", None)
        self.env.pop("FAKECUPS_IGNORE", None)
        self.env.pop("FAKECUPS_URI", None)
        self.env.pop("FAKECUPS_MARQUEUR_BOUGE", None)
        self.env.pop("FAKECUPS_AJOUTE_JOB", None)
        self.env.pop("FAKECUPS_PERD_JOB", None)
        # La file HP existe d'emblée, créée AVANT le journal qu'on lira : on ne regarde que ce que les scripts font.
        if self.avec_file_hp:
            self.cups("lpadmin", "-p", HP, "-E", "-v", URI_HP, "-P", self.ppd_hp)
        else:
            os.unlink(self.ppd_hp)
        self.vider_journal()

    # ---- aides ------------------------------------------------------------------------------------------------------------
    def ecrire_binaire(self, contenu):
        ecrire(self.binaire, contenu)
        os.chmod(self.binaire, 0o755)

    def cups(self, cmd, *args, **env):
        return subprocess.run([os.path.join(self.bin, cmd), *args], capture_output=True, text=True,
                              env=dict(self.env, **env))

    def vider_journal(self):
        open(os.path.join(self.fake, "journal.log"), "w").close()

    def journal(self):
        with open(os.path.join(self.fake, "journal.log")) as fh:
            return [ligne.split() for ligne in fh.read().splitlines()]

    def lancer(self, script, *args, **env):
        return subprocess.run(["/bin/bash", script, *args], capture_output=True, text=True,
                              env=dict(self.env, **env), timeout=60)

    def installer(self, *args, **env):
        return self.lancer(INSTALL, "--binaire", self.binaire, *args, **env)

    def desinstaller(self, *args, **env):
        r = self.lancer(UNINSTALL, *args, **env)
        self.assertNotIn("command not found", r.stderr, "un script appelle une commande absente du PATH (python3 ?)")
        return r

    def etat_hp(self):
        """L'état de la file HP vu de l'extérieur des scripts : le faux CUPS lui-même et le PPD, jamais leurs empreintes."""
        f = json.loads(lire(os.path.join(self.fake, "etat.json")))["files"][HP]
        with open(self.ppd_hp, "rb") as fh:
            ppd = fh.read()
        return f, ppd

    def modifier_file(self, nom, **champs):
        """Change l'état de la file dans le faux CUPS, comme le ferait Sam depuis les Préférences Système."""
        chemin = os.path.join(self.fake, "etat.json")
        etat = json.loads(lire(chemin))
        etat["files"][nom].update(champs)
        ecrire(chemin, json.dumps(etat))

    def file_etrangere(self, ppd, uri="socket://127.0.0.1:9100"):
        """Crée la file FILE (nom de notre file) avec un PPD qui n'est pas celui de notre installation, journal vidé."""
        chemin = os.path.join(self.tmp, "etranger.ppd")
        ecrire(chemin, ppd)
        self.cups("lpadmin", "-p", FILE, "-E", "-v", uri, "-P", chemin)
        self.vider_journal()
        return chemin

    def ppd_a_moitie_notre(self, suffixe, dossier):
        """Un PPD qui ressemble au nôtre par UNE seule des deux marques : le suffixe, ou le chemin du filtre."""
        return ('*PPD-Adobe: "4.3"\n*NickName: "Autre%s"\n*cupsFilter: "application/vnd.cups-raster 100 %s/rastertom12w"\n'
                % (" (natif arm64)" if suffixe else "", dossier))

    def assert_hp_jamais_modifiee(self):
        for ligne in self.journal():
            if ligne[0] in COMMANDES_QUI_MODIFIENT:
                self.assertNotIn(HP, ligne, "une commande qui modifie CUPS vise la file HP : %s" % " ".join(ligne))

    def assert_aucune_modification(self):
        modif = [l for l in self.journal() if l[0] in COMMANDES_QUI_MODIFIENT]
        self.assertEqual(modif, [], "aucune commande de modification attendue")

    def assert_rien_installe(self):
        self.assertFalse(os.path.exists(self.dossier), "le dossier ne devait pas exister")
        self.assertNotEqual(self.cups("lpstat", "-p", FILE).returncode, 0, "la file ne devait pas exister")
        self.assertFalse(os.path.exists(os.path.join(self.ppd, FILE + ".ppd")))

    def installe(self):
        r = self.installer()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        # Sans python3 dans le PATH, un appel resté dans un script ne casse pas toujours l'exécution (sa ligne peut n'être pas gardée) :
        # il laisse « command not found » sur la sortie d'erreur. Aucun passage réussi ne doit en laisser.
        self.assertNotIn("command not found", r.stderr, "un script appelle une commande absente du PATH (python3 ?)")
        return r


class TestInstall(Banc):
    def test_nominal(self):
        avant = self.etat_hp()
        r = self.installe()
        self.assertIn("OK : file « %s » prête" % FILE, r.stdout)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)
        # Même périphérique que la file HP
        self.assertIn("device-uri=" + URI_HP, self.cups("lpoptions", "-p", FILE).stdout)
        # Le binaire, le marqueur, l'état d'origine de la file HP ; le PPD désigne NOTRE filtre, sans usbink
        with open(self.binaire) as a, open(os.path.join(self.dossier, "rastertom12w")) as b:
            self.assertEqual(a.read(), b.read())
        self.assertTrue(os.access(os.path.join(self.dossier, "rastertom12w"), os.X_OK))
        marqueur = lire(os.path.join(self.dossier, ".pilote-hp-m12w"))
        self.assertIn("file=" + FILE, marqueur)
        self.assertRegex(marqueur, r"(?m)^version=[A-Za-z0-9._+-]+$", "la version est écrite dans le marqueur")
        self.assertIn("format=2\n", marqueur)
        self.assertTrue(os.path.getsize(os.path.join(self.dossier, "hp-avant.txt")) > 0)
        ppd = lire(os.path.join(self.ppd, FILE + ".ppd"))
        self.assertIn('"application/vnd.cups-raster 100 %s/rastertom12w"' % self.dossier, ppd)
        self.assertNotIn("usbink", ppd)
        self.assertNotIn("cupsCommands", ppd)
        self.assertIn("(natif arm64)", ppd)
        # La file HP : intacte, et jamais visée
        self.assertEqual(self.etat_hp(), avant)
        self.assert_hp_jamais_modifiee()
        modif = [l for l in self.journal() if l[0] in COMMANDES_QUI_MODIFIENT]
        self.assertEqual([l[:3] for l in modif], [["lpadmin", "-p", FILE]], "une seule écriture CUPS : la file neuve")
        # Aucun fichier temporaire oublié
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)

    def test_a_blanc_ne_change_rien(self):
        r = self.installer("--a-blanc")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("--a-blanc", r.stdout)
        self.assertIn("[à blanc] lpadmin -p " + FILE, r.stdout)
        self.assert_rien_installe()
        self.assert_aucune_modification()

    def test_relancable_et_met_a_jour_sans_perdre_l_etat_d_origine(self):
        self.installe()
        origine = lire(os.path.join(self.dossier, "hp-avant.txt"))
        self.ecrire_binaire(FILTRE_STUB + "# version 2\n")
        # Entre-temps l'état de la file HP bouge (Sam la met en pause) : la 2e installation ne doit pas effacer l'état d'ORIGINE
        self.modifier_file(HP, actif=False, changement=2000)
        self.vider_journal()
        r = self.installe()
        self.assertIn("mise à jour", r.stdout)
        self.assertIn("# version 2", lire(os.path.join(self.dossier, "rastertom12w")))
        self.assertEqual(lire(os.path.join(self.dossier, "hp-avant.txt")), origine)
        self.assert_hp_jamais_modifiee()

    def test_refuse_une_file_etrangere_du_meme_nom(self):
        # Une file « FILE » qui n'a pas notre PPD : le script ne la touche ni ne l'écrase.
        autre = os.path.join(self.tmp, "autre.ppd")
        ecrire(autre, '*PPD-Adobe: "4.3"\n*NickName: "Autre imprimante"\n')
        self.cups("lpadmin", "-p", FILE, "-E", "-v", "socket://127.0.0.1:9100", "-P", autre)
        self.vider_journal()
        r = self.installer()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertIn("n'est pas la nôtre", r.stderr)
        self.assert_aucune_modification()
        self.assertFalse(os.path.exists(self.dossier))
        self.assertEqual(lire(os.path.join(self.ppd, FILE + ".ppd")), lire(autre))

    def test_une_file_qui_ne_ressemble_au_notre_qu_a_moitie_n_est_pas_a_nous(self):
        # Il faut LES DEUX marques (suffixe « natif arm64 » ET filtre de notre dossier) : une seule ne suffit pas.
        for suffixe, dossier in ((True, os.path.join(self.imp, "ailleurs")), (False, self.dossier)):
            with self.subTest(suffixe=suffixe, dossier=dossier):
                self.file_etrangere(self.ppd_a_moitie_notre(suffixe, dossier))
                r = self.installer()
                self.assertEqual(r.returncode, 73, r.stderr)
                self.assert_aucune_modification()
                self.assertFalse(os.path.exists(self.dossier))
                self.cups("lpadmin", "-x", FILE)

    def test_refuse_un_dossier_sans_marqueur(self):
        os.makedirs(self.dossier)
        etranger = os.path.join(self.dossier, "fichier-de-quelqu-un")
        ecrire(etranger, "à moi\n")
        r = self.installer()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertIn("n'est pas à nous", r.stderr)
        self.assert_aucune_modification()
        self.assertEqual(os.listdir(self.dossier), ["fichier-de-quelqu-un"])
        self.assertEqual(lire(etranger), "à moi\n")

    def test_refuse_les_noms_dangereux(self):
        cas = [
            (("--file", HP), 64, "file HP"),
            # CUPS ne distingue pas les majuscules : ces noms SONT la file HP (sans la garde, lpadmin -p la reconfigurerait)
            (("--file", HP.lower()), 64, "file HP"),
            (("--file", HP.upper()), 64, "file HP"),
            (("--file", "a b"), 64, "nom de file invalide"),
            (("--file", "../x"), 64, "nom de file invalide"),
            (("--dossier", os.path.join(self.imp, "hp")), 64, "dossier refusé"),
            (("--dossier", "/etc"), 64, "dossier refusé"),
            (("--dossier", self.imp + "/pilote-hp-m12w/../hp"), 64, "dossier refusé"),
            (("--dossier", self.imp + "/pilote-hp-m12w/"), 64, "dossier refusé"),
            (("--hp", "a;b"), 64, "nom de file invalide"),
            (("--inconnu",), 64, "argument inconnu"),
            (("--file",), 64, "demande un nom"),
        ]
        for args, code, message in cas:
            with self.subTest(args=args):
                r = self.installer(*args)
                self.assertEqual(r.returncode, code, r.stderr)
                self.assertIn(message, r.stderr)
                self.assert_aucune_modification()
        self.assertFalse(os.path.exists(self.dossier))

    def test_entrees_introuvables_ou_inadaptees(self):
        r = self.lancer(INSTALL, "--binaire", os.path.join(self.tmp, "absent"))
        self.assertEqual(r.returncode, 66, r.stderr)
        self.ecrire_binaire("#!/bin/sh\nexit 0\n")  # sort en 0, sans « usage: » : ce n'est pas rastertom12w
        r = self.installer()
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("ne s'exécute pas comme rastertom12w", r.stderr)
        self.ecrire_binaire(FILTRE_STUB)
        # MIGRÉ (installeur v2) : « --hp inexistante » n'est plus une erreur en soi (la file HP est facultative : un Mac sans le pilote
        # de HP n'en a pas). Ce qui reste vrai, et que ce cas verrouille toujours : sans file HP, sans imprimante trouvée et sans
        # --uri ni --en-attente, l'installeur REFUSE en 66 (il ne devine pas d'URI) et ne touche à rien.
        r = self.installer("--hp", "HP_Inexistante")
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("aucune imprimante M12w trouvée", r.stderr)
        # MIGRÉ : --ppd-hp (le PPD de HP à dériver) n'existe plus ; --ppd désigne le PPD à installer, et un PPD illisible est refusé
        r = self.installer("--ppd", os.path.join(self.tmp, "absent.ppd"))
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("PPD illisible", r.stderr)
        # Un PPD sans filtre raster (ou qui n'est pas le nôtre) : refusé, rien n'est créé
        sans = os.path.join(self.tmp, "sans-raster.ppd")
        ecrire(sans, '*PPD-Adobe: "4.3"\n*NickName: "x"\n')
        r = self.installer("--ppd", sans)
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("*cupsFilter", r.stderr)
        self.assert_rien_installe()
        self.assert_aucune_modification()

    def test_echec_de_lpadmin_retire_ce_que_le_passage_avait_cree(self):
        r = self.installer(FAKECUPS_ECHEC="lpadmin")
        self.assertEqual(r.returncode, 74, r.stderr)
        self.assertFalse(os.path.exists(self.dossier), "le dossier créé par ce passage doit disparaître")
        self.assert_hp_jamais_modifiee()

    def test_echec_de_lpadmin_pendant_une_mise_a_jour_garde_l_installation_existante(self):
        self.installe()
        # Seul `lpadmin -p` échoue : un retour arrière qui retirerait notre file existante (lpadmin -x) le pourrait donc.
        r = self.installer(FAKECUPS_ECHEC="lpadmin:-p")
        self.assertEqual(r.returncode, 74, r.stderr)
        self.assertTrue(os.path.isfile(os.path.join(self.dossier, "rastertom12w")), "l'installation précédente reste")
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    def test_une_file_qui_ne_vise_pas_le_meme_peripherique_est_une_erreur(self):
        r = self.installer(FAKECUPS_URI="usb://Autre/Imprimante")
        self.assertEqual(r.returncode, 70, r.stderr)
        self.assertIn("ne vise pas le périphérique voulu", r.stderr)

    def test_le_marqueur_d_encre_que_l_imprimante_rafraichit_seule_n_est_pas_une_derive(self):
        r = self.installer(FAKECUPS_MARQUEUR_BOUGE="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        r = self.desinstaller(FAKECUPS_MARQUEUR_BOUGE="1")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_derive_de_la_file_hp_detectee(self):
        r = self.installer(FAKECUPS_DERIVE=HP)
        self.assertEqual(r.returncode, 70, r.stderr)
        self.assertIn("a changé pendant l'installation", r.stderr)
        self.assert_hp_jamais_modifiee()

    def test_le_tampon_du_filtre_hp_compte_dans_l_empreinte(self):
        # Si le filtre HP lui-même change pendant qu'on installe, l'empreinte le voit : on le simule par un script de
        # test qui réécrit le filtre HP au moment de lpadmin.
        faux = os.path.join(self.bin, "lpadmin")
        reel = lire(faux)
        ecrire(faux, '#!/bin/sh\necho changé >> "%s/rastertozjs"\n' % self.hpdir + reel.split("\n", 1)[1])
        r = self.installer()
        self.assertEqual(r.returncode, 70, r.stderr)
        self.assertIn("a changé pendant l'installation", r.stderr)

    def test_refuse_sans_root(self):
        env = {k: v for k, v in self.env.items() if k != "M12W_TEST_SANS_ROOT"}
        r = subprocess.run(["/bin/bash", INSTALL, "--binaire", self.binaire], capture_output=True, text=True, env=env)
        self.assertEqual(r.returncode, 77, r.stderr)
        self.assert_rien_installe()

    def test_refuse_hors_macos(self):
        # Même en root et sous sudo : l'installeur ne sait faire que macOS (/Library/Printers, SIP, root:wheel).
        env = {k: v for k, v in self.env.items() if k != "M12W_TEST_SANS_ROOT"}
        env["FAKE_UNAME"] = "Linux"
        env["SUDO_USER"] = "sam"
        for script, args in ((INSTALL, ("--binaire", self.binaire)), (UNINSTALL, ())):
            with self.subTest(script=os.path.basename(script)):
                r = subprocess.run(["/bin/bash", script, *args], capture_output=True, text=True, env=env)
                self.assertEqual(r.returncode, 77, r.stderr)
                self.assertIn("que sur macOS", r.stderr)
        self.assert_rien_installe()

    @unittest.skipIf(os.geteuid() == 0, "ce test suppose un utilisateur sans privilège")
    def test_refuse_sans_root_meme_sous_un_nom_sudo(self):
        # SUDO_USER présent mais uid ≠ 0 (un sudo qui n'a pas élevé) : c'est le contrôle d'uid qui doit refuser, pas SUDO_USER absent.
        env = {k: v for k, v in self.env.items() if k != "M12W_TEST_SANS_ROOT"}
        env["SUDO_USER"] = "sam"
        for script, args in ((INSTALL, ("--binaire", self.binaire)), (UNINSTALL, ())):
            with self.subTest(script=os.path.basename(script)):
                r = subprocess.run(["/bin/bash", script, *args], capture_output=True, text=True, env=env)
                self.assertEqual(r.returncode, 77, r.stderr)
                self.assertIn("à lancer par sudo", r.stderr)
        self.assert_rien_installe()

    def test_uri_imposee_remplace_celle_de_la_file_hp(self):
        uri = "socket://127.0.0.1:19188"
        r = self.installe_avec(uri)
        self.assertIn("imposé par --uri", r.stdout)
        self.assertIn("device-uri=" + uri, self.cups("lpoptions", "-p", FILE).stdout)
        self.assertIn("device-uri=" + URI_HP, self.cups("lpoptions", "-p", HP).stdout, "la file HP garde son périphérique")
        self.assert_hp_jamais_modifiee()

    def installe_avec(self, uri):
        r = self.installer("--uri", uri)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        return r

    def test_uri_invalide_refusee(self):
        for uri in ("usb", "a b://x", "socket://127.0.0.1 9100", "socket://x'y", 'socket://x"y', "://x", "Socket://x", ""):
            with self.subTest(uri=uri):
                r = self.installer("--uri", uri)
                self.assertEqual(r.returncode, 64, r.stderr)
                self.assertIn("URI invalide", r.stderr)
                self.assert_aucune_modification()
        self.assert_rien_installe()

    def test_aide(self):
        r = self.lancer(INSTALL, "-h")
        self.assertEqual(r.returncode, 0)
        self.assertIn("--a-blanc", r.stdout)


class TestUninstall(Banc):
    def test_install_puis_uninstall_laisse_la_file_hp_identique(self):
        """LE test de non-régression : la file HP d'origine, avant l'installation et après la désinstallation."""
        avant = self.etat_hp()
        ppd_avant = sorted(os.listdir(self.ppd))
        self.installe()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("identique à son état d'avant la première installation", r.stdout)
        self.assert_rien_installe()
        self.assertEqual(self.etat_hp(), avant)
        self.assertEqual(sorted(os.listdir(self.ppd)), ppd_avant)
        self.assert_hp_jamais_modifiee()
        self.assertEqual(self.cups("lpstat", "-p", HP).returncode, 0)

    def test_uninstall_deux_fois(self):
        self.installe()
        self.assertEqual(self.desinstaller().returncode, 0)
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("rien à désinstaller", r.stdout)
        self.assert_aucune_modification()

    def test_a_blanc_ne_change_rien(self):
        self.installe()
        self.vider_journal()
        r = self.desinstaller("--a-blanc")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("[à blanc] lpadmin -x " + FILE, r.stdout)
        self.assert_aucune_modification()
        self.assertTrue(os.path.isfile(os.path.join(self.dossier, "rastertom12w")))
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    def test_refuse_une_file_etrangere(self):
        autre = os.path.join(self.tmp, "autre.ppd")
        ecrire(autre, '*PPD-Adobe: "4.3"\n*NickName: "Autre imprimante"\n')
        self.cups("lpadmin", "-p", FILE, "-E", "-v", "socket://127.0.0.1:9100", "-P", autre)
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assert_aucune_modification()
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    def test_une_file_qui_ne_ressemble_au_notre_qu_a_moitie_n_est_pas_a_nous(self):
        for suffixe, dossier in ((True, os.path.join(self.imp, "ailleurs")), (False, self.dossier)):
            with self.subTest(suffixe=suffixe, dossier=dossier):
                self.file_etrangere(self.ppd_a_moitie_notre(suffixe, dossier))
                r = self.desinstaller()
                self.assertEqual(r.returncode, 73, r.stderr)
                self.assert_aucune_modification()
                self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0, "la file étrangère est restée")
                self.cups("lpadmin", "-x", FILE)

    def test_refuse_de_retirer_la_file_hp(self):
        r = self.desinstaller("--file", HP)
        self.assertEqual(r.returncode, 64, r.stderr)
        self.assertIn("ne peut pas être la file HP", r.stderr)
        self.assert_aucune_modification()
        self.assertEqual(self.cups("lpstat", "-p", HP).returncode, 0)

    def test_refuse_de_retirer_la_file_hp_ecrite_autrement(self):
        for nom in (HP.lower(), HP.upper()):
            with self.subTest(nom=nom):
                r = self.desinstaller("--file", nom)
                self.assertEqual(r.returncode, 64, r.stderr)
                self.assertIn("ne peut pas être la file HP", r.stderr)
                self.assert_aucune_modification()
        self.assertEqual(self.cups("lpstat", "-p", HP).returncode, 0)

    def test_une_file_qui_reste_apres_lpadmin_x_est_une_erreur(self):
        self.installe()
        r = self.desinstaller(FAKECUPS_IGNORE="lpadmin:-x")
        self.assertEqual(r.returncode, 70, r.stderr)
        self.assertIn("existe encore", r.stderr)

    def test_refuse_un_dossier_sans_marqueur(self):
        os.makedirs(self.dossier)
        ecrire(os.path.join(self.dossier, "rastertom12w"), "pas à nous\n")
        r = self.desinstaller()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertEqual(os.listdir(self.dossier), ["rastertom12w"])
        self.assert_aucune_modification()

    def test_refuse_tant_que_des_travaux_attendent(self):
        self.installe()
        self.modifier_file(FILE, jobs=[7, 8])
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 75, r.stderr)
        self.assertIn("cancel -a " + FILE, r.stderr)
        self.assertIn("2 travail(aux) attendent", r.stderr, "le nombre de travaux est dit")
        self.assertIn("RIEN n'a été coupé", r.stderr, "le message dit que rien n'a été coupé")
        self.assert_aucune_modification()
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER, "ni le filtre ni la copie du désinstalleur ne bougent")
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0, "la file est restée")

    def test_ne_vide_pas_un_dossier_qui_contient_autre_chose(self):
        self.installe()
        autre = os.path.join(self.dossier, "notes-de-sam.txt")
        ecrire(autre, "à garder\n")
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("n'est pas vide", r.stderr)
        self.assertEqual(os.listdir(self.dossier), ["notes-de-sam.txt"], "nos fichiers retirés, le sien gardé")
        self.assertNotEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    def test_derive_de_la_file_hp_detectee(self):
        self.installe()
        r = self.desinstaller(FAKECUPS_DERIVE=HP)
        self.assertEqual(r.returncode, 70, r.stderr)
        self.assertIn("a changé pendant la désinstallation", r.stderr)

    def test_un_changement_de_sam_entre_temps_est_signale_sans_etre_une_faute(self):
        self.installe()
        self.modifier_file(HP, actif=False, changement=3000)  # Sam met la file HP en pause entre-temps
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("diffère de son état d'avant la première installation", r.stderr)
        self.assert_hp_jamais_modifiee()


class TestGardeFou(unittest.TestCase):
    """`muter` : la barrière entre les scripts et les commandes qui modifient CUPS."""

    stubs = None

    @classmethod
    def setUpClass(cls):
        # Des doublures devant les VRAIES commandes CUPS : un cas qui franchirait la garde par erreur ne doit pas toucher le CUPS
        # de la machine qui lance les tests (premier essai de ce fichier : `cupsaccept -E` est passé et a VRAIMENT tourné).
        cls.stubs = tempfile.mkdtemp(prefix="garde-fou-stubs-m12w.")
        for cmd in COMMANDES_QUI_MODIFIENT:
            lanceur = os.path.join(cls.stubs, cmd)
            ecrire(lanceur, '#!/bin/sh\necho "stub-%s $*"\n' % cmd)
            os.chmod(lanceur, 0o755)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.stubs, True)

    def muter(self, hp, *commande):
        env = dict(os.environ, M12W_TEST_SANS_ROOT="1", PATH=self.stubs + os.pathsep + os.environ["PATH"])
        return subprocess.run(["/bin/bash", "-c", '. "%s"; HP=%s; muter "$@"; echo "rc=$?"' % (LIB, hp), "bash", *commande],
                              capture_output=True, text=True, env=env)

    def test_refuse_la_file_hp(self):
        for cmd in (("lpadmin", "-p", HP), ("lpadmin", "-x", HP), ("cancel", "-a", HP), ("cupsdisable", HP), ("lp", "-d", HP)):
            with self.subTest(cmd=cmd):
                r = self.muter(HP, *cmd)
                self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
                self.assertIn("vise la file HP", r.stderr)
                self.assertNotIn("rc=0", r.stdout)

    def test_refuse_la_file_hp_ecrite_autrement(self):
        # Les noms de file CUPS ignorent la casse ; `-pNOM` et `-dNOM` sont la même option que `-p NOM` ; NOM-482 est un travail
        # de cette file (cancel NOM-482 l'annule).
        cas = (
            ("lpadmin", "-p", HP.lower()), ("lpadmin", "-x", HP.upper()), ("cancel", "-a", "Hp_LaserJet_Pro_M12W"),
            ("lpadmin", "-p" + HP), ("lp", "-d" + HP.lower()), ("cancel", HP + "-482"), ("cancel", HP.lower() + "-7"),
            ("cancel", "-a" + HP + "-9"), ("lp", "-d", HP + "/Draft"), ("cancel", "-a", HP.lower() + "/x"), ("lpadmin", "-x", HP + "/"),
        )
        for cmd in cas:
            with self.subTest(cmd=cmd):
                r = self.muter(HP, *cmd)
                self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
                self.assertIn("vise la file HP", r.stderr)
                self.assertNotIn("rc=0", r.stdout)

    def test_laisse_passer_notre_file_qui_commence_par_le_nom_hp(self):
        # NOTRE file s'appelle HP_LaserJet_Pro_M12w_natif : elle commence par le nom HP sans le désigner. Un « - » suivi d'autre
        # chose que des chiffres n'est pas un numéro de travail non plus.
        with tempfile.TemporaryDirectory(prefix="garde-fou-m12w.") as t:
            stub = os.path.join(t, "lpadmin")
            ecrire(stub, '#!/bin/sh\necho "stub-lpadmin $*"\n')
            os.chmod(stub, 0o755)
            env = dict(os.environ, M12W_TEST_SANS_ROOT="1", PATH=t + os.pathsep + os.environ["PATH"])
            for args in (("-p", HP + "_natif"), ("-x", HP + "_natif"), ("-p", "A" * 63),
                         ("-p", "AUTRE", "-D", "HP LaserJet Pro M12w (pilote natif arm64)")):
                with self.subTest(args=args):
                    r = subprocess.run(["/bin/bash", "-c", '. "%s"; HP=%s; muter lpadmin "$@"; echo "rc=$?"' % (LIB, HP), "bash", *args],
                                       capture_output=True, text=True, env=env)
                    self.assertIn("rc=0", r.stdout, r.stdout + r.stderr)
                    self.assertIn("stub-lpadmin " + " ".join(args), r.stdout)

    def test_laisse_passer_chaque_forme_permise_sur_une_autre_file(self):
        # Le revers des refus : chaque forme que les scripts emploient passe, sur un nom de file qui n'est pas celui de HP, et
        # c'est bien la commande demandée (derrière sa doublure) qui part, avec ses arguments.
        cas = (
            ("cancel", "-a", "AUTRE_FILE"), ("lp", "-d", "AUTRE_FILE", "f.pdf"), ("lp", "-d", "AUTRE_FILE", "-o", "sides=one-sided", "f.pdf"),
            ("lpadmin", "-x", "AUTRE_FILE"), ("lpadmin", "-p", "AUTRE_FILE", "-E", "-v", "usb://x"),
            ("cupsenable", "AUTRE_FILE"), ("cupsdisable", "AUTRE_FILE"), ("cupsaccept", "AUTRE_FILE"), ("cupsreject", "AUTRE_FILE"),
        )
        for cmd in cas:
            with self.subTest(cmd=cmd):
                r = self.muter(HP, *cmd)
                self.assertIn("rc=0", r.stdout, r.stdout + r.stderr)
                self.assertIn("stub-%s %s" % (cmd[0], " ".join(cmd[1:])), r.stdout)

    def test_nom_est_hp_un_tiret_suivi_de_chiffres_seulement(self):
        # `muter` n'accepte plus de tiret dans un nom de file (voir plus bas), mais nom_est_hp sert aussi à install.sh et à
        # uninstall.sh, et sa règle « NOM-<chiffres> est un travail de la file HP, NOM-<autre chose> n'en est pas un » reste vraie.
        for nom, attendu in ((HP + "-482", 0), (HP.lower() + "-7", 0), (HP + "-natif", 1), (HP + "-12a", 1), (HP + "-", 1),
                             (HP + "_natif", 1), ("AUTRE", 1), (HP + "/Draft", 0)):
            with self.subTest(nom=nom):
                r = subprocess.run(["/bin/bash", "-c", '. "%s"; HP=%s; nom_est_hp "$1"' % (LIB, HP), "bash", nom],
                                   capture_output=True, text=True, env=dict(os.environ, M12W_TEST_SANS_ROOT="1"))
                self.assertEqual(r.returncode, attendu, r.stdout + r.stderr)

    def test_refuse_une_cible_qui_n_est_pas_un_nom_de_file(self):
        # Ces commandes ont la BONNE forme (`cancel -a X`, `lp -d X`, `lpadmin -p|-x X`, `cupsXXX X`) mais X n'est pas un nom :
        # `cancel -a -x` annule les travaux de TOUTES les files, HP comprise (revue Codex, 23/10). Un nom de file, c'est lettres,
        # chiffres et soulignés, rien d'autre : ni option, ni vide, ni saut de ligne caché (grep jugerait la 1re ligne seule).
        mauvais = ("-x", "-", "--", "", "a\n-x", "a b", "a;b", "a*", "*", "A" * 64, "é", "../x", "-a")
        formes = (("cancel", "-a"), ("lp", "-d"), ("lpadmin", "-p"), ("lpadmin", "-x"))
        for cible in mauvais:
            for forme in formes:
                with self.subTest(cmd=forme + (cible,)):
                    r = self.muter(HP, *forme, cible, *(("f.pdf",) if forme[0] == "lp" else ()))
                    self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
                    self.assertNotIn("rc=0", r.stdout)
                    self.assertNotIn("stub-", r.stdout, "la commande a été lancée")
        for cmd in ("cupsenable", "cupsdisable", "cupsaccept", "cupsreject"):
            for cible in ("", "a\n-x", "a b", "A" * 64):
                with self.subTest(cmd=(cmd, cible)):
                    r = self.muter(HP, cmd, cible)
                    self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
                    self.assertNotIn("stub-", r.stdout)
        # le cas exact du constat : même avec le nom HP absent de la ligne, la forme seule ne suffit pas
        r = self.muter(HP, "cancel", "-a", "-x")
        self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
        self.assertIn("n'est pas un nom de file", r.stderr)

    def test_refuse_les_formes_qui_ne_nomment_aucune_file(self):
        # Sans file nommée, la commande vise la file PAR DÉFAUT, qui est celle de HP chez Sam : aucun argument ne la désigne, la
        # comparaison de noms ne peut pas le voir. Seules les formes employées par les scripts passent.
        cas = (
            ("lp", "fichier.pdf"), ("lp", "-o", "sides=one-sided", "-d", "AUTRE_FILE", "f.pdf"), ("lp", "-d"),
            ("cancel", "482"), ("cancel", "-u", "sam"), ("cancel", "-a"), ("cancel", "-a", "A", "B"),
            ("lpadmin", "-d", "AUTRE_FILE"), ("lpadmin", "-p"), ("lpadmin", "-pAUTRE_FILE"), ("lpadmin",),
            ("cupsenable",), ("cupsdisable", "A", "B"), ("cupsaccept", "-E"),
        )
        for cmd in cas:
            with self.subTest(cmd=cmd):
                r = self.muter(HP, *cmd)
                self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
                self.assertIn("permis", r.stderr)
                self.assertNotIn("rc=0", r.stdout)

    def test_refuse_tout_sans_nom_de_file_hp(self):
        # Une garde qui ne compare à rien laisserait tout passer : sans nom HP connu, `muter` refuse.
        r = self.muter("", "lpadmin", "-p", "AUTRE_FILE")
        self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
        self.assertIn("nom de la file HP inconnu", r.stderr)

    def test_refuse_les_commandes_hors_liste(self):
        for cmd in (("rm", "-rf", "/tmp/x"), ("sh", "-c", "true"), ("lpoptions", "-p", "x", "-o", "a=b")):
            with self.subTest(cmd=cmd):
                r = self.muter(HP, *cmd)
                self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
                self.assertIn("hors de la liste", r.stderr)

    def test_laisse_passer_une_autre_file(self):
        with tempfile.TemporaryDirectory(prefix="garde-fou-m12w.") as t:
            stub = os.path.join(t, "lpadmin")
            ecrire(stub, '#!/bin/sh\necho "stub-lpadmin $*"\n')
            os.chmod(stub, 0o755)
            env = dict(os.environ, M12W_TEST_SANS_ROOT="1", PATH=t + os.pathsep + os.environ["PATH"])
            r = subprocess.run(["/bin/bash", "-c", '. "%s"; HP=%s; muter lpadmin -p AUTRE_FILE; echo "rc=$?"' % (LIB, HP)],
                               capture_output=True, text=True, env=env)
            self.assertIn("stub-lpadmin -p AUTRE_FILE", r.stdout)
            self.assertIn("rc=0", r.stdout)


if __name__ == "__main__":
    unittest.main()
