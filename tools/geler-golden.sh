#!/bin/bash
# geler-golden.sh : gèle le JEU D'OR des tests = (raster d'entrée compressé, flux HP attendu) pour chaque cas.
#
# POURQUOI : Rosetta disparaît avec macOS 28 (~sept. 2027) et avec lui le filtre HP, notre oracle. Ce script rejoue
# chaque cas contre le filtre HP VIVANT, range l'entrée (tests/golden/entrees/<famille>/<cas>.ras.gz + .cmd) et
# VÉRIFIE que le flux obtenu est identique, octet pour octet, à la capture déjà stockée (captures/hp-<famille>/).
# Un écart = soit HP n'est pas déterministe, soit l'entrée régénérée n'est pas celle d'origine : dans les deux cas
# le cas ne doit PAS entrer dans le jeu d'or, et le script le dit.
#
# Les familles à entrée non retrouvée (recto-verso du premier jour : hp-duplex/p1..p4s) ne sont pas rejouables ;
# la famille « duplex » ci-dessous les remplace par des cas à pages DISTINCTES dont l'entrée est gardée.
#
# Usage : geler-golden.sh [famille...]   (défaut : matrice a4-defaut variantes modes sondes duplex)
set -u
ici=$(cd "$(dirname "$0")" && pwd)
racine=$(cd "$ici/.." && pwd)
ent=$racine/tests/golden/entrees
pdfs=$racine/tests/entrees
ppd=${PPD_M12W:-/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/geler-golden.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
ko=0; ok=0; neuf=0

# cas <famille> <nom> <entrée .pdf|.ras> "<options>" [copies] : rejoue contre HP, garde l'entrée, compare/stocke.
cas() {
  local fam=$1 nom=$2 entree=$3 opts=$4 copies=${5:-1}
  mkdir -p "$tmp/$fam"
  if ! GARDER_ENTREE=$ent/$fam "$ici/capture-hp.sh" "$tmp/$fam/$nom.zjs" "$entree" "$opts" "$copies" > "$tmp/$fam/$nom.log" 2>&1; then
    printf 'ECHEC %-10s %-34s (HP : %s)\n' "$fam" "$nom" "$(tail -1 "$tmp/$fam/$nom.log")"; ko=$((ko + 1)); return
  fi
  rm -f "$tmp/$fam/$nom.err"
  local stocke=$racine/captures/hp-$fam/$nom.zjs
  if [ -f "$stocke" ]; then
    if cmp -s "$stocke" "$tmp/$fam/$nom.zjs"; then ok=$((ok + 1));
    else printf 'ECART %-10s %-34s (re-capture != capture stockée)\n' "$fam" "$nom"; rm -f "$ent/$fam/$nom".*; ko=$((ko + 1)); fi
  else
    mkdir -p "$racine/captures/hp-$fam"; cp "$tmp/$fam/$nom.zjs" "$stocke"; neuf=$((neuf + 1))
    printf 'NEUF  %-10s %-34s\n' "$fam" "$nom"
  fi
}

famille_matrice() {
  GARDER_ENTREE=$ent/matrice "$ici/matrice-hp.sh" "$pdfs" "$tmp/matrice" > "$tmp/matrice.log" 2>&1 || { tail -3 "$tmp/matrice.log"; ko=$((ko + 1)); }
  for z in "$tmp"/matrice/*.zjs; do
    n=$(basename "$z" .zjs)
    if cmp -s "$z" "$racine/captures/hp-matrice/$n.zjs"; then ok=$((ok + 1)); else printf 'ECART matrice %s\n' "$n"; rm -f "$ent/matrice/$n".*; ko=$((ko + 1)); fi
  done
}

famille_a4_defaut() {
  cas a4-defaut blanc    "$pdfs/blanc-A4.pdf" "PageSize=A4"
  for t in texte gris coins noir; do cas a4-defaut "$t-A4" "$pdfs/$t-A4.pdf" "PageSize=A4"; done
}

famille_variantes() {
  for t in texte gris; do
    cas variantes "$t-A4-def"   "$pdfs/$t-A4.pdf" "PageSize=A4"
    cas variantes "$t-A4-m400"  "$pdfs/$t-A4.pdf" "PageSize=A4"
    cas variantes "$t-A4-econo" "$pdfs/$t-A4.pdf" "PageSize=A4 EconoMode=True"
    cas variantes "$t-A4-r600"  "$pdfs/$t-A4.pdf" "PageSize=A4 Resolutions=600x600dpi"
    cas variantes "$t-A4-m1200" "$pdfs/$t-A4.pdf" "PageSize=A4 Resolutions=600x600dpi"
  done
  cas variantes coins-A4-m400  "$pdfs/coins-A4.pdf" "PageSize=A4"
  cas variantes coins-A4-m1200 "$pdfs/coins-A4.pdf" "PageSize=A4 Resolutions=600x600dpi"
  modele_a4
  python3 -I "$ici/gen-raster-gris.py" "$tmp/modele-A4.ras" "$tmp/bandes256.ras" 24 > /dev/null
  cas variantes bandes256 "$tmp/bandes256.ras" "PageSize=A4"
}

# raster A4 « coins » tel que cupsfilter le produit : sert de modèle d'en-tête pour les générateurs
modele_a4() {
  [ -f "$tmp/modele-A4.ras" ] || cupsfilter -p "$ppd" -m application/vnd.cups-raster -o PageSize=A4 -n 1 \
      "$pdfs/coins-A4.pdf" > "$tmp/modele-A4.ras" 2> /dev/null
}

famille_modes() {   # cupsCompression forcé dans l'en-tête, sur les 256 bandes : quelle table de tramage, quelle RESOLUTION_Y
  modele_a4
  python3 -I "$ici/gen-raster-gris.py" "$tmp/modele-A4.ras" "$tmp/bandes256.ras" 24 > /dev/null
  for comp in 1 401; do
    python3 -I - "$tmp/bandes256.ras" "$tmp/comp$comp.ras" "$comp" <<'EOF'
import struct, sys
raw = bytearray(open(sys.argv[1], "rb").read())
struct.pack_into("<I", raw, 4 + 404, int(sys.argv[3]))      # cupsCompression : offset 404 de cups_page_header2_t
open(sys.argv[2], "wb").write(bytes(raw))
EOF
    for res in 400 600; do cas modes "comp$comp-opt$res" "$tmp/comp$comp.ras" "PageSize=A4 Resolutions=600x${res}dpi"; done
  done
}

famille_sondes() {   # une modification d'UN champ d'en-tête à la fois, sur une page A6 : voir sondes-entetes.py
  cupsfilter -p "$ppd" -m application/vnd.cups-raster -o PageSize=A6 -n 1 "$pdfs/coins-A6.pdf" > "$tmp/base-A6.ras" 2> /dev/null
  for lot in "" lot2 lot3; do
    GARDER_ENTREE=$ent/sondes python3 -I "$ici/sondes-entetes.py" "$tmp/base-A6.ras" "$tmp/sondes" $lot > "$tmp/sondes-$lot.log" 2>&1 || { tail -3 "$tmp/sondes-$lot.log"; ko=$((ko + 1)); }
  done
  for z in "$tmp"/sondes/*.zjs; do
    n=$(basename "$z" .zjs)
    if [ ! -f "$racine/captures/hp-sondes/$n.zjs" ]; then neuf=$((neuf + 1));
    elif cmp -s "$z" "$racine/captures/hp-sondes/$n.zjs"; then ok=$((ok + 1));
    else printf 'ECART sondes %s\n' "$n"; rm -f "$ent/sondes/$n".*; ko=$((ko + 1)); fi
  done
}

famille_duplex() {   # recto-verso manuel : pages DISTINCTES (modèle, blanc, gris 128, noir) pour voir l'ordre de sortie
  cupsfilter -p "$ppd" -m application/vnd.cups-raster -o PageSize=A6 -n 1 "$pdfs/coins-A6.pdf" > "$tmp/base-A6.ras" 2> /dev/null
  local fonds=(m 255 128 0)
  for n in 2 4; do
    # déclarer PUIS affecter : `local x=$(…)` masque le code de retour de la substitution (SC2155)
    local liste
    liste=$(IFS=,; echo "${fonds[*]:0:$n}")
    python3 -I "$ici/gen-raster-pages.py" "$tmp/base-A6.ras" "$tmp/dup$n.ras" "$liste"
    cas duplex "recto-verso-$n-long"  "$tmp/dup$n.ras" "PageSize=A6 sides=two-sided-long-edge"
  done
  python3 -I "$ici/gen-raster-pages.py" "$tmp/base-A6.ras" "$tmp/dup2.ras" "m,255"
  cas duplex "recto-verso-2-court" "$tmp/dup2.ras" "PageSize=A6 sides=two-sided-short-edge"
  # N IMPAIR (1, 3…) : le filtre HP plante (rc=134, « terminating due to unexpected exception » après addBlankPage) :
  # volontairement NON gelé ; notre filtre complète par une page blanche (non vérifiable contre HP).
}

familles=("$@"); [ ${#familles[@]} -gt 0 ] || familles=(matrice a4-defaut variantes modes sondes duplex)
for f in "${familles[@]}"; do
  echo "== famille $f"
  case $f in
    matrice) famille_matrice ;; a4-defaut) famille_a4_defaut ;; variantes) famille_variantes ;;
    modes) famille_modes ;; sondes) famille_sondes ;; duplex) famille_duplex ;;
    *) echo "famille inconnue : $f" >&2; ko=$((ko + 1)) ;;
  esac
done
echo "geler-golden : $ok identiques à la capture stockée, $neuf nouvelles captures, $ko écart(s)/échec(s)"
exit $((ko > 0))
