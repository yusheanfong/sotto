#!/bin/bash
# Builds dist/Sotto.app and dist/Sotto-<version>.dmg. Everything stays in this folder.
set -euo pipefail
cd "$(dirname "$0")/.."
. ./env.sh
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP=dist/Sotto.app
WORK=target/package
rm -rf "$APP" "$WORK" "dist/Sotto-$VERSION.dmg"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$WORK/Sotto.iconset" "$WORK/dmg"

# The app is shared, so leave the builder's folder names out of it.
export RUSTFLAGS="--remap-path-prefix=$PWD=." CFLAGS="-ffile-prefix-map=$PWD=."
export CXXFLAGS="$CFLAGS" OBJCFLAGS="$CFLAGS"
cargo build --release
cp target/release/sotto "$APP/Contents/MacOS/sotto"

for s in 16 32 128 256 512; do
  sips -s format png -z $s $s assets/sotto.svg --out "$WORK/Sotto.iconset/icon_${s}x${s}.png" >/dev/null
  sips -s format png -z $((s*2)) $((s*2)) assets/sotto.svg --out "$WORK/Sotto.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$WORK/Sotto.iconset" -o "$APP/Contents/Resources/Sotto.icns"
cp LICENSES.md "$APP/Contents/Resources/"

cat > "$APP/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>app.sotto</string>
  <key>CFBundleName</key><string>Sotto</string>
  <key>CFBundleExecutable</key><string>sotto</string>
  <key>CFBundleIconFile</key><string>Sotto</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>14.2</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Sotto listens while you hold the talk key and turns your voice into text on this Mac.</string>
</dict></plist>
P

# "-" is a free, anonymous signature. SIGN_ID="Developer ID Application: ..."
# is what a paid Apple account gives you.
# The hardened runtime stops other programs loading code into Sotto to use its microphone access.
codesign --force --options runtime --entitlements scripts/sotto.entitlements --sign "${SIGN_ID:--}" "$APP"
codesign --verify --strict "$APP"

cp -R "$APP" "$WORK/dmg/"
ln -s /Applications "$WORK/dmg/Applications"
hdiutil create -quiet -volname Sotto -srcfolder "$WORK/dmg" -format ULFO "dist/Sotto-$VERSION.dmg"
ls -lh dist
