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
import gzip
import hashlib
import os
import pwd
import re
import shutil
import stat
import struct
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
# Les nouvelles sources du diagnostic (system_profiler, lpinfo, lpstat -W, journal CUPS, nom de la machine) ont chacune leur motif
# personnel DISTINCT : un masque qui n'en connaîtrait qu'une ne passerait pas tous les contrôles.
SERIE_PROFILER = "PROFILER0042"      # lue seulement dans la sortie de system_profiler
SERIE_LPINFO = "LPINFO0042"          # lue seulement dans l'adresse (?serial=) que lpinfo rapporte
SERIE_1284 = "IEEE1284SN77"          # lue seulement dans le SN: de l'identifiant IEEE 1284
SERIE_LEURRE_USB = "CLAVIER99SER"    # un périphérique qui n'est PAS de HP : jamais rapporté
MACHINE = "Atelier-Fictif"           # hostname -s ; ComputerName : « Mac de Marie Fictive »
MACHINE_NOM_COMPLET = "Mac de Marie Fictive"
TITRE_SECRET = "Facture-TitreSecret"  # un titre de document : dans lpstat -l et dans le journal CUPS
VID_HP, PID_M12W = "03f0", "4a17"     # un identifiant d'essai (le vrai PID d'une M12w n'est pas celui-ci : il vient des tickets)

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


# --- La sortie de `system_profiler SPUSBDataType`, dans la forme de macOS : le nom du périphérique seul sur sa ligne, puis des « Clé: valeur ».
def profiler(*peripheriques):
    tete = ("USB:\n\n    USB 3.1 Bus:\n\n      Host Controller Driver: AppleT8132USBXHCI\n\n")
    return tete + "\n".join(peripheriques) + "\n"


def periph_profiler(nom, vid, pid, serie, fabricant, vendeur_texte):
    lignes = ["        %s:\n" % nom, "          Product ID: 0x%s" % pid, "          Vendor ID: 0x%s  (%s)" % (vid, vendeur_texte),
              "          Version: 1.00"]
    if serie is not None:
        lignes.append("          Serial Number: %s" % serie)
    lignes += ["          Speed: Up to 480 Mb/s", "          Manufacturer: %s" % fabricant, "          Location ID: 0x01100000 / 3", ""]
    return "\n".join(lignes)


def profiler_m12w(serie=SERIE_PROFILER):
    return profiler(periph_profiler("HP LaserJet Pro M12w", VID_HP, PID_M12W, serie, "HP", "HP Inc."),
                    periph_profiler("Magic Keyboard", "05ac", "029c", SERIE_LEURRE_USB, "Apple Inc.", "Apple Inc."))


# --- La sortie de `lpinfo -l -v --include-schemes usb` : un bloc « Device: uri = … » par périphérique. Le SN: de l'identifiant IEEE 1284 et
# le ?serial= de l'adresse sont VOLONTAIREMENT différents entre eux et de celui de system_profiler.
ID_1284 = "MFG:HP;MDL:LaserJet Pro M12w;CMD:ACL,FLT,ZJS;CLS:PRINTER;SN:%s;" % SERIE_1284


def lpinfo_complet(id_1284=ID_1284, serie_uri=SERIE_LPINFO):
    return ("Device: uri = usb://HP/LaserJet%%20Pro%%20M12w?serial=%s\n"
            "        class = direct\n        info = HP LaserJet Pro M12w\n        make-and-model = HP LaserJet Pro M12w\n"
            "        device-id = %s\n        location = \n"
            "Device: uri = usb://Canon/MG3600?serial=CANON-LEURRE-5\n"
            "        class = direct\n        info = Canon MG3600\n        make-and-model = Canon MG3600\n"
            "        device-id = MFG:Canon;MDL:MG3600;CMD:BJRaster3;SN:CANON-LEURRE-5;\n        location = \n" % (serie_uri, id_1284))


# --- `lpstat -W completed -o FILE -l` : l'en-tête du travail porte le propriétaire ; des lignes en retrait portent l'état, et (ici, pour
# l'essai) des titres de document : le rapport n'en doit garder aucun.
def lpstat_termine(file=FILE, numero=41, proprietaire=AUTRE_UTILISATEUR):
    return ("%s-%d  %s  12345  Fri 11 Dec 2026 10:00:00 AM CET\n"
            "\tStatus: Job completed successfully\n\tAlerts: job-completed-successfully\n\tReason: job-completed-successfully\n"
            "\tdocument-name: %s.pdf\n\tName: %s.pdf\n\tqueued for %s\n" % (file, numero, proprietaire, TITRE_SECRET, TITRE_SECRET, file))


def valeur(sortie, etiquette):
    """La valeur de la première ligne « étiquette : valeur » du rapport. L'alignement des colonnes dépend du shell (bash 3.2 compte les
    octets, pas les caractères, pour %-27s) : on ne le teste donc pas."""
    m = re.search(r"^\s*%s\s*: (.*)$" % re.escape(etiquette), sortie, re.M)
    return None if m is None else m.group(1)


def code_sans_commentaire_de(texte):
    return "\n".join(re.sub(r"(^|\s)#.*$", "", l) for l in texte.splitlines())


def code_sans_commentaire(chemin):
    return code_sans_commentaire_de(lire(chemin))


