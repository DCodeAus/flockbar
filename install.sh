#!/bin/sh
# install.sh: downloads and installs flockbar.
#
# WHAT IT DOES
#   Works out which computer you have (Apple Silicon Mac, Intel Mac, or
#   64-bit Linux on Intel/AMD or ARM, such as a Raspberry Pi), downloads
#   the matching ready-made flockbar program from this project's
#   GitHub Releases page, checks the download isn't corrupted, and puts it
#   in ~/.local/bin.
#   On a Linux desktop it also installs the tray app (flockbar-menu, an
#   icon by the clock listing your sessions), with an entry in the app
#   list, if the release has one for your processor.
#
# WHAT YOU NEED FIRST
#   macOS or Linux, and an internet connection. You do NOT need Rust or
#   admin (sudo) rights. (On Windows, use install.ps1 instead.)
#   The Linux tray app also needs the GTK 3 and AppIndicator libraries,
#   which most desktops already have (on Debian or Ubuntu:
#   sudo apt install libgtk-3-0 libayatana-appindicator3-1).
#
# HOW TO RUN IT
#   curl -fsSL https://raw.githubusercontent.com/DCodeAus/flockbar/main/install.sh | sh
#   (You can read this file first; it's short and only does what's below.)
#
#   Options, set before `sh`:
#     FLOCKBAR_DIR=/some/folder   install somewhere else
#     FLOCKBAR_VERSION=v0.1.0     a specific version, not the latest
#     FLOCKBAR_LOCAL_DIR=target/release
#         install the flockbar (and, on Linux, flockbar-menu and
#         flockbar.png, if they're there) already in that folder instead of
#         downloading: for testing a build you made yourself. No checksum is
#         checked, as there's nothing published to check against.
#   Options after `sh -s --` (Linux only):
#     --with-tray                 install the tray app even without a desktop
#                                 session (e.g. over ssh)
#     --no-tray                   never install the tray app
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   ~/.local/bin/flockbar (or your chosen folder).
#   Linux tray app, when installed: flockbar-menu in the same folder, its
#   app-list entry ~/.local/share/applications/flockbar.desktop and its
#   icon ~/.local/share/icons/hicolor/512x512/apps/flockbar.png.
#
# WHAT NEXT
#   Type `flockbar` in a terminal. If it says "command not found",
#   the script prints the one line to add to your shell settings.
#   For the tray app, open Flockbar from your desktop's app list. (On
#   GNOME, tray icons need the AppIndicator extension; Ubuntu has it.)
#   To uninstall, run: flockbar uninstall

set -eu

REPO="DCodeAus/flockbar"
DIR="${FLOCKBAR_DIR:-$HOME/.local/bin}"
VERSION="${FLOCKBAR_VERSION:-latest}"
LOCAL_DIR="${FLOCKBAR_LOCAL_DIR:-}"

# Linux tray app: "auto" installs it when you're at a desktop (a desktop
# session sets XDG_CURRENT_DESKTOP); the options below override that.
TRAY=auto
for arg in "$@"; do
  case "$arg" in
    --with-tray) TRAY=yes ;;
    --no-tray)   TRAY=no ;;
    *) printf 'Error: unknown option %s (expected --with-tray or --no-tray)\n' "$arg" >&2; exit 1 ;;
  esac
done

say() { printf '%s\n' "$*"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }

# 1. Pick the right download for this computer. Each kind of processor
#    needs its own build of the program.
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)              TARGET=aarch64-apple-darwin ;;
  Darwin-x86_64)             TARGET=x86_64-apple-darwin ;;
  Linux-x86_64 | Linux-amd64) TARGET=x86_64-unknown-linux-musl; ARCH=x86_64 ;;
  Linux-aarch64 | Linux-arm64) TARGET=aarch64-unknown-linux-musl; ARCH=aarch64 ;;
  *)
    die "no ready-made build for $(uname -s) $(uname -m).
If you have Rust, install from source instead:
  cargo install --git https://github.com/$REPO"
    ;;
esac

