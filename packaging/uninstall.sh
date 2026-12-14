#!/bin/bash
# uninstall.sh : retire la file et le filtre posés par install.sh, et RIEN d'autre.
#
#   sudo packaging/uninstall.sh [--a-blanc] [--file NOM] [--dossier DIR] [--hp NOM]
#   sudo /Library/Printers/pilote-hp-m12w/uninstall.sh                       (la copie posée par install.sh : sans le dépôt)
#
# Lancé depuis la copie du dossier d'installation, le script sait tout seul quoi retirer : le dossier est le sien, la file et la
# file HP viennent du marqueur (priorité : option, puis marqueur, puis valeur par défaut). Il n'emploie ni python3 ni le dépôt.
# Refuse de toucher une file ou un dossier qui n'est pas le sien (PPD sans « natif arm64 », dossier sans marqueur), et un dossier
# DOUTEUX (lien symbolique, autre propriétaire, mode ≠ 755, marque d'un autre : `rm` y suivrait le lien, ou effacerait chez un autre).
# Refuse aussi tant que des travaux attendent dans notre file : il ne COUPE RIEN et le dit (les laisser finir, ou cancel -a NOM).
# Ordre : la file d'abord (cupsd ne doit pas pointer sur un filtre qui disparaît), puis les fichiers un à un, lui-même et sa
# bibliothèque en dernier, puis le dossier s'il est vide. Relançable : si rien n'est installé, il le dit et sort en 0. Comme à
# l'installation, l'état de la file HP (s'il y en a une) est empreinté avant et après (une différence est une erreur) et comparé à
# l'état pris avant la TOUTE première installation (simple constat : un changement fait entre-temps par Sam n'est pas une faute du script).
set -u

ici=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=packaging/lib-m12w.sh
. "$ici/lib-m12w.sh" || { echo "ERREUR: bibliothèque $ici/lib-m12w.sh illisible : rien n'est modifié" >&2; exit 70; }

HP=$HP_PAR_DEFAUT
FILE=$FILE_PAR_DEFAUT
DOSSIER=$DOSSIER_PAR_DEFAUT
HP_DONNE=0
FILE_DONNE=0
DOSSIER_DONNE=0

