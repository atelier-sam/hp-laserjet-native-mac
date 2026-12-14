"""packaging/diagnostic.sh (T11, revue R12) : un diagnostic à coller dans une issue PUBLIQUE, donc masqué par défaut, et en lecture seule.

Ce que ce fichier verrouille, par ordre d'importance :
  1. LE MASQUE, avec contrôle positif pour chaque famille (numéro de série, nom d'utilisateur, chemins personnels, nom d'un signataire) :
     la sortie `--complet` CONTIENT le motif, la sortie par défaut ne le contient PAS. Sans le contrôle positif, « la sortie par défaut
     n'a pas le motif » pourrait n'être que « le rapport ne dit rien » ; les tests exigent donc aussi que la sortie par défaut garde les
     faits utiles (somme, file, adresse) ;
  2. LA LECTURE SEULE : l'arbre du monde de test est identique avant et après (contenu, taille, droits, dates), le journal du faux CUPS ne
     contient que des lectures (lpstat, lpoptions : ni lpinfo, ni lp, ni lpadmin...), codesign n'est appelé qu'avec -dv, xattr qu'avec
     -p, ioreg qu'avec -p IOUSB -l -w0, et le script ne cite aucune commande qui écrive ou imprime ;
  3. LES FAITS : somme SHA-256 (égale à celle que Python calcule) et comparée à celle du marqueur, version, signature, quarantaine,
     file, adresse, travaux (leur NOMBRE, jamais leur liste), présence USB et comparaison des numéros de série ;
  4. LE MONDE VIDE et les entrées douteuses (rien d'installé, marqueur d'avant la version 2, dossier douteux, outils en échec).

Le monde de test se trouve sous un faux dossier personnel (`<tmp>/Users/utilisateur-fictif`, HOME y pointe) : les chemins que le rapport
écrit sont donc VRAIMENT personnels, sans que le test ne dépende du dossier de la personne qui le lance. Les outils macOS (codesign,
xattr, ioreg, sw_vers) sont remplacés par des doublures qui journalisent leurs arguments ; la forme de la sortie de ioreg est celle
mesurée le 06/11 sur le Mac de développement (`+-o nom@id  <class IOUSBHostDevice…>` puis `"clé" = valeur`)."""
import hashlib
import os
import pwd
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # `python3 -I fichier.py` ne met pas le dossier du script dans le chemin
from test_install import (Banc, FILE, HP, RACINE, ecrire, lire, systeme_sans_python)  # noqa: E402

DIAGNOSTIC = os.path.join(RACINE, "packaging", "diagnostic.sh")

DOSSIER_PERSO = "utilisateur-fictif"
SERIE_FILES = "SERIE123"        # celle de l'adresse de la file HP du faux CUPS (URI_HP dans test_install), donc de la file neuve
SERIE_USB = "SERIE123"          # une M12w branchée dont le numéro est celui des files
SERIE_AUTRE = "USBAUTRE9876"    # une M12w branchée dont le numéro n'est PAS celui des files
SERIE_LEURRE_HP = "LEURREHP4455"
SERIE_LEURRE_AUTRE_MARQUE = "LEURREAPPLE77"
SIGNATAIRE = "Prénom Nom"
UTILISATEUR_REEL = pwd.getpwuid(os.getuid()).pw_name
AUTRE_UTILISATEUR = "marie-fictive"
MASQUE_SERIE = "<série masquée>"

# --- Le registre USB, dans la forme mesurée (voir l'en-tête). Deux leurres : un autre périphérique HP, et une « M12w » d'une autre marque.
def periph(nom, classe, fabricant, produit, vendeur, serie):
    lignes = ["  | +-o %s@02130000  <class %s, id 0x100000a0b, registered, matched, active, busy 0 (28 ms), retain 36>" % (nom, classe)]
    if serie is not None:
        lignes.append('  | |     "USB Serial Number" = "%s"' % serie)
    lignes += ['  | |     "USB Vendor Name" = "%s"' % fabricant, '  | |     "USB Product Name" = "%s"' % produit,
               '  | |     "idVendor" = %d' % vendeur, '  | |     "idProduct" = 4242']
    return "\n".join(lignes)


def registre(*peripheriques):
    tete = ("+-o Root  <class IORegistryEntry, id 0x100000100, retain 38>\n"
            "  +-o AppleT8132USBXHCI@02000000  <class AppleT8132USBXHCI, id 0x10000040a, registered, matched, active, busy 0 (120 ms), retain 73>\n")
    hub = periph("USB3 Gen2 Hub", "IOUSBHostDevice", "Apple", "USB3 Gen2 Hub", 1452, "HUB0000AAAA")
    leurre_hp = periph("HP DeskJet 2700", "IOUSBHostDevice", "HP", "HP DeskJet 2700", 1008, SERIE_LEURRE_HP)
    leurre_marque = periph("M12w Clone", "IOUSBHostDevice", "Autre", "M12w Clone", 1452, SERIE_LEURRE_AUTRE_MARQUE)
    return "\n".join([tete + hub, leurre_hp, leurre_marque, *peripheriques]) + "\n"