def code_hors_ecriture(chemin):
    """Le script sans sa région d'écriture (entre `# >>> ÉCRITURE >>>` et `# <<< ÉCRITURE <<<`), sans commentaires."""
    brut = lire(chemin)
    debut, fin = brut.index("# >>> ÉCRITURE >>>"), brut.index("# <<< ÉCRITURE <<<")
    return code_sans_commentaire_de(brut[:debut] + brut[fin:])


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
        # Les nouvelles lectures : une doublure chacune, avec un contenu par défaut qui est celui d'une M12w branchée sur un Mac M4.
        self.doublure("hostname", 'case "$*" in "") echo %s.local ;; -s) echo %s ;; *) exit 2 ;; esac' % (MACHINE, MACHINE))
        self.doublure("scutil", 'case "$*" in "--get ComputerName") echo "%s" ;; "--get LocalHostName") echo %s ;; *) exit 1 ;; esac'
                      % (MACHINE_NOM_COMPLET, MACHINE))
        self.doublure("sysctl", 'case "$*" in "-n machdep.cpu.brand_string") echo "Apple M4 Pro" ;; "-n hw.model") echo Mac16,7 ;; *) exit 2 ;; esac')
        self.doublure("pkgutil", "exit 1")  # aucun reçu de paquet
        self.profileur(profiler_m12w())
        self.lpinfo_usb(lpinfo_complet())
        self.lpstat_travaux(termines="", tous="")
        # Le journal CUPS du monde de test : absent par défaut (« illisible sans sudo »). Le vrai /var/log/cups/error_log n'est JAMAIS lu :
        # diagnostic() ajoute --journal à chaque lancement.
        self.journal_cups_chemin = os.path.join(self.tmp, "error_log")

    def profileur(self, texte):
        """Ce que `system_profiler SPUSBDataType` affiche. None : system_profiler échoue."""
        if texte is None:
            self.doublure("system_profiler", "exit 1")
            return
        fichier = os.path.join(self.tmp, "profiler-usb.txt")
        ecrire(fichier, texte)
        self.doublure("system_profiler", 'case "$*" in "SPUSBDataType") cat "%s" ;; *) exit 2 ;; esac' % fichier)

    def lpinfo_usb(self, texte, code=0):
        """Ce que `lpinfo -l -v --include-schemes usb` affiche. code != 0 : lpinfo refuse (CUPS-Get-Devices demande parfois un administrateur)."""
        fichier = os.path.join(self.tmp, "lpinfo-usb.txt")
        ecrire(fichier, texte)
        self.doublure("lpinfo", 'case "$*" in "-l -v --include-schemes usb") [ %d -eq 0 ] || { echo "lpinfo: Forbidden" >&2; exit %d; }; cat "%s" ;; '
                                '*) exit 2 ;; esac' % (code, code, fichier))

    def lpstat_travaux(self, termines, tous):
        """`lpstat -W completed -o FILE -l` et `lpstat -W all -o FILE` ; toute autre demande va au faux CUPS (fakecups ne connaît pas -W)."""
        f_termines, f_tous = os.path.join(self.tmp, "lpstat-termines.txt"), os.path.join(self.tmp, "lpstat-tous.txt")
        ecrire(f_termines, termines)
        ecrire(f_tous, tous)
        self.doublure("lpstat", 'case "$*" in "-W completed -o "*" -l") cat "%s" ;; "-W all -o "*) cat "%s" ;; '
                                '*) exec "%s/lpstat" "$@" ;; esac' % (f_termines, f_tous, self.bin))

    def journal_cups(self, texte):
        ecrire(self.journal_cups_chemin, texte)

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
        if "--journal" not in args:
            args = ("--journal", self.journal_cups_chemin) + args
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
        self.assertEqual([l for l in journal if l[0] == "lpinfo"], [], "lpinfo est une doublure du monde de test, pas le faux CUPS")
        # Le faux CUPS ne voit pas les lectures de travaux terminés : elles passent par la doublure de lpstat, qui les note.
        self.assertTrue(all("-W" not in l for l in journal), journal)

    def test_les_outils_du_systeme_ne_sont_appeles_qu_en_lecture(self):
        self.rapport()
        appels = self.appels_outils()
        self.assertEqual(sorted(set(a.split()[0] for a in appels)),
                         ["codesign", "hostname", "ioreg", "lpinfo", "lpstat", "pkgutil", "scutil", "sw_vers", "sysctl", "system_profiler", "xattr"])
        for a in appels:
            nom, _, args = a.partition(" ")
            with self.subTest(appel=a):
                if nom == "codesign":
                    self.assertRegex(args, r"^-dv \S+/rastertom12w$")
                elif nom == "xattr":
                    self.assertRegex(args, r"^-p com\.apple\.quarantine \S+/rastertom12w$")
                elif nom == "ioreg":
                    self.assertEqual(args, "-p IOUSB -l -w0")
                elif nom == "system_profiler":
                    self.assertEqual(args, "SPUSBDataType")
                elif nom == "lpinfo":
                    self.assertEqual(args, "-l -v --include-schemes usb")
                elif nom == "lpstat":  # les lectures de file (-p, -o) du rapport d'origine et celles des travaux
                    self.assertRegex(args, r"^(-W (completed|all) -o \S+( -l)?|-p \S+( -l)?|-o \S+|-W all -o \S+)$", "lpstat ne lit que des files et des travaux")
                elif nom == "sysctl":
                    self.assertRegex(args, r"^-n (machdep\.cpu\.brand_string|hw\.model)$")
                elif nom == "pkgutil":
                    self.assertEqual(args, "--pkg-info fr.ateliersam.m12w-cups")
                elif nom == "hostname":
                    self.assertIn(args, ("", "-s"))
                elif nom == "scutil":
                    self.assertRegex(args, r"^--get (ComputerName|LocalHostName|HostName)$")
                else:
                    self.assertIn(args, ("-productVersion", "-buildVersion"))
        self.assertIn("lpinfo -l -v --include-schemes usb", appels, "contrôle positif : lpinfo est bien interrogé")

    def test_le_script_ne_cite_aucune_commande_qui_ecrit_ou_imprime(self):
        # Mots qui n'apparaissent dans le script que comme COMMANDES (jamais dans ses textes français). Seule la partie en lecture seule est
        # lue : la région d'écriture (--capture, --fichier, --copier) est délimitée par des marqueurs et n'est atteinte que sur demande.
        code = code_hors_ecriture(DIAGNOSTIC)
        interdits = [r"\blp\b", r"\blpr\b", r"\blpadmin\b", r"\bcancel\b", r"\bcupsenable\b", r"\bcupsdisable\b", r"\bcupsaccept\b",
                     r"\bcupsreject\b", r"\bmuter\b", r"(^|[;&|`(]|\bdo|\bthen)\s*sudo\b", r"\bmktemp\b", r"\btee\b", r"\bchmod\b",
                     r"\bchown\b", r"\btouch\b", r"\bgzip\b", r"\bpbcopy\b", r"\bgit (describe|-C|status|update-index)", r"\bposer\b",
                     r"\bexiger_root\b", r"\bcodesign\b[^|\n]*--(sign|remove|force)", r"\bxattr\b[^|\n]* -(w|d|c)\b",
                     r"\blpinfo\b[^|\n]* -(m|x|a)\b", r"\bsystem_profiler\b[^|\n]* -(detailLevel full)\b"]
        for motif in interdits:
            with self.subTest(motif=motif):
                self.assertIsNone(re.search(motif, code), "le diagnostic ne doit pas contenir %s en dehors de sa région d'écriture" % motif)

    def test_la_region_d_ecriture_est_delimitee_et_seule_a_ecrire(self):
        brut = lire(DIAGNOSTIC)
        self.assertEqual(brut.count("# >>> ÉCRITURE >>>"), 1)
        self.assertEqual(brut.count("# <<< ÉCRITURE <<<"), 1)
        self.assertLess(brut.index("# >>> ÉCRITURE >>>"), brut.index("# <<< ÉCRITURE <<<"))
        # Elle est atteinte par trois appels seulement, tous gardés par une option explicite.
        suite = brut.split("# <<< ÉCRITURE <<<", 1)[1]
        for appel in ('if [ "$CAPTURE" = 1 ]; then capturer_le_filtre', '[ "$FICHIER" = 0 ] || ecrire_le_rapport', '[ "$COPIER" = 0 ] || copier_le_rapport'):
            self.assertIn(appel, suite)
        self.assertEqual(redirections_suspectes(code_sans_commentaire_de(suite)), [], "la suite du script ne redirige rien vers un fichier")

    def test_aucune_redirection_vers_un_fichier(self):
        self.assertEqual(redirections_suspectes(code_hors_ecriture(DIAGNOSTIC)), [])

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
        r = subprocess.run(["/bin/bash", script, "--journal", self.journal_cups_chemin], capture_output=True, text=True, errors="replace",
                           env=self.env, timeout=60)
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
        self.assertIn("diagnostic.sh [--copier] [--fichier [CHEMIN]] [--capture [DOSSIER]] [--complet]", r.stdout)
        self.assertIn("LECTURE SEULE", r.stdout)
        self.assertIn("--capture", r.stdout)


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
        self.assertEqual(valeur(sortie, "imprimante branchée (ioreg)"), "oui (1)")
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
        self.assertTrue(valeur(sortie, "imprimante branchée (ioreg)").startswith("non"))
        for leurre in (SERIE_LEURRE_HP, SERIE_LEURRE_AUTRE_MARQUE, "HUB0000AAAA"):
            self.assertNotIn(leurre, sortie, "un périphérique qui n'est pas la M12w de HP est compté")

    def test_deux_m12w(self):
        self.usb(registre(m12w(SERIE_USB), m12w(SERIE_AUTRE)))
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "imprimante branchée (ioreg)"), "oui (2)")
        self.assertEqual(len(self.comparaison(sortie)), 2)

    def test_m12w_sans_numero_de_serie_n_est_pas_une_absence(self):
        self.usb(registre(m12w(None)))
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "imprimante branchée (ioreg)"), "oui (1)")
        self.assertEqual(valeur(sortie, "numéro de série USB"), "aucun annoncé")
        self.assertEqual(self.comparaison(sortie), ["non comparable (l'imprimante n'annonce pas de numéro de série)"])

    def test_ioreg_en_echec(self):
        self.usb(None)
        sortie = self.rapport().stdout
        self.assertEqual(valeur(sortie, "imprimante branchée (ioreg)"), "indéterminé (ioreg absent ou en échec)")

    def test_un_autre_modele_de_la_famille_est_vu_et_dit_untested(self):
        for mdl, famille in (("M12a", "a"), ("M11a", "a"), ("M13c", "a"), ("M11w", "w"), ("M13cw", "w")):
            with self.subTest(modele=mdl):
                self.usb(registre(periph("HP LaserJet Pro " + mdl, "IOUSBHostDevice", "HP", "HP LaserJet Pro " + mdl, 1008, "AUTRE" + mdl)))
                sortie = self.rapport("--complet").stdout
                self.assertEqual(valeur(sortie, "imprimante branchée (ioreg)"), "oui (1)")
                self.assertEqual(valeur(sortie, "modèle vu sur l'USB"), mdl)
                self.assertEqual(valeur(sortie, "modèle").split(" (")[0], mdl)
                self.assertIn("untested model", valeur(sortie, "état du modèle"))
                self.assertEqual(valeur(sortie, "PPD attendu").split(" (")[0], "HP_LaserJet_Pro_M12%s_natif.ppd" % famille)
                # les noms de file dérivent du modèle : celles de la M12w (installées par ce monde) ne sont plus celles qu'on cherche
                self.assertEqual(valeur(sortie, "file neuve HP_LaserJet_Pro_%s_natif" % mdl), "absente")
                self.assertEqual(valeur(sortie, "file HP HP_LaserJet_Pro_%s" % mdl), "absente")

    def test_la_m12w_est_dite_testee_et_pas_untested(self):
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "modèle").split(" (")[0], "M12w")
        self.assertNotIn("untested", valeur(sortie, "état du modèle"))
        self.assertIn("vérifié sur papier", valeur(sortie, "état du modèle"))

    def test_deux_modeles_differents_le_rapport_ne_choisit_pas_et_le_dit(self):
        self.usb(registre(m12w(SERIE_USB), periph("HP LaserJet Pro M12a", "IOUSBHostDevice", "HP", "HP LaserJet Pro M12a", 1008, "A12")))
        sortie = self.rapport("--complet").stdout
        self.assertEqual(valeur(sortie, "imprimante branchée (ioreg)"), "oui (2)")
        self.assertIn("plusieurs modèles vus", valeur(sortie, "modèle"))

    def test_modele_impose_et_modele_inconnu(self):
        sortie = self.rapport("--modele", "m13cw").stdout
        self.assertEqual(valeur(sortie, "modèle").split(" (")[0], "M13cw")
        self.assertIn("imposé par --modele", valeur(sortie, "modèle"))
        r = self.diagnostic("--modele", "M1132")
        self.assertEqual(r.returncode, 64)
        self.assertIn("modèle inconnu", r.stderr)

    def test_un_mot_qui_contient_un_mdl_n_est_pas_un_modele(self):
        self.usb(registre(periph("HP LaserJet Pro M12wx", "IOUSBHostDevice", "HP", "HP LaserJet Pro M12wx", 1008, "X1")))
        self.assertTrue(valeur(self.rapport("--complet").stdout, "imprimante branchée (ioreg)").startswith("non"))

    def test_peripherique_sur_une_ligne_de_classe_inconnue_est_ignore(self):
        # Un nœud qui n'est pas un IOUSBHostDevice (une interface, par exemple) porte parfois les mêmes propriétés : il ne compte pas.
        texte = registre().replace("IOUSBHostDevice", "IOUSBHostInterface") + m12w(SERIE_USB).replace("IOUSBHostDevice", "IOUSBHostInterface") + "\n"
        self.assertEqual(valeur(self.rapport("--complet").stdout, "imprimante branchée (ioreg)"), "oui (1)",
                         "contrôle positif : le registre d'origine donne une M12w")
        self.usb(texte)
        self.assertTrue(valeur(self.rapport("--complet").stdout, "imprimante branchée (ioreg)").startswith("non"))


