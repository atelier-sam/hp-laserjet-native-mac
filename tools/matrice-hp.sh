#!/bin/bash
# matrice-hp.sh : rejoue le filtre HP d'origine sur une matrice d'options et range, pour chaque
# cas, le flux (.zjs) et son décodage sans image (.txt). Sert à DÉDUIRE la règle qui lie une
# option du PPD à un champ du flux (taille de page, résolution, densité PJL, ...) par
# différences, sans désassembler le binaire.
#
# Usage : matrice-hp.sh <dossier pages d'essai> <dossier de sortie>
set -u
ici=$(cd "$(dirname "$0")" && pwd)
pages=${1:?pages}; out=${2:?sortie}
mkdir -p "$out"
ko=0

cas() { # $1 nom, $2 pdf, $3 options CUPS, $4 copies (défaut 1)
  local nom=$1 pdf=$2 opts=$3 copies=${4:-1}
  if "$ici/capture-hp.sh" "$out/$nom.zjs" "$pages/$pdf" "$opts" "$copies" > "$out/$nom.log" 2>&1; then
    python3 -I "$ici/zjsdump.py" "$out/$nom.zjs" --sans-image > "$out/$nom.txt"
    printf 'ok   %-34s %s\n' "$nom" "$(tail -1 "$out/$nom.log")"
  else
    printf 'ECHEC %-33s %s\n' "$nom" "$(tail -1 "$out/$nom.log")"; ko=$((ko + 1))
  fi
  rm -f "$out/$nom.err"   # stderr du filtre HP : volumineux (boucle du fil de lecture), inutile ici
}

# 1. un format = une page « coins » à ses dimensions exactes
for pdf in "$pages"/coins-*.pdf; do
  f=$(basename "$pdf" .pdf); f=${f#coins-}
  cas "format-$f" "coins-$f.pdf" "PageSize=$f"
done

# 2. une option à la fois, sur A4
for r in 600x400dpi 600x600dpi; do cas "resolution-$r" coins-A4.pdf "PageSize=A4 Resolutions=$r"; done
for e in True False; do cas "econo-$e" coins-A4.pdf "PageSize=A4 EconoMode=$e"; done
for d in 1 2 3 4 5; do cas "densite-$d" coins-A4.pdf "PageSize=A4 pjlDensity=$d"; done
for j in True False; do cas "jam-$j" coins-A4.pdf "PageSize=A4 pjlJamRecovery=$j"; done
for m in Paper Light60-74g Mid-Weight96-110g Heavy111-130g ExtraHeavy131-175g TransparencyPaper LabelsPaper \
         LetterheadPaper EnvelopePaper PreprintedPaper PrepunchedPaper ColorPaper BondPaper RecycledPaper RoughPaper; do
  cas "media-$m" coins-A4.pdf "PageSize=A4 MediaType=$m"
done
for d in None DuplexNoTumble DuplexTumble; do cas "duplex-$d" coins-A4.pdf "PageSize=A4 Duplex=$d"; done
cas "copies-3" coins-A4.pdf "PageSize=A4" 3

echo "matrice terminée : $ko échec(s)"
exit $((ko > 0))
