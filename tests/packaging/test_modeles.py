"""Les six modèles (M12w testée ; M12a, M11a, M11w, M13c, M13cw « untested »), contre le faux CUPS : rien n'est écrit hors du dossier temporaire.

Ce que ce fichier verrouille :
  1. le tableau des modèles de lib-m12w.sh (généré par `cargo xtask ppd`) dit la même chose que le fichier de données et que les attendus
     ci-dessous, ÉCRITS À LA MAIN : UN PPD PAR MODÈLE (six), chacun avec son nom, son `*Product` et son 1284DeviceID, les trois modèles
     d'un même identifiant USB (03f0:952a : M12w, M11w, M13cw ; 03f0:942a : M12a, M11a, M13c) ayant chacun le sien ;
  2. pour chaque modèle branché en USB, install.sh crée la file HP_LaserJet_Pro_<MDL>_natif avec le BON PPD (celui de CE modèle, aucun
     autre) et la file HP du même modèle n'est jamais écrite ;
  3. `--modele`, `--en-attente`, deux modèles branchés (refus : le script ne choisit pas), un modèle inconnu (refus) ;
  4. `--sans-file` pose les six PPD (un seul avec --modele), refuse un fichier étranger sans rien écrire, et uninstall.sh les
     retire tous, sans toucher la file HP ;
  5. le diagnostic.sh du dépôt est posé dans le dossier d'installation (0755) ;
  6. une MUTATION de la règle principale (le choix du PPD selon le modèle) est détectée : la même vérification, rejouée sur une
     bibliothèque où la M13cw désigne le PPD de la M12w (ou la M11a celui de la M12a), échoue ;
  7. une MISE À JOUR : une file créée en v0.2.0 (PPD « famille », trois `*Product`) et les PPD de Réglages de la v0.2.0 sont remplacés
     par le PPD exact du modèle, sans recréer la file ; `uninstall.sh` retrouve les PPD de la v0.2.0 comme les nouveaux."""
import os
import re
import shutil
import stat
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_install import INSTALL, LIB, PPD_HP, RACINE, Banc, ecrire, lire  # noqa: E402
from test_install_sans_hp import FIXTURES, Fixtures  # noqa: E402

DONNEES = os.path.join(RACINE, "data", "options-m12w.txt")

# mdl -> (fixture lpinfo, famille, nom de modèle du PPD, identifiant USB, état, URI figée de la fixture). ÉCRIT À LA MAIN.
MODELES = {
    "M12w": ("avec-serie.txt", "m12w", "HP LaserJet Pro M12w", "03f0:952a", "tested", "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=000000000FAKE0001"),
    "M11w": ("m11w.txt", "m11w", "HP LaserJet Pro M11w", "03f0:952a", "untested", "usb://HP/HP%20LaserJet%20Pro%20M11w?serial=000000000FAKE0013"),
    "M13cw": ("m13cw.txt", "m13cw", "HP LaserJet Pro M13cw", "03f0:952a", "untested", "usb://HP/HP%20LaserJet%20Pro%20M13cw?serial=000000000FAKE0015"),
    "M12a": ("m12a.txt", "m12a", "HP LaserJet Pro M12a", "03f0:942a", "untested", "usb://HP/HP%20LaserJet%20Pro%20M12a?serial=000000000FAKE0011"),
    "M11a": ("m11a.txt", "m11a", "HP LaserJet Pro M11a", "03f0:942a", "untested", "usb://HP/HP%20LaserJet%20Pro%20M11a?serial=000000000FAKE0012"),
    "M13c": ("m13c.txt", "m13c", "HP LaserJet Pro M13c", "03f0:942a", "untested", "usb://HP/HP%20LaserJet%20Pro%20M13c?serial=000000000FAKE0014"),
}
# Un PPD par modèle ; les noms de la M12w et de la M12a sont ceux de la v0.2.0 (leurs PPD de Réglages et leurs files les retrouvent).
PPD_SYSTEME = {m: "HP_LaserJet_Pro_%s_natif.ppd" % m for m in MODELES}
PPD_DEPOT = {m: "%s-natif.ppd" % m.lower() for m in MODELES}
FIXTURE_V020 = {"w": os.path.join(RACINE, "tests", "fixtures", "ppd-v0.2.0-famille-w.ppd"), "a": os.path.join(RACINE, "tests", "fixtures", "ppd-v0.2.0-famille-a.ppd")}
FAMILLE_V020 = {"M12w": "w", "M11w": "w", "M13cw": "w", "M12a": "a", "M11a": "a", "M13c": "a"}


