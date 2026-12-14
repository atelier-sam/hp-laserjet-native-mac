"""Analyse de `lpinfo -v` (packaging/lib-m12w.sh : uri_usb_modeles, serie_abregee) sur des sorties FIGÉES (tests/fixtures/lpinfo/).

Pourquoi des sorties figées et une analyse de texte : l'URI de la file doit être LUE dans ce que CUPS annonce, jamais construite
(revue R15). La forme réelle répète la marque dans le modèle, `usb://HP/HP%20LaserJet%20Pro%20M12w?serial=…` ; la forme qu'on
aurait écrite à la main (`usb://HP/LaserJet%20Pro%20M12w`, celle du plan v1) ne désigne rien. Un test qui compare l'analyse à une
URI recalculée par le même code ne prouverait rien : les attendus ci-dessous sont des CONSTANTES écrites à la main.

Ce que ce fichier verrouille :
  1. les cinq situations du plan (avec série, sans série, deux imprimantes, autre marque, aucune) plus « autre modèle HP » ;
  2. l'URI rendue est celle de la sortie, octet pour octet, et jamais la forme construite à la main ;
  3. les fixtures ont des dents : une extraction naïve (la première ligne usb://) se trompe sur elles, l'analyse non ;
  4. les cas limites de la ligne (casse, marque longue, doublon, dernière ligne sans saut, modèle voisin) ;
  5. l'abréviation du numéro de série ne livre pas le numéro."""
import os
import subprocess
import unittest

ICI = os.path.dirname(os.path.abspath(__file__))
RACINE = os.path.normpath(os.path.join(ICI, "..", ".."))
LIB = os.path.join(RACINE, "packaging", "lib-m12w.sh")
FIXTURES = os.path.join(RACINE, "tests", "fixtures", "lpinfo")

URI_1 = "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=000000000FAKE0001"
URI_2 = "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=000000000FAKE0002"
URI_SANS_SERIE = "usb://HP/HP%20LaserJet%20Pro%20M12w"
# La forme du plan v1 : le modèle sans la marque répétée. Elle ne doit sortir d'aucune analyse.
URI_CONSTRUITE_A_LA_MAIN = "usb://HP/LaserJet%20Pro%20M12w"

# fixture -> (code attendu, lignes attendues sur la sortie standard)
ATTENDUS = {
    "avec-serie.txt": (0, [URI_1]),
    "sans-serie.txt": (0, [URI_SANS_SERIE]),
    "deux-imprimantes.txt": (2, [URI_1, URI_2]),
    "autre-marque.txt": (1, []),
    "autre-modele-hp.txt": (1, []),
    "aucune.txt": (1, []),
    # les cinq modèles « untested » : même forme d'URI, le nom du modèle en plus
    "m12a.txt": (0, ["usb://HP/HP%20LaserJet%20Pro%20M12a?serial=000000000FAKE0011"]),
    "m11a.txt": (0, ["usb://HP/HP%20LaserJet%20Pro%20M11a?serial=000000000FAKE0012"]),
    "m11w.txt": (0, ["usb://HP/HP%20LaserJet%20Pro%20M11w?serial=000000000FAKE0013"]),
    "m13c.txt": (0, ["usb://HP/HP%20LaserJet%20Pro%20M13c?serial=000000000FAKE0014"]),
    "m13cw.txt": (0, ["usb://HP/HP%20LaserJet%20Pro%20M13cw?serial=000000000FAKE0015"]),
    "m12a-et-m12w.txt": (2, [URI_1, "usb://HP/HP%20LaserJet%20Pro%20M12a?serial=000000000FAKE0011"]),
}


def lire(nom):
    with open(os.path.join(FIXTURES, nom), encoding="utf-8") as fh:
        return fh.read()


def analyser(texte):
    """(code, lignes de la sortie standard) de uri_usb_modeles alimentée par `texte`, dans un bash qui a chargé la bibliothèque."""
    env = dict(os.environ, M12W_TEST_SANS_ROOT="1")
    r = subprocess.run(["/bin/bash", "-c", '. "$1"; uri_usb_modeles', "bash", LIB], input=texte, capture_output=True, text=True,
                       env=env, timeout=30)
    return r.returncode, r.stdout.splitlines(), r.stderr


def serie_abregee(uri):
    env = dict(os.environ, M12W_TEST_SANS_ROOT="1")
    r = subprocess.run(["/bin/bash", "-c", '. "$1"; serie_abregee "$2"', "bash", LIB, uri], capture_output=True, text=True, env=env,
                       timeout=30)
    return r.stdout


def extraction_naive(texte):
    """Ce qu'un installeur pressé ferait : la première URI usb:// de la sortie. Sert de contrôle positif des fixtures."""
    for ligne in texte.splitlines():
        champs = ligne.split()
        if len(champs) == 2 and champs[1].startswith("usb://"):
            return champs[1]
    return None


