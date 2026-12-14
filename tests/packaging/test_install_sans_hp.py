"""install.sh v2 (T4) : sans python3, sans pilote HP, URI LUE dans `lpinfo -v`, dossier d'installation contrôlé avant d'être écrit.

Tout se joue contre le faux CUPS (fakecups.py) dans un dossier temporaire : aucun lp, aucun lpadmin réel, aucune écriture dans
/etc/cups ni /Library/Printers. Les sorties de `lpinfo -v` sont celles de tests/fixtures/lpinfo/ (figées, synthétiques).

Ce que ce fichier verrouille :
  1. AUCUN python3 : le PATH des scripts n'en a pas (contrôle positif : l'hôte en a un, un script qui en appellerait un échoue) ;
  2. l'ordre de recherche de l'URI : --uri, puis la file HP, puis la découverte USB (une seule imprimante), puis notre file ; et le
     refus clair quand rien ne désigne l'imprimante (code 66), quand il y en a plusieurs (64), quand lpinfo échoue (70) ;
  3. l'imprimante débranchée : refus par défaut, `--en-attente` crée la file sur l'URI d'attente, une relance branchée la remplace ;
  4. la file HP, quand elle existe, reste intacte et n'est même pas consultée si elle donne l'URI (pas de lpinfo) ; quand elle
     n'existe pas, l'installation et la désinstallation se passent d'elle ;
  5. constat (g) de l'audit : un dossier d'installation lien symbolique, de mauvais mode, d'un autre propriétaire ou à marque douteuse est
     refusé AVANT toute écriture. Les cas qui exigent root sont écrits et SAUTÉS EN CLAIR hors root (message sur la sortie d'erreur) ;
  6. le chemin du filtre est substitué en sed sans que `&`, `\\` ou `|` du dossier ne soient interprétés ;
  7. la mise à jour est un remplacement par renommage (un descripteur ouvert sur l'ancien binaire le lit encore) et écrit la version."""
import contextlib
import io
import os
import pwd
import grp
import re
import shutil
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_install import (  # noqa: E402
    CONTENU_DOSSIER, FILE, HP, INSTALL, LIB, RACINE, UNINSTALL, URI_HP, Banc, ecrire, lire, systeme_sans_python,
)

FIXTURES = os.path.join(RACINE, "tests", "fixtures", "lpinfo")
# Écrites à la main, pas calculées : voir l'en-tête de test_lpinfo_uri.py
URI_1 = "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=000000000FAKE0001"
URI_SANS_SERIE = "usb://HP/HP%20LaserJet%20Pro%20M12w"
URI_ATTENTE = "usb://HP/HP%20LaserJet%20Pro%20M12w"
SCRIPTS_SANS_PYTHON = ("install.sh", "uninstall.sh", "lib-m12w.sh")


def sauter_sans_root(test, raison):
    """Saut EN CLAIR : la raison va sur la sortie d'erreur ET dans le résultat. Jamais un `skipUnless` muet."""
    if os.geteuid() != 0:
        message = "SAUT %s : %s (exige root ; joué dans la VM, T5)" % (test.id(), raison)
        sys.stderr.write(message + "\n")
        raise unittest.SkipTest(message)


def code_sans_commentaire(chemin):
    """Les lignes d'un script sans leurs commentaires (un `#` en début de ligne ou après une espace)."""
    lignes = []
    for ligne in lire(chemin).splitlines():
        lignes.append(re.sub(r"(^|\s)#.*$", "", ligne))
    return "\n".join(lignes)


class Fixtures:
    def lpinfo(self, nom):
        """Branche le faux lpinfo sur une sortie figée : les variables d'environnement ne servent qu'à ce test."""
        self.env["FAKECUPS_LPINFO"] = os.path.join(FIXTURES, nom)

    def appels_lpinfo(self):
        return [l for l in self.journal() if l[0] == "lpinfo"]

    def uri_de(self, nom):
        for mot in self.cups("lpoptions", "-p", nom).stdout.split():
            if mot.startswith("device-uri="):
                return mot[len("device-uri="):]
        return None

    def modifications(self):
        return [l for l in self.journal() if l[0] in ("lpadmin", "cancel", "cupsenable", "cupsdisable", "cupsaccept", "cupsreject", "lp")]

    def arbre(self, version=None):
        """Une copie de ce que l'archive d'une version contient (scripts, PPD, VERSION) : l'installeur lit sa propre version là."""
        racine = os.path.join(self.tmp, "arbre")
        paquet = os.path.join(racine, "packaging")
        os.makedirs(paquet)
        for nom in ("install.sh", "uninstall.sh", "lib-m12w.sh", "diagnostic.sh", "m12w-natif.ppd", "m11w-natif.ppd", "m13cw-natif.ppd", "m12a-natif.ppd", "m11a-natif.ppd", "m13c-natif.ppd"):
            shutil.copy(os.path.join(RACINE, "packaging", nom), paquet)
        if version is not None:
            ecrire(os.path.join(racine, "VERSION"), version)
        return racine


