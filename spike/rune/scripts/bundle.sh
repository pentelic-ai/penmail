#!/bin/zsh
# Builds "Penmail Spike.app": universal (arm64 + x86_64) release binary, Penmail icon, hardened
# runtime, Developer ID signature, then (with --notarize) notarization and stapling.
#
#   scripts/bundle.sh              # build + sign, into build/
#   scripts/bundle.sh --notarize   # … then notarize with the `pentelic-notary` keychain profile
#
# Release builds include Rune's agent tooling (the `tooling` feature in Cargo.toml) so the
# shipped app can still be snapped headlessly. A production app would drop it.
set -euo pipefail
cd "${0:A:h}/.."

IDENTITY="Developer ID Application: Dylan Johnston (P3299KUW6U)"
PROFILE="pentelic-notary"
ICONSET_SRC="/Users/dylan/DEV/penmail/work/logos/r4-penmail/final/AppIcon.appiconset"
APP="build/Penmail Spike.app"

rustup target add x86_64-apple-darwin aarch64-apple-darwin >/dev/null
export MACOSX_DEPLOYMENT_TARGET=15.0
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin

rm -rf build && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/penmail-spike" \
  target/aarch64-apple-darwin/release/penmail-spike target/x86_64-apple-darwin/release/penmail-spike
cp bundle/Info.plist "$APP/Contents/Info.plist"

# The .appiconset is named for Xcode (app-icon-dark-N.png); iconutil wants icon_NxN[@2x].png.
ICONSET=build/AppIcon.iconset
mkdir -p "$ICONSET"
for n in 16 32 128 256 512; do
  cp "$ICONSET_SRC/app-icon-dark-$n.png" "$ICONSET/icon_${n}x${n}.png"
  cp "$ICONSET_SRC/app-icon-dark-$n@2x.png" "$ICONSET/icon_${n}x${n}@2x.png"
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

# Licences for the fonts compiled into the binary.
cp assets/fonts/OpenMono-OFL.txt assets/fonts/Inter-LICENSE.txt "$APP/Contents/Resources/"

codesign --force --options runtime --timestamp \
  --entitlements bundle/entitlements.plist \
  --sign "$IDENTITY" "$APP"

echo "== codesign --verify --deep --strict"
codesign --verify --deep --strict --verbose=2 "$APP"
echo "== codesign -dvv"
codesign -dvv "$APP" 2>&1 | grep -E "Identifier|Format|Authority|TeamIdentifier|Runtime|flags|Timestamp"
echo "== spctl (before notarization)"
spctl -a -vv -t exec "$APP" || true

if [[ "${1:-}" == "--notarize" ]]; then
  ZIP="build/Penmail Spike.zip"
  ditto -c -k --keepParent "$APP" "$ZIP"
  xcrun notarytool submit "$ZIP" --keychain-profile "$PROFILE" --wait
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  echo "== spctl (after notarization + staple)"
  spctl -a -vv -t exec "$APP"
  # Re-zip the stapled app for distribution.
  rm -f "$ZIP" && ditto -c -k --keepParent "$APP" "$ZIP"
fi