class TestSortiesFigees(unittest.TestCase):
    def test_chaque_situation_rend_le_code_et_les_uri_attendus(self):
        for nom, (code, uris) in ATTENDUS.items():
            with self.subTest(fixture=nom):
                rc, lignes, err = analyser(lire(nom))
                self.assertEqual(err, "", "l'analyse ne doit rien dire sur la sortie d'erreur")
                self.assertEqual(rc, code)
                self.assertEqual(lignes, uris)

    def test_les_fixtures_listees_sont_toutes_les_fixtures(self):
        presentes = sorted(f for f in os.listdir(FIXTURES) if f.endswith(".txt") and f != "PROVENANCE.txt")
        self.assertEqual(presentes, sorted(ATTENDUS), "une fixture sans attendu (ou l'inverse) ne prouve rien")

    def test_l_uri_rendue_est_celle_de_la_sortie_pas_une_uri_construite(self):
        for nom, (_, uris) in ATTENDUS.items():
            sortie = lire(nom)
            for uri in uris:
                with self.subTest(fixture=nom, uri=uri):
                    self.assertIn(" " + uri + "\n", sortie, "l'URI rendue doit figurer, telle quelle, dans la sortie de lpinfo")
                    self.assertNotEqual(uri, URI_CONSTRUITE_A_LA_MAIN)
                    # la marque est RÉPÉTÉE dans le modèle : c'est la forme que le plan v1 avait manquée
                    self.assertTrue(uri.startswith("usb://HP/HP%20LaserJet%20Pro%20M1"), uri)
        for nom in ATTENDUS:
            with self.subTest(fixture=nom):
                self.assertNotIn(URI_CONSTRUITE_A_LA_MAIN, lire(nom), "la forme construite ne doit figurer dans aucune fixture")

    def test_les_fixtures_ont_des_dents(self):
        """Contrôle positif : l'extraction naïve (première URI usb://) donne une MAUVAISE réponse là où l'analyse refuse."""
        for nom in ("autre-marque.txt", "autre-modele-hp.txt"):
            with self.subTest(fixture=nom):
                naive = extraction_naive(lire(nom))
                self.assertIsNotNone(naive, "la fixture doit contenir de l'usb:// que l'extraction naïve prendrait")
                code, lignes, _ = analyser(lire(nom))
                self.assertEqual((code, lignes), (1, []))
        # deux imprimantes : l'extraction naïve en choisit une en silence ; l'analyse les rend toutes les deux, avec le code 2
        self.assertEqual(extraction_naive(lire("deux-imprimantes.txt")), URI_1)
        self.assertEqual(analyser(lire("deux-imprimantes.txt"))[:2], (2, [URI_1, URI_2]))

    def test_le_bruit_reseau_de_la_meme_imprimante_n_est_pas_une_uri_usb(self):
        # avec-serie.txt porte une ligne dnssd de la M12w : elle ne doit pas être prise pour l'URI de la file
        sortie = lire("avec-serie.txt")
        self.assertIn("dnssd://HP%20LaserJet%20Pro%20M12w", sortie)
        self.assertEqual(analyser(sortie)[1], [URI_1])


