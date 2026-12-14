#!/bin/bash
# install.sh : installe le filtre natif rastertom12w et crée UNE file d'impression NEUVE, à côté de celle de HP s'il y en a une.
#
#   sudo packaging/install.sh [--a-blanc] [--modele MDL] [--file NOM] [--dossier DIR] [--hp NOM] [--binaire CHEMIN] [--ppd CHEMIN]
#                             [--uri URI | --en-attente | --sans-file]
#
# Les modèles servis (le filtre est le même ; seul le PPD change, UN PAR MODÈLE : packaging/<mdl>-natif.ppd) : les six M11-M13 (M12w, M11w,
# M13cw en USB 03f0:952a ; M12a, M11a, M13c en 03f0:942a), les douze P1100 et les dix-sept multifonctions M1130 / M1210 (impression seulement),
# soit 35 en tout : le tableau de lib-m12w.sh en est la liste. Seule la M12w a été imprimée sur papier. Le modèle (MDL)
# est LU, jamais deviné, dans cet ordre : `--modele MDL` ; l'URI imposée ; la file HP ; l'imprimante branchée en USB (`lpinfo -v`) ; l'une
# de nos files déjà là ; sinon la M12w. Les noms de files en dérivent (HP_LaserJet_Pro_<MDL>_natif pour la M11-M13, HP_LaserJet_Professional_<MDL>_natif pour les autres : le nom du modèle aux espaces remplacées par des soulignés ; file HP du même nom sans _natif) sauf
# `--file` / `--hp`.
#
# `--sans-file` (le paquet .pkg le joue quand aucune imprimante n'est branchée) : pose le filtre, le marqueur et les PPD, mais ne crée AUCUNE
# file. Sans `--modele` (ni `--ppd`), les PPD de TOUS les modèles sont posés ; avec, seulement celui du modèle. Ils sont copiés dans
# /Library/Printers/PPDs/Contents/Resources/ : c'est là que macOS cherche les pilotes tiers, donc « HP LaserJet Pro M13cw (natif arm64) » (et
# les autres modèles, chacun sous son nom) est choisissable dans Réglages > Imprimantes > Ajouter, sans Terminal. Les PPD de la M12w et de la M12a
# gardent le nom de la v0.2.0 : relancer l'installeur les remplace, et celui d'une file existante est remplacé par `lpadmin -P` (mise à jour).
# uninstall.sh retire ces PPD et les files ajoutées ainsi. Relancer sans `--sans-file`, imprimante branchée, crée la file.
#
# Ce que le script fait, et rien d'autre :
#   1. pose build/livre/rastertom12w (le filtre Rust, `make livre` ; `--binaire build/rastertom12w` pose le filtre C de référence)
#      dans /Library/Printers/pilote-hp-m12w/ (root:wheel 0755, dossier idem : cupsd refuse sinon
#      un filtre « insecure », et /usr/libexec/cups/filter est sous SIP), et y copie uninstall.sh, lib-m12w.sh et diagnostic.sh : la
#      désinstallation et le diagnostic se passent du dépôt (sudo /Library/Printers/pilote-hp-m12w/uninstall.sh ;
#      /Library/Printers/pilote-hp-m12w/diagnostic.sh, en lecture seule) ;
#   2. installe le PPD DU DÉPÔT du modèle (packaging/<mdl>-natif.ppd, `--ppd` pour un autre) : seul le chemin du filtre y
#      est remplacé, par `sed`, quand --dossier diffère du dossier par défaut (docs/PPD.md). Ni le PPD ni le pilote de HP ne sont lus ni
#      nécessaires, et aucun python3 ;
#   3. crée la file HP_LaserJet_Pro_<MDL>_natif. Son URI est LUE, jamais construite, dans cet ordre :
#        --uri URI                           l'URI imposée (le vérificateur vise ainsi un écouteur local) ;
#        la file HP, si elle existe          le même périphérique qu'elle ;
#        `lpinfo --include-schemes usb -v`   l'imprimante de ce modèle branchée en USB (une seule : s'il y en a plusieurs, le script refuse) ;
#        notre file, si elle existe déjà     son URI est gardée.
#      Sans rien de tout cela (imprimante débranchée, pas de file HP), le script REFUSE (code 66) : --en-attente crée la file sur
#      l'URI d'attente du modèle (usb://HP/HP%20LaserJet%20Pro%20M12w, sans numéro de série) ; relancer le script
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

