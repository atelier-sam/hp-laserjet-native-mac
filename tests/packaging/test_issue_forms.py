"""Les formulaires de ticket GitHub (.github/ISSUE_TEMPLATE/*.yml) : leur schéma, tel que GitHub l'exige, et ce que le projet leur demande.

GitHub ne dit PAS pourquoi il refuse un formulaire : il l'ignore, et le visiteur retombe sur un ticket vide. Ce fichier verrouille donc, hors
ligne, les règles du schéma documentées par GitHub (clés de tête, types d'éléments, identifiants uniques, pas d'option « None » dans un menu,
au moins un champ obligatoire…) et celles du projet : le diagnostic est demandé, la case de confidentialité est obligatoire, le texte
« Diagnostic output » n'est pas un `render:` (qui mettrait le bloc markdown du diagnostic dans un bloc de code).

PyYAML est requis (python3-yaml) : sans lui, les tests sont SAUTÉS avec un message, jamais verts à vide."""
import os
import re
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # `python3 -I fichier.py` ne met pas le dossier du script dans le chemin
from test_install import RACINE  # noqa: E402

try:
    import yaml
except ImportError:  # pragma: no cover
    yaml = None

DOSSIER = os.path.join(RACINE, ".github", "ISSUE_TEMPLATE")
FORMULAIRES = ("bug_report.yml", "printer_compat.yml", "feature_request.yml")
TYPES = {"markdown", "textarea", "input", "dropdown", "checkboxes"}
# Les étiquettes (labels) que les formulaires posent : elles doivent exister sur le dépôt, sinon GitHub les ignore sans bruit.
ETIQUETTES_EXISTANTES = {"bug", "enhancement", "compatibility"}


def charger(nom):
    with open(os.path.join(DOSSIER, nom), encoding="utf-8") as fh:
        return yaml.safe_load(fh)


FORMULAIRES_AVEC_DIAGNOSTIC = ("bug_report.yml", "printer_compat.yml")
from test_modeles import MODELES  # noqa: E402  (les 35 modèles, écrits à la main)