class TestCasLimites(unittest.TestCase):
    def test_entree_vide(self):
        self.assertEqual(analyser("")[:2], (1, []))

    def test_derniere_ligne_sans_saut_de_ligne(self):
        self.assertEqual(analyser("direct " + URI_1)[:2], (0, [URI_1]))

    def test_meme_uri_vue_deux_fois_n_est_qu_une_imprimante(self):
        self.assertEqual(analyser("direct %s\ndirect %s\n" % (URI_1, URI_1))[:2], (0, [URI_1]))

    def test_casse_et_marque_longue(self):
        # CUPS normalise la marque, mais l'analyse ne doit pas dépendre de la casse ni de « Hewlett-Packard ». La dernière forme
        # est celle que le plan v1 construisait à la main : si CUPS l'ANNONCE, c'est la bonne ; l'analyse lit, elle ne juge pas.
        for uri in ("usb://hp/hp%20laserjet%20pro%20m12w?serial=X1", "usb://HP/HP%20LaserJet%20Pro%20M12W?serial=X1",
                    "usb://Hewlett-Packard/HP%20LaserJet%20Pro%20M12w?serial=X1", "usb://HP/LaserJet%20Pro%20M12w?serial=X1"):
            with self.subTest(uri=uri):
                self.assertEqual(analyser("direct %s\n" % uri)[:2], (0, [uri]))

    def test_les_modeles_m11_m13_sont_reconnus_et_pas_leurs_voisins(self):
        for mdl in ("M12w", "M12a", "M11a", "M11w", "M13c", "M13cw"):
            uri = "usb://HP/HP%%20LaserJet%%20Pro%%20%s?serial=X1" % mdl
            with self.subTest(modele=mdl):
                self.assertEqual(analyser("direct %s\n" % uri)[:2], (0, [uri]))
        # un mot qui CONTIENT un MDL, ou un modèle de la gamme qui n'est pas dans la liste de HP, n'en est pas un
        for uri in ("usb://HP/HP%20LaserJet%20Pro%20M12wx?serial=X1", "usb://HP/HP%20LaserJet%20Pro%20xm12w?serial=X1",
                    "usb://HP/HP%20LaserJet%20Pro%20M1w?serial=X1", "usb://HP/HP%20LaserJet%20Pro%20M13?serial=X1",
                    "usb://HP/HP%20LaserJet%20Pro%20M11?serial=X1", "usb://HP/HP%20LaserJet%20Pro%20M1131?serial=X1",
                    "usb://HP/HP%20LaserJet%20Pro%20M13cwx?serial=X1", "usb://HP/HP%20LaserJet%20Pro%20M12ab?serial=X1"):
            with self.subTest(uri=uri):
                self.assertEqual(analyser("direct %s\n" % uri)[:2], (1, []))

    def test_les_p1100_et_les_multifonctions_sont_reconnus_et_leurs_voisins_non(self):
        # v0.3.0 : le nom USB de HP dit « Professional » ; un multifonction porte « MFP » après son MDL ; « P1102 » et « P1102w » sont deux modèles
        for mdl in ("P1102", "P1102w", "P1109w", "M1132 MFP", "M1212nf MFP", "M1217nfw MFP", "M1219nfg MFP"):
            uri = "usb://HP/HP%%20LaserJet%%20Professional%%20%s?serial=X1" % mdl.replace(" ", "%20")
            with self.subTest(modele=mdl):
                self.assertEqual(analyser("direct %s\n" % uri)[:2], (0, [uri]))
        for uri in ("usb://HP/HP%20LaserJet%20Professional%20P1102wx?serial=X1", "usb://HP/HP%20LaserJet%20Professional%20P1103?serial=X1",
                    "usb://HP/HP%20LaserJet%20Professional%20P11?serial=X1", "usb://HP/HP%20LaserJet%20Professional%20M1131%20MFP?serial=X1",
                    "usb://HP/HP%20LaserJet%20Professional%20M1212?serial=X1", "usb://HP/HP%20LaserJet%20Professional%20M1212nfx%20MFP?serial=X1"):
            with self.subTest(uri=uri):
                self.assertEqual(analyser("direct %s\n" % uri)[:2], (1, []))

    def test_le_numero_de_serie_n_est_jamais_lu_comme_un_modele(self):
        # un autre modèle HP dont le numéro de série s'écrirait « M12w » ne doit pas être pris pour une M12w
        uri = "usb://HP/HP%20LaserJet%20Pro%20M404dn?serial=M12w"
        self.assertEqual(analyser("direct %s\n" % uri)[:2], (1, []))

    def test_seule_la_classe_direct_compte(self):
        # La même URI annoncée par une autre classe, ou un autre schéma sous « direct », n'est pas une imprimante USB branchée
        self.assertEqual(analyser("network %s\n" % URI_1)[:2], (1, []))
        self.assertEqual(analyser("file %s\n" % URI_1)[:2], (1, []))
        self.assertEqual(analyser("direct ipp://hp/HP%20LaserJet%20Pro%20M12w\n")[:2], (1, []))
        self.assertEqual(analyser("direct usb://Canon/HP%20LaserJet%20Pro%20M12w\n")[:2], (1, []))

    def test_lignes_etrangeres_ignorees(self):
        uri = "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=X1"
        texte = "\n   \nrien de tel\ndirect\ndirect " + uri + " reste\n"
        self.assertEqual(analyser(texte)[:2], (0, [uri]))

    def test_la_decouverte_ne_lit_ni_n_invente_au_dela_de_la_sortie(self):
        # Sans la ligne, pas d'URI : l'analyse ne fabrique jamais la forme d'attente toute seule
        code, lignes, _ = analyser("network socket\n")
        self.assertEqual((code, lignes), (1, []))


class TestSerieAbregee(unittest.TestCase):
    def test_ne_livre_que_les_quatre_derniers_caracteres(self):
        self.assertEqual(serie_abregee(URI_1), "…0001")
        self.assertEqual(serie_abregee(URI_2), "…0002")
        self.assertNotIn("FAKE", serie_abregee(URI_1), "le numéro de série ne doit pas se lire dans le message")

    def test_sans_serie(self):
        self.assertEqual(serie_abregee(URI_SANS_SERIE), "sans série")
        self.assertEqual(serie_abregee("usb://HP/x?autre=1"), "sans série")

    def test_serie_courte_n_est_pas_livree(self):
        self.assertEqual(serie_abregee("usb://HP/x?serial=ABC"), "…")

    def test_serie_au_milieu_d_autres_parametres(self):
        self.assertEqual(serie_abregee("usb://HP/x?interface=1&serial=000000000FAKE0009&z=2"), "…0009")


if __name__ == "__main__":
    unittest.main()
