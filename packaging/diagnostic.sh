#!/bin/bash
# diagnostic.sh : ce que CETTE machine dit de l'installation du filtre natif, sous forme de texte à coller dans une issue.
#
#   packaging/diagnostic.sh [--copier] [--fichier [CHEMIN]] [--capture [DOSSIER]] [--complet]
#                           [--modele MDL] [--file NOM] [--dossier DIR] [--hp NOM] [--journal CHEMIN]
#
# Sans option, il n'écrit RIEN et ne fait que lire. La sortie est un bloc markdown (<details> + bloc de code) prêt à coller dans le
# champ « Diagnostic output » d'un ticket GitHub. Les trois options d'écriture sont explicites et n'agissent que sur demande :
#   --copier           copie aussi le bloc dans le presse-papiers (pbcopy) ;
#   --fichier [CHEMIN] écrit aussi le bloc dans un fichier (défaut : ~/m12w-diagnostic-<date>.md ; refuse d'écraser) ;
#   --capture [DOSSIER] garde le flux que le filtre produit pour UNE page de test que le script fabrique lui-même (une mire, jamais un
#                      document de l'utilisateur), sans imprimante ni CUPS : le filtre est lancé directement sur un raster de la mire.
#                      Le flux est écrit dans DOSSIER (défaut : ~) sous le nom m12w-capture-<date>.zjs.gz, à joindre au ticket.
#                      Refusé sous root (le filtre ne doit pas tourner en root pour un diagnostic) et si le binaire porte la
#                      quarantaine de macOS (il serait suspendu : voir docs/INSTALL.md).
#
# LECTURE SEULE par défaut. Il n'imprime rien (aucun lp, aucune commande qui modifie CUPS : tout passe par lpstat, lpoptions, lpinfo -v,
# ioreg, system_profiler, sysctl, codesign -dv, xattr -p, pkgutil --pkg-info, shasum, file), n'écrit aucun fichier (pas même un
# temporaire : le rapport est tenu en mémoire) et ne demande pas sudo. Il ne lit pas git non plus : `git describe --dirty` rafraîchit
# l'index du dépôt, donc ÉCRIT. La version du dépôt vient du seul fichier VERSION, quand il existe.
#
# Ce qu'il rapporte : le système (macOS, puce, modèle de Mac, Rosetta), la version installée (marqueur, paquet .pkg) et celle du dépôt,
# le dossier d'installation et s'il est sain, la somme SHA-256 du filtre (comparée à celle que l'installation a notée), sa signature
# (`codesign -dv`), son attribut de quarantaine ; les files CUPS qui concernent HP ou nous, avec le PPD de chacune (nom, version, filtre) ;
# la file neuve et la file HP (existence, adresse, état, travaux en attente, texte de `lpstat -p`) ; l'imprimante sur l'USB (VID:PID par
# `system_profiler`, filtré sur HP, et identifiant IEEE 1284 MFG/MDL/CMD par `lpinfo -l -v`, qui demande parfois sudo : il le dit) ;
# l'état du dernier travail terminé (`lpstat -W completed -l`, sans nom de document ni de propriétaire) ; les dernières lignes du
# journal CUPS qui concernent notre filtre (quand il est lisible sans sudo ; sinon il dit comment l'obtenir).
#
# MODÈLES : M12w (la seule éprouvée sur papier), M11w, M13cw, M12a, M11a, M13c (« untested model » : le même filtre, jamais essayé sur
# ces imprimantes, ce qu'un rapport doit permettre de dire). Le modèle est LU : `--modele MDL`, sinon l'imprimante vue sur l'USB (ioreg),
# sinon la seule file de nom par défaut qui existe, sinon la M12w (et le rapport le dit). Les noms de file par défaut en dérivent.
#
# MASQUE PAR DÉFAUT (revue R12) : les gens collent cette sortie dans une issue publique. Sont remplacés dans TOUT le rapport :
#   - le numéro de série de l'imprimante (le paramètre ?serial= de l'adresse de la file, le numéro lu sur l'USB, SN:/SERN: de
#     l'identifiant IEEE 1284) ;
#   - le nom d'utilisateur (celui qui lance, SUDO_USER, et tout propriétaire de fichier rapporté) ;
#   - le nom de la machine (hostname, scutil : ComputerName, LocalHostName, HostName) ;
#   - les chemins personnels : $HOME, /Users/<nom> et /home/<nom> deviennent « ~ » ;
#   - le nom d'un signataire (`Authority=Apple Development: Prénom Nom (…)` : un nom de personne).
# Le rapport n'affiche que des champs choisis (liste blanche), jamais la sortie brute de `lpoptions` (qui porte le lieu et la
# description que l'utilisateur a saisis), ni la liste des travaux (propriétaires, titres), ni les lignes du journal qui portent un titre
# de document. Le filtre de masque est un second filet, appliqué UNE fois sur tout le rapport.
# --complet désactive le masque ; un avertissement s'affiche alors sur la sortie standard ET sur la sortie d'erreur. Ne pas coller ça
# dans une issue publique.
#
# Limites connues du masque : un numéro de série de moins de 4 caractères n'est masqué que dans sa forme ?serial=… ; un nom
# d'utilisateur n'est masqué que comme mot entier (pas à l'intérieur d'un autre mot) ; un nom de machine de moins de 4 caractères, ou
# « localhost », n'est pas masqué (il couvrirait des mots ordinaires).
set -u

ici=$(cd "$(dirname "$0")" 2> /dev/null && pwd)
# La bibliothèque est à côté du script (dépôt cloné). Lancé par `bash <(curl …)` (paquet .pkg : pas de dépôt), il n'y en a pas : on
# prend celle que l'installation a posée dans /Library/Printers/pilote-hp-m12w. Dans ce cas le script n'est pas dans un dépôt.
LIB_REPLI=/Library/Printers/pilote-hp-m12w/lib-m12w.sh
# Exception de TEST seulement (M12W_TEST_SANS_ROOT=1 requis, comme pour lib-m12w.sh) : un autre repli.
if [ "${M12W_TEST_SANS_ROOT:-0}" = 1 ] && [ -n "${M12W_TEST_LIB_REPLI:-}" ]; then LIB_REPLI=$M12W_TEST_LIB_REPLI; fi
if [ -r "$ici/lib-m12w.sh" ]; then
    lib=$ici/lib-m12w.sh
    racine=$(cd "$ici/.." && pwd)
elif [ -r "$LIB_REPLI" ]; then
    lib=$LIB_REPLI
    racine=
else
    echo "ERREUR: lib-m12w.sh introuvable (ni à côté du script, ni dans $LIB_REPLI) : lancer le script depuis un clone du dépôt, ou installer le pilote d'abord" >&2
    exit 70
fi
# shellcheck source=packaging/lib-m12w.sh
. "$lib" || { echo "ERREUR: bibliothèque $lib illisible" >&2; exit 70; }

HP=$HP_PAR_DEFAUT
FILE=$FILE_PAR_DEFAUT
HP_DONNE=0
FILE_DONNE=0
MODELE=
DOSSIER=$DOSSIER_PAR_DEFAUT
MASQUE=1
JOURNAL_CUPS=/var/log/cups/error_log
COPIER=0
FICHIER=0
FICHIER_CHEMIN=
CAPTURE=0
CAPTURE_DOSSIER=
# Le résultat de --capture (posé par capturer_le_filtre, lu par section_capture)
CAP_ETAT=
CAP_FICHIER=
CAP_TAILLE=
CAP_SHA=
CAP_CODE=
CAP_PJL=
CAP_ERR=

usage() { sed -n '2,/^set -u/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --complet) MASQUE=0 ;;
        --copier) COPIER=1 ;;
        # Argument facultatif : le mot suivant n'est pris que s'il ne ressemble pas à une option.
        --fichier) FICHIER=1; case "${2:-}" in '' | -*) ;; *) FICHIER_CHEMIN=$2; shift ;; esac ;;
        --capture) CAPTURE=1; case "${2:-}" in '' | -*) ;; *) CAPTURE_DOSSIER=$2; shift ;; esac ;;
        --modele) [ $# -ge 2 ] && [ -n "$2" ] || echec 64 "--modele demande un modèle (M12w, M12a, M11a, M11w, M13c, M13cw)"; MODELE=$2; shift ;;
        --file) [ $# -ge 2 ] || echec 64 "--file demande un nom"; FILE=$2; FILE_DONNE=1; shift ;;
        --dossier) [ $# -ge 2 ] || echec 64 "--dossier demande un chemin"; DOSSIER=$2; shift ;;
        --hp) [ $# -ge 2 ] || echec 64 "--hp demande un nom"; HP=$2; HP_DONNE=1; shift ;;
        --journal) [ $# -ge 2 ] || echec 64 "--journal demande un chemin"; JOURNAL_CUPS=$2; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; echec 64 "argument inconnu : $1" ;;
    esac
    shift
done
valider_file "$FILE"
valider_file "$HP"
valider_dossier "$DOSSIER"
# Un nom de chemin ne porte ni retour à la ligne ni octet de contrôle : il finit dans une ligne du rapport.
case "$FICHIER_CHEMIN$CAPTURE_DOSSIER$JOURNAL_CUPS" in *[[:cntrl:]]*) echec 64 "un chemin donné contient un caractère de contrôle" ;; esac

