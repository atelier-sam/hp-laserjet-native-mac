"""packaging/systeme/ecouteur-m12w.py : l'écouteur local de verifier.sh et le contrôle de l'écho de vie.

Deux parties, éprouvées à part du vérificateur (qui, lui, les prouve ensemble dans test_verifier.py) :
  1. le CONTRÔLE (`retirer-echo`, fonction `analyser`) : UNE ligne `@PJL ECHO <jeton>\\r\\n`, juste après la première ligne
     `@PJL INFO STATUS\\r\\n`, jeton [0-9a-f-]{1,40} ; le flux rendu est le flux reçu SANS cette ligne et sans rien d'autre.
     C'est lui qui fait que l'absence d'écho (un filtre que cupsd n'arme pas) est rouge, et que deux échos ou un écho mal placé le sont ;
  2. l'ÉCOUTEUR (`ecouter`) : 127.0.0.1 seulement, un seul client, tout ce qui arrive est écrit dans le fichier, il s'arrête quand le
     client ferme (comme `nc -l`), et il répond comme la M12w à chaque `@PJL ECHO <jeton>` et à l'épilogue `@PJL EOJ` (fin de
     travail ; formes mesurées, tests/unit/retour-reel/)."""
import importlib.util
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest

ICI = os.path.dirname(os.path.abspath(__file__))
RACINE = os.path.normpath(os.path.join(ICI, "..", ".."))
SCRIPT = os.path.join(RACINE, "packaging", "systeme", "ecouteur-m12w.py")
CAPTURE_REELLE = os.path.join(RACINE, "tests", "unit", "retour-reel", "echo-jeton-avec-pagecount-perime.bin")
# Le travail réel d'une page en Auto (27/10) : ses octets 197..240 sont la fin de travail que la M12w a dite.
CAPTURE_TRAVAIL = os.path.join(RACINE, "tests", "unit", "retour-reel", "travail-auto-1page.bin")

_spec = importlib.util.spec_from_file_location("ecouteur_m12w", SCRIPT)
ecouteur = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ecouteur)

MARQUEUR = b"@PJL INFO STATUS\r\n"
AVANT = b"\x1b%-12345X@PJL\r\n@PJL SET DENSITY = 3\r\n" + MARQUEUR
SUITE = b'@PJL JOB NAME="essai"\r\n\x1b%-12345X\x00\x01binaire\xff\xfe'
JETON = b"631b-146931e218df8-0"


def echo(jeton=JETON):
    return b"@PJL ECHO " + jeton + b"\r\n"


class TestControleDeLEcho(unittest.TestCase):
    def test_un_echo_juste_apres_info_status_est_retire_et_rien_d_autre(self):
        jeton, reste = ecouteur.analyser(AVANT + echo() + SUITE)
        self.assertEqual(jeton, JETON.decode())
        self.assertEqual(reste, AVANT + SUITE, "le flux sans l'écho est EXACTEMENT le flux que le filtre rejoué hors cupsd écrit")

    def test_aucun_echo_est_refuse_le_filtre_n_etait_pas_arme(self):
        with self.assertRaisesRegex(ecouteur.Refus, "aucune ligne @PJL ECHO"):
            ecouteur.analyser(AVANT + SUITE)

    def test_deux_echos_sont_refuses(self):
        for nom, flux in (("de suite", AVANT + echo() + echo() + SUITE),
                          ("l'un loin de l'autre", AVANT + echo() + SUITE + echo(b"aa-bb-1")),
                          ("le même jeton deux fois ailleurs", AVANT + echo() + SUITE + echo())):
            with self.subTest(nom):
                with self.assertRaisesRegex(ecouteur.Refus, "2 lignes @PJL ECHO au lieu d'une"):
                    ecouteur.analyser(flux)

    def test_un_echo_qui_n_est_pas_juste_apres_info_status_est_refuse(self):
        for nom, flux in (("avant la ligne INFO STATUS", AVANT[:-len(MARQUEUR)] + echo() + MARQUEUR + SUITE),
                          ("plus loin dans le flux", AVANT + SUITE + echo()),
                          ("après une autre ligne", AVANT + b"@PJL INFO ID\r\n" + echo() + SUITE),
                          ("après un octet de trop", AVANT + b" " + echo() + SUITE)):
            with self.subTest(nom):
                with self.assertRaisesRegex(ecouteur.Refus, "pas juste après @PJL INFO STATUS"):
                    ecouteur.analyser(flux)

    def test_un_flux_sans_info_status_est_refuse(self):
        with self.assertRaisesRegex(ecouteur.Refus, "ne contient pas la ligne @PJL INFO STATUS"):
            ecouteur.analyser(b"@PJL\r\n" + echo() + SUITE)

    def test_un_jeton_invalide_est_refuse(self):
        for nom, jeton in (("vide", b""), ("majuscules", b"ABC-1"), ("souligné (valide pour le filtre, pas ce qu'il génère)", b"a_b"),
                           ("espace", b"a b"), ("41 caractères", b"a" * 41), ("hors alphabet", b"xyz")):
            with self.subTest(nom):
                with self.assertRaisesRegex(ecouteur.Refus, r"pas juste après @PJL INFO STATUS, ou son jeton n'est pas"):
                    ecouteur.analyser(AVANT + echo(jeton) + SUITE)

    def test_les_jetons_valides_passent_jusqu_a_40_caracteres(self):
        for jeton in (b"0", b"f-0-a", b"a" * 40, b"-", JETON):
            with self.subTest(jeton):
                self.assertEqual(ecouteur.analyser(AVANT + echo(jeton) + SUITE)[0], jeton.decode())

    def test_une_ligne_sans_retour_chariot_est_refusee(self):
        for fin in (b"\n", b"", b"\r"):
            with self.subTest(fin):
                with self.assertRaises(ecouteur.Refus):
                    ecouteur.analyser(AVANT + b"@PJL ECHO " + JETON + fin + SUITE)

    def test_seule_la_premiere_ligne_info_status_compte(self):
        # Le titre du travail vient après (assaini) : mais si une seconde ligne INFO STATUS suivait, l'écho reste lié à la PREMIÈRE.
        flux = AVANT + echo() + MARQUEUR + SUITE
        self.assertEqual(ecouteur.analyser(flux)[1], AVANT + MARQUEUR + SUITE)


