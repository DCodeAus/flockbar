#!/bin/sh
# build-macos-app.sh: builds the menu bar app as a normal Mac app.
#
# WHAT IT DOES
#   1. Compiles the menu bar program (src/bin/menu/main.rs) and the `flockbar`
#      command-line tool, which is included inside the app too (so
#      Homebrew can install both from one download).
#   2. Wraps it in Flockbar.app, the folder structure macOS expects
#      for an app, with an Info.plist describing it and its icon
#      (assets/AppIcon.icns, made by scripts/make-icon.sh).
#   3. Signs it "ad hoc" so macOS will run it on this Mac. (This is not an
#      Apple Developer ID signature; see "WHAT NEXT".)
#   4. Packs it into a .dmg disk image with an Applications shortcut, so
#      installing is "open the .dmg, drag the app onto Applications".
#
# WHAT YOU NEED FIRST
#   A Mac with Rust (`brew install rust`) and Xcode Command Line Tools
#   (`xcode-select --install`). For --universal you need rustup with both
#   Mac targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin`.
#
# HOW TO RUN IT
#   sh scripts/build-macos-app.sh              this Mac's processor only
#   sh scripts/build-macos-app.sh --universal  one app for Apple Silicon and Intel
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   dist/Flockbar.app
#   dist/flockbar-<version>.dmg
#
# WHAT NEXT
#   Open the .dmg and drag flockbar into Applications, then open it
#   from there. Because the app isn't signed with a paid Apple Developer ID,
#   a copy downloaded from the internet is blocked the first time: open
#   System Settings > Privacy & Security and click "Open Anyway".
#   To remove it: quit it from its menu, then drag it to the Bin.

set -eu

# Always work from the project folder, wherever the script is run from.
cd "$(dirname "$0")/.."

UNIVERSAL=no
[ "${1:-}" = "--universal" ] && UNIVERSAL=yes

# The version: the release number when the release workflow builds it
# (FLOCKBAR_VERSION, e.g. 0.1.7), otherwise the one in Cargo.toml.
VERSION=${FLOCKBAR_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
export FLOCKBAR_VERSION="$VERSION"
APP=dist/Flockbar.app
BIN=flockbar-menu

# 1. Compile. A "universal" app holds both an Apple Silicon and an Intel
#    copy of the program, glued together with `lipo`; macOS runs the right
#    one automatically.
CLI=flockbar
if [ "$UNIVERSAL" = yes ]; then
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --locked --release --features menubar --bin "$BIN" --bin "$CLI" --target "$t"
  done
  mkdir -p target/universal
  for b in "$BIN" "$CLI"; do
    lipo -create -output "target/universal/$b" \
      "target/aarch64-apple-darwin/release/$b" \
      "target/x86_64-apple-darwin/release/$b"
  done
  BUILT=target/universal
else
  cargo build --locked --release --features menubar --bin "$BIN" --bin "$CLI"
  BUILT=target/release
fi

# 2. Assemble the app. An app is just a folder:
#      Flockbar.app/Contents/Info.plist      what the app is
#      Flockbar.app/Contents/MacOS/<program> the program itself
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BUILT/$BIN" "$APP/Contents/MacOS/$BIN"
# The command-line tool rides along inside the app.
cp "$BUILT/$CLI" "$APP/Contents/MacOS/$CLI"
# The icon Finder, Applications and Login Items show.
cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

# Info.plist settings, in plain words:
#   LSUIElement                    menu bar only: no Dock icon, no window
#   NSAppleEventsUsageDescription  the reason macOS shows when asking to
#                                  let this app control iTerm/Terminal/Ghostty
#   LSMinimumSystemVersion         oldest macOS it runs on (13 Ventura: needed
#                                  for "Open at login")
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Flockbar</string>
  <key>CFBundleDisplayName</key><string>Flockbar</string>
  <key>CFBundleIdentifier</key><string>io.github.dcodeaus.flockbar</string>
  <key>CFBundleExecutable</key><string>$BIN</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppleEventsUsageDescription</key>
  <string>Flockbar brings a session's tab to the front in your terminal app when you click it in the menu.</string>
</dict>
</plist>
PLIST

# 3. Sign ad hoc ("-" means no certificate). Apple Silicon Macs refuse to
#    run programs with no signature at all.
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict "$APP"

# 4. The disk image: a folder holding the app and a shortcut to
#    /Applications, turned into a compressed, read-only .dmg.
DMG="dist/flockbar-$VERSION.dmg"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -quiet -volname "Flockbar" -srcfolder "$STAGE" -format UDZO "$DMG"

echo "Built $APP"
echo "Built $DMG"