# Rosetta : le chemin du runtime x86_64 sur macOS. Exception de TEST seulement (M12W_TEST_SANS_ROOT=1 requis).
ROSETTA_RUNTIME=/Library/Apple/usr/libexec/oah/libRosettaRuntime
if [ "${M12W_TEST_SANS_ROOT:-0}" = 1 ] && [ -n "${M12W_TEST_ROSETTA:-}" ]; then ROSETTA_RUNTIME=$M12W_TEST_ROSETTA; fi

# Délai de --capture : celui de l'auto-test d'install.sh, plus long (une page A4 entière). Raccourci par les tests seulement.
DELAI_CAPTURE=120
if [ "${M12W_TEST_SANS_ROOT:-0}" = 1 ]; then
    case "${M12W_TEST_DELAI_CAPTURE:-}" in '') ;; 0* | *[!0-9]*) echec 64 "M12W_TEST_DELAI_CAPTURE invalide" ;; *) DELAI_CAPTURE=$M12W_TEST_DELAI_CAPTURE ;; esac
fi

AVERTISSEMENT_COMPLET="ATTENTION : --complet désactive le masque. Cette sortie contient le numéro de série de l'imprimante, ton nom d'utilisateur et des chemins personnels : ne la colle PAS dans une issue publique."

# ---- Lectures (aucune n'écrit) ------------------------------------------------------------------------------------------------
dispo() { command -v "$1" > /dev/null 2>&1; }

# Valeur d'une clé « clé=valeur » de `lpoptions -p` (non traduite ; les valeurs lues ici n'ont pas d'espace). Vide si absente.
option_de() { # option_de FILE CLE
    lpoptions -p "$1" 2> /dev/null | tr ' ' '\n' | sed -n "s/^$2=//p" | head -1
}

# Le numéro de série d'une URI de périphérique (?serial=…), vide s'il n'y en a pas.
serie_de_uri() { # serie_de_uri URI
    printf '%s' "$1" | sed -n 's/.*[?&]serial=\([^&]*\).*/\1/p' | head -1
}

# Les imprimantes de la famille (les modèles du tableau de lib-m12w.sh) que le système voit sur l'USB : une ligne « MDL:numéro de
# série » par imprimante (numéro vide si elle n'en annonce pas : la ligne existe quand même, c'est ce qui distingue « sans numéro » de
# « absente »). Code 0 = ioreg a répondu (zéro ligne = aucune imprimante branchée), 1 = ioreg absent ou en échec. Un périphérique en est
# une si son fabricant est HP (idVendor 1008 = 0x03F0) et qu'un MOT de son nom de produit est un des MDL du tableau (« M12w », pas « xm12w »).
# La forme du registre (`+-o nom@id <class IOUSBHostDevice…>`, puis `"USB Product Name" = "…"`) a été mesurée le 06/11 sur ce Mac : M12w
# branchée, 1 imprimante vue, numéro de série identique à celui de l'adresse des deux files. Une M12w SANS numéro de série (ou sous un
# autre nom de produit), et les autres modèles, n'ont pas été vus : cas couverts par les tests sur un registre simulé seulement.
usb_modeles() {
    local sortie
    dispo ioreg || return 1
    sortie=$(ioreg -p IOUSB -l -w0 2> /dev/null) || return 1
    printf '%s\n' "$sortie" | LC_ALL=C awk -v liste="$(mdls_connus | tr '\n' ' ')" '
        BEGIN { n = split(liste, mdl, " ") }
        function modele(p,   mots, m, k, i) {
            m = split(tolower(p), mots, /[^a-z0-9]+/)
            for (k = 1; k <= m; k++) for (i = 1; i <= n; i++) if (mots[k] == tolower(mdl[i])) return mdl[i]
            return ""
        }
        function vider(   q) {
            if (actif && vendeur == 1008) { q = modele(produit); if (q != "") print q ":" serie }
            actif = 0; vendeur = ""; produit = ""; serie = ""
        }
        /\+-o / {
            vider()
            actif = ($0 ~ /<class IOUSB(Host)?Device[,>]/)
            produit = $0
            sub(/.*\+-o /, "", produit); sub(/@.*/, "", produit); sub(/  *<class.*/, "", produit)
            next
        }
        actif && /"idVendor" = / { v = $0; sub(/.*"idVendor" = /, "", v); vendeur = v + 0 }
        actif && /"USB Product Name" = "/ { p = $0; sub(/.*"USB Product Name" = "/, "", p); sub(/".*/, "", p); produit = p }
        actif && /"USB Serial Number" = "/ { s = $0; sub(/.*"USB Serial Number" = "/, "", s); sub(/".*/, "", s); serie = s }
        END { vider() }
    '
}

# Les seuls numéros de série de usb_modeles (copie prise une fois pour toutes : USB_MODELES), un par ligne (les imprimantes sans numéro
# n'en donnent aucun).
series_usb() { printf '%s\n' "${USB_MODELES:-}" | sed -n 's/^[^:]*://p' | grep -v '^$'; return 0; }

# Les numéros de série que system_profiler (7e champ de usb_hp_profiler) et lpinfo (?serial= de l'URI, SN:/SERN: de l'identifiant IEEE 1284)
# ont rapportés, un par ligne : ils ne servent qu'à ALIMENTER LE MASQUE. Lus dans les copies prises une fois pour toutes (SP_DONNEES,
# LP_DONNEES), jamais en relançant les commandes (system_profiler met plusieurs secondes).
series_profiler() { printf '%s\n' "$SP_DONNEES" | awk -F'|' 'NF >= 7 && $7 != "" { print $7 }'; }
series_lpinfo() {
    local uri info mm id
    while IFS=$'\037' read -r uri info mm id; do
        [ -n "$uri" ] || continue
        serie_de_uri "$uri"
        serie_1284 "$id"
    done << FIN
$LP_DONNEES
FIN
}

somme_sha256() { # somme_sha256 FICHIER
    if dispo shasum; then
        shasum -a 256 "$1" 2> /dev/null | cut -d' ' -f1
    elif dispo sha256sum; then
        sha256sum "$1" 2> /dev/null | cut -d' ' -f1
    fi
}

etat_ipp() { # etat_ipp CODE : le code printer-state de l'IPP (3 = inactive, 4 = en cours, 5 = arrêtée)
    case "$1" in
        3) printf '3 (inactive)' ;;
        4) printf '4 (impression en cours)' ;;
        5) printf '5 (arrêtée)' ;;
        '') printf 'illisible' ;;
        *) printf '%s' "$1" ;;
    esac
}

ligne() { printf '%-27s : %s\n' "$1" "$2"; }
suite() { printf '%-27s   %s\n' '' "$1"; }

# Les périphériques USB de HP que `system_profiler` voit : une ligne « nom|VID|PID|version|fabricant|vitesse|numéro de série » par
# périphérique (le numéro de série n'est JAMAIS affiché : il ne sert qu'au masque). Code 1 si system_profiler manque ou échoue. Un
# périphérique est de HP si son identifiant de fabricant est 03f0 ou si son fabricant s'écrit HP / Hewlett. macOS 26 et suivants ont
# parfois renommé le type de données (SPUSBHostDataType) : on essaie l'ancien, puis le nouveau s'il ne rend aucun « Vendor ID ».
# Forme lue (macOS) : « Nom du périphérique: » seul sur sa ligne, puis des lignes « Clé: valeur » plus indentées.
usb_hp_profiler() {
    local sortie
    dispo system_profiler || return 1
    sortie=$(system_profiler SPUSBDataType 2> /dev/null) || return 1
    if ! printf '%s\n' "$sortie" | grep -qi 'vendor id'; then
        sortie=$(system_profiler SPUSBHostDataType 2> /dev/null) || sortie=
    fi
    printf '%s\n' "$sortie" | LC_ALL=C awk '
        function vider() {
            if (nom != "" && (vid == "03f0" || tolower(fab) ~ /^(hp|hewlett)/)) print nom "|" vid "|" pid "|" ver "|" fab "|" vit "|" ser
            nom = ""; vid = ""; pid = ""; ver = ""; fab = ""; vit = ""; ser = ""
        }
        function hex(s,    t) {
            t = tolower(s)
            if (match(t, /0x[0-9a-f]+/)) { t = substr(t, RSTART + 2, RLENGTH - 2); while (length(t) < 4) t = "0" t; return t }
            return ""
        }
        function valeur(s,    v) { v = s; sub(/^[^:]*:[ \t]*/, "", v); sub(/[ \t]+$/, "", v); return v }
        /^[ \t]*[^:]+:[ \t]*$/ { vider(); nom = $0; sub(/^[ \t]+/, "", nom); sub(/:[ \t]*$/, "", nom); next }
        nom == "" { next }
        /^[ \t]*Vendor ID:/ { vid = hex($0) }
        /^[ \t]*Product ID:/ { pid = hex($0) }
        /^[ \t]*Version:/ { ver = valeur($0) }
        /^[ \t]*Manufacturer:/ { fab = valeur($0) }
        /^[ \t]*Speed:/ { vit = valeur($0) }
        /^[ \t]*Serial Number:/ { ser = valeur($0) }
        END { vider() }
    '
}