# ============================================================================================================================
class TestSansPython(Fixtures, Banc):
    """Le PATH des scripts n'a pas python3 : ce qui passe ici n'en a pas besoin."""

    def sh(self, commande, env=None):
        return subprocess.run(["/bin/bash", "-c", commande], capture_output=True, text=True, env=env or self.env, timeout=30)

    def test_controle_positif_python3_absent_du_path_des_scripts_present_dans_celui_de_l_hote(self):
        absent = self.sh("command -v python3")
        self.assertNotEqual(absent.returncode, 0, "python3 est dans le PATH des scripts : %s" % absent.stdout)
        self.assertEqual(absent.stdout, "")
        # l'outillage de l'installeur, lui, est là (sinon « python3 absent » ne dirait rien : un PATH vide l'est aussi)
        for outil in ("sed", "grep", "install", "mv", "mktemp", "shasum", "stat", "tr", "cmp", "diff", "date", "id"):
            with self.subTest(outil=outil):
                r = self.sh("command -v " + outil)
                self.assertEqual(r.returncode, 0, "%s manque au PATH des scripts" % outil)
        # les commandes CUPS sont les doublures du test, jamais les vraies
        for cmd in ("lpstat", "lpadmin", "lpinfo", "lpoptions", "cancel", "lp"):
            with self.subTest(cmd=cmd):
                self.assertEqual(self.sh("command -v " + cmd).stdout.strip(), os.path.join(self.bin, cmd))
        # le même shell, avec le PATH de l'hôte, trouve python3 : le contrôle voit bien la différence
        hote = self.sh("command -v python3", env=dict(os.environ))
        if hote.returncode != 0:
            sys.stderr.write("SAUT contrôle de l'hôte : python3 n'est pas dans le PATH de l'hôte (le contrôle positif n'a pas de témoin)\n")
            self.skipTest("python3 n'est pas dans le PATH de l'hôte : pas de témoin positif")
        self.assertTrue(hote.stdout.strip().endswith("python3"))

    def test_un_script_qui_appellerait_python3_echouerait_ici(self):
        """Mutant : l'installeur du dépôt PLUS un appel à python3. Dans ce monde il doit échouer ; l'original, lui, réussit."""
        racine = self.arbre("1.0.0\n")
        install = os.path.join(racine, "packaging", "install.sh")
        original = lire(install)
        ligne = next(l for l in original.splitlines(True) if l.startswith('. "$ici/lib-m12w.sh"'))
        ecrire(install, original.replace(ligne, ligne + 'python3 -I -c "pass" || echec 99 "python3 manque"\n', 1))
        self.assertIn("echec 99", lire(install))
        self.lpinfo("avec-serie.txt")
        r = self.lancer(install, "--binaire", self.binaire)
        self.assertEqual(r.returncode, 99, r.stdout + r.stderr)
        self.assert_rien_installe()
        # l'original, copié de la même façon, réussit dans le même monde
        ecrire(install, original)
        r = self.lancer(install, "--binaire", self.binaire)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_la_bibliotheque_ramenerait_python3_sans_l_exception_de_test(self):
        """Pourquoi M12W_PATH_TEL_QUEL existe : sans lui, le complément de PATH de la bibliothèque (/usr/bin…) ressuscite python3."""
        if not os.path.exists("/usr/bin/python3"):
            sys.stderr.write("SAUT : /usr/bin/python3 n'existe pas sur cet hôte (le témoin du complément de PATH est impossible)\n")
            self.skipTest("/usr/bin/python3 absent de cet hôte")
        env = {k: v for k, v in self.env.items() if k != "M12W_PATH_TEL_QUEL"}
        r = self.sh('. "%s"; command -v python3' % LIB, env=env)
        self.assertEqual(r.stdout.strip(), "/usr/bin/python3", "le complément de PATH aurait dû ramener python3 : " + r.stderr)
        # avec l'exception, il reste absent
        r = self.sh('. "%s"; command -v python3' % LIB)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")

    def test_l_exception_de_test_n_existe_pas_en_production(self):
        """M12W_PATH_TEL_QUEL n'a d'effet que sous M12W_TEST_SANS_ROOT=1 : en production le PATH est complété comme avant."""
        env = {k: v for k, v in self.env.items() if k != "M12W_TEST_SANS_ROOT"}
        env["M12W_PATH_TEL_QUEL"] = "1"
        env["PATH"] = "/nulle/part"
        r = self.sh('. "%s"; printf "%%s" "$PATH"' % LIB, env=env)
        self.assertEqual(r.stdout, "/nulle/part:/usr/sbin:/usr/bin:/bin:/sbin")

    def test_les_scripts_d_installation_ne_citent_python3_qu_en_commentaire(self):
        for nom in SCRIPTS_SANS_PYTHON:
            with self.subTest(script=nom):
                self.assertNotRegex(code_sans_commentaire(os.path.join(RACINE, "packaging", nom)), r"python",
                                    "%s appelle python hors commentaire" % nom)

    def test_le_systeme_sans_python_n_a_ni_python_ni_cups_reels(self):
        noms = set(os.listdir(systeme_sans_python()))
        self.assertGreater(len(noms), 100, "le dossier de liens est quasi vide : le contrôle de l'absence de python3 ne dirait rien")
        for nom in noms:
            self.assertFalse(re.match(r"^(python|pip|pydoc|idle|lp|cancel|cups)", nom), nom)
        for nom in ("sed", "grep", "install"):
            self.assertIn(nom, noms)

    def test_installation_et_desinstallation_reussissent_sans_python3(self):
        r = self.installe()
        self.assertEqual(self.sh("command -v python3").returncode, 1)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assert_rien_installe()


