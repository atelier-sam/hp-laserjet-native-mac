#!/bin/bash
# run-golden.sh : rejoue le JEU D'OR contre un filtre et exige l'octet près.
#
# Pour chaque tests/golden/entrees/<famille>/<cas>.cmd : décompresse le raster gelé, lance le filtre avec les mêmes
# arguments que cupsd (job utilisateur titre copies options, raster sur stdin, PPD/DEVICE_URI dans l'environnement),
# et compare la sortie à captures/hp-<famille>/<cas>.zjs (la sortie du filtre HP d'origine).
#
# POURQUOI un script à part du filtre : il ne dépend ni de Rosetta ni du filtre HP, seulement de fichiers gelés ;
# c'est la barre qui survit à macOS 28.
#
# Usage : run-golden.sh <filtre> [famille...]        (défaut : toutes les familles gelées)
#         tests/golden/refus.txt liste (famille/cas, une par ligne, # = commentaire) les cas où HP produit un flux que
#         nous REFUSONS exprès (docs/FORMAT-ZJS-M12W.md §8) : le filtre doit alors sortir non nul sans écrire un octet.
# Env   : PPD_M12W = PPD HP lu par le filtre (défaut : le PPD de la file HP de cette machine)
# Sortie : une ligne par écart ; code 0 = tout identique, 1 = au moins un écart, 78 = environnement incomplet.
set -u
ici=$(cd "$(dirname "$0")" && pwd)
racine=$(cd "$ici/../.." && pwd)
filtre=${1:-}
[ -n "$filtre" ] && [ -x "$filtre" ] || { echo "usage: run-golden.sh <filtre exécutable> [famille...]" >&2; exit 64; }
shift
ppd=${PPD_M12W:-/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd}
[ -f "$ppd" ] || { echo "run-golden: PPD introuvable ($ppd) ; PPD_M12W=<chemin> pour le fournir" >&2; exit 78; }

tmp=$(mktemp -d "${TMPDIR:-/tmp}/run-golden.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
export PPD=$ppd CUPS_SERVERROOT=${CUPS_SERVERROOT:-/etc/cups} CUPS_DATADIR=${CUPS_DATADIR:-/usr/share/cups}
export DEVICE_URI='usb://HP/HP%20LaserJet%20Pro%20M12w?serial=0000000000000000' PRINTER=HP_LaserJet_Pro_M12w

familles=("$@")
if [ ${#familles[@]} -eq 0 ]; then
  for d in "$ici"/entrees/*/; do familles+=("$(basename "$d")"); done
fi

refus=" "
if [ -f "$ici/refus.txt" ]; then
  while IFS= read -r l; do
    case "$l" in ''|'#'*) ;; *) refus="$refus${l%%[[:space:]]*} " ;; esac
  done < "$ici/refus.txt"
fi

ok=0; ko=0; refuses=0
for fam in "${familles[@]}"; do
  for cmd in "$ici/entrees/$fam"/*.cmd; do
    [ -f "$cmd" ] || { echo "run-golden: aucun cas dans la famille $fam" >&2; ko=$((ko + 1)); continue; }
    # Séparateur \037 et non la tabulation : une tabulation est une espace pour `read`, qui avalerait un champ vide
    # (« sans-option » a des options vides) et décalerait tous les suivants. Pas \001 : c'est un octet interne de bash.
    IFS=$'\037' read -r nom opts copies user titre < <(tr '\t' '\037' < "$cmd")
    # Les fichiers se cherchent par le NOM DU FICHIER .cmd, pas par le nom écrit dedans : des sondes ne différant que par la
    # casse (EconoMode=False / =false, =True / =TRUE, pjlJamRecovery=on / =On) ont été gelées sur un disque insensible à la
    # casse, où elles se sont écrasées dans un seul fichier dont le .cmd garde le dernier nom. Le Mac s'en accommode,
    # un disque sensible à la casse (Linux) ne trouvait plus ni le raster ni la capture (5 « MANQUE », run Linux du 23/10).
    fichier=${cmd##*/}
    fichier=${fichier%.cmd}
    attendu=$racine/captures/hp-$fam/$fichier.zjs
    if [ ! -f "$attendu" ] || [ ! -f "$ici/entrees/$fam/$fichier.ras.gz" ]; then
      printf 'MANQUE %-10s %s (sortie attendue ou raster absent)\n' "$fam" "$nom"; ko=$((ko + 1)); continue
    fi
    gzip -dc "$ici/entrees/$fam/$fichier.ras.gz" > "$tmp/in.ras"
    : > "$tmp/out.zjs"
    "$filtre" 1 "$user" "$titre" "$copies" "$opts" < "$tmp/in.ras" > "$tmp/out.zjs" 2> "$tmp/out.err" 3</dev/null &
    pid=$!
    # garde-fou : un filtre qui ne rend pas la main en 120 s est un écart, pas un test qui pend. Sondage plutôt qu'un
    # « sleep 120 » en arrière-plan : le sleep orphelin garderait ouvert le tube de sortie du script.
    attente=0
    while kill -0 "$pid" 2>/dev/null; do
      attente=$((attente + 1))
      [ "$attente" -le 1200 ] || { kill -9 "$pid" 2>/dev/null; break; }
      sleep 0.1
    done
    wait "$pid" 2>/dev/null; rc=$?
    if [ "${refus#* "$fam"/"$nom" }" != "$refus" ]; then
      # refus voulu : sortie non nulle ET aucun octet (jamais un flux partiel)
      if [ "$rc" -ne 0 ] && [ ! -s "$tmp/out.zjs" ]; then
        refuses=$((refuses + 1))
      else
        printf 'ECART  %-10s %-34s (refus attendu, code %s, %s octets)\n' "$fam" "$nom" "$rc" \
          "$(wc -c < "$tmp/out.zjs" | tr -d ' ')"
        ko=$((ko + 1))
      fi
    elif [ "$rc" -eq 0 ] && cmp -s "$attendu" "$tmp/out.zjs"; then
      ok=$((ok + 1))
    else
      printf 'ECART  %-10s %-34s (code %s, %s octets, attendu %s)\n' "$fam" "$nom" "$rc" \
        "$(wc -c < "$tmp/out.zjs" | tr -d ' ')" "$(wc -c < "$attendu" | tr -d ' ')"
      ko=$((ko + 1))
    fi
  done
done
echo "run-golden : $ok identiques, $refuses refus voulus, $ko écart(s)"
[ "$ko" -eq 0 ]
