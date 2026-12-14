# shellcheck shell=bash
# Fonctions communes à install.sh, uninstall.sh et systeme/verifier.sh. SOURCÉ, jamais exécuté. Compatible bash 3.2 (celui de macOS).
#
# Ces scripts tournent en root sur la machine de Sam, à côté de la file HP d'origine, qui doit rester STRICTEMENT intacte.
# Quatre garde-fous, chacun éprouvé par tests/packaging/test_install.py :
#  1. on ne lit JAMAIS un message de CUPS : ils sont traduits selon la langue du Mac, et `LC_ALL=C` n'y change rien
#     (mesuré : « périphérique pour … » malgré LC_ALL=C, CUPS_LANG=en, LANG=en_US). On ne lit que des codes de retour et
#     `lpoptions -p` (« clé=valeur », non traduit) ;
#  2. toute commande qui MODIFIE CUPS passe par `muter`, qui n'accepte qu'une liste fermée de commandes et refuse de viser
#     la file HP ;
#  3. l'état de la file HP (lpoptions, options du PPD, empreintes du PPD et du filtre HP) est empreinté avant et après, et
#     une différence est une erreur ;
#  4. on ne touche une file ou un dossier existant que s'il porte NOTRE marque (`est_a_nous`, MARQUEUR).
#
# Codes de sortie (sysexits) : 64 arguments · 66 entrée introuvable · 69 le binaire n'a pas répondu à l'auto-test dans le délai ·
# 70 garde-fou ou état inattendu · 73 pas à nous · 74 écriture système en échec · 75 travaux en cours · 77 pas root ·
# 78 le binaire porte la quarantaine de macOS (refusé avant d'être lancé).

# APRÈS le PATH reçu : les doublures de test passent avant, et sudo ne laisse pas toujours /usr/sbin (lpadmin).
# Exception de TEST seulement (M12W_TEST_SANS_ROOT=1 est requis, il n'existe pas en production) : M12W_PATH_TEL_QUEL=1 laisse le PATH
# tel quel. Les tests qui prouvent « aucun python3 à l'installation » donnent un PATH d'où python3 est ABSENT ; sans cette exception
# le complément ci-dessous le ferait revenir par /usr/bin (mesuré : /usr/bin/python3 existe sur ce Mac) et la preuve serait fausse.
if [ "${M12W_TEST_SANS_ROOT:-0}" = 1 ] && [ "${M12W_PATH_TEL_QUEL:-0}" = 1 ]; then
    :
else
    PATH=$PATH:/usr/sbin:/usr/bin:/bin:/sbin
fi
export PATH