HP=
FILE=
HP_DONNE=0
FILE_DONNE=0
DOSSIER=$DOSSIER_PAR_DEFAUT
BIN=$racine/build/livre/rastertom12w
PPD_SRC=
PPD_DONNE=0
MODELE=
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
        --modele) [ $# -ge 2 ] && [ -n "$2" ] || echec 64 "--modele demande un modèle (M12w, M12a, M11a, M11w, M13c, M13cw)"; MODELE=$2; shift ;;
        --file) [ $# -ge 2 ] || echec 64 "--file demande un nom"; FILE=$2; FILE_DONNE=1; shift ;;
        --dossier) [ $# -ge 2 ] || echec 64 "--dossier demande un chemin"; DOSSIER=$2; shift ;;
        --hp) [ $# -ge 2 ] || echec 64 "--hp demande un nom"; HP=$2; HP_DONNE=1; shift ;;
        --binaire) [ $# -ge 2 ] || echec 64 "--binaire demande un chemin"; BIN=$2; shift ;;
        --ppd) [ $# -ge 2 ] || echec 64 "--ppd demande un chemin"; PPD_SRC=$2; PPD_DONNE=1; shift ;;
        --uri) [ $# -ge 2 ] || echec 64 "--uri demande une URI"; URI_IMPOSEE=$2; URI_DONNEE=1; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; echec 64 "argument inconnu : $1" ;;
    esac
    shift
done

exiger_root
# Les noms donnés à la main se contrôlent AVANT de servir à interroger CUPS (un nom qui commence par « - » serait pris pour une option).
[ "$HP_DONNE" = 0 ] || valider_file "$HP"
[ "$FILE_DONNE" = 0 ] || valider_file "$FILE"

# ---- Quel modèle ? --------------------------------------------------------------------------------------------------------
# Le MDL (M12w, M12a, M11a, M11w, M13c, M13cw) choisit le PPD et les noms par défaut des files (HP_LaserJet_Pro_<MDL>[_natif]). Il est LU,
# jamais deviné, dans cet ordre : --modele ; l'URI imposée par --uri ; la file HP (celle de --hp, ou la seule file HP aux noms par défaut) ;
# l'imprimante branchée en USB (lpinfo -v) ; l'une de NOS files déjà là ; sinon la M12w, comme la v0.1.0. `--sans-file` sans --modele ne
# lit rien : il pose les PPD de tous les modèles. La sonde USB n'est lancée qu'une fois, et seulement quand elle sert.
DECOUVERTE_FAITE=0
TROUVEES=
CODE_USB=1
decouvrir_usb() {
    [ "$DECOUVERTE_FAITE" = 0 ] || return 0
    # --include-schemes usb : ne sonder que l'USB (sans lui, lpinfo -v interroge aussi le réseau, snmp et dnssd, et traîne).
    decouverte=$(lpinfo --include-schemes usb -v 2> /dev/null)
    code_lpinfo=$?
    [ "$code_lpinfo" -eq 0 ] || echec 70 "lpinfo -v a échoué (code $code_lpinfo ; cupsd arrêté ?) : l'imprimante ne peut pas être cherchée. --uri URI impose le périphérique, --modele MDL le modèle."
    TROUVEES=$(printf '%s\n' "$decouverte" | uri_usb_modeles)
    CODE_USB=$?
    DECOUVERTE_FAITE=1
}

MDL=
SOURCE_MDL=
if [ -n "$MODELE" ]; then
    MDL=$(modele_champ "$MODELE" 1) || echec 64 "--modele $MODELE : modèle inconnu (connus : $(mdls_connus | tr '\n' ' '))"
    SOURCE_MDL="imposé par --modele"
elif [ "$URI_DONNEE" = 1 ]; then
    # L'URI imposée dit le modèle si elle le porte ; sinon (un écouteur local du vérificateur, par exemple) c'est le modèle par défaut :
    # imposer l'URI dispense de chercher l'imprimante.
    if MDL=$(mdl_de_uri "$URI_IMPOSEE"); then
        SOURCE_MDL="lu dans l'URI imposée"
    else
        MDL=$MODELE_PAR_DEFAUT
        SOURCE_MDL="aucun indice dans l'URI imposée : la $MODELE_PAR_DEFAUT par défaut (--modele MDL pour un autre)"
    fi
elif [ "$SANS_FILE" = 1 ]; then
    MDL=$MODELE_PAR_DEFAUT
    SOURCE_MDL="aucun (--sans-file pose les PPD de tous les modèles)"
else
    MDL=
    if [ "$HP_DONNE" = 1 ] && file_existe "$HP"; then
        MDL=$(mdl_de_uri "$(uri_de "$HP")") && SOURCE_MDL="lu dans l'URI de la file HP « $HP »"
    elif [ "$HP_DONNE" = 0 ]; then
        existantes=
        nb_hp=0
        for m in $(mdls_connus); do
            if file_existe "$(hp_defaut_de "$m")"; then existantes=$m; nb_hp=$((nb_hp + 1)); fi
        done
        if [ "$nb_hp" -eq 1 ]; then MDL=$existantes; SOURCE_MDL="la file HP « $(hp_defaut_de "$existantes") »"; fi
    fi
    if [ -z "$MDL" ]; then
        decouvrir_usb
        case $CODE_USB in
            0) MDL=$(mdl_de_uri "$TROUVEES") && SOURCE_MDL="l'imprimante branchée en USB (lpinfo -v)" ;;
            2)
                liste=
                modeles_vus=
                while IFS= read -r u; do
                    liste="$liste ${u%%\?*}…($(serie_abregee "$u"))"
                    m=$(mdl_de_uri "$u")
                    case " $modeles_vus " in *" $m "*) ;; *) modeles_vus="$modeles_vus $m" ;; esac
                done << FIN
