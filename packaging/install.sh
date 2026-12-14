#!/bin/bash
# install.sh : installe le filtre natif rastertom12w et crée UNE file d'impression NEUVE, à côté de celle de HP s'il y en a une.
#
#   sudo packaging/install.sh [--a-blanc] [--file NOM] [--dossier DIR] [--hp NOM] [--binaire CHEMIN] [--ppd CHEMIN]
#                             [--uri URI | --en-attente | --sans-file]
#
# `--sans-file` (le paquet .pkg le joue quand aucune M12w n'est branchée) : pose le filtre, le marqueur et le PPD, mais ne crée AUCUNE file.
# Le PPD est aussi copié dans /Library/Printers/PPDs/Contents/Resources/ : c'est là que macOS cherche les pilotes tiers, donc
# « HP LaserJet Pro M12w (natif arm64) » est choisissable dans Réglages > Imprimantes > Ajouter, imprimante branchée, sans Terminal.
# uninstall.sh retire ce PPD et les files ajoutées ainsi. Relancer sans `--sans-file`, imprimante branchée, crée la file.
#
# Ce que le script fait, et rien d'autre :
#   1. pose build/livre/rastertom12w (le filtre Rust, `make livre` ; `--binaire build/rastertom12w` pose le filtre C de référence)
#      dans /Library/Printers/pilote-hp-m12w/ (root:wheel 0755, dossier idem : cupsd refuse sinon
#      un filtre « insecure », et /usr/libexec/cups/filter est sous SIP), et y copie uninstall.sh et lib-m12w.sh : la
#      désinstallation se passe du dépôt (sudo /Library/Printers/pilote-hp-m12w/uninstall.sh) ;
#   2. installe le PPD DU DÉPÔT (packaging/m12w-natif.ppd, `--ppd` pour un autre) : seul le chemin du filtre y est remplacé,
#      par `sed`, quand --dossier diffère du dossier par défaut (docs/PPD.md). Ni le PPD ni le pilote de HP ne sont lus ni
#      nécessaires, et aucun python3 ;
#   3. crée la file HP_LaserJet_Pro_M12w_natif. Son URI est LUE, jamais construite, dans cet ordre :
#        --uri URI                           l'URI imposée (le vérificateur vise ainsi un écouteur local) ;
#        la file HP, si elle existe          le même périphérique qu'elle ;
#        `lpinfo --include-schemes usb -v`   la M12w branchée en USB (une seule : s'il y en a plusieurs, le script refuse) ;
#        notre file, si elle existe déjà     son URI est gardée.
#      Sans rien de tout cela (imprimante débranchée, pas de file HP), le script REFUSE (code 66) : --en-attente crée la file sur
#      l'URI d'attente de lib-m12w.sh (usb://HP/HP%20LaserJet%20Pro%20M12w, sans numéro de série) ; relancer le script
#      imprimante branchée remplace cette URI par la vraie.
# Avant tout, le binaire est contrôlé SANS être lancé : s'il porte la quarantaine de macOS (reçu par téléchargement), le script REFUSE
# (code 78) et n'écrit rien, car macOS suspendrait son lancement en attendant une réponse humaine. Il ne retire jamais la quarantaine
# lui-même (docs/INSTALL.md, « Gatekeeper et quarantaine »). Puis l'auto-test (le binaire lancé une fois, sans argument) est borné à
# 20 s : au-delà, le processus est arrêté et le script sort en 69, sans rien écrire.
# Si la file HP existe, elle n'est jamais écrite : son état est empreinté avant et après (lib-m12w.sh), une différence est une
# erreur. Le script refuse de toucher une file ou un dossier qui n'est pas le sien, et refuse d'écrire dans un dossier d'installation
# douteux (lien symbolique, autre propriétaire, mode ≠ 755, marque d'un autre : constat g de l'audit). Relançable : c'est la MISE À
# JOUR (chaque fichier est remplacé par renommage, donc atomique ; la version est écrite dans le marqueur). `--a-blanc` : fait toutes
# les vérifications, affiche ce qu'il ferait, ne change rien.
set -u

