"""Le PPD natif (packaging/m12w-natif.ppd) éprouvé par la VRAIE chaîne CUPS, pas par une relecture de texte.

Ce que cet essai prouve et que `cargo xtask verifier` ne peut pas prouver : verifier relit le PPD comme le filtre C le relit, mais
ne dit rien de ce que fait `cgpdftoraster` (Apple), l'étage qui transforme le PDF en raster AVANT notre filtre et qui lit ses
consignes dans les propriétés du PPD. Avec un PPD minimal, cet étage rend du 1 bit (le filtre refuse alors le travail) ; avec le
PPD natif il doit rendre du gris 8 bits à 600 dpi. Une propriété oubliée ou mal écrite dans le PPD ne se voit que là.

Le déroulé : `cupsfilter -p <ppd> -m application/vnd.cups-raster <pdf>` fait tourner la chaîne jusqu'au raster (le filtre
`*cupsFilter` du PPD n'est donc PAS lancé : on mesure ce que notre filtre RECEVRAIT), on lit l'en-tête de la première page, on referme
le tube. Rien n'est envoyé à une imprimante et aucune file CUPS n'est touchée.

Quand l'essai SAUTE (et le dit à voix haute sur la sortie d'erreur, jamais en silence) : `cupsfilter` absent, ou incapable de
produire un raster même pour le PPD MINIMAL de contrôle (environnement qui ne sait pas rendre un PDF : Linux sans cups-filters, bac à
sable sans accès aux filtres...). Si le PPD minimal passe et que le PPD natif échoue, ce n'est PAS un saut mais un échec : c'est
exactement la panne qu'on cherche. Les essais du PPD natif ne dépendent pas du contrôle : le contrôle (le PPD minimal rend du 1 bit)
dit seulement que l'essai sait voir la différence.

Le corpus est celui de tests/entrees/ : un PDF par taille de papier (les 18 du fichier de données) et quatre PDF A4 (blanc, gris,
noir, texte), les mêmes que ceux du banc golden."""
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import unittest

ICI = os.path.dirname(os.path.abspath(__file__))
RACINE = os.path.normpath(os.path.join(ICI, "..", ".."))
PPD_NATIF = os.path.join(RACINE, "packaging", "m12w-natif.ppd")
PPD_MINI = os.path.join(RACINE, "tests", "fixtures", "m12w-min.ppd")
DONNEES = os.path.join(RACINE, "data", "options-m12w.txt")
ENTREES = os.path.join(RACINE, "tests", "entrees")

TYPE_RASTER = "application/vnd.cups-raster"
# Durée maximale d'UN rendu : le Mac de Sam est souvent saturé (charge 50 à 90), un rendu A4 y prend 2 à 6 s.
DELAI_RENDU_S = 120

# Les PDF du corpus portent les noms de taille de HP ; le fichier de données porte les nôtres (docs/PPD.md §Formats : six noms
# changent). Table explicite plutôt que déduite : un renommage oublié doit casser l'essai, pas être absorbé.
TAILLE_DU_PDF = {
    "16K184x260mm": "184x260mm",
    "16K195x270mm": "195x270mm",
    "16K197x273mm": "197x273mm",
    "8.5x13Custom": "FanFoldGermanLegal",
    "A4": "A4",
    "A5": "A5",
    "A6": "A6",
    "B5JIS": "B5",
    "DoublePostcard": "DoublePostcard",
    "Env10": "Env10",
    "EnvC5": "EnvC5",
    "EnvDL": "EnvDL",
    "EnvISOB5": "EnvISOB5",
    "Executive": "Executive",
    "Legal": "Legal",
    "Letter": "Letter",
    "Monarch": "EnvMonarch",
    "Postcard": "Postcard",
}
PDF_A4_SEULS = ["blanc-A4", "gris-A4", "noir-A4", "texte-A4"]

# Mots de synchronisation d'un flux raster CUPS et ordre des octets qu'ils annoncent (RaSt/RaS2/RaS3 : gros-boutiste).
SYNCHRO = {
    b"RaSt": ">", b"RaS2": ">", b"RaS3": ">",
    b"tSaR": "<", b"2SaR": "<", b"3SaR": "<",
}
TAILLE_SYNCHRO = 4
TAILLE_EN_TETE = 1796
# Décalages des champs de l'en-tête de page (cups_page_header2_t) que l'essai lit.
POS_RESOLUTION = 276
POS_MEDIA_POSITION = 324
POS_TAILLE_PAGE = 352
POS_LARGEUR = 372
POS_HAUTEUR = 376
POS_BITS_PAR_COULEUR = 384
POS_BITS_PAR_PIXEL = 388
POS_OCTETS_PAR_LIGNE = 392
POS_ESPACE_COULEUR = 400
POS_COMPRESSION = 404

