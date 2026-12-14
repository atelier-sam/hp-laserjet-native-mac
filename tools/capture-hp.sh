#!/bin/bash
# capture-hp.sh : fait tourner le filtre HP d'origine (x86_64, sous Rosetta) sur un travail
# et range son flux ZjStream dans un fichier. RIEN n'est envoyé à une imprimante.
#
# Usage : capture-hp.sh <sortie.zjs> <entrée.pdf|entrée.ras> "<options CUPS>" [copies]
#   options CUPS : chaîne comme CUPS la passe en argv[5] ("PageSize=A4 EconoMode=True")
#
# POURQUOI ces garde-fous (mesurés le 23/10/2026) :
#  - le filtre HP ouvre un fil de lecture sur le canal retour (fd 3) et ne se termine pas
#    seul tant que l'imprimante ne répond pas : le flux est complet dès "@PJL EOJ", on
#    arrête alors NOTRE processus (pid noté, jamais de pkill par nom).
#  - sans DEVICE_URI il plante (segfault dans initReadThread) ; l'URI n'est jamais ouverte
#    ici, fd 3 et fd 4 pointent sur /dev/null.
set -u
sortie=$1; entree=$2; options=${3:-}; copies=${4:-1}
ppd=${PPD_M12W:-/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd}
filtre=${FILTRE_HP:-/Library/Printers/hp/laserjet/M11_M12_M13series/hpRaster.bundle/Contents/MacOS/rastertozjs}
delai=${DELAI_CAPTURE:-180}

tmp=$(mktemp -d "${TMPDIR:-/tmp}/capture-hp.XXXXXX") || exit 70
trap 'rm -rf "$tmp"' EXIT

case $entree in
  *.pdf) # CUPS raster tel que cgpdftoraster le produit pour ce PPD et ces options
    cupsfilter -p "$ppd" -m application/vnd.cups-raster ${options:+-o "$options"} -n "$copies" "$entree" \
      > "$tmp/in.ras" 2> "$tmp/cupsfilter.err" || { cat "$tmp/cupsfilter.err" >&2; exit 71; } ;;
  *.ras) cp "$entree" "$tmp/in.ras" ;;
  *) echo "capture-hp: entrée .pdf ou .ras attendue" >&2; exit 64 ;;
esac

# Gel des entrées (golden) : GARDER_ENTREE=<dossier> range le raster d'entrée compressé (gzip -n : sans date, donc
# reproductible) et la commande qui l'a produit. POURQUOI : Rosetta disparaît avec macOS 28, et cupsfilter pourrait
# changer de raster ; le couple (entrée gelée, sortie HP gelée) rejoue le cas sans l'un ni l'autre.
if [ -n "${GARDER_ENTREE:-}" ]; then
  mkdir -p "$GARDER_ENTREE"
  nom=$(basename "${sortie%.zjs}")
  gzip -9 -n -c "$tmp/in.ras" > "$GARDER_ENTREE/$nom.ras.gz"
  printf '%s\t%s\t%s\t%s\t%s\n' "$nom" "$options" "$copies" "${UTILISATEUR:-sam}" "${TITRE:-essai}" > "$GARDER_ENTREE/$nom.cmd"
fi

export PPD=$ppd CUPS_SERVERROOT=/private/etc/cups CUPS_DATADIR=/usr/share/cups
# URI et nom de file « de façade » : le filtre exige DEVICE_URI mais ne l'ouvre jamais ici. Une famille qui n'est pas la M12w donne
# les siens (URI_CAPTURE, FILE_CAPTURE) : ainsi le filtre HP voit le nom de SON modèle, comme sous cupsd (v0.3.0, P1100 et M1130/M1210).
export DEVICE_URI=${URI_CAPTURE:-'usb://HP/HP%20LaserJet%20Pro%20M12w?serial=0000000000000000'} PRINTER=${FILE_CAPTURE:-HP_LaserJet_Pro_M12w}
: > "$sortie"
"$filtre" 1 "${UTILISATEUR:-sam}" "${TITRE:-essai}" "$copies" "$options" < "$tmp/in.ras" > "$sortie" 2> "${sortie%.zjs}.err" 3</dev/null 4</dev/null &
pid=$!
debut=$SECONDS
while kill -0 "$pid" 2>/dev/null; do
  if tail -c 64 "$sortie" 2>/dev/null | grep -aq 'PJL EOJ'; then
    sleep 1                       # laisse le temps au dernier écrit
    kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
    echo "ok $(wc -c < "$sortie") octets en $((SECONDS - debut)) s : $sortie"
    exit 0
  fi
  if (( SECONDS - debut > delai )); then
    kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
    echo "capture-hp: délai de ${delai} s dépassé (sortie $(wc -c < "$sortie") octets)" >&2
    exit 72
  fi
  sleep 1
done
wait "$pid"; rc=$?
echo "capture-hp: le filtre s'est terminé de lui-même (rc=$rc), sortie $(wc -c < "$sortie") octets" >&2
tail -c 64 "$sortie" | grep -aq 'PJL EOJ' && exit 0 || exit 73