def bash(code, *args):
    """Le code shell joué après avoir chargé la bibliothèque : (code de retour, sortie standard)."""
    env = dict(os.environ, M12W_TEST_SANS_ROOT="1")
    r = subprocess.run(["/bin/bash", "-c", '. "$1"; shift; ' + code, "bash", LIB, *args], capture_output=True, text=True, env=env, timeout=30)
    return r.returncode, r.stdout


class TestTableau(unittest.TestCase):
    def test_les_six_modeles_et_rien_d_autre(self):
        code, sortie = bash("mdls_connus")
        self.assertEqual(code, 0)
        self.assertEqual(sorted(sortie.split()), sorted(MODELES))

    def test_chaque_ligne_dit_ce_que_les_ppd_de_hp_disent(self):
        for mdl, (_, famille, _, usb, etat, _) in MODELES.items():
            with self.subTest(modele=mdl):
                self.assertEqual(bash("modele_champ " + mdl + " 2")[1].strip(), famille)
                self.assertEqual(bash("modele_champ " + mdl + " 4")[1].strip(), usb)
                self.assertEqual(bash("modele_champ " + mdl + " 7")[1].strip(), etat)
                self.assertEqual(bash("ppd_systeme_de " + mdl)[1].strip(), PPD_SYSTEME[mdl])
                self.assertEqual(bash("ppd_depot_de " + mdl)[1].strip(), PPD_DEPOT[mdl])
        # six PPD de Réglages distincts : aucun modèle n'en partage un
        self.assertEqual(len(set(PPD_SYSTEME.values())), 6)
        self.assertEqual(sorted(bash("ppds_systeme_noms")[1].split()), sorted(PPD_SYSTEME.values()))

    def test_seule_la_m12w_est_testee(self):
        self.assertEqual([m for m, v in MODELES.items() if v[4] == "tested"], ["M12w"])

    def test_le_tableau_est_celui_du_fichier_de_donnees(self):
        """Contrôle indépendant du vérificateur Rust : les `modele|` du fichier de données sont les mêmes MDL, dans les mêmes familles."""
        attendu = {}
        for ligne in lire(DONNEES).splitlines():
            champs = ligne.split("|")
            if champs[0] == "modele":
                attendu[champs[2].split()[-1]] = (champs[1], champs[4])
        self.assertEqual(attendu, {m: (v[1], v[4]) for m, v in MODELES.items()})

    def test_mdl_de_uri_mot_entier_sans_casse_et_sans_le_numero_de_serie(self):
        cas = {
            "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=X": "M12w",
            "usb://hp/hp%20laserjet%20pro%20m13cw": "M13cw",
            "usb://HP/HP%20LaserJet%20Pro%20M13C": "M13c",
            "usb://HP/HP%20LaserJet%20Pro%20M404dn?serial=M12w": "",
            "usb://HP/HP%20LaserJet%20Pro%20M12wx": "",
            "usb://HP/HP%20LaserJet%20Pro%20xM11a": "",
        }
        for uri, attendu in cas.items():
            with self.subTest(uri=uri):
                self.assertEqual(bash('mdl_de_uri "$1"', uri)[1], attendu)

    def test_noms_par_defaut_derives_du_mdl(self):
        self.assertEqual(bash("hp_defaut_de M12a")[1], "HP_LaserJet_Pro_M12a")
        self.assertEqual(bash("file_defaut_de M13cw")[1], "HP_LaserJet_Pro_M13cw_natif")
        self.assertEqual(bash("uri_en_attente M11a")[1], "usb://HP/HP%20LaserJet%20Pro%20M11a")