@unittest.skipIf(yaml is None, "SAUT : PyYAML absent (python3-yaml) : les formulaires de ticket ne sont PAS vérifiés")
class TestFormulaires(unittest.TestCase):
    def test_le_formulaire_de_compatibilite_liste_les_35_modeles(self):
        menu = charger("printer_compat.yml")
        options = [o for e in menu["body"] if e.get("id") == "model" for o in e["attributes"]["options"]]
        for mdl, (_, _, nom, _, etat, _) in MODELES.items():
            correspondantes = [o for o in options if o == "%s (%s)" % (nom, etat)]
            self.assertEqual(len(correspondantes), 1, mdl)
        # l'option « autre modèle » reste, et rien d'autre que les 35 modèles et elle
        self.assertEqual(len(options), len(MODELES) + 1)
        self.assertIn("(tested)", [o for o in options if "M12w" in o][0])
        self.assertEqual(sum(1 for o in options if o.endswith("(tested)")), 1)

    def test_le_formulaire_de_bug_liste_les_35_modeles(self):
        menu = charger("bug_report.yml")
        options = [o for e in menu["body"] if e.get("id") == "model" for o in e["attributes"]["options"]]
        for mdl, (_, _, nom, _, _, _) in MODELES.items():
            self.assertEqual(options.count(nom), 1, mdl)
        self.assertEqual(len(options), len(MODELES) + 1)

    def test_le_gabarit_markdown_a_disparu(self):
        self.assertFalse(os.path.exists(os.path.join(DOSSIER, "bug_report.md")), "un .md à côté des formulaires les concurrence")

    def test_chaque_formulaire_a_les_cles_de_tete(self):
        for nom in FORMULAIRES:
            with self.subTest(formulaire=nom):
                f = charger(nom)
                for cle in ("name", "description", "body"):
                    self.assertTrue(f.get(cle), "%s : clé « %s » manquante" % (nom, cle))
                self.assertIsInstance(f["body"], list)
                self.assertLessEqual(set(f), {"name", "description", "body", "title", "labels", "assignees", "projects", "type"})
                for etiquette in f.get("labels", []):
                    self.assertIn(etiquette, ETIQUETTES_EXISTANTES, "%s : l'étiquette %r n'existe pas sur le dépôt" % (nom, etiquette))

    def test_elements_types_et_identifiants(self):
        for nom in FORMULAIRES:
            with self.subTest(formulaire=nom):
                ids = []
                for e in charger(nom)["body"]:
                    self.assertIn(e.get("type"), TYPES, e)
                    self.assertIsInstance(e.get("attributes"), dict, e)
                    if e["type"] == "markdown":
                        self.assertTrue(e["attributes"].get("value"), "un bloc markdown vide est refusé par GitHub")
                        continue
                    self.assertTrue(e["attributes"].get("label"), "%s : un champ sans label" % nom)
                    if "id" in e:
                        self.assertRegex(e["id"], r"^[A-Za-z0-9_-]+$")
                        ids.append(e["id"])
                self.assertEqual(len(ids), len(set(ids)), "%s : identifiants en double" % nom)
                labels = [e["attributes"]["label"] for e in charger(nom)["body"] if e["type"] != "markdown"]
                self.assertEqual(len(labels), len(set(labels)), "%s : deux champs portent le même label" % nom)

    def test_menus_deroulants(self):
        for nom in FORMULAIRES:
            for e in charger(nom)["body"]:
                if e["type"] != "dropdown":
                    continue
                with self.subTest(formulaire=nom, menu=e.get("id")):
                    options = e["attributes"]["options"]
                    self.assertGreaterEqual(len(options), 2)
                    self.assertEqual(len(options), len(set(map(str, options))), "options en double")
                    self.assertNotIn("None", options, "GitHub réserve « None » : il refuse un menu qui l'a")
                    for o in options:
                        self.assertIsInstance(o, str, "option mal écrite en YAML (un « : » dans une option non guillemetée en fait un dictionnaire) : %r" % (o,))
                        self.assertTrue(o.strip())

    def test_au_moins_un_champ_obligatoire_et_la_case_de_confidentialite(self):
        for nom in ("bug_report.yml", "printer_compat.yml"):
            with self.subTest(formulaire=nom):
                f = charger(nom)
                obligatoires = [e for e in f["body"] if e["type"] != "markdown" and (e.get("validations") or {}).get("required")]
                self.assertGreaterEqual(len(obligatoires), 6)
                cases = [e for e in f["body"] if e["type"] == "checkboxes"]
                self.assertEqual(len(cases), 1)
                self.assertTrue(all(o.get("required") for o in cases[0]["attributes"]["options"]),
                                "la case « j'ai relu le diagnostic » est obligatoire")
        # Dans « checkboxes », `required` est dans chaque option, pas dans `validations`.
        for e in charger("feature_request.yml")["body"]:
            if e["type"] == "checkboxes":
                self.assertNotIn("validations", e)

    def test_le_formulaire_de_bug_demande_ce_que_le_projet_veut(self):
        f = charger("bug_report.yml")
        par_id = {e["id"]: e for e in f["body"] if "id" in e}
        self.assertEqual(f["labels"], ["bug"])
        for cle in ("macos", "chip", "model", "install", "jobtype", "pages", "app", "happened", "expected", "diagnostic"):
            self.assertIn(cle, par_id)
            self.assertTrue(par_id[cle]["validations"]["required"], cle)
        for cle in ("macos", "chip", "model", "install", "jobtype"):
            self.assertEqual(par_id[cle]["type"], "dropdown")
        puces = " ".join(par_id["chip"]["attributes"]["options"])
        for m in ("M1", "M2", "M3", "M4", "M5", "Intel"):
            self.assertIn(m, puces)
        install = " ".join(par_id["install"]["attributes"]["options"])
        self.assertIn(".pkg", install)
        self.assertIn("sources", install.lower())
        travail = " ".join(par_id["jobtype"]["attributes"]["options"]).lower()
        self.assertIn("recto", travail)
        self.assertIn("duplex", travail)
        self.assertEqual(par_id["diagnostic"]["attributes"]["label"], "Diagnostic output")
        self.assertNotIn("render", par_id["diagnostic"]["attributes"], "render: mettrait le bloc markdown du diagnostic dans un bloc de code")

    def test_le_formulaire_de_compatibilite(self):
        f = charger("printer_compat.yml")
        self.assertEqual(f["name"], "My printer model works / doesn't work")
        self.assertEqual(f["labels"], ["compatibility"])
        par_id = {e["id"]: e for e in f["body"] if "id" in e}
        for cle in ("model", "usb_id", "result", "diagnostic"):
            self.assertTrue(par_id[cle]["validations"]["required"], cle)
        resultats = " ".join(par_id["result"]["attributes"]["options"]).lower()
        for mot in ("prints correctly", "blank page", "noise", "nothing happens"):
            self.assertIn(mot, resultats)
        self.assertEqual(par_id["diagnostic"]["attributes"]["label"], "Diagnostic output")

    def test_la_demande_de_fonction(self):
        f = charger("feature_request.yml")
        self.assertEqual(f["labels"], ["enhancement"])

    def test_les_commandes_citees_existent(self):
        # Les formulaires citent le script et ses options : elles doivent exister dans le script.
        script = open(os.path.join(RACINE, "packaging", "diagnostic.sh"), encoding="utf-8").read()
        for nom in ("bug_report.yml", "printer_compat.yml"):
            texte = open(os.path.join(DOSSIER, nom), encoding="utf-8").read()
            self.assertIn("packaging/diagnostic.sh --copier", texte)
            self.assertIn("raw.githubusercontent.com/atelier-sam/hp-laserjet-native-mac/main/packaging/diagnostic.sh", texte)
            for option in set(re.findall(r"--[a-z]+", texte)):
                self.assertIn(option, script, "%s cite %s, que diagnostic.sh ne connaît pas" % (nom, option))

    def test_config_oriente_vers_les_discussions_et_ferme_les_tickets_vides(self):
        c = charger("config.yml")
        self.assertIs(c["blank_issues_enabled"], False)
        urls = [l["url"] for l in c["contact_links"]]
        self.assertIn("https://github.com/atelier-sam/hp-laserjet-native-mac/discussions", urls)
        for l in c["contact_links"]:
            self.assertEqual(set(l), {"name", "url", "about"})
            self.assertTrue(l["url"].startswith("https://"))

    def test_les_readme_pointent_vers_les_formulaires_et_la_bonne_commande(self):
        for nom in ("README.md", "README.fr.md"):
            with self.subTest(readme=nom):
                texte = open(os.path.join(RACINE, nom), encoding="utf-8").read()
                self.assertIn("https://github.com/atelier-sam/hp-laserjet-native-mac/issues/new/choose", texte)
                self.assertIn("bash <(curl -fsSL https://raw.githubusercontent.com/atelier-sam/hp-laserjet-native-mac/main/packaging/diagnostic.sh) --copier", texte)
                self.assertIn("packaging/diagnostic.sh --copier", texte)
                self.assertIn("--capture", texte)


