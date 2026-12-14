#!/bin/sh
# par-tranche.sh : joue UNE tranche (arm64 ou x86_64) du binaire universel `rastertom12w` posé à côté de ce script.
#
# Installé sous deux noms, `rastertom12w-arm64` et `rastertom12w-x86_64` : la tranche se lit dans le NOM (tout ce qui suit le dernier
# tiret). tests/golden/run-golden.sh veut UN exécutable à lancer comme cupsd (`filtre 1 user titre copies options`) ; ce script lui
# en donne un par tranche, et `arch` force la tranche (sous Rosetta pour x86_64). `exec` : le descripteur 3 (canal retour),
# l'entrée et la sortie passent tels quels, et le code de sortie est celui du filtre.
set -eu
nom=$(basename "$0")
tranche=${nom##*-}
case "$tranche" in
  arm64 | x86_64) ;;
  *) echo "par-tranche : le nom « $nom » ne finit pas par -arm64 ni -x86_64" >&2; exit 64 ;;
esac
ici=$(cd "$(dirname "$0")" && pwd)
exec /usr/bin/arch "-$tranche" "$ici/rastertom12w" "$@"