# ============================================================================================================================
def bloc_de(sortie, titre):
    """Le texte d'une section du rapport (de « -- titre… -- » à la section suivante)."""
    m = re.search(r"^-- %s.*?(?=^-- |\Z)" % re.escape(titre), sortie, re.M | re.S)
    return "" if m is None else m.group(0)


class TestNouvellesCollectes(Monde):
    """VID:PID, identifiant IEEE 1284, Rosetta, système, paquet, PPD de chaque file, dernier travail, journal CUPS."""

    def setUp(self):
        super().setUp()
        self.installe()
        ecrire(os.path.join(self.ppd, "Imprimante_Maison.ppd"), '*PPD-Adobe: "4.3"\n*Manufacturer: "Canon"\n*NickName: "Canon MG3600 series"\n')
        self.vider_journal()

    def test_vid_pid_et_identifiant_ieee_1284(self):
        sortie = self.rapport().stdout
        bloc = bloc_de(sortie, "imprimante : USB")
        self.assertEqual(valeur(bloc, "périphérique USB HP"), "HP LaserJet Pro M12w")
        self.assertEqual(valeur(bloc, "VID:PID"), "%s:%s" % (VID_HP, PID_M12W))
        self.assertEqual(valeur(bloc, "IEEE 1284 MFG"), "HP")
        self.assertEqual(valeur(bloc, "IEEE 1284 MDL"), "LaserJet Pro M12w")
        self.assertEqual(valeur(bloc, "IEEE 1284 CMD"), "ACL,FLT,ZJS")
        self.assertEqual(valeur(bloc, "IEEE 1284 (brut)"), "MFG:HP;MDL:LaserJet Pro M12w;CMD:ACL,FLT,ZJS;CLS:PRINTER;SN:%s;" % MASQUE_SERIE)
        # Seul HP est rapporté : le clavier (system_profiler) et l'imprimante Canon (lpinfo) sont des leurres.
        for leurre in ("Magic Keyboard", "Canon", "MG3600", "05ac", SERIE_LEURRE_USB, "CANON-LEURRE"):
            self.assertNotIn(leurre, sortie)

    def test_champs_ieee_1284_sous_leurs_autres_ecritures(self):
        self.lpinfo_usb(lpinfo_complet(id_1284="MANUFACTURER:Hewlett-Packard;MODEL:HP LaserJet Pro M12w;COMMAND SET:ZJS,PJL;SERN:AB1;"))
        bloc = bloc_de(self.rapport().stdout, "imprimante : USB")
        self.assertEqual(valeur(bloc, "IEEE 1284 MFG"), "Hewlett-Packard")
        self.assertEqual(valeur(bloc, "IEEE 1284 MDL"), "HP LaserJet Pro M12w")
        self.assertEqual(valeur(bloc, "IEEE 1284 CMD"), "ZJS,PJL")
        self.assertIn("SERN:" + MASQUE_SERIE, bloc, "un numéro de série même court est masqué dans l'identifiant IEEE 1284")
        self.assertNotIn("AB1", bloc)

    def test_les_trois_numeros_de_serie_nouveaux_sont_masques_chacun_avec_son_controle_positif(self):
        complet = self.rapport("--complet").stdout
        defaut = self.rapport().stdout
        # lpinfo : l'adresse du périphérique, et le SN: de l'identifiant (deux valeurs distinctes).
        self.assertIn("serial=" + SERIE_LPINFO, complet, "CONTRÔLE POSITIF : l'adresse que lpinfo rapporte")
        self.assertIn("SN:" + SERIE_1284, complet, "CONTRÔLE POSITIF : l'identifiant IEEE 1284 brut")
        for serie in (SERIE_LPINFO, SERIE_1284):
            self.assertNotIn(serie, defaut)
        # system_profiler : son numéro de série n'est écrit nulle part par le rapport ; on prouve que le masque le CONNAÎT en le faisant
        # passer par une valeur libre que le rapport recopie (l'attribut de quarantaine), comme TestFiltreDuMasque.
        piege = "0083;%s;Safari" % SERIE_PROFILER
        self.assertIn(SERIE_PROFILER, self.rapport("--complet", FAKE_QUARANTAINE=piege).stdout, "CONTRÔLE POSITIF")
        self.assertNotIn(SERIE_PROFILER, self.rapport(FAKE_QUARANTAINE=piege).stdout)
        self.assertNotIn(SERIE_PROFILER, complet, "le rapport n'écrit jamais le numéro de system_profiler de lui-même")

    def test_nom_de_la_machine_masque(self):
        self.journal_cups("I [11/Dec/2026:10:00:00 +0100] [Job 41] Connexion de %s.local (%s), hôte %s\n" % (MACHINE, MACHINE_NOM_COMPLET, MACHINE.lower()))
        self.lpstat_travaux(termines="", tous="%s-41  x 1 date\n" % FILE)
        complet = self.rapport("--complet", "--journal", self.journal_cups_chemin).stdout
        defaut = self.rapport("--journal", self.journal_cups_chemin).stdout
        for forme in (MACHINE + ".local", MACHINE_NOM_COMPLET, MACHINE.lower()):
            self.assertIn(forme, complet, "CONTRÔLE POSITIF : %r est dans le journal lu" % forme)
        self.assertNotIn(MACHINE, defaut)
        self.assertNotIn(MACHINE.lower(), defaut)
        self.assertNotIn(MACHINE_NOM_COMPLET, defaut)
        self.assertIn("<machine>", defaut)

    def test_systeme_puce_rosetta_et_paquet(self):
        sortie = self.rapport().stdout
        self.assertTrue(valeur(sortie, "système").startswith("macOS 15.1"), sortie)
        self.assertEqual(valeur(sortie, "puce"), "Apple M4 Pro")
        self.assertEqual(valeur(sortie, "modèle de Mac"), "Mac16,7")
        self.assertTrue(valeur(sortie, "Rosetta").startswith("absent"))
        self.assertTrue(valeur(sortie, "paquet .pkg").startswith("aucun reçu"))
        runtime = os.path.join(self.tmp, "libRosettaRuntime")
        ecrire(runtime, "x")
        self.assertTrue(valeur(self.rapport(M12W_TEST_ROSETTA=runtime).stdout, "Rosetta").startswith("présent"), "CONTRÔLE POSITIF")
        self.doublure("pkgutil", 'case "$*" in "--pkg-info fr.ateliersam.m12w-cups") printf "package-id: fr.ateliersam.m12w-cups\\nversion: 0.1.0\\n'
                                 'install-time: 1766000000\\n" ;; *) exit 1 ;; esac')
        self.assertEqual(valeur(self.rapport().stdout, "paquet .pkg"), "installé : version 0.1.0, le 1766000000 (epoch)")

    def test_file_et_ppd_de_chacune(self):
        sortie = self.rapport().stdout
        bloc = bloc_de(sortie, "files CUPS et PPD")
        # Un morceau par file : « file (PPD) NOM » jusqu'au suivant.
        morceaux = {}
        for m in re.finditer(r"^file \(PPD\) (\S+).*?(?=^file \(PPD\) |^autres files|\Z)", bloc, re.M | re.S):
            morceaux[m.group(1)] = m.group(0)
        self.assertEqual(sorted(morceaux), sorted([FILE, HP]), bloc)
        natif, hp = morceaux[FILE], morceaux[HP]
        self.assertIn("à nous (natif arm64)", natif)
        version = re.search(r'^\*FileVersion: "(.*)"', lire(os.path.join(RACINE, "packaging", "m12w-natif.ppd")), re.M).group(1)
        self.assertEqual(valeur(natif, "version du PPD (FileVersion)"), version)
        self.assertIn("(présent, exécutable)", natif)
        self.assertRegex(valeur(natif, "sha256 du PPD"), r"^[0-9a-f]{64}$")
        self.assertIn("natif arm64", valeur(natif, "NickName"))
        self.assertIn("HP (pas à nous)", hp)
        self.assertEqual(valeur(hp, "version du PPD (FileVersion)"), "non annoncée")
        self.assertEqual(valeur(bloc, "autres files (non détaillées)"), "1", "CONTRÔLE POSITIF : la file Canon est vue, comptée, jamais nommée")
        self.assertNotIn("Imprimante_Maison", sortie)
        self.assertNotIn("Canon", sortie)

    def test_ppd_illisible(self):
        r = self.rapport("--complet", M12W_PPD_DIR=os.path.join(self.tmp, "n-existe-pas"))
        self.assertIn("illisible sans sudo", bloc_de(r.stdout, "files CUPS et PPD"))

    def test_dernier_travail_sans_titre_ni_proprietaire(self):
        self.lpstat_travaux(termines=lpstat_termine(numero=41) + lpstat_termine(numero=43) + lpstat_termine(numero=42), tous="")
        brut = subprocess.run(["lpstat", "-W", "completed", "-o", FILE, "-l"], capture_output=True, text=True, env=self.env).stdout
        self.assertIn(TITRE_SECRET, brut, "CONTRÔLE POSITIF : lpstat rapporte bien le titre")
        self.assertIn(AUTRE_UTILISATEUR, brut, "CONTRÔLE POSITIF : lpstat rapporte bien le propriétaire")
        self.vider_journal()
        for args in ((), ("--complet",)):
            with self.subTest(args=args):
                sortie = self.rapport(*args).stdout
                bloc = bloc_de(sortie, "dernier travail terminé")
                self.assertTrue(valeur(bloc, "file " + FILE).startswith(FILE + "-43  12345 octets"), bloc)
                self.assertIn("Status: Job completed successfully", bloc)
                self.assertIn("Alerts: job-completed-successfully", bloc)
                self.assertNotIn(TITRE_SECRET, sortie)
                self.assertNotIn("document-name", sortie)
                self.assertNotIn(AUTRE_UTILISATEUR, sortie, "pas de propriétaire de travail, même en --complet")
        self.assertIn("lpstat -W completed -o %s -l" % FILE, self.appels_outils())

    def test_aucun_travail_termine_et_lpstat_en_echec(self):
        self.assertIn("aucun travail terminé", valeur(self.rapport().stdout, "file " + FILE))
        self.doublure("lpstat", 'case "$*" in "-W "*) exit 1 ;; *) exec "%s/lpstat" "$@" ;; esac' % self.bin)
        self.assertIn("illisible", valeur(self.rapport().stdout, "file " + FILE))

    def test_journal_cups_lisible_titres_retires(self):
        utilisateur = UTILISATEUR_REEL
        self.lpstat_travaux(termines="", tous="%s-41  %s 12345 Fri 11 Dec 2026\n" % (FILE, utilisateur))
        self.journal_cups(
            'I [11/Dec/2026:10:00:00 +0100] [Job 41] Queued on "%s" by "%s".\n' % (FILE, utilisateur)
            + 'D [11/Dec/2026:10:00:01 +0100] [Job 41] argv[3]="%s"\n' % TITRE_SECRET
            + 'D [11/Dec/2026:10:00:01 +0100] [Job 41] title=%s\n' % TITRE_SECRET
            + 'E [11/Dec/2026:10:00:02 +0100] [Job 41] rastertom12w: page 1 écrite, 4758x6817\n'
            + "I [11/Dec/2026:10:00:03 +0100] Une ligne sans rapport avec notre filtre\n"
            + "E [11/Dec/2026:10:00:04 +0100] [Job 7] ailleurs\n")
        for args in (("--complet",), ()):
            with self.subTest(args=args):
                sortie = self.rapport(*args, "--journal", self.journal_cups_chemin).stdout
                bloc = bloc_de(sortie, "journal CUPS")
                self.assertIn("rastertom12w: page 1 écrite, 4758x6817", bloc, "CONTRÔLE POSITIF : une ligne de notre filtre est rapportée")
                self.assertIn("2 retirée(s)", bloc, "les deux lignes à titre sont comptées, pas affichées")
                self.assertNotIn(TITRE_SECRET, sortie, "un titre n'a pas de forme à reconnaître : la ligne est retirée, même en --complet")
                self.assertNotIn("sans rapport", bloc)
                self.assertNotIn("[Job 7]", bloc)
        if UTILISATEUR_REEL != "root":
            self.assertIn('by "%s"' % utilisateur, self.rapport("--complet", "--journal", self.journal_cups_chemin).stdout, "CONTRÔLE POSITIF")
            self.assertIn('by "<utilisateur>"', self.rapport("--journal", self.journal_cups_chemin).stdout)

    def test_journal_cups_illisible_dit_comment_l_obtenir(self):
        bloc = bloc_de(self.rapport().stdout, "journal CUPS")
        self.assertIn("illisible sans sudo", bloc)
        self.assertIn("sudo grep -a -i -E 'm12w|rastertom12w' %s | tail -n 60" % self.journal_cups_chemin.replace(self.maison, "~"), bloc)

    def test_journal_cups_lisible_sans_ligne_de_chez_nous(self):
        self.journal_cups("I [11/Dec/2026:10:00:03 +0100] Une ligne sans rapport\n")
        self.assertIn("aucune ligne qui nomme notre filtre", valeur(self.rapport("--journal", self.journal_cups_chemin).stdout, "journal"))

    def test_lpinfo_refuse_dit_de_relancer_avec_sudo_sans_rien_perdre(self):
        self.lpinfo_usb("", code=1)
        sortie = self.rapport().stdout
        bloc = bloc_de(sortie, "imprimante : USB")
        self.assertIn("refusé ou en échec sans sudo", bloc)
        self.assertIn("précédée de sudo (le script reste en lecture seule)", bloc)
        self.assertEqual(valeur(bloc, "VID:PID"), "%s:%s" % (VID_HP, PID_M12W), "le VID:PID de system_profiler ne dépend pas de lpinfo")

    def test_system_profiler_en_echec_ou_sans_hp(self):
        self.profileur(None)
        self.assertIn("indéterminé", valeur(self.rapport().stdout, "system_profiler (USB, HP)"))
        self.profileur(profiler(periph_profiler("Magic Keyboard", "05ac", "029c", SERIE_LEURRE_USB, "Apple Inc.", "Apple Inc.")))
        self.assertIn("aucun périphérique HP", valeur(self.rapport().stdout, "system_profiler (USB, HP)"))

    def test_lpinfo_sans_imprimante_hp(self):
        self.lpinfo_usb("Device: uri = usb://Canon/MG3600?serial=X\n        info = Canon MG3600\n")
        self.assertIn("aucune imprimante HP", valeur(self.rapport().stdout, "lpinfo -l -v (USB)"))


