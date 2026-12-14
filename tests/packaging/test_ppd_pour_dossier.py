"""packaging/lib-m12w.sh : ppd_pour_dossier, la seule transformation que l'installeur fait subir au PPD du dépôt.

Pourquoi ce fichier existe : packaging/derive-ppd.py (retiré) fabriquait le PPD de la file à partir de celui de HP et avait 42 tests
(tests/packaging/test_derive_ppd.py, retiré aussi). L'installeur v2 n'a plus de PPD d'entrée à reconnaître : il installe
packaging/m12w-natif.ppd en ne changeant que le chemin du filtre (sed, aucun python3). Ce qui avait un sens pour la dérivation et en a
encore un pour la substitution est repris ICI ; ce qui n'en a plus (bloc des bacs de HP, traductions de « Auto », limite de taille
d'un PPD de HP...) est écrit comme abandonné, avec sa raison, dans docs/PPD.md (§Les 42 tests retirés).

Ce que ce fichier verrouille :
  1. sur le PPD du dépôt, EXACTEMENT une ligne change (le filtre raster), et vers `<dossier>/rastertom12w` mot pour mot, quelle que
     soit la forme du dossier (`&`, `\\`, `|`, `.`, `*`, `[` : tout ce que `sed` lirait autrement) ;
  2. avec le chemin canonique, le PPD passe tel quel, octet pour octet ;
  3. le coût du filtre (le nombre) et les fins de ligne sont conservés ;
  4. une source qui n'est pas NOTRE PPD est refusée (code 1, message sur la sortie d'erreur, jamais un PPD mal substitué en silence) :
     deux filtres raster, aucun, un autre chemin (celui de HP, un chemin relatif, un chemin qui prolonge le nôtre), marque
     « (natif arm64) » absente, source illisible ;
  5. contrôles positifs : chaque refus est éprouvé sur une source qui ne diffère de la bonne que par la cause du refus, et la bonne
     passe (sinon un refus pourrait venir d'un tout autre défaut)."""
import os
import subprocess
import tempfile
import unittest

ICI = os.path.dirname(os.path.abspath(__file__))
RACINE = os.path.normpath(os.path.join(ICI, "..", ".."))
LIB = os.path.join(RACINE, "packaging", "lib-m12w.sh")
PPD_DEPOT = os.path.join(RACINE, "packaging", "m12w-natif.ppd")
PPD_MINIMAL = os.path.join(RACINE, "tests", "fixtures", "m12w-min.ppd")

CANONIQUE = "/Library/Printers/pilote-hp-m12w/rastertom12w"
LIGNE_DEPOT = '*cupsFilter: "application/vnd.cups-raster 100 %s"' % CANONIQUE
DOSSIER = "/Library/Printers/pilote-hp-m12w-essai"


def lire_octets(chemin):
    with open(chemin, "rb") as fh:
        return fh.read()


def pour_dossier(source, dossier=DOSSIER, ecrire_source=True):
    """(code, stderr, octets de la sortie ou None) de ppd_pour_dossier SOURCE DOSSIER DEST, dans un bash qui a chargé la bibliothèque.
    `source` : octets du PPD d'entrée (ou, avec ecrire_source=False, chemin à donner tel quel)."""
    with tempfile.TemporaryDirectory(prefix="m12w-ppd.") as t:
        if ecrire_source:
            src = os.path.join(t, "source.ppd")
            with open(src, "wb") as fh:
                fh.write(source)
        else:
            src = source
        dest = os.path.join(t, "dest.ppd")
        env = dict(os.environ, M12W_TEST_SANS_ROOT="1")
        r = subprocess.run(["/bin/bash", "-c", '. "$1"; ppd_pour_dossier "$2" "$3" "$4"', "bash", LIB, src, dossier, dest],
                           capture_output=True, text=True, env=env, timeout=30)
        sortie = lire_octets(dest) if os.path.exists(dest) else None
    return r.returncode, r.stderr, sortie


