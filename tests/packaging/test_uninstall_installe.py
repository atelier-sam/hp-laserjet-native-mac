"""uninstall.sh copié dans le dossier d'installation (T4, point 4) : la désinstallation se passe du dépôt, de python3, et ne coupe rien
quand des travaux attendent.

Contre le faux CUPS, dans un dossier temporaire : aucun lp, aucun lpadmin réel, aucune écriture hors du dossier de test.

Ce que ce fichier verrouille :
  1. install.sh pose uninstall.sh (0755) et lib-m12w.sh (0644) dans le dossier, identiques à ceux du dépôt, et une mise à jour les
     remplace ;
  2. la copie se lance SANS le dépôt (le dépôt est supprimé avant), sans argument : le dossier est le sien, la file et la file HP
     viennent du marqueur, et elle ne laisse rien derrière elle, pas même elle-même ;
  3. une option prime sur le marqueur, mais jamais au prix d'une file à nous qui garderait un filtre disparu (refus 64) ;
  4. travaux en attente : refus 75, le nombre est dit, « RIEN n'a été coupé » est dit, et c'est vrai (le dossier, la file, la copie ne
     bougent pas) ; une lecture des travaux qui échoue est un refus (70), pas « aucun travail » ;
  5. constat (g) côté retrait : un dossier lien symbolique, de mauvais mode ou d'un autre propriétaire n'est PAS vidé (avec root, `rm`
     suivrait le lien et effacerait chez un autre). Les cas qui exigent root sont SAUTÉS en clair, à jouer dans la VM (T5)."""
import os
import shutil
import stat
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_install import (  # noqa: E402
    CONTENU_DOSSIER, FILE, HP, RACINE, UNINSTALL, Banc, ecrire, lire,
)
from test_install_sans_hp import Fixtures, sauter_sans_root  # noqa: E402

FILE_PERSO = "MA_FILE_NATIVE"


