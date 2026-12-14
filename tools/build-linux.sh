#!/bin/bash
# Construit et éprouve le filtre sous Linux (glibc, libcups 2.4) dans un conteneur JETABLE sur un hôte Docker
# distant (celui de l'auteur est un Unraid) : le Mac n'a pas de Docker. Phase P7.
#
#   tools/build-linux.sh [--a-blanc] [--hote H] [--image I] [--cibles "all test sanitize golden"]
#                        [--memoire 3g] [--cpus 2] [--sonde URL] [--commit]
#
# Les cibles du FILTRE RUST (`test-rust`, `e2e-rust`, `golden-rust` : cargo test, les 143 e2e et le jeu d'or contre le binaire
# Rust livré) tournent dans l'image `rust:<version de rust/rust-toolchain.toml>-slim-bookworm` (même Debian 12 que l'image des
# cibles C), choisie d'elle-même quand une de ces cibles est demandée sans `--image`. Le conteneur n'a pas de réseau utile à
# cargo : il n'y a aucune dépendance à télécharger (rust/.cargo/config.toml : offline), et le script refuse de continuer si
# `rustc` n'est pas EXACTEMENT la version de rust-toolchain.toml.
#
# L'arbre envoyé est celui du disque (fichiers suivis + non suivis non ignorés), pour éprouver ce qu'on est en train
# d'écrire ; `--commit` envoie à la place le dernier commit (`git archive HEAD`), à utiliser pour une preuve datée.
# Le journal complet va dans build/linux-<date>.log et la première ligne dit quel commit (et si l'arbre était sale).
#
# POURQUOI tant de bornes : l'hôte porte ~170 conteneurs, un swap souvent plein, et des travaux lancés sans plafond y ont
# déjà couché les services de l'hôte (30/09 et 01/10). Donc, toujours :
#  - UN conteneur à la fois, avec --memory ET --memory-swap égaux (jamais d'échange), --cpus, --pids-limit, --init (sans
#    init, les zombies s'accumulent sur l'hôte), --name unique, --rm ; aucun volume, aucun port, aucun --privileged ;
#  - la mémoire disponible de l'hôte est LUE avant (au moins le double du plafond, sinon code 75, rien n'est lancé) ;
#  - une sonde (un service de l'hôte, `--sonde`) toutes les 15 s ; trois échecs de suite = on ARRÊTE notre conteneur (code 70) ;
#  - on n'arrête que le conteneur qu'on a nommé nous-mêmes, jamais un autre.
# Les tests tournent sous un utilisateur NON root (comme sur le Mac) : sous root, les tests de droits ne prouvent rien.
#
# Codes de sortie : 0 tout vert · 64 arguments · 70 sonde en échec (conteneur arrêté) ou état inattendu · 75 hôte sans
# marge de mémoire · autre = code du conteneur (la cible qui a échoué).
set -u
# Les intervalles de caractères des validations ci-dessous ([a-z]…) ne sont ASCII qu'en locale C : en UTF-8 sous macOS,
# [a-z] accepte aussi les majuscules.
export LC_ALL=C

HOTE=unraid
IMAGE=debian:12-slim
# L'image des cibles Rust : la version de rustc DOIT être celle de rust/rust-toolchain.toml (le script du conteneur le vérifie).
IMAGE_RUST=rust:1.99.1-slim-bookworm
IMAGE_DONNEE=0
CIBLES="all test sanitize golden"
MEMOIRE=3g
CPUS=2
# La sonde est l'URL (http/https) d'un service QUI TOURNE SUR LE MÊME HÔTE que le conteneur et qui répond vite : si l'hôte sature, elle
# échoue et le script arrête son conteneur. Aucune valeur par défaut (elle dépend de votre hôte) : `--sonde URL` ou M12W_SONDE_URL.
SONDE=${M12W_SONDE_URL:-}
SOURCE=arbre
A_BLANC=0

dire() { printf '%s\n' "$*"; }
echec() { # echec CODE MESSAGE
    local code=$1
    shift
    printf 'build-linux: %s\n' "$*" >&2
    exit "$code"
}

