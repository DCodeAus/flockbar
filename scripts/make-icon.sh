#!/bin/sh
# make-icon.sh: builds the app icon file (assets/AppIcon.icns).
#
# WHAT IT DOES
#   1. Runs make-icon.swift to draw the icon at 1024×1024.
#   2. Makes the smaller sizes macOS wants (16 up to 1024 pixels, each also
#      at double size for Retina screens) with `sips`.
#   3. Packs them into one .icns file with `iconutil`.
#   The finished assets/AppIcon.icns is kept in the repo, so building the
#   app doesn't need to redraw it. Run this only after changing the design.
#
# WHAT YOU NEED FIRST
#   A Mac with Xcode Command Line Tools (`xcode-select --install`).
#
# HOW TO RUN IT
#   sh scripts/make-icon.sh
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   assets/AppIcon.icns (and assets/AppIcon.png, the 1024 px original, and
#   assets/AppIcon-512.png, the size the Linux tray app's download uses).

set -eu
cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
SET="$WORK/AppIcon.iconset"
mkdir -p "$SET" assets

# 1. Draw the master picture.
swift scripts/make-icon.swift "$WORK/master.png"

# 2. Every size macOS asks for in an iconset (file name, then pixels).
#    "@2x" files are the double-size versions for Retina screens.
while read -r name px; do
  sips -z "$px" "$px" "$WORK/master.png" --out "$SET/$name" > /dev/null
done <<'SIZES'
icon_16x16.png 16
icon_16x16@2x.png 32
icon_32x32.png 32
icon_32x32@2x.png 64
icon_128x128.png 128
icon_128x128@2x.png 256
icon_256x256.png 256
icon_256x256@2x.png 512
icon_512x512.png 512
icon_512x512@2x.png 1024
SIZES

# 3. Pack them up.
iconutil -c icns "$SET" -o assets/AppIcon.icns
sips -z 1024 1024 "$WORK/master.png" --out assets/AppIcon.png > /dev/null
# Linux desktops look icons up by size; 512 px is the largest standard one.
sips -z 512 512 "$WORK/master.png" --out assets/AppIcon-512.png > /dev/null
echo "Built assets/AppIcon.icns"