class Base(Fixtures, Banc):
    avec_file_hp = False

    def setUp(self):
        super().setUp()
        self.ppd_systeme_dir = os.path.join(self.imp, "PPDs", "Contents", "Resources")

    def file_de(self, mdl):
        return "HP_LaserJet_Pro_%s_natif" % mdl

    def ppd_de_la_file(self, mdl):
        return lire(os.path.join(self.ppd, self.file_de(mdl) + ".ppd"))

    def modifs(self):
        return [l for l in self.journal() if l[0] in ("lpadmin", "cancel", "cupsenable", "cupsdisable", "cupsaccept", "cupsreject", "lp")]

    def assert_ppd_du_modele(self, texte, mdl):
        """Le PPD d'une file (ou de Réglages) est celui de CE modèle : son nom, son NickName, son Product et son 1284, et aucun autre modèle."""
        _, _, nom_ppd, _, _, _ = MODELES[mdl]
        self.assertIn('*ModelName: "%s"\n' % nom_ppd, texte)
        self.assertIn('*NickName: "%s (natif arm64)"\n' % nom_ppd, texte)
        self.assertIn('*Product: "(HP LaserJet Pro %s)"\n' % mdl, texte)
        self.assertIn('*1284DeviceID: "MANUFACTURER:Hewlett-Packard;MODEL:HP LaserJet Pro %s"\n' % mdl, texte)
        self.assertEqual(texte.count("\n*Product:"), 1, "un seul *Product : celui du modèle")
        self.assertEqual(texte.count("\n*1284DeviceID:"), 1, "un seul 1284DeviceID : celui du modèle")
        for m in MODELES:
            if m != mdl:
                self.assertNotIn('*Product: "(HP LaserJet Pro %s)"' % m, texte, "le PPD d'un autre modèle ne doit pas être posé")


class TestInstallParModele(Base):
    def test_diagnostic_pose_0755_et_identique_au_depot(self):
        self.lpinfo("avec-serie.txt")
        self.installe()
        chemin = os.path.join(self.dossier, "diagnostic.sh")
        self.assertEqual(lire(chemin), lire(os.path.join(RACINE, "packaging", "diagnostic.sh")))
        self.assertEqual(stat.S_IMODE(os.stat(chemin).st_mode), 0o755)

    def test_modele_inconnu_refuse_et_rien_n_est_ecrit(self):
        for valeur in ("M1132", "M12", "M12wx", "", "M12w;rm"):
            with self.subTest(valeur=valeur):
                r = self.installer("--modele", valeur)
                self.assertEqual(r.returncode, 64, r.stderr)
                self.assertRegex(r.stderr, "modèle inconnu|demande un modèle")
                self.assertFalse(os.path.exists(self.dossier))
                self.assertEqual(self.modifs(), [])

    def test_modele_impose_sans_casse_et_en_attente(self):
        r = self.installer("--modele", "m13C", "--en-attente")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.uri_de(self.file_de("M13c")), "usb://HP/HP%20LaserJet%20Pro%20M13c")
        self.assert_ppd_du_modele(self.ppd_de_la_file("M13c"), "M13c")
        self.assertIn("ATTENTION : la file vise l'URI d'attente", r.stdout)

    def test_sans_imprimante_ni_indice_la_m12w_et_le_refus_dit_le_modele(self):
        r = self.installer()
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("aucune imprimante M12w trouvée", r.stderr)
        self.assertIn("--modele MDL", r.stderr)
        r = self.installer("--modele", "M11a")
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("aucune imprimante M11a trouvée", r.stderr)
        self.assertEqual(self.modifs(), [])

    def test_deux_modeles_branches_le_script_ne_choisit_pas(self):
        self.lpinfo("m12a-et-m12w.txt")
        r = self.installer()
        self.assertEqual(r.returncode, 64, r.stderr)
        self.assertIn("plusieurs imprimantes", r.stderr)
        self.assertFalse(os.path.exists(self.dossier))
        self.assertEqual(self.modifs(), [])

    def test_deux_modeles_branches_modele_impose_prend_le_sien(self):
        self.lpinfo("m12a-et-m12w.txt")
        r = self.installer("--modele", "M12a")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.uri_de(self.file_de("M12a")), MODELES["M12a"][5])
        self.assertNotEqual(self.cups("lpstat", "-p", self.file_de("M12w")).returncode, 0, "la M12w n'a pas de file")

    def test_uri_imposee_dit_le_modele(self):
        r = self.installer("--uri", "usb://HP/HP%20LaserJet%20Pro%20M11a?serial=ZZ")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assert_ppd_du_modele(self.ppd_de_la_file("M11a"), "M11a")
        # une URI sans modèle (un écouteur local) : la M12w, sans interroger lpinfo
        self.vider_journal()
        r = self.installer("--uri", "socket://127.0.0.1:9100")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual([l for l in self.journal() if l[0] == "lpinfo"], [], "l'URI imposée dispense de chercher l'imprimante")
        self.assert_ppd_du_modele(self.ppd_de_la_file("M12w"), "M12w")


