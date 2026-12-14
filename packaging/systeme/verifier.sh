#!/bin/bash
# verifier.sh : épreuve de l'installation SUR LE VRAI SYSTÈME (vrai cupsd, vraie file HP), sans envoyer un octet à l'imprimante.
#
#   sudo packaging/systeme/verifier.sh 2>&1 | tee build/verifier-systeme.log      (ou  --nettoyer)
#
# À lancer par Sam (sudo). Tout ce que le script crée porte un nom d'essai (SYSTEME_M12W*, /Library/Printers/pilote-hp-m12w-systeme*)
# et vise un ÉCOUTEUR LOCAL (socket://127.0.0.1:<port>), jamais l'USB : l'imprimante ne reçoit rien. La file HP d'origine n'est
# jamais écrite ; son état est photographié par un code INDÉPENDANT de celui de l'installeur, avant et après.
#
# Ce qui est éprouvé, dans l'ordre :
#   A. photo de la file HP (lpstat, lpoptions, PPD, filtre HP) ;
#   B. refus : noms dangereux, dossier étranger, file étrangère (install ET uninstall), sur le vrai CUPS ;
#   C. install.sh pour de vrai (--uri = l'écouteur) : droits root:wheel 0755, marqueur, PPD du dépôt, file prête ;
#   D. impressions par cupsd : une file de CAPTURE (filtre-enveloppe qui garde le raster et les arguments reçus de cupsd) et la
#      file d'essai ; sous cupsd + backend socket notre filtre est ARMÉ (DEVICE_URI et canal retour sur le descripteur 3) : il
#      ajoute une ligne `@PJL ECHO <jeton>` après `@PJL INFO STATUS` et attend que l'écouteur la lui renvoie, comme l'imprimante
#      (ecouteur-m12w.py). Les octets reçus, privés de cette UNE ligne (exigée, à sa place), doivent être ceux de notre filtre
#      rejoué sur le raster capturé hors cupsd, où il ne s'arme pas (un travail simple, un recto-verso de 3 pages = page blanche
#      ajoutée), et ceux du filtre HP si Rosetta existe encore ;
#   E. uninstall.sh pour de vrai, deux fois (la 2e ne trouve rien), la file et le dossier disparus ;
#   F. NON-RÉGRESSION : la photo de la file HP est identique à celle du début.
# Les contrôles échouent à part : on voit tout ce qui ne va pas en un seul passage (chaque essai coûte un sudo à Sam).
# `--nettoyer` : ne fait que retirer ce qu'un essai interrompu aurait laissé (et seulement ce qui est reconnu comme à nous).
#
# trois-pages-A4.pdf (3 pages A4 distinctes : le recto-verso impair) vient de :  gs -q -dNOPAUSE -dBATCH -dSAFER -sDEVICE=pdfwrite
#   -dCompatibilityLevel=1.4 -dAutoRotatePages=/None -sOutputFile=trois-pages-A4.pdf tests/entrees/{coins,gris,texte}-A4.ps
# Prérequis : python3 (l'écouteur et le contrôle de l'écho ; install.sh, lui, n'en a plus besoin). Durée mesurée le 27/10 au soir : 47 s en
# tout, 54 contrôles verts : l'écouteur renvoie la fin de travail réelle de la M12w (0,5 s après l'épilogue), le filtre sort aussitôt.
# Avant (le même jour, 168 s, environ 80 s par cas de la section D) l'écouteur ne la renvoyait pas : le filtre attendait 60 s après
# l'épilogue, puis UN avertissement « l'imprimante n'a pas confirmé la fin du travail » dans le journal de cupsd.
# Codes : 0 tout vert · 1 au moins un contrôle rouge · 64 arguments · 66 entrée manquante · 73 reste d'un essai · 77 pas root.
# shellcheck disable=SC2329  # rien_cree, file_absente, aucun_fichier, au_revoir : appelées par controle() et par trap
set -u

ici=$(cd "$(dirname "$0")" && pwd)
racine=$(cd "$ici/../.." && pwd)
# shellcheck source=packaging/lib-m12w.sh
. "$ici/../lib-m12w.sh"