$TROUVEES
FIN
                # un seul modèle vu en plusieurs exemplaires : « plusieurs M12w » ; sinon, des modèles différents.
                quoi="plusieurs imprimantes de la famille"
                [ "$(printf '%s\n' $modeles_vus | wc -l | tr -d ' ')" -ne 1 ] || quoi="plusieurs ${modeles_vus# }"
                echec 64 "$quoi sont branchées en USB :$liste. Le script ne choisit pas à la place de l'utilisateur : n'en laisser qu'une, ou --modele MDL, ou --uri URI."
                ;;
        esac
    fi
    if [ -z "$MDL" ]; then
        existantes=
        nb_nos=0
        for m in $(mdls_connus); do
            if file_existe "$(file_defaut_de "$m")"; then existantes=$m; nb_nos=$((nb_nos + 1)); fi
        done
        if [ "$nb_nos" -eq 1 ]; then MDL=$existantes; SOURCE_MDL="notre file « $(file_defaut_de "$existantes") » déjà là"; fi
    fi
    if [ -z "$MDL" ]; then
        MDL=$MODELE_PAR_DEFAUT
        SOURCE_MDL="aucun indice : la $MODELE_PAR_DEFAUT par défaut (--modele MDL pour un autre)"
    fi
fi
[ -n "$MDL" ] || MDL=$MODELE_PAR_DEFAUT
[ -n "$SOURCE_MDL" ] || SOURCE_MDL="aucun indice : la $MODELE_PAR_DEFAUT par défaut"
[ "$HP_DONNE" = 1 ] || HP=$(hp_defaut_de "$MDL")
[ "$FILE_DONNE" = 1 ] || FILE=$(file_defaut_de "$MDL")
PPD_SYSTEME_NOM=$(ppd_systeme_de "$MDL") || echec 70 "le tableau des modèles de lib-m12w.sh n'a pas de PPD de Réglages pour $MDL"
[ "$PPD_DONNE" = 1 ] || PPD_SRC=$ici/$(ppd_depot_de "$MDL")
# Les PPD que --sans-file pose dans Réglages > Imprimantes : tous quand rien ne choisit un modèle, celui du modèle sinon.
# Une ligne `source|nom dans Réglages` par PPD.
if [ "$SANS_FILE" = 1 ] && [ -z "$MODELE" ] && [ "$PPD_DONNE" = 0 ]; then
    LISTE_PPD=
    for noms in $(printf '%s\n' "$M12W_MODELES" | cut -d'|' -f5,6 | sort -u); do
        src=${noms%%|*}
        LISTE_PPD="$LISTE_PPD$ici/${src##*/}|${noms##*|}"$'\n'
    done
else
    LISTE_PPD="$PPD_SRC|$PPD_SYSTEME_NOM"$'\n'