usage() { sed -n '2,/^set -u/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --a-blanc) A_BLANC=1 ;;
        --file) [ $# -ge 2 ] || echec 64 "--file demande un nom"; FILE=$2; FILE_DONNE=1; shift ;;
        --dossier) [ $# -ge 2 ] || echec 64 "--dossier demande un chemin"; DOSSIER=$2; DOSSIER_DONNE=1; shift ;;
        --hp) [ $# -ge 2 ] || echec 64 "--hp demande un nom"; HP=$2; HP_DONNE=1; shift ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; echec 64 "argument inconnu : $1" ;;
    esac
    shift
done

# Lancé depuis la copie posée dans le dossier d'installation (le marqueur est À CÔTÉ du script) : ce dossier-là est le sien.
if [ "$DOSSIER_DONNE" = 0 ] && [ -f "$ici/$MARQUEUR" ] && [ ! -L "$ici/$MARQUEUR" ]; then
    DOSSIER=$ici
fi

exiger_root
valider_dossier "$DOSSIER"

# ---- Le dossier d'abord : on ne lit son marqueur, et on n'y supprime rien, qu'après l'avoir contrôlé (constat g) ------------------
dossier_present=0
if [ -L "$DOSSIER" ] || [ -e "$DOSSIER" ]; then
    dossier_present=1
    if [ ! -L "$DOSSIER" ] && ! dossier_a_nous "$DOSSIER"; then
        echec 73 "$DOSSIER existe et n'est pas à nous (pas de $MARQUEUR) : rien n'est modifié"
    fi
    if raison=$(raison_dossier_douteux "$DOSSIER"); then
        echec 73 "$DOSSIER est douteux ($raison) : rien n'est modifié, à examiner à la main"
    fi
    # La file et la file HP que l'installation a notées, sauf si l'option les donne. Une valeur du marqueur qui n'est pas un nom de
    # file sûr est ignorée (marqueur abîmé ou écrit à la main) : on retombe sur la valeur par défaut, et on le dit.
    nom_marque=$(cle_du_marqueur "$DOSSIER" file)
    if [ "$FILE_DONNE" = 0 ] && [ -n "$nom_marque" ]; then
        if nom_de_file_valide "$nom_marque"; then FILE=$nom_marque; else avertir "file du marqueur ignorée (nom invalide) : $FILE"; fi
    fi
    nom_marque=$(cle_du_marqueur "$DOSSIER" hp)
    if [ "$HP_DONNE" = 0 ] && [ -n "$nom_marque" ]; then
        if nom_de_file_valide "$nom_marque"; then HP=$nom_marque; else avertir "file HP du marqueur ignorée (nom invalide) : $HP"; fi
    fi
fi
valider_file "$FILE"
valider_file "$HP"
! nom_est_hp "$FILE" || echec 64 "la file à retirer ne peut pas être la file HP « $HP » (majuscules ou non)"

# ---- Contrôles préalables -----------------------------------------------------------------------------------------------
retire_file=0
retire_dossier=$dossier_present
if file_existe "$FILE"; then
    est_a_nous "$FILE" "$DOSSIER" || echec 73 "la file « $FILE » existe et n'est pas la nôtre : rien n'est modifié"
    # Le code de retour compte : une liste vide parce que cupsd ne répond pas ne veut PAS dire « aucun travail » (mesuré : lpstat -o
    # d'une file existante sans travail rend 0 et rien ; d'une file inconnue, 1).
    attente=$(lpstat -o "$FILE" 2> /dev/null) || echec 70 "les travaux de « $FILE » sont illisibles (lpstat -o a échoué) : rien n'est coupé, rien n'est modifié"
    if [ -n "$attente" ]; then
        nb=$(printf '%s\n' "$attente" | grep -c .)
        echec 75 "$nb travail(aux) attendent dans « $FILE » : RIEN n'a été coupé ni retiré (ni la file, ni le filtre, ni le dossier). Les laisser finir, ou les annuler (cancel -a $FILE), puis relancer."
    fi
    retire_file=1
fi
# Le dossier ne part pas tant qu'une file À NOUS (celle que le marqueur nomme) y pointe encore : elle resterait avec un filtre disparu
# et tous ses travaux échoueraient. Arrive quand --file désigne autre chose que le marqueur.
nom_marque=$(cle_du_marqueur "$DOSSIER" file)
if [ "$dossier_present" = 1 ] && [ -n "$nom_marque" ] && [ "$nom_marque" != "$FILE" ] && nom_de_file_valide "$nom_marque" \
    && file_existe "$nom_marque" && est_a_nous "$nom_marque" "$DOSSIER"; then
    echec 64 "le marqueur de $DOSSIER nomme la file « $nom_marque », qui est à nous et pointe encore sur ce filtre ; --file désigne « $FILE ». Rien n'est modifié : retirer « $nom_marque » (sans --file), ou retirer les deux à la suite."
fi
# Les PPD que `install.sh --sans-file` a posés pour Réglages > Imprimantes, et les files que l'utilisateur a ajoutées avec lui (nom choisi par
# macOS) : sans le filtre elles ne pourraient plus rien imprimer, elles partent avec lui. Seules celles qui sont À NOUS (files_a_nous_autres).
# Les PPD de Réglages sont ceux du tableau des modèles (un par modèle ; ceux de la M12w et de la M12a ont le nom de la v0.2.0, qu'une machine non mise à jour porte encore) : tous ceux qui sont à nous partent.
ppds_a_retirer=$(ppds_systeme_a_nous)
retire_ppd=0
[ -z "$ppds_a_retirer" ] || retire_ppd=1
autres=
[ "$dossier_present" = 0 ] || autres=$(files_a_nous_autres "$FILE" "$DOSSIER")
for f in $autres; do
    attente=$(lpstat -o "$f" 2> /dev/null) || echec 70 "les travaux de « $f » sont illisibles (lpstat -o a échoué) : rien n'est coupé, rien n'est modifié"
    [ -z "$attente" ] || echec 75 "des travaux attendent dans « $f » (file ajoutée dans Réglages > Imprimantes avec notre PPD) : RIEN n'a été coupé ni retiré. Les laisser finir, ou les annuler (cancel -a $f), puis relancer."
done
if [ $retire_file = 0 ] && [ $retire_dossier = 0 ] && [ $retire_ppd = 0 ] && [ -z "$autres" ]; then
    dire "rien à désinstaller : ni la file « $FILE » ni $DOSSIER."
    exit 0
fi

tmp=$(mktemp -d "${TMPDIR:-/private/tmp}/desinstall-m12w.XXXXXX") || echec 74 "mktemp a échoué"
trap 'rm -rf "$tmp"' EXIT
hp_present=0
if file_existe "$HP"; then
    hp_present=1
    empreinte_hp "$HP" > "$tmp/hp-avant.txt" || echec 70 "empreinte de la file HP impossible"
else
    avertir "la file HP « $HP » n'existe pas : rien à comparer"
fi

dire "file à retirer     : $([ $retire_file = 1 ] && echo "$FILE" || echo '(absente)')"
dire "dossier à retirer  : $([ $retire_dossier = 1 ] && echo "$DOSSIER" || echo '(absent)')"
[ "$A_BLANC" = 1 ] && dire "--a-blanc : les contrôles préalables sont passés, rien ne sera modifié."

# ---- Retrait --------------------------------------------------------------------------------------------------------------
if [ $retire_file = 1 ]; then
    muter lpadmin -x "$FILE" || echec 74 "lpadmin -x a échoué"
    [ "$A_BLANC" = 1 ] || ! file_existe "$FILE" || echec 70 "la file « $FILE » existe encore après lpadmin -x"
fi
for f in $autres; do
    dire "file ajoutée dans Réglages > Imprimantes avec notre PPD, retirée aussi : $f"
    muter lpadmin -x "$f" || echec 74 "lpadmin -x $f a échoué"
done
if [ $retire_ppd = 1 ]; then
    for n in $ppds_a_retirer; do
        if [ "$A_BLANC" = 1 ]; then
            dire "[à blanc] rm $PPD_SYSTEME_DIR/$n"
        else
            rm -f "$PPD_SYSTEME_DIR/$n"
        fi
    done
fi
if [ $retire_dossier = 1 ]; then
    if [ "$A_BLANC" = 1 ]; then
        dire "[à blanc] rm dans $DOSSIER : $FICHIERS_POSES hp-avant.txt $MARQUEUR ; puis rmdir $DOSSIER"
    else
        # Les fichiers que NOUS posons, un à un ; jamais rm -rf sur un dossier : s'il reste autre chose, on le laisse et on le dit.
        # Ce script (copie du dossier) et sa bibliothèque y sont : bash tient le fichier ouvert, le retirer ne l'interrompt pas, et
        # tout ce qui reste à faire est déjà chargé ou ne dépend plus d'eux (la fin ne source rien).
        cp "$DOSSIER/hp-avant.txt" "$tmp/hp-origine.txt" 2> /dev/null
        for f in $FICHIERS_POSES; do rm -f "$DOSSIER/$f"; done
        rm -f "$DOSSIER/hp-avant.txt" "$DOSSIER"/.nouveau.* "$DOSSIER/$MARQUEUR"
        rmdir "$DOSSIER" 2> /dev/null || avertir "$DOSSIER n'est pas vide (fichiers étrangers) : laissé en place, à examiner"
    fi
fi

[ "$A_BLANC" = 1 ] && exit 0

# ---- Contrôles après coup -------------------------------------------------------------------------------------------------
if [ $hp_present = 1 ]; then
    empreinte_hp "$HP" > "$tmp/hp-apres.txt"
    if ! cmp -s "$tmp/hp-avant.txt" "$tmp/hp-apres.txt"; then
        diff "$tmp/hp-avant.txt" "$tmp/hp-apres.txt" >&2
        echec 70 "l'état de la file HP « $HP » a changé pendant la désinstallation (différences ci-dessus). Ce script n'y écrit jamais : une autre cause est à chercher"
    fi
    if [ -s "$tmp/hp-origine.txt" ]; then
        if cmp -s "$tmp/hp-origine.txt" "$tmp/hp-apres.txt"; then
            dire "la file HP est identique à son état d'avant la première installation."
        else
            avertir "la file HP diffère de son état d'avant la première installation (différences ci-dessous). Pas une faute du script, qui n'y écrit jamais : un changement fait entre-temps (activation, pause, PPD) :"
            diff "$tmp/hp-origine.txt" "$tmp/hp-apres.txt" >&2
        fi
    fi
fi
dire "OK : désinstallé."
