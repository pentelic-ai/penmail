#!/bin/zsh
# Builds Penmail.app: universal (arm64 + x86_64) release binary, Info.plist with the sign-in URL
# scheme, the Penmail icon, hardened runtime and a Developer ID signature; with --notarize, also
# notarization and stapling.
#
#   scripts/bundle.sh                    # production flavour: ai.pentelic.penmail, penmail://
#   scripts/bundle.sh --dev              # staging flavour:    ai.pentelic.penmail.dev, penmail-dev://
#   scripts/bundle.sh [--dev] --notarize # … then notarize (keychain profile `pentelic-notary`) and staple
#
# Keychain access group: the vault key is an iCloud Keychain item in the team access group
# P3299KUW6U.ai.pentelic.penmail, which needs the `keychain-access-groups` entitlement. macOS only
# honours that entitlement with a matching Developer ID provisioning profile embedded in the app
# (Contents/embedded.provisionprofile).
#
# - Production: the "Penmail Developer ID" profile (app id P3299KUW6U.ai.pentelic.penmail,
#   keychain-access-groups P3299KUW6U.*) is embedded from PROVISIONING_PROFILE, by default
#   ~/.config/pentelic/keys/Penmail_Developer_ID.provisionprofile. The build stops if the profile
#   is missing, expired, or for another app id.
# - Dev flavour (ai.pentelic.penmail.dev): no profile covers that app id yet, so it is signed
#   without the access group and keeps device secrets in the login keychain; the synced vault
#   key is unavailable there. Register ai.pentelic.penmail.dev with its own profile to change that.
#
# Environment: IDENTITY (signing identity), NOTARY_PROFILE, PROVISIONING_PROFILE, BUILD_NUMBER.
set -euo pipefail
cd "${0:A:h}/.."

DEV=0
NOTARIZE=0
for arg in "$@"; do
  case "$arg" in
    --dev) DEV=1 ;;
    --notarize) NOTARIZE=1 ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done

TEAM=P3299KUW6U
IDENTITY="${IDENTITY:-Developer ID Application: Dylan Johnston ($TEAM)}"
NOTARY_PROFILE="${NOTARY_PROFILE:-pentelic-notary}"
ICONSET_SRC="${ICONSET_SRC:-/Users/dylan/DEV/penmail/work/logos/r4-penmail/final/AppIcon.appiconset}"
VERSION=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="penmail"))')
BUILD="${BUILD_NUMBER:-$(git rev-list --count HEAD)}"

if [[ $DEV == 1 ]]; then
  NAME="Penmail Dev"; BUNDLE_ID=ai.pentelic.penmail.dev; SCHEME=penmail-dev; FEATURES=(--features dev)
else
  NAME="Penmail"; BUNDLE_ID=ai.pentelic.penmail; SCHEME=penmail; FEATURES=()
fi
APP="build/$NAME.app"
ZIP="build/$NAME.zip"

export MACOSX_DEPLOYMENT_TARGET=15.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build -p penmail --release --target "$target" "${FEATURES[@]}"
done

rm -rf "$APP" "$ZIP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/penmail" \
  target/aarch64-apple-darwin/release/penmail target/x86_64-apple-darwin/release/penmail
sed -e "s/@NAME@/$NAME/g" -e "s/@BUNDLE_ID@/$BUNDLE_ID/g" -e "s/@SCHEME@/$SCHEME/g" \
  -e "s/@VERSION@/$VERSION/g" -e "s/@BUILD@/$BUILD/g" bundle/Info.plist.in > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null

# The .appiconset is named for Xcode (app-icon-dark-N.png); iconutil wants icon_NxN[@2x].png.
ICONSET=build/AppIcon.iconset
rm -rf "$ICONSET" && mkdir -p "$ICONSET"
for n in 16 32 128 256 512; do
  cp "$ICONSET_SRC/app-icon-dark-$n.png" "$ICONSET/icon_${n}x${n}.png"
  cp "$ICONSET_SRC/app-icon-dark-$n@2x.png" "$ICONSET/icon_${n}x${n}@2x.png"
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

# Licences for the fonts compiled into the binary.
cp app/penmail/assets/fonts/*-OFL.txt app/penmail/assets/fonts/Inter-LICENSE.txt "$APP/Contents/Resources/"

ENTITLEMENTS=build/entitlements.plist
if [[ $DEV == 1 ]]; then
  PROFILE="${PROVISIONING_PROFILE:-}"
else
  PROFILE="${PROVISIONING_PROFILE:-$HOME/.config/pentelic/keys/Penmail_Developer_ID.provisionprofile}"
fi
if [[ -n "$PROFILE" ]]; then
  [[ -f "$PROFILE" ]] || { echo "error: provisioning profile $PROFILE not found" >&2; exit 1; }
  # The profile must be for this app id and still valid.
  PROFILE_PLIST=build/profile.plist
  security cms -D -i "$PROFILE" > "$PROFILE_PLIST"
  APPID=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.application-identifier' "$PROFILE_PLIST")
  EXPIRES=$(/usr/libexec/PlistBuddy -c 'Print :ExpirationDate' "$PROFILE_PLIST")
  rm -f "$PROFILE_PLIST"
  if [[ "$APPID" != "$TEAM.$BUNDLE_ID" ]]; then
    echo "error: $PROFILE is for $APPID, not $TEAM.$BUNDLE_ID" >&2; exit 1
  fi
  if (( $(date -j -f '%a %b %d %T %Z %Y' "$EXPIRES" +%s 2>/dev/null || echo 0) < $(date +%s) )); then
    echo "error: $PROFILE expired ($EXPIRES)" >&2; exit 1
  fi
  cp "$PROFILE" "$APP/Contents/embedded.provisionprofile"
  sed -e "s/@TEAM@/$TEAM/g" -e "s/@BUNDLE_ID@/$BUNDLE_ID/g" bundle/entitlements-keychain.plist.in > "$ENTITLEMENTS"
  echo "== embedded provisioning profile for $APPID (expires $EXPIRES)"
else
  echo "note: dev flavour, no provisioning profile: signing without the keychain access group (login keychain)" >&2
  cp bundle/entitlements.plist "$ENTITLEMENTS"
fi

codesign --force --options runtime --timestamp --entitlements "$ENTITLEMENTS" --sign "$IDENTITY" "$APP"

echo "== codesign --verify --deep --strict"
codesign --verify --deep --strict --verbose=2 "$APP"
echo "== codesign -dvv"
codesign -dvv "$APP" 2>&1 | grep -E "Identifier|Format|Authority|TeamIdentifier|Runtime|flags|Timestamp"
echo "== entitlements"
codesign -d --entitlements - --xml "$APP" 2>/dev/null | plutil -p - || true

if [[ $NOTARIZE == 1 ]]; then
  ditto -c -k --keepParent "$APP" "$ZIP"
  xcrun notarytool submit "$ZIP" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  rm -f "$ZIP" && ditto -c -k --keepParent "$APP" "$ZIP"
fi

echo "== spctl"
spctl -a -vv -t exec "$APP" || true
echo "$APP"