while [ $# -gt 0 ]; do
    case "$1" in
    --a-blanc) A_BLANC=1 ;;
    --commit) SOURCE=commit ;;
    --hote | --image | --cibles | --memoire | --cpus | --sonde)
        [ $# -ge 2 ] || echec 64 "$1 demande une valeur"
        case "$1" in
        --hote) HOTE=$2 ;;
        --image)
            IMAGE=$2
            IMAGE_DONNEE=1
            ;;
        --cibles) CIBLES=$2 ;;
        --memoire) MEMOIRE=$2 ;;
        --cpus) CPUS=$2 ;;
        --sonde) SONDE=$2 ;;
        esac
        shift
        ;;
    *) echec 64 "argument inconnu : $1" ;;
    esac
    shift
done

# Tout ce qui finit dans une ligne de commande distante est validé AVANT : aucune valeur ne passe par un shell sans l'être.
case "$HOTE" in
'' | -* | *[!A-Za-z0-9._-]*) echec 64 "hôte invalide : « $HOTE »" ;;
esac
case "$IMAGE" in
'' | -* | *[!a-z0-9./_:-]*) echec 64 "image invalide : « $IMAGE »" ;;
esac
# (Un motif `[1-9][0-9]*` n'est PAS « des chiffres » en glob : `*` y vaut n'importe quoi. On épluche l'unité, puis on
# exige des chiffres seuls, sans zéro de tête.)
NOMBRE=${MEMOIRE%[mg]}
case "$NOMBRE" in
'' | 0* | *[!0-9]*) echec 64 "mémoire invalide : « $MEMOIRE » (attendu : 512m, 3g…)" ;;
esac
case "${MEMOIRE#"$NOMBRE"}" in
m | g) ;;
*) echec 64 "mémoire invalide : « $MEMOIRE » (attendu : 512m, 3g…)" ;;
esac
case "$CPUS" in
[1-4]) ;;
*) echec 64 "cpus invalide : « $CPUS » (1 à 4)" ;;
esac
[ -n "$SONDE" ] || echec 64 "sonde obligatoire : --sonde URL ou M12W_SONDE_URL (URL d'un service de l'hôte Docker, voir l'en-tête du script)"
case "$SONDE" in
http://* | https://*) ;;
*) echec 64 "URL de sonde invalide : « $SONDE »" ;;
esac
case "$SONDE" in *[!A-Za-z0-9.:/_-]*) echec 64 "URL de sonde invalide : « $SONDE »" ;; esac
CIBLES_C=" all test sanitize golden e2e fuzz-smoke "
# Les cibles du filtre Rust : le même nom que la cible du Makefile qu'elles lancent (`make test-rust`, `make e2e-rust`…).
CIBLES_RUST=" test-rust e2e-rust golden-rust "
CIBLES_OK="$CIBLES_C${CIBLES_RUST# }"
[ -n "$CIBLES" ] || echec 64 "aucune cible"
# Que des mots séparés par des espaces : ni saut de ligne ni tabulation dans une valeur qui finit entre guillemets simples.
case "$CIBLES" in *[!a-z0-9\ -]*) echec 64 "cibles invalides : « $CIBLES »" ;; esac
RUST_DEMANDE=0
for c in $CIBLES; do
    case "$CIBLES_OK" in *" $c "*) ;; *) echec 64 "cible inconnue : « $c » (permises :$CIBLES_OK)" ;; esac
    case "$CIBLES_RUST" in *" $c "*) RUST_DEMANDE=1 ;; esac
done
# Une cible Rust sans `--image` : l'image qui porte cargo et la chaîne épinglée. Avec `--image`, c'est le choix de l'appelant, et le
# script du conteneur échoue net si cargo ou la bonne version de rustc y manque.
if [ "$RUST_DEMANDE" = 1 ] && [ "$IMAGE_DONNEE" = 0 ]; then IMAGE=$IMAGE_RUST; fi

# Plafond en Mo, pour le contrôle de marge de l'hôte.
case "$MEMOIRE" in
*g) PLAFOND_MO=$((NOMBRE * 1024)) ;;
*m) PLAFOND_MO=$NOMBRE ;;
esac
[ "$PLAFOND_MO" -le 6144 ] || echec 64 "plafond de mémoire trop haut : $MEMOIRE (6g au plus sur cet hôte)"
MARGE_MO=$((PLAFOND_MO * 2))

# Période de la sonde en secondes : réglable pour les tests seulement (15 s sinon).
PERIODE=${M12W_SONDE_PERIODE:-15}
case "$PERIODE" in '' | 0* | *[!0-9]*) echec 64 "M12W_SONDE_PERIODE invalide : « $PERIODE »" ;; esac

