#!/bin/bash
# Vérifie hors ligne que third_party/jbig = JBIG-KIT 2.1 d'origine + le seul correctif de jbig.patch.
# Pourquoi : un fichier vendu modifié à la main sans trace casserait l'octet exact sans qu'aucun test d'unité ne le dise.
# Méthode : copie de jbig.c, correctif retiré à l'envers, puis comparaison des cinq empreintes d'origine.
set -eu
racine=$(cd "$(dirname "$0")/.." && pwd)
v="$racine/third_party/jbig"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/check-vendor.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

cp "$v"/jbig.c "$v"/jbig.h "$v"/jbig_ar.c "$v"/jbig_ar.h "$v"/COPYING "$tmp"/
# Le correctif porte des chemins a/ b/ ; on l'applique au fichier de la copie.
patch -R -s -p0 "$tmp/jbig.c" < <(sed -e 's#^--- a/third_party/jbig/jbig.c#--- jbig.c#' \
                                     -e 's#^+++ b/third_party/jbig/jbig.c#+++ jbig.c#' "$v/jbig.patch")

( cd "$tmp" && shasum -a 256 -c "$v/UPSTREAM.sha256" >/dev/null ) \
    || { echo "check-vendor: third_party/jbig a dérivé de JBIG-KIT 2.1 + jbig.patch" >&2; exit 1; }
echo "check-vendor: ok (JBIG-KIT 2.1 + jbig.patch)"