# Les imprimantes USB de HP que CUPS voit, avec leur identifiant IEEE 1284 : `lpinfo -l -v --include-schemes usb` (le sondage ne
# touche que l'USB). Une ligne « uri<TAB>info<TAB>make-and-model<TAB>device-id » par imprimante HP ; les autres marques ne sont pas
# rapportées. Sur macOS la politique de cupsd (CUPS-Get-Devices) peut exiger les droits d'administrateur : le code de sortie de lpinfo
# est alors celui de cette fonction (non nul), et le rapport dit de relancer avec sudo.
lpinfo_hp() {
    local sortie
    dispo lpinfo || return 127
    sortie=$(lpinfo -l -v --include-schemes usb 2> /dev/null) || return 1
    printf '%s\n' "$sortie" | LC_ALL=C awk '
        function vider(    c) {
            c = tolower(uri " " mm " " id)
            if (uri != "" && (tolower(uri) ~ /^usb:\/\/(hp|hewlett)/ || c ~ /(mfg|manufacturer):(hp|hewlett)/)) print uri "\037" info "\037" mm "\037" id
            uri = ""; info = ""; mm = ""; id = ""
        }
        function valeur(s,    v) { v = s; sub(/^[^=]*=[ \t]*/, "", v); sub(/[ \t]+$/, "", v); return v }
        /^Device:[ \t]*uri[ \t]*=/ { vider(); uri = valeur($0); next }
        /^[ \t]+info[ \t]*=/ { info = valeur($0); next }
        /^[ \t]+make-and-model[ \t]*=/ { mm = valeur($0); next }
        /^[ \t]+device-id[ \t]*=/ { id = valeur($0); next }
        END { vider() }
    '
}

# Un champ d'un identifiant IEEE 1284 (« MFG:HP;MDL:LaserJet Pro M12w;CMD:ACL,FLT;… »), sous l'une OU l'autre de ses écritures
# (MFG ou MANUFACTURER, MDL ou MODEL, CMD ou COMMAND SET). Vide s'il manque.
champ_1284() { # champ_1284 IDENTIFIANT CLE1 CLE2
    printf '%s' "$1" | tr ';' '\n' | sed -n -E "s/^($2|$3):[[:space:]]*//p" | head -1
}

# Le numéro de série (SN: ou SERN: ou SERIALNUMBER:) d'un identifiant IEEE 1284, vide s'il n'en porte pas.
serie_1284() { printf '%s' "$1" | tr ';' '\n' | sed -n -E 's/^(SN|SERN|SERIAL|SERIALNUMBER|SERIAL NUMBER|sn|sern|serial|serialnumber):[[:space:]]*//p' | head -1; }

# Le dernier travail TERMINÉ d'une file, par `lpstat -W completed -o FILE -l`, SANS nom de propriétaire ni de document. Liste blanche : de
# la ligne d'un travail on ne garde que son identifiant, sa taille et sa date ; des lignes qui suivent, seulement Status:, Alerts: et
# Reason:. Le travail choisi est celui dont le numéro est le plus grand (lpstat ne garantit pas l'ordre). Code 1 : lpstat a échoué.
dernier_travail() { # dernier_travail FILE
    local sortie
    sortie=$(lpstat -W completed -o "$1" -l 2> /dev/null) || return 1
    printf '%s\n' "$sortie" | LC_ALL=C awk '
        /^[^ \t][^ \t]*-[0-9][0-9]*[ \t]/ {
            n = $1; sub(/^.*-/, "", n); n += 0
            cur = n
            if (!a) { a = 1; best = n } else if (n > best) best = n
            d = ""; for (i = 4; i <= NF; i++) d = d (i > 4 ? " " : "") $i
            gsub(/[^A-Za-z0-9 :.,+\/-]/, "", d); d = substr(d, 1, 48)
            tete[n] = $1 "  " $3 " octets  " d
            next
        }
        /^[ \t]+(Status|Alerts|Reason):/ && a {
            l = $0; sub(/^[ \t]+/, "", l); l = substr(l, 1, 200)
            corps[cur] = corps[cur] l "\n"
            next
        }
        END { if (a) { print tete[best]; printf "%s", corps[best] } }
    '
}

# Les numéros des travaux d'une file (terminés ou non), un par ligne, le plus récent en dernier : pour retrouver SES lignes du journal.
numeros_de_travaux() { # numeros_de_travaux FILE
    lpstat -W all -o "$1" 2> /dev/null | sed -n -E "s/^$1-([0-9]+)[[:space:]].*/\1/p" | sort -n | tail -3
}

# Les lignes du journal CUPS (error_log) qui concernent NOTRE filtre : celles qui le nomment, et celles des derniers travaux de NOS files
# (« [Job N] … » : c'est là que cupsd range ce que le filtre écrit sur stderr). Au plus 60 lignes, les plus récentes. Les lignes qui portent
# un titre de document (title, job-name, document-name, argv[…]) sont RETIRÉES, pas masquées : un titre n'a pas de forme à reconnaître.
# Rend 0 et écrit les lignes (ou rien) si le journal est lisible, 1 sinon.
journal_du_filtre() { # journal_du_filtre [compter] : sans argument les lignes gardées, avec « compter » le NOMBRE de lignes retirées
    local motifs n f titres='title|job-name|document-name|argv\['
    [ -r "$JOURNAL_CUPS" ] && [ -f "$JOURNAL_CUPS" ] || return 1
    motifs="rastertom12w|$(mdls_connus | tr '\n' '|' | sed 's/|$//')|$(mdls_connus | tr '\n' '|' | sed 's/|$//' | tr '[:upper:]' '[:lower:]')"
    for f in "$FILE" "$HP"; do
        file_existe "$f" || continue
        for n in $(numeros_de_travaux "$f"); do motifs="$motifs|\\[Job $n\\]"; done
    done
    if [ "${1:-}" = compter ]; then
        LC_ALL=C grep -a -E "$motifs" "$JOURNAL_CUPS" 2> /dev/null | tail -n 60 | LC_ALL=C grep -a -c -i -E "$titres"
    else
        LC_ALL=C grep -a -E "$motifs" "$JOURNAL_CUPS" 2> /dev/null | tail -n 60 | LC_ALL=C grep -a -v -i -E "$titres" | cut -c1-400
    fi
    return 0
}

# Les noms de cette machine, un par ligne, que le masque doit remplacer : hostname, scutil (ComputerName, LocalHostName, HostName) et
# leurs formes sans domaine et en minuscules. Rien de moins de 4 caractères (« Mac » couvrirait des mots ordinaires) ni « localhost ».
noms_de_machine() {
    local n court
    {
        dispo hostname && { hostname 2> /dev/null; hostname -s 2> /dev/null; }
        uname -n 2> /dev/null
        if dispo scutil; then
            scutil --get ComputerName 2> /dev/null
            scutil --get LocalHostName 2> /dev/null
            scutil --get HostName 2> /dev/null
        fi
    } | while IFS= read -r n; do
        [ -n "$n" ] || continue
        court=${n%%.*}
        printf '%s\n%s\n%s\n%s\n' "$n" "$court" "$(printf '%s' "$n" | LC_ALL=C tr '[:upper:]' '[:lower:]')" "$(printf '%s' "$court" | LC_ALL=C tr '[:upper:]' '[:lower:]')"
    done | while IFS= read -r n; do
        [ "${#n}" -ge 4 ] || continue
        case "$n" in localhost | localhost.localdomain | LOCALHOST | localdomain) continue ;; esac
        printf '%s\n' "$n"
    done | LC_ALL=C sort -u
}