fi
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
for f in uninstall.sh lib-m12w.sh diagnostic.sh; do
    [ -r "$ici/$f" ] || echec 66 "$ici/$f introuvable : install.sh se lance depuis un dossier packaging/ complet"
done

# Les PPD du dépôt (un pour la file ; un par modèle avec --sans-file), avec le chemin du filtre de CE dossier. Un PPD qui n'est pas le
# nôtre (celui de HP, par exemple) est refusé ici. $tmp/ppd-N.ppd est le Nᵉ de LISTE_PPD.
nb_ppd=0
while IFS='|' read -r src nom; do
    [ -n "$src" ] || continue
    nb_ppd=$((nb_ppd + 1))
    ppd_pour_dossier "$src" "$DOSSIER" "$tmp/ppd-$nb_ppd.ppd" < /dev/null || echec 66 "PPD refusé (voir ci-dessus) : rien n'est modifié"
    chmod 0644 "$tmp/ppd-$nb_ppd.ppd"
done << FIN
$LISTE_PPD
FIN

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
    decouvrir_usb
    trouvees=$(printf '%s\n' "$TROUVEES" | uris_du_modele "$MDL")
    nb_usb=$(printf '%s' "$trouvees" | grep -c .)
    if [ "$nb_usb" -eq 1 ]; then
        URI=$trouvees
        SOURCE_URI="la $MDL branchée en USB (lpinfo -v)"
    elif [ "$nb_usb" -gt 1 ]; then
        liste=
        while IFS= read -r u; do liste="$liste ${u%%\?*}…($(serie_abregee "$u"))"; done << FIN
$trouvees
FIN
        echec 64 "plusieurs $MDL sont branchées en USB :$liste. Le script ne choisit pas à la place de l'utilisateur : n'en laisser qu'une, ou --uri URI."
    fi
fi
if [ -z "$URI" ] && file_existe "$FILE"; then
    URI=$(uri_de "$FILE")
    [ -z "$URI" ] || SOURCE_URI="gardé (celui de notre file actuelle)"
fi
if [ -z "$URI" ]; then
    if [ "$EN_ATTENTE" = 1 ]; then
        URI=$(uri_en_attente "$MDL")
        uri_attente=1
        SOURCE_URI="d'attente (--en-attente) : aucune $MDL n'est branchée et aucune file ne la désigne"
    else
        echec 66 "aucune imprimante $MDL trouvée : pas d'URI imposée, pas de file HP, rien en USB (lpinfo -v), pas de file à nous. Brancher l'imprimante et relancer, ou --uri URI, ou --en-attente (crée la file sur l'URI d'attente, à compléter par une relance imprimante branchée ; --modele MDL pour un autre modèle que la $MDL)."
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
PPD_EXISTAIT=
if [ "$SANS_FILE" = 1 ]; then
    # Le dossier des PPD de macOS n'est pas à nous : on n'y écrit que nos fichiers, et jamais par un lien symbolique ni par-dessus un
    # fichier étranger du même nom.
    if [ -L "$PPD_SYSTEME_DIR" ]; then
        echec 73 "$PPD_SYSTEME_DIR est un lien symbolique : rien n'est modifié, à examiner à la main"
    fi
    while IFS='|' read -r src nom; do
        [ -n "$nom" ] || continue
        if [ -e "$PPD_SYSTEME_DIR/$nom" ] || [ -L "$PPD_SYSTEME_DIR/$nom" ]; then
            ppd_systeme_a_nous "$nom" || echec 73 "$PPD_SYSTEME_DIR/$nom existe et n'est pas à nous (pas de « natif arm64 », ou lien symbolique) : rien n'est modifié"
            PPD_EXISTAIT="$PPD_EXISTAIT$nom"$'\n'
        fi
    done << FIN
$LISTE_PPD
FIN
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
    dire "file neuve         : (aucune) ; PPD pour Réglages > Imprimantes : $(printf '%s' "$LISTE_PPD" | cut -d'|' -f2 | sed "s|^|$PPD_SYSTEME_DIR/|" | tr '\n' ' ')"
else
    dire "file neuve         : $FILE$([ $file_existait = 1 ] && echo ' (mise à jour de notre file)')"