HP=$HP_PAR_DEFAUT
FILE_T=SYSTEME_M12W
FILE_C=SYSTEME_M12W_CAPTURE
FILE_E=SYSTEME_M12W_ETRANGER
DIR_T=$RACINE_IMP/pilote-hp-m12w-systeme
DIR_C=$RACINE_IMP/pilote-hp-m12w-systeme-capture
DIR_E=$RACINE_IMP/pilote-hp-m12w-systeme-etranger
PORT_T=${M12W_PORT_T:-19188}
PORT_C=${M12W_PORT_C:-19189}
PORT_E=${M12W_PORT_E:-19190}
URI_T=socket://127.0.0.1:$PORT_T
URI_C=socket://127.0.0.1:$PORT_C
URI_E=socket://127.0.0.1:$PORT_E
# Là où cupsd laisse écrire ses filtres (TMPDIR de leur environnement) ; le filtre de capture y dépose ce qu'il reçoit.
SPOOL_TMP=${M12W_SPOOL_TMP:-/private/var/spool/cups/tmp}
MARQUEUR_VERIF=.pilote-hp-m12w-verifier
# Délais d'attente (secondes) : réglables pour les tests de répétition, qui n'attendent pas une minute une panne simulée.
ATTENTE_CAPTURE=${M12W_ATTENTE_CAPTURE:-60}
# 150 s : marge large. L'écouteur dit la fin de travail 0,5 s après l'épilogue ; si elle manquait (écouteur remplacé, filtre non armé),
# le filtre attendrait 60 s (T_JOBEND_MS), plus le travail lui-même.
ATTENTE_ECOUTEUR=${M12W_ATTENTE_ECOUTEUR:-150}
BIN=$racine/build/livre/rastertom12w
PDF_SIMPLE=$racine/tests/entrees/coins-A4.pdf
PDF_TROIS=$ici/trois-pages-A4.pdf
INSTALL=$racine/packaging/install.sh
UNINSTALL=$racine/packaging/uninstall.sh
ECOUTEUR=$ici/ecouteur-m12w.py

NETTOYER_SEUL=0
while [ $# -gt 0 ]; do
    case "$1" in
        --nettoyer) NETTOYER_SEUL=1 ;;
        -h | --help) sed -n '2,/^set -u/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echec 64 "argument inconnu : $1" ;;
    esac
    shift
done

exiger_root
for f in "$BIN" "$PDF_SIMPLE" "$PDF_TROIS" "$INSTALL" "$UNINSTALL" "$ECOUTEUR"; do
    [ -r "$f" ] || echec 66 "introuvable : $f (lancer d'abord make livre)"
done
[ -x "$BIN" ] || echec 66 "$BIN n'est pas exécutable (lancer d'abord make livre)"
command -v python3 > /dev/null || echec 66 "python3 introuvable (écouteur local)"

tmp=$(mktemp -d "${TMPDIR:-/private/tmp}/verifier-m12w.XXXXXX") || echec 74 "mktemp a échoué"
PIDS=
NB_OK=0
NB_KO=0
ECHECS=
cree_t=0
cree_c=0

dire_titre() { printf '\n== %s\n' "$*"; }
ok() { printf '  OK   %s\n' "$*"; NB_OK=$((NB_OK + 1)); }
ko() {
    printf '  ROUGE %s\n' "$*"
    NB_KO=$((NB_KO + 1))
    ECHECS="$ECHECS
  - $*"
}
rien_cree() { [ ! -e "$DIR_T" ] && ! file_existe "$FILE_T"; }
file_absente() { ! file_existe "$1"; }
aucun_fichier() { ! ls "$1"/m12w-capture-* > /dev/null 2>&1; } # aucun fichier de capture dans le dossier $1
# Premier fichier « fini » déposé par le filtre de capture (chemin sur stdout), sinon code 1.
premier_fini() {
    local f
    for f in "$SPOOL_TMP"/m12w-capture-*.fini; do
        [ -e "$f" ] && { printf '%s' "$f"; return 0; }
    done
    return 1
}
# controle "description" commande... : vert si la commande réussit
controle() {
    local d=$1
    shift
    if "$@"; then ok "$d"; else ko "$d"; fi
}
# refus "description" CODE commande... : vert si la commande sort avec CODE (sa sortie d'erreur est montrée)
refus() {
    local d=$1 attendu=$2 rc
    shift 2
    "$@" > "$tmp/refus.out" 2>&1
    rc=$?
    if [ "$rc" = "$attendu" ]; then ok "$d (code $rc)"; else
        ko "$d : code $rc au lieu de $attendu"
        sed 's/^/        /' "$tmp/refus.out"
    fi
}

# ---- Photo de la file HP : volontairement indépendante de lib-m12w.sh::empreinte_hp (autre code, autres commandes) --------
photo_hp() {
    local ppd="$PPD_DIR/$HP.ppd" filtre
    printf '== lpstat -l -p\n'; lpstat -l -p "$HP" 2>&1; printf 'rc=%s\n' $?
    printf '== lpstat -a\n'; lpstat -a "$HP" 2>&1; printf 'rc=%s\n' $?
    printf '== lpstat -v\n'; lpstat -v "$HP" 2>&1
    printf '== lpstat -d (file par défaut)\n'; lpstat -d 2>&1
    printf '== lpoptions -p (sans marker-change-time, que l imprimante rafraîchit seule)\n'
    lpoptions -p "$HP" 2>&1 | sed -E 's/(^| )marker-change-time=[^ ]*//'
    printf '== lpoptions -p -l\n'; lpoptions -p "$HP" -l 2>&1
    printf '== PPD\n'
    # shellcheck disable=SC2012  # on veut précisément la sortie de ls -lO (drapeaux BSD, dates), pas une liste de noms
    ls -lO "$ppd" 2>&1 | sed -E 's/[[:space:]]+/ /g'
    shasum -a 256 "$ppd" 2>&1
    filtre=$(filtre_raster_du_ppd "$ppd")
    printf '== filtre HP : %s\n' "$filtre"
    if [ -n "$filtre" ]; then
        # shellcheck disable=SC2012
        ls -lO "$filtre" 2>&1 | sed -E 's/[[:space:]]+/ /g'
        shasum -a 256 "$filtre" 2>&1
    fi
}

