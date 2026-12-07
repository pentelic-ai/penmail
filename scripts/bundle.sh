#!/bin/zsh
# Builds Penmail.app: universal (arm64 + x86_64) release binary, Info.plist with the sign-in URL
# scheme, the Penmail icon, hardened runtime and a Developer ID signature; with --notarize, also
# notarization and stapling.
#
#   scripts/bundle.sh                           # production flavour: ai.pentelic.penmail, penmail://
#   scripts/bundle.sh --dev                     # staging flavour:    ai.pentelic.penmail.dev, penmail-dev://
#   scripts/bundle.sh [--dev] [--dist] --notarize # ... then notarize (keychain profile `pentelic-notary`) and staple
#   --dist uses Cargo's [profile.dist] (fat LTO, smaller binary, slower link).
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
# Sparkle 2 (updates): the official framework (scripts/fetch-sparkle.sh, pinned version and
# SHA-256, cached outside git) is linked and embedded in Contents/Frameworks. Signing goes inside
# out with the hardened runtime: Installer.xpc, Downloader.xpc, Autoupdate, Updater.app, the
# framework, then the app. Never --deep. docs/RELEASING.md has the whole release.
#
# Environment:
#   IDENTITY, NOTARY_PROFILE, PROVISIONING_PROFILE
#   PENTELIC_ENV      path to prod.env with GOOGLE_DESKTOP_CLIENT_ID / _SECRET (default ~/.config/pentelic/prod.env)
#   PENMAIL_GOOGLE_CLIENT_ID, PENMAIL_GOOGLE_CLIENT_SECRET  build-time Google Desktop OAuth client (read from PENTELIC_ENV)
#   ALLOW_NO_GMAIL    set to 1 to allow a production build without the Google OAuth client
#   PENMAIL_VERSION   CFBundleShortVersionString and the version the app shows (default: the crate's)
#   BUILD_NUMBER      CFBundleVersion, what Sparkle compares (default: commits on HEAD)
#   UPDATE_CHANNEL    stable (default) or beta: a beta build also takes beta items from the appcast
#   FEED_URL          SUFeedURL (default https://pentelic.ai/penmail/appcast.xml; dev appcast-dev.xml)
set -euo pipefail
zmodload zsh/datetime
ORIG_CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-}"
if [[ -n "$ORIG_CARGO_TARGET_DIR" ]]; then
  ORIG_CARGO_TARGET_DIR="${ORIG_CARGO_TARGET_DIR:A}"
fi
cd "${0:A:h}/.."

DEV=0
NOTARIZE=0
DIST=0
for arg in "$@"; do
  case "$arg" in
    --dev) DEV=1 ;;
    --notarize) NOTARIZE=1 ;;
    --dist) DIST=1 ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done

