#!/bin/zsh
# Fetches the official Sparkle 2 release into a local cache (never into git) and prints the
# directory holding Sparkle.framework and bin/ (generate_keys, sign_update, generate_appcast).
#
#   scripts/fetch-sparkle.sh            # prints e.g. ~/Library/Caches/penmail/sparkle/2.10.1
#
# The tarball comes from the sparkle-project GitHub release and must match the pinned SHA-256
# (the same digest GitHub publishes for the asset). Bump SPARKLE_VERSION and SPARKLE_SHA256
# together, in a PR of their own. PENMAIL_CACHE moves the cache (default ~/Library/Caches/penmail).
set -euo pipefail

SPARKLE_VERSION=2.10.1
SPARKLE_SHA256=1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27

CACHE="${PENMAIL_CACHE:-$HOME/Library/Caches/penmail}/sparkle"
DIR="$CACHE/$SPARKLE_VERSION"
TARBALL="$CACHE/Sparkle-$SPARKLE_VERSION.tar.xz"
URL="https://github.com/sparkle-project/Sparkle/releases/download/$SPARKLE_VERSION/Sparkle-$SPARKLE_VERSION.tar.xz"

# A stamp records which verified tarball the directory was unpacked from.
if [[ -f "$DIR/.verified" && "$(<"$DIR/.verified")" == "$SPARKLE_SHA256" && -d "$DIR/Sparkle.framework" ]]; then
  echo "$DIR"
  exit 0
fi

mkdir -p "$CACHE"
if [[ ! -f "$TARBALL" ]] || [[ "$(shasum -a 256 "$TARBALL" | cut -d' ' -f1)" != "$SPARKLE_SHA256" ]]; then
  echo "== fetching Sparkle $SPARKLE_VERSION" >&2
  curl -fsSL --retry 3 -o "$TARBALL.part" "$URL"
  mv "$TARBALL.part" "$TARBALL"
fi
GOT=$(shasum -a 256 "$TARBALL" | cut -d' ' -f1)
if [[ "$GOT" != "$SPARKLE_SHA256" ]]; then
  echo "error: Sparkle-$SPARKLE_VERSION.tar.xz has SHA-256 $GOT, expected $SPARKLE_SHA256" >&2
  rm -f "$TARBALL"
  exit 1
fi

rm -rf "$DIR" && mkdir -p "$DIR"
tar -xJf "$TARBALL" -C "$DIR"
# The universal framework, with its XPC services and helpers, and the command-line tools.
for f in Sparkle.framework/Versions/B/Sparkle Sparkle.framework/Versions/B/Autoupdate \
  Sparkle.framework/Versions/B/Updater.app Sparkle.framework/Versions/B/XPCServices/Installer.xpc \
  Sparkle.framework/Versions/B/XPCServices/Downloader.xpc bin/generate_appcast bin/sign_update bin/generate_keys LICENSE; do
  [[ -e "$DIR/$f" ]] || { echo "error: Sparkle $SPARKLE_VERSION is missing $f" >&2; exit 1; }
done
echo "$SPARKLE_SHA256" > "$DIR/.verified"
echo "$DIR"