CHEMIN_INSTALLE = "/Library/Printers/pilote-hp-m12w/diagnostic.sh"


class TestLePaquetPoseLeDiagnostic(unittest.TestCase):
    """Depuis la v0.2.0, le .pkg pose diagnostic.sh dans /Library/Printers/pilote-hp-m12w/. Les README et les formulaires donnent ce
    chemin installé, un chemin de clone ET la ligne `curl` (pour la v0.1.0, qui ne le pose pas). Si le paquet cessait de le poser, ces
    textes seraient faux : ce test casse alors, exprès."""

    def test_le_paquet_pose_diagnostic_sh(self):
        for nom in ("install.sh", os.path.join("pkg", "build-pkg.sh")):
            texte = open(os.path.join(RACINE, "packaging", nom), encoding="utf-8").read()
            self.assertIn("diagnostic.sh", texte, "%s ne pose plus diagnostic.sh : mettre à jour les README, les formulaires et ce test" % nom)
        lib = open(os.path.join(RACINE, "packaging", "lib-m12w.sh"), encoding="utf-8").read()
        self.assertRegex(lib, r'FICHIERS_POSES="[^"]*\bdiagnostic\.sh\b')

    def test_les_textes_donnent_le_chemin_installe_et_gardent_le_curl(self):
        curl = "bash <(curl -fsSL https://raw.githubusercontent.com/atelier-sam/hp-laserjet-native-mac/main/packaging/diagnostic.sh) --copier"
        for nom in ("README.md", "README.fr.md"):
            texte = open(os.path.join(RACINE, nom), encoding="utf-8").read()
            with self.subTest(fichier=nom):
                self.assertIn(CHEMIN_INSTALLE + " --copier", texte)
                self.assertIn(curl, texte, "la commande curl reste, pour les utilisateurs de la v0.1.0")
        for nom in FORMULAIRES_AVEC_DIAGNOSTIC:
            texte = open(os.path.join(DOSSIER, nom), encoding="utf-8").read()
            with self.subTest(fichier=nom):
                self.assertIn(CHEMIN_INSTALLE + " --copier", texte)
                self.assertIn(curl, texte)


if __name__ == "__main__":
    unittest.main()