# ---- Travaux de la file HP : À PART de la photo, qui est comparée à l'octet ------------------------------------------------
# Un autre programme peut soumettre des travaux à la file HP pendant l'épreuve (mesuré le 23/10 : une application en boucle y
# en ajoutait toutes les quelques minutes) : ni notre faute ni un changement de la file, et une photo qui les contiendrait
# ferait un faux rouge. Ce qui prouve que nous n'y avons pas touché : AUCUN travail présent au début n'a disparu (un `cancel`
# mal visé les ferait disparaître). Les ajouts sont tolérés et comptés.
jobs_hp() { lpstat -o "$HP" 2>&1; }
# Lignes de $1 (avant) qui ne sont plus dans $2 (après), une par ligne.
jobs_hp_perdus() { grep -vxFf "$2" "$1" || true; }
jobs_hp_conserves() { [ -z "$(jobs_hp_perdus "$1" "$2")" ]; }
# Nombre de lignes de $2 (après) qui n'étaient pas dans $1 (avant).
jobs_hp_ajoutes() { grep -cvxFf "$1" "$2" || true; }

# ---- Nettoyage : ne retire que ce qui est RECONNU comme à nous ---------------------------------------------------------
tuer_ecouteurs() {
    local p
    for p in $PIDS; do kill "$p" 2> /dev/null; done
    PIDS=
}
ppd_filtre_de() { filtre_raster_du_ppd "$PPD_DIR/$1.ppd"; }
nettoyer_tout() {
    tuer_ecouteurs
    local etat=0
    # file d'essai : à nous si son PPD désigne le filtre de NOTRE dossier d'essai
    if file_existe "$FILE_T"; then
        if est_a_nous "$FILE_T" "$DIR_T"; then
            muter cancel -a "$FILE_T" > /dev/null 2>&1
            "$UNINSTALL" --file "$FILE_T" --dossier "$DIR_T" > "$tmp/nettoyage-t.out" 2>&1 || { etat=1; sed 's/^/        /' "$tmp/nettoyage-t.out" >&2; }
        else
            avertir "la file $FILE_T existe et n'est pas la nôtre : laissée en place"; etat=1
        fi
    elif [ -d "$DIR_T" ] && dossier_a_nous "$DIR_T"; then
        "$UNINSTALL" --file "$FILE_T" --dossier "$DIR_T" > "$tmp/nettoyage-t.out" 2>&1 || etat=1
    fi
    # file de capture : à nous si son filtre est celui de NOTRE dossier de capture
    if file_existe "$FILE_C"; then
        if [ "$(ppd_filtre_de "$FILE_C")" = "$DIR_C/capture" ]; then
            muter cancel -a "$FILE_C" > /dev/null 2>&1
            muter lpadmin -x "$FILE_C" > /dev/null 2>&1 || etat=1
        else
            avertir "la file $FILE_C existe et n'est pas la nôtre : laissée en place"; etat=1
        fi
    fi
    if [ -d "$DIR_C" ] && [ -f "$DIR_C/$MARQUEUR_VERIF" ]; then
        rm -f "$DIR_C/capture" "$DIR_C/$MARQUEUR_VERIF"
        rmdir "$DIR_C" 2> /dev/null || { avertir "$DIR_C n'est pas vide : laissé"; etat=1; }
    fi
    # file étrangère simulée : à nous si elle vise l'URI d'essai de ce vérificateur
    if file_existe "$FILE_E"; then
        if [ "$(uri_de "$FILE_E")" = "$URI_E" ]; then
            muter lpadmin -x "$FILE_E" > /dev/null 2>&1 || etat=1
        else
            avertir "la file $FILE_E existe et n'est pas la nôtre : laissée en place"; etat=1
        fi
    fi
    if [ -d "$DIR_E" ] && [ -f "$DIR_E/$MARQUEUR_VERIF" ]; then
        rm -f "$DIR_E/$MARQUEUR_VERIF"
        rmdir "$DIR_E" 2> /dev/null || etat=1
    fi
    rm -f "$SPOOL_TMP"/m12w-capture-* 2> /dev/null
    return $etat
}
au_revoir() {
    nettoyer_tout > /dev/null 2>&1
    rm -rf "$tmp"
}
trap au_revoir EXIT
trap 'echo; echo "interrompu"; exit 130' INT TERM