NOM="m12w-linux-$(date +%Y%m%d-%H%M%S)-$$"

# Le script exécuté DANS le conteneur. Il arrive en base64 : aucun guillemet ne traverse ssh. Son entrée standard est
# l'archive du projet (tar), lue par l'étape « tar -x ».
SCRIPT_CONTENEUR=$(
    cat <<'FIN'
set -eu
export DEBIAN_FRONTEND=noninteractive
# Racine : seulement l'installation des paquets. Tout le reste tourne sous « build », non root.
# </dev/null : apt ne doit jamais lire l'entrée standard, c'est l'archive du projet.
apt-get update -qq </dev/null
# procps : le garde mémoire (tools/garde-memoire.py) lit les processus par `ps`, absent des images « slim » ; sans lui il est AVEUGLE et
# tue la commande dès la première seconde (mesuré le 11/11 : « ARRÊT [aveugle] … duree=1.3 s » sur rust:slim, aucun test lancé).
apt-get install -y -qq --no-install-recommends build-essential libcups2-dev python3 perl ca-certificates util-linux procps </dev/null >/dev/null
useradd -m -u 1000 build
install -d -o build -g build /src
runuser -u build -- tar -x -C /src
echo "== $(. /etc/os-release && echo "$PRETTY_NAME"), $(gcc --version | head -1), libcups $(cups-config --version), $(python3 --version)"
cd /src
# Le jeu d'or lit un PPD : celui de HP n'est pas dans le dépôt (et reste sur le Mac). Le PPD minimal du dépôt
# donne les mêmes octets que le PPD de HP sur le Mac : 309 cas M11-M13 (mesuré le 23/10), puis les 66 des P1100 et M1130/M1210, gelés avec le PPD de HP de leur famille et rejoués ici avec ce même PPD minimal (375 identiques, 15/12).
export PPD_M12W=/src/tests/fixtures/m12w-min.ppd
# Les cibles du filtre Rust veulent cargo ET la chaîne EXACTE de rust/rust-toolchain.toml. Une autre version de rustc ne prouve rien sur
# celle que le projet livre : c'est un ÉCHEC net (code 70), jamais un essai « à peu près ». La chaîne vient de l'image (rustup, /usr/local) ;
# RUSTUP_TOOLCHAIN prime sur rust-toolchain.toml, qui demande aussi les cibles Apple et tenterait de les télécharger (le conteneur n'en
# a pas besoin). CARGO_HOME est un dossier de « build » : /usr/local/cargo est à root, et cargo y pose un verrou même hors ligne.
besoin_rust=0
# (Pas de `case` ici : ce texte vit dans un `$(cat <<'FIN' …)` et le bash 3.2 du Mac lit le « ) » d'un motif de case comme la fin de
# la substitution. Des `[ ]` en suite font le même travail sans cette fragilité.)
for cible in $M12W_CIBLES; do
    if [ "$cible" = test-rust ] || [ "$cible" = e2e-rust ] || [ "$cible" = golden-rust ]; then besoin_rust=1; fi
done
if [ "$besoin_rust" = 1 ]; then
    voulu=$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust/rust-toolchain.toml)
    [ -n "$voulu" ] || { echo "ÉCHEC : rust/rust-toolchain.toml ne dit pas de version (channel)" >&2; exit 70; }
    PATH="/usr/local/cargo/bin:$PATH"
    command -v cargo >/dev/null || { echo "ÉCHEC : cargo est introuvable dans cette image ; les cibles Rust veulent rust:$voulu-slim-bookworm (ou --image)" >&2; exit 70; }
    export PATH RUSTUP_TOOLCHAIN="$voulu" CARGO_HOME=/home/build/.cargo
    install -d -o build -g build "$CARGO_HOME"
    reel=$(runuser -u build -- rustc --version) || { echo "ÉCHEC : rustc $voulu ne se lance pas dans cette image" >&2; exit 70; }
    [ "${reel#"rustc $voulu "}" != "$reel" ] || { echo "ÉCHEC : rustc est « $reel », rust-toolchain.toml demande $voulu" >&2; exit 70; }
    echo "== $reel, $(runuser -u build -- cargo --version)"
