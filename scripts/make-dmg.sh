#!/bin/zsh
# Packs a signed (and ideally notarized and stapled) Penmail.app into a DMG in the house style,
# signs the DMG, and with --notarize notarizes and staples it too.
#
#   scripts/make-dmg.sh build/Penmail.app build/Penmail-0.1.0.dmg [--notarize]
#
# dmgbuild (pinned) runs from a venv in build/cache/venv (overridable with PENMAIL_CACHE), made on first use.
# Environment: IDENTITY, NOTARY_PROFILE (as scripts/bundle.sh).
set -euo pipefail
zmodload zsh/datetime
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

VENV="${PENMAIL_CACHE:-$PWD/build/cache}/venv"
if ! "$VENV/bin/python" -c "import dmgbuild, sys; sys.exit(dmgbuild.__version__ != '$DMGBUILD_VERSION')" 2>/dev/null; then
  python3 -m venv "$VENV"
  "$VENV/bin/pip" install -q "dmgbuild==$DMGBUILD_VERSION"
fi

T_DMG_0=$EPOCHREALTIME
VOLNAME=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleName' "$APP/Contents/Info.plist")
rm -f "$DMG"
"$VENV/bin/dmgbuild" -s scripts/dmg-settings.py -D app="${APP:A}" -D root="$PWD" "$VOLNAME" "$DMG"
# The app as people will copy it out of the DMG must verify strictly (no Finder detritus).
MNT=$(mktemp -d)
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MNT" "$DMG"
STRICT=0
codesign --verify --deep --strict "$MNT/${APP:t}" && STRICT=1
hdiutil detach -quiet "$MNT"; rmdir "$MNT"
[[ $STRICT == 1 ]] || { echo "error: ${APP:t} inside the DMG fails codesign --verify --deep --strict" >&2; exit 1; }
codesign --force --timestamp --sign "$IDENTITY" "$DMG"
codesign --verify --strict --verbose=2 "$DMG"
DMG_BUILD_SECS=$(printf '%.1f' $(( EPOCHREALTIME - T_DMG_0 )))
DMG_NOTARY_SECS=0.0

if [[ $NOTARIZE == 1 ]]; then
  T_NOTARY_0=$EPOCHREALTIME
  xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG"
  xcrun stapler validate "$DMG"
  echo "== spctl (dmg)"
  spctl -a -vv -t open --context context:primary-signature "$DMG"
  DMG_NOTARY_SECS=$(printf '%.1f' $(( EPOCHREALTIME - T_NOTARY_0 )))
fi
echo "== dmg timing: build ${DMG_BUILD_SECS}s, notarize ${DMG_NOTARY_SECS}s"
if [[ -n "${PENMAIL_TIMING_FILE:-}" ]]; then
  printf 'dmg-build\t%s\n' "$DMG_BUILD_SECS" >> "$PENMAIL_TIMING_FILE"
  printf 'dmg-notarize\t%s\n' "$DMG_NOTARY_SECS" >> "$PENMAIL_TIMING_FILE"
fi
echo "$DMG"