# ---- Les modèles servis (HP LaserJet Pro M11/M12/M13, P1100, M1130/M1210) ------------------------------------------------------------------------------
# UN PPD PAR MODÈLE (35 depuis la v0.3.0) : les six de la M11-M13 (USB 03f0:952a pour « w », 03f0:942a pour « a »), les douze P1100 et les dix-sept
# multifonctions M1130 / M1210 (impression seulement). Le filtre est le même pour tous. Colonne USB `-` = identifiant non établi (le modèle se
# reconnaît alors au nom de l'URI USB seulement). Le tableau ci-dessous n'est PAS écrit à la main : `cargo xtask ppd` le tire de data/options-m12w.txt (l'unique source, celle
# des PPD) et `cargo xtask verifier` refuse tout écart, si bien que l'installeur, le désinstalleur et le diagnostic ne peuvent pas connaître
# d'autres modèles que ceux dont le PPD parle. Seule la M12w a été imprimée sur papier (état « tested ») ; les autres sont « untested ».
# >>> TABLEAU DES MODELES : GENERE par `cargo xtask ppd` depuis data/options-m12w.txt, ne pas modifier a la main (`cargo xtask verifier` le refait).
# MDL|famille|nom du modele|VID:PID USB|PPD du depot (dans packaging/)|PPD pose pour Reglages > Imprimantes|etat (tested ou untested)
M12W_MODELES='M12w|m12w|HP LaserJet Pro M12w|03f0:952a|m12w-natif.ppd|HP_LaserJet_Pro_M12w_natif.ppd|tested
M11w|m11w|HP LaserJet Pro M11w|03f0:952a|m11w-natif.ppd|HP_LaserJet_Pro_M11w_natif.ppd|untested
M13cw|m13cw|HP LaserJet Pro M13cw|03f0:952a|m13cw-natif.ppd|HP_LaserJet_Pro_M13cw_natif.ppd|untested
M12a|m12a|HP LaserJet Pro M12a|03f0:942a|m12a-natif.ppd|HP_LaserJet_Pro_M12a_natif.ppd|untested
M11a|m11a|HP LaserJet Pro M11a|03f0:942a|m11a-natif.ppd|HP_LaserJet_Pro_M11a_natif.ppd|untested
M13c|m13c|HP LaserJet Pro M13c|03f0:942a|m13c-natif.ppd|HP_LaserJet_Pro_M13c_natif.ppd|untested
P1102|p1102|HP LaserJet Professional P1102|03f0:002a|p1102-natif.ppd|HP_LaserJet_Professional_P1102_natif.ppd|untested
P1104|p1104|HP LaserJet Professional P1104|-|p1104-natif.ppd|HP_LaserJet_Professional_P1104_natif.ppd|untested
P1106|p1106|HP LaserJet Professional P1106|-|p1106-natif.ppd|HP_LaserJet_Professional_P1106_natif.ppd|untested
P1107|p1107|HP LaserJet Professional P1107|-|p1107-natif.ppd|HP_LaserJet_Professional_P1107_natif.ppd|untested
P1108|p1108|HP LaserJet Professional P1108|-|p1108-natif.ppd|HP_LaserJet_Professional_P1108_natif.ppd|untested
P1109|p1109|HP LaserJet Professional P1109|-|p1109-natif.ppd|HP_LaserJet_Professional_P1109_natif.ppd|untested
P1102w|p1102w|HP LaserJet Professional P1102w|03f0:102a|p1102w-natif.ppd|HP_LaserJet_Professional_P1102w_natif.ppd|untested
P1104w|p1104w|HP LaserJet Professional P1104w|-|p1104w-natif.ppd|HP_LaserJet_Professional_P1104w_natif.ppd|untested
P1106w|p1106w|HP LaserJet Professional P1106w|-|p1106w-natif.ppd|HP_LaserJet_Professional_P1106w_natif.ppd|untested
P1107w|p1107w|HP LaserJet Professional P1107w|-|p1107w-natif.ppd|HP_LaserJet_Professional_P1107w_natif.ppd|untested
P1108w|p1108w|HP LaserJet Professional P1108w|-|p1108w-natif.ppd|HP_LaserJet_Professional_P1108w_natif.ppd|untested
P1109w|p1109w|HP LaserJet Professional P1109w|-|p1109w-natif.ppd|HP_LaserJet_Professional_P1109w_natif.ppd|untested
M1132|m1132|HP LaserJet Professional M1132 MFP|03f0:042a|m1132-natif.ppd|HP_LaserJet_Professional_M1132_MFP_natif.ppd|untested
M1134|m1134|HP LaserJet Professional M1134 MFP|-|m1134-natif.ppd|HP_LaserJet_Professional_M1134_MFP_natif.ppd|untested
M1136|m1136|HP LaserJet Professional M1136 MFP|-|m1136-natif.ppd|HP_LaserJet_Professional_M1136_MFP_natif.ppd|untested
M1137|m1137|HP LaserJet Professional M1137 MFP|-|m1137-natif.ppd|HP_LaserJet_Professional_M1137_MFP_natif.ppd|untested
M1138|m1138|HP LaserJet Professional M1138 MFP|-|m1138-natif.ppd|HP_LaserJet_Professional_M1138_MFP_natif.ppd|untested
M1139|m1139|HP LaserJet Professional M1139 MFP|-|m1139-natif.ppd|HP_LaserJet_Professional_M1139_MFP_natif.ppd|untested
M1212nf|m1212nf|HP LaserJet Professional M1212nf MFP|03f0:052a|m1212nf-natif.ppd|HP_LaserJet_Professional_M1212nf_MFP_natif.ppd|untested
M1213nf|m1213nf|HP LaserJet Professional M1213nf MFP|-|m1213nf-natif.ppd|HP_LaserJet_Professional_M1213nf_MFP_natif.ppd|untested
M1214nfh|m1214nfh|HP LaserJet Professional M1214nfh MFP|-|m1214nfh-natif.ppd|HP_LaserJet_Professional_M1214nfh_MFP_natif.ppd|untested
M1216nfh|m1216nfh|HP LaserJet Professional M1216nfh MFP|-|m1216nfh-natif.ppd|HP_LaserJet_Professional_M1216nfh_MFP_natif.ppd|untested
M1217nfw|m1217nfw|HP LaserJet Professional M1217nfw MFP|-|m1217nfw-natif.ppd|HP_LaserJet_Professional_M1217nfw_MFP_natif.ppd|untested
M1218nf|m1218nf|HP LaserJet Professional M1218nf MFP|-|m1218nf-natif.ppd|HP_LaserJet_Professional_M1218nf_MFP_natif.ppd|untested
M1219nf|m1219nf|HP LaserJet Professional M1219nf MFP|-|m1219nf-natif.ppd|HP_LaserJet_Professional_M1219nf_MFP_natif.ppd|untested
M1218nfs|m1218nfs|HP LaserJet Professional M1218nfs MFP|-|m1218nfs-natif.ppd|HP_LaserJet_Professional_M1218nfs_MFP_natif.ppd|untested
M1218nfg|m1218nfg|HP LaserJet Professional M1218nfg MFP|-|m1218nfg-natif.ppd|HP_LaserJet_Professional_M1218nfg_MFP_natif.ppd|untested
M1219nfs|m1219nfs|HP LaserJet Professional M1219nfs MFP|-|m1219nfs-natif.ppd|HP_LaserJet_Professional_M1219nfs_MFP_natif.ppd|untested
M1219nfg|m1219nfg|HP LaserJet Professional M1219nfg MFP|-|m1219nfg-natif.ppd|HP_LaserJet_Professional_M1219nfg_MFP_natif.ppd|untested'
# <<< FIN DU TABLEAU DES MODELES
# Le modèle quand rien ne dit lequel (aucune imprimante branchée, aucune file, ni --modele) : la M12w, la seule éprouvée sur papier. C'est aussi
# le comportement de la v0.1.0, qui ne connaissait qu'elle.
# shellcheck disable=SC2034  # lue par install.sh
MODELE_PAR_DEFAUT=M12w

RACINE_IMP=${M12W_RACINE_IMPRESSION:-/Library/Printers}
PPD_DIR=${M12W_PPD_DIR:-/etc/cups/ppd}
MARQUEUR=.pilote-hp-m12w
# shellcheck disable=SC2034  # lues par les scripts qui sourcent ce fichier
HP_PAR_DEFAUT=HP_LaserJet_Pro_M12w
# shellcheck disable=SC2034
FILE_PAR_DEFAUT=HP_LaserJet_Pro_M12w_natif
# shellcheck disable=SC2034
DOSSIER_PAR_DEFAUT=$RACINE_IMP/pilote-hp-m12w
A_BLANC=0
# Où macOS cherche les PPD de pilotes tiers quand on ajoute une imprimante dans Réglages > Imprimantes. `install.sh --sans-file` y pose le PPD
# (c'est ce qui rend « HP LaserJet Pro M13cw (natif arm64) » et ses cinq pareils choisissables sans file ni Terminal) ; uninstall.sh le retire s'il est à nous.
# Dérivé de RACINE_IMP : les tests, qui déplacent RACINE_IMP, ne touchent donc jamais au vrai /Library.
PPD_SYSTEME_DIR=${M12W_PPD_SYSTEME_DIR:-$RACINE_IMP/PPDs/Contents/Resources}
# Le nom du PPD posé là pour le modèle choisi (install.sh le règle ; la M12w par défaut, comme dans la v0.1.0). Les autres sont dans le tableau.
# shellcheck disable=SC2034
PPD_SYSTEME_NOM=HP_LaserJet_Pro_M12w_natif.ppd
# Les fichiers que install.sh pose dans le dossier d'installation, en plus du marqueur et de hp-avant.txt. uninstall.sh les retire un à un
# (jamais rm -rf) : une liste, un seul endroit à tenir à jour. uninstall.sh et lib-m12w.sh y sont pour que la désinstallation se passe du dépôt ;
# diagnostic.sh y est pour que le diagnostic se lance sans clone ni réseau (/Library/Printers/pilote-hp-m12w/diagnostic.sh, depuis la v0.2.0).
# shellcheck disable=SC2034  # lue par install.sh et uninstall.sh
FICHIERS_POSES="rastertom12w uninstall.sh lib-m12w.sh diagnostic.sh"

