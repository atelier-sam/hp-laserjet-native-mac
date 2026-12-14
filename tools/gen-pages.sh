#!/bin/bash
# gen-pages.sh : fabrique les pages d'essai (PDF) qui nourrissent les deux filtres, HP et le nôtre.
#
# POURQUOI des pages écrites en PostScript plutôt qu'une capture réelle : elles sont
# reproductibles à l'octet près (même PDF => même raster => comparaison honnête), et chacune
# interroge UNE chose : géométrie (coins), niveaux de gris (gris), finesse (texte),
# compression extrême (noir, blanc).
#
# Usage : gen-pages.sh <dossier de sortie>
set -euo pipefail
out=${1:?dossier de sortie}
mkdir -p "$out"
GS=${GS:-gs}

# nom largeur hauteur (points) = *PaperDimension du PPD de la M12w
FORMATS="Letter 612 792
Legal 612 1008
A4 595 842
Executive 522 756
8.5x13Custom 612 936
A5 420 595
A6 297 420
B5JIS 516 729
16K195x270mm 553 765
16K184x260mm 522 737
16K197x273mm 558 774
Postcard 284 419
DoublePostcard 567 420
Env10 297 684
Monarch 279 540
EnvISOB5 499 709
EnvC5 459 649
EnvDL 312 624"

ps_vers_pdf() { # $1 = fichier .ps, $2 = pdf ; -dFIXEDMEDIA garde la taille déclarée par la page
  "$GS" -q -dNOPAUSE -dBATCH -dSAFER -sDEVICE=pdfwrite -dCompatibilityLevel=1.4 \
        -dAutoRotatePages=/None -sOutputFile="$2" "$1"
}

coins() { # $1 nom, $2 largeur, $3 hauteur
  cat > "$out/coins-$1.ps" <<EOF
%!PS
<< /PageSize [$2 $3] >> setpagedevice
/W $2 def /H $3 def /m 12 def
0 setgray
% carrés de 24 pt dans les quatre coins de la zone imprimable (marge 12 pt du PPD)
m m 24 24 rectfill
W m sub 24 sub m 24 24 rectfill
m H m sub 24 sub 24 24 rectfill
W m sub 24 sub H m sub 24 sub 24 24 rectfill
% cadre de 1 pt au bord de la zone imprimable, croix au centre, échelle graduée en haut
1 setlinewidth m m W m 2 mul sub H m 2 mul sub rectstroke
W 2 div 20 sub H 2 div moveto 40 0 rlineto stroke
W 2 div H 2 div 20 sub moveto 0 40 rlineto stroke
0.5 setlinewidth
0 1 20 { /i exch def 60 i 10 mul add H m sub 40 sub moveto 0 i 5 mod 0 eq {16} {8} ifelse rlineto stroke } for
/Helvetica findfont 10 scalefont setfont W 2 div 40 sub 40 moveto ($1 ${2}x${3} pt) show
showpage
EOF
  ps_vers_pdf "$out/coins-$1.ps" "$out/coins-$1.pdf"
}

while read -r nom w h; do coins "$nom" "$w" "$h"; done <<< "$FORMATS"

# --- pages A4 dédiées ---------------------------------------------------------------------
cat > "$out/blanc-A4.ps" <<'EOF'
%!PS
<< /PageSize [595 842] >> setpagedevice
showpage
EOF
cat > "$out/noir-A4.ps" <<'EOF'
%!PS
<< /PageSize [595 842] >> setpagedevice
0 setgray 0 0 595 842 rectfill
showpage
EOF
cat > "$out/gris-A4.ps" <<'EOF'
%!PS
<< /PageSize [595 842] >> setpagedevice
% 17 bandes de gris 0/16 .. 16/16, puis un dégradé continu, puis du 50 % en lignes fines
0 1 16 { /i exch def i 16 div setgray 40 700 i 30 mul sub 120 28 rectfill } for
0 1 255 { /g exch def g 255 div setgray 200 g 2 mul 100 add 20 2 rectfill } for
0 setgray 0.25 setlinewidth
0 1 79 { /k exch def 400 k 3 mul 80 add moveto 150 0 rlineto stroke } for
showpage
EOF
cat > "$out/texte-A4.ps" <<'EOF'
%!PS
<< /PageSize [595 842] >> setpagedevice
0 setgray
/ligne { /y exch def /t exch def /f exch def f findfont t scalefont setfont 40 y moveto
  (Le cœur des jours: pack my box with five dozen liquor jugs 0123456789 ÀÉÈÇ) show } def
/Helvetica 6 780 ligne /Helvetica 8 760 ligne /Times-Roman 10 735 ligne /Times-Roman 12 710 ligne
/Courier 9 685 ligne /Helvetica-Bold 14 655 ligne /Helvetica 24 610 ligne /Helvetica 48 540 ligne
0.25 setlinewidth 0 1 40 { /k exch def 40 400 k 4 mul sub moveto 400 0 rlineto stroke } for
showpage
EOF
for p in blanc noir gris texte; do ps_vers_pdf "$out/$p-A4.ps" "$out/$p-A4.pdf"; done
# Le nombre se compte sur un tableau de globs, pas avec `ls | wc` (SC2012) : un nom de fichier à retour à la ligne fausserait `ls`.
# Le glob est sans correspondance = un élément littéral ; on teste donc le premier avant de compter.
pdfs=("$out"/*.pdf)
[ -e "${pdfs[0]}" ] || { echo "gen-pages: aucun PDF écrit dans $out" >&2; exit 1; }
echo "pages d'essai écrites dans $out (${#pdfs[@]} PDF)"