def fabriquer(mdl):
    fixture, _, _, _, etat, uri = MODELES[mdl]

    def branchee(self):
        self.lpinfo(fixture)
        r = self.installe()
        file = self.file_de(mdl)
        self.assertIn("OK : file « %s » prête" % file, r.stdout)
        self.assertIn("modèle             : %s" % mdl, r.stdout)
        self.assertEqual(self.uri_de(file), uri)
        self.assert_ppd_du_modele(self.ppd_de_la_file(mdl), mdl)
        self.assertIn("(natif arm64)", self.ppd_de_la_file(mdl))
        self.assertIn('"application/vnd.cups-raster 100 %s/rastertom12w"' % self.dossier, self.ppd_de_la_file(mdl))
        self.assertIn("file=" + file, lire(os.path.join(self.dossier, ".pilote-hp-m12w")))
        # une seule file, la nôtre ; aucune file d'un autre modèle
        for autre in MODELES:
            if autre != mdl:
                self.assertNotEqual(self.cups("lpstat", "-p", self.file_de(autre)).returncode, 0)

    def avec_file_hp_du_modele(self):
        """La file HP du modèle existe (nom par défaut HP_LaserJet_Pro_<MDL>) : même périphérique, et elle n'est JAMAIS écrite."""
        hp = "HP_LaserJet_Pro_" + mdl
        ppd = os.path.join(self.tmp, "hp.ppd")
        ecrire(ppd, PPD_HP.format(hp=self.hpdir))
        self.assertEqual(self.cups("lpadmin", "-p", hp, "-E", "-v", uri, "-P", ppd).returncode, 0)
        self.vider_journal()
        avant = lire(os.path.join(self.fake, "etat.json"))
        r = self.installe()
        self.assertIn("la file HP « %s » est identique à l'octet près" % hp, r.stdout)
        self.assertEqual(self.uri_de(self.file_de(mdl)), uri, "le périphérique de la file HP")
        self.assert_ppd_du_modele(self.ppd_de_la_file(mdl), mdl)
        for ligne in self.modifs():
            self.assertNotIn(hp, ligne, "une commande qui modifie CUPS vise la file HP : %s" % " ".join(ligne))
        apres = lire(os.path.join(self.fake, "etat.json"))
        import json
        self.assertEqual(json.loads(avant)["files"][hp], json.loads(apres)["files"][hp])
        # et la désinstallation retire notre file, jamais la file HP
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertNotEqual(self.cups("lpstat", "-p", self.file_de(mdl)).returncode, 0)
        self.assertEqual(self.cups("lpstat", "-p", hp).returncode, 0, "la file HP est restée")
        for ligne in self.modifs():
            self.assertNotIn(hp, ligne)

    return branchee, avec_file_hp_du_modele


for _mdl in MODELES:
    _a, _b = fabriquer(_mdl)
    setattr(TestInstallParModele, "test_%s_branchee_cree_sa_file_avec_le_bon_ppd" % _mdl, _a)
    setattr(TestInstallParModele, "test_%s_la_file_hp_du_modele_n_est_jamais_ecrite" % _mdl, _b)