# Chemin du filtre tel que le PPD du dépôt (packaging/m12w-natif.ppd) l'écrit : la partie que ppd_pour_dossier remplace.
FILTRE_PPD_CANONIQUE=/Library/Printers/pilote-hp-m12w/rastertom12w
# URI d'ATTENTE (--en-attente) : le périphérique USB sans numéro de série, que CUPS lit « la première M12w (ou autre modèle) branchée ». C'est la forme
# que `lpinfo -v` annonce SANS le paramètre ?serial= (fixture sans-serie.txt) ; elle n'est donc pas inventée. Que CUPS rattache cette
# file à l'imprimante une fois branchée n'a PAS été mesuré (il y faut l'imprimante) : l'installeur ne l'emploie que sur demande
# explicite, et une relance imprimante branchée remplace l'URI par la vraie (docs/INSTALL.md). `uri_en_attente MDL` l'écrit pour le modèle.

dire() { printf '%s\n' "$*"; }
avertir() { printf 'AVERTISSEMENT: %s\n' "$*" >&2; }
echec() { # echec CODE message...
    local code=$1
    shift
    printf 'ERREUR: %s\n' "$*" >&2
    exit "$code"
}

# Propriétaire des fichiers posés : root:wheel (cupsd refuse un filtre que d'autres peuvent écrire, « insecure filter »).
# Les tests l'annulent (M12W_TEST_SANS_ROOT=1) : ils tournent sans privilège dans un dossier temporaire.
if [ "${M12W_TEST_SANS_ROOT:-0}" = 1 ]; then
    DROITS_PROPRIETAIRE=
    # Sans privilège, ce qu'on pose appartient à celui qui lance les tests (son groupe dépend du système de fichiers : non comparé).
    # M12W_TEST_PROPRIETAIRE désigne un AUTRE propriétaire attendu, pour éprouver le refus « dossier d'un autre » sans être root.
    PROPRIETAIRE_ATTENDU=${M12W_TEST_PROPRIETAIRE:-$(id -un)}
    GROUPE_ATTENDU=
else
    DROITS_PROPRIETAIRE="-o root -g wheel"
    PROPRIETAIRE_ATTENDU=root
    GROUPE_ATTENDU=wheel
fi

exiger_root() {
    [ "${M12W_TEST_SANS_ROOT:-0}" = 1 ] && return 0
    [ "$(uname)" = Darwin ] || echec 77 "ce script ne sait installer que sur macOS (CUPS de Linux : voir docs/INSTALL.md)"
    [ "$(id -u)" = 0 ] || echec 77 "à lancer par sudo : sudo $0 ..."
    [ -n "${SUDO_USER:-}" ] || echec 77 "SUDO_USER absent : lancer par sudo depuis ta session, pas depuis un shell root"
}

# ---- Le binaire face à Gatekeeper (docs/dev/MESURE-GATEKEEPER.md) ------------------------------------------------------------------
# Un binaire NON notarisé qui porte `com.apple.quarantine` (reçu par un navigateur, AirDrop, courriel) est SUSPENDU par macOS à son
# premier lancement : syspolicyd attend une réponse humaine, et l'auto-test d'install.sh restait figé sans un mot (mesuré, T5). D'où
# deux gardes, dans cet ordre : (1) LIRE l'attribut avant de lancer quoi que ce soit ; (2) borner l'auto-test. Ces scripts ne retirent
# JAMAIS la quarantaine ni ne touchent à Gatekeeper : c'est une protection de macOS, la décision revient à l'utilisateur
# (docs/INSTALL.md, « Gatekeeper et quarantaine »). Un test (test_install_quarantaine.py) échoue si un `xattr -d/-c/-w/-r` ou un
# `spctl` apparaît dans ces scripts.

# Délai de l'auto-test, en secondes. 20 s : le binaire, lancé sans argument, affiche son usage et sort en quelques millisecondes ;
# même sur un Mac très chargé, 20 s n'est jamais le temps d'un lancement normal. M12W_TEST_DELAI_AUTOTEST le raccourcit, en test
# seulement (M12W_TEST_SANS_ROOT=1 est requis : en production la variable est sans effet), pour qu'un test n'attende pas 20 s.
# shellcheck disable=SC2034  # lue par autotest_borne et par install.sh
DELAI_AUTOTEST=20
# shellcheck disable=SC2034  # idem, quand le test la raccourcit
if [ "${M12W_TEST_SANS_ROOT:-0}" = 1 ] && [ -n "${M12W_TEST_DELAI_AUTOTEST:-}" ]; then
    case "$M12W_TEST_DELAI_AUTOTEST" in
        0* | *[!0-9]*) echec 64 "M12W_TEST_DELAI_AUTOTEST doit être un nombre entier de secondes, 1 au moins, sans zéro de tête : « $M12W_TEST_DELAI_AUTOTEST »" ;;
        *) DELAI_AUTOTEST=$M12W_TEST_DELAI_AUTOTEST ;;
    esac
fi

# Valeur de l'attribut de quarantaine de CHEMIN (sur la sortie standard) ; code 0 s'il y est, 1 sinon. `xattr -p` rend 0 quand
# l'attribut existe et 1 quand il manque (ou que le fichier est illisible : l'appelant a déjà vérifié qu'il existe). Sans `xattr` (hors
# macOS) il n'y a pas de quarantaine à lire : code 1, et le délai de l'auto-test reste le filet. `xattr -p` plutôt que `ls -l@` : une
# valeur à lire, pas une sortie à analyser.
quarantaine_de() { # quarantaine_de CHEMIN
    command -v xattr > /dev/null 2>&1 || return 1
    xattr -p com.apple.quarantine "$1" 2> /dev/null
}

