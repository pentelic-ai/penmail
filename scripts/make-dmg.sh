#!/bin/zsh
# Packs a signed (and ideally notarized and stapled) Penmail.app into a DMG in the house style,
# signs the DMG, and with --notarize notarizes and staples it too.
#
#   scripts/make-dmg.sh build/Penmail.app build/Penmail-0.1.0.dmg [--notarize]
#
# dmgbuild (pinned) runs from a venv in ~/Library/Caches/penmail/venv, made on first use.
# Environment: IDENTITY, NOTARY_PROFILE (as scripts/bundle.sh).
set -euo pipefail
cd "${0:A:h}/.."

DMGBUILD_VERSION=2.0.0
TEAM=P3299KUW6U
IDENTITY="${IDENTITY:-Developer ID Application: Dylan Johnston ($TEAM)}"
NOTARY_PROFILE="${NOTARY_PROFILE:-pentelic-notary}"

APP="${1:?usage: make-dmg.sh <app> <dmg> [--notarize]}"
DMG="${2:?usage: make-dmg.sh <app> <dmg> [--notarize]}"
NOTARIZE=0
[[ "${3:-}" == --notarize ]] && NOTARIZE=1
[[ -d "$APP" ]] || { echo "error: $APP not found" >&2; exit 1; }

VENV="${PENMAIL_CACHE:-$HOME/Library/Caches/penmail}/venv"
if ! "$VENV/bin/python" -c "import dmgbuild, sys; sys.exit(dmgbuild.__version__ != '$DMGBUILD_VERSION')" 2>/dev/null; then
  python3 -m venv "$VENV"
  "$VENV/bin/pip" install -q "dmgbuild==$DMGBUILD_VERSION"
fi

VOLNAME=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleName' "$APP/Contents/Info.plist")
rm -f "$DMG"
"$VENV/bin/dmgbuild" -s scripts/dmg-settings.py -D app="${APP:A}" -D root="$PWD" "$VOLNAME" "$DMG"
codesign --force --timestamp --sign "$IDENTITY" "$DMG"
codesign --verify --strict --verbose=2 "$DMG"

if [[ $NOTARIZE == 1 ]]; then
  xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG"
  xcrun stapler validate "$DMG"
  echo "== spctl (dmg)"
  spctl -a -vv -t open --context context:primary-signature "$DMG"
fi
echo "$DMG"