# ============================================================================================================================
class TestSansFileHP(Fixtures, Banc):
    """Un Mac qui n'a jamais eu le pilote HP : pas de file HP, pas de PPD de HP."""

    avec_file_hp = False

    def test_imprimante_branchee_l_uri_est_lue_dans_lpinfo(self):
        self.lpinfo("avec-serie.txt")
        r = self.installe()
        self.assertEqual(self.uri_de(FILE), URI_1, "l'URI de la file est celle de lpinfo, octet pour octet")
        self.assertIn("la M12w branchée en USB", r.stdout)
        self.assertEqual(self.appels_lpinfo(), [["lpinfo", "--include-schemes", "usb", "-v"]], "USB seulement : pas de sonde réseau")
        self.assertEqual([l[:3] for l in self.modifications()], [["lpadmin", "-p", FILE]])
        self.assertIn("file HP            : (aucune", r.stdout)
        self.assertNotIn("identique à l'octet près", r.stdout, "pas de file HP : rien à affirmer sur elle")
        # l'empreinte d'origine est VIDE (rien à comparer), le marqueur et le binaire sont là
        self.assertEqual(os.path.getsize(os.path.join(self.dossier, "hp-avant.txt")), 0)
        self.assertEqual(self.cups("lpstat", "-p", HP).returncode, 1, "aucune file HP ne doit apparaître")

    def test_imprimante_sans_numero_de_serie(self):
        self.lpinfo("sans-serie.txt")
        self.installe()
        self.assertEqual(self.uri_de(FILE), URI_SANS_SERIE)

    def test_aucune_imprimante_refus_clair_et_rien_n_est_touche(self):
        for fixture in ("aucune.txt", "autre-marque.txt", "autre-modele-hp.txt"):
            with self.subTest(fixture=fixture):
                self.lpinfo(fixture)
                r = self.installer()
                self.assertEqual(r.returncode, 66, r.stderr)
                self.assertIn("aucune imprimante M12w trouvée", r.stderr)
                self.assertIn("--en-attente", r.stderr, "le refus dit la sortie de secours")
                self.assertIn("--uri", r.stderr)
                self.assert_rien_installe()
                self.assertEqual(self.modifications(), [])
                self.vider_journal()

    def test_pas_de_lpinfo_du_tout_meme_refus(self):
        # FAKECUPS_LPINFO absent : le faux lpinfo ne rend rien (rc 0), comme un Mac sans imprimante
        r = self.installer()
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assert_rien_installe()

    def test_deux_imprimantes_refus_sans_choisir_et_sans_livrer_les_series(self):
        self.lpinfo("deux-imprimantes.txt")
        r = self.installer()
        self.assertEqual(r.returncode, 64, r.stderr)
        self.assertIn("plusieurs M12w", r.stderr)
        self.assertIn("…0001", r.stderr)
        self.assertIn("…0002", r.stderr)
        self.assertNotIn("FAKE", r.stderr + r.stdout, "le numéro de série entier ne doit pas être livré")
        self.assert_rien_installe()
        self.assertEqual(self.modifications(), [])

    def test_uri_imposee_passe_avant_la_decouverte(self):
        self.lpinfo("deux-imprimantes.txt")  # ambigu : sans --uri ce serait un refus
        r = self.installer("--uri", "socket://127.0.0.1:9100")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.uri_de(FILE), "socket://127.0.0.1:9100")
        self.assertEqual(self.appels_lpinfo(), [], "--uri : lpinfo n'est pas appelé")

    def test_uri_lue_invalide_est_refusee_en_66(self):
        # une URI qui correspond à la M12w mais qui n'a pas la forme d'une URI (guillemet) : état inattendu, pas un argument
        ecrire(os.path.join(self.tmp, "lpinfo-guillemet.txt"), "direct usb://HP/HP%20LaserJet%20Pro%20M12w?serial=A'B\n")
        self.env["FAKECUPS_LPINFO"] = os.path.join(self.tmp, "lpinfo-guillemet.txt")
        r = self.installer()
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("URI invalide", r.stderr)
        self.assert_rien_installe()

    def test_lpinfo_qui_echoue_est_un_refus_pas_un_silence(self):
        self.lpinfo("avec-serie.txt")
        r = self.installer(FAKECUPS_ECHEC="lpinfo")
        self.assertEqual(r.returncode, 70, r.stderr)
        self.assertIn("lpinfo -v a échoué", r.stderr)
        self.assert_rien_installe()

    def test_en_attente_cree_la_file_sur_l_uri_d_attente_puis_une_relance_branchee_la_remplace(self):
        self.lpinfo("aucune.txt")
        r = self.installer("--en-attente")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.uri_de(FILE), URI_ATTENTE)
        self.assertIn("d'attente", r.stdout)
        self.assertIn("ATTENTION", r.stdout)
        self.assertIn("RELANCER", r.stdout)
        # l'URI d'attente est la forme de lpinfo SANS série (fixture), donc une forme que CUPS annonce, pas une forme inventée
        self.assertIn(" " + URI_ATTENTE + "\n", lire(os.path.join(FIXTURES, "sans-serie.txt")))
        # relance imprimante débranchée, SANS --en-attente : la file à nous garde son URI (pas de refus, pas de changement)
        self.vider_journal()
        r = self.installer()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.uri_de(FILE), URI_ATTENTE)
        self.assertIn("gardé", r.stdout)
        # relance imprimante branchée : l'URI devient la vraie
        self.lpinfo("avec-serie.txt")
        r = self.installer()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.uri_de(FILE), URI_1)
        self.assertIn("mise à jour", r.stdout)

    def test_en_attente_et_uri_s_excluent(self):
        r = self.installer("--en-attente", "--uri", "socket://127.0.0.1:9100")
        self.assertEqual(r.returncode, 64, r.stderr)
        self.assertIn("s'excluent", r.stderr)
        self.assert_rien_installe()

    def test_en_attente_ne_remplace_pas_une_imprimante_trouvee(self):
        self.lpinfo("avec-serie.txt")
        self.installe_avec_option("--en-attente")
        self.assertEqual(self.uri_de(FILE), URI_1, "--en-attente n'est qu'un dernier recours")

    def installe_avec_option(self, *opts):
        r = self.installer(*opts)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        return r

    def test_a_blanc_sans_file_hp(self):
        self.lpinfo("avec-serie.txt")
        r = self.installer("--a-blanc")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("[à blanc] lpadmin -p " + FILE, r.stdout)
        self.assert_rien_installe()
        self.assertEqual(self.modifications(), [])

    def test_desinstallation_sans_file_hp(self):
        self.lpinfo("avec-serie.txt")
        self.installe()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assert_rien_installe()
        self.assertNotIn("identique à son état d'avant", r.stdout, "il n'y avait rien à comparer : rien n'est affirmé")

    def test_le_pilote_de_hp_installe_apres_coup_ne_fausse_pas_la_desinstallation(self):
        # Installé sans file HP (empreinte d'origine vide) ; Sam installe ensuite le pilote de HP ; on désinstalle : pas de baseline,
        # donc aucun faux « identique » ni faux « diffère », et la file HP n'est pas touchée.
        self.lpinfo("avec-serie.txt")
        self.installe()
        ecrire(self.ppd_hp, "*PPD-Adobe: \"4.3\"\n*NickName: \"HP LaserJet Pro M12w, 1.1\"\n")
        self.cups("lpadmin", "-p", HP, "-E", "-v", URI_HP, "-P", self.ppd_hp)
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertNotIn("identique à son état d'avant", r.stdout)
        self.assertNotIn("diffère de son état d'avant", r.stderr)
        self.assertEqual(self.cups("lpstat", "-p", HP).returncode, 0)
        for l in self.modifications():
            self.assertNotIn(HP, l)

    def test_le_ppd_installe_est_celui_du_depot_et_aucun_ppd_de_hp_n_est_lu(self):
        self.lpinfo("avec-serie.txt")
        self.installe()
        installe = lire(os.path.join(self.ppd, FILE + ".ppd"))
        depot = lire(os.path.join(RACINE, "packaging", "m12w-natif.ppd"))
        attendu = depot.replace("/Library/Printers/pilote-hp-m12w/rastertom12w", self.dossier + "/rastertom12w")
        self.assertEqual(installe, attendu, "le PPD installé = celui du dépôt, au seul chemin du filtre près")
        self.assertNotIn("rastertozjs", installe)
        self.assertNotIn("usbink", installe)


