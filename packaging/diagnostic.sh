#!/bin/bash
# diagnostic.sh : ce que CETTE machine dit de l'installation du filtre natif, sous forme de texte à coller dans une issue.
#
#   packaging/diagnostic.sh [--complet] [--file NOM] [--dossier DIR] [--hp NOM]
#
# LECTURE SEULE. Il n'imprime rien (aucun lp, aucune commande qui modifie CUPS : tout passe par lpstat, lpoptions, ioreg, codesign -dv,
# xattr -p, shasum, file), n'écrit aucun fichier (pas même un temporaire : le rapport est tenu en mémoire) et ne demande pas sudo.
# Il ne lit pas git non plus : `git describe --dirty` rafraîchit l'index du dépôt, donc ÉCRIT. La version du dépôt vient du seul
# fichier VERSION, quand il existe.
#
# Ce qu'il rapporte : la version installée (marqueur) et celle du dépôt, le dossier d'installation et s'il est sain, la somme SHA-256
# du binaire (comparée à celle que l'installation a notée), sa signature (`codesign -dv`), son attribut de quarantaine, la file neuve
# et la file HP (existence, adresse, état, travaux en attente, texte de `lpstat -p`) et la présence de la M12w sur l'USB (`ioreg`,
# qui ne parle pas à l'imprimante : il lit le registre du système).
#
# MASQUE PAR DÉFAUT (revue R12) : les gens collent cette sortie dans une issue publique. Sont remplacés dans TOUT le rapport :
#   - le numéro de série de l'imprimante (le paramètre ?serial= de l'adresse de la file, et le numéro lu sur l'USB) ;
#   - le nom d'utilisateur (celui qui lance, SUDO_USER, et tout propriétaire de fichier rapporté) ;
#   - les chemins personnels : $HOME, /Users/<nom> et /home/<nom> deviennent « ~ » ;
#   - le nom du signataire d'une signature (`Authority=Apple Development: Prénom Nom (…)` : un nom de personne).
# Le rapport n'affiche que des champs choisis (liste blanche), jamais la sortie brute de `lpoptions` (qui porte le lieu et la
# description que l'utilisateur a saisis) ni la liste des travaux (qui porte les noms de leurs propriétaires). Le filtre de masque est
# un second filet, appliqué UNE fois sur tout le rapport.
# --complet désactive le masque ; un avertissement s'affiche alors sur la sortie standard ET sur la sortie d'erreur. Ne pas coller ça
# dans une issue publique.
#
# Limite connue du masque : un numéro de série de moins de 4 caractères n'est masqué que dans sa forme ?serial=… ; un nom
# d'utilisateur n'est masqué que comme mot entier (pas à l'intérieur d'un autre mot).
set -u

ici=$(cd "$(dirname "$0")" && pwd)
racine=$(cd "$ici/.." && pwd)
# shellcheck source=packaging/lib-m12w.sh
. "$ici/lib-m12w.sh" || { echo "ERREUR: bibliothèque $ici/lib-m12w.sh illisible" >&2; exit 70; }

HP=$HP_PAR_DEFAUT
FILE=$FILE_PAR_DEFAUT
DOSSIER=$DOSSIER_PAR_DEFAUT
MASQUE=1