ici=$(cd "$(dirname "$0")" && pwd)
racine=$(cd "$ici/.." && pwd)
# shellcheck source=packaging/lib-m12w.sh
. "$ici/lib-m12w.sh" || { echo "ERREUR: bibliothèque $ici/lib-m12w.sh illisible : rien n'est modifié" >&2; exit 70; }

HP=$HP_PAR_DEFAUT
FILE=$FILE_PAR_DEFAUT
DOSSIER=$DOSSIER_PAR_DEFAUT
BIN=$racine/build/livre/rastertom12w
PPD_SRC=$ici/m12w-natif.ppd
URI_IMPOSEE=
URI_DONNEE=0
EN_ATTENTE=0
SANS_FILE=0

usage() { sed -n '2,/^set -u/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --a-blanc) A_BLANC=1 ;;
        --en-attente) EN_ATTENTE=1 ;;
        --sans-file) SANS_FILE=1 ;;
        --file) [ $# -ge 2 ] || echec 64 "--file demande un nom"; FILE=$2; shift ;;
        --dossier) [ $# -ge 2 ] || echec 64 "--dossier demande un chemin"; DOSSIER=$2; shift ;;
        --hp) [ $# -ge 2 ] || echec 64 "--hp demande un nom"; HP=$2; shift ;;
        --binaire) [ $# -ge 2 ] || echec 64 "--binaire demande un chemin"; BIN=$2; shift ;;
        --ppd) [ $# -ge 2 ] || echec 64 "--ppd demande un chemin"; PPD_SRC=$2; shift ;;
        --uri) [ $# -ge 2 ] || echec 64 "--uri demande une URI"; URI_IMPOSEE=$2; URI_DONNEE=1; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; echec 64 "argument inconnu : $1" ;;
    esac
    shift
done

exiger_root
valider_file "$FILE"
valider_file "$HP"
valider_dossier "$DOSSIER"
[ "$URI_DONNEE" = 0 ] || valider_uri "$URI_IMPOSEE"
[ "$URI_DONNEE" = 0 ] || [ "$EN_ATTENTE" = 0 ] || echec 64 "--uri et --en-attente s'excluent : l'une impose l'URI, l'autre dit qu'il n'y en a pas encore"
[ "$SANS_FILE" = 0 ] || { [ "$URI_DONNEE" = 0 ] && [ "$EN_ATTENTE" = 0 ]; } || echec 64 "--sans-file ne crée aucune file : il s'exclut avec --uri et --en-attente"
! nom_est_hp "$FILE" || echec 64 "la file neuve ne peut pas porter le nom de la file HP (« $HP », majuscules ou non)"

# ---- Contrôles préalables : rien n'est modifié tant qu'ils ne sont pas tous passés ---------------------------------------
[ -f "$BIN" ] && [ -x "$BIN" ] || echec 66 "binaire introuvable ou non exécutable : $BIN (lancer d'abord make livre)"

# Le dossier temporaire existe dès ici : l'auto-test y écrit sa sortie. Le piège de sortie le retire, et arrête l'auto-test si le
# script est interrompu (SIGINT, SIGTERM) pendant l'attente : aucun processus suspendu ne reste derrière nous.
tmp=$(mktemp -d "${TMPDIR:-/private/tmp}/install-m12w.XXXXXX") || echec 74 "mktemp a échoué"
trap 'rm -rf "$tmp"; [ -z "$AUTOTEST_PID" ] || arreter_autotest' EXIT

# La quarantaine se lit AVANT toute exécution du binaire (l'auto-test ci-dessous, et --a-blanc qui le joue aussi). Mesuré (T5) : un
# binaire non notarisé qui la porte est suspendu par macOS, qui attend une réponse humaine ; sans ce contrôle l'installation resterait
# figée, sans un mot. Refus net, avant la moindre écriture. Aucun contournement ici : le script ne retire pas l'attribut.
if quarantaine=$(quarantaine_de "$BIN"); then
    echec 78 "le binaire $BIN porte la quarantaine de macOS (com.apple.quarantine = $quarantaine).
  Cause : macOS marque ainsi un fichier reçu par téléchargement (navigateur, AirDrop, courriel). Un programme non notarisé qui la porte
  est SUSPENDU par macOS au premier lancement, qui attend une réponse humaine : l'auto-test de ce script resterait figé, et cupsd ne
  pourrait pas lancer le filtre non plus (mesuré, docs/dev/MESURE-GATEKEEPER.md).
  Rien n'a été modifié : ni file, ni dossier. Ce script ne retire jamais la quarantaine lui-même.
  Voies : compiler soi-même (make livre ; un binaire compilé ici ne vient pas d'un téléchargement), ou le paquet signé quand il sera publié.
  Détail et mesure : docs/INSTALL.md, « Gatekeeper et quarantaine »."
fi

# Il doit tourner ICI (bonne architecture) : sans argument il affiche son usage et sort en 1. L'attente est bornée (autotest_borne).
if ! autotest_borne "$BIN" "$tmp/autotest.txt" "$DELAI_AUTOTEST"; then
    if [ "$AUTOTEST_MORT" = 1 ]; then
        suite="Il a été arrêté (processus $AUTOTEST_PID_TUE)."
    else
        suite="Il n'a PAS pu être arrêté : le processus $AUTOTEST_PID_TUE est à tuer à la main (kill -9 $AUTOTEST_PID_TUE)."
    fi
    echec 69 "$BIN n'a pas répondu en $DELAI_AUTOTEST s à l'auto-test (lancé sans argument, il doit afficher son usage et sortir aussitôt). $suite
  Rien n'a été modifié : ni file, ni dossier.
  Cause possible : macOS attend une réponse humaine avant de le lancer (quarantaine, invite de sécurité cachée derrière d'autres
  fenêtres), ou le binaire n'est pas celui de cette machine. Détail : docs/INSTALL.md, « Gatekeeper et quarantaine »."
fi
code=$AUTOTEST_CODE
sortie=$(cat "$tmp/autotest.txt")
if [ "$code" -ne 1 ] || ! printf '%s' "$sortie" | grep -q 'usage:'; then
    echec 66 "$BIN ne s'exécute pas comme rastertom12w (sortie 1 et « usage: » attendus, code $code) : $sortie"
fi

# Ce qu'on copie dans le dossier d'installation pour pouvoir se désinstaller sans le dépôt
for f in uninstall.sh lib-m12w.sh; do
    [ -r "$ici/$f" ] || echec 66 "$ici/$f introuvable : install.sh se lance depuis un dossier packaging/ complet"
done

# Le PPD du dépôt, avec le chemin du filtre de CE dossier. Un PPD qui n'est pas le nôtre (celui de HP, par exemple) est refusé ici.
ppd_pour_dossier "$PPD_SRC" "$DOSSIER" "$tmp/natif.ppd" || echec 66 "PPD refusé (voir ci-dessus) : rien n'est modifié"
chmod 0644 "$tmp/natif.ppd"

# La file HP est FACULTATIVE : sur un Mac sans pilote HP, il n'y a rien à copier ni à protéger.
hp_existe=0
file_existe "$HP" && hp_existe=1

# ---- L'URI du périphérique : lue, jamais construite --------------------------------------------------------------------------
URI=
SOURCE_URI=
uri_attente=0
# --sans-file : aucune file, donc aucune URI à chercher (le bloc jusqu'au `fi` qui suit valider_uri n'est pas rejoué).
if [ "$SANS_FILE" = 0 ]; then
if [ "$URI_DONNEE" = 1 ]; then
    URI=$URI_IMPOSEE
    SOURCE_URI="imposé par --uri"
fi
if [ -z "$URI" ] && [ "$hp_existe" = 1 ]; then
    URI=$(uri_de "$HP")
    if [ -n "$URI" ]; then
        SOURCE_URI="celui de la file HP"
    else
        avertir "URI de la file HP « $HP » illisible (lpoptions -p) : recherche de l'imprimante branchée à la place"
    fi
fi
if [ -z "$URI" ]; then
    # --include-schemes usb : ne sonder que l'USB (sans lui, lpinfo -v interroge aussi le réseau, snmp et dnssd, et traîne).
    decouverte=$(lpinfo --include-schemes usb -v 2> /dev/null)
    code_lpinfo=$?
    [ "$code_lpinfo" -eq 0 ] || echec 70 "lpinfo -v a échoué (code $code_lpinfo ; cupsd arrêté ?) : l'imprimante ne peut pas être cherchée. --uri URI impose le périphérique."
    trouvees=$(printf '%s\n' "$decouverte" | uri_usb_m12w)
    case $? in
        0)
            URI=$trouvees
            SOURCE_URI="la M12w branchée en USB (lpinfo -v)"
            ;;
        2)
            liste=
            while IFS= read -r u; do liste="$liste ${u%%\?*}…($(serie_abregee "$u"))"; done << FIN