# Valeurs attendues du PPD natif (docs/PPD.md §Exigences R5 pour le bac).
ESPACE_GRIS = 0          # CUPS_CSPACE_W
ESPACE_NOIR_1_BIT = 3    # CUPS_CSPACE_K : ce que rend le PPD minimal
COMPRESSION_ATTENDUE = 401  # valeur de `cupsCompression` écrite dans le PPD natif
RESOLUTION_ATTENDUE = (600, 600)
POSITION_BAC_AUTO = 7    # `InputSlot Auto` : << /MediaPosition 7 >>


class Refus(Exception):
    """cupsfilter n'a pas produit de raster exploitable : le texte dit pourquoi (code de sortie, début du flux, stderr)."""


def _environnement():
    # LC_ALL=C : ni date ni message localisé dans ce que l'essai relit. Copie : l'environnement du processus n'est ni modifié ni affiché.
    env = dict(os.environ)
    env["LC_ALL"] = "C"
    return env


def _fin_du_journal(fichier, limite=600):
    fichier.seek(0)
    texte = fichier.read().decode("utf-8", "replace").strip()
    return texte[-limite:] if texte else "(stderr vide)"


def lire_en_tete(ppd, pdf, delai_s=DELAI_RENDU_S):
    """Fait tourner `cupsfilter -p ppd -m application/vnd.cups-raster pdf`, lit l'en-tête de la première page, referme le tube.

    Retourne un dict de champs entiers, ou lève Refus. Le processus fils est toujours attendu ; s'il ne se termine pas après la
    fermeture du tube (SIGPIPE), on le tue lui, par son pid, et on le dit."""
    with tempfile.TemporaryFile() as journal:
        proc = subprocess.Popen(
            ["cupsfilter", "-p", ppd, "-m", TYPE_RASTER, pdf],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=journal, env=_environnement(),
        )
        coupe = threading.Event()

        def depasse():
            coupe.set()
            proc.kill()

        minuteur = threading.Timer(delai_s, depasse)
        minuteur.start()
        try:
            octets = proc.stdout.read(TAILLE_SYNCHRO + TAILLE_EN_TETE)
        finally:
            proc.stdout.close()
            try:
                code = proc.wait(timeout=30)
            except subprocess.TimeoutExpired:
                proc.kill()
                code = proc.wait()
            minuteur.cancel()
        if coupe.is_set():
            raise Refus(f"délai de {delai_s} s dépassé (cupsfilter tué) ; stderr : {_fin_du_journal(journal)}")
        if len(octets) < TAILLE_SYNCHRO + TAILLE_EN_TETE or octets[:TAILLE_SYNCHRO] not in SYNCHRO:
            raise Refus(
                f"pas d'en-tête raster CUPS : {len(octets)} octet(s) lus, début {octets[:8]!r}, code de sortie {code} ; "
                f"stderr : {_fin_du_journal(journal)}"
            )
    ordre = SYNCHRO[octets[:TAILLE_SYNCHRO]]
    en_tete = octets[TAILLE_SYNCHRO:]

    def entier(pos, n=1):
        return struct.unpack_from(f"{ordre}{n}I", en_tete, pos)

    return {
        "synchro": octets[:TAILLE_SYNCHRO].decode("ascii"),
        "HWResolution": entier(POS_RESOLUTION, 2),
        "MediaPosition": entier(POS_MEDIA_POSITION)[0],
        "PageSize": entier(POS_TAILLE_PAGE, 2),
        "cupsWidth": entier(POS_LARGEUR)[0],
        "cupsHeight": entier(POS_HAUTEUR)[0],
        "cupsBitsPerColor": entier(POS_BITS_PAR_COULEUR)[0],
        "cupsBitsPerPixel": entier(POS_BITS_PAR_PIXEL)[0],
        "cupsBytesPerLine": entier(POS_OCTETS_PAR_LIGNE)[0],
        "cupsColorSpace": entier(POS_ESPACE_COULEUR)[0],
        "cupsCompression": entier(POS_COMPRESSION)[0],
    }


