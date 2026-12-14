"""Tests de tools/gen-tables.py : le C généré redit exactement les JSON, et la vérification attrape toute dérive."""
import importlib.machinery
import importlib.util
import json
import os
import re
import shutil
import tempfile
import unittest

ICI = os.path.dirname(os.path.abspath(__file__))
RACINE = os.path.normpath(os.path.join(ICI, "..", ".."))


def charger():
    chemin = os.path.join(RACINE, "tools", "gen-tables.py")
    loader = importlib.machinery.SourceFileLoader("gen_tables", chemin)
    spec = importlib.util.spec_from_loader("gen_tables", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


G = charger()


class TestGenTables(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="gen-tables-test.")
        os.makedirs(os.path.join(self.tmp, "data"))
        for f in G.FICHIERS:
            shutil.copy(os.path.join(RACINE, f), os.path.join(self.tmp, f))

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def modifier(self, fichier, fonction):
        chemin = os.path.join(self.tmp, fichier)
        with open(chemin, encoding="utf-8") as fh:
            d = json.load(fh)
        fonction(d)
        with open(chemin, "w", encoding="utf-8") as fh:
            json.dump(d, fh)

    def test_le_c_redit_les_json(self):
        tables = G.charger(RACINE)
        texte = G.generer_c(tables)
        for mode, s in tables.items():
            bloc = texte.split(f"{G.nom_c(mode)}[")[1].split("};")[0]
            nombres = [int(n) for n in re.findall(r"\d+", bloc.split("= {", 1)[1])]
            attendus = [v for ligne in s for cell in ligne for v in cell]
            self.assertEqual(nombres, attendus, f"mode {mode}")
            self.assertEqual(len(nombres), 12 * 12 * 3)

    def test_deux_tableaux_declares(self):
        h = G.generer_h()
        self.assertIn("m12w_seuils_cc1[", h)
        self.assertIn("m12w_seuils_cc401[", h)

    def test_ecriture_puis_verification_ok(self):
        self.assertEqual(G.main(["g", "--racine", self.tmp]), 0)
        self.assertEqual(G.main(["g", "--racine", self.tmp, "--verifier", "src/halftone_tables.c"]), 0)

    def test_generation_deterministe(self):
        tables = G.charger(RACINE)
        self.assertEqual(G.generer_c(tables), G.generer_c(G.charger(RACINE)))

    def test_derive_du_c_detectee(self):
        G.main(["g", "--racine", self.tmp])
        c = os.path.join(self.tmp, "src", "halftone_tables.c")
        with open(c, encoding="utf-8") as fh:
            texte = fh.read()
        with open(c, "w", encoding="utf-8") as fh:
            fh.write(texte.replace("{", "{ ", 3))
        self.assertEqual(G.main(["g", "--racine", self.tmp, "--verifier", "src/halftone_tables.c"]), 1)

    def test_derive_des_json_detectee(self):
        G.main(["g", "--racine", self.tmp])
        self.modifier(G.FICHIERS[0], lambda d: d["seuils"][0][0].__setitem__(2, d["seuils"][0][0][2] - 1))
        self.assertEqual(G.main(["g", "--racine", self.tmp, "--verifier", "src/halftone_tables.c"]), 1)

    def test_fichier_genere_absent_echoue(self):
        self.assertEqual(G.main(["g", "--racine", self.tmp, "--verifier", "src/halftone_tables.c"]), 1)

    def test_json_invalides_refuses(self):
        cas = {
            "seuil hors octet": lambda d: d["seuils"][3][3].__setitem__(0, 256),
            "seuils non décroissants": lambda d: d["seuils"][1][1].__setitem__(slice(0, 3), [1, 2, 3]),
            "ligne manquante": lambda d: d["seuils"].pop(),
            "booléen au lieu d'un entier": lambda d: d["seuils"][0][0].__setitem__(0, True),
            "mode inconnu": lambda d: d.__setitem__("mode_cupsCompression", 7),
            "tuile 16": lambda d: d.__setitem__("tuile_largeur", 16),
        }
        for nom, f in cas.items():
            with self.subTest(nom):
                shutil.rmtree(self.tmp, ignore_errors=True)   # repart de JSON sains pour chaque cas
                self.setUp()
                self.modifier(G.FICHIERS[0], f)
                self.assertEqual(G.main(["g", "--racine", self.tmp]), 65)

    def test_meme_mode_deux_fois_refuse(self):
        self.modifier(G.FICHIERS[1], lambda d: d.__setitem__("mode_cupsCompression", 401))
        self.assertEqual(G.main(["g", "--racine", self.tmp]), 65)

    def test_les_json_du_depot_sont_valides(self):
        self.assertEqual(sorted(G.charger(RACINE)), [1, 401])


if __name__ == "__main__":
    unittest.main()