$trouvees
FIN
            echec 64 "plusieurs M12w sont branchées en USB :$liste. Le script ne choisit pas à la place de l'utilisateur : n'en laisser qu'une, ou --uri URI."
            ;;
    esac
fi
if [ -z "$URI" ] && file_existe "$FILE"; then
    URI=$(uri_de "$FILE")
    [ -z "$URI" ] || SOURCE_URI="gardé (celui de notre file actuelle)"
fi
if [ -z "$URI" ]; then
    if [ "$EN_ATTENTE" = 1 ]; then
        URI=$URI_EN_ATTENTE
        uri_attente=1
        SOURCE_URI="d'attente (--en-attente) : aucune M12w n'est branchée et aucune file ne la désigne"
    else
        echec 66 "aucune imprimante M12w trouvée : pas d'URI imposée, pas de file HP, rien en USB (lpinfo -v), pas de file à nous. Brancher l'imprimante et relancer, ou --uri URI, ou --en-attente (crée la file sur l'URI d'attente, à compléter par une relance imprimante branchée)."
    fi
fi
# Une URI lue (et non imposée) qui n'a pas la forme d'une URI est un état inattendu de CUPS, pas une faute d'argument : 66.
valider_uri "$URI" 66
fi # SANS_FILE = 0

if [ -L "$DOSSIER" ] || [ -e "$DOSSIER" ]; then
    if [ ! -L "$DOSSIER" ] && ! dossier_a_nous "$DOSSIER"; then
        echec 73 "$DOSSIER existe et n'est pas à nous (pas de $MARQUEUR) : à examiner à la main, rien n'est modifié"
    fi
    # Constat (g) : un dossier déjà là, même avec notre marque, n'est pas écrit avant d'avoir été contrôlé.
    if raison=$(raison_dossier_douteux "$DOSSIER"); then
        echec 73 "$DOSSIER est douteux ($raison) : rien n'est modifié, à examiner à la main"
    fi