fi
for cible in $M12W_CIBLES; do
    echo "== make $cible"
    # Cibles Rust en -j1 : cargo règle seul son parallélisme (tous les cpu du conteneur) ; un `-jN` de make lui passerait un jobserver
    # dont les descripteurs 3 et 4 ne sont pas ouverts dans la recette, d'où « failed to connect to jobserver » à chaque appel.
    jobs=$M12W_CPUS
    if [ "$cible" = test-rust ] || [ "$cible" = e2e-rust ] || [ "$cible" = golden-rust ]; then jobs=1; fi
    runuser -u build -- nice -n 10 make -k -j"$jobs" "$cible"
done
echo "== TOUT VERT : $M12W_CIBLES"
FIN
)
SCRIPT_B64=$(printf '%s' "$SCRIPT_CONTENEUR" | base64 | tr -d '\n')

DOCKER_OPTIONS="--rm -i --init --name $NOM --memory $MEMOIRE --memory-swap $MEMOIRE --cpus $CPUS --pids-limit 1024 -e M12W_CIBLES='$CIBLES' -e M12W_CPUS=$CPUS"
DOCKER_RUN="docker run $DOCKER_OPTIONS $IMAGE bash -c 'eval \"\$(echo $SCRIPT_B64 | base64 -d)\"'"

if [ "$A_BLANC" = 1 ]; then
    dire "build-linux (à blanc) : rien n'est lancé."
    dire "hôte : $HOTE · image : $IMAGE · cibles : $CIBLES · plafond : $MEMOIRE, $CPUS cpu · sonde : $SONDE"
    dire "nom du conteneur : $NOM · source : $SOURCE"
    dire "marge exigée sur l'hôte : $MARGE_MO Mo disponibles"
    dire "commande distante : docker run $DOCKER_OPTIONS $IMAGE bash -c '<script ci-dessous, en base64>'"
    dire "--- script exécuté dans le conteneur (entrée standard = archive du projet) ---"
    dire "$SCRIPT_CONTENEUR"
    exit 0
fi

command -v git >/dev/null || echec 70 "git introuvable"
RACINE=$(git rev-parse --show-toplevel 2>/dev/null) || echec 70 "pas dans un dépôt git"
cd "$RACINE" || echec 70 "cd $RACINE impossible"
COMMIT=$(git rev-parse --short HEAD)
if [ "$SOURCE" = arbre ] && [ -n "$(git status --porcelain --untracked-files=normal)" ]; then
    ETAT="arbre SALE (fichiers du disque, pas le commit)"
else
    ETAT="propre"
fi

install -d build
JOURNAL="build/linux-$(date +%Y%m%d-%H%M%S).log"
dire "build-linux : commit $COMMIT, $ETAT, source $SOURCE, hôte $HOTE, conteneur $NOM" | tee "$JOURNAL"

# Marge de mémoire de l'hôte, lue avant tout lancement.
DISPO_MO=$(ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOTE" "awk '/^MemAvailable:/ {print int(\$2/1024)}' /proc/meminfo" 2>/dev/null) ||
    echec 70 "lecture de la mémoire de $HOTE impossible"
case "$DISPO_MO" in '' | *[!0-9]*) echec 70 "mémoire disponible illisible : « $DISPO_MO »" ;; esac
dire "mémoire disponible sur $HOTE : $DISPO_MO Mo (exigé : $MARGE_MO Mo)" | tee -a "$JOURNAL"
[ "$DISPO_MO" -ge "$MARGE_MO" ] || echec 75 "pas assez de marge sur $HOTE ($DISPO_MO Mo < $MARGE_MO Mo) : rien n'est lancé"

FLAG_SONDE=$(mktemp -t m12w-sonde.XXXXXX) || echec 70 "mktemp impossible"
ARCHIVE_TMP=$(mktemp -t m12w-archive.XXXXXX) || echec 70 "mktemp impossible"
PID_SONDE=""
LANCE=0
# shellcheck disable=SC2329  # appelée par le trap EXIT
nettoyer() {
    [ -z "$PID_SONDE" ] || kill "$PID_SONDE" 2>/dev/null
    # Si ssh est tombé, le conteneur peut survivre : on arrête LE NÔTRE, par son nom exact, et rien d'autre. Et seulement
    # s'il a été lancé : une sortie avant le lancement n'ouvre aucune connexion de plus.
    if [ "$LANCE" = 1 ]; then
        ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOTE" "docker stop -t 5 $NOM" </dev/null >/dev/null 2>&1
    fi
    rm -f "$FLAG_SONDE" "$ARCHIVE_TMP"
}
trap nettoyer EXIT
trap 'exit 130' INT TERM