class TestCopieDansLeDossier(Fixtures, Banc):
    def installer_arbre(self, racine, *args):
        return self.lancer(os.path.join(racine, "packaging", "install.sh"), "--binaire", self.binaire, *args)

    def copie(self):
        return os.path.join(self.dossier, "uninstall.sh")

    def assert_rien_n_a_bouge(self, contenu):
        self.assertEqual(sorted(os.listdir(self.dossier)), contenu)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0, "la file est restée")

    # ---- 1. la copie ------------------------------------------------------------------------------------------------------
    def test_la_copie_est_posee_identique_et_avec_les_bons_modes(self):
        self.installe()
        for nom, mode in (("uninstall.sh", 0o755), ("lib-m12w.sh", 0o644)):
            with self.subTest(fichier=nom):
                chemin = os.path.join(self.dossier, nom)
                self.assertEqual(lire(chemin), lire(os.path.join(RACINE, "packaging", nom)))
                self.assertEqual(stat.S_IMODE(os.stat(chemin).st_mode), mode)
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)

    def test_une_mise_a_jour_remplace_la_copie(self):
        racine = self.arbre("1.0.0\n")
        self.assertEqual(self.installer_arbre(racine).returncode, 0)
        with open(os.path.join(racine, "packaging", "uninstall.sh"), "a") as fh:
            fh.write("# version 2 du désinstalleur\n")
        with open(os.path.join(racine, "packaging", "lib-m12w.sh"), "a") as fh:
            fh.write("# version 2 de la bibliothèque\n")
        r = self.installer_arbre(racine)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("# version 2 du désinstalleur", lire(self.copie()))
        self.assertIn("# version 2 de la bibliothèque", lire(os.path.join(self.dossier, "lib-m12w.sh")))
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)

    def test_install_refuse_un_dossier_packaging_incomplet(self):
        racine = self.arbre("1.0.0\n")
        os.unlink(os.path.join(racine, "packaging", "uninstall.sh"))
        r = self.installer_arbre(racine)
        self.assertEqual(r.returncode, 66, r.stderr)
        self.assertIn("uninstall.sh introuvable", r.stderr)
        self.assert_rien_installe()

    def test_un_echec_de_pose_retire_la_copie_comme_le_reste(self):
        # `install` (la commande) est doublée par un script qui échoue pour uninstall.sh : le passage entier doit disparaître
        faux = os.path.join(self.bin, "install")
        ecrire(faux, '#!/bin/sh\nfor a in "$@"; do case "$a" in */uninstall.sh) exit 1;; esac; done\nexec /usr/bin/install "$@"\n')
        os.chmod(faux, 0o755)
        r = self.installer()
        self.assertEqual(r.returncode, 74, r.stderr)
        self.assertIn("uninstall.sh impossible", r.stderr)
        self.assert_rien_installe()

    # ---- 2. sans le dépôt ---------------------------------------------------------------------------------------------------
    def test_se_desinstalle_sans_le_depot_ni_argument_ni_python3(self):
        racine = self.arbre("3.1.4\n")
        self.lpinfo("avec-serie.txt")
        r = self.installer_arbre(racine, "--file", FILE_PERSO)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        avant_hp = self.etat_hp()
        shutil.rmtree(racine)  # le dépôt n'existe plus
        self.assertFalse(os.path.exists(racine))
        self.vider_journal()
        r = self.lancer(self.copie())
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertNotIn("command not found", r.stderr)
        self.assertIn("OK : désinstallé", r.stdout)
        self.assertNotEqual(self.cups("lpstat", "-p", FILE_PERSO).returncode, 0, "la file du marqueur a été retirée")
        self.assertFalse(os.path.exists(self.dossier), "le dossier part en entier, la copie y comprise")
        self.assertEqual(os.listdir(self.imp), ["hp"], "rien ne reste dans la racine d'impression, hors le dossier de HP")
        self.assertEqual(self.etat_hp(), avant_hp)
        self.assert_hp_jamais_modifiee()
        self.assertEqual([l[:3] for l in self.modifications()], [["lpadmin", "-x", FILE_PERSO]])

    def test_deux_fois_de_suite_la_deuxieme_ne_trouve_plus_rien(self):
        self.installe()
        self.assertEqual(self.lancer(self.copie()).returncode, 0)
        # la copie a disparu avec le dossier : la relance se fait depuis le dépôt, et ne trouve rien
        r = self.desinstaller()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("rien à désinstaller", r.stdout)

    def test_le_depot_et_la_copie_font_la_meme_chose(self):
        # Contrôle croisé : le même monde, désinstallé par le script du dépôt (avec les options) ou par la copie (sans), donne le même état
        self.installe()
        par_la_copie = self.lancer(self.copie())
        self.assertEqual(par_la_copie.returncode, 0, par_la_copie.stderr)
        etat_copie = (sorted(os.listdir(self.imp)), self.cups("lpstat", "-p", FILE).returncode)
        self.installe()
        par_le_depot = self.desinstaller()
        self.assertEqual(par_le_depot.returncode, 0, par_le_depot.stderr)
        self.assertEqual((sorted(os.listdir(self.imp)), self.cups("lpstat", "-p", FILE).returncode), etat_copie)

    def test_a_blanc_depuis_la_copie_ne_retire_rien_pas_meme_elle(self):
        self.installe()
        self.vider_journal()
        r = self.lancer(self.copie(), "--a-blanc")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("[à blanc] lpadmin -x " + FILE, r.stdout)
        self.assertIn("[à blanc] rm dans", r.stdout)
        self.assertEqual(self.modifications(), [])
        self.assert_rien_n_a_bouge(CONTENU_DOSSIER)

    def test_depuis_la_copie_avec_un_dossier_aux_caracteres_speciaux(self):
        dossier = os.path.join(self.imp, "pilote-hp-m12w-a&b|c")
        r = self.installer("--dossier", dossier)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        r = self.lancer(os.path.join(dossier, "uninstall.sh"))
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertFalse(os.path.exists(dossier))
        self.assertNotEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    def test_sans_la_bibliotheque_a_cote_la_copie_refuse_et_ne_touche_a_rien(self):
        self.installe()
        os.unlink(os.path.join(self.dossier, "lib-m12w.sh"))
        self.vider_journal()
        r = self.lancer(self.copie())
        self.assertEqual(r.returncode, 70, r.stderr + r.stdout)
        self.assertIn("lib-m12w.sh illisible", r.stderr)
        self.assertEqual(self.modifications(), [])
        self.assertEqual(sorted(os.listdir(self.dossier)), [n for n in CONTENU_DOSSIER if n != "lib-m12w.sh"])
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    # ---- 3. marqueur et options ---------------------------------------------------------------------------------------------
    def test_une_option_prime_sur_le_marqueur_mais_pas_au_prix_d_une_file_orpheline(self):
        racine = self.arbre("1.0.0\n")
        self.assertEqual(self.installer_arbre(racine, "--file", FILE_PERSO).returncode, 0)
        self.vider_journal()
        # --file désigne autre chose que la file du marqueur, qui est à nous et pointe encore sur ce filtre : refus, rien n'est retiré
        r = self.lancer(self.copie(), "--file", FILE)
        self.assertEqual(r.returncode, 64, r.stderr + r.stdout)
        self.assertIn("MA_FILE_NATIVE", r.stderr)
        self.assertIn("Rien n'est modifié", r.stderr)
        self.assertEqual(self.modifications(), [])
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)
        self.assertEqual(self.cups("lpstat", "-p", FILE_PERSO).returncode, 0)
        # la même option, quand elle redit le marqueur, passe
        r = self.lancer(self.copie(), "--file", FILE_PERSO)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertFalse(os.path.exists(self.dossier))

    def test_un_nom_de_file_invalide_dans_le_marqueur_est_ignore_et_dit(self):
        self.installe()
        marque = os.path.join(self.dossier, ".pilote-hp-m12w")
        ecrire(marque, lire(marque).replace("file=" + FILE, "file=a;b").replace("hp=" + HP, "hp=c d"))
        r = self.lancer(self.copie())
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("file du marqueur ignorée", r.stderr)
        self.assertIn("file HP du marqueur ignorée", r.stderr)
        self.assertNotEqual(self.cups("lpstat", "-p", FILE).returncode, 0, "retombé sur la file par défaut, retirée")

    def test_la_file_hp_du_marqueur_est_celle_qui_est_surveillee(self):
        racine = self.arbre("1.0.0\n")
        self.assertEqual(self.installer_arbre(racine, "--hp", HP).returncode, 0)
        ecrire(os.path.join(self.dossier, ".pilote-hp-m12w"),
               lire(os.path.join(self.dossier, ".pilote-hp-m12w")).replace("hp=" + HP, "hp=HP_Autre"))
        self.cups("lpadmin", "-p", "HP_Autre", "-E", "-v", "usb://HP/Autre", "-P", self.ppd_hp)
        self.vider_journal()
        r = self.lancer(self.copie())
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        # La preuve que c'est « HP_Autre » (celle du marqueur) qui a été empreintée : l'empreinte d'origine (hp-avant.txt) est celle de la
        # file HP par défaut, donc la comparaison finale DIFFÈRE. Si la copie avait pris la file par défaut, elle dirait « identique ».
        self.assertIn("diffère de son état d'avant la première installation", r.stderr)
        self.assertNotIn("identique à son état d'avant", r.stdout)
        for l in self.modifications():
            self.assertNotIn("HP_Autre", l, "la file HP du marqueur n'est jamais visée")

    # ---- 4. travaux en attente ----------------------------------------------------------------------------------------------
    def test_travaux_en_attente_rien_n_est_coupe_et_le_message_le_dit(self):
        self.installe()
        self.modifier_file(FILE, jobs=[7, 8, 9])
        self.vider_journal()
        r = self.lancer(self.copie())
        self.assertEqual(r.returncode, 75, r.stderr + r.stdout)
        self.assertIn("3 travail(aux) attendent", r.stderr)
        self.assertIn("RIEN n'a été coupé", r.stderr)
        self.assertIn("cancel -a " + FILE, r.stderr)
        self.assertEqual(self.modifications(), [], "ni lpadmin -x, ni cancel, ni rien")
        self.assert_rien_n_a_bouge(CONTENU_DOSSIER)
        self.assertEqual(os.listdir(self.imp).count("pilote-hp-m12w"), 1)
        # une fois les travaux partis, la même commande aboutit
        self.cups("cancel", "-a", FILE)
        self.vider_journal()
        r = self.lancer(self.copie())
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertFalse(os.path.exists(self.dossier))

    def test_les_travaux_de_la_file_hp_ne_comptent_pas(self):
        self.installe()
        self.modifier_file(HP, jobs=[1, 2])
        r = self.lancer(self.copie())
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.etat_hp()[0]["jobs"], [1, 2], "les travaux de HP sont intacts")

    def test_une_lecture_des_travaux_qui_echoue_est_un_refus_pas_un_aucun_travail(self):
        self.installe()
        self.vider_journal()
        r = self.lancer(self.copie(), FAKECUPS_ECHEC="lpstat:-o")
        self.assertEqual(r.returncode, 70, r.stderr + r.stdout)
        self.assertIn("illisibles", r.stderr)
        self.assertEqual(self.modifications(), [])
        self.assert_rien_n_a_bouge(CONTENU_DOSSIER)

    # ---- 5. constat (g) côté retrait ----------------------------------------------------------------------------------------
    def test_un_dossier_lien_symbolique_n_est_pas_vide_a_travers_le_lien(self):
        reel = os.path.join(self.imp, "ailleurs-pilote")
        os.makedirs(reel, mode=0o755)
        os.chmod(reel, 0o755)
        # le dossier réel imite une installation (marqueur de la file par défaut + des fichiers que `rm` aurait emportés)
        for nom in ("rastertom12w", "uninstall.sh", "lib-m12w.sh", "diagnostic.sh", "hp-avant.txt"):
            ecrire(os.path.join(reel, nom), "à garder\n")
        ecrire(os.path.join(reel, ".pilote-hp-m12w"), "pilote-hp-m12w\nfile=%s\nhp=%s\n" % (FILE, HP))
        os.symlink(reel, self.dossier)
        r = self.desinstaller()
        self.assertEqual(r.returncode, 73, r.stderr + r.stdout)
        self.assertIn("lien symbolique", r.stderr)
        self.assertIn("rien n'est modifié", r.stderr)
        self.assertEqual(sorted(os.listdir(reel)), sorted(CONTENU_DOSSIER), "rien n'a été effacé à travers le lien")
        self.assertTrue(os.path.islink(self.dossier))
        self.assertEqual(self.modifications(), [])

    def test_un_dossier_de_mauvais_mode_n_est_pas_vide(self):
        for mode in (0o775, 0o777, 0o700):
            with self.subTest(mode=oct(mode)):
                self.installe()
                os.chmod(self.dossier, mode)
                self.vider_journal()
                r = self.lancer(UNINSTALL)
                self.assertEqual(r.returncode, 73, r.stderr + r.stdout)
                self.assertIn("mode", r.stderr)
                self.assertEqual(self.modifications(), [])
                os.chmod(self.dossier, 0o755)
                self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)
                self.assertEqual(self.lancer(UNINSTALL).returncode, 0)
                self.vider_journal()

    def test_un_dossier_d_un_autre_proprietaire_emule(self):
        self.installe()
        self.vider_journal()
        r = self.lancer(UNINSTALL, M12W_TEST_PROPRIETAIRE="quelqu-un-d-autre")
        self.assertEqual(r.returncode, 73, r.stderr + r.stdout)
        self.assertIn("appartient à", r.stderr)
        self.assertEqual(self.modifications(), [])
        self.assertEqual(sorted(os.listdir(self.dossier)), CONTENU_DOSSIER)

    def test_marqueur_lien_symbolique_n_est_pas_vide(self):
        self.installe()
        marque = os.path.join(self.dossier, ".pilote-hp-m12w")
        autre = os.path.join(self.tmp, "marque-ailleurs")
        shutil.move(marque, autre)
        os.symlink(autre, marque)
        self.vider_journal()
        r = self.lancer(UNINSTALL)
        self.assertEqual(r.returncode, 73, r.stderr + r.stdout)
        self.assertIn("sa marque est un lien symbolique", r.stderr)
        self.assertEqual(self.modifications(), [])

    def test_a_blanc_applique_aussi_le_controle_du_dossier(self):
        self.installe()
        os.chmod(self.dossier, 0o777)
        r = self.lancer(UNINSTALL, "--a-blanc")
        self.assertEqual(r.returncode, 73, r.stderr + r.stdout)
        os.chmod(self.dossier, 0o755)

    def test_un_dossier_sain_est_retire(self):
        # contrôle positif de ce qui précède : sans lui, les refus pourraient venir d'un contrôle qui refuse tout
        self.installe()
        r = self.lancer(UNINSTALL)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assert_rien_installe()

    # ---- les cas qui exigent root : écrits ici, joués dans la VM (T5) ----
    def test_root_dossier_d_un_autre_utilisateur_n_est_pas_vide(self):
        sauter_sans_root(self, "chown du dossier d'installation vers un autre utilisateur")
        self.installe()
        shutil.chown(self.dossier, user="nobody")
        self.vider_journal()
        r = self.lancer(UNINSTALL)
        self.assertEqual(r.returncode, 73, r.stderr + r.stdout)
        self.assertIn("appartient à nobody", r.stderr)
        self.assertEqual(self.modifications(), [])

    def test_root_marqueur_d_un_autre_utilisateur_n_est_pas_vide(self):
        sauter_sans_root(self, "chown du marqueur vers un autre utilisateur")
        self.installe()
        shutil.chown(os.path.join(self.dossier, ".pilote-hp-m12w"), user="nobody")
        self.vider_journal()
        r = self.lancer(UNINSTALL)
        self.assertEqual(r.returncode, 73, r.stderr + r.stdout)
        self.assertIn("sa marque appartient à nobody", r.stderr)
        self.assertEqual(self.modifications(), [])


if __name__ == "__main__":
    unittest.main()
