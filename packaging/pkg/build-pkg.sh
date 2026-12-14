#!/bin/bash
# build-pkg.sh : builds the signed, notarized installer package build/pkg/hp-laserjet-native-mac-VERSION.pkg (macOS only; `make pkg VERSION=x.y.z`).
#
#   packaging/pkg/build-pkg.sh VERSION [--sans-notarisation]
#
# Prerequisites (all on the Mac that builds, nothing is downloaded):
#   - build/livre/rastertom12w, the arm64 filter (`make livre`);
#   - the two Developer ID certificates of the team in the login keychain:
#       "Developer ID Application: ..." (signs the filter) and "Developer ID Installer: ..." (signs the .pkg);
#   - for notarization, an App Store Connect API key: ASC_KEY_PATH (the .p8), ASC_KEY_ID, ASC_ISSUER_ID in the ENVIRONMENT
#     (never as arguments, never printed). `--sans-notarisation` stops after signing: that .pkg is NOT distributable.
# Override the identities with M12W_SIGN_APP / M12W_SIGN_INSTALLER (any substring `codesign --sign` / `productsign --sign` accept).
#
# What the package is, and why it has no payload: see scripts/postinstall. It carries the signed filter and packaging/install.sh in its
# scripts folder, and install.sh (the same script as a source install) lays everything down, with its guards.
set -eu

# Xcode tools call rsync/ditto from PATH: Homebrew's rsync breaks them (docs: "Copy failed"), so the system tools come first.
PATH=/usr/bin:/bin:/usr/sbin:/sbin
export PATH
export COPYFILE_DISABLE=1

ici=$(cd "$(dirname "$0")" && pwd)
racine=$(cd "$ici/../.." && pwd)
VERSION=${1:-}
[ -n "$VERSION" ] || { echo "usage: $0 VERSION [--sans-notarisation]" >&2; exit 64; }
case "$VERSION" in *[!0-9A-Za-z.+-]* | '') echo "bad version: $VERSION" >&2; exit 64 ;; esac
NOTARISER=1
[ "${2:-}" != --sans-notarisation ] || NOTARISER=0

SIGN_APP=${M12W_SIGN_APP:-"Developer ID Application: L'ATELIER DE SAM (YU42B35YS4)"}
SIGN_INSTALLER=${M12W_SIGN_INSTALLER:-"Developer ID Installer: L'ATELIER DE SAM (YU42B35YS4)"}
ID=fr.ateliersam.m12w-cups
BIN_SRC=$racine/build/livre/rastertom12w
OUT=$racine/build/pkg
SORTIE=$OUT/hp-laserjet-native-mac-$VERSION.pkg

[ -x "$BIN_SRC" ] || { echo "$BIN_SRC missing: run 'make livre' first" >&2; exit 66; }
if [ "$NOTARISER" = 1 ]; then
    : "${ASC_KEY_PATH:?ASC_KEY_PATH (the .p8) is required, or pass --sans-notarisation}"
    : "${ASC_KEY_ID:?ASC_KEY_ID is required}"
    : "${ASC_ISSUER_ID:?ASC_ISSUER_ID is required}"
    [ -r "$ASC_KEY_PATH" ] || { echo "ASC_KEY_PATH is not readable" >&2; exit 66; }
fi

# build/pkg is ours alone and rebuilt from nothing. An absolute, literal path, checked first: never a variable that could be empty.
[ "$OUT" = "$racine/build/pkg" ] && [ -n "$racine" ] || exit 70
rm -rf "$racine/build/pkg"
mkdir -p "$OUT/scripts/packaging" "$OUT/resources"

# 1. The filter: signed with Developer ID, hardened runtime, secure timestamp (all three are required for notarization). The copy is
# signed, the build output stays as `make livre` made it.
cp "$BIN_SRC" "$OUT/scripts/rastertom12w"
codesign --force --options runtime --timestamp --identifier "$ID.rastertom12w" --sign "$SIGN_APP" "$OUT/scripts/rastertom12w"
codesign --verify --strict "$OUT/scripts/rastertom12w"

