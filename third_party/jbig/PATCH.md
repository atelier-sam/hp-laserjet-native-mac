# JBIG-KIT 2.1 embarqué : origine et correctif

## Origine

- Archive : `jbigkit-2.1.tar.gz` (27/03/2014), https://www.cl.cam.ac.uk/~mgk25/jbigkit/download/jbigkit-2.1.tar.gz
- SHA-256 de l'archive : `de7106b6bfaf495d6865c7dd7ac6ca1381bd12e0d81405ea81e7f2167263d932`
- Licence : GPL-2.0-ou-plus (`COPYING`), auteur Markus Kuhn. Seuls `libjbig/jbig.c`, `jbig.h`, `jbig_ar.c`,
  `jbig_ar.h` et `COPYING` sont repris.
- Empreintes des fichiers d'origine : `UPSTREAM.sha256` (avant correctif).

## Le correctif (un seul appel neutralisé)

`jbig.patch`, ligne 1465 de `jbig.c` : l'appel `jbg_buf_remove_zeros()` à la fin de l'encodage d'un PSCD est retiré.
Cette fonction supprime les octets `00` de fin de chaque flux ; le filtre HP (`rastertozjs`) les **conserve**.
Sans le correctif, les chunks BID de la M12w diffèrent d'un ou plusieurs octets (mesuré sur les captures de
`captures/`). Aucune autre ligne de JBIG-KIT n'est modifiée.

Conséquence assumée : `jbg_buf_remove_zeros` devient une fonction statique inutilisée ; les fichiers de
`third_party/` se compilent donc SANS `-Werror` (voir le `Makefile`).

## Vérification hors ligne

`tools/check-vendor.sh` ré-applique le correctif à l'envers sur une copie temporaire de `jbig.c` et compare les
cinq empreintes à `UPSTREAM.sha256` : toute dérive (fichier modifié à la main, correctif déplacé) échoue.

## Pourquoi pas JBIG-KIT 2.2 ou un autre codeur

Le codage arithmétique est sensible au moindre détail : seul le code d'origine garantit l'octet exact. Toutes les
mesures d'octet exact ont été faites sur la version 2.1 (la 2.2 n'a pas été éprouvée) ; un codeur T.82 réécrit
coûterait cher pour un risque d'écart d'octet (décision : PLAN.md §1, « JBIG-KIT embarqué corrigé »).