def lire_papiers():
    """Les lignes `papier|nom|libellé EN|libellé FR|largeur|hauteur|dmpaper|...|géométrie|zone imprimable` du fichier de données.

    Retourne {nom: {"geometrie": (l, h), "zone": (x0, y0, x1, y1)}}, en points (flottants : la géométrie exacte de `PageSize`). Le format est strict (docs/PPD.md §Fichier de
    données) : une ligne mal formée lève une erreur plutôt que d'être ignorée."""
    papiers = {}
    with open(DONNEES, encoding="utf-8") as f:
        for numero, ligne in enumerate(f, 1):
            ligne = ligne.rstrip("\n")
            if not ligne.startswith("papier|"):
                continue
            champs = ligne.split("|")
            if len(champs) != 10:
                raise ValueError(f"{DONNEES}:{numero}: ligne papier à {len(champs)} champs au lieu de 10")
            geometrie = tuple(float(v) for v in champs[8].split(" "))
            zone = tuple(float(v) for v in champs[9].split(" "))
            if len(geometrie) != 2 or len(zone) != 4:
                raise ValueError(f"{DONNEES}:{numero}: géométrie à {len(geometrie)} nombres (2 attendus), zone à {len(zone)} (4 attendus)")
            papiers[champs[1]] = {"geometrie": geometrie, "zone": zone}
    return papiers


_ETAT = {}


def _etat_de_la_chaine():
    """(raison_du_saut | None, en-tête du PPD minimal | None). Calculé une fois par processus : un rendu coûte 2 à 6 s."""
    if "etat" in _ETAT:
        return _ETAT["etat"]
    if shutil.which("cupsfilter") is None:
        etat = ("cupsfilter est absent du PATH : la chaîne CUPS ne peut pas être éprouvée ici", None)
    else:
        pdf = os.path.join(ENTREES, "coins-A4.pdf")
        try:
            etat = (None, lire_en_tete(PPD_MINI, pdf))
        except Refus as e:
            etat = (f"cupsfilter ne produit aucun raster même pour le PPD minimal de contrôle ({e})", None)
    _ETAT["etat"] = etat
    return etat


def _sauter_a_voix_haute(raison):
    # Un saut silencieux ressemble à une réussite : le message va sur stderr en plus du motif de unittest.
    sys.stderr.write(f"\nSAUT test_cupsfilter_ppd : {raison}\nSAUT test_cupsfilter_ppd : le PPD natif n'a PAS été éprouvé par la chaîne CUPS\n")
    sys.stderr.flush()
    raise unittest.SkipTest(raison)


class CorpusEtDonnees(unittest.TestCase):
    """Garde-fous qui n'ont pas besoin de CUPS : le corpus couvre exactement les tailles du fichier de données."""

    def test_le_corpus_couvre_exactement_les_tailles_du_fichier_de_donnees(self):
        papiers = lire_papiers()
        self.assertEqual(
            sorted(TAILLE_DU_PDF.values()), sorted(papiers),
            "une taille du fichier de données n'a pas de PDF dans tests/entrees (ou l'inverse) : compléter TAILLE_DU_PDF",
        )
        for nom in [f"coins-{stem}" for stem in TAILLE_DU_PDF] + PDF_A4_SEULS:
            self.assertTrue(os.path.isfile(os.path.join(ENTREES, nom + ".pdf")), f"tests/entrees/{nom}.pdf manque")