# Une file : existence, à nous ou non, et les seuls champs choisis. $1 = nom, $2 = « neuve » ou « HP ».
rapporter_file() {
    local nom=$1 genre=$2 uri accepte etat raisons partagee travaux nb texte
    if ! file_existe "$nom"; then
        ligne "file $genre $nom" "absente"
        return 0
    fi
    ligne "file $genre $nom" "existe"
    if [ "$genre" = neuve ]; then
        if est_a_nous "$nom" "$DOSSIER"; then ligne "  à nous (PPD + filtre)" "oui"; else ligne "  à nous (PPD + filtre)" "NON (PPD sans « natif arm64 » ou filtre ailleurs que dans le dossier)"; fi
    fi
    uri=$(option_de "$nom" device-uri)
    ligne "  adresse (URI)" "${uri:-illisible}"
    accepte=$(option_de "$nom" printer-is-accepting-jobs)
    ligne "  accepte les travaux" "${accepte:-illisible}"
    etat=$(option_de "$nom" printer-state)
    ligne "  état (printer-state)" "$(etat_ipp "$etat")"
    raisons=$(option_de "$nom" printer-state-reasons)
    ligne "  raisons d'état" "${raisons:-illisible}"
    partagee=$(option_de "$nom" printer-is-shared)
    ligne "  partagée" "${partagee:-illisible}"
    # Le NOMBRE de travaux seulement : leur liste porte les noms de leurs propriétaires.
    if travaux=$(lpstat -o "$nom" 2> /dev/null); then
        nb=$(printf '%s\n' "$travaux" | grep -c .)
        ligne "  travaux en attente" "$nb"
    else
        ligne "  travaux en attente" "illisible (lpstat -o a échoué)"
    fi
    texte=$(lpstat -p "$nom" 2> /dev/null | head -3)
    ligne "  texte de lpstat -p" "(texte de CUPS, traduit, non analysé)"
    if [ -n "$texte" ]; then
        printf '%s\n' "$texte" | while IFS= read -r l; do suite "$l"; done
    else
        suite "(rien)"
    fi
}

# La valeur (entre guillemets) d'une clé de PPD « *Clé: "valeur" », vide si absente. CR de fin de ligne retiré.
ppd_valeur() { # ppd_valeur FICHIER CLE
    tr -d '\r' < "$1" 2> /dev/null | sed -n -E "s/^\*$2:[[:space:]]*\"(.*)\"[[:space:]]*$/\1/p" | head -1
}

# Les files dont le PPD est de HP ou à nous, avec ce que chaque PPD dit de lui : nom de la file, NickName (qui porte la version du PPD),
# FileVersion, filtre raster et s'il est là, identifiant IEEE 1284 déclaré, somme du PPD. Les PPD des autres files (une imprimante de
# la maison, du bureau) ne sont que COMPTÉS : leur nom est une donnée personnelle qui n'aide pas à corriger ce pilote.
section_ppd() {
    local p nom genre fab modele nick ver filtre id sha autres=0 nb=0
    printf '\n-- files CUPS et PPD (HP et nôtres ; les autres ne sont que comptées) --\n'
    if [ ! -d "$PPD_DIR" ] || [ ! -r "$PPD_DIR" ]; then
        ligne "PPD" "$PPD_DIR illisible sans sudo : ls -l $PPD_DIR (avec sudo) pour les voir"
        return 0
    fi
    for p in "$PPD_DIR"/*.ppd; do
        [ -e "$p" ] || continue
        nom=${p##*/}
        nom=${nom%.ppd}
        fab=$(ppd_valeur "$p" Manufacturer)
        modele=$(ppd_valeur "$p" ModelName)
        nick=$(ppd_valeur "$p" NickName)
        if grep -Fq '(natif arm64)' "$p" 2> /dev/null; then
            genre="à nous (natif arm64)"
        elif printf '%s %s %s' "$fab" "$modele" "$nick" | grep -qi -E '(^|[^[:alnum:]])(hp|hewlett)'; then
            genre="HP (pas à nous)"
        else
            autres=$((autres + 1))
            continue
        fi
        nb=$((nb + 1))
        ligne "file (PPD) $nom" "$genre"
        ligne "  NickName" "${nick:-illisible}"
        ver=$(ppd_valeur "$p" FileVersion)
        ligne "  version du PPD (FileVersion)" "${ver:-non annoncée}"
        filtre=$(filtre_raster_du_ppd "$p")
        if [ -z "$filtre" ]; then
            ligne "  filtre raster" "aucun (*cupsFilter de type raster absent)"
        elif [ -x "$filtre" ]; then
            ligne "  filtre raster" "$filtre (présent, exécutable)"
        else
            ligne "  filtre raster" "$filtre (ABSENT ou non exécutable)"
        fi
        id=$(ppd_valeur "$p" 1284DeviceID)
        ligne "  1284DeviceID du PPD" "${id:-non annoncé}"
        sha=$(somme_sha256 "$p")
        ligne "  sha256 du PPD" "${sha:-illisible}"
    done
    [ "$nb" -gt 0 ] || ligne "files HP ou à nous" "aucune (aucun PPD HP ni « natif arm64 » dans $PPD_DIR)"
    ligne "autres files (non détaillées)" "$autres"
}

# L'imprimante telle que le système la voit : VID:PID par system_profiler (filtré sur HP) et identifiant IEEE 1284 par lpinfo. Les
# numéros de série lus ici n'existent que pour le masque ; le rapport ne les écrit jamais lui-même (sauf dans l'URI et l'identifiant
# bruts de CUPS, qui le masque remplace).
section_imprimante() {
    local sp rc_sp lpi rc_lp nom vid pid ver fab vit uri info mm id v
    printf "\n-- imprimante : USB (system_profiler) et identifiant IEEE 1284 (lpinfo) --\n"
    sp=$SP_DONNEES
    rc_sp=$SP_RC
    if [ "$rc_sp" -ne 0 ]; then
        ligne "system_profiler (USB, HP)" "indéterminé (system_profiler absent ou en échec)"
    elif [ -z "$sp" ]; then
        ligne "system_profiler (USB, HP)" "aucun périphérique HP vu sur l'USB (branchée ? allumée ?)"
    else
        while IFS='|' read -r nom vid pid ver fab vit _; do
            ligne "périphérique USB HP" "$nom"
            ligne "  VID:PID" "${vid:-?}:${pid:-?}"
            ligne "  version ; fabricant ; vitesse" "${ver:-?} ; ${fab:-?} ; ${vit:-?}"
        done << FIN
$sp
FIN
    fi
    lpi=$LP_DONNEES
    rc_lp=$LP_RC
    if [ "$rc_lp" -eq 127 ]; then
        ligne "lpinfo -l -v (USB)" "lpinfo absent"
    elif [ "$rc_lp" -ne 0 ]; then
        ligne "lpinfo -l -v (USB)" "refusé ou en échec sans sudo : l'identifiant IEEE 1284 manque"
        suite "Pour l'ajouter / to add it : relance la MÊME commande précédée de sudo (le script reste en lecture seule)."
    elif [ -z "$lpi" ]; then
        ligne "lpinfo -l -v (USB)" "aucune imprimante HP vue par CUPS sur l'USB"
    else
        while IFS=$'\037' read -r uri info mm id; do
            ligne "imprimante vue par CUPS" "${info:-${mm:-?}}"
            ligne "  adresse (URI)" "$uri"
            ligne "  modèle annoncé" "${mm:-non annoncé}"
            if [ -z "$id" ]; then
                ligne "  identifiant IEEE 1284" "non annoncé par l'imprimante"
                continue
            fi
            v=$(champ_1284 "$id" MFG MANUFACTURER)
            ligne "  IEEE 1284 MFG" "${v:-absent}"
            v=$(champ_1284 "$id" MDL MODEL)
            ligne "  IEEE 1284 MDL" "${v:-absent}"
            v=$(champ_1284 "$id" CMD 'COMMAND SET')
            ligne "  IEEE 1284 CMD" "${v:-absent}"
            ligne "  IEEE 1284 (brut)" "$id"
        done << FIN
$lpi
FIN
    fi
}

section_dernier_travail() {
    local f t rc l vu=0
    printf '\n-- dernier travail terminé (lpstat -W completed -l ; ni propriétaire ni titre de document) --\n'
    for f in "$FILE" "$HP"; do
        file_existe "$f" || continue
        vu=1
        t=$(dernier_travail "$f")
        rc=$?
        if [ "$rc" -ne 0 ]; then
            ligne "file $f" "illisible (lpstat -W completed a échoué)"
        elif [ -z "$t" ]; then
            ligne "file $f" "aucun travail terminé que CUPS ait gardé"
        else
            ligne "file $f" "$(printf '%s\n' "$t" | head -1)"
            printf '%s\n' "$t" | sed 1d | while IFS= read -r l; do suite "$l"; done
        fi
    done
    [ "$vu" = 1 ] || ligne "travail" "aucune file à interroger (ni la neuve ni celle de HP)"
}