# ============================================================================================================================
class TestBlocMarkdown(Monde):
    def test_le_bloc_est_pret_a_coller(self):
        self.installe()
        sortie = self.rapport().stdout
        lignes = sortie.splitlines()
        self.assertEqual(lignes[0], "<details><summary>Diagnostic output (hp-laserjet-pro-m11-m13-mac)</summary>")
        self.assertEqual(lignes[1], "")
        self.assertEqual(lignes[2], "```text")
        self.assertEqual(lignes[-1], "</details>")
        self.assertEqual(lignes[-3], "```")
        self.assertEqual([l for l in lignes if l.startswith("```")], ["```text", "```"], "exactement un bloc de code")
        self.assertEqual(lignes[-4], "-- fin du diagnostic --")

    def test_une_cloture_dans_une_valeur_ne_ferme_pas_le_bloc(self):
        self.installe()
        sortie = self.rapport(FAKE_QUARANTAINE="0083;```evasion;Safari").stdout
        self.assertEqual([l for l in sortie.splitlines() if l.startswith("```")], ["```text", "```"])
        self.assertIn("'''evasion", sortie)

    def test_complet_avertit_avant_le_bloc(self):
        sortie = self.rapport("--complet").stdout
        self.assertTrue(sortie.startswith("ATTENTION"))
        self.assertIn("<details><summary>Diagnostic output (hp-laserjet-pro-m11-m13-mac)</summary>", sortie)


