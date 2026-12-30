#!/bin/sh
# next-version.sh: works out the version number for the next release.
#
# WHAT IT DOES
#   Compares the newest release tag (e.g. v0.1.6) with the version in
#   Cargo.toml (e.g. 0.1.0) and prints the next version to release:
#     * no releases yet               -> the Cargo.toml version (0.1.0)
#     * Cargo.toml is newer           -> the Cargo.toml version (you bumped
#                                        it on purpose, e.g. to 0.2.0)
#     * otherwise                     -> the newest tag plus one in the last
#                                        number (0.1.6 -> 0.1.7)
#   So every update gets a new patch number automatically, and raising the
#   version in Cargo.toml starts a new series.
#
# WHAT YOU NEED FIRST
#   Nothing. The release workflow runs it; you can run it to see what the
#   next release would be called.
#
# HOW TO RUN IT
#   sh scripts/next-version.sh <newest-tag-or-empty> <cargo-version>
#   e.g. sh scripts/next-version.sh v0.1.6 0.1.0      prints 0.1.7
#
# WHAT IT PRODUCES
#   One line: the next version, without the "v".

set -eu

LATEST=${1#v}
CARGO=$2

# Is version $1 newer than $2? Compares major, then minor, then patch.
newer() {
  a1=$(echo "$1" | cut -d. -f1); a2=$(echo "$1" | cut -d. -f2); a3=$(echo "$1" | cut -d. -f3)
  b1=$(echo "$2" | cut -d. -f1); b2=$(echo "$2" | cut -d. -f2); b3=$(echo "$2" | cut -d. -f3)
  [ "$a1" -gt "$b1" ] && return 0; [ "$a1" -lt "$b1" ] && return 1
  [ "$a2" -gt "$b2" ] && return 0; [ "$a2" -lt "$b2" ] && return 1
  [ "$a3" -gt "$b3" ]
}

if [ -z "$LATEST" ] || newer "$CARGO" "$LATEST"; then
  echo "$CARGO"
else
  major=$(echo "$LATEST" | cut -d. -f1)
  minor=$(echo "$LATEST" | cut -d. -f2)
  patch=$(echo "$LATEST" | cut -d. -f3)
  echo "$major.$minor.$((patch + 1))"
fi