section_journal() {
    local lignes n
    printf '\n-- journal CUPS (lignes de notre filtre et de nos derniers travaux) --\n'
    if ! lignes=$(journal_du_filtre); then
        ligne "journal" "$JOURNAL_CUPS illisible sans sudo"
        suite "Pour l'obtenir / to get it : sudo grep -a -i -E 'm12w|rastertom12w' $JOURNAL_CUPS | tail -n 60"
        suite "(relire avant de coller : le journal peut citer des noms de documents)"
        return 0
    fi
    n=$(journal_du_filtre compter)
    if [ -z "$lignes" ]; then
        ligne "journal" "aucune ligne qui nomme notre filtre ou nos travaux dans $JOURNAL_CUPS"
        suite "(niveau de journal par défaut : cupsd n'écrit que les avertissements et les erreurs ; \`cupsctl --debug-logging\` en dit plus)"
    else
        ligne "journal" "$(printf '%s\n' "$lignes" | grep -c .) ligne(s), les plus récentes ; ${n:-0} retirée(s) par prudence (titre de document)"
        printf '%s\n' "$lignes" | while IFS= read -r l; do printf '  %s\n' "$l"; done
    fi
}

# Ce que la capture a donné : les variables CAP_* sont posées par capturer_le_filtre (région d'écriture, plus bas).
section_capture() {
    local l
    [ "$CAPTURE" = 1 ] || return 0
    printf '\n-- capture : le filtre sur une mire, sans imprimante --\n'
    ligne "capture" "$CAP_ETAT"
    [ -z "$CAP_FICHIER" ] || ligne "  fichier à joindre au ticket" "$CAP_FICHIER"
    [ -z "$CAP_TAILLE" ] || ligne "  flux produit (octets)" "$CAP_TAILLE"
    [ -z "$CAP_SHA" ] || ligne "  sha256 du flux" "$CAP_SHA"
    [ -z "$CAP_CODE" ] || ligne "  code de sortie du filtre" "$CAP_CODE"
    [ -z "$CAP_PJL" ] || ligne "  préambule PJL ZJS" "$CAP_PJL"
    if [ -n "$CAP_ERR" ]; then
        ligne "  messages du filtre (stderr)" "(premières lignes)"
        printf '%s\n' "$CAP_ERR" | while IFS= read -r l; do suite "$l"; done
    fi
}