if [ "$VERSION" = latest ]; then
  BASE="https://github.com/$REPO/releases/latest/download"
else
  BASE="https://github.com/$REPO/releases/download/$VERSION"
fi
FILE="flockbar-$TARGET.tar.gz"

# 2. Download into a temporary folder that is cleaned up afterwards (along
#    with the half-copied new program, if a later step fails).
#    ($SRC is the folder the program is copied from: the unpacked download,
#    or your own build folder with FLOCKBAR_LOCAL_DIR.)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"; rm -f "${DIR:-}/.flockbar.new" "${DIR:-}/.flockbar-menu.new"' EXIT

if [ -n "$LOCAL_DIR" ]; then
  [ -f "$LOCAL_DIR/flockbar" ] || die "no flockbar in $LOCAL_DIR (FLOCKBAR_LOCAL_DIR)"
  SRC="$LOCAL_DIR"
  say "Installing your own build from $SRC (no download)..."
else
  say "Downloading flockbar ($VERSION, $TARGET)..."
  curl -fsSL "$BASE/$FILE" -o "$TMP/$FILE" || die "download failed: $BASE/$FILE"
  curl -fsSL "$BASE/$FILE.sha256" -o "$TMP/$FILE.sha256" || die "checksum download failed"
fi

# 3. Check the download matches its published checksum (a fingerprint of
#    the file), so a broken or tampered download is never installed.
check() {
  EXPECTED=$(cut -d ' ' -f 1 < "$1.sha256")
  if command -v sha256sum > /dev/null 2>&1; then
    ACTUAL=$(sha256sum "$1" | cut -d ' ' -f 1)
  else
    ACTUAL=$(shasum -a 256 "$1" | cut -d ' ' -f 1)
  fi
  [ "$EXPECTED" = "$ACTUAL" ] || die "checksum mismatch, not installing (expected $EXPECTED, got $ACTUAL)"
}
if [ -z "$LOCAL_DIR" ]; then
  check "$TMP/$FILE"
  tar -xzf "$TMP/$FILE" -C "$TMP"
  SRC="$TMP"
fi

# 4. Copy the program into place, marked as runnable.
#    Copy under a temporary name in the same folder, then rename it into
#    place: copying straight over a flockbar that's running (say, in
#    --watch mode in another window) fails on Linux ("text file busy"), and
#    on macOS changing a running program's file can get it stopped. A
#    rename swaps the whole file in one step, and the running copy carries
#    on until it's restarted. (Windows can't replace a running program at
#    all; install.ps1 says to close it instead.)
mkdir -p "$DIR"
cp "$SRC/flockbar" "$DIR/.flockbar.new"
chmod 755 "$DIR/.flockbar.new"
mv -f "$DIR/.flockbar.new" "$DIR/flockbar"
say "Installed: $DIR/flockbar"

# 5. Linux desktops: the tray app too. It's a separate download because,
#    unlike flockbar itself, it uses the desktop's own libraries (GTK), so
#    it can't be one file that runs everywhere. Skipped quietly if this
#    release doesn't have one for this processor.
# Download, check and unpack this release's tray app into $TMP/tray.
# Fails (so the tray app is quietly skipped) if the release hasn't got one.
download_tray() {
  TRAY_FILE="flockbar-menu-$ARCH-linux.tar.gz"
  if ! curl -fsSL "$BASE/$TRAY_FILE" -o "$TMP/$TRAY_FILE" 2> /dev/null ||
     ! curl -fsSL "$BASE/$TRAY_FILE.sha256" -o "$TMP/$TRAY_FILE.sha256" 2> /dev/null; then
    say "(No tray app in this release for $ARCH; skipped it.)"
    return 1
  fi
  check "$TMP/$TRAY_FILE"
  mkdir -p "$TMP/tray"
  tar -xzf "$TMP/$TRAY_FILE" -C "$TMP/tray"
}

