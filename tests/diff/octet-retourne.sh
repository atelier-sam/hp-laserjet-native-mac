#!/bin/sh
# octet-retourne.sh : le TÉMOIN du triple HP = C = Rust (contrôle positif, R16).
#
# Installé sous le nom `rastertom12w` à côté de `rastertom12w.reel` (le vrai binaire Rust) et de `genras`, il fait tourner le
# vrai filtre puis RETOURNE UN OCTET de son flux avant de le rendre. Le banc (tools/banc-differentiel.py, M12W_BUILD=<ce
# dossier>) doit alors rougir sur CHAQUE cas : un banc qui ne verrait pas un octet faux ne prouverait rien quand il est vert.
#
# POURQUOI un script et pas une option du banc : le banc ne doit pas savoir qu'on le teste (modification minimale, brief
# P3.6b), et l'environnement qu'il donne au filtre est fixe (il ne passe aucune variable) : le vrai filtre se trouve donc
# à côté du script, pas dans l'environnement.
# POURQUOI pas python : le banc donne PATH=/usr/bin:/bin ; sh, dd, od, cat, rm, wc sont dans /bin ou /usr/bin.
#
# Le flux passe par un fichier à côté du script (jamais /tmp) : le descripteur 3 (canal retour, /dev/null) et stdin sont
# hérités par le vrai filtre, exactement comme le banc les donne au filtre natif.
set -u
ici=$(cd "$(dirname "$0")" && pwd)
sortie="$ici/sortie.$$"
trap 'rm -f "$sortie"' EXIT
"$ici/rastertom12w.reel" "$@" > "$sortie"
code=$?
taille=$(wc -c < "$sortie" | tr -d ' ')
if [ "$taille" -gt 0 ]; then
  # Le 121e octet du flux (ou le dernier d'un flux plus court) devient son complément à 255 : toujours un octet DIFFÉRENT.
  rang=120
  [ "$taille" -gt "$rang" ] || rang=$((taille - 1))
  ancien=$(dd if="$sortie" bs=1 skip="$rang" count=1 2>/dev/null | od -An -tu1 | tr -d ' \n')
  nouveau=$((255 - ancien))
  # shellcheck disable=SC2059 # le format est un octet octal calculé ici, pas une donnée extérieure
  printf "$(printf '\\%03o' "$nouveau")" | dd of="$sortie" bs=1 seek="$rang" conv=notrunc 2>/dev/null
fi
cat "$sortie"
exit "$code"