class TestSorties(Monde):
    """--copier (pbcopy) et --fichier : les écritures ne se font que sur demande, et ne disent rien de plus que le bloc affiché."""

    def setUp(self):
        super().setUp()
        self.installe()
        self.presse_papiers = os.path.join(self.tmp, "presse-papiers.txt")

    def pbcopy(self):
        self.doublure("pbcopy", 'cat > "%s"' % self.presse_papiers)

    def test_sans_option_ni_pbcopy_ni_fichier(self):
        self.pbcopy()
        avant = instantane(self.tmp)
        self.rapport()
        self.assertEqual(instantane(self.tmp), avant)
        self.assertFalse(os.path.exists(self.presse_papiers))
        self.assertEqual([a for a in self.appels_outils() if a.startswith("pbcopy")], [])

    def test_copier_met_le_meme_bloc_dans_le_presse_papiers(self):
        self.pbcopy()
        r = self.rapport("--copier")
        self.assertEqual(lire(self.presse_papiers), r.stdout)
        self.assertIn("copié dans le presse-papiers", r.stderr)

    def test_copier_sans_pbcopy_avertit_sans_echouer(self):
        r = self.rapport("--copier")
        self.assertIn("pbcopy absent", r.stderr)
        self.assertIn("-- fin du diagnostic --", r.stdout)

    def test_fichier_par_defaut_et_contenu(self):
        r = self.rapport("--fichier")
        crees = [n for n in os.listdir(self.maison) if re.fullmatch(r"m12w-diagnostic-\d{8}-\d{6}\.md", n)]
        self.assertEqual(len(crees), 1, os.listdir(self.maison))
        chemin = os.path.join(self.maison, crees[0])
        self.assertEqual(lire(chemin), r.stdout)
        self.assertEqual(stat.S_IMODE(os.stat(chemin).st_mode), 0o600, "lisible par son seul propriétaire")
        self.assertIn("Rapport écrit dans", r.stderr)

    def test_fichier_donne_ne_s_ecrase_pas(self):
        chemin = os.path.join(self.maison, "mon-diag.md")
        self.assertEqual(self.diagnostic("--fichier", chemin).returncode, 0)
        premier = lire(chemin)
        ecrire(chemin, "a moi")
        r = self.diagnostic("--fichier", chemin)
        self.assertEqual(r.returncode, 73, r.stderr)
        self.assertEqual(lire(chemin), "a moi")
        self.assertGreater(len(premier), 500)
        r = self.diagnostic("--fichier", os.path.join(self.tmp, "absent", "x.md"))
        self.assertEqual(r.returncode, 74, r.stderr)

    def test_fichier_ne_suit_pas_un_lien_symbolique(self):
        cible = os.path.join(self.maison, "cible-du-lien")
        ecrire(cible, "intact")
        lien = os.path.join(self.maison, "lien.md")
        os.symlink(cible, lien)
        self.assertEqual(self.diagnostic("--fichier", lien).returncode, 73)
        self.assertEqual(lire(cible), "intact")

    def test_le_fichier_est_masque_comme_la_sortie(self):
        chemin = os.path.join(self.maison, "d.md")
        self.rapport("--fichier", chemin)
        texte = lire(chemin)
        self.assertNotIn(self.maison, texte)
        self.assertNotIn(SERIE_FILES, texte)