def m12w(serie):
    return periph("HP LaserJet Pro M12w", "IOUSBHostDevice", "HP", "HP LaserJet Pro M12w", 1008, serie)


def valeur(sortie, etiquette):
    """La valeur de la première ligne « étiquette : valeur » du rapport. L'alignement des colonnes dépend du shell (bash 3.2 compte les
    octets, pas les caractères, pour %-27s) : on ne le teste donc pas."""
    m = re.search(r"^\s*%s\s*: (.*)$" % re.escape(etiquette), sortie, re.M)
    return None if m is None else m.group(1)


def code_sans_commentaire(chemin):
    return "\n".join(re.sub(r"(^|\s)#.*$", "", l) for l in lire(chemin).splitlines())


def redirections_suspectes(code):
    """Les « > » du code qui n'envoient ni vers /dev/null ni vers un descripteur. Les textes entre guillemets (<série masquée>) et les
    programmes entre apostrophes (awk, sed) sont retirés d'abord : leurs « > » ne sont pas des redirections."""
    sans_textes = re.sub(r'"(?:[^"\\]|\\.)*"', '""', code)
    sans_textes = re.sub(r"'[^']*'", "''", sans_textes)
    # `>>` est UNE redirection (sinon l'ajout en fin de fichier compterait pour deux) ; `>&` copie un descripteur ; `> /dev/null` jette.
    return [sans_textes[max(0, m.start() - 30):m.end() + 30]
            for m in re.finditer(r"(?<![<>-])>>?(?![&>])(?!\s*/dev/null)", sans_textes)]


def sha256_de(chemin):
    with open(chemin, "rb") as fh:
        return hashlib.sha256(fh.read()).hexdigest()


def instantane(racine):
    """Ce qu'on peut observer d'un arbre : pour chaque entrée, type, droits, taille, date, contenu. Hors journaux des doublures (elles
    écrivent à chaque appel, c'est leur travail), dont la date seule est ignorée pour l'état du faux CUPS (son contenu est comparé)."""
    ignores = {os.path.join(racine, "fake", "journal.log"), os.path.join(racine, "fake", "outils.log")}
    vu = {}
    for dossier, noms_dossiers, noms in os.walk(racine):
        for nom in sorted(noms_dossiers + noms):
            chemin = os.path.join(dossier, nom)
            if chemin in ignores:
                continue
            st = os.lstat(chemin)
            contenu = None
            if stat.S_ISREG(st.st_mode):
                with open(chemin, "rb") as fh:
                    contenu = hashlib.sha256(fh.read()).hexdigest()
            elif stat.S_ISLNK(st.st_mode):
                contenu = os.readlink(chemin)
            date = None if os.path.join(racine, "fake") in chemin else st.st_mtime_ns
            vu[os.path.relpath(chemin, racine)] = (stat.S_IFMT(st.st_mode), stat.S_IMODE(st.st_mode), st.st_size, date, contenu)
    return vu