usage() { sed -n '2,/^set -u/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --complet) MASQUE=0 ;;
        --file) [ $# -ge 2 ] || echec 64 "--file demande un nom"; FILE=$2; shift ;;
        --dossier) [ $# -ge 2 ] || echec 64 "--dossier demande un chemin"; DOSSIER=$2; shift ;;
        --hp) [ $# -ge 2 ] || echec 64 "--hp demande un nom"; HP=$2; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; echec 64 "argument inconnu : $1" ;;
    esac
    shift
done
valider_file "$FILE"
valider_file "$HP"
valider_dossier "$DOSSIER"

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

# Les M12w que le système voit sur l'USB : une ligne « M12w:numéro de série » par imprimante (numéro vide si elle n'en annonce pas : la
# ligne existe quand même, c'est ce qui distingue « sans numéro » de « absente »). Code 0 = ioreg a répondu (zéro ligne = aucune M12w
# branchée), 1 = ioreg absent ou en échec. Un périphérique est une M12w si son fabricant est HP
# (idVendor 1008 = 0x03F0) et que son nom de produit contient M12w ; la forme du registre (`+-o nom@id <class IOUSBHostDevice…>`, puis
# `"USB Product Name" = "…"`) a été mesurée le 06/11 sur ce Mac : M12w branchée, 1 imprimante vue, numéro de série identique à celui de
# l'adresse des deux files. Une M12w SANS numéro de série (ou sous un autre nom de produit) n'a pas été vue : cas couvert par les tests
# sur un registre simulé seulement.
usb_m12w() {
    local sortie
    dispo ioreg || return 1
    sortie=$(ioreg -p IOUSB -l -w0 2> /dev/null) || return 1
    printf '%s\n' "$sortie" | LC_ALL=C awk '
        function vider() {
            if (actif && vendeur == 1008 && tolower(produit) ~ /m12w/) print "M12w:" serie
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

# Les seuls numéros de série de usb_m12w, un par ligne (les imprimantes sans numéro n'en donnent aucun).
series_usb() { usb_m12w | sed -n 's/^M12w://p'; }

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

# ---- Rapport : tout est écrit sur la sortie standard, puis passe UNE fois par le masque --------------------------------------
rapport() {
    local v marque_ok bin sha sha_note rc sig quar raison fichier_type
    local urifile urihp serie_file serie_hp usb rc_usb nb_usb s_usb comparaison

    ligne "diagnostic" "pilote-hp-m12w (lecture seule : rien n'est imprimé ni écrit)"
    if [ "$MASQUE" = 1 ]; then
        ligne "masque" "actif (numéro de série, nom d'utilisateur, chemins personnels ; --complet pour tout voir)"
    else
        ligne "masque" "DÉSACTIVÉ (--complet)"
    fi
    ligne "date (UTC)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    if dispo sw_vers; then
        ligne "système" "macOS $(sw_vers -productVersion 2> /dev/null) ($(uname -m 2> /dev/null))"
    else
        ligne "système" "$(uname -s 2> /dev/null) $(uname -m 2> /dev/null) (sw_vers absent : pas macOS)"
    fi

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
    if [ -r "$racine/VERSION" ]; then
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
    usb=$(usb_m12w)
    rc_usb=$?
    if [ "$rc_usb" -ne 0 ]; then
        ligne "M12w branchée (ioreg)" "indéterminé (ioreg absent ou en échec)"
    else
        nb_usb=0
        [ -z "$usb" ] || nb_usb=$(printf '%s\n' "$usb" | grep -c '^M12w:')
        if [ "$nb_usb" -eq 0 ]; then
            ligne "M12w branchée (ioreg)" "non (aucune vue sur l'USB)"
        else
            ligne "M12w branchée (ioreg)" "oui ($nb_usb)"
            while IFS= read -r s_usb; do
                s_usb=${s_usb#M12w:}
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
    printf '\n-- fin du diagnostic --\n'
}

# ---- Masque ---------------------------------------------------------------------------------------------------------------------
# Un littéral rendu inoffensif dans une expression régulière étendue de sed (et dans le s/…/…/ : « / » compris).
echappe_ere() { printf '%s' "$1" | sed -e 's/[][\\.*^$+?(){}|]/\\&/g' -e 's#/#\\/#g'; }

# Filtre : le rapport sur l'entrée standard, le même rapport masqué sur la sortie standard. LC_ALL=C : un octet invalide dans une
# valeur lue (attribut étendu, nom de périphérique) ne doit pas faire échouer sed et laisser passer le texte non filtré.
masquer() {
    local serie nom home proprietaires args=() lu
    # Chemins personnels. $HOME seulement s'il désigne un vrai dossier (HOME=/ ferait tout remplacer).
    home=${HOME:-}
    while [ "${#home}" -gt 1 ] && [ "${home%/}" != "$home" ]; do home=${home%/}; done
    case "$home" in
        /?*) args+=(-e "s/$(echappe_ere "$home")/~/g") ;;
    esac
    args+=(-e 's#/Users/[^/[:space:]]+#~#g' -e 's#/home/[^/[:space:]]+#~#g')
    # Numéro de série : sa forme dans une URI, puis chaque valeur rencontrée (adresses des files, registre USB) partout où elle
    # s'écrit, sauf sur les lignes de somme (une suite hexadécimale n'est pas un numéro de série).
    args+=(-e "s/serial=[^&[:space:]'\"]*/serial=<série masquée>/g")
    while IFS= read -r serie; do
        [ "${#serie}" -ge 4 ] || continue
        args+=(-e "/sha256/!s/$(echappe_ere "$serie")/<série masquée>/g")
    done << FIN
$(file_existe "$FILE" && serie_de_uri "$(option_de "$FILE" device-uri)")
$(file_existe "$HP" && serie_de_uri "$(option_de "$HP" device-uri)")
$(series_usb)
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

if [ "$MASQUE" = 0 ]; then
    echo "$AVERTISSEMENT_COMPLET"
    echo "$AVERTISSEMENT_COMPLET" >&2
    rapport
else
    rapport | masquer
fi
exit 0