# ============================================================================================================================
class TestUriAvecFileHP(Fixtures, Banc):
    """Avec la file HP : son URI passe avant la découverte, et elle reste intacte."""

    def test_la_file_hp_donne_l_uri_et_lpinfo_n_est_pas_appele(self):
        self.lpinfo("avec-serie.txt")  # une M12w est branchée AUSSI, avec un autre numéro de série : la file HP gagne
        avant = self.etat_hp()
        r = self.installe()
        self.assertEqual(self.uri_de(FILE), URI_HP)
        self.assertIn("celui de la file HP", r.stdout)
        self.assertEqual(self.appels_lpinfo(), [])
        self.assertEqual(self.etat_hp(), avant)
        self.assert_hp_jamais_modifiee()

    def test_uri_imposee_passe_avant_la_file_hp(self):
        r = self.installer("--uri", "socket://127.0.0.1:9100")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.uri_de(FILE), "socket://127.0.0.1:9100")
        self.assertEqual(self.uri_de(HP), URI_HP)

    def test_file_hp_sans_uri_lisible_retombe_sur_la_decouverte(self):
        self.modifier_file(HP, uri="")  # lpoptions -p n'a plus de device-uri exploitable
        self.lpinfo("avec-serie.txt")
        r = self.installer()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("illisible", r.stderr)
        self.assertEqual(self.uri_de(FILE), URI_1)
        self.assert_hp_jamais_modifiee()

    def test_ppd_de_hp_refuse_comme_source(self):
        r = self.installer("--ppd", self.ppd_hp)
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("PPD refusé", r.stderr)
        self.assert_rien_installe()
        self.assertEqual(self.modifications(), [])

    def test_relance_idempotente(self):
        premiere = self.installe()
        marqueur1 = lire(os.path.join(self.dossier, ".pilote-hp-m12w"))
        ppd1 = lire(os.path.join(self.ppd, FILE + ".ppd"))
        binaire1 = lire(os.path.join(self.dossier, "rastertom12w"))
        uri1 = self.uri_de(FILE)
        avant_hp = self.etat_hp()
        self.vider_journal()
        seconde = self.installe()
        self.assertEqual(self.uri_de(FILE), uri1)
        self.assertEqual(lire(os.path.join(self.ppd, FILE + ".ppd")), ppd1)
        self.assertEqual(lire(os.path.join(self.dossier, "rastertom12w")), binaire1)
        # le marqueur ne change que par sa date d'installation
        def sans_date(texte):
            return [l for l in texte.splitlines() if not l.startswith("installe=")]
        self.assertEqual(sans_date(lire(os.path.join(self.dossier, ".pilote-hp-m12w"))), sans_date(marqueur1))
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER, "aucun reste de renommage")
        self.assertEqual([l[:3] for l in self.modifications()], [["lpadmin", "-p", FILE]], "une seule écriture CUPS : la même file")
        self.assertEqual(self.etat_hp(), avant_hp)
        self.assertNotIn("mise à jour de notre installation : ", premiere.stdout)
        self.assertIn("mise à jour de notre installation", seconde.stdout)