class Monde(Banc):
    """Banc sous un faux dossier personnel, avec des doublures pour codesign, xattr, ioreg, sw_vers."""
    avec_python = False

    def setUp(self):
        systeme_sans_python()  # créé AVANT de déplacer le dossier temporaire : il ne doit pas finir dans le faux dossier personnel
        self.racine_perso = tempfile.mkdtemp(prefix="diag-m12w.")
        self.addCleanup(shutil.rmtree, self.racine_perso, True)
        self.maison = os.path.join(self.racine_perso, "Users", DOSSIER_PERSO)
        os.makedirs(self.maison)
        ancien = tempfile.tempdir
        tempfile.tempdir = self.maison
        try:
            super().setUp()
        finally:
            tempfile.tempdir = ancien
        self.outils = os.path.join(self.tmp, "outils")
        os.makedirs(self.outils)
        self.env.update(HOME=self.maison, USER=UTILISATEUR_REEL, LOGNAME=UTILISATEUR_REEL,
                        PATH=self.outils + os.pathsep + self.env["PATH"], FAKE_OUTILS_LOG=os.path.join(self.fake, "outils.log"))
        self.env.pop("SUDO_USER", None)
        open(self.env["FAKE_OUTILS_LOG"], "w").close()
        self.doublure("sw_vers", 'case "$*" in -productVersion) echo 15.1 ;; *) exit 2 ;; esac')
        # MIGRÉ à la mission 5 : la doublure répondait « quarantaine présente » pour N'IMPORTE QUEL chemin. L'installeur lit désormais la
        # quarantaine du binaire À INSTALLER avant de le lancer et le refuserait (code 78) : tous les `installe()` de ce monde échouaient.
        # La doublure ne parle plus que du binaire INSTALLÉ (le seul que le diagnostic interroge) ; tout autre chemin : attribut absent.
        self.doublure("xattr", 'case "$*" in "-p com.apple.quarantine %s/"*) '
                               '[ "${FAKE_QUARANTAINE:-}" = absente ] && exit 1; '
                               'echo "${FAKE_QUARANTAINE:-0083;5f3b9c1d;Safari;E3B0C442-98FC-1C14-9AFB-F4C8996FB924}" ;; '
                               '"-p com.apple.quarantine "*) exit 1 ;; *) exit 2 ;; esac' % self.dossier)
        self.doublure("codesign", 'case "$1" in -dv) ;; *) exit 2 ;; esac\n'
                                  '[ "${FAKE_SANS_SIGNATURE:-}" = 1 ] && { echo "$2: code object is not signed at all" >&2; exit 1; }\n'
                                  'cat >&2 << FIN\n'
                                  'Executable=/Users/%s/Downloads/rastertom12w\n'
                                  'Identifier=rastertom12w\nFormat=Mach-O thin (arm64)\nSignature=adhoc\n'
                                  'Authority=Apple Development: %s (ABCDE12345)\n'
                                  'Authority=Apple Worldwide Developer Relations Certification Authority\nTeamIdentifier=ABCDE12345\nFIN'
                                  % (DOSSIER_PERSO, SIGNATAIRE))
        self.usb(registre(m12w(SERIE_USB)))

    def doublure(self, nom, corps):
        """Une commande factice : elle note ses arguments, puis fait `corps` (du sh)."""
        chemin = os.path.join(self.outils, nom)
        ecrire(chemin, '#!/bin/sh\necho "%s $*" >> "$FAKE_OUTILS_LOG"\n%s\n' % (nom, corps))
        os.chmod(chemin, 0o755)

    def usb(self, texte):
        """Ce que `ioreg -p IOUSB -l -w0` affiche. None : ioreg échoue."""
        if texte is None:
            self.doublure("ioreg", "exit 1")
            return
        fichier = os.path.join(self.tmp, "registre-usb.txt")
        ecrire(fichier, texte)
        self.doublure("ioreg", 'case "$*" in "-p IOUSB -l -w0") cat "%s" ;; *) exit 2 ;; esac' % fichier)

    def diagnostic(self, *args, **env):
        return subprocess.run(["/bin/bash", DIAGNOSTIC, *args], capture_output=True, text=True, errors="replace",
                              env=dict(self.env, **env), timeout=60)

    def rapport(self, *args, **env):
        r = self.diagnostic(*args, **env)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertNotIn("command not found", r.stderr)
        return r

    def installer_puis_vider_le_journal(self):
        self.installe()
        self.vider_journal()

    def appels_outils(self):
        with open(self.env["FAKE_OUTILS_LOG"]) as fh:
            return fh.read().splitlines()