install_tray() {
  # Your own build: use its flockbar-menu (and flockbar.png, if it's
  # there) as they are; nothing to download or unpack.
  if [ -n "$LOCAL_DIR" ]; then
    if [ ! -f "$LOCAL_DIR/flockbar-menu" ]; then
      say "(No flockbar-menu in $LOCAL_DIR; skipped the tray app.)"
      return 0
    fi
    TRAY_SRC="$LOCAL_DIR"
  else
    download_tray || return 0
    TRAY_SRC="$TMP/tray"
  fi

  # Copy under a temporary name, then rename it into place: copying
  # straight over a tray app that's running fails on Linux ("text file
  # busy"), but renaming over it works, and the running copy carries on
  # until it's restarted.
  cp "$TRAY_SRC/flockbar-menu" "$DIR/.flockbar-menu.new"
  chmod 755 "$DIR/.flockbar-menu.new"
  mv -f "$DIR/.flockbar-menu.new" "$DIR/flockbar-menu"
  say "Installed: $DIR/flockbar-menu (the tray app)"

  # The app-list entry and icon, in the per-user folders desktops read
  # ($XDG_DATA_HOME if it's set to a full path, else ~/.local/share).
  case "${XDG_DATA_HOME:-}" in
    /*) DATA="$XDG_DATA_HOME" ;;
    *)  DATA="$HOME/.local/share" ;;
  esac
  mkdir -p "$DATA/icons/hicolor/512x512/apps" "$DATA/applications"
  # (A local build may have no icon beside it; then there's none.)
  if [ -f "$TRAY_SRC/flockbar.png" ]; then
    cp "$TRAY_SRC/flockbar.png" "$DATA/icons/hicolor/512x512/apps/flockbar.png"
  fi
  # The entry runs the tray app by its full path, in quotes. Folder names
  # with characters that need extra escaping in these files are rare; for
  # those, skip the entry rather than write a broken one.
  case "$DIR" in
    *[\"\`\$\\%]* | *'
'*)
      say "(Your install folder's name has characters an app-list entry can't hold,"
      say " so there's no entry; start the tray app with: $DIR/flockbar-menu &)"
      ;;
    *)
      {
        printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Flockbar'
        printf '%s\n' 'Comment=Shows the AI coding agent sessions running on this computer'
        printf 'Exec="%s/flockbar-menu"\n' "$DIR"
        printf '%s\n' 'Icon=flockbar' 'Terminal=false' 'Categories=Development;Utility;'
      } > "$DATA/applications/flockbar.desktop"
      say "Added Flockbar to your app list. Open it from there; tick"
      say "Settings > Open at login in its menu to start it automatically."
      ;;
  esac

  # Say what's missing, if the computer can tell us.
  if command -v ldconfig > /dev/null 2>&1 &&
     ! ldconfig -p 2> /dev/null | grep -q 'appindicator3\.so\.1'; then
    say "The tray app needs the AppIndicator library. On Debian or Ubuntu:"
    say "  sudo apt install libayatana-appindicator3-1"
  fi
  say "On GNOME, tray icons only show with the AppIndicator extension"
  say "(\"AppIndicator and KStatusNotifierItem Support\"). Ubuntu has it already."
}

if [ -n "${ARCH:-}" ]; then
  if [ "$TRAY" = yes ] || { [ "$TRAY" = auto ] && [ -n "${XDG_CURRENT_DESKTOP:-}" ]; }; then
    install_tray
  fi
fi

# 6. Make sure the terminal can find it. If the folder isn't on your PATH
#    (the list of places your shell looks for commands), say how to add it.
case ":$PATH:" in
  *":$DIR:"*)
    say "Done. Run: flockbar"
    ;;
  *)
    case "${SHELL:-}" in
      */zsh)  RC="$HOME/.zshrc" ;;
      */bash) RC="$HOME/.bashrc" ;;
      *)      RC="your shell's startup file" ;;
    esac
    say ""
    say "One more step: $DIR is not on your PATH yet. Add it with:"
    say "  echo 'export PATH=\"$DIR:\$PATH\"' >> $RC"
    say "then open a new terminal and run: flockbar"
    ;;
esac