# ============================================================================================================================
class TestDossierDouteux(Fixtures, Banc):
    """Constat (g) : on ne bâtit pas sur un dossier d'installation qu'on n'a pas contrôlé. Chaque refus est AVANT toute écriture."""

    def installe_une_fois_puis_garde_le_dossier(self):
        self.installe()
        self.vider_journal()
        return self.dossier

    def assert_refuse_sans_rien_ecrire(self, r, mot):
        self.assertEqual(r.returncode, 73, r.stdout + r.stderr)
        self.assertIn(mot, r.stderr)
        self.assertIn("rien n'est modifié", r.stderr)
        self.assertEqual(self.modifications(), [], "aucune commande CUPS ne doit partir avant le refus")

    def test_dossier_lien_symbolique_vers_une_install_valide(self):
        # un dossier réel, correct, avec NOTRE marqueur, ailleurs ; $DOSSIER n'en est que le lien
        reel = os.path.join(self.imp, "ailleurs-pilote")
        os.makedirs(reel, mode=0o755)
        ecrire(os.path.join(reel, ".pilote-hp-m12w"), "pilote-hp-m12w\n")
        os.chmod(reel, 0o755)
        os.symlink(reel, self.dossier)
        avant = sorted(os.listdir(reel))
        r = self.installer()
        self.assert_refuse_sans_rien_ecrire(r, "lien symbolique")
        self.assertEqual(sorted(os.listdir(reel)), avant, "rien n'est écrit à travers le lien")
        self.assertTrue(os.path.islink(self.dossier))

    def test_dossier_lien_symbolique_pendouillant(self):
        os.symlink(os.path.join(self.imp, "n-existe-pas"), self.dossier)
        r = self.installer()
        self.assert_refuse_sans_rien_ecrire(r, "lien symbolique")
        self.assertFalse(os.path.exists(os.path.join(self.imp, "n-existe-pas")))

    def test_dossier_de_mauvais_mode(self):
        for mode in (0o775, 0o777, 0o757, 0o700, 0o711, 0o555):
            with self.subTest(mode=oct(mode)):
                self.installe()
                os.chmod(self.dossier, mode)
                self.vider_journal()
                contenu = sorted(os.listdir(self.dossier)) if mode & 0o400 else None
                r = self.installer()
                self.assert_refuse_sans_rien_ecrire(r, "mode")
                os.chmod(self.dossier, 0o755)
                if contenu is not None:
                    self.assertEqual(sorted(os.listdir(self.dossier)), contenu)
                self.desinstaller()
                self.vider_journal()

    def test_dossier_d_un_autre_proprietaire_emule(self):
        # Sans root on ne peut pas chown : on change le propriétaire ATTENDU (M12W_TEST_PROPRIETAIRE, honoré en test seulement)
        self.installe()
        self.vider_journal()
        r = self.installer(M12W_TEST_PROPRIETAIRE="quelqu-un-d-autre")
        self.assert_refuse_sans_rien_ecrire(r, "appartient à")
        self.assertIn("quelqu-un-d-autre", r.stderr)

    def test_marqueur_lien_symbolique(self):
        self.installe()
        marque = os.path.join(self.dossier, ".pilote-hp-m12w")
        autre = os.path.join(self.tmp, "marque-ailleurs")
        shutil.move(marque, autre)
        os.symlink(autre, marque)
        self.vider_journal()
        r = self.installer()
        self.assert_refuse_sans_rien_ecrire(r, "sa marque est un lien symbolique")

    def test_dossier_sans_marqueur_toujours_refuse(self):
        os.makedirs(self.dossier, mode=0o755)
        r = self.installer()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertIn("n'est pas à nous", r.stderr)

    def test_un_dossier_sain_passe(self):
        # contrôle positif : sans lui, les refus ci-dessus pourraient venir d'un contrôle qui refuse tout
        self.installe()
        r = self.installer()
        self.assertEqual(r.returncode, 0, r.stderr)

    # ---- la logique pure, avec une doublure de `droits_de` (aucun root requis) : ce que root:wheel 755 attendrait en production ----
    def raison(self, droits_dossier, droits_marque="root:wheel 644", marque="fichier", prod=True):
        reel = os.path.join(self.tmp, "faux-dossier")
        shutil.rmtree(reel, True)
        os.makedirs(reel)
        marqueur = os.path.join(reel, ".pilote-hp-m12w")
        if marque == "fichier":
            ecrire(marqueur, "pilote-hp-m12w\n")
        elif marque == "lien":
            ecrire(os.path.join(self.tmp, "cible"), "x\n")
            os.symlink(os.path.join(self.tmp, "cible"), marqueur)
        # `droits_de` est la SEULE interrogation du système : on la remplace pour poser des propriétaires qu'on ne peut pas chown
        script = ('. "%s"; droits_de() { case "$1" in */.pilote-hp-m12w) echo "%s";; *) echo "%s";; esac; }; '
                  'raison_dossier_douteux "$1"; echo "|rc=$?"' % (LIB, droits_marque, droits_dossier))
        env = {k: v for k, v in self.env.items() if k != "M12W_TEST_SANS_ROOT"} if prod else self.env
        r = subprocess.run(["/bin/bash", "-c", script, "bash", reel], capture_output=True, text=True, env=env)
        sortie, _, rc = r.stdout.rpartition("|rc=")
        return sortie, int(rc)

    def test_la_logique_en_production_root_wheel_755(self):
        self.assertEqual(self.raison("root:wheel 755"), ("", 1), "root:wheel 755 avec une marque de root est sain")
        for droits, mot in (("sam:wheel 755", "appartient à sam"), ("root:staff 755", "son groupe est staff"),
                            ("root:wheel 775", "mode est 775"), ("root:wheel 777", "mode est 777"),
                            ("root:wheel 757", "mode est 757"), ("root:wheel 700", "mode est 700")):
            with self.subTest(droits=droits):
                sortie, rc = self.raison(droits)
                self.assertEqual(rc, 0, sortie)
                self.assertIn(mot, sortie)

    def test_la_logique_marqueur_d_un_autre_proprietaire(self):
        sortie, rc = self.raison("root:wheel 755", droits_marque="sam:staff 644")
        self.assertEqual(rc, 0)
        self.assertIn("sa marque appartient à sam", sortie)
        sortie, rc = self.raison("root:wheel 755", marque="lien")
        self.assertEqual(rc, 0)
        self.assertIn("sa marque est un lien symbolique", sortie)

    def test_la_logique_sans_privilege_attend_celui_qui_lance(self):
        moi = pwd.getpwuid(os.getuid()).pw_name
        self.assertEqual(self.raison("%s:staff 755" % moi, droits_marque="%s:staff 644" % moi, prod=False), ("", 1))
        sortie, rc = self.raison("autre:staff 755", prod=False)
        self.assertEqual(rc, 0)
        self.assertIn("appartient à autre (%s attendu)" % moi, sortie)

    def test_droits_de_a_la_forme_proprietaire_groupe_mode(self):
        chemin = os.path.join(self.tmp, "unique")
        ecrire(chemin, "x\n")
        os.chmod(chemin, 0o640)
        st = os.stat(chemin)
        attendu = "%s:%s %s" % (pwd.getpwuid(st.st_uid).pw_name, grp.getgrgid(st.st_gid).gr_name, "640")
        r = subprocess.run(["/bin/bash", "-c", '. "%s"; droits_de "$1"' % LIB, "bash", chemin], capture_output=True, text=True, env=self.env)
        self.assertEqual(r.stdout.strip(), attendu)

    # ---- les cas qui exigent root : écrits ici, joués dans la VM (T5) ----
    def test_root_dossier_d_un_autre_utilisateur(self):
        sauter_sans_root(self, "chown du dossier d'installation vers un autre utilisateur")
        self.installe()
        shutil.chown(self.dossier, user="nobody")
        self.vider_journal()
        r = self.installer()
        self.assert_refuse_sans_rien_ecrire(r, "appartient à nobody")

    def test_root_marqueur_d_un_autre_utilisateur(self):
        sauter_sans_root(self, "chown du marqueur vers un autre utilisateur")
        self.installe()
        shutil.chown(os.path.join(self.dossier, ".pilote-hp-m12w"), user="nobody")
        self.vider_journal()
        r = self.installer()
        self.assert_refuse_sans_rien_ecrire(r, "sa marque appartient à nobody")

    def test_root_dossier_inscriptible_par_un_autre_groupe(self):
        sauter_sans_root(self, "chown du groupe du dossier d'installation")
        self.installe()
        shutil.chown(self.dossier, group="nobody")
        os.chmod(self.dossier, 0o775)
        self.vider_journal()
        r = self.installer()
        self.assert_refuse_sans_rien_ecrire(r, "mode")

    def test_le_saut_des_tests_root_est_bruyant(self):
        """`sauter_sans_root` dit pourquoi sur la sortie d'erreur : un saut qu'on ne verrait pas ne vaut pas mieux qu'un test absent."""
        vrai = os.geteuid
        os.geteuid = lambda: 501
        try:
            tampon = io.StringIO()
            with contextlib.redirect_stderr(tampon):
                with self.assertRaises(unittest.SkipTest) as ctx:
                    sauter_sans_root(self, "raison de test")
        finally:
            os.geteuid = vrai
        self.assertIn("SAUT", tampon.getvalue())
        self.assertIn("raison de test", tampon.getvalue())
        self.assertIn("VM", str(ctx.exception))