# ============================================================================================================================
class TestMasque(Monde):
    """Chaque famille : contrôle positif (--complet contient le motif) ET la sortie par défaut ne l'a pas."""

    def setUp(self):
        super().setUp()
        self.installer_puis_vider_le_journal()
        self.complet = self.rapport("--complet").stdout
        self.defaut = self.rapport().stdout

    def test_numero_de_serie(self):
        self.assertIn("serial=" + SERIE_FILES, self.complet, "CONTRÔLE POSITIF : l'adresse de la file porte le numéro de série")
        self.assertGreaterEqual(self.complet.count(SERIE_FILES), 3, "adresses des deux files et registre USB")
        self.assertNotIn(SERIE_FILES, self.defaut)
        self.assertNotIn("serial=" + SERIE_FILES, self.defaut)
        self.assertIn("serial=" + MASQUE_SERIE, self.defaut, "le motif masqué est visible : on sait qu'il y avait un numéro")

    def test_numero_de_serie_lu_sur_l_usb_seulement(self):
        # Le numéro du registre USB n'est dans AUCUNE adresse : le masque le connaît parce qu'il l'a lu, pas parce qu'il l'a vu dans une URI.
        self.usb(registre(m12w(SERIE_AUTRE)))
        complet = self.rapport("--complet").stdout
        defaut = self.rapport().stdout
        self.assertIn(SERIE_AUTRE, complet, "CONTRÔLE POSITIF")
        self.assertNotIn(SERIE_AUTRE, defaut)
        self.assertNotIn(SERIE_FILES, defaut)

    def test_nom_d_utilisateur(self):
        if UTILISATEUR_REEL == "root":
            message = "SAUT %s : l'utilisateur du test est root, jamais masqué (nom de rôle) ; à rejouer sous un autre compte" % self.id()
            sys.stderr.write(message + "\n")
            self.skipTest(message)
        # Le propriétaire des fichiers est celui qui a lancé le test (M12W_TEST_SANS_ROOT) : il est rapporté.
        self.assertRegex(self.complet, r"%s:\S+ 755" % re.escape(UTILISATEUR_REEL), "CONTRÔLE POSITIF : propriétaire:groupe mode du dossier")
        self.assertIsNone(re.search(r"(?<![\w])%s(?![\w])" % re.escape(UTILISATEUR_REEL), self.defaut),
                          "le nom d'utilisateur reste dans la sortie par défaut")
        self.assertIn("<utilisateur>:", self.defaut)

    def test_proprietaire_d_un_autre_compte_est_masque(self):
        # Le propriétaire d'un fichier rapporté peut être un autre compte que celui qui lance (dossier posé par un autre utilisateur) :
        # sans root pour faire un vrai chown, un faux `stat` répond ce que `droits_de` lit. Trouvé par mutation : retirer la liste des
        # propriétaires du masque laissait tous les autres tests verts, parce que leur propriétaire est AUSSI celui qui lance.
        self.doublure("stat", 'case "$*" in "-c %%U:%%G %%a "*|"-f %%Su:%%Sg %%Lp "*) echo %s:staff 755 ;; *) exit 1 ;; esac' % AUTRE_UTILISATEUR)
        complet = self.rapport("--complet").stdout
        defaut = self.rapport().stdout
        self.assertIn(AUTRE_UTILISATEUR + ":staff 755", complet, "CONTRÔLE POSITIF : le rapport écrit le propriétaire lu")
        self.assertIn("il appartient à " + AUTRE_UTILISATEUR, complet, "CONTRÔLE POSITIF : le contrôle du dossier le nomme aussi")
        self.assertNotIn(AUTRE_UTILISATEUR, defaut)
        self.assertIn("<utilisateur>:staff 755", defaut, "le propriétaire disparaît du texte, pas la ligne")

    def test_chemins_personnels(self):
        self.assertIn(self.maison, self.complet, "CONTRÔLE POSITIF : le dossier d'installation est sous le dossier personnel")
        self.assertIn("/Users/" + DOSSIER_PERSO + "/Downloads/rastertom12w", self.complet, "CONTRÔLE POSITIF : chemin /Users/<nom> de codesign")
        self.assertNotIn(self.maison, self.defaut)
        self.assertNotIn("/Users/" + DOSSIER_PERSO, self.defaut)
        self.assertNotIn(DOSSIER_PERSO, self.defaut)
        self.assertTrue(valeur(self.defaut, "dossier").startswith("~/"), "le chemin devient « ~ », il ne disparaît pas : " + str(valeur(self.defaut, "dossier")))
        self.assertIn("Executable=~/Downloads/rastertom12w", self.defaut)

    def test_nom_du_signataire(self):
        self.assertIn("Authority=Apple Development: " + SIGNATAIRE + " (ABCDE12345)", self.complet, "CONTRÔLE POSITIF")
        self.assertNotIn(SIGNATAIRE, self.defaut)
        self.assertIn("Authority=Apple Development: <nom masqué>", self.defaut, "le type de signature reste lisible")
        self.assertIn("Authority=Apple Worldwide Developer Relations Certification Authority", self.defaut,
                      "une autorité sans nom de personne n'est pas touchée")

    def test_la_sortie_par_defaut_garde_les_faits_utiles(self):
        # Garde contre un masque qui « réussirait » en blanchissant le rapport.
        sha = sha256_de(os.path.join(self.dossier, "rastertom12w"))
        for fait in (sha, FILE, HP, "Identifier=rastertom12w", "Signature=adhoc", "com.apple.quarantine = 0083;", "la file neuve vise CETTE imprimante",
                     "TeamIdentifier=ABCDE12345"):
            with self.subTest(fait=fait):
                self.assertIn(fait, self.defaut)
        self.assertEqual(valeur(self.defaut, "accepte les travaux"), "true")
        self.assertEqual(valeur(self.defaut, "file neuve " + FILE), "existe")
        self.assertGreater(len(self.defaut.splitlines()), 40)

    def test_le_masque_est_annonce(self):
        self.assertTrue(valeur(self.defaut, "masque").startswith("actif"))
        self.assertEqual(valeur(self.complet, "masque"), "DÉSACTIVÉ (--complet)")

    def test_les_deux_sorties_ne_different_que_par_le_masque(self):
        # Même rapport, ligne à ligne : le masque remplace des mots, il n'en ajoute ni n'en retire une ligne (hors avertissement).
        # (1re ligne du --complet : l'avertissement ; la date change à la seconde)
        lignes_complet = [l for l in self.complet.splitlines()[1:] if not l.startswith("date (UTC)")]
        lignes_defaut = [l for l in self.defaut.splitlines() if not l.startswith("date (UTC)")]
        self.assertEqual(len(lignes_complet), len(lignes_defaut))
        differentes = [i for i, (a, b) in enumerate(zip(lignes_complet, lignes_defaut)) if a != b]
        self.assertGreater(len(differentes), 5)
        for i in differentes:
            self.assertTrue(re.search(r"serial=|série|~|<utilisateur>|<nom masqué>|masque|%s" % re.escape(SERIE_USB), lignes_defaut[i]),
                            "ligne changée sans raison de masque : %r -> %r" % (lignes_complet[i], lignes_defaut[i]))