# ---- Rapport : tout est écrit sur la sortie standard, puis passe UNE fois par le masque --------------------------------------
rapport() {
    local v marque_ok bin sha sha_note rc sig quar raison fichier_type
    local urifile urihp serie_file serie_hp usb rc_usb nb_usb s_usb comparaison

    ligne "diagnostic" "pilote-hp-m12w, format 2 (rien n'est imprimé)"
    if [ "$CAPTURE" = 1 ] || [ "$FICHIER" = 1 ]; then
        ligne "écriture demandée" "$([ "$CAPTURE" = 1 ] && printf -- '--capture ')$([ "$FICHIER" = 1 ] && printf -- '--fichier')"
    else
        ligne "écriture demandée" "aucune (lecture seule)"
    fi
    if [ "$MASQUE" = 1 ]; then
        ligne "masque" "actif (numéro de série, nom d'utilisateur, nom de la machine, chemins personnels ; --complet pour tout voir)"
    else
        ligne "masque" "DÉSACTIVÉ (--complet)"
    fi
    ligne "date (UTC)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    if dispo sw_vers; then
        v=$(sw_vers -buildVersion 2> /dev/null)
        ligne "système" "macOS $(sw_vers -productVersion 2> /dev/null)${v:+ (build $v)} ($(uname -m 2> /dev/null))"
    else
        ligne "système" "$(uname -s 2> /dev/null) $(uname -m 2> /dev/null) (sw_vers absent : pas macOS)"
    fi
    v=
    dispo sysctl && v=$(sysctl -n machdep.cpu.brand_string 2> /dev/null)
    ligne "puce" "${v:-illisible (sysctl machdep.cpu.brand_string)}"
    v=
    dispo sysctl && v=$(sysctl -n hw.model 2> /dev/null)
    ligne "modèle de Mac" "${v:-illisible (sysctl hw.model)}"
    if [ -e "$ROSETTA_RUNTIME" ]; then
        ligne "Rosetta" "présent (le runtime x86_64 est installé)"
    else
        ligne "Rosetta" "absent (pas de runtime x86_64 : le filtre natif n'en a pas besoin, l'ancien filtre HP si)"
    fi
    if dispo pkgutil && v=$(pkgutil --pkg-info fr.ateliersam.m12w-cups 2> /dev/null) && [ -n "$v" ]; then
        ligne "paquet .pkg" "installé : version $(printf '%s\n' "$v" | sed -n 's/^version: //p' | head -1), le $(printf '%s\n' "$v" | sed -n 's/^install-time: //p' | head -1) (epoch)"
    else
        ligne "paquet .pkg" "aucun reçu (installation depuis les sources, ou pas encore faite)"
    fi

    printf '\n-- modèle --\n'
    ligne "modèle" "$MDL (${SOURCE_MDL})"
    if [ "$(modele_champ "$MDL" 7)" = tested ]; then
        ligne "état du modèle" "testé (recto simple vérifié sur papier)"
    else
        ligne "état du modèle" "untested model : le filtre est le même que celui de la M12w, mais personne ne l'a encore essayé sur une $MDL ; ton rapport (même « ça marche ») nous aide"
    fi
    usb_attendu=$(modele_champ "$MDL" 4)
    [ "$usb_attendu" != - ] || usb_attendu="identifiant USB non établi : le modèle se reconnaît à son nom"
    ligne "PPD attendu" "$(ppd_systeme_de "$MDL") (USB $usb_attendu)"

    printf '\n-- installation --\n'
    bin=$DOSSIER/rastertom12w
    if [ -L "$DOSSIER" ]; then
        ligne "dossier" "$DOSSIER (LIEN SYMBOLIQUE)"
    elif [ -d "$DOSSIER" ]; then
        ligne "dossier" "$DOSSIER (présent)"
        ligne "  propriétaire:groupe mode" "$(droits_de "$DOSSIER" || echo illisible)"
    else
        ligne "dossier" "$DOSSIER (absent : rien d'installé ici)"
    fi
    if [ -e "$DOSSIER" ] || [ -L "$DOSSIER" ]; then
        if raison=$(raison_dossier_douteux "$DOSSIER"); then
            ligne "  contrôle du dossier" "DOUTEUX : $raison (install.sh et uninstall.sh le refuseraient)"
        else
            ligne "  contrôle du dossier" "sain au sens de install.sh (propriétaire, groupe, mode 755, liens)"
        fi
    fi
    if dossier_a_nous "$DOSSIER"; then
        v=$(cle_du_marqueur "$DOSSIER" format)
        [ -n "$v" ] || v="non noté : marqueur d'une installation d'avant la version 2"
        ligne "marqueur" "présent (format $v)"
        v=$(cle_du_marqueur "$DOSSIER" version)
        # (le défaut est dans une variable : bash 3.2 lit une apostrophe dans un ${…:-…} entre guillemets comme un guillemet simple)
        [ -n "$v" ] || v="non notée (installation d'avant la version 2 du marqueur)"
        ligne "version installée" "$v"
        ligne "installée le" "$(cle_du_marqueur "$DOSSIER" installe)"
        ligne "  file notée" "$(cle_du_marqueur "$DOSSIER" file)"
    else
        ligne "marqueur" "absent (pas à nous, ou rien d'installé)"
    fi
    if [ -z "$racine" ]; then
        ligne "version de ce dépôt" "sans objet (script téléchargé seul, lancé hors d'un dépôt ; bibliothèque : celle de l'installation)"
    elif [ -r "$racine/VERSION" ]; then
        ligne "version de ce dépôt" "$(version_de "$racine")"
    else
        ligne "version de ce dépôt" "inconnue (pas de fichier VERSION ; git n'est pas lu pour ne rien écrire)"
    fi

    printf '\n-- binaire --\n'
    if [ -f "$bin" ]; then
        ligne "binaire" "$bin (présent)"
        ligne "  propriétaire:groupe mode" "$(droits_de "$bin" || echo illisible)"
        fichier_type=$(file -b "$bin" 2> /dev/null | head -1)
        ligne "  type (file -b)" "${fichier_type:-illisible}"
        sha=$(somme_sha256 "$bin")
        ligne "  sha256" "${sha:-illisible}"
        marque_ok=$(cle_du_marqueur "$DOSSIER" binaire-sha256)
        if [ -z "$marque_ok" ]; then
            sha_note="non noté dans le marqueur"
        elif [ -z "$sha" ]; then
            sha_note="non comparable (somme illisible)"
        elif [ "$sha" = "$marque_ok" ]; then
            sha_note="identique à celle de l'installation"
        else
            sha_note="DIFFÉRENTE de celle de l'installation ($marque_ok) : le binaire a changé depuis"
        fi
        ligne "  somme notée à l'installation" "$sha_note"
        # `codesign -dv` ÉCRIT sur la sortie d'erreur ; il ne vérifie rien et ne modifie rien. Le nom du signataire est un nom de
        # personne si la signature est celle d'un développeur : masqué par le filtre (Authority).
        if dispo codesign; then
            sig=$(codesign -dv "$bin" 2>&1)
            rc=$?
            ligne "signature (codesign -dv)" "code $rc"
            if [ -n "$sig" ]; then
                printf '%s\n' "$sig" | while IFS= read -r l; do suite "$l"; done
            fi
        else
            ligne "signature (codesign -dv)" "codesign absent (pas macOS)"
        fi
        if dispo xattr; then
            if quar=$(xattr -p com.apple.quarantine "$bin" 2> /dev/null); then
                ligne "quarantaine" "com.apple.quarantine = $quar"
            else
                ligne "quarantaine" "absente (aucun attribut com.apple.quarantine)"
            fi
        else
            ligne "quarantaine" "xattr absent (pas macOS)"
        fi
    else
        ligne "binaire" "$bin (absent)"
    fi

    section_ppd

    printf '\n-- files d'"'"'impression --\n'
    rapporter_file "$FILE" neuve
    rapporter_file "$HP" HP

    printf '\n-- USB --\n'
    urifile=""
    file_existe "$FILE" && urifile=$(option_de "$FILE" device-uri)
    urihp=""
    file_existe "$HP" && urihp=$(option_de "$HP" device-uri)
    serie_file=$(serie_de_uri "$urifile")
    serie_hp=$(serie_de_uri "$urihp")
    usb=$USB_MODELES
    rc_usb=$USB_RC
    if [ "$rc_usb" -ne 0 ]; then
        ligne "imprimante branchée (ioreg)" "indéterminé (ioreg absent ou en échec)"
    else
        nb_usb=0
        [ -z "$usb" ] || nb_usb=$(printf '%s\n' "$usb" | grep -c .)
        if [ "$nb_usb" -eq 0 ]; then
            ligne "imprimante branchée (ioreg)" "non (aucun des $(mdls_connus | wc -l | tr -d ' ') modèles pris en charge n'est vu sur l'USB ; liste : docs/INSTALL.md)"
        else
            ligne "imprimante branchée (ioreg)" "oui ($nb_usb)"
            while IFS= read -r s_usb; do
                ligne "  modèle vu sur l'USB" "${s_usb%%:*}"
                s_usb=${s_usb#*:}
                ligne "  numéro de série USB" "${s_usb:-aucun annoncé}"
                if [ -z "$urifile" ] && [ -z "$urihp" ]; then
                    comparaison="rien à comparer (ni file neuve ni file HP)"
                elif [ -z "$s_usb" ]; then
                    comparaison="non comparable (l'imprimante n'annonce pas de numéro de série)"
                else
                    comparaison=
                    if [ -n "$urifile" ]; then
                        if [ "$serie_file" = "$s_usb" ]; then comparaison="la file neuve vise CETTE imprimante"; else comparaison="la file neuve ne porte pas ce numéro (autre imprimante, adresse d'attente, ou forme différente)"; fi
                    fi
                    if [ -n "$urihp" ]; then
                        if [ "$serie_hp" = "$s_usb" ]; then comparaison="$comparaison${comparaison:+ ; }la file HP vise CETTE imprimante"; else comparaison="$comparaison${comparaison:+ ; }la file HP ne porte pas ce numéro"; fi
                    fi
                fi
                ligne "  comparaison avec les files" "$comparaison"
            done << FIN
$usb
FIN
        fi
    fi
    section_imprimante
    section_dernier_travail
    section_journal
    section_capture
    printf '\n-- fin du diagnostic --\n'
}

# ---- Masque ---------------------------------------------------------------------------------------------------------------------
# Un littéral rendu inoffensif dans une expression régulière étendue de sed (et dans le s/…/…/ : « / » compris).
echappe_ere() { printf '%s' "$1" | sed -e 's/[][\\.*^$+?(){}|]/\\&/g' -e 's#/#\\/#g'; }

# Filtre : le rapport sur l'entrée standard, le même rapport masqué sur la sortie standard. LC_ALL=C : un octet invalide dans une
# valeur lue (attribut étendu, nom de périphérique) ne doit pas faire échouer sed et laisser passer le texte non filtré.
masquer() {
    local serie nom home proprietaires args=() lu machine f
    # Chemins personnels. $HOME seulement s'il désigne un vrai dossier (HOME=/ ferait tout remplacer).
    home=${HOME:-}
    while [ "${#home}" -gt 1 ] && [ "${home%/}" != "$home" ]; do home=${home%/}; done
    case "$home" in
        /?*) args+=(-e "s/$(echappe_ere "$home")/~/g") ;;
    esac
    args+=(-e 's#/Users/[^/[:space:]]+#~#g' -e 's#/home/[^/[:space:]]+#~#g')
    # Nom de la machine : littéral, où qu'il s'écrive (adresses, journal, noms de fichier). Avant les noms d'utilisateur : un nom de
    # machine « prénom-MacBook-Pro » contient souvent le nom d'utilisateur, qui n'est masqué que comme mot entier.
    while IFS= read -r machine; do
        [ -n "$machine" ] || continue
        args+=(-e "s/$(echappe_ere "$machine")/<machine>/g")
    done << FIN
$(noms_de_machine)
FIN
    # Numéro de série : sa forme dans une URI, sa forme dans un identifiant IEEE 1284 (SN: ou SERN:), puis chaque valeur rencontrée
    # (adresses des files, registre USB, system_profiler, lpinfo) partout où elle s'écrit, sauf sur les lignes de somme (une suite
    # hexadécimale n'est pas un numéro de série).
    args+=(-e "s/serial=[^&[:space:]'\"]*/serial=<série masquée>/g")
    args+=(-e 's/(^|[^[:alnum:]])(SN|SERN|SERIAL|SERIALNUMBER|sn|sern|serial|serialnumber):[^;]*/\1\2:<série masquée>/g')
    while IFS= read -r serie; do
        [ "${#serie}" -ge 4 ] || continue
        args+=(-e "/sha256/!s/$(echappe_ere "$serie")/<série masquée>/g")
    done << FIN
$(file_existe "$FILE" && serie_de_uri "$(option_de "$FILE" device-uri)")
$(file_existe "$HP" && serie_de_uri "$(option_de "$HP" device-uri)")
$(series_usb)
$(series_profiler)
$(series_lpinfo)
FIN
    # Noms d'utilisateur : celui qui lance, celui qui a lancé sudo, et tout propriétaire de fichier que le rapport affiche.
    proprietaires=$(for f in "$DOSSIER" "$DOSSIER/rastertom12w" "$DOSSIER/$MARQUEUR"; do droits_de "$f" 2> /dev/null | cut -d: -f1; done)
    while IFS= read -r nom; do
        case "$nom" in '' | root) continue ;; esac
        [ "${#nom}" -ge 2 ] || continue
        lu=$(echappe_ere "$nom")
        # Mot entier ; deux passages parce qu'un séparateur partagé par deux occurrences voisines ne sert qu'à la première.
        args+=(-e "s/(^|[^[:alnum:]_])$lu([^[:alnum:]_]|\$)/\1<utilisateur>\2/g" -e "s/(^|[^[:alnum:]_])$lu([^[:alnum:]_]|\$)/\1<utilisateur>\2/g")
    done << FIN
${SUDO_USER:-}
${USER:-}
${LOGNAME:-}
$(id -un 2> /dev/null)
$proprietaires
FIN
    # Le nom d'un signataire (« Authority=Apple Development: Prénom Nom (ABCDE12345) ») : on garde le type, pas le nom.
    args+=(-e 's/^( *Authority=[^:]*:).*/\1 <nom masqué>/')
    LC_ALL=C sed -E "${args[@]}"
}

# >>> ÉCRITURE >>>
# Tout ce qui suit jusqu'à « <<< ÉCRITURE <<< » écrit un fichier ou le presse-papiers. Il n'est atteint QUE par --capture, --fichier ou
# --copier ; sans eux, le script ne crée rien (tests/packaging/test_diagnostic.py le prouve par l'arbre avant/après, et lit le code
# HORS de cette région pour y interdire toute redirection vers un fichier, mktemp, tee, chmod…).

# Écrit sur la sortie standard les octets de valeurs décimales données : un format printf fait d'échappements octaux, donc l'octet 0 passe.
octets() {
    local f= n o
    for n in "$@"; do
        printf -v o '\\%03o' "$n"
        f=$f$o
    done
    # shellcheck disable=SC2059  # le format est fait d'échappements octaux calculés ici, jamais d'une donnée extérieure
    printf "$f"
}
u32() { octets $(($1 & 255)) $((($1 >> 8) & 255)) $((($1 >> 16) & 255)) $((($1 >> 24) & 255)); } # 4 octets, petit-boutiste (arm64)
zeros() { head -c "$1" /dev/zero; }

