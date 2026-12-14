"""install.sh --sans-file : le filtre et le PPD sont posés, AUCUNE file n'est créée (le paquet .pkg le joue quand aucune M12w n'est branchée).

Ce que ce fichier verrouille, contre le faux CUPS (rien n'est écrit hors du dossier temporaire du test) :
  1. --sans-file pose le dossier (mêmes fichiers, marqueur compris) et le PPD du dépôt dans le dossier des PPD de macOS, sans une
     seule commande qui modifie CUPS et sans interroger lpinfo ; la file HP n'est pas touchée ;
  2. il s'exclut avec --uri et --en-attente, et `--a-blanc` n'écrit rien ;
  3. il refuse (73) un fichier étranger du même nom dans le dossier des PPD, et rien n'est alors écrit nulle part ;
  4. relancer SANS --sans-file, imprimante branchée, crée la file : le chemin de mise à jour du paquet ;
  5. uninstall.sh retire le PPD posé, le dossier, et les files que l'utilisateur a ajoutées lui-même avec ce PPD (nom choisi par macOS),
     jamais la file HP ; il refuse (75) tant que des travaux attendent dans l'une d'elles, et il laisse un PPD étranger en place."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_install import CONTENU_DOSSIER, FILE, HP, Banc, ecrire, lire  # noqa: E402
from test_install_sans_hp import FIXTURES, URI_1, Fixtures  # noqa: E402

AJOUTEE = "HP_LaserJet_Pro_M12w_2"  # le nom que macOS donnerait à une file ajoutée dans Réglages > Imprimantes


class Base(Fixtures, Banc):
    avec_file_hp = False

    def setUp(self):
        super().setUp()
        self.ppd_systeme_dir = os.path.join(self.imp, "PPDs", "Contents", "Resources")
        self.ppd_systeme = os.path.join(self.ppd_systeme_dir, "HP_LaserJet_Pro_M12w_natif.ppd")

    def brancher(self):
        self.env["FAKECUPS_LPINFO"] = os.path.join(FIXTURES, "avec-serie.txt")

    def sans_file(self, *args):
        return self.installer("--sans-file", *args)

    def ajouter_comme_reglages(self, nom=AJOUTEE):
        """Ce que macOS fait quand on ajoute l'imprimante dans Réglages et qu'on choisit notre pilote : une file au PPD posé."""
        r = self.cups("lpadmin", "-p", nom, "-E", "-v", URI_1, "-P", self.ppd_systeme)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.vider_journal()


class TestInstallSansFile(Base):
    def test_pose_le_filtre_et_le_ppd_sans_creer_de_file(self):
        self.brancher()  # même imprimante branchée : --sans-file ne la cherche pas
        r = self.sans_file()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.modifications(), [], "aucune commande qui modifie CUPS")
        self.assertEqual(self.appels_lpinfo(), [], "lpinfo n'est pas appelé : aucune URI à chercher")
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 1, "aucune file créée")
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)
        ppd = lire(self.ppd_systeme)
        self.assertIn("(natif arm64)", ppd)
        self.assertIn('"application/vnd.cups-raster 100 %s/rastertom12w"' % self.dossier, ppd)
        self.assertNotIn("usbink", ppd)
        self.assertIn("aucune file créée", r.stdout)
        self.assertIn("Réglages > Imprimantes", r.stdout)

    def test_sans_file_hp_non_plus_la_file_hp_n_est_pas_necessaire(self):
        r = self.sans_file()  # rien de branché, pas de file HP : c'est justement le cas du paquet sur un Mac neuf
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)

    def test_s_exclut_avec_uri_et_en_attente(self):
        for option in (["--uri", "socket://127.0.0.1:9100"], ["--en-attente"]):
            with self.subTest(option=option):
                r = self.sans_file(*option)
                self.assertEqual(r.returncode, 64, r.stderr)
                self.assertIn("--sans-file", r.stderr)
                self.assertFalse(os.path.exists(self.dossier))

    def test_a_blanc_n_ecrit_rien(self):
        r = self.sans_file("--a-blanc")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(os.path.exists(self.dossier))
        self.assertFalse(os.path.exists(self.ppd_systeme))
        self.assertEqual(self.modifications(), [])

    def test_refuse_un_fichier_etranger_du_meme_nom_et_n_ecrit_rien(self):
        os.makedirs(self.ppd_systeme_dir)
        ecrire(self.ppd_systeme, '*PPD-Adobe: "4.3"\n*NickName: "Autre pilote"\n')
        r = self.sans_file()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertIn("n'est pas à nous", r.stderr)
        self.assertFalse(os.path.exists(self.dossier), "rien d'écrit nulle part")
        self.assertEqual(lire(self.ppd_systeme), '*PPD-Adobe: "4.3"\n*NickName: "Autre pilote"\n', "le fichier étranger n'a pas bougé")

    def test_refuse_un_dossier_de_ppd_qui_est_un_lien(self):
        cible = os.path.join(self.tmp, "ailleurs")
        os.makedirs(cible)
        os.makedirs(os.path.dirname(self.ppd_systeme_dir))
        os.symlink(cible, self.ppd_systeme_dir)
        r = self.sans_file()
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertEqual(os.listdir(cible), [], "rien n'est écrit par le lien")
        self.assertFalse(os.path.exists(self.dossier))

    def test_relancer_sans_sans_file_imprimante_branchee_cree_la_file(self):
        self.assertEqual(self.sans_file().returncode, 0)
        self.brancher()
        r = self.installer()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0, "la file existe maintenant")
        self.assertEqual(self.uri_de(FILE), URI_1)
        self.assertTrue(os.path.exists(self.ppd_systeme), "le PPD de Réglages reste")


class TestDesinstallerSansFile(Base):
    def test_retire_le_ppd_et_le_dossier(self):
        self.assertEqual(self.sans_file().returncode, 0)
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertFalse(os.path.exists(self.ppd_systeme), "le PPD de Réglages est retiré")
        self.assertFalse(os.path.exists(self.dossier))
        self.assertTrue(os.path.isdir(self.ppd_systeme_dir), "le dossier des PPD de macOS n'est pas le nôtre : il reste")
        # relançable
        self.assertEqual(self.desinstaller().returncode, 0)

    def test_retire_aussi_la_file_ajoutee_dans_reglages_jamais_la_file_hp(self):
        self.assertEqual(self.sans_file().returncode, 0)
        self.ajouter_comme_reglages()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn(AJOUTEE, r.stdout)
        self.assertEqual(self.cups("lpstat", "-p", AJOUTEE).returncode, 1, "la file ajoutée n'existe plus")
        self.assertIn(["lpadmin", "-x", AJOUTEE], [l[:3] for l in self.modifications()])
        self.assert_hp_jamais_modifiee()

    def test_ne_touche_pas_une_file_etrangere(self):
        self.assertEqual(self.sans_file().returncode, 0)
        ecrire(os.path.join(self.tmp, "autre.ppd"), '*PPD-Adobe: "4.3"\n*NickName: "Autre"\n')
        self.cups("lpadmin", "-p", "Autre_file", "-E", "-v", "socket://127.0.0.1:9100", "-P", os.path.join(self.tmp, "autre.ppd"))
        self.vider_journal()
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.cups("lpstat", "-p", "Autre_file").returncode, 0, "une file qui n'est pas à nous reste")
        self.assertNotIn(["lpadmin", "-x", "Autre_file"], [l[:3] for l in self.modifications()])

    def test_refuse_tant_que_des_travaux_attendent_dans_la_file_ajoutee(self):
        self.assertEqual(self.sans_file().returncode, 0)
        self.ajouter_comme_reglages()
        self.modifier_file(AJOUTEE, jobs=[3])
        r = self.desinstaller()
        self.assertEqual(r.returncode, 75, r.stderr)
        self.assertIn("cancel -a " + AJOUTEE, r.stderr)
        self.assertEqual(self.modifications(), [], "rien n'est coupé ni retiré")
        self.assertTrue(os.path.exists(self.ppd_systeme))
        self.assertTrue(os.path.isdir(self.dossier))

    def test_un_ppd_etranger_du_meme_nom_reste(self):
        os.makedirs(self.ppd_systeme_dir)
        ecrire(self.ppd_systeme, '*PPD-Adobe: "4.3"\n*NickName: "Autre pilote"\n')
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("rien à désinstaller", r.stdout)
        self.assertTrue(os.path.exists(self.ppd_systeme))

    def test_a_blanc_ne_retire_rien(self):
        self.assertEqual(self.sans_file().returncode, 0)
        self.ajouter_comme_reglages()
        r = self.desinstaller("--a-blanc")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.exists(self.ppd_systeme))
        self.assertTrue(os.path.isdir(self.dossier))
        self.assertEqual(self.cups("lpstat", "-p", AJOUTEE).returncode, 0)


if __name__ == "__main__":
    unittest.main()
