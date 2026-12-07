#!/bin/zsh
# Releases Penmail from this Mac. No hosted CI: everything runs here (docs/RELEASING.md).
#
#   scripts/release.sh <version> [--channel beta|stable] [--draft] [--dry-run] [--dist]
#
#   1. Checks for a clean tree on main, in sync with origin.
#   2. Runs scripts/check.sh (fmt, clippy, tests).
#   3. Sets the version: CFBundleShortVersionString = <version>, CFBundleVersion = commits on
#      HEAD (always increasing on main; Sparkle compares this number).
#   4. Bundles, signs, notarizes and staples Penmail.app (scripts/bundle.sh), then builds,
#      signs, notarizes and staples Penmail-<version>.dmg (scripts/make-dmg.sh).
#   5. Signs the DMG for Sparkle (EdDSA, sign_update) and adds it to the appcast, with the
#      release notes from CHANGELOG.md's "## <version>" section; signs the whole feed.
#   6. Creates the GitHub release v<version> with the DMG (a prerelease on the beta channel;
#      --draft keeps it a draft).
#   7. Commits the appcast to a branch in the website repo. Publishing the site (its own
#      scripts/release.sh) is what makes the update live.
#
# --dry-run skips steps 1, 6 and 7: it may run on a branch or a dirty tree, and it writes the
# appcast to build/release/<version>/ instead. Anything else is the same, notarization included.
#
# Environment: SITE_REPO (default /Users/dylan/DEV/pentelic.ai/site), SPARKLE_KEY_FILE (the
# EdDSA private key; default: the login Keychain), DOWNLOAD_URL_BASE, plus scripts/bundle.sh's.
set -euo pipefail
zmodload zsh/datetime
cd "${0:A:h}/.."

VERSION=""
CHANNEL=stable
DRAFT=0
DRY=0
DIST=0
while (( $# )); do
  case "$1" in
    --channel) CHANNEL="${2:-}"; shift ;;
    --channel=*) CHANNEL="${1#--channel=}" ;;
    --draft) DRAFT=1 ;;
    --dry-run) DRY=1 ;;
    --dist) DIST=1 ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) [[ -z "$VERSION" ]] || { echo "one version only" >&2; exit 2; }; VERSION="$1" ;;
  esac
  shift
done
[[ -n "$VERSION" ]] || { echo "usage: scripts/release.sh <version> [--channel beta|stable] [--draft] [--dry-run] [--dist]" >&2; exit 2; }
[[ "$VERSION" =~ '^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?$' ]] \
  || { echo "error: version must look like 1.2.3 or 1.2.3-beta.4" >&2; exit 2; }
[[ "$CHANNEL" == stable || "$CHANNEL" == beta ]] || { echo "error: --channel is beta or stable" >&2; exit 2; }
if [[ "$VERSION" == *-* && "$CHANNEL" == stable ]]; then
  echo "error: $VERSION is a prerelease; release it with --channel beta" >&2; exit 2
fi

REPO=pentelic-ai/penmail
TAG="v$VERSION"
SITE_REPO="${SITE_REPO:-/Users/dylan/DEV/pentelic.ai/site}"
DOWNLOAD_URL_BASE="${DOWNLOAD_URL_BASE:-https://github.com/$REPO/releases/download}"
# One feed for both channels: beta items carry <sparkle:channel>beta</sparkle:channel>.
APPCAST_NAME=appcast.xml
OUT="build/release/$VERSION"
DMG="$OUT/Penmail-$VERSION.dmg"
NOTES="$OUT/notes.md"
step() { print -P "\n%B== $*%b"; }
fmt_min_sec() {
  local whole=$(printf '%.0f' "$1")
  printf '%dm %ds' $(( whole / 60 )) $(( whole % 60 ))
}
step_time() {
  local label=$1 t0=$2
  local -F dt=$(( EPOCHREALTIME - t0 ))
  echo "-- $label: $(fmt_min_sec "$dt")"
}
timing_sum() {
  local -F sum=0.0
  local key val want
  while IFS=$'\t' read -r key val; do
    for want in "$@"; do
      if [[ "$key" == "$want" ]]; then
        sum=$(( sum + val ))
      fi
    done
  done < "$TIMING_FILE"
  printf '%.1f' "$sum"
}

START_ALL=$EPOCHREALTIME
TIMING_FILE=$(mktemp)
trap 'rm -f "$TIMING_FILE"' EXIT
export PENMAIL_TIMING_FILE="$TIMING_FILE"