# ============================================================================================================================
class TestFiltreDuMasque(Monde):
    """Le filtre est un second filet : il masque aussi ce que la machine rapporte et que la liste blanche n'avait pas prévu. On y
    glisse du texte par l'attribut de quarantaine, seule valeur libre que le rapport recopie. Il faut donc un binaire installé : sans lui,
    le rapport n'a pas de ligne « quarantaine » du tout."""

    def setUp(self):
        super().setUp()
        self.installer_puis_vider_le_journal()

    def passer(self, texte, **env):
        r = self.rapport(FAKE_QUARANTAINE=texte, **env)
        ligne = [l for l in r.stdout.splitlines() if l.startswith("quarantaine")]
        self.assertEqual(len(ligne), 1, r.stdout)
        return ligne[0]

    def test_chemins_d_un_autre_utilisateur_et_home(self):
        sortie = self.passer("a /Users/%s/x b /home/%s/y c /Users/Shared d" % (AUTRE_UTILISATEUR, AUTRE_UTILISATEUR))
        self.assertNotIn(AUTRE_UTILISATEUR, sortie)
        self.assertIn("a ~/x b ~/y c ~ d", sortie)

    def test_home_avec_barre_finale(self):
        sortie = self.passer("a " + self.maison + "/sous/dossier b", HOME=self.maison + "///")
        self.assertNotIn(self.maison, sortie)
        self.assertIn("a ~/sous/dossier b", sortie)

    def test_home_vide_ou_racine_ne_remplace_pas_toutes_les_barres(self):
        for home in ("", "/"):
            with self.subTest(home=home):
                sortie = self.passer("a /b/c d", HOME=home)
                self.assertIn("a /b/c d", sortie, "HOME=%r : le masque ne doit pas manger les « / »" % home)

    def test_nom_d_utilisateur_sudo_mot_entier(self):
        sortie = self.passer("a %s b" % AUTRE_UTILISATEUR, SUDO_USER=AUTRE_UTILISATEUR)
        self.assertIn("a <utilisateur> b", sortie)
        # Limite écrite : un mot qui CONTIENT le nom n'est pas touché (le nom doit être un mot entier).
        sortie = self.passer("a x%sx b" % AUTRE_UTILISATEUR, SUDO_USER=AUTRE_UTILISATEUR)
        self.assertIn("x%sx" % AUTRE_UTILISATEUR, sortie)

    def test_occurrences_voisines_toutes_masquees(self):
        sortie = self.passer("%s:%s:%s %s" % ((AUTRE_UTILISATEUR,) * 4), SUDO_USER=AUTRE_UTILISATEUR)
        self.assertNotIn(AUTRE_UTILISATEUR, sortie)
        self.assertIn("<utilisateur>:<utilisateur>:<utilisateur> <utilisateur>", sortie)

    def test_nom_avec_des_caracteres_speciaux_de_regex(self):
        # Un nom de compte peut porter « . » ou « + » ; il ne doit jamais être lu comme une expression régulière.
        nom = "a.b+c"
        sortie = self.passer("x %s y aXb+c z abbc w" % nom, SUDO_USER=nom)
        self.assertIn("x <utilisateur> y aXb+c z abbc w", sortie)

    def test_serie_dans_une_adresse_inconnue_du_rapport(self):
        sortie = self.passer("socket://x?serial=ZZ999&a=1 usb://y?a=1&serial=YY888")
        self.assertNotIn("ZZ999", sortie)
        self.assertNotIn("YY888", sortie)
        self.assertIn("serial=" + MASQUE_SERIE + "&a=1", sortie)

    def test_octets_invalides_ne_font_pas_echouer_le_masque(self):
        r = self.rapport(FAKE_QUARANTAINE=os.fsdecode(b"0083;\xff\xfe;Safari"))
        self.assertIn("com.apple.quarantine = 0083;", r.stdout)
        self.assertIn("-- fin du diagnostic --", r.stdout, "le masque est allé au bout")