fi
dire "version            : $VERSION"
dire "modèle             : $MDL ($SOURCE_MDL)"
[ "$A_BLANC" = 1 ] && dire "--a-blanc : les contrôles préalables sont passés, rien ne sera modifié."

# ---- Installation : en cas d'échec, on retire ce que CE passage a créé, jamais ce qui existait --------------------------
annuler() {
    [ "$A_BLANC" = 1 ] && return 0
    [ "$SANS_FILE" = 1 ] || { [ "$file_existait" = 0 ] && file_existe "$FILE" && muter lpadmin -x "$FILE" > /dev/null 2>&1; }
    if [ "$SANS_FILE" = 1 ]; then
        while IFS='|' read -r src nom; do
            [ -n "$nom" ] || continue
            case "$PPD_EXISTAIT" in *"$nom"$'\n'*) ;; *) rm -f "$PPD_SYSTEME_DIR/$nom" ;; esac
        done << FIN
$LISTE_PPD
FIN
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
    # Le diagnostic, en lecture seule : posé pour se lancer sans clone ni réseau (sudo n'est pas nécessaire pour l'exécuter).
    poser 0755 "$ici/diagnostic.sh" "$DOSSIER/diagnostic.sh" || { annuler; echec 74 "pose de diagnostic.sh impossible"; }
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
        i=0
        while IFS='|' read -r src nom; do
            [ -n "$nom" ] || continue
            i=$((i + 1))
            poser 0644 "$tmp/ppd-$i.ppd" "$PPD_SYSTEME_DIR/$nom" < /dev/null || { annuler; echec 74 "pose du PPD $nom dans $PPD_SYSTEME_DIR impossible"; }
        done << FIN
$LISTE_PPD
FIN
    fi
fi

if [ "$SANS_FILE" = 0 ]; then
    muter lpadmin -p "$FILE" -E -v "$URI" -P "$tmp/ppd-1.ppd" -D "$(modele_champ "$MDL" 3) (pilote natif arm64)" \
        -o printer-is-shared=false || { annuler; echec 74 "lpadmin a échoué : retiré ce que ce passage avait créé"; }
fi

[ "$A_BLANC" = 1 ] && exit 0

# ---- Contrôles après coup -------------------------------------------------------------------------------------------------
if [ "$SANS_FILE" = 1 ]; then
    while IFS='|' read -r src nom; do
        [ -n "$nom" ] || continue
        ppd_systeme_a_nous "$nom" || { annuler; echec 70 "le PPD $nom de $PPD_SYSTEME_DIR n'est pas posé"; }
        if [ -n "$DROITS_PROPRIETAIRE" ]; then
            [ "$(droits_de "$PPD_SYSTEME_DIR/$nom")" = "root:wheel 644" ] || echec 70 "droits du PPD $nom : $(droits_de "$PPD_SYSTEME_DIR/$nom") (root:wheel 644 attendu)"
        fi
    done << FIN
$LISTE_PPD
FIN
    if [ -n "$DROITS_PROPRIETAIRE" ]; then
        [ "$(droits_de "$DOSSIER")" = "root:wheel 755" ] || echec 70 "droits de $DOSSIER : $(droits_de "$DOSSIER") (root:wheel 755 attendu)"
        [ "$(droits_de "$DOSSIER/rastertom12w")" = "root:wheel 755" ] || echec 70 "droits du binaire : $(droits_de "$DOSSIER/rastertom12w") (root:wheel 755 attendu)"
        [ "$(droits_de "$DOSSIER/diagnostic.sh")" = "root:wheel 755" ] || echec 70 "droits du diagnostic : $(droits_de "$DOSSIER/diagnostic.sh") (root:wheel 755 attendu)"
    fi
    dire ""
    # Les noms que Réglages > Imprimantes > Ajouter propose : celui de chaque PPD posé (le NickName), pris dans le tableau des modèles.
    noms_poses=
    for m in $(mdls_connus); do
        case "$LISTE_PPD" in
            *"|$(ppd_systeme_de "$m")"$'\n'*) noms_poses="$noms_poses« $(modele_champ "$m" 3) (natif arm64) » " ;;
        esac
    done
    dire "OK : filtre et PPD posés, aucune file créée. Réglages > Imprimantes > Ajouter, rubrique Utiliser : ${noms_poses% }."
    dire "Diagnostic (lecture seule) : $DOSSIER/diagnostic.sh"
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