# ============================================================================================================================
def decoder_mire(donnees):
    """Un décodeur de raster CUPS « RaS2 » (RLE v2), écrit à part du générateur du script : il lit l'en-tête, rend (largeur, hauteur, lignes
    distinctes avec leur nombre de répétitions) et vérifie que le flux est consommé EXACTEMENT."""
    assert donnees[:4] == b"2SaR", donnees[:4]
    en_tete = donnees[4:4 + 1796]
    assert len(en_tete) == 1796
    largeur, hauteur = struct.unpack_from("<II", en_tete, 372)
    bits_couleur, bits_pixel, octets_ligne = struct.unpack_from("<III", en_tete, 384)
    espace, compression = struct.unpack_from("<I", en_tete, 400)[0], struct.unpack_from("<I", en_tete, 404)[0]
    res_x, res_y = struct.unpack_from("<II", en_tete, 276)
    pos, vues, lignes = 4 + 1796, 0, []
    while vues < hauteur:
        repetitions = donnees[pos] + 1
        pos += 1
        ligne = bytearray()
        while len(ligne) < largeur:
            n = donnees[pos]
            pos += 1
            if n < 128:
                ligne += bytes([donnees[pos]]) * (n + 1)
                pos += 1
            else:
                k = 257 - n
                ligne += donnees[pos:pos + k]
                pos += k
        assert len(ligne) == largeur, "une ligne dépasse la largeur"
        lignes.append((bytes(ligne), repetitions))
        vues += repetitions
    assert vues == hauteur, "%d lignes au lieu de %d" % (vues, hauteur)
    assert pos == len(donnees), "%d octets de trop" % (len(donnees) - pos)
    return dict(largeur=largeur, hauteur=hauteur, bits=(bits_couleur, bits_pixel), octets_ligne=octets_ligne, espace=espace,
                compression=compression, resolution=(res_x, res_y), lignes=lignes)