if [ "$NETTOYER_SEUL" = 1 ]; then
    if nettoyer_tout; then dire "nettoyé."; exit 0; fi
    echec 70 "des restes n'ont pas pu être retirés (voir ci-dessus)"
fi

# Un essai précédent a laissé quelque chose : on ne marche pas dessus.
for q in "$FILE_T" "$FILE_C" "$FILE_E"; do
    ! file_existe "$q" || echec 73 "la file $q existe déjà (reste d'un essai ?) : sudo $0 --nettoyer"
done
for d in "$DIR_T" "$DIR_C" "$DIR_E"; do
    [ ! -e "$d" ] || echec 73 "$d existe déjà (reste d'un essai ?) : sudo $0 --nettoyer"
done
file_existe "$HP" || echec 66 "la file HP « $HP » n'existe pas (lpstat -p)"

dire "vérificateur du pilote natif — $(date '+%Y-%m-%d %H:%M:%S') — macOS $(sw_vers -productVersion) $(uname -m)"
dire "binaire éprouvé : $BIN ($(shasum -a 256 "$BIN" | cut -c1-16)…)"
dire "file HP surveillée : $HP (jamais écrite) · écouteurs : $URI_T $URI_C"

# ================= A. photo de la file HP ======================================================================================
dire_titre "A. photo de la file HP"
photo_hp > "$tmp/hp-avant.txt"
sed -n '1,12p' "$tmp/hp-avant.txt" | sed 's/^/    /'
ok "photo prise ($(wc -l < "$tmp/hp-avant.txt" | tr -d ' ') lignes)"
jobs_hp > "$tmp/jobs-avant.txt"
ok "travaux déjà en attente dans la file HP : $(wc -l < "$tmp/jobs-avant.txt" | tr -d ' ') (ils doivent tous y rester)"

# ================= B. refus sur le vrai CUPS ===================================================================================
dire_titre "B. refus (rien ne doit être modifié)"
refus "install refuse le nom de la file HP" 64 "$INSTALL" --file "$HP" --dossier "$DIR_T"
refus "install refuse un dossier hors de /Library/Printers/pilote-hp-m12w*" 64 "$INSTALL" --file "$FILE_T" --dossier /Library/Printers/Autre
refus "install refuse un nom de file qui contient un espace" 64 "$INSTALL" --file "a b" --dossier "$DIR_T"
refus "uninstall refuse de retirer la file HP" 64 "$UNINSTALL" --file "$HP" --dossier "$DIR_T"
# CUPS ne distingue pas les majuscules : le nom de la file HP écrit autrement reste la file HP
hp_minuscules=$(printf '%s' "$HP" | LC_ALL=C tr '[:upper:]' '[:lower:]')
refus "install refuse le nom de la file HP en minuscules (« $hp_minuscules »)" 64 "$INSTALL" --file "$hp_minuscules" --dossier "$DIR_T"
refus "uninstall refuse le nom de la file HP en minuscules (« $hp_minuscules »)" 64 "$UNINSTALL" --file "$hp_minuscules" --dossier "$DIR_T"
controle "rien n'a été créé par ces refus" rien_cree

# dossier étranger : un dossier du bon nom, sans notre marqueur
# shellcheck disable=SC2086  # DROITS_PROPRIETAIRE = « -o root -g wheel » (vide seulement dans les tests hors privilège)
install -d $DROITS_PROPRIETAIRE -m 0755 "$DIR_E" && : > "$DIR_E/$MARQUEUR_VERIF"
refus "install refuse un dossier sans notre marqueur" 73 "$INSTALL" --file "$FILE_T" --dossier "$DIR_E" --uri "$URI_T"
refus "uninstall refuse un dossier sans notre marqueur" 73 "$UNINSTALL" --file "$FILE_T" --dossier "$DIR_E"
controle "le dossier étranger est intact" test -d "$DIR_E"
rm -f "$DIR_E/$MARQUEUR_VERIF"
rmdir "$DIR_E" 2> /dev/null

# file étrangère : un PPD de HP (sans « natif arm64 », filtre HP), sous un nom d'essai, vers l'écouteur d'essai
if muter lpadmin -p "$FILE_E" -E -v "$URI_E" -P "$PPD_DIR/$HP.ppd" -D "Essai : file étrangère" -o printer-is-shared=false > "$tmp/etr.out" 2>&1; then
    refus "install refuse une file étrangère du même nom" 73 "$INSTALL" --file "$FILE_E" --dossier "$DIR_E" --uri "$URI_T"
    refus "uninstall refuse une file étrangère" 73 "$UNINSTALL" --file "$FILE_E" --dossier "$DIR_E"
    controle "la file étrangère est intacte" file_existe "$FILE_E"
    muter lpadmin -x "$FILE_E" > /dev/null 2>&1
else
    ko "création de la file étrangère d'essai impossible"
    sed 's/^/        /' "$tmp/etr.out"
fi
controle "aucun reste de la phase B (dossier étranger)" test ! -e "$DIR_E"
controle "aucun reste de la phase B (file étrangère)" file_absente "$FILE_E"