fi
if file_existe "$FILE" && ! est_a_nous "$FILE" "$DOSSIER"; then
    echec 73 "la file « $FILE » existe et n'est pas la nôtre (PPD sans « natif arm64 » ou filtre ailleurs que dans $DOSSIER) : rien n'est modifié"
fi
dossier_existait=0
dossier_a_nous "$DOSSIER" && dossier_existait=1
file_existait=0
file_existe "$FILE" && file_existait=1
ppd_systeme_existait=0
if [ "$SANS_FILE" = 1 ]; then
    # Le dossier des PPD de macOS n'est pas à nous : on n'y écrit que notre fichier, et jamais par un lien symbolique ni par-dessus un
    # fichier étranger du même nom.
    if [ -L "$PPD_SYSTEME_DIR" ]; then
        echec 73 "$PPD_SYSTEME_DIR est un lien symbolique : rien n'est modifié, à examiner à la main"
    fi
    if [ -e "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM" ] || [ -L "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM" ]; then
        ppd_systeme_a_nous || echec 73 "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM existe et n'est pas à nous (pas de « natif arm64 », ou lien symbolique) : rien n'est modifié"
        ppd_systeme_existait=1
    fi
fi

VERSION=$(version_de "$racine")
version_avant=
[ "$dossier_existait" = 0 ] || version_avant=$(cle_du_marqueur "$DOSSIER" version)

if [ "$hp_existe" = 1 ]; then
    empreinte_hp "$HP" > "$tmp/hp-avant.txt" || echec 70 "empreinte de la file HP impossible"
else
    : > "$tmp/hp-avant.txt" # rien à comparer : un fichier VIDE, que la désinstallation sait ignorer
fi

if [ "$hp_existe" = 1 ]; then
    dire "file HP (intacte)  : $HP"