# Sans argument, un filtre affiche son usage et sort en 1 : c'est l'auto-test d'install.sh, qui refuse tout autre binaire.
USAGE = "[ $# -eq 0 ] && { echo 'usage: rastertom12w job utilisateur titre copies options [fichier]' >&2; exit 1; }\n"
FILTRE_ESPION = r"""#!/bin/sh
# Un faux filtre qui note comment on l'appelle et ce qu'il reçoit, puis écrit un flux qui ressemble à du ZjStream.
[ $# -eq 0 ] && { echo 'usage: rastertom12w job utilisateur titre copies options [fichier]' >&2; exit 1; }
echo "args:$*" > "@VUE@/args.txt"
env > "@VUE@/env.txt"
cp "$6" "@VUE@/mire.ras"
printf '\033%%-12345X@PJL JOB\r\n@PJL ENTER LANGUAGE=ZJS\r\nJZJZ'
echo "ligne de stderr du filtre" >&2
exit @CODE@
"""


class TestCapture(Monde):
    """--capture : le filtre installé tourne DIRECTEMENT sur le raster d'une mire que le script fabrique, sans CUPS ni imprimante ; le flux
    va dans un .zjs.gz. Le monde est celui des autres tests (un faux dossier personnel, un faux CUPS dont on lit le journal)."""

    def setUp(self):
        super().setUp()
        if os.geteuid() == 0:
            message = "SAUT %s : lancé en root, --capture refuse de tourner en root (c'est ce qu'il faut) ; à rejouer sous un autre compte" % self.id()
            sys.stderr.write(message + "\n")
            self.skipTest(message)
        self.vue = os.path.join(self.tmp, "vue")
        os.makedirs(self.vue)
        self.sortie = os.path.join(self.maison, "pour-le-ticket")
        os.makedirs(self.sortie)

    def installe_espion(self, code=0, corps=None):
        self.ecrire_binaire((corps or FILTRE_ESPION).replace("@VUE@", self.vue).replace("@CODE@", str(code)))
        self.installe()

    def captures(self):
        return sorted(n for n in os.listdir(self.sortie) if n.endswith(".zjs.gz"))

    def capture(self, *args, **env):
        env.setdefault("FAKE_QUARANTAINE", "absente")
        return self.diagnostic("--capture", self.sortie, *args, **env)

    def test_le_filtre_est_lance_directement_sur_la_mire(self):
        self.installe_espion()
        self.vider_journal()
        r = self.capture()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(lire(os.path.join(self.vue, "args.txt")).strip(), "args:1 diagnostic m12w-diagnostic-mire 1  %s" % self.mire_vue_chemin())
        env = lire(os.path.join(self.vue, "env.txt"))
        self.assertRegex(env, r"(?m)^PPD=%s$" % re.escape(os.path.join(self.ppd, FILE + ".ppd")))
        for absent in ("DEVICE_URI", "CUPS_", "SERVER_", "USER=", "LOGNAME=", "SUDO_USER"):
            self.assertNotIn(absent, env, "le filtre tourne avec un environnement VIDE : rien de personnel ne lui est transmis")
        self.assertNotIn(UTILISATEUR_REEL, env)
        self.assertRegex(env, r"(?m)^HOME=%s/m12w-capture\.\w+$" % re.escape(self.tmp), "son dossier personnel est le dossier temporaire")
        # Le rapport lit CUPS (lpstat, lpoptions) comme toujours ; la capture, elle, n'envoie rien : ni lp, ni lpadmin, ni cancel.
        self.assertEqual(sorted({l[0] for l in self.journal()}), ["lpoptions", "lpstat"])

    def mire_vue_chemin(self):
        # Le chemin du raster transmis au filtre est celui de son dossier temporaire ; on le retrouve dans args.txt (le test vérifie le reste).
        return re.search(r"1  (\S+)$", lire(os.path.join(self.vue, "args.txt")).strip()).group(1)

    def test_le_flux_est_garde_et_decrit(self):
        self.installe_espion()
        r = self.capture()
        fichiers = self.captures()
        self.assertEqual(len(fichiers), 1, os.listdir(self.sortie))
        chemin = os.path.join(self.sortie, fichiers[0])
        self.assertRegex(fichiers[0], r"^m12w-capture-\d{8}-\d{6}-\d+\.zjs\.gz$")
        self.assertEqual(stat.S_IMODE(os.stat(chemin).st_mode), 0o600)
        with gzip.open(chemin, "rb") as fh:
            flux = fh.read()
        self.assertIn(b"ENTER LANGUAGE=ZJS", flux)
        self.assertNotIn(UTILISATEUR_REEL.encode(), flux)
        bloc = bloc_de(r.stdout, "capture")
        self.assertTrue(valeur(bloc, "capture").startswith("réussie"), bloc)
        self.assertEqual(valeur(bloc, "flux produit (octets)"), str(len(flux)))
        self.assertEqual(valeur(bloc, "sha256 du flux"), hashlib.sha256(flux).hexdigest())
        self.assertEqual(valeur(bloc, "code de sortie du filtre"), "0")
        self.assertEqual(valeur(bloc, "préambule PJL ZJS"), "oui")
        self.assertIn("ligne de stderr du filtre", bloc)
        self.assertEqual(valeur(bloc, "fichier à joindre au ticket").replace("~", self.maison), chemin, "le chemin est celui du fichier, masqué en ~")

    def test_la_mire_est_une_page_a4_valide_fabriquee_par_le_script(self):
        self.installe_espion()
        self.assertEqual(self.capture().returncode, 0)
        with open(os.path.join(self.vue, "mire.ras"), "rb") as fh:
            donnees = fh.read()
        self.assertLess(len(donnees), 200_000, "la mire est compacte (RLE) : quelques Ko, pas 32 Mo")
        m = decoder_mire(donnees)
        self.assertEqual((m["largeur"], m["hauteur"]), (4758, 6817), "A4 à 600 dpi, mode 600x400 : ce que cgpdftoraster rend pour notre PPD")
        self.assertEqual((m["bits"], m["octets_ligne"], m["espace"], m["compression"], m["resolution"]), ((8, 8), 4758, 0, 401, (600, 600)))
        lignes = m["lignes"]
        self.assertEqual(set(lignes[0][0]), {255}, "marge haute blanche")
        self.assertEqual(set(lignes[-1][0]), {255}, "marge basse blanche")
        tous = set()
        for l, _ in lignes:
            tous |= set(l)
        self.assertTrue({0, 255} <= tous and len(tous) >= 16, "du noir, du blanc et des paliers de gris : %d valeurs" % len(tous))
        cadre = [l for l, _ in lignes if l[119] == 255 and l[120] == 0 and l[4757 - 120] == 0]
        self.assertTrue(cadre, "le cadre noir de la mire est là, à 120 pixels du bord")

    def test_le_dossier_temporaire_est_retire(self):
        self.installe_espion()
        self.capture()
        self.assertEqual([n for n in os.listdir(self.tmp) if n.startswith("m12w-capture.")], [])
        self.installe_espion(code=3)
        self.capture()
        self.assertEqual([n for n in os.listdir(self.tmp) if n.startswith("m12w-capture.")], [], "même après un échec du filtre")

    def test_quarantaine_le_filtre_n_est_pas_lance(self):
        self.installe_espion()
        r = self.diagnostic("--capture", self.sortie)  # la doublure de xattr répond « quarantaine présente » par défaut
        self.assertEqual(r.returncode, 0)
        self.assertIn("porte la quarantaine de macOS", valeur(r.stdout, "capture"))
        self.assertFalse(os.path.exists(os.path.join(self.vue, "args.txt")), "le filtre n'a PAS été lancé")
        self.assertEqual(self.captures(), [])

    def test_filtre_absent(self):
        r = self.capture()
        self.assertIn("absent ou non exécutable", valeur(r.stdout, "capture"))
        self.assertEqual(self.captures(), [])

    def test_filtre_qui_echoue_laisse_un_flux_partiel_dit_comme_tel(self):
        self.installe_espion(code=3)
        r = self.capture()
        self.assertIn("a échoué (code 3)", valeur(r.stdout, "capture"))
        self.assertEqual(len(self.captures()), 1)
        self.assertEqual(valeur(bloc_de(r.stdout, "capture"), "code de sortie du filtre"), "3")

    def test_filtre_qui_n_ecrit_rien(self):
        self.installe_espion(corps="#!/bin/sh\n" + USAGE + "echo 'rien à dire' >&2\nexit 1\n")
        r = self.capture()
        self.assertIn("n'a rien produit (code 1)", valeur(r.stdout, "capture"))
        self.assertIn("rien à dire", r.stdout)
        self.assertEqual(self.captures(), [])

    def test_filtre_qui_ne_finit_pas_est_arrete(self):
        self.installe_espion(corps="#!/bin/sh\n" + USAGE + "exec sleep 60\n")
        debut = os.times().elapsed
        r = self.capture(M12W_TEST_DELAI_CAPTURE="2")
        self.assertLess(os.times().elapsed - debut, 30)
        self.assertEqual(r.returncode, 0)
        self.assertIn("n'a pas fini en 2 s", valeur(r.stdout, "capture"))
        self.assertEqual([n for n in os.listdir(self.tmp) if n.startswith("m12w-capture.")], [])

    def test_dossier_de_sortie_invalide(self):
        self.installe_espion()
        r = self.diagnostic("--capture", os.path.join(self.tmp, "n-existe-pas"), FAKE_QUARANTAINE="absente")
        self.assertIn("pas un dossier où tu peux écrire", valeur(r.stdout, "capture"))
        self.assertFalse(os.path.exists(os.path.join(self.vue, "args.txt")))

    def test_sans_option_aucune_capture(self):
        self.installe_espion()
        r = self.rapport(FAKE_QUARANTAINE="absente")
        self.assertNotIn("-- capture", r.stdout)
        self.assertFalse(os.path.exists(os.path.join(self.vue, "args.txt")), "sans --capture le filtre n'est jamais lancé")

    def test_avec_le_vrai_filtre_c(self):
        reel = os.path.join(RACINE, "build", "rastertom12w")
        if not os.access(reel, os.X_OK):
            message = "SAUT %s : %s n'est pas construit (make all) ; la preuve réelle de --capture manque" % (self.id(), reel)
            sys.stderr.write(message + "\n")
            self.skipTest(message)
        shutil.copy(reel, self.binaire)
        os.chmod(self.binaire, 0o755)
        self.installe()
        r = self.capture()
        self.assertEqual(r.returncode, 0, r.stderr)
        bloc = bloc_de(r.stdout, "capture")
        self.assertTrue(valeur(bloc, "capture").startswith("réussie"), r.stdout[-1500:])
        self.assertEqual(valeur(bloc, "code de sortie du filtre"), "0")
        self.assertEqual(valeur(bloc, "préambule PJL ZJS"), "oui")
        with gzip.open(os.path.join(self.sortie, self.captures()[0]), "rb") as fh:
            flux = fh.read()
        self.assertTrue(flux.startswith(b"\x1b%-12345X@PJL"), flux[:20])
        self.assertIn(b"@PJL ENTER LANGUAGE=ZJS", flux)
        self.assertIn(b"JZJZ", flux)
        self.assertGreater(len(flux), 2000)
        self.assertNotIn(UTILISATEUR_REEL.encode(), flux)


if __name__ == "__main__":
    unittest.main()