# La ligne de raster en cours de fabrication (format printf d'octets RLE) et sa largeur déjà couverte, puis le nombre de lignes écrites.
MIRE_LIGNE=
MIRE_X=0
MIRE_Y=0
mire_ligne() { MIRE_LIGNE=; MIRE_X=0; }
# px VALEUR N : N pixels gris de cette valeur, en segments de 128 au plus (RLE de CUPS : octet « répétitions - 1 », puis le pixel).
px() {
    local v=$1 n=$2 k o
    MIRE_X=$((MIRE_X + n))
    while [ "$n" -gt 0 ]; do
        k=$((n > 128 ? 128 : n))
        printf -v o '\\%03o\\%03o' $((k - 1)) "$v"
        MIRE_LIGNE=$MIRE_LIGNE$o
        n=$((n - k))
    done
}
# bande HAUTEUR : la ligne en cours, répétée HAUTEUR fois (groupes de 256 au plus : l'octet de répétition tient sur un octet).
bande() {
    local h=$1 r o
    [ "$MIRE_X" -eq 4758 ] || { echo "ERREUR: mire interne incohérente (ligne de $MIRE_X pixels au lieu de 4758)" >&2; return 70; }
    MIRE_Y=$((MIRE_Y + h))
    while [ "$h" -gt 0 ]; do
        r=$((h > 256 ? 256 : h))
        printf -v o '\\%03o' $((r - 1))
        # shellcheck disable=SC2059  # idem : échappements octaux calculés ici
        printf "$o$MIRE_LIGNE"
        h=$((h - r))
    done
}

# La MIRE : une page A4 grise 8 bits, 4758 x 6817 pixels, résolution 600 dpi, mode 600x400 (cupsCompression 401), c'est-à-dire ce que
# cgpdftoraster remet au filtre pour une page A4 avec notre PPD (docs/FORMAT-ZJS-M12W.md §5). Écrite sur la sortie standard, en
# raster CUPS « RaS2 » (lignes en RLE : quelques Ko au lieu de 32 Mo), petit-boutiste. FABRIQUÉE ICI, de zéro : aucun document de la
# personne n'y entre. Contenu : un cadre noir, 16 paliers de gris, des barres verticales de 1 à 64 pixels, des lignes horizontales de
# 1 à 8 pixels, quatre densités de gris : de quoi voir à l'œil et par décodage si le filtre déforme quelque chose.
mire() {
    local m=120 e=6 w=4758 h=6817 iw i t k reste
    iw=$((w - 2 * m - 2 * e))
    # signature « RaS2 » puis l'en-tête de 1796 octets (cups_page_header2_t) ; les décalages sont ceux de rust/m12w-core/src/raster.rs
    printf '2SaR'
    zeros 276; u32 600; u32 600       # HWResolution
    zeros 56; u32 1                   # NumCopies (340)
    zeros 8; u32 595; u32 842         # PageSize en points (352, 356)
    zeros 12; u32 "$w"; u32 "$h"      # cupsWidth (372), cupsHeight (376)
    u32 0; u32 8; u32 8; u32 "$w"     # cupsMediaType, cupsBitsPerColor, cupsBitsPerPixel, cupsBytesPerLine
    u32 0; u32 0; u32 401             # cupsColorOrder (chunky), cupsColorSpace (gris), cupsCompression (mode 600x400)
    zeros $((1796 - 408))
    MIRE_Y=0
    mire_ligne; px 255 "$w"; bande "$m" || return 70                                              # marge haute
    mire_ligne; px 255 "$m"; px 0 $((w - 2 * m)); px 255 "$m"; bande "$e" || return 70             # cadre, haut
    # une ligne du corps : marge, trait du cadre, contenu (les px d'après), trait du cadre, marge
    corps() { mire_ligne; px 255 "$m"; px 0 "$e"; }
    fin_corps() { px 0 "$e"; px 255 "$m"; }
    corps; px 255 "$iw"; fin_corps; bande 200 || return 70
    corps; for i in 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do px $((i * 17)) 281; done; px 255 $((iw - 16 * 281)); fin_corps; bande 400 || return 70
    corps; px 255 "$iw"; fin_corps; bande 100 || return 70
    corps
    reste=$iw
    for t in 1 2 3 4 6 8 12 16 24 32 48 64; do for k in 1 2 3 4 5 6 7 8; do px 0 "$t"; px 255 "$t"; reste=$((reste - 2 * t)); done; done
    px 255 "$reste"; fin_corps; bande 400 || return 70
    corps; px 255 "$iw"; fin_corps; bande 100 || return 70
    for t in 1 2 4 8; do
        for k in 1 2 3 4 5 6 7 8 9 10; do
            corps; px 0 "$iw"; fin_corps; bande "$t" || return 70
            corps; px 255 "$iw"; fin_corps; bande "$t" || return 70
        done
    done
    corps; px 255 "$iw"; fin_corps; bande 100 || return 70
    corps; px 0 900; px 64 900; px 128 900; px 191 900; px 230 $((iw - 3600)); fin_corps; bande 400 || return 70
    reste=$((h - MIRE_Y - e - m))
    [ "$reste" -ge 0 ] || { echo "ERREUR: mire interne : plus de lignes que la page" >&2; return 70; }
    corps; px 255 "$iw"; fin_corps; bande "$reste" || return 70                                    # le reste de la page, blanc
    mire_ligne; px 255 "$m"; px 0 $((w - 2 * m)); px 255 "$m"; bande "$e" || return 70             # cadre, bas
    mire_ligne; px 255 "$w"; bande "$m" || return 70                                              # marge basse
    [ "$MIRE_Y" -eq "$h" ] || { echo "ERREUR: mire interne : $MIRE_Y lignes écrites au lieu de $h" >&2; return 70; }
}

# Retire le dossier temporaire de la capture, seulement s'il porte le nom que mktemp a donné.
nettoyer_capture() {
    case "${CAP_TMP:-}" in
        */m12w-capture.??????) [ ! -d "$CAP_TMP" ] || rm -rf "$CAP_TMP" ;;
    esac
    CAP_TMP=
    [ -z "$AUTOTEST_PID" ] || arreter_autotest
}