# ================= C. installation pour de vrai (vers l'écouteur) ==============================================================
dire_titre "C. install.sh pour de vrai, vers l'écouteur local"
refus "install --a-blanc passe sans rien modifier" 0 "$INSTALL" --a-blanc --file "$FILE_T" --dossier "$DIR_T" --uri "$URI_T"
controle "…et n'a rien créé" rien_cree

installe=0
"$INSTALL" --file "$FILE_T" --dossier "$DIR_T" --uri "$URI_T" > "$tmp/install.out" 2>&1
rc=$?
sed 's/^/    /' "$tmp/install.out"
if [ $rc = 0 ]; then
    installe=1
    cree_t=1
    ok "install.sh a réussi"
else
    ko "install.sh a échoué (code $rc)"
fi

if [ $installe = 1 ]; then
    if [ -n "$DROITS_PROPRIETAIRE" ]; then
        controle "dossier root:wheel 755" test "$(droits_de "$DIR_T")" = "root:wheel 755"
        controle "filtre root:wheel 755" test "$(droits_de "$DIR_T/rastertom12w")" = "root:wheel 755"
    fi
    controle "marqueur présent" test -f "$DIR_T/$MARQUEUR"
    controle "le filtre installé est celui de build/livre/" cmp -s "$BIN" "$DIR_T/rastertom12w"
    controle "la file est à nous (PPD « natif arm64 », filtre de notre dossier)" est_a_nous "$FILE_T" "$DIR_T"
    controle "la file vise l'écouteur d'essai" test "$(uri_de "$FILE_T")" = "$URI_T"
    etat_t=$(lpoptions -p "$FILE_T" 2> /dev/null | tr ' ' '\n' | sed -n 's/^printer-state=//p' | head -1)
    controle "la file est au repos (printer-state=3, lu : ${etat_t:-?})" test "${etat_t:-}" = 3
    photo_hp > "$tmp/hp-apres-install.txt"
    controle "la file HP est identique après l'installation" cmp -s "$tmp/hp-avant.txt" "$tmp/hp-apres-install.txt"
    cmp -s "$tmp/hp-avant.txt" "$tmp/hp-apres-install.txt" || diff "$tmp/hp-avant.txt" "$tmp/hp-apres-install.txt" | sed 's/^/        /'
    jobs_hp > "$tmp/jobs-apres-install.txt"
    controle "aucun travail de la file HP n'a disparu après l'installation" jobs_hp_conserves "$tmp/jobs-avant.txt" "$tmp/jobs-apres-install.txt"
    jobs_hp_conserves "$tmp/jobs-avant.txt" "$tmp/jobs-apres-install.txt" || jobs_hp_perdus "$tmp/jobs-avant.txt" "$tmp/jobs-apres-install.txt" | sed 's/^/        disparu : /'
fi

# ================= D. impressions par cupsd ====================================================================================
if [ $installe = 1 ]; then
    dire_titre "D. impressions par cupsd (vers les écouteurs locaux, rien vers l'imprimante)"

    # D1. file de capture : même PPD que la file d'essai, sauf le filtre, remplacé par une enveloppe qui garde ce qu'elle reçoit.
    # shellcheck disable=SC2086
    install -d $DROITS_PROPRIETAIRE -m 0755 "$DIR_C" && : > "$DIR_C/$MARQUEUR_VERIF" && cree_c=1
    cat > "$tmp/capture" << EOF