# L'archive est fabriquée ENTIÈREMENT avant d'être envoyée : le conteneur ne la lit qu'après l'installation des paquets, et
# un tar lancé en tube aurait lu les fichiers pendant ce temps (une modification faite entre-temps serait mêlée à l'envoi).
# COPYFILE_DISABLE=1 + --no-xattrs : sans eux, le tar du Mac ajoute pour chaque fichier à attribut étendu un fichier
# « ._nom » (AppleDouble) que Linux extrait comme un vrai fichier ; il a fait lire au test du jeu d'or des « ._x.ras.gz »
# en gzip (run du 23/10).
set -o pipefail
if [ "$SOURCE" = commit ]; then
    git archive --format=tar HEAD >"$ARCHIVE_TMP" || echec 70 "git archive a échoué"
else
    git ls-files -z --cached --others --exclude-standard | COPYFILE_DISABLE=1 tar --null -T - --no-xattrs -cf - >"$ARCHIVE_TMP" ||
        echec 70 "fabrication de l'archive impossible"
fi
# Lue par tarfile et non par `tar -t` : le tar du Mac MASQUE les entrées « ._* » à la lecture, justement les fautives.
NB_FICHIERS=$(python3 -I -c '
import sys, tarfile
noms = [m.name for m in tarfile.open(sys.argv[1]) if not m.isdir()]
mauvais = [n for n in noms if n.rsplit("/", 1)[-1].startswith("._")]
if mauvais:
    sys.stderr.write("fichiers AppleDouble : " + ", ".join(mauvais[:5]) + "\n")
    sys.exit(1)
print(len(noms))
' "$ARCHIVE_TMP") || echec 70 "l'archive contient des fichiers AppleDouble « ._* » (ou est illisible) : elle n'est pas envoyée"
dire "archive : $NB_FICHIERS fichiers, $(wc -c <"$ARCHIVE_TMP" | tr -d ' ') octets" | tee -a "$JOURNAL"

# Sonde : trois échecs de suite arrêtent NOTRE conteneur.
(
    echecs=0
    while :; do
        sleep "$PERIODE"
        if curl -fsS -o /dev/null --max-time 8 "$SONDE" 2>/dev/null; then echecs=0; else echecs=$((echecs + 1)); fi
        if [ "$echecs" -ge 3 ]; then
            echo "sonde en échec ($SONDE) : conteneur arrêté" >"$FLAG_SONDE"
            ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOTE" "docker stop -t 5 $NOM" </dev/null >/dev/null 2>&1
            exit 0
        fi
    done
) &
PID_SONDE=$!

LANCE=1
ssh -o BatchMode=yes -o ConnectTimeout=10 "$HOTE" "$DOCKER_RUN" <"$ARCHIVE_TMP" 2>&1 | tee -a "$JOURNAL"
RC=${PIPESTATUS[0]}
# Un code 0 ne vaut « vert » que si le script du conteneur est ALLÉ AU BOUT : il imprime « == TOUT VERT » en dernière ligne, après la
# dernière cible. Mesuré le 11/11 (e2e-rust, hôte à plus de 100 de charge) : un run a rendu 0 alors qu'une cible venait d'échouer et que
# la suivante n'avait pas commencé. Sans ce marqueur, ce 0 est refusé (70), quelle qu'en soit la cause : un faux vert coûte plus cher
# qu'un rouge de trop.
FINI=0
grep -q '^== TOUT VERT' "$JOURNAL" && FINI=1
if [ -s "$FLAG_SONDE" ] && [ "$FINI" = 0 ]; then
    tee -a "$JOURNAL" >&2 <"$FLAG_SONDE"
    RC=70
elif [ "$RC" -ne 0 ] && [ -s "$FLAG_SONDE" ]; then
    tee -a "$JOURNAL" >&2 <"$FLAG_SONDE"
    RC=70
elif [ "$RC" -eq 0 ] && [ "$FINI" = 0 ]; then
    dire "build-linux : le conteneur est sorti en 0 SANS avoir fini (pas de « == TOUT VERT ») : résultat refusé" | tee -a "$JOURNAL" >&2
    RC=70
fi
dire "build-linux : code de sortie $RC (journal : $JOURNAL)" | tee -a "$JOURNAL"
exit "$RC"