# Pause courte pour sonder un processus. `sleep 0.1` (macOS et GNU) ; à défaut d'une pause fractionnaire, une seconde.
pause_courte() { sleep 0.1 2> /dev/null || sleep 1; }

# Attend que PID n'existe plus, au plus PAS_MAX pauses courtes. Code 0 : il est mort ; 1 : il vit encore.
attendre_la_mort() { # attendre_la_mort PID PAS_MAX
    local pas=0
    while kill -0 "$1" 2> /dev/null; do
        [ "$pas" -lt "$2" ] || return 1
        pause_courte
        pas=$((pas + 1))
    done
    return 0
}

# Arrête l'auto-test en cours (AUTOTEST_PID) : TERM, puis KILL s'il vit encore après 3 s. CE pid exact, que `$!` a donné : jamais `pkill`
# ni un nom de processus (ni la filiation ni le nom ne disent à qui appartient un processus). Code 0 : il n'existe plus ; 1 : même KILL
# n'a pas suffi (processus bloqué dans le noyau). Appelée par autotest_borne au dépassement du délai ET par le piège de sortie
# d'install.sh (un SIGINT ou un SIGTERM pendant l'attente ne laisse pas un processus suspendu derrière le script).
arreter_autotest() {
    kill -0 "$AUTOTEST_PID" 2> /dev/null || return 0
    kill -TERM "$AUTOTEST_PID" 2> /dev/null
    attendre_la_mort "$AUTOTEST_PID" 30 && return 0
    kill -KILL "$AUTOTEST_PID" 2> /dev/null
    attendre_la_mort "$AUTOTEST_PID" 30
}

# Lance BIN SANS ARGUMENT (entrée /dev/null, sortie et erreur dans SORTIE) et attend au plus DELAI secondes. Pas de `timeout` (absent de
# macOS) : le binaire part en arrière-plan et on sonde `kill -0` par pauses de 0,1 s ; l'horloge est $SECONDS (une seconde de
# résolution, d'où le +1 : l'attente dure DELAI à DELAI+1 secondes, jamais moins).
#   code 0 : il a fini à temps ; son code de sortie est dans AUTOTEST_CODE, sa sortie dans SORTIE ;
#   code 1 : délai dépassé. Le pid est arrêté par arreter_autotest ; AUTOTEST_PID_TUE le garde pour le message, AUTOTEST_MORT vaut 1
#            s'il n'existe plus, 0 si même KILL n'a pas suffi (l'appelant le dit, et ne l'attend pas plus longtemps).
# AUTOTEST_PID n'est posé que pendant l'attente (le piège de sortie ne vise que lui). `disown` avant de tuer : sans lui, bash écrit
# « Terminated: 15 … » sur la sortie d'erreur quand il récolte le processus.
AUTOTEST_PID=
AUTOTEST_PID_TUE=
AUTOTEST_CODE=
AUTOTEST_MORT=
# shellcheck disable=SC2034  # AUTOTEST_PID_TUE, AUTOTEST_MORT et AUTOTEST_CODE sont lues par install.sh
autotest_borne() { # autotest_borne BIN SORTIE DELAI
    local bin=$1 sortie=$2 delai=$3 fin
    "$bin" > "$sortie" 2>&1 < /dev/null &
    AUTOTEST_PID=$!
    fin=$((SECONDS + delai + 1))
    while kill -0 "$AUTOTEST_PID" 2> /dev/null && [ "$SECONDS" -lt "$fin" ]; do
        pause_courte
    done
    if kill -0 "$AUTOTEST_PID" 2> /dev/null; then
        disown "$AUTOTEST_PID" 2> /dev/null
        AUTOTEST_PID_TUE=$AUTOTEST_PID
        if arreter_autotest; then AUTOTEST_MORT=1; else AUTOTEST_MORT=0; fi
        AUTOTEST_PID=
        return 1
    fi
    wait "$AUTOTEST_PID"
    AUTOTEST_CODE=$?
    AUTOTEST_PID=
    return 0
}

# Un nom de file CUPS sûr : lettres, chiffres, soulignés, 63 au plus. `case` et non `grep` : grep juge LIGNE par ligne, et
# « a<saut de ligne>-x » y passerait ; les lettres sont écrites en toutes lettres parce que l'intervalle `A-Z` d'un glob suit
# la locale.
nom_de_file_valide() { # nom_de_file_valide NOM
    case "$1" in
        '' | *[!abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_]*) return 1 ;;
    esac
    [ "${#1}" -le 63 ]
}

valider_file() { # valider_file NOM : sort en 64 si ce n'est pas un nom de file sûr
    nom_de_file_valide "$1" || echec 64 "nom de file invalide : « $1 » (lettres, chiffres, _ ; 63 au plus)"
}

valider_dossier() { # sous RACINE_IMP, nom commençant par pilote-hp-m12w : jamais un dossier de HP ni de macOS
    case "$1" in
        "$RACINE_IMP"/pilote-hp-m12w*) ;;
        *) echec 64 "dossier refusé : « $1 » doit être sous $RACINE_IMP et s'appeler pilote-hp-m12w…" ;;
    esac
    case "$1" in
        *..* | *' '* | */) echec 64 "dossier refusé : « $1 » (.., espace ou / final)" ;;
    esac
    # Le chemin est écrit entre guillemets dans la ligne *cupsFilter du PPD (ppd_pour_dossier) : un guillemet la fermerait avant
    # l'heure, un saut de ligne la couperait en deux.
    case "$1" in
        *'"'* | *[[:cntrl:]]*) echec 64 "dossier refusé : « $1 » (guillemet ou caractère de contrôle)" ;;
    esac
}

valider_uri() { # valider_uri URI [CODE] : une URI de périphérique CUPS, schéma://reste sans espace ni guillemet ; sort en CODE (64) sinon
    printf '%s' "$1" | grep -Eq "^[a-z][a-z0-9+.-]*://[^[:space:]\"']+\$" || echec "${2:-64}" "URI invalide : « $1 » (schéma://… sans espace ni guillemet)"
}

file_existe() { lpstat -p "$1" > /dev/null 2>&1; }

