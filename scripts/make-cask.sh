#!/bin/sh
# make-cask.sh: writes the Homebrew "cask" for a release.
#
# WHAT IT DOES
#   A cask is Homebrew's recipe for installing a Mac app. This writes one for
#   Flockbar: where to download the .dmg, its SHA-256 fingerprint (so
#   Homebrew can check the download), the app to copy into Applications, and
#   the `flockbar` command to put on your PATH (it lives inside the app).
#   The release workflow runs this for every release and attaches the result
#   (and, if a tap is set up, publishes it there; see CONTRIBUTING.md, "Maintainer notes" > "Homebrew").
#
# WHAT YOU NEED FIRST
#   The .dmg for the release, already built.
#
# HOW TO RUN IT
#   sh scripts/make-cask.sh <version> <path-to-dmg> > flockbar.rb
#   e.g. sh scripts/make-cask.sh 0.1.0 dist/flockbar-0.1.0.dmg > flockbar.rb
#
# WHAT IT PRODUCES
#   The cask (Ruby, as Homebrew expects) on standard output.

set -eu

VERSION=${1:?usage: make-cask.sh <version> <dmg>}
DMG=${2:?usage: make-cask.sh <version> <dmg>}
SHA=$(shasum -a 256 "$DMG" | cut -d ' ' -f 1)

cat <<CASK
# Flockbar: keep an eye on your flock of AI coding agents, from the menu bar.
# Written by scripts/make-cask.sh in github.com/DCodeAus/flockbar for each
# release; don't edit by hand.
cask "flockbar" do
  version "$VERSION"
  sha256 "$SHA"

  url "https://github.com/DCodeAus/flockbar/releases/download/v#{version}/flockbar-#{version}.dmg"
  name "Flockbar"
  desc "Menu bar monitor for AI coding agent sessions, CPU/GPU and local models"
  homepage "https://github.com/DCodeAus/flockbar"

  depends_on macos: ">= :ventura"

  app "Flockbar.app"
  # The command-line tool, which ships inside the app.
  binary "#{appdir}/Flockbar.app/Contents/MacOS/flockbar"

  caveats <<~EOS
    Flockbar isn't notarised by Apple yet, so the first time you open it
    macOS may ask you to confirm: System Settings > Privacy & Security >
    Open Anyway.
  EOS
end
CASK
