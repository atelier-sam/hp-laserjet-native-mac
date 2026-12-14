"""Répétition de packaging/systeme/verifier.sh contre un faux cupsd (fakecups.py : `lp` fait tourner le filtre du PPD de la file puis
envoie sa sortie à l'écouteur local, comme le backend socket), AVEC le vrai binaire LIVRÉ build/livre/rastertom12w (le Rust, `make livre`) et de vrais rasters du corpus
gelé. Le faux cupsd ARME le filtre comme le vrai (FAKECUPS_ARME : DEVICE_URI, canal retour sur le descripteur 3, backend qui copie
dans les deux sens en continu) : sinon rien ne verrait la panne du 27/10, où le vérificateur réel était rouge parce que le filtre,
armé par cupsd, attendait de `nc -l` une réponse à son `@PJL ECHO` qui ne vient jamais. Le vérificateur réel ne tourne que sous sudo, par Sam : chaque essai lui coûte un mot de passe, donc sa logique (capture,
écouteurs, comparaisons, refus, nettoyage, photo de la file HP) est éprouvée ici d'abord. Ce que ces tests ne prouvent PAS, et que
seul le vrai cupsd prouve : l'exécution sous le bac à sable de cupsd, root:wheel, le journal de cupsd.

Ce qu'ils verrouillent :
  1. un déroulé nominal est tout vert, ne laisse rien derrière lui, et la file HP est inchangée ;
  2. un flux altéré, une file HP qui dérive, un reste d'essai : le vérificateur le voit (rouge / refus) au lieu de le taire ;
  3. `--nettoyer` retire ce qui est à nous et SEULEMENT cela ;
  4. le filtre est armé sous cupsd : le flux reçu porte UNE ligne d'écho, retirée avant la comparaison, et son absence est rouge."""
import gzip
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_install import (  # noqa: E402
    BLOC_BACS_HP, COMMANDES_QUI_MODIFIENT, HP, INSTALL, RACINE, Banc, ecrire, lire,
)

VERIFIER = os.path.join(RACINE, "packaging", "systeme", "verifier.sh")
BINAIRE = os.path.join(RACINE, "build", "livre", "rastertom12w")
GOLDEN = os.path.join(RACINE, "tests", "golden", "entrees", "a4-defaut", "coins-A4.ras.gz")
GEN_PAGES = os.path.join(RACINE, "tools", "gen-raster-pages.py")
PPD_MIN = os.path.join(RACINE, "tests", "fixtures", "m12w-min.ppd")

FILE_T, FILE_C, FILE_E = "SYSTEME_M12W", "SYSTEME_M12W_CAPTURE", "SYSTEME_M12W_ETRANGER"


def port_libre():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