else
    dire "file HP            : (aucune : rien à copier ni à protéger)"
fi
if [ "$SANS_FILE" = 1 ]; then
    dire "périphérique       : (aucun : --sans-file ne crée pas de file)"
else
    dire "périphérique       : ${URI%%\?*}… ($SOURCE_URI)"
fi
dire "dossier du filtre  : $DOSSIER$([ $dossier_existait = 1 ] && echo " (mise à jour de notre installation : ${version_avant:-version inconnue} -> $VERSION)")"
if [ "$SANS_FILE" = 1 ]; then
    dire "file neuve         : (aucune) ; PPD pour Réglages > Imprimantes : $PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM"
else
    dire "file neuve         : $FILE$([ $file_existait = 1 ] && echo ' (mise à jour de notre file)')"
fi
dire "version            : $VERSION"
[ "$A_BLANC" = 1 ] && dire "--a-blanc : les contrôles préalables sont passés, rien ne sera modifié."

# ---- Installation : en cas d'échec, on retire ce que CE passage a créé, jamais ce qui existait --------------------------
annuler() {
    [ "$A_BLANC" = 1 ] && return 0
    [ "$SANS_FILE" = 1 ] || { [ "$file_existait" = 0 ] && file_existe "$FILE" && muter lpadmin -x "$FILE" > /dev/null 2>&1; }
    if [ "$SANS_FILE" = 1 ]; then
        [ "$ppd_systeme_existait" = 1 ] || rm -f "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM"
        rm -f "$PPD_SYSTEME_DIR/.nouveau.$$"
    fi
    if [ "$dossier_existait" = 0 ] && [ -d "$DOSSIER" ]; then
        for f in $FICHIERS_POSES; do rm -f "$DOSSIER/$f"; done
        rm -f "$DOSSIER/$MARQUEUR" "$DOSSIER/hp-avant.txt" "$DOSSIER"/.nouveau.*
        rmdir "$DOSSIER" 2> /dev/null
    fi
}

if [ "$A_BLANC" = 0 ]; then
    if [ "$dossier_existait" = 0 ]; then
        # shellcheck disable=SC2086
        install -d $DROITS_PROPRIETAIRE -m 0755 "$DOSSIER" || echec 74 "création de $DOSSIER impossible"
    fi
    poser 0755 "$BIN" "$DOSSIER/rastertom12w" || { annuler; echec 74 "pose du binaire impossible"; }
    # La bibliothèque avant le script qui la charge : à aucun instant un uninstall.sh posé ne cherche une bibliothèque absente.
    poser 0644 "$ici/lib-m12w.sh" "$DOSSIER/lib-m12w.sh" || { annuler; echec 74 "pose de lib-m12w.sh impossible"; }
    poser 0755 "$ici/uninstall.sh" "$DOSSIER/uninstall.sh" || { annuler; echec 74 "pose de uninstall.sh impossible"; }
    {
        printf 'pilote-hp-m12w\n'
        printf 'format=2\nversion=%s\n' "$VERSION"
        printf 'file=%s\nhp=%s\n' "$FILE" "$HP"
        printf 'installe=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
        printf 'binaire-sha256=%s\n' "$(shasum -a 256 "$BIN" | cut -d' ' -f1)"
    } > "$tmp/marqueur"
    poser 0644 "$tmp/marqueur" "$DOSSIER/$MARQUEUR" || { annuler; echec 74 "pose du marqueur impossible"; }
    # L'état d'ORIGINE de la file HP, pris avant notre toute première écriture : la désinstallation s'y compare sur toute la
    # vie de l'installation. Une réinstallation ne l'écrase pas (elle effacerait justement ce qu'on veut pouvoir constater).
    if [ ! -f "$DOSSIER/hp-avant.txt" ]; then
        poser 0644 "$tmp/hp-avant.txt" "$DOSSIER/hp-avant.txt" || { annuler; echec 74 "pose de l'empreinte impossible"; }
    fi
    if [ "$SANS_FILE" = 1 ]; then
        # Le dossier de macOS, s'il existe, n'est PAS recréé : `install -d` en changerait le mode et le propriétaire.
        if [ ! -d "$PPD_SYSTEME_DIR" ]; then
            # shellcheck disable=SC2086
            install -d $DROITS_PROPRIETAIRE -m 0755 "$PPD_SYSTEME_DIR" || { annuler; echec 74 "création de $PPD_SYSTEME_DIR impossible"; }
        fi
        poser 0644 "$tmp/natif.ppd" "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM" || { annuler; echec 74 "pose du PPD dans $PPD_SYSTEME_DIR impossible"; }
    fi