# URI du périphérique d'une file (clé device-uri de lpoptions : non traduite).
uri_de() { lpoptions -p "$1" 2> /dev/null | tr ' ' '\n' | sed -n 's/^device-uri=//p' | head -1; }

# ---- Reconnaître un modèle ----------------------------------------------------------------------------------------------------------------
# Les fonctions ci-dessous lisent M12W_MODELES (lignes `MDL|famille|nom|VID:PID|PPD du dépôt|PPD de Réglages|état`). Le MDL est le nom court
# que CUPS répète dans l'URI USB (`…M12w?serial=…`) ; il se compare sans tenir compte de la casse, mot entier : « xm12w » et « M12wx » ne sont
# aucun des modèles du tableau. Aucune ne lit un message de CUPS : seulement des URI et des noms de file.
minuscules() { printf '%s' "$1" | LC_ALL=C tr '[:upper:]' '[:lower:]'; }

# La ligne du tableau d'un MDL (sortie standard), code 0 ; code 1 si le MDL n'est pas dans le tableau.
modele_ligne() { # modele_ligne MDL
    local bas
    bas=$(minuscules "$1")
    [ -n "$bas" ] || return 1
    # Un seul `awk` (le tableau compte 35 lignes depuis la v0.3.0 : un `tr` par ligne faisait 35 processus par mot d'URI lu).
    # `-v` interprète les barres inverses : le MDL n'en contient jamais, et un MDL qui en porterait ne serait aucun de ceux du tableau.
    printf '%s\n' "$M12W_MODELES" | LC_ALL=C awk -F'|' -v bas="$bas" 'NF > 0 && tolower($1) == bas { print; trouve = 1; exit } END { exit !trouve }'
}

# Un champ de la ligne d'un MDL : 1 MDL, 2 famille, 3 nom, 4 VID:PID, 5 PPD du dépôt, 6 PPD de Réglages, 7 état (tested | untested).
modele_champ() { # modele_champ MDL RANG
    local ligne
    ligne=$(modele_ligne "$1") || return 1
    printf '%s\n' "$ligne" | cut -d'|' -f"$2"
}

# Les MDL connus, un par ligne, dans l'ordre du tableau (M12w d'abord).
mdls_connus() { printf '%s\n' "$M12W_MODELES" | cut -d'|' -f1 | grep -v '^$'; }

# Le MDL, écrit comme le tableau l'écrit (« M12w »), qu'une URI ou un nom désigne ; rien et code 1 sinon. L'URI est découpée en mots
# (tout ce qui n'est pas une lettre ou un chiffre sépare, et toute séquence « %XX » aussi : « / », « %20 », « ? », « : »…) ; le premier mot qui est un MDL connu l'emporte.
# Le numéro de série (après « ? ») n'est jamais lu : il pourrait ressembler à un modèle.
mdl_de_uri() { # mdl_de_uri URI
    local chemin mots mot ligne
    chemin=$(minuscules "${1%%\?*}")
    # « %20 » (et toute séquence %XX) sépare aussi : sans cela « %20m12w » donnerait le mot « 20m12w ».
    mots=$(printf '%s' "$chemin" | LC_ALL=C sed 's/%[0-9a-f][0-9a-f]/ /g' | LC_ALL=C tr -c 'a-z0-9' ' ')
    set -f
    for mot in $mots; do
        if ligne=$(modele_ligne "$mot"); then
            set +f
            printf '%s' "${ligne%%|*}"
            return 0
        fi
    done
    set +f
    return 1
}

# Les noms par défaut de la file HP d'origine et de notre file pour un MDL : le NOM du modèle (colonne 3 du tableau) aux espaces remplacées
# par des soulignés, comme macOS nomme la file d'une imprimante : HP_LaserJet_Pro_M12a et HP_LaserJet_Pro_M12a_natif, mais
# HP_LaserJet_Professional_P1102 et HP_LaserJet_Professional_M1132_MFP_natif (le nom de HP). Pour un MDL inconnu : le nom de la M12w de
# la v0.1.0 (jamais appelée ainsi par les scripts, qui ont validé le MDL avant).
nom_de_file_hp() { # nom_de_file_hp MDL
    local nom
    nom=$(modele_champ "$1" 3) || nom="HP LaserJet Pro $1"
    printf '%s' "$nom" | tr ' ' '_'
}
hp_defaut_de() { nom_de_file_hp "$1"; }
file_defaut_de() { printf '%s_natif' "$(nom_de_file_hp "$1")"; }

# URI d'attente du MDL : `usb://HP/HP%20LaserJet%20Pro%20M12w` (le nom du tableau, espaces codées).
uri_en_attente() { # uri_en_attente MDL
    local nom
    nom=$(modele_champ "$1" 3) || return 1
    printf 'usb://HP/%s' "$(printf '%s' "$nom" | sed 's/ /%20/g')"
}

# Le nom du fichier PPD du dépôt (dans packaging/) et celui du PPD de Réglages d'un MDL : `m12w-natif.ppd`, `HP_LaserJet_Pro_M12w_natif.ppd`.
ppd_depot_de() { local f; f=$(modele_champ "$1" 5) || return 1; printf '%s' "${f##*/}"; }
ppd_systeme_de() { modele_champ "$1" 6; }

# Les URI d'une liste (entrée standard, une par ligne) qui désignent le MDL donné ; rien sinon (code 0 toujours).
uris_du_modele() { # uris_du_modele MDL
    local u
    while IFS= read -r u; do
        [ -n "$u" ] || continue
        [ "$(mdl_de_uri "$u")" = "$1" ] && printf '%s\n' "$u"
    done
    return 0
}

# Les noms de PPD de Réglages distincts (un par modèle), un par ligne.
ppds_systeme_noms() { printf '%s\n' "$M12W_MODELES" | cut -d'|' -f6 | grep -v '^$' | sort -u; }