# ============================================================================================================================
class TestLectureSeule(Monde):
    def setUp(self):
        super().setUp()
        self.installer_puis_vider_le_journal()

    def test_l_arbre_est_identique_apres_un_diagnostic(self):
        for args in ((), ("--complet",)):
            with self.subTest(args=args):
                avant = instantane(self.tmp)
                self.rapport(*args)
                self.assertEqual(instantane(self.tmp), avant)

    def test_le_dossier_perso_et_tmpdir_ne_gagnent_aucun_fichier(self):
        avant = sorted(os.listdir(self.maison)), sorted(os.listdir(self.tmp))
        self.rapport()
        self.assertEqual((sorted(os.listdir(self.maison)), sorted(os.listdir(self.tmp))), avant)

    def test_seules_des_lectures_sont_envoyees_au_cups(self):
        self.vider_journal()
        self.rapport()
        journal = self.journal()
        self.assertGreater(len(journal), 4, "le diagnostic a bien interrogé CUPS")
        self.assertEqual(sorted({l[0] for l in journal}), ["lpoptions", "lpstat"])
        for l in journal:
            if l[0] == "lpstat":
                self.assertIn(l[1], ("-p", "-o"), "lpstat n'est lu que pour une file et ses travaux : %s" % l)
            else:
                self.assertEqual(l[1], "-p", "lpoptions -p NOM seulement : %s" % l)
        self.assertEqual([l for l in journal if l[0] == "lpinfo"], [], "pas de sondage de périphériques (lpinfo -v)")

    def test_les_outils_du_systeme_ne_sont_appeles_qu_en_lecture(self):
        self.rapport()
        appels = self.appels_outils()
        self.assertEqual(sorted(set(a.split()[0] for a in appels)), ["codesign", "ioreg", "sw_vers", "xattr"])
        for a in appels:
            nom, _, args = a.partition(" ")
            with self.subTest(appel=a):
                if nom == "codesign":
                    self.assertRegex(args, r"^-dv \S+/rastertom12w$")
                elif nom == "xattr":
                    self.assertRegex(args, r"^-p com\.apple\.quarantine \S+/rastertom12w$")
                elif nom == "ioreg":
                    self.assertEqual(args, "-p IOUSB -l -w0")
                else:
                    self.assertEqual(args, "-productVersion")

    def test_le_script_ne_cite_aucune_commande_qui_ecrit_ou_imprime(self):
        # Mots qui n'apparaissent dans le script que comme COMMANDES (jamais dans ses textes français).
        code = code_sans_commentaire(DIAGNOSTIC)
        interdits = [r"\blp\b", r"\blpr\b", r"\blpadmin\b", r"\bcancel\b", r"\bcupsenable\b", r"\bcupsdisable\b", r"\bcupsaccept\b",
                     r"\bcupsreject\b", r"\blpinfo\b", r"\bmuter\b", r"\bsudo\b", r"\bmktemp\b", r"\btee\b", r"\bchmod\b", r"\bchown\b",
                     r"\btouch\b", r"\bgit (describe|-C|status|update-index)", r"\bposer\b", r"\bexiger_root\b",
                     r"\bcodesign\b[^|\n]*--(sign|remove|force)", r"\bxattr\b[^|\n]* -(w|d|c)\b"]
        for motif in interdits:
            with self.subTest(motif=motif):
                self.assertIsNone(re.search(motif, code), "le diagnostic ne doit pas contenir %s" % motif)

    def test_aucune_redirection_vers_un_fichier(self):
        self.assertEqual(redirections_suspectes(code_sans_commentaire(DIAGNOSTIC)), [])

    def test_le_controle_statique_a_des_dents(self):
        # Contrôle positif du test précédent : il voit une écriture quand il y en a une, et laisse passer les redirections permises.
        self.assertEqual(len(redirections_suspectes("echo x > /tmp/f")), 1)
        self.assertEqual(len(redirections_suspectes("echo x >> journal")), 1)
        self.assertEqual(redirections_suspectes('echo x >&2; foo 2> /dev/null; bar 2>&1 > /dev/null; echo "<a>"; sed \'/<b>/p\''), [])

    def test_fonctionne_sans_privilege(self):
        if os.geteuid() == 0:
            message = "SAUT %s : lancé en root, ce test ne prouve plus que le diagnostic marche sans sudo" % self.id()
            sys.stderr.write(message + "\n")
            self.skipTest(message)
        self.assertEqual(self.rapport().returncode, 0)


# ============================================================================================================================
class TestAvertissement(Monde):
    def test_complet_avertit_sur_les_deux_sorties(self):
        r = self.rapport("--complet")
        self.assertTrue(r.stdout.startswith("ATTENTION : --complet désactive le masque"), r.stdout[:120])
        self.assertIn("ne la colle PAS dans une issue publique", r.stdout)
        self.assertIn("--complet désactive le masque", r.stderr, "l'avertissement doit survivre à une redirection de la sortie standard")
        self.assertEqual(len(r.stderr.strip().splitlines()), 1)

    def test_le_defaut_n_avertit_pas(self):
        r = self.rapport()
        self.assertEqual(r.stderr, "")
        self.assertNotIn("ATTENTION", r.stdout)