class Depot(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.depot = lire_octets(PPD_DEPOT)

    def setUp(self):
        # Le PPD du dépôt est la référence de tous les contrôles positifs : s'il ne passait pas, aucun refus ne voudrait rien dire.
        self.assertIn(LIGNE_DEPOT.encode(), self.depot.splitlines(), "la ligne du filtre du dépôt a changé : relire ce fichier")
        code, err, _ = pour_dossier(self.depot)
        self.assertEqual(code, 0, "CONTRÔLE POSITIF : le PPD du dépôt doit passer. " + err)

    def variante(self, ancien, nouveau, compte=1):
        """Le PPD du dépôt avec `ancien` remplacé par `nouveau` (octets), en vérifiant que le remplacement a eu lieu."""
        self.assertEqual(self.depot.count(ancien), compte, "la variante ne trouve pas ce qu'elle veut changer : %r" % ancien)
        return self.depot.replace(ancien, nouveau)


class TestSubstitution(Depot):
    def test_une_seule_ligne_change_et_vaut_le_dossier_mot_pour_mot(self):
        # Reprend de test_derive_ppd : test_nominal, lignes_non_concernees_identiques, ppd_reel_seules_cinq_familles_de_lignes_changent
        # (cinq familles de lignes changeaient ; il n'en reste qu'une, et c'est ce qui rend la substitution vérifiable).
        for dossier in (DOSSIER, "/x/a&b", "/x/a|b", "/x/a\\1b", "/x/a&\\&|", "/x/a\\n", "/x/a.b*c[d]", "/x/a b", "/x/é"):
            with self.subTest(dossier=dossier):
                code, err, sortie = pour_dossier(self.depot, dossier)
                self.assertEqual(code, 0, err)
                avant, apres = self.depot.splitlines(True), sortie.splitlines(True)
                self.assertEqual(len(apres), len(avant))
                diff = [(a, b) for a, b in zip(avant, apres) if a != b]
                self.assertEqual(diff, [((LIGNE_DEPOT + "\n").encode(),
                                         ('*cupsFilter: "application/vnd.cups-raster 100 %s/rastertom12w"\n' % dossier).encode())])

    def test_un_commentaire_qui_cite_le_filtre_n_est_pas_touche(self):
        # La substitution ne vise que la LIGNE du mot-clé (début de ligne) : un commentaire qui recopie la ligne du filtre, plus loin,
        # doit rester tel quel. Sans cet ancrage, le sed réécrirait aussi le commentaire (et, sur un PPD à deux vrais filtres, il en
        # cacherait un au contrôle de comptage). Trouvé par mutation : retirer le `^` du sed laissait tous les autres tests verts.
        commentaire = ('*%% ancien : %s\n' % LIGNE_DEPOT).encode()
        source = self.depot + commentaire
        code, err, sortie = pour_dossier(source)
        self.assertEqual(code, 0, err)
        self.assertIn(commentaire, sortie.splitlines(True), "le commentaire a été réécrit")
        avant, apres = source.splitlines(True), sortie.splitlines(True)
        self.assertEqual([i for i, (a, b) in enumerate(zip(avant, apres)) if a != b],
                         [avant.index((LIGNE_DEPOT + "\n").encode())], "une seule ligne change : celle du mot-clé")

    def test_le_chemin_canonique_laisse_le_ppd_octet_pour_octet(self):
        code, err, sortie = pour_dossier(self.depot, "/Library/Printers/pilote-hp-m12w")
        self.assertEqual(code, 0, err)
        self.assertEqual(sortie, self.depot)

    def test_deterministe(self):
        # Reprend de test_derive_ppd : test_deterministe
        premiere = pour_dossier(self.depot)
        seconde = pour_dossier(self.depot)
        self.assertEqual(premiere, seconde)

    def test_le_cout_du_filtre_est_conserve(self):
        # Reprend de test_derive_ppd : test_cout_du_filtre_conserve
        for cout in (b"0", b"100", b"250", b"9999"):
            with self.subTest(cout=cout):
                source = self.variante(LIGNE_DEPOT.encode(), b'*cupsFilter: "application/vnd.cups-raster ' + cout + b" " + CANONIQUE.encode() + b'"')
                code, err, sortie = pour_dossier(source)
                self.assertEqual(code, 0, err)
                self.assertIn(b'*cupsFilter: "application/vnd.cups-raster ' + cout + b" " + DOSSIER.encode() + b'/rastertom12w"',
                              sortie.splitlines())

    def test_les_fins_de_ligne_crlf_sont_conservees(self):
        # Reprend de test_derive_ppd : test_fins_de_ligne_crlf_conservees. Le PPD du dépôt est en LF (le lecteur de données refuse CR),
        # mais un --ppd donné par l'utilisateur peut avoir été converti : la substitution ne doit ni le casser ni le normaliser.
        source = self.depot.replace(b"\n", b"\r\n")
        code, err, sortie = pour_dossier(source)
        self.assertEqual(code, 0, err)
        self.assertEqual(sortie.count(b"\r\n"), source.count(b"\r\n"))
        self.assertEqual(sortie.count(b"\n"), sortie.count(b"\r\n"), "aucun LF nu n'est apparu")
        self.assertIn(('*cupsFilter: "application/vnd.cups-raster 100 %s/rastertom12w"\r\n' % DOSSIER).encode(), sortie)


class TestRefus(Depot):
    """Chaque refus part du PPD du dépôt (qui passe : voir setUp) modifié d'UNE seule façon."""

    def refuse(self, source, fragment_du_message, **kw):
        code, err, _ = pour_dossier(source, **kw)
        self.assertEqual(code, 1, "attendu : refus (code 1), mesuré %s. %s" % (code, err))
        self.assertIn(fragment_du_message, err)
        return err

    def test_deux_filtres_raster(self):
        # Reprend de test_derive_ppd : test_deux_filtres_raster_refuse
        autre = b'*cupsFilter: "application/vnd.cups-raster 100 /usr/libexec/cups/filter/autre"\n'
        self.refuse(self.depot.replace(LIGNE_DEPOT.encode() + b"\n", LIGNE_DEPOT.encode() + b"\n" + autre), "2 ligne(s)")

    def test_aucun_filtre_raster(self):
        # Reprend de test_derive_ppd : test_zero_filtre_raster_refuse
        self.refuse(self.variante(LIGNE_DEPOT.encode() + b"\n", b""), "0 ligne(s)")

    def test_le_ppd_minimal_du_depot_n_a_pas_de_filtre_donc_est_refuse(self):
        # Contrôle sur un VRAI fichier du dépôt (tests/fixtures/m12w-min.ppd) : pas de ligne de filtre du tout.
        self.assertNotIn(b"cupsFilter", lire_octets(PPD_MINIMAL))
        self.refuse(PPD_MINIMAL, "0 ligne(s)", ecrire_source=False)

    def test_filtre_d_un_autre_chemin(self):
        # Reprend de test_derive_ppd : test_chemin_relatif_ou_piege_refuse. Le PPD de HP vise /Library/Printers/hp/.../rastertozjs : la
        # substitution ne trouve pas NOTRE chemin canonique, ne change rien, et la vérification du résultat refuse.
        for chemin in (b"/Library/Printers/hp/LaserJet/rastertozjs", b"rastertom12w", b"./rastertom12w", b"/tmp/../etc/rastertom12w",
                       b"/Library/Printers/pilote-hp-m12w/rastertom12w/../../../x", b"/Library/Printers/pilote-hp-m12w/rastertom12wx",
                       b"/Library/Printers/pilote-hp-m12w/", b""):
            with self.subTest(chemin=chemin):
                source = self.variante(CANONIQUE.encode(), chemin)
                self.refuse(source, "le filtre raster n'est pas")

    def test_filtre_d_un_autre_type_n_est_pas_un_filtre_raster(self):
        # Reprend de test_derive_ppd : test_filtre_de_type_inconnu_refuse. Un filtre de commande (usbink) n'est pas un filtre raster :
        # il n'est jamais substitué, et il ne compte pas comme le filtre raster qui manque.
        source = self.variante(b"application/vnd.cups-raster 100", b"application/vnd.cups-command 100")
        self.refuse(source, "0 ligne(s)")

    def test_marque_natif_arm64_absente(self):
        # Pas de reprise : la marque que est_a_nous cherche n'existait pas dans le PPD de HP, c'est la dérivation qui l'ajoutait.
        source = self.variante(b"(natif arm64)", b"(arm64)")
        self.refuse(source, "(natif arm64)")

    def test_source_illisible(self):
        code, err, sortie = pour_dossier("/chemin/qui/n/existe/pas.ppd", ecrire_source=False)
        self.assertEqual(code, 1)
        self.assertIn("PPD illisible", err)
        self.assertIsNone(sortie)

    def test_un_refus_ne_dit_pas_que_le_ppd_est_accepte(self):
        # Un refus n'écrit rien sur la sortie standard (l'appelant lit le code, pas le texte).
        with tempfile.TemporaryDirectory(prefix="m12w-ppd.") as t:
            src = os.path.join(t, "s.ppd")
            with open(src, "wb") as fh:
                fh.write(self.depot.replace(LIGNE_DEPOT.encode() + b"\n", b""))
            r = subprocess.run(["/bin/bash", "-c", '. "$1"; ppd_pour_dossier "$2" "$3" "$4"', "bash", LIB, src, DOSSIER,
                                os.path.join(t, "d.ppd")], capture_output=True, text=True,
                               env=dict(os.environ, M12W_TEST_SANS_ROOT="1"), timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stdout, "")


if __name__ == "__main__":
    unittest.main()