# Read only the two Google Desktop OAuth keys from prod.env (never `source`, never echo).
read_env_key() {
  local file=$1 key=$2 line="" val=""
  [[ -f "$file" ]] || return 0
  line=$( (grep -m1 "^${key}=" "$file" 2>/dev/null || true) )
  [[ -n "$line" ]] || return 0
  val=$(printf '%s' "$line" | cut -d= -f2-)
  val="${val%$'\r'}"
  if [[ ( "$val" == \"*\" && "$val" == *\" ) || ( "$val" == \'*\' && "$val" == *\' ) ]]; then
    val="${val:1:-1}"
  fi
  printf '%s' "$val"
}

PENTELIC_ENV_FILE="${PENTELIC_ENV:-$HOME/.config/pentelic/prod.env}"
if [[ -z "${PENMAIL_GOOGLE_CLIENT_ID:-}" ]]; then
  _penmail_g_id=$(read_env_key "$PENTELIC_ENV_FILE" GOOGLE_DESKTOP_CLIENT_ID)
  [[ -n "$_penmail_g_id" ]] && export PENMAIL_GOOGLE_CLIENT_ID="$_penmail_g_id"
  unset _penmail_g_id
fi
if [[ -z "${PENMAIL_GOOGLE_CLIENT_SECRET:-}" ]]; then
  _penmail_g_sec=$(read_env_key "$PENTELIC_ENV_FILE" GOOGLE_DESKTOP_CLIENT_SECRET)
  [[ -n "$_penmail_g_sec" ]] && export PENMAIL_GOOGLE_CLIENT_SECRET="$_penmail_g_sec"
  unset _penmail_g_sec
fi
if [[ -z "${PENMAIL_GOOGLE_CLIENT_ID:-}" || -z "${PENMAIL_GOOGLE_CLIENT_SECRET:-}" ]]; then
  if [[ $DEV == 0 && "${ALLOW_NO_GMAIL:-0}" != 1 ]]; then
    echo "error: GOOGLE_DESKTOP_CLIENT_ID and GOOGLE_DESKTOP_CLIENT_SECRET are required for production builds (set in $PENTELIC_ENV_FILE, or pass ALLOW_NO_GMAIL=1)" >&2
    exit 1
  fi
  echo "note: building without Google OAuth client (Gmail unavailable in this build)" >&2
  unset PENMAIL_GOOGLE_CLIENT_ID PENMAIL_GOOGLE_CLIENT_SECRET
fi

TEAM=P3299KUW6U
IDENTITY="${IDENTITY:-Developer ID Application: Dylan Johnston ($TEAM)}"
NOTARY_PROFILE="${NOTARY_PROFILE:-pentelic-notary}"
ICONSET_SRC="${ICONSET_SRC:-/Users/dylan/DEV/penmail/work/logos/r4-penmail/final/AppIcon.appiconset}"
# The Sparkle EdDSA public key (generate_keys; the private key is in the login Keychain and
# ~/.config/pentelic/keys/sparkle_ed25519_private.key, never in git).
SPARKLE_PUBLIC_KEY=g8cJfTqMGYQ41MUNAvLgQ5Hw05erlsbCSacXjyiDpLQ=
VERSION="${PENMAIL_VERSION:-$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="penmail"))')}"
BUILD="${BUILD_NUMBER:-$(git rev-list --count HEAD)}"
CHANNEL="${UPDATE_CHANNEL:-stable}"
[[ "$CHANNEL" == stable || "$CHANNEL" == beta ]] || { echo "error: UPDATE_CHANNEL must be stable or beta" >&2; exit 2; }
[[ "$BUILD" == <-> ]] || { echo "error: BUILD_NUMBER must be a whole number" >&2; exit 2; }

if [[ $DEV == 1 ]]; then
  NAME="Penmail Dev"; BUNDLE_ID=ai.pentelic.penmail.dev; SCHEME=penmail-dev; FEATURES=(--features dev)
  FEED_URL="${FEED_URL:-https://pentelic.ai/penmail/appcast-dev.xml}"
else
  NAME="Penmail"; BUNDLE_ID=ai.pentelic.penmail; SCHEME=penmail; FEATURES=()
  FEED_URL="${FEED_URL:-https://pentelic.ai/penmail/appcast.xml}"
fi
APP="build/$NAME.app"
ZIP="build/$NAME.zip"

if [[ $DIST == 1 ]]; then
  PROFILE_NAME=dist
  PROFILE_DIR=dist
  PROFILE_ARGS=(--profile dist)
else
  PROFILE_NAME=release
  PROFILE_DIR=release
  PROFILE_ARGS=(--release)
fi

TARGET_ROOT="${ORIG_CARGO_TARGET_DIR:-$PWD/target}"
ARM_TARGET_DIR="$TARGET_ROOT/rel-aarch64"
X86_TARGET_DIR="$TARGET_ROOT/rel-x86_64"

SPARKLE_DIR=$(scripts/fetch-sparkle.sh)
export PENMAIL_SPARKLE_FRAMEWORKS="$SPARKLE_DIR"
export PENMAIL_VERSION="$VERSION"
export MACOSX_DEPLOYMENT_TARGET=15.0

# Build both architectures in parallel in separate Cargo target directories so Cargo's
# build-directory lock does not serialise them, while reusing incremental artefacts across runs.
BUILD_TMP=$(mktemp -d)
trap 'rm -rf "$BUILD_TMP"' EXIT

build_arch() {
  local target=$1 target_dir=$2 log=$3 secs_file=$4
  local t0=$EPOCHREALTIME
  local rc=0
  CARGO_TARGET_DIR="$target_dir" cargo build -p penmail "${PROFILE_ARGS[@]}" --locked --target "$target" "${FEATURES[@]}" >"$log" 2>&1 || rc=$?
  printf '%.1f\n' $(( EPOCHREALTIME - t0 )) > "$secs_file"
  return $rc
}

T_BUILD_0=$EPOCHREALTIME
build_arch aarch64-apple-darwin "$ARM_TARGET_DIR" "$BUILD_TMP/aarch64.log" "$BUILD_TMP/aarch64.secs" &
PID_ARM=$!
build_arch x86_64-apple-darwin "$X86_TARGET_DIR" "$BUILD_TMP/x86_64.log" "$BUILD_TMP/x86_64.secs" &
PID_X86=$!

RC_ARM=0; wait "$PID_ARM" || RC_ARM=$?
RC_X86=0; wait "$PID_X86" || RC_X86=$?
BUILD_SECS=$(printf '%.1f' $(( EPOCHREALTIME - T_BUILD_0 )))
ARM_SECS=$(cat "$BUILD_TMP/aarch64.secs" 2>/dev/null || echo 0.0)
X86_SECS=$(cat "$BUILD_TMP/x86_64.secs" 2>/dev/null || echo 0.0)

echo "== build aarch64-apple-darwin ($PROFILE_NAME, ${ARM_SECS}s)"
cat "$BUILD_TMP/aarch64.log"
echo "== build x86_64-apple-darwin ($PROFILE_NAME, ${X86_SECS}s)"
cat "$BUILD_TMP/x86_64.log"
echo "== build universal ($PROFILE_NAME) done in ${BUILD_SECS}s"

if (( RC_ARM != 0 || RC_X86 != 0 )); then
  echo "error: build failed (aarch64=$RC_ARM, x86_64=$RC_X86)" >&2
  exit 1
fi

T_SIGN_0=$EPOCHREALTIME
rm -rf "$APP" "$ZIP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks"
lipo -create -output "$APP/Contents/MacOS/penmail" \
  "$ARM_TARGET_DIR/aarch64-apple-darwin/$PROFILE_DIR/penmail" \
  "$X86_TARGET_DIR/x86_64-apple-darwin/$PROFILE_DIR/penmail"
otool -L "$APP/Contents/MacOS/penmail" | grep -q '@rpath/Sparkle.framework' \
  || { echo "error: penmail is not linked against Sparkle.framework" >&2; exit 1; }
# ditto keeps the framework's symlinks, which its signature covers.
ditto "$SPARKLE_DIR/Sparkle.framework" "$APP/Contents/Frameworks/Sparkle.framework"
cp "$SPARKLE_DIR/LICENSE" "$APP/Contents/Resources/Sparkle-LICENSE.txt"
sed -e "s/@NAME@/$NAME/g" -e "s/@BUNDLE_ID@/$BUNDLE_ID/g" -e "s/@SCHEME@/$SCHEME/g" \
  -e "s/@VERSION@/$VERSION/g" -e "s/@BUILD@/$BUILD/g" -e "s|@FEED_URL@|$FEED_URL|g" \
  -e "s|@ED_KEY@|$SPARKLE_PUBLIC_KEY|g" -e "s/@CHANNEL@/$CHANNEL/g" bundle/Info.plist.in > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist" >/dev/null
echo "== $NAME $VERSION ($BUILD), $CHANNEL channel, feed $FEED_URL"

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

# Inside out, as Sparkle documents (sparkle-project.org/documentation/sandboxing): each helper
# with the hardened runtime and a secure timestamp, the Downloader keeping its own entitlements.
SPARKLE=$APP/Contents/Frameworks/Sparkle.framework
sign() { codesign --force --options runtime --timestamp --sign "$IDENTITY" "$@"; }
sign "$SPARKLE/Versions/B/XPCServices/Installer.xpc"
sign --preserve-metadata=entitlements "$SPARKLE/Versions/B/XPCServices/Downloader.xpc"
sign "$SPARKLE/Versions/B/Autoupdate"
sign "$SPARKLE/Versions/B/Updater.app"
sign "$SPARKLE"
sign --entitlements "$ENTITLEMENTS" "$APP"

echo "== codesign --verify --deep --strict"
codesign --verify --deep --strict --verbose=2 "$APP"
echo "== codesign -dvv"
codesign -dvv "$APP" 2>&1 | grep -E "Identifier|Format|Authority|TeamIdentifier|Runtime|flags|Timestamp"
echo "== entitlements"
codesign -d --entitlements - --xml "$APP" 2>/dev/null | plutil -p - || true

SIGN_SECS=$(printf '%.1f' $(( EPOCHREALTIME - T_SIGN_0 )))
NOTARY_SECS=0.0
if [[ $NOTARIZE == 1 ]]; then
  T_NOTARY_0=$EPOCHREALTIME
  ditto -c -k --keepParent "$APP" "$ZIP"
  xcrun notarytool submit "$ZIP" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  rm -f "$ZIP" && ditto -c -k --keepParent "$APP" "$ZIP"
  NOTARY_SECS=$(printf '%.1f' $(( EPOCHREALTIME - T_NOTARY_0 )))
fi

echo "== spctl"
spctl -a -vv -t exec "$APP" || true
echo "== bundle timing: build ${BUILD_SECS}s (arm64 ${ARM_SECS}s, x86_64 ${X86_SECS}s), sign ${SIGN_SECS}s, notarize ${NOTARY_SECS}s"
if [[ -n "${PENMAIL_TIMING_FILE:-}" ]]; then
  printf 'bundle-build\t%s\n' "$BUILD_SECS" >> "$PENMAIL_TIMING_FILE"
  printf 'bundle-sign\t%s\n' "$SIGN_SECS" >> "$PENMAIL_TIMING_FILE"
  printf 'bundle-notarize\t%s\n' "$NOTARY_SECS" >> "$PENMAIL_TIMING_FILE"
fi
echo "$APP"