# ============================================================================================================================
class TestFaits(Monde):
    def test_somme_version_et_marqueur(self):
        self.installe()
        marqueur = lire(os.path.join(self.dossier, ".pilote-hp-m12w"))
        version = re.search(r"^version=(.*)$", marqueur, re.M).group(1)
        sha = sha256_de(os.path.join(self.dossier, "rastertom12w"))
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "sha256"), sha)
        self.assertEqual(valeur(sortie, "somme notée à l'installation"), "identique à celle de l'installation")
        self.assertEqual(valeur(sortie, "version installée"), version)
        self.assertEqual(valeur(sortie, "marqueur"), "présent (format 2)")

    def depot_copie(self, version=None, avec_git=False):
        """Une copie du diagnostic et de sa bibliothèque dans un faux dépôt (le script cherche VERSION à côté de son dossier). Renvoie le
        chemin du script copié. Avec avec_git, un dossier `.git` existe ET un faux `git` journalise ses appels : le diagnostic ne doit pas
        l'appeler (`git describe --dirty` rafraîchit l'index du dépôt, donc ÉCRIT)."""
        depot = os.path.join(self.tmp, "faux-depot")
        os.makedirs(os.path.join(depot, "packaging"))
        for nom in ("diagnostic.sh", "lib-m12w.sh"):
            shutil.copy(os.path.join(RACINE, "packaging", nom), os.path.join(depot, "packaging", nom))
        if version is not None:
            ecrire(os.path.join(depot, "VERSION"), version)
        if avec_git:
            os.makedirs(os.path.join(depot, ".git"))
            self.doublure("git", 'echo "v0.0.0-sale"')
        return os.path.join(depot, "packaging", "diagnostic.sh")

    def lancer_copie(self, script):
        r = subprocess.run(["/bin/bash", script], capture_output=True, text=True, errors="replace", env=self.env, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        return r.stdout

    def test_version_du_depot_vient_du_seul_fichier_version(self):
        sortie = self.lancer_copie(self.depot_copie(version="9.8.7\nligne ignorée\n", avec_git=True))
        self.assertEqual(valeur(sortie, "version de ce dépôt"), "9.8.7", "CONTRÔLE POSITIF : la première ligne de VERSION")
        self.assertEqual([a for a in self.appels_outils() if a.startswith("git")], [])

    def test_sans_fichier_version_git_n_est_pas_lu(self):
        # `.git` existe et un faux git répondrait « v0.0.0-sale » : si le diagnostic l'interrogeait, cette valeur apparaîtrait.
        sortie = self.lancer_copie(self.depot_copie(avec_git=True))
        self.assertTrue(valeur(sortie, "version de ce dépôt").startswith("inconnue (pas de fichier VERSION"), sortie)
        self.assertNotIn("v0.0.0-sale", sortie)
        self.assertEqual([a for a in self.appels_outils() if a.startswith("git")], [], "git a été appelé : il écrirait dans l'index")

    def test_binaire_modifie_depuis_l_installation(self):
        self.installe()
        chemin = os.path.join(self.dossier, "rastertom12w")
        os.chmod(chemin, 0o755)
        with open(chemin, "ab") as fh:
            fh.write(b"\n# modifie\n")
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "sha256"), sha256_de(chemin))
        self.assertIn("DIFFÉRENTE de celle de l'installation", valeur(sortie, "somme notée à l'installation"))

    def test_marqueur_d_avant_la_version_2(self):
        self.installe()
        ecrire(os.path.join(self.dossier, ".pilote-hp-m12w"), "pilote-hp-m12w\nfile=%s\nhp=%s\ninstalle=2026-11-05T22:16:13Z\n" % (FILE, HP))
        sortie = self.rapport().stdout
        self.assertIn("version installée", sortie)
        self.assertIn("non notée (installation d'avant la version 2 du marqueur)", sortie)
        self.assertIn("non noté : marqueur d'une installation d'avant la version 2", sortie)
        self.assertIn("non noté dans le marqueur", sortie, "pas de somme notée : dit sans conclure à une différence")

    def test_quarantaine_absente_et_presente(self):
        self.installe()
        self.assertTrue(valeur(self.rapport(FAKE_QUARANTAINE="absente").stdout, "quarantaine").startswith("absente"))
        self.assertTrue(valeur(self.rapport().stdout, "quarantaine").startswith("com.apple.quarantine = 0083;"))

    def test_binaire_non_signe(self):
        self.installe()
        sortie = self.rapport(FAKE_SANS_SIGNATURE="1").stdout
        self.assertEqual(valeur(sortie, "signature (codesign -dv)"), "code 1")
        self.assertIn("code object is not signed at all", sortie)

    def test_travaux_en_attente_comptes_jamais_listes(self):
        self.installe()
        self.modifier_file(FILE, jobs=[41, 42], info="Bureau de %s" % AUTRE_UTILISATEUR)
        for args in ((), ("--complet",)):
            with self.subTest(args=args):
                sortie = self.rapport(*args).stdout
                self.assertEqual(valeur(sortie, "travaux en attente"), "2")
                self.assertNotIn("user 1024", sortie, "la liste des travaux porte le nom de leurs propriétaires")
                self.assertNotIn(FILE + "-41", sortie)
                self.assertNotIn("Bureau de", sortie, "printer-info est saisi par la personne : hors de la liste blanche, même en --complet")

    def test_file_a_nous_ou_non(self):
        self.installe()
        self.assertEqual(valeur(self.rapport().stdout, "à nous (PPD + filtre)"), "oui")
        chemin = os.path.join(self.ppd, FILE + ".ppd")
        ecrire(chemin, lire(chemin).replace("(natif arm64)", "(autre)"))
        self.assertTrue(valeur(self.rapport().stdout, "à nous (PPD + filtre)").startswith("NON"))

    def test_dossier_douteux_est_dit(self):
        self.installe()
        os.chmod(self.dossier, 0o777)
        sortie = self.rapport().stdout
        self.assertIn("DOUTEUX : son mode est 777", sortie)
        self.assertIn("install.sh et uninstall.sh le refuseraient", sortie)

    def test_options_invalides(self):
        for args in (("--inconnue",), ("--file",), ("--file", "a b"), ("--dossier", "/tmp/x"), ("--hp", "-x")):
            with self.subTest(args=args):
                r = self.diagnostic(*args)
                self.assertEqual(r.returncode, 64, r.stderr)
                self.assertEqual(r.stdout, "", "aucun rapport n'est écrit sur un refus")

    def test_aide(self):
        r = self.diagnostic("--help")
        self.assertEqual(r.returncode, 0)
        self.assertIn("diagnostic.sh [--complet]", r.stdout)
        self.assertIn("LECTURE SEULE", r.stdout)