class TestLigneDeCommande(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="test-ecouteur.")
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def lancer(self, *args):
        return subprocess.run([sys.executable, "-I", SCRIPT, *args], capture_output=True, text=True, timeout=30)

    def test_retirer_echo_ecrit_le_flux_sans_l_echo_et_rend_le_jeton(self):
        entree, sortie = os.path.join(self.tmp, "recu.bin"), os.path.join(self.tmp, "sans.bin")
        with open(entree, "wb") as fh:
            fh.write(AVANT + echo() + SUITE)
        r = self.lancer("retirer-echo", entree, sortie)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, JETON.decode() + "\n", ""))
        with open(sortie, "rb") as fh:
            self.assertEqual(fh.read(), AVANT + SUITE)

    def test_un_refus_rend_1_dit_pourquoi_et_n_ecrit_pas_de_sortie(self):
        entree, sortie = os.path.join(self.tmp, "recu.bin"), os.path.join(self.tmp, "sans.bin")
        with open(entree, "wb") as fh:
            fh.write(AVANT + SUITE)
        r = self.lancer("retirer-echo", entree, sortie)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stdout, "")
        self.assertIn("retirer-echo: aucune ligne @PJL ECHO", r.stderr)
        self.assertFalse(os.path.exists(sortie), "pas de flux « propre » à comparer quand le contrôle est refusé")

    def test_un_appel_mal_forme_rend_64(self):
        for args in ((), ("ecouter",), ("ecouter", "pas-un-port", "f"), ("retirer-echo", "seul"), ("autre", "a", "b")):
            with self.subTest(args):
                r = self.lancer(*args)
                self.assertEqual(r.returncode, 64)
                self.assertIn("ecouter PORT FICHIER", r.stderr)