# Lance le filtre installé, DIRECTEMENT, sur le raster de la mire, et garde ce qu'il écrit sur sa sortie standard : le flux ZjStream qu'il
# aurait envoyé à l'imprimante. Pas de cupsd, pas de backend, pas de descripteur 3, pas de DEVICE_URI : rien ne part vers une imprimante
# (ni vers quoi que ce soit : le filtre n'ouvre aucune connexion). Compte « diagnostic », titre « m12w-diagnostic-mire » : ce sont les
# seules valeurs personnelles-lookalike qui entrent dans le flux, et elles sont fixes. Borné à 120 s, comme l'auto-test d'install.sh.
# Résultat dans CAP_* (jamais d'échec bruyant : une capture ratée est une information du rapport).
CAP_TMP=
capturer_le_filtre() { # capturer_le_filtre DOSSIER_DE_SORTIE
    local sortie=$1 bin=$DOSSIER/rastertom12w ppd='' c q horodate dest code taille fin
    if [ "$(id -u)" = 0 ]; then
        CAP_ETAT="refusée : ne pas lancer --capture sous root ; relance sans sudo (le filtre doit tourner sous ton compte, jamais en root)"
        return 0
    fi
    if [ ! -f "$bin" ] || [ ! -x "$bin" ]; then
        CAP_ETAT="impossible : le filtre $bin est absent ou non exécutable (rien d'installé ?)"
        return 0
    fi
    # La quarantaine se lit AVANT de lancer le binaire (même garde que install.sh, code 78) : un filtre non notarisé qui la porte est
    # SUSPENDU par macOS, qui attend une réponse humaine. Ce script ne la retire jamais.
    if q=$(quarantaine_de "$bin"); then
        CAP_ETAT="refusée : $bin porte la quarantaine de macOS (com.apple.quarantine = $q) ; il serait suspendu au lancement (docs/INSTALL.md, « Gatekeeper et quarantaine »). Rien n'a été lancé."
        return 0
    fi
    for c in "$PPD_DIR/$FILE.ppd" "$PPD_SYSTEME_DIR/$PPD_SYSTEME_NOM" "${racine:+$racine/packaging/$(ppd_depot_de "$MDL")}"; do
        if [ -n "$c" ] && [ -r "$c" ]; then ppd=$c; break; fi
    done
    if [ -z "$ppd" ]; then
        CAP_ETAT="impossible : aucun PPD lisible (ni celui de la file, ni celui de Réglages Système, ni celui du dépôt)"
        return 0
    fi
    if [ ! -d "$sortie" ] || [ ! -w "$sortie" ]; then
        CAP_ETAT="impossible : $sortie n'est pas un dossier où tu peux écrire (donne-en un : --capture DOSSIER)"
        return 0
    fi
    horodate=$(date +%Y%m%d-%H%M%S)
    dest=$sortie/m12w-capture-$horodate-$$.zjs.gz
    if [ -e "$dest" ] || [ -L "$dest" ]; then
        CAP_ETAT="impossible : $dest existe déjà (rien n'est écrasé)"
        return 0
    fi
    CAP_TMP=$(mktemp -d "${TMPDIR:-/private/tmp}/m12w-capture.XXXXXX") || { CAP_TMP=; CAP_ETAT="impossible : mktemp a échoué"; return 0; }
    trap nettoyer_capture EXIT
    if ! mire > "$CAP_TMP/mire.ras"; then
        CAP_ETAT="échec interne : la mire n'a pas pu être fabriquée"
        nettoyer_capture
        return 0
    fi
    env -i PATH="$PATH" HOME="$CAP_TMP" TMPDIR="$CAP_TMP" PPD="$ppd" LC_ALL=C \
        "$bin" 1 diagnostic m12w-diagnostic-mire 1 "" "$CAP_TMP/mire.ras" > "$CAP_TMP/flux.zjs" 2> "$CAP_TMP/err.txt" < /dev/null &
    AUTOTEST_PID=$!
    fin=$((SECONDS + DELAI_CAPTURE + 1))
    while kill -0 "$AUTOTEST_PID" 2> /dev/null && [ "$SECONDS" -lt "$fin" ]; do pause_courte; done
    if kill -0 "$AUTOTEST_PID" 2> /dev/null; then
        disown "$AUTOTEST_PID" 2> /dev/null
        arreter_autotest
        AUTOTEST_PID=
        CAP_ETAT="arrêtée : le filtre n'a pas fini en $DELAI_CAPTURE s sur la mire (macOS attend peut-être une réponse humaine : invite de sécurité cachée ?)"
        nettoyer_capture
        return 0
    fi
    wait "$AUTOTEST_PID"
    code=$?
    AUTOTEST_PID=
    CAP_CODE=$code
    taille=$(wc -c < "$CAP_TMP/flux.zjs" | tr -d ' ')
    CAP_TAILLE=$taille
    CAP_SHA=$(somme_sha256 "$CAP_TMP/flux.zjs")
    if LC_ALL=C grep -a -q 'ENTER LANGUAGE=ZJS' "$CAP_TMP/flux.zjs" 2> /dev/null; then CAP_PJL="oui"; else CAP_PJL="NON (le flux ne commence pas comme du ZjStream)"; fi
    CAP_ERR=$(head -n 12 "$CAP_TMP/err.txt" 2> /dev/null | cut -c1-300)
    if [ "${taille:-0}" -gt 0 ]; then
        if (umask 077; gzip -n -c "$CAP_TMP/flux.zjs" > "$dest") 2> /dev/null; then
            CAP_FICHIER=$dest
        else
            CAP_FICHIER=
            CAP_ETAT="flux produit, mais $dest n'a pas pu être écrit"
        fi
    fi
    if [ -n "$CAP_FICHIER" ] && [ "$code" -eq 0 ]; then
        CAP_ETAT="réussie : le filtre a produit le flux de la mire, à joindre au ticket"
    elif [ -n "$CAP_FICHIER" ]; then
        CAP_ETAT="le filtre a échoué (code $code) mais a laissé un flux partiel, à joindre au ticket"
    elif [ -z "$CAP_ETAT" ]; then
        CAP_ETAT="le filtre n'a rien produit (code $code) : voir ses messages ci-dessous"
    fi
    nettoyer_capture
    return 0
}

# Écrit le bloc dans un fichier nouveau (jamais d'écrasement), lisible par son seul propriétaire.
ecrire_le_rapport() { # ecrire_le_rapport TEXTE
    local dest=$FICHIER_CHEMIN dossier_dest
    [ -n "$dest" ] || dest=${HOME:-.}/m12w-diagnostic-$(date +%Y%m%d-%H%M%S).md
    if [ -e "$dest" ] || [ -L "$dest" ]; then echo "ERREUR: $dest existe déjà : rien n'est écrasé (donne un autre nom : --fichier CHEMIN)" >&2; return 73; fi
    dossier_dest=$(dirname "$dest")
    if [ ! -d "$dossier_dest" ] || [ ! -w "$dossier_dest" ]; then echo "ERREUR: $dossier_dest n'est pas un dossier où écrire" >&2; return 74; fi
    if ! (umask 077; printf '%s\n' "$1" > "$dest"); then echo "ERREUR: écriture de $dest impossible" >&2; return 74; fi
    echo "Rapport écrit dans : $dest" >&2
}

copier_le_rapport() { # copier_le_rapport TEXTE
    if dispo pbcopy && printf '%s\n' "$1" | pbcopy 2> /dev/null; then
        echo "Rapport copié dans le presse-papiers (colle-le dans le champ « Diagnostic output »)." >&2
    else
        # Pas d'échec : le rapport est écrit sur la sortie standard, c'est lui le livrable ; la copie n'est qu'un confort.
        echo "AVERTISSEMENT: pbcopy absent ou en échec : rien n'a été copié (copie le bloc ci-dessus à la main)" >&2
    fi
}
# <<< ÉCRITURE <<<

# ---- Collecte, UNE fois (system_profiler met plusieurs secondes), puis le rapport ------------------------------------------------
SP_DONNEES=$(usb_hp_profiler)
SP_RC=$?
LP_DONNEES=$(lpinfo_hp)
LP_RC=$?
USB_MODELES=$(usb_modeles)
USB_RC=$?

# Le modèle : lu, jamais deviné en silence (le rapport dit d'où il vient).
MDL=
SOURCE_MDL=
if [ -n "$MODELE" ]; then
    MDL=$(modele_champ "$MODELE" 1) || echec 64 "--modele $MODELE : modèle inconnu (connus : $(mdls_connus | tr '\n' ' '))"
    SOURCE_MDL="imposé par --modele"
else
    vus=$(printf '%s\n' "$USB_MODELES" | sed 's/:.*//' | grep -v '^$' | sort -u)
    if [ -n "$vus" ] && [ "$(printf '%s\n' "$vus" | grep -c .)" -eq 1 ]; then
        MDL=$vus
        SOURCE_MDL="vu sur l'USB (ioreg)"
    elif [ -n "$vus" ]; then
        MDL=$MODELE_PAR_DEFAUT
        SOURCE_MDL="plusieurs modèles vus sur l'USB ($(printf '%s' "$vus" | tr '\n' ' ')) : $MODELE_PAR_DEFAUT par défaut, --modele MDL pour choisir"
    else
        trouves=
        nb=0
        # Avec --file ou --hp, les noms par défaut ne disent rien : on ne cherche pas de file.
        if [ "$HP_DONNE" = 0 ] && [ "$FILE_DONNE" = 0 ]; then
            for m in $(mdls_connus); do
                if file_existe "$(hp_defaut_de "$m")" || file_existe "$(file_defaut_de "$m")"; then trouves=$m; nb=$((nb + 1)); fi
            done
        fi
        if [ "$nb" -eq 1 ]; then
            MDL=$trouves
            SOURCE_MDL="la file « $(hp_defaut_de "$trouves") » ou « $(file_defaut_de "$trouves") » existe (aucune imprimante vue sur l'USB)"
        else
            MDL=$MODELE_PAR_DEFAUT
            SOURCE_MDL="aucune imprimante vue sur l'USB, aucune file reconnue : $MODELE_PAR_DEFAUT par défaut (--modele MDL pour un autre)"
        fi
    fi
fi
[ "$HP_DONNE" = 1 ] || HP=$(hp_defaut_de "$MDL")
[ "$FILE_DONNE" = 1 ] || FILE=$(file_defaut_de "$MDL")
PPD_SYSTEME_NOM=$(ppd_systeme_de "$MDL")

if [ "$CAPTURE" = 1 ]; then capturer_le_filtre "${CAPTURE_DOSSIER:-${HOME:-.}}"; fi

if [ "$MASQUE" = 0 ]; then
    echo "$AVERTISSEMENT_COMPLET"
    echo "$AVERTISSEMENT_COMPLET" >&2
    texte=$(rapport)
else
    texte=$(rapport | masquer)
fi
# Un bloc markdown prêt à coller : un <details> (replié dans le ticket) et un bloc de code. Une clôture de code dans le texte
# fermerait le bloc avant l'heure : elle devient des apostrophes.
cloture='```'
texte=$(printf '%s\n' "$texte" | sed "s/$cloture/'''/g")
bloc=$(printf '<details><summary>Diagnostic output (hp-laserjet-native-mac)</summary>\n\n%stext\n%s\n%s\n\n</details>' "$cloture" "$texte" "$cloture")
printf '%s\n' "$bloc"
statut=0
[ "$FICHIER" = 0 ] || ecrire_le_rapport "$bloc" || statut=$?
[ "$COPIER" = 0 ] || copier_le_rapport "$bloc" || statut=$?
exit "$statut"
