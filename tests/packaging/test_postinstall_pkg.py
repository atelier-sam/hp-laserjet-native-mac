"""packaging/pkg/scripts/postinstall : ce que le paquet .pkg fait, rejoué contre le faux CUPS (rien n'est installé sur la machine qui lance).

Le paquet n'a pas de charge utile : tout passe par install.sh, posé à côté du postinstall. Ce fichier verrouille l'enchaînement :
  1. une M12w branchée : la file est créée (install.sh complet) ;
  2. aucune (ou plusieurs) : le filtre et le PPD sont posés, aucune file (`--sans-file`), et le postinstall réussit quand même ;
  3. un filtre dont la signature n'est pas la nôtre : refus (1), rien n'est écrit ;
  4. un dossier d'installation qui n'est pas à nous : refus (1), il n'est pas touché ;
  5. relancé après une installation sans file, imprimante branchée : la file apparaît (la mise à jour du paquet).
`codesign` est une doublure (le vrai ne vérifie que sur macOS) ; le reste est le vrai script, avec les vrais install.sh et lib-m12w.sh."""
import os
import shutil
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_install import FILE, RACINE, Banc, ecrire, lire  # noqa: E402
from test_install_sans_hp import FIXTURES, Fixtures  # noqa: E402

POSTINSTALL = os.path.join(RACINE, "packaging", "pkg", "scripts", "postinstall")


class TestPostinstall(Fixtures, Banc):
    avec_file_hp = False

    def setUp(self):
        super().setUp()
        # Le dossier des scripts du paquet, tel que build-pkg.sh l'assemble : postinstall, filtre, VERSION, packaging/…
        self.paquet = os.path.join(self.tmp, "paquet-scripts")
        os.makedirs(os.path.join(self.paquet, "packaging"))
        shutil.copy(POSTINSTALL, self.paquet)
        # build-pkg.sh copie tous les PPD (un par modèle, 35 depuis la v0.3.0) par un motif : le paquet de test aussi
        ppds = sorted(f for f in os.listdir(os.path.join(RACINE, "packaging")) if f.endswith("-natif.ppd"))
        self.assertEqual(len(ppds), 35)
        for nom in ("install.sh", "uninstall.sh", "lib-m12w.sh", "diagnostic.sh", *ppds):
            shutil.copy(os.path.join(RACINE, "packaging", nom), os.path.join(self.paquet, "packaging"))
        shutil.copy(self.binaire, os.path.join(self.paquet, "rastertom12w"))
        os.chmod(os.path.join(self.paquet, "rastertom12w"), 0o755)
        ecrire(os.path.join(self.paquet, "VERSION"), "9.9.9\n")
        self.ppd_systeme = os.path.join(self.imp, "PPDs", "Contents", "Resources", "HP_LaserJet_Pro_M12w_natif.ppd")
        # Doublures : codesign (vérifie / décrit) et stat -f %Su /dev/console (l'utilisateur de la console). Le reste de stat est le vrai.
        ecrire(os.path.join(self.bin, "codesign"),
               '#!/bin/sh\ncase "$1" in\n --verify) exit "${STUB_CODESIGN_RC:-0}" ;;\n'
               ' -dv) echo "TeamIdentifier=${STUB_TEAM:-YU42B35YS4}" >&2; exit 0 ;;\nesac\nexit 2\n')
        ecrire(os.path.join(self.bin, "stat"),
               '#!/bin/sh\n[ "$1 $2 $3" = "-f %Su /dev/console" ] && { echo testeur; exit 0; }\nexec /usr/bin/stat "$@"\n')
        for nom in ("codesign", "stat"):
            os.chmod(os.path.join(self.bin, nom), 0o755)

    def brancher(self):
        self.env["FAKECUPS_LPINFO"] = os.path.join(FIXTURES, "avec-serie.txt")

    def postinstall(self, **env):
        return subprocess.run(["/bin/bash", os.path.join(self.paquet, "postinstall")], capture_output=True, text=True,
                              env=dict(self.env, **env), timeout=60)

    def test_imprimante_branchee_la_file_est_creee(self):
        self.brancher()
        r = self.postinstall()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)
        self.assertIn("queue HP_LaserJet_Pro_M12w_natif created", r.stdout)
        self.assertIn("version=9.9.9", lire(os.path.join(self.dossier, ".pilote-hp-m12w")))
        self.assertTrue(os.access(os.path.join(self.dossier, "rastertom12w"), os.X_OK))

    def test_aucune_imprimante_filtre_et_ppd_sans_file_et_le_paquet_reussit(self):
        r = self.postinstall()  # pas de FAKECUPS_LPINFO : rien de branché
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 1, "aucune file")
        self.assertTrue(os.path.isfile(self.ppd_systeme), "le PPD est là pour Réglages > Imprimantes")
        self.assertTrue(os.path.isfile(os.path.join(self.dossier, "rastertom12w")))
        self.assertIn("add the printer in System Settings", r.stdout)

    def test_deux_imprimantes_meme_repli_sans_choisir(self):
        self.env["FAKECUPS_LPINFO"] = os.path.join(FIXTURES, "deux-imprimantes.txt")
        r = self.postinstall()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 1, "le script ne choisit pas entre deux imprimantes")
        self.assertTrue(os.path.isfile(self.ppd_systeme))

    def test_signature_qui_n_est_pas_la_notre_refus_et_rien_d_ecrit(self):
        for env in ({"STUB_CODESIGN_RC": "1"}, {"STUB_TEAM": "AUTRE12345"}):
            with self.subTest(env=env):
                r = self.postinstall(**env)
                self.assertEqual(r.returncode, 1, r.stderr + r.stdout)
                self.assertIn("not our Developer ID", r.stdout)
                self.assertFalse(os.path.exists(self.dossier))
                self.assertFalse(os.path.exists(self.ppd_systeme))

    def test_dossier_qui_n_est_pas_a_nous_refus_sans_y_toucher(self):
        os.makedirs(self.dossier)
        ecrire(os.path.join(self.dossier, "a-quelqu-un-d-autre.txt"), "à garder\n")
        r = self.postinstall()
        self.assertEqual(r.returncode, 1, r.stderr + r.stdout)
        self.assertEqual(os.listdir(self.dossier), ["a-quelqu-un-d-autre.txt"])
        self.assertFalse(os.path.exists(self.ppd_systeme))

    def test_relance_imprimante_branchee_apres_une_installation_sans_file_cree_la_file(self):
        self.assertEqual(self.postinstall().returncode, 0)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 1)
        self.brancher()
        r = self.postinstall()
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(self.cups("lpstat", "-p", FILE).returncode, 0)

    def test_paquet_incomplet(self):
        os.unlink(os.path.join(self.paquet, "rastertom12w"))
        r = self.postinstall()
        self.assertEqual(r.returncode, 1)
        self.assertIn("package incomplete", r.stdout)


if __name__ == "__main__":
    unittest.main()
