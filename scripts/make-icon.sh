#!/bin/sh
# make-icon.sh: rebuilds the app icon files from scripts/make-icon.py.
#
# WHAT IT DOES
#   1. Runs make-icon.py to draw the icon at every size it's used (a
#      simpler drawing for 16 to 64 pixels, the full one from 128 up).
#   2. Packs the macOS sizes (16 up to 1024 pixels, each also at double
#      size for Retina screens) into one .icns file with `iconutil`.
#   3. Copies the PNGs to where the app, the Linux download and the
#      website pick them up.
#   The finished files are kept in the repo, so building the app doesn't
#   need to redraw them. Run this only after changing the design.
#
# WHAT YOU NEED FIRST
#   A Mac (for `iconutil`, which comes with macOS) and uv
#   (https://docs.astral.sh/uv/), which fetches the Pillow imaging
#   library for the drawing script without installing anything.
#
# HOW TO RUN IT
#   sh scripts/make-icon.sh
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   assets/AppIcon.icns (the Mac app's icon), assets/AppIcon.png (the
#   1024 px original), assets/AppIcon-512.png (the Linux tray app's
#   download uses it), site/icon.png (512 px) and site/favicon.png (64 px).
#
# WHAT NEXT
#   Look at the new files (the small sizes especially), then commit them
#   along with any change to make-icon.py.

set -eu
cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir -p assets site

# 1. Draw every size. -I keeps Python from picking up stray files from
#    the current folder.
uv run -q --no-project --with pillow python -I scripts/make-icon.py "$WORK"

# 2. Pack the iconset into the .icns file macOS uses in Finder, the Dock
#    and Applications.
iconutil -c icns "$WORK/AppIcon.iconset" -o assets/AppIcon.icns

# 3. Put the PNGs in place. Linux desktops look icons up by size; 512 px is
#    the largest standard one.
cp "$WORK/AppIcon.png" "$WORK/AppIcon-512.png" assets/
cp "$WORK/icon.png" "$WORK/favicon.png" site/
echo "Built assets/AppIcon.icns, assets/AppIcon.png, assets/AppIcon-512.png, site/icon.png and site/favicon.png"