class PpdNatifParLaChaineCups(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        raison, _ = _etat_de_la_chaine()
        if raison:
            _sauter_a_voix_haute(raison)
        cls.papiers = lire_papiers()

    def _controler(self, pdf, nom_de_taille):
        try:
            h = lire_en_tete(PPD_NATIF, os.path.join(ENTREES, pdf))
        except Refus as e:
            # Le PPD minimal passe (setUpClass l'a vérifié) : si le natif est refusé, c'est la panne cherchée.
            self.fail(f"cupsfilter refuse le PPD natif alors qu'il rend un raster pour le PPD minimal : {e}")
        self.assertEqual(h["cupsBitsPerColor"], 8, f"{pdf}: pas du 8 bits par couleur (le PPD minimal donne 1) : {h}")
        self.assertEqual(h["cupsBitsPerPixel"], 8, f"{pdf}: {h}")
        self.assertEqual(h["cupsColorSpace"], ESPACE_GRIS, f"{pdf}: pas de l'espace gris : {h}")
        self.assertEqual(h["cupsCompression"], COMPRESSION_ATTENDUE, f"{pdf}: {h}")
        self.assertEqual(h["HWResolution"], RESOLUTION_ATTENDUE, f"{pdf}: pas de 600 x 600 dpi : {h}")
        self.assertEqual(h["MediaPosition"], POSITION_BAC_AUTO, f"{pdf}: bac Auto attendu (MediaPosition 7) : {h}")
        self.assertEqual(h["cupsBytesPerLine"], h["cupsWidth"], f"{pdf}: 8 bits, un seul canal : une ligne = la largeur : {h}")
        papier = self.papiers[nom_de_taille]
        # L'en-tête raster range la taille de page en ENTIERS, tronqués (515.9055 -> 515) : c'est ainsi que CUPS les écrit.
        attendu_page = tuple(math.floor(v) for v in papier["geometrie"])
        self.assertEqual(tuple(h["PageSize"]), attendu_page, f"{pdf}: taille de page différente de celle du PPD ({nom_de_taille}, {papier['geometrie']}) : {h}")
        # La zone imprimable du PPD (en points) fixe la taille du raster : px = points x 600 / 72, à un pixel près.
        x0, y0, x1, y1 = papier["zone"]
        attendu_l = (x1 - x0) * 600 / 72
        attendu_h = (y1 - y0) * 600 / 72
        self.assertLessEqual(abs(h["cupsWidth"] - attendu_l), 1.0, f"{pdf}: largeur {h['cupsWidth']} px, zone imprimable du PPD = {attendu_l:.2f} px")
        self.assertLessEqual(abs(h["cupsHeight"] - attendu_h), 1.0, f"{pdf}: hauteur {h['cupsHeight']} px, zone imprimable du PPD = {attendu_h:.2f} px")

    def test_chaque_taille_du_ppd_sort_en_gris_8_bits_a_600_dpi(self):
        for stem, nom in TAILLE_DU_PDF.items():
            with self.subTest(pdf=f"coins-{stem}.pdf", taille=nom):
                self._controler(f"coins-{stem}.pdf", nom)

    def test_les_pdf_a4_blanc_gris_noir_texte_sortent_de_la_meme_facon(self):
        for stem in PDF_A4_SEULS:
            with self.subTest(pdf=f"{stem}.pdf"):
                self._controler(f"{stem}.pdf", "A4")


class ControleDuPpdMinimal(unittest.TestCase):
    """Contrôle positif : sans les propriétés du PPD natif la chaîne rend du 1 bit. Si ce n'était plus vrai, l'essai ci-dessus ne
    verrait plus rien (il passerait pour n'importe quel PPD) : cet essai le dit. Il ne conditionne pas les autres."""

    def test_le_ppd_minimal_rend_du_1_bit_donc_l_essai_sait_voir_la_difference(self):
        raison, h = _etat_de_la_chaine()
        if raison:
            _sauter_a_voix_haute(raison)
        self.assertEqual(h["cupsBitsPerColor"], 1, f"le PPD minimal ne rend plus du 1 bit : l'essai ne discrimine plus : {h}")
        self.assertEqual(h["cupsColorSpace"], ESPACE_NOIR_1_BIT, h)
        self.assertEqual(h["cupsCompression"], 0, h)


def _cupstestppd(ppd):
    r = subprocess.run(
        ["cupstestppd", "-W", "filters", ppd],
        stdin=subprocess.DEVNULL, capture_output=True, env=_environnement(), timeout=120, check=False,
    )
    sortie = (r.stdout + r.stderr).decode("utf-8", "replace")
    return r.returncode, [l for l in sortie.splitlines() if l.strip()]


@unittest.skipIf(shutil.which("cupstestppd") is None, "cupstestppd est absent du PATH : le PPD n'a pas été validé par l'outil de CUPS")
class ValidationParCupstestppd(unittest.TestCase):
    def test_le_ppd_natif_est_valide_et_ne_se_plaint_de_rien_d_autre_que_du_filtre_absent(self):
        # `-W filters` : cupstestppd contrôle aussi que le fichier du `*cupsFilter` existe, est à root et n'est pas inscriptible
        # (docs/PPD.md §Contrôles). Le filtre n'est installé que par l'installeur : sur une machine neuve ce contrôle-là
        # dégrade en avertissement, et c'est la SEULE ligne tolérée en plus du verdict. La langue du message n'entre pas en jeu.
        code, lignes = _cupstestppd(PPD_NATIF)
        self.assertEqual(code, 0, "\n".join(lignes))
        self.assertTrue(lignes, "cupstestppd n'a rien dit")
        en_trop = [l for l in lignes[1:] if "cupsFilter" not in l]
        self.assertEqual(en_trop, [], "cupstestppd signale autre chose que le filtre absent :\n" + "\n".join(lignes))

    def test_controle_positif_un_ppd_incomplet_est_refuse_par_le_meme_outil(self):
        code, lignes = _cupstestppd(PPD_MINI)
        self.assertNotEqual(code, 0, "cupstestppd accepte le PPD minimal : l'essai précédent ne prouve plus rien\n" + "\n".join(lignes))


if __name__ == "__main__":
    unittest.main()