# 1. A clean main that matches origin.
if [[ $DRY == 0 ]]; then
  step "1/7 clean tree on main"
  [[ "$(git rev-parse --abbrev-ref HEAD)" == main ]] || { echo "error: release from main" >&2; exit 1; }
  [[ -z "$(git status --porcelain)" ]] || { echo "error: the tree is not clean" >&2; git status --short; exit 1; }
  git fetch -q origin main
  [[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] || { echo "error: main is not origin/main" >&2; exit 1; }
  if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null || gh release view "$TAG" -R "$REPO" >/dev/null 2>&1; then
    echo "error: $TAG already exists" >&2; exit 1
  fi
else
  step "1/7 dry run: skipping the clean-tree check"
fi

# Release notes: the CHANGELOG section for this version, checked before anything slow runs.
mkdir -p "$OUT"
python3 - "$VERSION" "$NOTES" "$DRY" <<'PY'
import re, sys
version, out, dry = sys.argv[1:4]
text = open("CHANGELOG.md").read()
section = lambda v: re.search(rf"^## \[?{re.escape(v)}\]?[^\n]*\n(.*?)(?=^## |\Z)", text, re.S | re.M)
m = section(version)
if (not m or not m.group(1).strip()) and dry == "1":
    # A dry run may preview the notes that are still under "Unreleased".
    m = section("Unreleased")
    print(f'note: no "## {version}" section; the dry run uses "## Unreleased"', file=sys.stderr)
if not m or not m.group(1).strip():
    sys.exit(f'error: CHANGELOG.md has no "## {version}" section with notes')
open(out, "w").write(m.group(1).strip() + "\n")
PY

# 2. The gate. 3+4a. Version, bundle, sign, notarize, staple.
BUILD=$(git rev-list --count HEAD)
export PENMAIL_VERSION="$VERSION" BUILD_NUMBER="$BUILD" UPDATE_CHANNEL="$CHANNEL"
CHECK_ARGS=(--release --notarize)
[[ $DIST == 1 ]] && CHECK_ARGS+=(--dist)
T_STEP=$EPOCHREALTIME
step "2/7 scripts/check.sh ${CHECK_ARGS[*]} ($VERSION, build $BUILD, $CHANNEL)"
scripts/check.sh "${CHECK_ARGS[@]}"
SUMMARY=$(ls -td .local-ci/*/ | head -1)summary.json
BUNDLE_BUILD_S=$(timing_sum bundle-build)
BUNDLE_SIGN_S=$(timing_sum bundle-sign)
BUNDLE_NOTARY_S=$(timing_sum bundle-notarize)
echo "-- 2/7 check + bundle: $(fmt_min_sec $(( EPOCHREALTIME - T_STEP ))) (compile $(fmt_min_sec "$BUNDLE_BUILD_S"), sign $(fmt_min_sec "$BUNDLE_SIGN_S"), notarize $(fmt_min_sec "$BUNDLE_NOTARY_S"))"

APP=build/Penmail.app
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist")" == "$VERSION" ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$APP/Contents/Info.plist")" == "$BUILD" ]]

# 4b. The DMG.
T_STEP=$EPOCHREALTIME
step "4/7 DMG: build, sign, notarize, staple"
scripts/make-dmg.sh "$APP" "$DMG" --notarize
step_time "4/7 DMG" "$T_STEP"

T_STEP=$EPOCHREALTIME
step "verify"
codesign --verify --deep --strict --verbose=2 "$APP"
spctl -a -vv -t exec "$APP"
spctl -a -vv -t open --context context:primary-signature "$DMG"
xcrun stapler validate "$APP"
xcrun stapler validate "$DMG"
step_time "verify" "$T_STEP"

# 5. Sparkle: the update's EdDSA signature, the appcast item, the feed signature.
T_STEP=$EPOCHREALTIME
step "5/7 appcast"
SPARKLE_DIR=$(scripts/fetch-sparkle.sh)
KEY_ARGS=()
[[ -n "${SPARKLE_KEY_FILE:-}" ]] && KEY_ARGS=(--ed-key-file "$SPARKLE_KEY_FILE")
ED_SIG=$("$SPARKLE_DIR/bin/sign_update" "${KEY_ARGS[@]}" -p "$DMG")
LENGTH=$(stat -f %z "$DMG")
if [[ $DRY == 1 ]]; then
  APPCAST="$OUT/$APPCAST_NAME"
  [[ -f "$SITE_REPO/public/penmail/$APPCAST_NAME" ]] && cp "$SITE_REPO/public/penmail/$APPCAST_NAME" "$APPCAST"
else
  git -C "$SITE_REPO" diff --quiet && git -C "$SITE_REPO" diff --cached --quiet \
    || { echo "error: $SITE_REPO has uncommitted changes" >&2; exit 1; }
  git -C "$SITE_REPO" fetch -q origin main
  SITE_BRANCH="penmail/appcast-$VERSION"
  git -C "$SITE_REPO" switch -q -c "$SITE_BRANCH" origin/main
  mkdir -p "$SITE_REPO/public/penmail"
  APPCAST="$SITE_REPO/public/penmail/$APPCAST_NAME"
fi
python3 scripts/appcast.py --appcast "$APPCAST" --version "$VERSION" --build "$BUILD" --channel "$CHANNEL" \
  --url "$DOWNLOAD_URL_BASE/$TAG/Penmail-$VERSION.dmg" --length "$LENGTH" --ed-signature "$ED_SIG" \
  --notes "$NOTES" --link "https://github.com/$REPO/releases/tag/$TAG"
"$SPARKLE_DIR/bin/sign_update" "${KEY_ARGS[@]}" "$APPCAST"
"$SPARKLE_DIR/bin/sign_update" "${KEY_ARGS[@]}" --verify "$APPCAST"
"$SPARKLE_DIR/bin/sign_update" "${KEY_ARGS[@]}" --verify "$DMG" "$ED_SIG"
shasum -a 256 "$DMG" > "$DMG.sha256"
step_time "5/7 appcast" "$T_STEP"

typeset -F PRE_PUBLISH_SECS=$(( EPOCHREALTIME - START_ALL ))
typeset -F NOTARIZE_TOTAL=$(timing_sum bundle-notarize dmg-notarize)
typeset -F BUILD_TOTAL=$(( PRE_PUBLISH_SECS - NOTARIZE_TOTAL ))
if (( BUILD_TOTAL < 0 )); then
  BUILD_TOTAL=0.0
fi
TIMING_SUMMARY="build $(fmt_min_sec "$BUILD_TOTAL"), notarize $(fmt_min_sec "$NOTARIZE_TOTAL")"

if [[ $DRY == 1 ]]; then
  step "dry run done"
  echo "dmg:     $DMG"
  echo "appcast: $APPCAST"
  echo "notes:   $NOTES"
  echo "check:   $SUMMARY"
  echo "$TIMING_SUMMARY"
  exit 0
fi

# 6. GitHub release.
T_STEP=$EPOCHREALTIME
step "6/7 GitHub release $TAG"
GH_ARGS=(--title "Penmail $VERSION" --notes-file "$NOTES" --target "$(git rev-parse HEAD)")
[[ "$CHANNEL" == beta ]] && GH_ARGS+=(--prerelease)
[[ $DRAFT == 1 ]] && GH_ARGS+=(--draft)
gh release create "$TAG" "$DMG" "$DMG.sha256" -R "$REPO" "${GH_ARGS[@]}"
step_time "6/7 GitHub release" "$T_STEP"

# 7. The appcast, on a branch in the site repo.
T_STEP=$EPOCHREALTIME
step "7/7 appcast → $SITE_REPO ($SITE_BRANCH)"
git -C "$SITE_REPO" add "public/penmail/$APPCAST_NAME"
git -C "$SITE_REPO" commit -q -m "Penmail $VERSION appcast ($CHANNEL, build $BUILD)"
git -C "$SITE_REPO" push -q -u origin "$SITE_BRANCH"
step_time "7/7 site appcast" "$T_STEP"
cat <<EOF

Released Penmail $VERSION (build $BUILD, $CHANNEL)$([[ $DRAFT == 1 ]] && echo ", as a DRAFT").
- GitHub: https://github.com/$REPO/releases/tag/$TAG
- Appcast: $SITE_REPO on branch $SITE_BRANCH (pushed, not merged).

Updates go live when that branch is merged and the site is released (site/scripts/release.sh).
$([[ $DRAFT == 1 ]] && echo "Publish the draft release FIRST: the appcast points at its download URL.")
$TIMING_SUMMARY
EOF