fi

if [ "$SANS_FILE" = 0 ]; then
    muter lpadmin -p "$FILE" -E -v "$URI" -P "$tmp/natif.ppd" -D "HP LaserJet Pro M12w (pilote natif arm64)" \
        -o printer-is-shared=false || { annuler; echec 74 "lpadmin a échoué : retiré ce que ce passage avait créé"; }
fi

[ "$A_BLANC" = 1 ] && exit 0

# ---- Contrôles après coup -------------------------------------------------------------------------------------------------
if [ "$SANS_FILE" = 1 ]; then
    ppd_systeme_a_nous || { annuler; echec 70 "le PPD de $PPD_SYSTEME_DIR n'est pas posé"; }
    if [ -n "$DROITS_PROPRIETAIRE" ]; then
        [ "$(droits_de "$DOSSIER")" = "root:wheel 755" ] || echec 70 "droits de $DOSSIER : $(droits_de "$DOSSIER") (root:wheel 755 attendu)"
        [ "$(droits_de "$DOSSIER/rastertom12w")" = "root:wheel 755" ] || echec 70 "droits du binaire : $(droits_de "$DOSSIER/rastertom12w") (root:wheel 755 attendu)"
        [ "$(droits_de "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM")" = "root:wheel 644" ] || echec 70 "droits du PPD : $(droits_de "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM") (root:wheel 644 attendu)"
    fi
    dire ""
    dire "OK : filtre et PPD posés, aucune file créée. Réglages > Imprimantes > Ajouter, imprimante branchée, « HP LaserJet Pro M12w (natif arm64) »."
    dire "Retrait : sudo $DOSSIER/uninstall.sh"
    exit 0
fi
file_existe "$FILE" || { annuler; echec 70 "la file « $FILE » n'existe pas après lpadmin"; }
est_a_nous "$FILE" "$DOSSIER" || echec 70 "le PPD installé de « $FILE » ne désigne pas $DOSSIER/rastertom12w"
[ "$(uri_de "$FILE")" = "$URI" ] || echec 70 "la file « $FILE » ne vise pas le périphérique voulu (« ${URI%%\?*}… », $SOURCE_URI)"
if [ -n "$DROITS_PROPRIETAIRE" ]; then
    [ "$(droits_de "$DOSSIER")" = "root:wheel 755" ] || echec 70 "droits de $DOSSIER : $(droits_de "$DOSSIER") (root:wheel 755 attendu)"
    [ "$(droits_de "$DOSSIER/rastertom12w")" = "root:wheel 755" ] || echec 70 "droits du binaire : $(droits_de "$DOSSIER/rastertom12w") (root:wheel 755 attendu)"
fi
if [ "$hp_existe" = 1 ]; then
    empreinte_hp "$HP" > "$tmp/hp-apres.txt"
    if ! cmp -s "$tmp/hp-avant.txt" "$tmp/hp-apres.txt"; then
        diff "$tmp/hp-avant.txt" "$tmp/hp-apres.txt" >&2
        echec 70 "l'état de la file HP « $HP » a changé pendant l'installation (différences ci-dessus). Ce script n'y écrit jamais : une autre cause est à chercher"
    fi
fi

dire ""
if [ "$hp_existe" = 1 ]; then
    dire "OK : file « $FILE » prête (la file HP « $HP » est identique à l'octet près)."
else
    dire "OK : file « $FILE » prête."
fi
[ "$uri_attente" = 0 ] || dire "ATTENTION : la file vise l'URI d'attente. Brancher l'imprimante, puis RELANCER ce script pour que la file vise la vraie."
dire "Essai : lp -d $FILE -o PageSize=A4 <fichier.pdf>      Retrait : sudo $DOSSIER/uninstall.sh"