# Ce banc SAUTE sur une machine sans cargo (`make test` ne construit que le C) : `make portes` le rejoue après `make livre`
# (portes-rust-corps) et refuse de passer si le binaire manque, donc le saut ne cache rien à la porte de livraison.
@unittest.skipUnless(os.path.exists(BINAIRE), "build/livre/rastertom12w absent (lancer make livre)")
@unittest.skipUnless(shutil.which("python3"), "python3 absent")
class TestVerifier(Banc):
    avec_python = True  # l'écouteur et le contrôle de l'écho de verifier.sh sont en Python : ce banc garde le PATH de l'hôte
    rasters = None

    @classmethod
    def setUpClass(cls):
        # Les rasters (32 et 97 Mo) sont produits une fois pour toute la classe.
        cls.rasters = tempfile.mkdtemp(prefix="rasters-verifier.")
        simple = os.path.join(cls.rasters, "coins-A4.ras")
        with gzip.open(GOLDEN) as src, open(simple, "wb") as dst:
            shutil.copyfileobj(src, dst)
        subprocess.run([sys.executable, "-I", GEN_PAGES, simple, os.path.join(cls.rasters, "trois-pages-A4.ras"), "m,128,200"],
                       check=True, capture_output=True)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.rasters, True)

    def setUp(self):
        super().setUp()
        # Un PPD de HP que NOTRE filtre sait lire (celui de Banc est trop sommaire), avec les deux lignes qu'un PPD de HP porte (filtre d'encre et filtre raster de HP) : la file HP du faux CUPS doit rester intacte.
        ecrire(self.ppd_hp, lire(PPD_MIN) + '*NickName: "HP LaserJet Pro M12w, 1.1"\n*ShortNickName: "HP LaserJet M12w"\n'
               '*cupsFilter: "application/vnd.cups-command 100 %s/usbink"\n*cupsCommands: "ReportLevels"\n'
               '*cupsFilter: "application/vnd.cups-raster 100 %s/rastertozjs"\n' % (self.hpdir, self.hpdir) + BLOC_BACS_HP)
        self.spool = os.path.join(self.tmp, "spool")
        os.makedirs(self.spool)
        sudo = os.path.join(self.bin, "sudo")  # le vérificateur lance lp « en tant que Sam » : sans sudo ici, on exécute tel quel
        ecrire(sudo, '#!/bin/sh\n[ "$1" = "-u" ] && shift 2\nexec "$@"\n')
        os.chmod(sudo, 0o755)
        self.env.update(SUDO_USER="sam", FAKECUPS_RASTERS=self.rasters, FAKECUPS_SPOOL_TMP=self.spool,
                        M12W_SPOOL_TMP=self.spool, M12W_PORT_T=str(port_libre()), M12W_PORT_C=str(port_libre()),
                        M12W_PORT_E=str(port_libre()))
        self.env.pop("FAKECUPS_CORROMPT", None)
        self.env.pop("FAKECUPS_LP_TOUCHE", None)
        self.env.pop("FAKECUPS_FILTRE_MUET", None)
        self.env.pop("FAKECUPS_MARQUEUR_BOUGE", None)
        self.env.pop("FAKECUPS_SANS_URI", None)
        self.env.pop("FAKECUPS_SANS_FD3", None)
        self.env.update(M12W_ATTENTE_CAPTURE="3", M12W_ATTENTE_ECOUTEUR="4")
        # Le filtre est ARMÉ comme sous cupsd. Délais courts : la sonde (réponse à l'écho) ne doit pas durer ici. La fenêtre de
        # fin de travail (60 s sous le vrai cupsd) est de 3 s : l'écouteur dit la fin de travail 0,5 s après l'épilogue, comme la
        # vraie machine (forme mesurée le 27/10), donc le filtre sort à 0,5 s ; si la réponse manquait, il attendrait les 3 s.
        self.env.update(FAKECUPS_ARME="1", M12W_T_PROBE_SOFT_MS="500", M12W_T_PROBE_MS="3000", M12W_T_JOBEND_MS="3000")
        self.vider_journal()

    def verifier(self, *args, **env):
        return subprocess.run(["/bin/bash", VERIFIER, *args], capture_output=True, text=True,
                              env=dict(self.env, **env), timeout=420)

    def assert_aucun_reste(self):
        for q in (FILE_T, FILE_C, FILE_E):
            self.assertNotEqual(self.cups("lpstat", "-p", q).returncode, 0, "la file %s traîne" % q)
        self.assertEqual(sorted(d for d in os.listdir(self.imp) if d.startswith("pilote-hp-m12w")), [])
        self.assertEqual(sorted(os.listdir(self.spool)), [], "fichiers de capture oubliés")
        self.assertEqual(os.listdir(self.ppd), [HP + ".ppd"], "PPD oubliés")

    # ---- déroulé nominal --------------------------------------------------------------------------------------------------
    def test_deroule_nominal_tout_vert_sans_reste_et_file_hp_intacte(self):
        avant = self.etat_hp()
        r = self.verifier()
        if os.environ.get("M12W_AFFICHER"):  # relire ce que Sam verra : M12W_AFFICHER=1 python3 -m unittest …
            sys.stderr.write(r.stdout + r.stderr)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("VERIFICATEUR: OK", r.stdout)
        self.assertNotIn("ROUGE", r.stdout + r.stderr)
        for attendu in (
            "cas simple : cupsd a donné",
            "cas simple : octets reçus == filtre rejoué",
            "cas recto-verso-impair : octets reçus == filtre rejoué",
            "uninstall.sh a réussi",
            "une 2e désinstallation ne trouve rien",
            "la photo de la file HP est IDENTIQUE",
            "install refuse le nom de la file HP en minuscules (« hp_laserjet_pro_m12w ») (code 64)",
            "uninstall refuse le nom de la file HP en minuscules (« hp_laserjet_pro_m12w ») (code 64)",
            "aucun travail de la file HP n'a disparu après l'installation",
            "aucun travail présent au début n'a disparu de la file HP",
        ):
            self.assertIn(attendu, r.stdout)
        self.assertEqual(self.etat_hp(), avant)
        self.assert_hp_jamais_modifiee()
        self.assert_aucun_reste()
        # Les seuls travaux envoyés vont à nos deux files d'essai, jamais à la file HP
        cibles = {l[l.index("-d") + 1] for l in self.journal() if l[0] == "lp"}
        self.assertEqual(cibles, {FILE_T, FILE_C})

    def test_les_deux_travaux_sont_rejoues_sur_le_raster_capture(self):
        r = self.verifier()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        # 3 pages réelles + la blanche du recto-verso impair : le flux reçu est plus long que celui d'une page seule
        octets = {}
        for ligne in r.stdout.splitlines():
            if "l'écouteur a reçu" in ligne:
                octets[ligne.split("cas ")[1].split(" :")[0]] = int(ligne.split("reçu ")[1].split(" octets")[0])
        self.assertEqual(set(octets), {"simple", "recto-verso-impair"})
        self.assertGreater(octets["recto-verso-impair"], octets["simple"])

    # ---- le filtre ARMÉ, comme sous le vrai cupsd (27/10) ------------------------------------------------------------------
    def test_le_filtre_est_arme_l_echo_est_dans_le_flux_l_ecouteur_y_repond_et_il_est_retire_avant_la_comparaison(self):
        r = self.verifier()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        du_flux = re.findall(r"UNE ligne @PJL ECHO ([0-9a-f-]{1,40}), juste après @PJL INFO STATUS", r.stdout)
        repondus = re.findall(r"ecouteur: écho ([0-9A-Za-z_-]+) répondu", r.stdout)
        self.assertEqual(len(du_flux), 2, r.stdout)  # un par cas
        self.assertEqual(du_flux, repondus, "l'écouteur répond au jeton qui est dans le flux, cas par cas")
        self.assertEqual(len(set(du_flux)), 2, "un jeton par exécution du filtre, jamais le même")
        # …et la comparaison, faite APRÈS le retrait, est verte : l'écho est la seule différence avec le filtre rejoué hors cupsd
        self.assertEqual(r.stdout.count("hors la ligne d'écho (cupsd n'ajoute ni ne retire rien d'autre)"), 2, r.stdout)

    def test_l_ecouteur_dit_la_fin_de_travail_a_chaque_cas_et_le_filtre_ne_l_attend_pas_en_vain(self):
        """Depuis le 27/10 (P6b) l'écouteur répond à l'épilogue `@PJL EOJ` par la vraie fin de travail de la M12w : une fois par
        cas, jamais « client parti » (le filtre garde la sortie ouverte jusqu'à elle, il ne la manque donc pas)."""
        r = self.verifier()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.count("ecouteur: fin de travail répondue"), 2, r.stdout)
        self.assertNotIn("NON répondue", r.stdout + r.stderr)

    def test_un_filtre_que_cupsd_n_arme_pas_est_rouge_faute_d_echo(self):
        # La preuve par le contraire : sans DEVICE_URI, ou sans descripteur 3, le filtre n'ajoute aucun écho. Le flux est alors
        # exactement celui du filtre rejoué, et ce vérificateur ne prouverait plus le chemin réel du vrai cupsd : c'est rouge.
        for panne in ("FAKECUPS_SANS_URI", "FAKECUPS_SANS_FD3"):
            with self.subTest(panne=panne):
                r = self.verifier(**{panne: "1"})
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertEqual(len(re.findall(r"^  ROUGE cas \S+ : écho de vie : retirer-echo: aucune ligne @PJL ECHO", r.stdout, re.M)),
                                 2, r.stdout)
                self.assertIn("VERIFICATEUR: ROUGE", r.stderr)
                self.assertEqual(r.stdout.count("octets reçus == filtre rejoué"), 2, "le flux, lui, est le bon : seul l'armement manque")
                self.assert_aucun_reste()

    # ---- la comparaison au filtre HP x86_64 (premier passage réel, 24/10 : macOS 27 laisse `arch -x86_64 /usr/bin/true` réussir
    # alors que le filtre HP plante en SIGSEGV ; le vérificateur le comptait rouge) ------------------------------------------
    def poser_filtre_hp(self, corps):
        """Un « filtre HP x86_64 » exécutable, et un `arch` qui lance simplement la commande (le Mac de test n'a pas de vrai x86_64)."""
        arch = os.path.join(self.bin, "arch")
        ecrire(arch, '#!/bin/sh\n[ "$1" = "-x86_64" ] && shift\nexec "$@"\n')
        os.chmod(arch, 0o755)
        filtre = os.path.join(self.hpdir, "rastertozjs")
        ecrire(filtre, "#!/bin/sh\n" + corps)
        os.chmod(filtre, 0o755)

    def test_un_filtre_hp_qui_plante_n_est_pas_rouge_il_n_est_pas_rejoue(self):
        self.poser_filtre_hp("kill -SEGV $$\n")
        r = self.verifier()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.count("filtre HP non rejoué : il plante"), 2, r.stdout)
        self.assertNotIn("ROUGE", r.stdout + r.stderr)
        self.assertNotIn("Segmentation fault", r.stdout + r.stderr, "le message du shell ne doit pas salir le journal")
        self.assert_aucun_reste()

    def test_un_filtre_hp_qui_donne_les_memes_octets_est_vert(self):
        self.poser_filtre_hp('exec "%s" "$@"\n' % BINAIRE)  # le « HP » rend exactement ce que rend notre filtre
        r = self.verifier()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.count("octets reçus == filtre HP (Rosetta)"), 2, r.stdout)

    def test_un_filtre_hp_qui_tourne_et_donne_d_autres_octets_est_rouge(self):
        self.poser_filtre_hp("cat > /dev/null\nprintf 'autre flux'\n")
        r = self.verifier()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("octets reçus ≠ filtre HP", r.stdout)
        self.assertIn("VERIFICATEUR: ROUGE", r.stderr)
        self.assert_aucun_reste()

    # ---- ce que le vérificateur doit VOIR ---------------------------------------------------------------------------------
    def test_un_flux_altere_entre_le_filtre_et_l_ecouteur_est_rouge(self):
        r = self.verifier(FAKECUPS_CORROMPT=FILE_T)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("octets reçus ≠ filtre rejoué", r.stdout)
        self.assertIn("VERIFICATEUR: ROUGE", r.stderr)
        self.assert_aucun_reste()

    def test_une_file_hp_qui_derive_pendant_l_epreuve_est_rouge(self):
        r = self.verifier(FAKECUPS_DERIVE=HP)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("ROUGE", r.stdout)
        self.assertIn("VERIFICATEUR: ROUGE", r.stderr)

    def test_une_file_hp_modifiee_pendant_les_impressions_est_rouge(self):
        # Ni install.sh ni uninstall.sh ne tournent pendant les impressions : seule la photo finale de la file HP peut le voir.
        r = self.verifier(FAKECUPS_LP_TOUCHE=HP)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("la file HP a CHANGÉ pendant l'épreuve", r.stdout)
        self.assertIn("VERIFICATEUR: ROUGE", r.stderr)
        self.assert_aucun_reste()

    # ---- travaux de la file HP : comptés à part de la photo ---------------------------------------------------------------
    def jobs_hp(self):
        return json.loads(lire(os.path.join(self.fake, "etat.json")))["files"][HP]["jobs"]

    def test_des_travaux_deja_en_attente_dans_la_file_hp_sont_toleres(self):
        self.modifier_file(HP, jobs=[41, 42])
        r = self.verifier()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("travaux déjà en attente dans la file HP : 2", r.stdout)
        self.assertNotIn("(info)", r.stdout, "rien n'a été ajouté")
        self.assertEqual(self.jobs_hp(), [41, 42])

    def test_des_travaux_ajoutes_a_la_file_hp_par_un_autre_programme_ne_sont_pas_rouges(self):
        # La file HP de Sam reçoit des travaux d'une application en boucle PENDANT l'épreuve : ce n'est pas un changement de la
        # file (la photo, comparée à l'octet, ne les contient pas) ; ils sont comptés, pas tolérés en silence.
        self.modifier_file(HP, jobs=[41, 42])
        r = self.verifier(FAKECUPS_AJOUTE_JOB="lp:" + HP)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("VERIFICATEUR: OK", r.stdout)
        self.assertIn("travail(aux) ajouté(s) à la file HP pendant l'épreuve par un autre programme", r.stdout)
        self.assertIn("aucun travail présent au début n'a disparu", r.stdout)
        self.assertEqual(self.jobs_hp()[:2], [41, 42])
        self.assertGreater(len(self.jobs_hp()), 2, "l'injection a bien ajouté des travaux")

    def test_un_travail_de_la_file_hp_qui_disparait_pendant_les_impressions_est_rouge(self):
        self.modifier_file(HP, jobs=[41, 42])
        r = self.verifier(FAKECUPS_PERD_JOB="lp:" + HP)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("des travaux de la file HP ont DISPARU pendant l'épreuve", r.stdout)
        self.assertIn("disparu : %s-41 " % HP, r.stdout)
        self.assertIn("VERIFICATEUR: ROUGE", r.stderr)
        self.assert_aucun_reste()

    def test_un_travail_de_la_file_hp_qui_disparait_pendant_l_installation_est_rouge_aussitot(self):
        self.modifier_file(HP, jobs=[41])
        r = self.verifier(FAKECUPS_PERD_JOB="lpadmin:" + HP)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("ROUGE aucun travail de la file HP n'a disparu après l'installation", r.stdout)
        self.assertIn("disparu : %s-41 " % HP, r.stdout)
        self.assertIn("VERIFICATEUR: ROUGE", r.stderr)
        self.assert_aucun_reste()

    def test_une_capture_qui_n_arrive_jamais_est_rouge(self):
        # cupsd répond « envoyé » à lp, puis le filtre de capture échoue (bac à sable) : rien n'est déposé, il faut le dire.
        r = self.verifier(FAKECUPS_FILTRE_MUET=FILE_C)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("le filtre de capture n'a rien déposé", r.stdout)
        self.assertIn("VERIFICATEUR: ROUGE", r.stderr)
        self.assert_aucun_reste()

    def test_un_ecouteur_qui_ne_recoit_rien_est_rouge(self):
        # Le filtre de la file d'essai échoue sans que lp le sache : l'écouteur n'est jamais appelé.
        r = self.verifier(FAKECUPS_FILTRE_MUET=FILE_T)  # la file C reste saine ; seul T se tait
        self.assertIn("aucune connexion", r.stdout)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assert_aucun_reste()

    def test_le_marqueur_d_encre_qui_bouge_n_est_pas_une_derive(self):
        r = self.verifier(FAKECUPS_MARQUEUR_BOUGE="1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_un_travail_refuse_par_cupsd_est_rouge_sans_rien_laisser(self):
        r = self.verifier(FAKECUPS_ECHEC="lp")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("ROUGE", r.stdout)
        self.assert_aucun_reste()

    # ---- restes d'un essai et nettoyage -----------------------------------------------------------------------------------
    def test_refuse_de_demarrer_sur_un_reste_d_essai(self):
        self.cups("lpadmin", "-p", FILE_T, "-E", "-v", "socket://127.0.0.1:9", "-P", self.ppd_hp)
        self.vider_journal()
        r = self.verifier()
        self.assertEqual(r.returncode, 73, r.stdout + r.stderr)
        self.assertIn("--nettoyer", r.stderr)
        self.assertEqual([l for l in self.journal() if l[0] in COMMANDES_QUI_MODIFIENT], [], "rien n'a été touché")

    def test_nettoyer_retire_ce_qui_est_a_nous(self):
        # Reste d'un essai interrompu : notre install.sh avait tourné avec les noms d'essai, puis plus rien.
        r = subprocess.run(["/bin/bash", INSTALL, "--file", FILE_T, "--dossier", os.path.join(self.imp, "pilote-hp-m12w-systeme"),
                            "--binaire", BINAIRE, "--uri", "socket://127.0.0.1:%s" % self.env["M12W_PORT_T"]],
                           capture_output=True, text=True, env=self.env)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = self.verifier("--nettoyer")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("nettoyé", r.stdout)
        self.assert_aucun_reste()
        self.assert_hp_jamais_modifiee()

    def test_nettoyer_ne_touche_pas_une_file_qui_n_est_pas_a_nous(self):
        self.cups("lpadmin", "-p", FILE_T, "-E", "-v", "socket://127.0.0.1:9", "-P", self.ppd_hp)  # PPD de HP : pas le nôtre
        self.vider_journal()
        r = self.verifier("--nettoyer")
        self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
        self.assertIn("n'est pas la nôtre", r.stderr)
        self.assertEqual(self.cups("lpstat", "-p", FILE_T).returncode, 0, "la file étrangère est restée")
        self.assertEqual([l for l in self.journal() if l[0] in COMMANDES_QUI_MODIFIENT], [])

    @unittest.skipIf(os.geteuid() == 0, "ce test suppose un utilisateur sans privilège")
    def test_nettoyer_ne_touche_pas_les_autres_files_d_essai_qui_ne_sont_pas_a_nous(self):
        for nom, uri in ((FILE_C, "socket://127.0.0.1:9"), (FILE_E, "socket://127.0.0.1:10")):
            with self.subTest(file=nom):
                self.cups("lpadmin", "-p", nom, "-E", "-v", uri, "-P", self.ppd_hp)  # PPD de HP : pas le nôtre ; URI qui n'est pas la nôtre
                self.vider_journal()
                r = self.verifier("--nettoyer")
                self.assertEqual(r.returncode, 70, r.stdout + r.stderr)
                self.assertIn("n'est pas la nôtre", r.stderr)
                self.assertEqual(self.cups("lpstat", "-p", nom).returncode, 0, "la file étrangère est restée")
                self.assertEqual([l for l in self.journal() if l[0] in COMMANDES_QUI_MODIFIENT], [])
                self.cups("lpadmin", "-x", nom)

    def test_refuse_sans_root(self):
        env = {k: v for k, v in self.env.items() if k != "M12W_TEST_SANS_ROOT"}
        env["SUDO_USER"] = "sam"
        r = subprocess.run(["/bin/bash", VERIFIER], capture_output=True, text=True, env=env, timeout=60)
        self.assertEqual(r.returncode, 77, r.stderr)
        self.assertIn("à lancer par sudo", r.stderr)


if __name__ == "__main__":
    unittest.main()