#!/bin/sh
# filtre de capture du vérificateur : garde les arguments, le PPD et le raster que cupsd donne à un filtre raster, ne renvoie rien
n="$SPOOL_TMP/m12w-capture-\$\$"
{
    printf 'ARGC=%s\n' "\$#"
    i=1   # numérotés comme argv du filtre : ARG1 = travail, ARG2 = utilisateur, ARG3 = titre, ARG4 = copies, ARG5 = options
    for a in "\$@"; do printf 'ARG%s=%s\n' "\$i" "\$a"; i=\$((i + 1)); done
    printf 'PPD=%s\n' "\${PPD:-}"
    printf 'FINAL_CONTENT_TYPE=%s\n' "\${FINAL_CONTENT_TYPE:-}"
    printf 'UID=%s\n' "\$(id -u)"
} > "\$n.args" || exit 1
if [ "\$#" -ge 6 ]; then cat "\$6" > "\$n.ras" || exit 1; else cat > "\$n.ras" || exit 1; fi
: > "\$n.fini"
exit 0
EOF
    # shellcheck disable=SC2086
    install $DROITS_PROPRIETAIRE -m 0755 "$tmp/capture" "$DIR_C/capture" || ko "pose du filtre de capture impossible"
    sed "s|$DIR_T/rastertom12w|$DIR_C/capture|" "$PPD_DIR/$FILE_T.ppd" > "$tmp/capture.ppd"
    controle "le PPD de capture désigne le filtre de capture" test "$(filtre_raster_du_ppd "$tmp/capture.ppd")" = "$DIR_C/capture"
    chmod 0644 "$tmp/capture.ppd"
    controle "file de capture créée" muter lpadmin -p "$FILE_C" -E -v "$URI_C" -P "$tmp/capture.ppd" -D "Essai : capture" -o printer-is-shared=false

    # Envoi d'un travail en tant que Sam (le vrai chemin d'un travail) ; seules nos deux files d'essai sont permises.
    # Garde de défense en profondeur : aucun appelant d'aujourd'hui n'y passe autre chose que FILE_T / FILE_C, donc la
    # retirer ne fait échouer aucun test (mutation équivalente, relevée en R3) ; elle reste pour qu'un futur appel
    # n'envoie jamais une page à la file HP d'origine.
    imprimer() { # imprimer FILE TITRE PDF [options lp…]
        local q=$1 titre=$2 pdf=$3
        shift 3
        case "$q" in "$FILE_T" | "$FILE_C") ;; *) echec 70 "garde-fou : impression vers « $q » refusée" ;; esac
        sudo -u "$SUDO_USER" lp -d "$q" -t "$titre" "$@" "$pdf"
    }
    # Écouteur : reçoit une connexion (127.0.0.1 seulement) puis s'arrête, comme `nc -l`, et répond aux `@PJL ECHO` comme
    # l'imprimante. Son journal est dans FICHIER.err. Les pids sont gardés pour le nettoyage.
    ecouter() { # ecouter PORT FICHIER
        python3 -I "$ECOUTEUR" ecouter "$1" "$2" 2> "$2.err" &
        PIDS="$PIDS $!"
        PID_ECOUTE=$!
        sleep 1
    }
    attendre() { # attendre PID SECONDES : 0 si l'écouteur s'est arrêté (connexion reçue puis fermée)
        local i=0
        while kill -0 "$1" 2> /dev/null && [ "$i" -lt "$2" ]; do sleep 1; i=$((i + 1)); done
        if kill -0 "$1" 2> /dev/null; then kill "$1" 2> /dev/null; return 1; fi
        return 0
    }
    rosetta=0
    arch -x86_64 /usr/bin/true > /dev/null 2>&1 && rosetta=1
    filtre_hp=$(ppd_filtre_de "$HP")

    # Un cas = un PDF + des options lp. Le titre est commun aux deux files : il entre dans le flux (PJL), donc doit être le même.
    cas() { # cas NOM PDF [options lp…]
        local nom=$1 pdf=$2 titre="m12w-verif-$1" pid_c pid_t rep n args ras
        shift 2
        dire "  -- cas « $nom » : lp $* $(basename "$pdf")"
        rm -f "$SPOOL_TMP"/m12w-capture-* 2> /dev/null
        # 1. capture : cupsd exécute le filtre de capture, qui garde le raster et les arguments
        ecouter "$PORT_C" "$tmp/c-$nom.bin"
        pid_c=$PID_ECOUTE
        imprimer "$FILE_C" "$titre" "$pdf" "$@" > "$tmp/lp-c-$nom.out" 2>&1 || { ko "lp vers la file de capture ($nom) : $(cat "$tmp/lp-c-$nom.out")"; return 1; }
        n=0
        while [ "$n" -lt "$ATTENTE_CAPTURE" ] && ! premier_fini > /dev/null; do sleep 1; n=$((n + 1)); done
        rep=$(premier_fini)
        if [ -z "$rep" ]; then
            kill "$pid_c" 2> /dev/null
            ko "cas $nom : le filtre de capture n'a rien déposé dans $SPOOL_TMP en ${ATTENTE_CAPTURE} s (sandbox de cupsd ? voir le journal ci-dessous)"
            return 1
        fi
        attendre "$pid_c" 10 > /dev/null  # le backend se connecte puis ferme : l'écouteur de capture s'arrête
        n=${rep%.fini}
        args=$n.args
        ras=$n.ras
        cp "$args" "$tmp/args-$nom.txt" && cp "$ras" "$tmp/raster-$nom.ras"
        ok "cas $nom : cupsd a donné $(wc -c < "$tmp/raster-$nom.ras" | tr -d ' ') octets de raster à un filtre ($(sed -n 's/^ARGC=//p' "$tmp/args-$nom.txt") arguments, FINAL_CONTENT_TYPE=$(sed -n 's/^FINAL_CONTENT_TYPE=//p' "$tmp/args-$nom.txt"))"

        # 2. vraie impression par NOTRE filtre, exécuté par cupsd, dont l'écouteur reçoit les octets du backend
        ecouter "$PORT_T" "$tmp/recu-$nom.bin"
        pid_t=$PID_ECOUTE
        imprimer "$FILE_T" "$titre" "$pdf" "$@" > "$tmp/lp-t-$nom.out" 2>&1 || { ko "lp vers la file d'essai ($nom) : $(cat "$tmp/lp-t-$nom.out")"; return 1; }
        if attendre "$pid_t" "$ATTENTE_ECOUTEUR"; then
            ok "cas $nom : l'écouteur a reçu $(wc -c < "$tmp/recu-$nom.bin" | tr -d ' ') octets (empreinte $(shasum -a 256 "$tmp/recu-$nom.bin" | cut -c1-16))"
        else
            ko "cas $nom : l'écouteur n'a reçu aucune connexion en ${ATTENTE_ECOUTEUR} s (le filtre a-t-il été exécuté ? voir le journal ci-dessous)"
            return 1
        fi
        controle "cas $nom : le flux reçu n'est pas vide" test -s "$tmp/recu-$nom.bin"
        sed 's/^/        /' "$tmp/recu-$nom.bin.err"

        # 2 bis. l'écho de vie : UNE ligne, juste après @PJL INFO STATUS. Absente = le filtre n'a pas été armé par cupsd (rouge :
        # sans elle, ce vérificateur ne prouverait plus le chemin réel). On la retire pour comparer ; si elle est refusée, on compare
        # le flux brut, pour que l'écart se voie aussi dans la comparaison.
        recu_cmp="$tmp/recu-sans-echo-$nom.bin"
        if jeton=$(python3 -I "$ECOUTEUR" retirer-echo "$tmp/recu-$nom.bin" "$recu_cmp" 2> "$tmp/echo-$nom.err"); then
            ok "cas $nom : le filtre était armé par cupsd : UNE ligne @PJL ECHO $jeton, juste après @PJL INFO STATUS (retirée pour comparer)"
        else
            ko "cas $nom : écho de vie : $(cat "$tmp/echo-$nom.err")"
            cp "$tmp/recu-$nom.bin" "$recu_cmp"
        fi

        # 3. référence : NOTRE filtre rejoué sur le raster capturé, mêmes arguments utiles (titre, copies, options) et même PPD
        PPD="$PPD_DIR/$FILE_T.ppd" "$DIR_T/rastertom12w" 1 "$SUDO_USER" "$(sed -n 's/^ARG3=//p' "$tmp/args-$nom.txt")" \
            "$(sed -n 's/^ARG4=//p' "$tmp/args-$nom.txt")" "$(sed -n 's/^ARG5=//p' "$tmp/args-$nom.txt")" \
            < "$tmp/raster-$nom.ras" > "$tmp/direct-$nom.bin" 2> "$tmp/direct-$nom.err"
        rc_direct=$?
        controle "cas $nom : le filtre rejoué hors cupsd réussit" test $rc_direct = 0
        if cmp -s "$tmp/direct-$nom.bin" "$recu_cmp"; then
            ok "cas $nom : octets reçus == filtre rejoué sur le raster capturé, hors la ligne d'écho (cupsd n'ajoute ni ne retire rien d'autre)"
        else
            ko "cas $nom : octets reçus ≠ filtre rejoué ($(cmp "$tmp/direct-$nom.bin" "$recu_cmp" 2>&1 | head -1))"
        fi

        # 4. HP, si son filtre x86_64 peut encore tourner (macOS 27 a retiré Rosetta : sinon, le corpus gelé tient lieu de référence).
        # La sonde `arch -x86_64 /usr/bin/true` ne suffit PAS : sous macOS 27.0.1 elle réussit (binaire système universel) alors que
        # le filtre HP plante en SIGSEGV (premier passage réel, 24/10, deux faux rouges). Le plantage du filtre HP lui-même (mort par
        # signal, code ≥ 128) veut dire « non rejoué », jamais « octets différents » ; un filtre qui tourne et rend d'autres octets
        # reste rouge. Les accolades captent aussi le message « Segmentation fault » que le shell écrit, pas le filtre.
        if [ $rosetta = 1 ] && [ -x "$filtre_hp" ]; then
            hp_rc=0
            {
                PPD="$PPD_DIR/$HP.ppd" arch -x86_64 "$filtre_hp" 1 "$SUDO_USER" "$(sed -n 's/^ARG3=//p' "$tmp/args-$nom.txt")" \
                    "$(sed -n 's/^ARG4=//p' "$tmp/args-$nom.txt")" "$(sed -n 's/^ARG5=//p' "$tmp/args-$nom.txt")" \
                    < "$tmp/raster-$nom.ras" > "$tmp/hp-$nom.bin" 2> "$tmp/hp-$nom.err"
            } 2>> "$tmp/hp-$nom.err" || hp_rc=$?
            if [ "$hp_rc" -ge 128 ]; then
                dire "  (filtre HP non rejoué : il plante sous cette version de macOS (signal $((hp_rc - 128))) ; la comparaison à HP est celle du corpus gelé, make golden)"
            elif cmp -s "$tmp/hp-$nom.bin" "$recu_cmp"; then
                ok "cas $nom : octets reçus == filtre HP (Rosetta) sur le même raster, hors la ligne d'écho"
            else
                ko "cas $nom : octets reçus ≠ filtre HP ($(cmp "$tmp/hp-$nom.bin" "$recu_cmp" 2>&1 | head -1))"
            fi
        else
            dire "  (filtre HP non rejoué : pas de Rosetta ; la comparaison à HP est celle du corpus gelé, make golden)"
        fi
        rm -f "$SPOOL_TMP"/m12w-capture-* 2> /dev/null
    }

    cas simple "$PDF_SIMPLE" -o PageSize=A4
    cas recto-verso-impair "$PDF_TROIS" -o PageSize=A4 -o sides=two-sided-long-edge

    etat_t=$(lpoptions -p "$FILE_T" 2> /dev/null | tr ' ' '\n' | sed -n 's/^printer-state=//p' | head -1)
    controle "la file d'essai est restée au repos après les travaux (lu : ${etat_t:-?})" test "${etat_t:-}" = 3
    controle "plus aucun travail en attente dans la file d'essai" test -z "$(lpstat -o "$FILE_T" 2> /dev/null)"
    tuer_ecouteurs

    dire "  -- journal cupsd (lignes qui nous concernent, 40 dernières)"
    grep -a -E "$FILE_T|$FILE_C|pilote-hp-m12w|rastertom12w|m12w-capture" /var/log/cups/error_log 2> /dev/null | tail -40 | sed 's/^/    /'