def port_libre():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class TestEcouteur(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="test-ecouteur.")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.port = port_libre()
        self.fichier = os.path.join(self.tmp, "recu.bin")
        self.err = open(os.path.join(self.tmp, "recu.err"), "wb")
        self.addCleanup(self.err.close)
        self.p = subprocess.Popen([sys.executable, "-I", SCRIPT, "ecouter", str(self.port), self.fichier], stderr=self.err)
        self.addCleanup(self.arreter)  # SON pid seulement

    def arreter(self):
        if self.p.poll() is None:
            self.p.kill()
        self.p.wait()

    def connecter(self):
        """Le premier client sert aussi de sonde : on réessaie tant que l'écouteur n'écoute pas encore."""
        fin = time.monotonic() + 10
        while True:
            try:
                return socket.create_connection(("127.0.0.1", self.port), timeout=5)
            except ConnectionRefusedError:
                self.assertLess(time.monotonic(), fin, "l'écouteur n'écoute pas")
                time.sleep(0.05)

    def journal(self):
        with open(os.path.join(self.tmp, "recu.err")) as fh:
            return fh.read()

    def recu(self):
        with open(self.fichier, "rb") as fh:
            return fh.read()

    def test_il_repond_a_l_echo_comme_la_m12w_forme_mesuree(self):
        with open(CAPTURE_REELLE, "rb") as fh:
            mesure = fh.read()
        self.assertTrue(mesure.endswith(b"@PJL ECHO m12w-jeton-0001\r\n\x0c"))
        with self.connecter() as c:
            c.sendall(AVANT + echo(b"m12w-jeton-0001"))
            c.settimeout(5)
            reponse = c.recv(100)
        self.assertEqual(reponse, mesure[-len(reponse):], "la réponse a la forme octet pour octet de la capture réelle")
        self.assertEqual(reponse, b"@PJL ECHO m12w-jeton-0001\r\n\x0c")

    def test_il_repond_a_chaque_echo_meme_coupe_entre_deux_lectures(self):
        with self.connecter() as c:
            c.settimeout(5)
            c.sendall(b"abc@PJL EC")
            time.sleep(0.15)
            c.sendall(b"HO ff-1-2\r")
            time.sleep(0.15)
            c.sendall(b"\nxyz" + echo(b"0a-0b-3"))
            attendu = b"@PJL ECHO ff-1-2\r\n\x0c@PJL ECHO 0a-0b-3\r\n\x0c"
            recu = b""
            while len(recu) < len(attendu):
                recu += c.recv(100)
        self.assertEqual(recu, attendu)

    def test_il_ne_repond_qu_a_l_echo_et_une_demande_deja_repondue_n_est_pas_repetee(self):
        with self.connecter() as c:
            c.settimeout(0.4)
            c.sendall(AVANT + SUITE)  # INFO STATUS, un travail : l'imprimante a des réponses, pas ce faux écouteur
            with self.assertRaises(socket.timeout):
                c.recv(100)
            c.sendall(echo())
            c.settimeout(5)
            self.assertEqual(c.recv(100), b"@PJL ECHO " + JETON + b"\r\n\x0c")
            c.settimeout(0.4)
            c.sendall(b"x" * 5000)  # des octets qui suivent ne rappellent pas une réponse déjà donnée
            with self.assertRaises(socket.timeout):
                c.recv(100)

    def lire(self, c, n, delai=5):
        """Lit au moins n octets (la connexion est lente à répondre : l'écouteur attend DELAI_FIN_DE_TRAVAIL avant la fin de travail)."""
        c.settimeout(delai)
        recu = b""
        while len(recu) < n:
            morceau = c.recv(200)
            self.assertTrue(morceau, "l'écouteur a fermé avant de répondre")
            recu += morceau
        return recu

    def test_la_fin_de_travail_est_celle_de_la_capture_reelle(self):
        with open(CAPTURE_TRAVAIL, "rb") as fh:
            mesure = fh.read()
        self.assertEqual(ecouteur.FIN_DE_TRAVAIL, mesure[197:241])
        self.assertEqual(ecouteur.FIN_DE_TRAVAIL, b"@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\x0c")
        self.assertIn(ecouteur.FIN_DE_TRAVAIL, mesure)

    def test_il_dit_la_fin_de_travail_apres_l_epilogue_et_pas_avant(self):
        epilogue = b"\x1b%-12345X@PJL EOJ\r\n\x1b%-12345X"
        with self.connecter() as c:
            c.settimeout(0.3)
            c.sendall(AVANT + SUITE)  # un travail sans épilogue : pas de fin de travail
            with self.assertRaises(socket.timeout):
                c.recv(100)
            debut = time.monotonic()
            c.sendall(epilogue)
            reponse = self.lire(c, len(ecouteur.FIN_DE_TRAVAIL))
            attente = time.monotonic() - debut
            self.assertEqual(reponse, ecouteur.FIN_DE_TRAVAIL)
            # Un chiffre écrit ici, pas la constante du module : une constante mise à 0 ferait passer un test qui la relit.
            self.assertGreaterEqual(attente, 0.4,
                                    "la réponse doit venir APRÈS la pose de la marque d'épilogue du filtre, pas dans la foulée")
            c.settimeout(0.6)
            c.sendall(b"des octets apres")  # ... et une seule fois par épilogue
            with self.assertRaises(socket.timeout):
                c.recv(100)
        self.assertIn("fin de travail répondue", self.journal())

    def test_l_epilogue_coupe_entre_deux_lectures_est_repondu_une_fois(self):
        with self.connecter() as c:
            c.sendall(b"x@PJL E")
            time.sleep(0.15)
            c.sendall(b"OJ\r")
            time.sleep(0.15)
            c.sendall(b"\n")
            self.assertEqual(self.lire(c, len(ecouteur.FIN_DE_TRAVAIL)), ecouteur.FIN_DE_TRAVAIL)
            c.settimeout(0.6)
            with self.assertRaises(socket.timeout):
                c.recv(100)

    def test_ni_un_eoj_sans_fin_de_ligne_ni_un_eoj_ailleurs_ne_declenche_rien(self):
        with self.connecter() as c:
            c.settimeout(0.8)
            c.sendall(b"@PJL EOJ")  # pas de CR LF : pas l'épilogue
            c.sendall(b"@PJL EOJX\r\n@PJL EOJ \r\n@PJL  EOJ\r\n")
            with self.assertRaises(socket.timeout):
                c.recv(100)

    def test_l_echo_et_la_fin_de_travail_dans_un_meme_envoi_sont_dans_l_ordre(self):
        with self.connecter() as c:
            c.sendall(AVANT + echo() + b"@PJL EOJ\r\n")
            attendu = b"@PJL ECHO " + JETON + b"\r\n\x0c" + ecouteur.FIN_DE_TRAVAIL
            self.assertEqual(self.lire(c, len(attendu)), attendu)

    def test_il_ecrit_tout_et_s_arrete_quand_le_client_ferme_comme_nc(self):
        donnees = bytes(range(256)) * 4096 + echo() + b"fin"  # 1 Mio, tous les octets, l'écho au milieu de rien
        with self.connecter() as c:
            c.sendall(donnees)
            c.shutdown(socket.SHUT_WR)  # ce que fait le backend socket de CUPS en fin de travail
            c.settimeout(5)
            while c.recv(4096):
                pass
        self.assertEqual(self.p.wait(10), 0)
        self.assertEqual(self.recu(), donnees)
        self.assertIn("octets reçus, connexion fermée", self.journal())
        self.assertIn("écho %s répondu" % JETON.decode(), self.journal())

    def test_le_fichier_est_vide_au_depart_meme_s_il_existait(self):
        # La redirection de nc (« nc -l > fichier ») tronque : un reste d'un essai précédent ne doit pas se mêler au flux reçu.
        self.arreter()
        with open(self.fichier, "wb") as fh:
            fh.write(b"reste d'un essai precedent")
        self.p = subprocess.Popen([sys.executable, "-I", SCRIPT, "ecouter", str(self.port), self.fichier], stderr=self.err)
        with self.connecter() as c:
            c.sendall(b"neuf")
            c.shutdown(socket.SHUT_WR)
        self.assertEqual(self.p.wait(10), 0)
        self.assertEqual(self.recu(), b"neuf")

    def test_un_client_qui_se_connecte_et_ferme_sans_rien_envoyer_arrete_l_ecouteur(self):
        # La file de CAPTURE du vérificateur : le filtre-enveloppe ne rend rien, le backend se connecte puis ferme.
        self.connecter().close()
        self.assertEqual(self.p.wait(10), 0)
        self.assertEqual(self.recu(), b"")

    def test_un_seul_client(self):
        with self.connecter():
            # La poignée de main TCP aboutit avant l'accept() de l'écouteur : on attend qu'il ait accepté (et fermé son écoute).
            fin = time.monotonic() + 10
            while "ecouteur: client" not in self.journal():
                self.assertLess(time.monotonic(), fin, "l'écouteur n'a pas accepté le premier client")
                time.sleep(0.05)
            deuxieme = None
            try:
                with self.assertRaises(OSError):
                    deuxieme = socket.create_connection(("127.0.0.1", self.port), timeout=2)
            finally:
                if deuxieme is not None:
                    deuxieme.close()

    @unittest.skipUnless(shutil.which("lsof"), "lsof absent")
    def test_il_n_ecoute_que_sur_127_0_0_1(self):
        deadline = time.monotonic() + 10
        sortie = ""
        while time.monotonic() < deadline:
            sortie = subprocess.run(["lsof", "-nP", "-a", "-p", str(self.p.pid), "-iTCP", "-sTCP:LISTEN"],
                                    capture_output=True, text=True).stdout
            if str(self.port) in sortie:
                break
            time.sleep(0.1)
        self.assertIn("127.0.0.1:%d" % self.port, sortie)
        self.assertNotIn("*:%d" % self.port, sortie)

    def test_un_port_deja_pris_echoue_net_avec_la_raison_dans_le_journal(self):
        with socket.socket() as occupe:
            occupe.bind(("127.0.0.1", 0))
            occupe.listen(1)
            port = occupe.getsockname()[1]
            r = subprocess.run([sys.executable, "-I", SCRIPT, "ecouter", str(port), os.path.join(self.tmp, "autre.bin")],
                               capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 74)
        self.assertIn("impossible d'écouter sur 127.0.0.1:%d" % port, r.stderr)


if __name__ == "__main__":
    unittest.main()