# ============================================================================================================================
class TestDossierAvecCaracteresSpeciaux(Fixtures, Banc):
    """`sed` lit `&`, `\\` et `|` dans le remplacement : le dossier est échappé, jamais interprété."""

    def dossier_de(self, suffixe):
        return os.path.join(self.imp, "pilote-hp-m12w" + suffixe)

    def test_le_chemin_du_filtre_est_celui_du_dossier_mot_pour_mot(self):
        for suffixe in ("", "-a&b", "-a|b", "-a\\1b", "-a&\\&|", "-x\\n", "-a.b*c[d]"):
            with self.subTest(suffixe=suffixe):
                dossier = self.dossier_de(suffixe)
                r = self.installer("--dossier", dossier)
                self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
                ppd = lire(os.path.join(self.ppd, FILE + ".ppd"))
                lignes = [l for l in ppd.splitlines() if l.startswith("*cupsFilter:")]
                self.assertEqual(lignes, ['*cupsFilter: "application/vnd.cups-raster 100 %s/rastertom12w"' % dossier])
                # la file est reconnue comme la nôtre par la bibliothèque : la désinstallation, qui s'appuie là-dessus, la retrouve
                r = self.desinstaller("--dossier", dossier)
                self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
                self.assert_rien_installe_a(dossier)

    def assert_rien_installe_a(self, dossier):
        self.assertFalse(os.path.exists(dossier), dossier)
        self.assertNotEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    def test_guillemet_et_controles_refuses(self):
        for suffixe in ('-a"b', "-a\tb", "-a\nb", "-a\x01b"):
            with self.subTest(suffixe=repr(suffixe)):
                r = self.installer("--dossier", self.dossier_de(suffixe))
                self.assertEqual(r.returncode, 64, r.stderr)
                self.assertIn("dossier refusé", r.stderr)
                self.assertEqual(self.modifications(), [])
        self.assertEqual([d for d in os.listdir(self.imp) if d.startswith("pilote")], [])

    def test_dossier_ordinaire_donne_en_option_seule_la_ligne_du_filtre_change(self):
        # Le dossier de test n'est pas le chemin canonique de la production : la substitution a lieu, sur cette seule ligne. (Le chemin
        # canonique lui-même, qui laisse le PPD octet pour octet, est éprouvé à part, sur la fonction seule.)
        r = self.installer("--dossier", self.dossier)
        self.assertEqual(r.returncode, 0, r.stderr)
        attendu = lire(os.path.join(RACINE, "packaging", "m12w-natif.ppd")).replace(
            "/Library/Printers/pilote-hp-m12w/rastertom12w", self.dossier + "/rastertom12w")
        self.assertEqual(lire(os.path.join(self.ppd, FILE + ".ppd")), attendu)