fi

# ================= E. désinstallation pour de vrai =============================================================================
dire_titre "E. uninstall.sh pour de vrai"
if [ $cree_c = 1 ]; then
    muter lpadmin -x "$FILE_C" > /dev/null 2>&1
    rm -f "$DIR_C/capture" "$DIR_C/$MARQUEUR_VERIF"
    rmdir "$DIR_C" 2> /dev/null
    cree_c=0
fi
if [ $cree_t = 1 ]; then
    "$UNINSTALL" --file "$FILE_T" --dossier "$DIR_T" > "$tmp/uninstall.out" 2>&1
    rc=$?
    sed 's/^/    /' "$tmp/uninstall.out"
    if [ $rc = 0 ]; then
        ok "uninstall.sh a réussi"
        cree_t=0
    else
        ko "uninstall.sh a échoué (code $rc)"
    fi
    controle "la file d'essai a disparu" file_absente "$FILE_T"
    controle "le dossier d'essai a disparu" test ! -e "$DIR_T"
    controle "le PPD d'essai a disparu" test ! -e "$PPD_DIR/$FILE_T.ppd"
    refus "une 2e désinstallation ne trouve rien et sort en 0" 0 "$UNINSTALL" --file "$FILE_T" --dossier "$DIR_T"
fi
controle "la file de capture a disparu" file_absente "$FILE_C"
controle "aucun fichier de capture ne traîne dans $SPOOL_TMP" aucun_fichier "$SPOOL_TMP"