# URI USB des modèles connus (le tableau), LUE dans la sortie de `lpinfo -v` (entrée standard), jamais construite (revue R15). Une ligne de
# `lpinfo -v` est « classe URI » (la classe n'est pas traduite : direct, network, file). La forme réelle de l'URI RÉPÈTE la marque dans le
# modèle, `usb://HP/HP%20LaserJet%20Pro%20M12w?serial=…` ; celle qu'on aurait écrite à la main, `usb://HP/LaserJet%20Pro%20M12w`, ne désigne rien.
# On ne garde que `direct usb://<HP>/<modèle qui contient un MDL connu>…` : ni une autre marque, ni un autre modèle HP, ni la même
# imprimante vue par le réseau (dnssd), qui est l'affaire de P5.
# Sortie standard : les URI trouvées, distinctes, une par ligne (la même URI vue deux fois n'est qu'une imprimante).
# Code : 0 = UNE imprimante · 1 = aucune · 2 = plusieurs (l'appelant refuse de choisir à la place de l'utilisateur, même de deux modèles).
uri_usb_modeles() {
    local classe uri reste bas chemin nb=0 sep liste
    sep=$'\n'
    liste=$sep
    # shellcheck disable=SC2034  # `reste` absorbe la fin de ligne (un 3e champ éventuel), pour que `uri` n'en reçoive pas
    while read -r classe uri reste || [ -n "$classe" ]; do
        [ "$classe" = direct ] || continue
        bas=$(minuscules "$uri")
        case "$bas" in
            usb://hp/* | usb://hewlett-packard/*) ;;
            *) continue ;;
        esac
        # Le modèle est lu dans le CHEMIN seulement (« usb://hp/ » écarté : « hp » n'est pas un MDL de toute façon).
        chemin=${bas#usb://*/}
        mdl_de_uri "$chemin" > /dev/null || continue
        case "$liste" in *"$sep$uri$sep"*) continue ;; esac
        liste=$liste$uri$sep
        nb=$((nb + 1))
    done
    [ "$nb" -gt 0 ] || return 1
    liste=${liste#"$sep"}
    printf '%s' "$liste"
    [ "$nb" -eq 1 ] && return 0
    return 2
}