class TestSansFileEtDesinstallation(Base):
    def sans_file(self, *args):
        return self.installer("--sans-file", *args)

    def ppds_poses(self):
        if not os.path.isdir(self.ppd_systeme_dir):
            return []
        return sorted(os.listdir(self.ppd_systeme_dir))

    def test_sans_modele_les_six_ppd(self):
        r = self.sans_file()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.ppds_poses(), sorted(PPD_SYSTEME.values()))
        for mdl in MODELES:
            with self.subTest(modele=mdl):
                self.assert_ppd_du_modele(lire(os.path.join(self.ppd_systeme_dir, PPD_SYSTEME[mdl])), mdl)
        self.assertEqual(self.modifs(), [], "aucune commande qui modifie CUPS")
        self.assertEqual([l for l in self.journal() if l[0] == "lpinfo"], [], "--sans-file ne cherche rien")
        for mdl in MODELES:
            self.assertIn("HP LaserJet Pro %s (natif arm64)" % mdl, r.stdout)
        self.assertIn(os.path.join(self.dossier, "diagnostic.sh"), r.stdout)

    def test_avec_modele_un_seul_ppd(self):
        for mdl, nom in (("M13cw", PPD_SYSTEME["M13cw"]), ("M11a", PPD_SYSTEME["M11a"])):
            with self.subTest(modele=mdl):
                self.assertEqual(self.desinstaller().returncode, 0)
                r = self.sans_file("--modele", mdl)
                self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
                self.assertEqual(self.ppds_poses(), [nom])
                self.assertIn("modèle             : %s" % mdl, r.stdout)

    def test_un_fichier_etranger_sous_le_nom_de_l_un_des_six_refuse_sans_rien_ecrire(self):
        os.makedirs(self.ppd_systeme_dir)
        etranger = os.path.join(self.ppd_systeme_dir, PPD_SYSTEME["M11a"])
        ecrire(etranger, '*PPD-Adobe: "4.3"\n*NickName: "Autre pilote"\n')
        r = self.sans_file()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertIn(PPD_SYSTEME["M11a"], r.stderr)
        self.assertEqual(self.ppds_poses(), [PPD_SYSTEME["M11a"]], "les cinq autres PPD n'ont pas été écrits non plus")
        self.assertFalse(os.path.exists(self.dossier))
        self.assertEqual(lire(etranger), '*PPD-Adobe: "4.3"\n*NickName: "Autre pilote"\n')

    def test_la_desinstallation_retire_les_six_ppd_et_laisse_l_etranger(self):
        self.assertEqual(self.sans_file().returncode, 0)
        autre = os.path.join(self.ppd_systeme_dir, "Autre_pilote.ppd")
        ecrire(autre, '*PPD-Adobe: "4.3"\n*NickName: "Autre pilote (pas à nous)"\n')
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.ppds_poses(), ["Autre_pilote.ppd"])
        self.assertFalse(os.path.exists(self.dossier))

    def test_la_desinstallation_retire_les_files_ajoutees_avec_nos_ppd_jamais_la_file_hp(self):
        self.assertEqual(self.sans_file().returncode, 0)
        hp = "HP_LaserJet_Pro_M12a"
        ppd = os.path.join(self.tmp, "hp.ppd")
        ecrire(ppd, PPD_HP.format(hp=self.hpdir))
        self.cups("lpadmin", "-p", hp, "-E", "-v", "usb://HP/x", "-P", ppd)
        for nom, mdl in (("HP_LaserJet_Pro_M13cw_3", "M13cw"), ("HP_LaserJet_Pro_M12a_2", "M12a")):
            self.cups("lpadmin", "-p", nom, "-E", "-v", "usb://HP/y", "-P", os.path.join(self.ppd_systeme_dir, PPD_SYSTEME[mdl]))
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        for nom in ("HP_LaserJet_Pro_M13cw_3", "HP_LaserJet_Pro_M12a_2"):
            self.assertNotEqual(self.cups("lpstat", "-p", nom).returncode, 0, nom)
        self.assertEqual(self.cups("lpstat", "-p", hp).returncode, 0, "la file HP est restée")
        for ligne in self.modifs():
            self.assertNotIn(hp, ligne)
        self.assertEqual(self.ppds_poses(), [])