# ================= F. non-régression de la file HP =============================================================================
dire_titre "F. NON-RÉGRESSION : la file HP après tout cela"
photo_hp > "$tmp/hp-apres.txt"
if cmp -s "$tmp/hp-avant.txt" "$tmp/hp-apres.txt"; then
    ok "la photo de la file HP est IDENTIQUE à celle du début (état, options, URI, PPD, filtre HP, file par défaut)"
else
    ko "la file HP a CHANGÉ pendant l'épreuve"
    diff "$tmp/hp-avant.txt" "$tmp/hp-apres.txt" | sed 's/^/        /'
fi
jobs_hp > "$tmp/jobs-apres.txt"
if jobs_hp_conserves "$tmp/jobs-avant.txt" "$tmp/jobs-apres.txt"; then
    ok "aucun travail présent au début n'a disparu de la file HP"
else
    ko "des travaux de la file HP ont DISPARU pendant l'épreuve"
    jobs_hp_perdus "$tmp/jobs-avant.txt" "$tmp/jobs-apres.txt" | sed 's/^/        disparu : /'
fi
ajoutes=$(jobs_hp_ajoutes "$tmp/jobs-avant.txt" "$tmp/jobs-apres.txt")
[ "$ajoutes" = 0 ] || dire "  (info) $ajoutes travail(aux) ajouté(s) à la file HP pendant l'épreuve par un autre programme : toléré, ce n'est pas nous"

# ================= Verdict =====================================================================================================
dire_titre "Verdict"
nettoyer_tout > /dev/null 2>&1 || ko "des restes n'ont pas pu être retirés (sudo $0 --nettoyer, ou examiner à la main)"
for q in "$FILE_T" "$FILE_C" "$FILE_E"; do
    if file_existe "$q"; then ko "la file $q existe encore"; fi
done
printf '  %s contrôles verts, %s rouges\n' "$NB_OK" "$NB_KO"
if [ "$NB_KO" = 0 ]; then
    dire "VERIFICATEUR: OK"
    exit 0
fi
printf '  rouges :%s\n' "$ECHECS"
echo "VERIFICATEUR: ROUGE" >&2
exit 1