# Le numéro de série d'une URI, abrégé pour s'afficher sans le livrer : « …WXYZ » (ses 4 derniers caractères, s'il en a au moins 8),
# « …» sinon, « sans série » si l'URI n'en porte pas. Pour DISTINGUER deux imprimantes dans un message, pas pour les identifier.
serie_abregee() { # serie_abregee URI
    local q s
    q=${1#*\?}
    [ "$q" != "$1" ] || { printf 'sans série'; return 0; }
    s=$(printf '%s' "$q" | tr '&' '\n' | sed -n 's/^serial=//p' | head -1)
    if [ -z "$s" ]; then
        printf 'sans série'
    elif [ "${#s}" -ge 8 ]; then
        printf '…%s' "${s: -4}"
    else
        printf '…'
    fi
}

# Chemin du filtre raster qu'un PPD désigne (la ligne *cupsFilter de type application/vnd.cups-raster).
filtre_raster_du_ppd() {
    sed -n 's|^\*cupsFilter:[[:space:]]*"application/vnd\.cups-raster[[:space:]][0-9]*[[:space:]]\(.*\)"[[:space:]]*$|\1|p' "$1" | head -1
}

# Une file est à nous si son PPD installé porte NOTRE suffixe de nom ET désigne le filtre de NOTRE dossier.
est_a_nous() { # est_a_nous FILE DOSSIER
    local ppd="$PPD_DIR/$1.ppd"
    [ -r "$ppd" ] && grep -Fq '(natif arm64)' "$ppd" && [ "$(filtre_raster_du_ppd "$ppd")" = "$2/rastertom12w" ]
}

dossier_a_nous() { [ -d "$1" ] && [ -f "$1/$MARQUEUR" ]; }

# Empreinte de l'état de la file HP : tout ce qu'un script d'installation pourrait en changer, et rien qui bouge seul.
# lpoptions -p = état, URI, options, date du dernier changement d'état (stable tant que l'état ne change pas) ;
# lpoptions -p -l = options du PPD et leurs défauts ; puis empreintes du PPD installé et du filtre HP lui-même.
# `marker-change-time` (dernière mise à jour des niveaux d'encre, que l'imprimante peut rafraîchir seule) est écarté : aucun de
# nos scripts ne peut l'écrire, et il ferait un faux rouge. Mesuré sur la file de Sam : le reste de lpoptions -p est stable.
empreinte_hp() { # empreinte_hp NOM_HP
    local ppd="$PPD_DIR/$1.ppd" filtre
    printf '== lpoptions -p\n'
    lpoptions -p "$1" 2>&1 | sed -E 's/(^| )marker-change-time=[^ ]*//'
    printf '== lpoptions -p -l\n'
    lpoptions -p "$1" -l 2>&1
    printf '== ppd\n'
    if [ -r "$ppd" ]; then
        shasum -a 256 "$ppd" | cut -d' ' -f1
        filtre=$(filtre_raster_du_ppd "$ppd")
        printf '== filtre HP\n'
        if [ -n "$filtre" ] && [ -r "$filtre" ]; then
            shasum -a 256 "$filtre" | cut -d' ' -f1
        else
            printf 'absent\n'
        fi
    else
        printf 'absent\n'
    fi
}

# Vrai si NOM désigne la file HP, une de ses instances (NOM/Draft) ou l'un de ses travaux (NOM-482). Les noms de file CUPS ne distinguent PAS les majuscules
# (mesuré sur le Mac : `lpstat -p hp_laserjet_pro_m12w` répond pour la file HP) : la comparaison les ignore aussi, sans quoi
# `--file hp_laserjet_pro_m12w` passerait une garde qui compare à l'octet. Notre propre file (NOM_natif) commence par le nom
# HP sans le désigner : ce n'est ni l'égalité ni « NOM- » suivi de chiffres.
nom_est_hp() { # nom_est_hp NOM
    local n h chiffres
    n=$(printf '%s' "$1" | LC_ALL=C tr '[:upper:]' '[:lower:]')
    n=${n%%/*} # une instance de file (NOM/Draft) est la file elle-même
    h=$(printf '%s' "$HP" | LC_ALL=C tr '[:upper:]' '[:lower:]')
    [ "$n" = "$h" ] && return 0
    case "$n" in
        "$h"-*)
            chiffres=${n#"$h"-}
            # (`[0-9]*` n'est PAS « des chiffres » en glob : on exclut tout ce qui n'en est pas)
            case "$chiffres" in '' | *[!0-9]*) ;; *) return 0 ;; esac
            ;;
    esac
    return 1
}

# Vrai si un ARGUMENT de commande CUPS vise la file HP : son nom nu, un numéro de travail de cette file, ou l'un des deux collé
# à une option courte (`lpadmin -pNOM`, `lp -dNOM`).
vise_file_hp() { # vise_file_hp ARG
    nom_est_hp "$1" && return 0
    case "$1" in -[A-Za-z]?*) nom_est_hp "${1#-?}" && return 0 ;; esac
    return 1
}

# Toute commande qui MODIFIE CUPS passe ici. Liste fermée, et jamais la file HP en argument. `--a-blanc` : affiche sans faire.
muter() {
    case "$1" in
        lpadmin | cancel | cupsenable | cupsdisable | cupsaccept | cupsreject | lp) ;;
        *) echec 70 "garde-fou : commande « $1 » hors de la liste des commandes permises" ;;
    esac
    # Sans nom de file HP, la garde ne compare à rien : on refuse plutôt que de laisser tout passer.
    [ -n "${HP:-}" ] || echec 70 "garde-fou : nom de la file HP inconnu, « $* » refusé"
    local a
    for a in "$@"; do
        ! vise_file_hp "$a" || echec 70 "garde-fou : « $* » vise la file HP « $HP », que ces scripts ne modifient jamais"
    done
    # Seules les formes que les scripts emploient, et toutes NOMMENT une file : une commande sans file nommée vise la file PAR
    # DÉFAUT, qui est celle de HP chez Sam (`lp fichier` imprime sur HP, `cancel 482` ou `cancel -u sam` annulent ses travaux,
    # `lpadmin -d X` change la file par défaut). Aucun argument ne désigne la file HP, donc la boucle ci-dessus ne les verrait pas.
    case "$1" in
        lpadmin) { [ "${2:-}" = -p ] || [ "${2:-}" = -x ]; } && [ "$#" -ge 3 ] || echec 70 "garde-fou : « $* » : seuls « lpadmin -p NOM … » et « lpadmin -x NOM » sont permis" ;;
        cancel) [ "$#" -eq 3 ] && [ "$2" = -a ] || echec 70 "garde-fou : « $* » : seul « cancel -a NOM » est permis" ;;
        lp) [ "$#" -ge 3 ] && [ "$2" = -d ] || echec 70 "garde-fou : « $* » : « lp -d NOM … » est la seule forme permise (sans -d, c'est la file par défaut)" ;;
        *) { [ "$#" -eq 2 ] && [ "${2#-}" = "$2" ]; } || echec 70 "garde-fou : « $* » : « $1 NOM » est la seule forme permise" ;;
    esac
    # La file visée est elle-même un NOM, pas une option : `cancel -a -x` aurait la bonne forme et annulerait les travaux de TOUTES
    # les files (`-x` = tout purger), HP comprise. Sa place : 3e argument pour lpadmin, cancel et lp, 2e pour les autres.
    local cible=${2:-}
    case "$1" in lpadmin | cancel | lp) cible=${3:-} ;; esac
    nom_de_file_valide "$cible" || echec 70 "garde-fou : « $* » : « $cible » n'est pas un nom de file (lettres, chiffres, _)"
    if [ "$A_BLANC" = 1 ]; then
        dire "[à blanc] $*"
        return 0
    fi
    "$@"
}

# Pose un fichier (mode, source, destination) avec le propriétaire voulu, par écriture puis renommage : un job qui lance le
# filtre à cet instant voit l'ancien binaire ou le nouveau, jamais un binaire à moitié écrit.
poser() { # poser MODE SOURCE DESTINATION
    local mode=$1 src=$2 dst=$3 tmp
    tmp="$(dirname "$dst")/.nouveau.$$"
    # shellcheck disable=SC2086
    if ! install $DROITS_PROPRIETAIRE -m "$mode" "$src" "$tmp" || ! mv -f "$tmp" "$dst"; then
        rm -f "$tmp"
        return 1
    fi
}

# « propriétaire:groupe mode » d'un chemin (mode en octal sans zéro de tête : 755), pour le contrôle après coup. `stat -c` d'abord : sur
# BSD/macOS il échoue (option inconnue) et on passe à `stat -f` ; sur GNU, `stat -f` ne donnerait PAS ces champs (état du système de fichiers).
droits_de() { stat -c '%U:%G %a' "$1" 2> /dev/null || stat -f '%Su:%Sg %Lp' "$1" 2> /dev/null; }

# Ce que le PPD du dépôt devient pour le dossier DOSSIER : seule la ligne *cupsFilter du raster change (sed, comme docs/PPD.md le
# documente ; aucun python3). Écrit DEST. Vérifie le RÉSULTAT plutôt que de croire le sed : une seule ligne de filtre raster, qui désigne
# DOSSIER/rastertom12w, et la marque « (natif arm64) » que est_a_nous cherche. Un autre PPD (celui de HP, par exemple) est donc refusé.
ppd_pour_dossier() { # ppd_pour_dossier SOURCE DOSSIER DEST ; code 1 + message sur la sortie d'erreur si la source n'est pas notre PPD
    local src=$1 dossier=$2 dest=$3 echappe nb canon
    [ -r "$src" ] || { printf 'PPD illisible : %s\n' "$src" >&2; return 1; }
    canon=$(printf '%s' "$FILTRE_PPD_CANONIQUE" | sed 's/[][\\.*^$|]/\\&/g')
    # Dans le remplacement d'un `s|…|…|`, trois caractères sont spéciaux : « \ » (échappement), « & » (le texte trouvé) et le séparateur « | ».
    echappe=$(printf '%s' "$dossier/rastertom12w" | sed 's/[\\|&]/\\&/g')
    sed "s|^\(\*cupsFilter:[[:space:]]*\"application/vnd\.cups-raster[[:space:]][0-9]*[[:space:]]\)$canon\"|\1$echappe\"|" "$src" > "$dest" || return 1
    nb=$(grep -c '^\*cupsFilter:[[:space:]]*"application/vnd\.cups-raster[[:space:]]' "$dest")
    if [ "$nb" != 1 ]; then
        printf '%s : %s ligne(s) *cupsFilter de type raster (une seule attendue)\n' "$src" "$nb" >&2
        return 1
    fi
    if [ "$(filtre_raster_du_ppd "$dest")" != "$dossier/rastertom12w" ]; then
        printf "%s : le filtre raster n'est pas %s (ce n'est pas le PPD du dépôt, ou son chemin canonique a changé)\n" "$src" "$FILTRE_PPD_CANONIQUE" >&2
        return 1
    fi
    if ! grep -Fq '(natif arm64)' "$dest"; then
        printf '%s : la marque « (natif arm64) » manque (est_a_nous ne reconnaîtrait pas la file)\n' "$src" >&2
        return 1
    fi
}

# Le dossier d'installation est-il digne de recevoir un binaire que cupsd lancera en root ? Constat (g) de l'audit : un dossier déjà là,
# même avec notre marque, était écrit AVANT d'être contrôlé. Écrit la raison sur la sortie standard et rend 0 s'il est DOUTEUX, rend 1
# (sans rien écrire) s'il est sain : lien symbolique, pas un dossier, autre propriétaire, autre groupe, mode autre que 755 (inscriptible
# par le groupe ou les autres : n'importe qui y remplacerait le filtre), marque en lien symbolique ou d'un autre propriétaire.
# Le propriétaire attendu est root:wheel en production ; en test sans privilège, celui qui lance (cf. PROPRIETAIRE_ATTENDU).
raison_dossier_douteux() { # raison_dossier_douteux DOSSIER
    local d=$1 droits proprio reste groupe mode
    if [ -L "$d" ]; then printf "c'est un lien symbolique"; return 0; fi
    if [ ! -d "$d" ]; then printf "ce n'est pas un dossier"; return 0; fi
    droits=$(droits_de "$d") || { printf 'droits illisibles'; return 0; }
    proprio=${droits%%:*}
    reste=${droits#*:}
    groupe=${reste%% *}
    mode=${reste##* }
    [ "$proprio" = "$PROPRIETAIRE_ATTENDU" ] || { printf 'il appartient à %s (%s attendu)' "$proprio" "$PROPRIETAIRE_ATTENDU"; return 0; }
    [ -z "$GROUPE_ATTENDU" ] || [ "$groupe" = "$GROUPE_ATTENDU" ] || { printf 'son groupe est %s (%s attendu)' "$groupe" "$GROUPE_ATTENDU"; return 0; }
    [ "$mode" = 755 ] || { printf 'son mode est %s (755 attendu : inscriptible par un autre que son propriétaire, ou illisible)' "$mode"; return 0; }
    if [ -L "$d/$MARQUEUR" ]; then printf 'sa marque est un lien symbolique'; return 0; fi
    if [ -e "$d/$MARQUEUR" ]; then
        droits=$(droits_de "$d/$MARQUEUR") || { printf 'droits de la marque illisibles'; return 0; }
        proprio=${droits%%:*}
        [ "$proprio" = "$PROPRIETAIRE_ATTENDU" ] || { printf 'sa marque appartient à %s (%s attendu)' "$proprio" "$PROPRIETAIRE_ATTENDU"; return 0; }
    fi
    return 1
}

# Version de ce que l'on installe : première ligne du fichier VERSION de l'arbre (l'archive d'une version le porte), à défaut le
# `git describe` d'un clone, à défaut « inconnue ». Bornée aux lettres ASCII, chiffres et ._+- et à 64 caractères : elle est écrite dans le marqueur.
version_de() { # version_de RACINE
    local v=
    if [ -r "$1/VERSION" ]; then
        v=$(head -1 "$1/VERSION" | tr -d '\r')
    elif [ -e "$1/.git" ] && command -v git > /dev/null 2>&1; then
        v=$(git -C "$1" describe --tags --always --dirty 2> /dev/null | head -1)
    fi
    # (lettres écrites une à une : l'intervalle A-Z d'un glob suit la locale, comme pour nom_de_file_valide)
    case "$v" in '' | *[!abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._+-]*) v=inconnue ;; esac
    [ "${#v}" -le 64 ] || v=inconnue
    printf '%s' "$v"
}

# Valeur d'une clé « clé=valeur » du marqueur (première occurrence), vide si absente.
cle_du_marqueur() { # cle_du_marqueur DOSSIER CLE
    sed -n "s/^$2=//p" "$1/$MARQUEUR" 2> /dev/null | head -1
}

# Un PPD que `install.sh --sans-file` pose pour Réglages > Imprimantes : le nôtre (marque « natif arm64 ») et pas un fichier étranger du même
# nom. Rend 0 si le fichier existe, n'est pas un lien et porte notre marque. NOM : le nom du PPD (défaut : PPD_SYSTEME_NOM).
ppd_systeme_a_nous() { # ppd_systeme_a_nous [NOM]
    local f=$PPD_SYSTEME_DIR/${1:-$PPD_SYSTEME_NOM}
    [ -f "$f" ] && [ ! -L "$f" ] && grep -Fq '(natif arm64)' "$f"
}

# Ceux des PPD de Réglages (un par modèle) qui existent ET sont à nous, un nom par ligne.
ppds_systeme_a_nous() {
    local n
    for n in $(ppds_systeme_noms); do
        ppd_systeme_a_nous "$n" && printf '%s\n' "$n"
    done
    return 0
}

# Les files À NOUS (PPD « natif arm64 » visant le filtre de DOSSIER) autres que FILE : celles que l'utilisateur a ajoutées lui-même dans
# Réglages > Imprimantes avec le PPD posé par --sans-file, sous un nom que macOS a choisi. Elles perdent leur filtre à la désinstallation :
# uninstall.sh les retire avec la nôtre. Une file par ligne. Lit les PPD installés (PPD_DIR), jamais un message de CUPS.
files_a_nous_autres() { # files_a_nous_autres FILE DOSSIER
    local p nom
    for p in "$PPD_DIR"/*.ppd; do
        [ -e "$p" ] || continue
        nom=${p##*/}
        nom=${nom%.ppd}
        [ "$nom" != "$1" ] || continue
        nom_de_file_valide "$nom" || continue
        nom_est_hp "$nom" && continue
        est_a_nous "$nom" "$2" && printf '%s\n' "$nom"
    done
    return 0
}