class TestMutationDuChoixDuPpd(Base):
    """LA règle principale : le MDL choisit le PPD. La vérification ci-dessous la contrôle pour les six modèles ; rejouée sur une
    bibliothèque MUTÉE (la M13cw désigne le PPD de la M12w, la M11a celui de la M12a), elle doit échouer, sinon elle ne prouvait rien."""

    def arbre(self, mutation=None):
        racine = os.path.join(self.tmp, "arbre")
        paquet = os.path.join(racine, "packaging")
        shutil.rmtree(racine, ignore_errors=True)
        os.makedirs(paquet)
        for nom in ("install.sh", "uninstall.sh", "lib-m12w.sh", "diagnostic.sh", *PPD_DEPOT.values()):
            shutil.copy(os.path.join(RACINE, "packaging", nom), paquet)
        ecrire(os.path.join(racine, "VERSION"), "1.0.0\n")
        if mutation is not None:
            lib = os.path.join(paquet, "lib-m12w.sh")
            texte = lire(lib)
            muté = mutation(texte)
            self.assertNotEqual(muté, texte, "la mutation ne change rien : elle ne prouverait rien")
            ecrire(lib, muté)
        return racine

    def ppds_choisis(self, racine):
        """{mdl: nom de modèle du PPD installé pour la file} ; une file qui ne s'installe pas donne None."""
        resultat = {}
        for mdl, (fixture, _, _, _, _, _) in MODELES.items():
            shutil.rmtree(self.dossier, ignore_errors=True)
            for autre in MODELES:
                self.cups("lpadmin", "-x", self.file_de_mdl(autre))
            self.lpinfo(fixture)
            r = self.lancer(os.path.join(racine, "packaging", "install.sh"), "--binaire", self.binaire)
            if r.returncode != 0:
                resultat[mdl] = None
                continue
            m = re.search(r'(?m)^\*ModelName: "(.*)"$', lire(os.path.join(self.ppd, self.file_de_mdl(mdl) + ".ppd")))
            resultat[mdl] = m.group(1) if m else None
        return resultat

    def file_de_mdl(self, mdl):
        return "HP_LaserJet_Pro_%s_natif" % mdl

    def attendu(self):
        return {mdl: v[2] for mdl, v in MODELES.items()}

    def test_la_verification_passe_sur_la_vraie_bibliotheque(self):
        self.assertEqual(self.ppds_choisis(self.arbre()), self.attendu())

    def test_la_mutation_du_ppd_de_la_m13cw_est_detectee(self):
        racine = self.arbre(lambda t: t.replace("|m13cw-natif.ppd|", "|m12w-natif.ppd|"))
        choisis = self.ppds_choisis(racine)
        self.assertNotEqual(choisis, self.attendu(), "la mutation devait changer le PPD choisi pour un modèle")
        self.assertEqual(choisis["M13cw"], "HP LaserJet Pro M12w", "la M13cw recevrait le PPD de la M12w")
        for mdl in ("M12w", "M11w", "M12a", "M11a", "M13c"):
            self.assertEqual(choisis[mdl], self.attendu()[mdl], "les autres modèles ne bougent pas")

    def test_la_mutation_du_ppd_de_la_m11a_est_detectee(self):
        racine = self.arbre(lambda t: t.replace("|m11a-natif.ppd|", "|m12a-natif.ppd|"))
        choisis = self.ppds_choisis(racine)
        self.assertEqual(choisis["M11a"], "HP LaserJet Pro M12a", "la M11a recevrait le PPD de la M12a")
        self.assertEqual(choisis["M12a"], "HP LaserJet Pro M12a")

    def test_la_mutation_du_mot_entier_est_detectee(self):
        """Seconde règle, la reconnaissance du MDL dans l'URI : sans le mot entier, « M12wx » serait pris pour une M12w."""
        mutee = self.arbre(lambda t: t.replace("[ \"$(minuscules \"${ligne%%|*}\")\" = \"$bas\" ] || continue",
                                               "case \"$bas\" in \"$(minuscules \"${ligne%%|*}\")\"*) ;; *) continue ;; esac"))
        code = subprocess.run(["/bin/bash", "-c", '. "$1"; mdl_de_uri "usb://HP/HP%20LaserJet%20Pro%20M12wx"',
                              "bash", os.path.join(mutee, "packaging", "lib-m12w.sh")],
                              capture_output=True, text=True, env=dict(os.environ, M12W_TEST_SANS_ROOT="1")).stdout
        self.assertEqual(code, "M12w", "mutant : « M12wx » est pris pour une M12w, la vraie règle le refuse")
        self.assertEqual(bash('mdl_de_uri "usb://HP/HP%20LaserJet%20Pro%20M12wx"')[1], "")