# ============================================================================================================================
class TestMondeVide(Monde):
    def test_rien_d_installe(self):
        r = self.rapport()
        self.assertIn("(absent : rien d'installé ici)", valeur(r.stdout, "dossier"))
        self.assertTrue(valeur(r.stdout, "marqueur").startswith("absent"))
        self.assertTrue(valeur(r.stdout, "binaire").endswith("(absent)"))
        self.assertEqual(valeur(r.stdout, "file neuve " + FILE), "absente")
        self.assertEqual(valeur(r.stdout, "file HP " + HP), "existe")
        self.assertEqual(r.stderr, "")
        self.assertIn("-- fin du diagnostic --", r.stdout)


class TestSansAucuneFile(Monde):
    avec_file_hp = False

    def test_ni_file_neuve_ni_file_hp(self):
        r = self.rapport()
        self.assertEqual(valeur(r.stdout, "file neuve " + FILE), "absente")
        self.assertEqual(valeur(r.stdout, "file HP " + HP), "absente")
        self.assertEqual(valeur(r.stdout, "comparaison avec les files"), "rien à comparer (ni file neuve ni file HP)")


class TestPresenceUsb(Monde):
    def setUp(self):
        super().setUp()
        self.installe()

    def comparaison(self, sortie):
        return re.findall(r"comparaison avec les files\s*: (.*)", sortie)

    def test_meme_numero_que_les_files(self):
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "M12w branchée (ioreg)"), "oui (1)")
        self.assertEqual(self.comparaison(sortie), ["la file neuve vise CETTE imprimante ; la file HP vise CETTE imprimante"])

    def test_autre_numero(self):
        self.usb(registre(m12w(SERIE_AUTRE)))
        sortie = self.rapport("--complet").stdout
        self.assertEqual(len(self.comparaison(sortie)), 1)
        self.assertIn("la file neuve ne porte pas ce numéro", self.comparaison(sortie)[0])
        self.assertIn("la file HP ne porte pas ce numéro", self.comparaison(sortie)[0])

    def test_aucune_m12w_et_les_leurres_ne_comptent_pas(self):
        self.usb(registre())
        sortie = self.rapport("--complet").stdout
        self.assertTrue(valeur(sortie, "M12w branchée (ioreg)").startswith("non"))
        for leurre in (SERIE_LEURRE_HP, SERIE_LEURRE_AUTRE_MARQUE, "HUB0000AAAA"):
            self.assertNotIn(leurre, sortie, "un périphérique qui n'est pas la M12w de HP est compté")

    def test_deux_m12w(self):
        self.usb(registre(m12w(SERIE_USB), m12w(SERIE_AUTRE)))
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "M12w branchée (ioreg)"), "oui (2)")
        self.assertEqual(len(self.comparaison(sortie)), 2)

    def test_m12w_sans_numero_de_serie_n_est_pas_une_absence(self):
        self.usb(registre(m12w(None)))
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "M12w branchée (ioreg)"), "oui (1)")
        self.assertEqual(valeur(sortie, "numéro de série USB"), "aucun annoncé")
        self.assertEqual(self.comparaison(sortie), ["non comparable (l'imprimante n'annonce pas de numéro de série)"])

    def test_ioreg_en_echec(self):
        self.usb(None)
        sortie = self.rapport().stdout
        self.assertEqual(valeur(sortie, "M12w branchée (ioreg)"), "indéterminé (ioreg absent ou en échec)")

    def test_peripherique_sur_une_ligne_de_classe_inconnue_est_ignore(self):
        # Un nœud qui n'est pas un IOUSBHostDevice (une interface, par exemple) porte parfois les mêmes propriétés : il ne compte pas.
        texte = registre().replace("IOUSBHostDevice", "IOUSBHostInterface") + m12w(SERIE_USB).replace("IOUSBHostDevice", "IOUSBHostInterface") + "\n"
        self.assertEqual(valeur(self.rapport("--complet").stdout, "M12w branchée (ioreg)"), "oui (1)",
                         "contrôle positif : le registre d'origine donne une M12w")
        self.usb(texte)
        self.assertTrue(valeur(self.rapport("--complet").stdout, "M12w branchée (ioreg)").startswith("non"))


if __name__ == "__main__":
    unittest.main()