# ============================================================================================================================
class TestVersionEtMiseAJour(Fixtures, Banc):
    def installer_arbre(self, racine, *args):
        return self.lancer(os.path.join(racine, "packaging", "install.sh"), "--binaire", self.binaire, *args)

    def marqueur(self):
        return lire(os.path.join(self.dossier, ".pilote-hp-m12w"))

    def test_la_version_du_fichier_VERSION_est_ecrite_dans_le_marqueur(self):
        racine = self.arbre("1.2.3\n")
        r = self.installer_arbre(racine)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("\nversion=1.2.3\n", self.marqueur())
        self.assertIn("version            : 1.2.3", r.stdout)

    def test_mise_a_jour_dit_l_ancienne_et_la_nouvelle_version(self):
        racine = self.arbre("1.2.3\n")
        self.assertEqual(self.installer_arbre(racine).returncode, 0)
        ecrire(os.path.join(racine, "VERSION"), "1.3.0\n")
        r = self.installer_arbre(racine)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("1.2.3 -> 1.3.0", r.stdout)
        self.assertIn("\nversion=1.3.0\n", self.marqueur())
        self.assertNotIn("1.2.3", self.marqueur())

    def test_version_invalide_ou_absente_est_inconnue(self):
        for contenu in ("1.2 3\n", "1.0; rm -rf /\n", "$(id)\n", "\n", "x" * 65 + "\n", "é1\n"):
            with self.subTest(contenu=contenu):
                racine = os.path.join(self.tmp, "arbre")
                shutil.rmtree(racine, True)
                racine = self.arbre(contenu)
                r = self.installer_arbre(racine)
                self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
                self.assertIn("\nversion=inconnue\n", self.marqueur())
                self.desinstaller()
        # pas de VERSION et pas de .git : inconnue
        racine = os.path.join(self.tmp, "arbre")
        shutil.rmtree(racine, True)
        racine = self.arbre(None)
        self.assertEqual(self.installer_arbre(racine).returncode, 0)
        self.assertIn("\nversion=inconnue\n", self.marqueur())

    def test_marqueur_d_une_installation_sans_version_est_signale_inconnu(self):
        racine = self.arbre("2.0.0\n")
        self.assertEqual(self.installer_arbre(racine).returncode, 0)
        # une installation d'avant la version : le marqueur v1 n'avait ni format ni version
        ecrire(os.path.join(self.dossier, ".pilote-hp-m12w"), "pilote-hp-m12w\nfile=%s\nhp=%s\n" % (FILE, HP))
        r = self.installer_arbre(racine)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("version inconnue -> 2.0.0", r.stdout)

    def test_la_version_vient_de_git_si_l_arbre_est_un_clone(self):
        if not shutil.which("git", path=os.environ["PATH"]):
            sys.stderr.write("SAUT : git absent de l'hôte (la version d'un clone n'est pas éprouvable)\n")
            self.skipTest("git absent")
        racine = self.arbre(None)
        env = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_SYSTEM="/dev/null", GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t.invalid",
                   GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t.invalid")
        for cmd in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "x"], ["tag", "v7.8.9"]):
            subprocess.run(["git", "-C", racine, *cmd], check=True, capture_output=True, env=env)
        r = self.installer_arbre(racine)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("\nversion=v7.8.9\n", self.marqueur())

    def test_la_mise_a_jour_remplace_par_renommage_pas_en_place(self):
        self.lpinfo("avec-serie.txt")
        self.installe()
        chemin = os.path.join(self.dossier, "rastertom12w")
        with open(chemin) as ancien:  # un travail qui aurait lancé le filtre à cet instant tient CE fichier
            self.ecrire_binaire("#!/bin/sh\necho 'usage: nouveau' >&2\nexit 1\n# version 2\n")
            self.installe()
            self.assertIn("# version 2", lire(chemin), "le chemin désigne le nouveau binaire")
            self.assertNotIn("# version 2", ancien.read(), "l'ancien fichier n'a pas été réécrit en place")
        self.assertEqual([n for n in os.listdir(self.dossier) if n.startswith(".nouveau")], [])

    def test_un_echec_de_lpadmin_pendant_la_mise_a_jour_ne_laisse_pas_de_reste(self):
        self.installe()
        r = self.installer(FAKECUPS_ECHEC="lpadmin:-p")
        self.assertEqual(r.returncode, 74, r.stderr)
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)


if __name__ == "__main__":
    unittest.main()