class TestMiseAJourDepuisLaV020(Base):
    """Une machine qui a la v0.2.0 : ses files ont le PPD « famille » (trois `*Product`), ses PPD de Réglages aussi. Mettre à jour =
    relancer l'installeur ; les noms de PPD de la M12w et de la M12a n'ont pas bougé, ceux des quatre autres modèles sont nouveaux."""

    def ancien_ppd(self, mdl):
        """Le PPD de la v0.2.0 pour ce modèle (celui de sa famille), avec le chemin du filtre de ce dossier d'installation."""
        texte = lire(FIXTURE_V020[FAMILLE_V020[mdl]])
        return texte.replace("/Library/Printers/pilote-hp-m12w/rastertom12w", self.dossier + "/rastertom12w")

    def test_une_file_de_la_v020_recoit_le_ppd_exact_sans_etre_recreee(self):
        for mdl in MODELES:
            with self.subTest(modele=mdl):
                self.desinstaller()
                fixture, _, _, _, _, uri = MODELES[mdl]
                self.lpinfo(fixture)
                self.assertEqual(self.installe().returncode, 0)
                chemin = os.path.join(self.ppd, self.file_de(mdl) + ".ppd")
                # l'état d'une machine v0.2.0 : le PPD « famille » dans la file
                ecrire(chemin, self.ancien_ppd(mdl))
                self.assertEqual(lire(chemin).count("\n*Product:"), 3)
                self.vider_journal()
                r = self.installe()
                self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
                self.assertIn("(mise à jour de notre file)", r.stdout)
                self.assert_ppd_du_modele(self.ppd_de_la_file(mdl), mdl)
                self.assertEqual(self.uri_de(self.file_de(mdl)), uri)
                self.assertEqual([l for l in self.modifs() if l[0] == "lpadmin" and "-x" in l], [], "la file n'a pas été supprimée puis recréée")

    def test_les_ppd_de_reglages_de_la_v020_sont_remplaces_et_les_quatre_nouveaux_poses(self):
        os.makedirs(self.ppd_systeme_dir)
        for mdl in ("M12w", "M12a"):
            ecrire(os.path.join(self.ppd_systeme_dir, PPD_SYSTEME[mdl]), self.ancien_ppd(mdl))
        r = self.installer("--sans-file")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(sorted(os.listdir(self.ppd_systeme_dir)), sorted(PPD_SYSTEME.values()))
        for mdl in MODELES:
            self.assert_ppd_du_modele(lire(os.path.join(self.ppd_systeme_dir, PPD_SYSTEME[mdl])), mdl)

    def test_la_desinstallation_retrouve_les_ppd_de_la_v020_comme_les_nouveaux(self):
        os.makedirs(self.ppd_systeme_dir)
        for mdl in ("M12w", "M12a"):
            ecrire(os.path.join(self.ppd_systeme_dir, PPD_SYSTEME[mdl]), self.ancien_ppd(mdl))
        # mise à jour partielle (un seul modèle) : la M12w est remplacée, le PPD de la v0.2.0 de la M12a reste tel quel
        self.assertEqual(self.installer("--sans-file", "--modele", "M12w").returncode, 0)
        self.assertEqual(lire(os.path.join(self.ppd_systeme_dir, PPD_SYSTEME["M12a"])), self.ancien_ppd("M12a"))
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(os.listdir(self.ppd_systeme_dir), [], "les PPD de la v0.2.0 et le nouveau sont partis")


if __name__ == "__main__":
    unittest.main()