# 2. The scripts folder: postinstall + the filter + install.sh and what it needs (same layout as the repo: it reads $ici/../VERSION): the
# library, uninstall.sh, diagnostic.sh (install.sh lays it down in /Library/Printers/pilote-hp-m12w/) and one PPD per model (35).
cp "$ici/scripts/postinstall" "$OUT/scripts/postinstall"
for f in install.sh uninstall.sh lib-m12w.sh diagnostic.sh; do cp "$racine/packaging/$f" "$OUT/scripts/packaging/$f"; done
# The PPDs (one per model: the six M11-M13, the twelve P1100, the seventeen M1130/M1210). A glob, so a model added to the table needs no edit here; the count is
# checked against the table of models, so a PPD that went missing stops the build instead of shipping a package that cannot install it.
nb_ppd=0
for f in "$racine"/packaging/*-natif.ppd; do cp "$f" "$OUT/scripts/packaging/"; nb_ppd=$((nb_ppd + 1)); done
nb_modeles=$(sed -n "/^M12W_MODELES='/,/^# <<< FIN/p" "$racine/packaging/lib-m12w.sh" | grep -c '^[^#].*|.*|.*|.*|.*|')
[ "$nb_ppd" -gt 0 ] && [ "$nb_ppd" -eq "$nb_modeles" ] || { echo "$nb_ppd PPD for $nb_modeles models in lib-m12w.sh: refusing to build" >&2; exit 65; }
printf '%s\n' "$VERSION" > "$OUT/scripts/VERSION"
chmod 0755 "$OUT/scripts/postinstall" "$OUT/scripts/rastertom12w" "$OUT/scripts/packaging/install.sh" "$OUT/scripts/packaging/uninstall.sh" "$OUT/scripts/packaging/diagnostic.sh"
# No extended attributes (com.apple.provenance, quarantine…) in the scripts folder: they would travel as `._*` AppleDouble files.
xattr -cr "$OUT/scripts" 2> /dev/null || true

# 3. Installer screens. The licence is the repository's own LICENSE (GPL).
cp "$ici"/resources/*.html "$OUT/resources/"
cp "$racine/LICENSE" "$OUT/resources/license.txt"
sed "s/@VERSION@/$VERSION/g" "$ici/distribution.xml" > "$OUT/distribution.xml"

# 4. Component (no payload), then the product archive, then the Installer signature.
pkgbuild --nopayload --scripts "$OUT/scripts" --identifier "$ID" --version "$VERSION" --install-location / "$OUT/m12w-cups-component.pkg"
productbuild --distribution "$OUT/distribution.xml" --resources "$OUT/resources" --package-path "$OUT" --version "$VERSION" "$OUT/m12w-cups-unsigned.pkg"
# M12W_KEYCHAIN (optional): a keychain that holds the Installer identity and whose key access was opened with
# `security set-key-partition-list -S apple-tool:,apple: ...`. From the login keychain, the FIRST productsign of a freshly imported key
# waits on a "wants to sign using key" dialog (no terminal output while it waits): click "Always Allow" once, or use this variable.
if [ -n "${M12W_KEYCHAIN:-}" ]; then
    productsign --sign "$SIGN_INSTALLER" --keychain "$M12W_KEYCHAIN" --timestamp "$OUT/m12w-cups-unsigned.pkg" "$SORTIE"
else
    productsign --sign "$SIGN_INSTALLER" --timestamp "$OUT/m12w-cups-unsigned.pkg" "$SORTIE"
fi
pkgutil --check-signature "$SORTIE"

# 5. Notarization (waits for Apple's verdict), then the ticket is stapled so the package also passes Gatekeeper offline.
if [ "$NOTARISER" = 1 ]; then
    xcrun notarytool submit "$SORTIE" --key "$ASC_KEY_PATH" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" \
        --wait --output-format json > "$OUT/notarisation.json"
    cat "$OUT/notarisation.json"
    grep -q '"status" *: *"Accepted"' "$OUT/notarisation.json" || { echo "notarization not accepted: see $OUT/notarisation.json" >&2; exit 1; }
    xcrun stapler staple "$SORTIE"
    xcrun stapler validate "$SORTIE"
    spctl -a -vv -t install "$SORTIE"
fi

( cd "$OUT" && shasum -a 256 "hp-laserjet-native-mac-$VERSION.pkg" | tee "hp-laserjet-native-mac-$VERSION.pkg.sha256" )
echo "built: $SORTIE"
