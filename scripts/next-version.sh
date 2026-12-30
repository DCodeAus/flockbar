#!/bin/sh
# next-version.sh: works out the version number for the next release.
#
# WHAT IT DOES
#   Compares the newest release tag (e.g. v0.1.6) with the version in
#   Cargo.toml (e.g. 0.1.0) and prints the next version to release:
#     * no releases yet               -> the Cargo.toml version (0.1.0)
#     * Cargo.toml is newer           -> the Cargo.toml version (you bumped
#                                        it on purpose, e.g. to 0.2.0, or to
#                                        a test version such as 1.0.0-rc.1)
#     * otherwise                     -> the newest tag plus one in the last
#                                        number (0.1.6 -> 0.1.7; a test
#                                        version 1.0.0-rc.1 -> 1.0.0-rc.2)
#   So every update gets a new patch number automatically, and raising the
#   version in Cargo.toml starts a new series.
#   A missing part counts as 0 ("0.2" is 0.2.0), and a version with a test
#   suffix ("1.0.0-rc.1") comes before the same version without one
#   (1.0.0), the way Cargo and semver.org order them.
#
# WHAT YOU NEED FIRST
#   Nothing. The release workflow runs it; you can run it to see what the
#   next release would be called. scripts/test-next-version.sh checks it.
#
# HOW TO RUN IT
#   sh scripts/next-version.sh <newest-tag-or-empty> <cargo-version>
#   e.g. sh scripts/next-version.sh v0.1.6 0.1.0      prints 0.1.7
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   One line: the next version, without the "v". A version it can't read
#   (letters where a number should be) stops it with an error instead, so a
#   release is never made with a made-up number.
#
# WHAT NEXT
#   Nothing; the release workflow tags and publishes that version.

set -eu

die() { printf 'next-version.sh: %s\n' "$*" >&2; exit 1; }

# A number without leading zeros ("07" -> "7"), so the shell's arithmetic
# doesn't read it as octal.
num() { printf '%s' "$1" | sed 's/^0*\([0-9]\)/\1/'; }

# Split a version into the shell variables MAJOR, MINOR, PATCH and PRE
# (the test suffix after "-", or empty). A leading "v" and any "+build"
# note are dropped; missing parts become 0. Each part must be a number.
split() {
  v=${1#v}
  v=${v%%+*}
  case "$v" in
    *-*) PRE=${v#*-}; core=${v%%-*} ;;
    *)   PRE=; core=$v ;;
  esac
  case "$core" in
    # One to three numbers with dots between them; nothing else.
    '' | .* | *. | *..* | *.*.*.* | *[!0-9.]*) die "can't read version '$1'" ;;
  esac
  case "$PRE" in
    *[!0-9A-Za-z.-]* | .* | *. | *..*) die "can't read version '$1'" ;;
  esac
  case "$v" in
    *-) die "can't read version '$1'" ;;
  esac
  MAJOR=$(num "$(printf '%s' "$core" | cut -d. -f1)")
  MINOR=$(num "$(printf '%s..' "$core" | cut -d. -f2)")
  PATCH=$(num "$(printf '%s..' "$core" | cut -d. -f3)")
  MINOR=${MINOR:-0}
  PATCH=${PATCH:-0}
}

# The version in its full form: "0.2" -> "0.2.0", "1.0-rc.1" -> "1.0.0-rc.1".
full() {
  split "$1"
  if [ -n "$PRE" ]; then
    echo "$MAJOR.$MINOR.$PATCH-$PRE"
  else
    echo "$MAJOR.$MINOR.$PATCH"
  fi
}

# Compare two test suffixes the semver.org way, one dot-separated part at
# a time: numbers as numbers, words alphabetically, a number before a word,
# and a shorter list before a longer one that starts the same. Prints
# 1 if $1 comes after $2, -1 if before, 0 if the same.
compare_pre() {
  a=$1; b=$2
  while :; do
    if [ -z "$a" ] && [ -z "$b" ]; then echo 0; return; fi
    if [ -z "$a" ]; then echo -1; return; fi
    if [ -z "$b" ]; then echo 1; return; fi
    x=${a%%.*}; y=${b%%.*}
    case "$a" in *.*) a=${a#*.} ;; *) a= ;; esac
    case "$b" in *.*) b=${b#*.} ;; *) b= ;; esac
    case "$x" in *[!0-9]*) xn=no ;; *) xn=yes ;; esac
    case "$y" in *[!0-9]*) yn=no ;; *) yn=yes ;; esac
    if [ $xn = yes ] && [ $yn = yes ]; then
      x=$(num "$x"); y=$(num "$y")
      [ "$x" -gt "$y" ] && { echo 1; return; }
      [ "$x" -lt "$y" ] && { echo -1; return; }
    elif [ $xn = yes ]; then
      echo -1; return
    elif [ $yn = yes ]; then
      echo 1; return
    elif [ "$x" != "$y" ]; then
      # expr compares text alphabetically when either side isn't a number
      # (the "z" in front makes sure neither side looks like one).
      if expr "z$x" \> "z$y" > /dev/null; then echo 1; else echo -1; fi
      return
    fi
  done
}

# Is version $1 newer than $2? Compares major, then minor, then patch; for
# the same numbers, a release is newer than a test version of it.
newer() {
  split "$1"; a1=$MAJOR; a2=$MINOR; a3=$PATCH; ap=$PRE
  split "$2"; b1=$MAJOR; b2=$MINOR; b3=$PATCH; bp=$PRE
  [ "$a1" -gt "$b1" ] && return 0; [ "$a1" -lt "$b1" ] && return 1
  [ "$a2" -gt "$b2" ] && return 0; [ "$a2" -lt "$b2" ] && return 1
  [ "$a3" -gt "$b3" ] && return 0; [ "$a3" -lt "$b3" ] && return 1
  if [ -z "$ap" ]; then
    [ -n "$bp" ]
  elif [ -z "$bp" ]; then
    return 1
  else
    [ "$(compare_pre "$ap" "$bp")" = 1 ]
  fi
}

LATEST=${1#v}
CARGO=$2
[ -n "$CARGO" ] || die "no Cargo.toml version given"
# Check both can be read before deciding anything. (Inside `if` below a
# failure wouldn't stop the script, so this is done first, on its own.)
split "$CARGO"
[ -z "$LATEST" ] || split "$LATEST"

if [ -z "$LATEST" ] || newer "$CARGO" "$LATEST"; then
  full "$CARGO"
else
  split "$LATEST"
  if [ -n "$PRE" ]; then
    # A test version: count up its last number (rc.1 -> rc.2), or start
    # one (beta -> beta.1), rather than skip ahead past the real release.
    last=${PRE##*.}
    case "$last" in
      *[!0-9]*) echo "$MAJOR.$MINOR.$PATCH-$PRE.1" ;;
      *)
        next=$(( $(num "$last") + 1 ))
        case "$PRE" in
          *.*) echo "$MAJOR.$MINOR.$PATCH-${PRE%.*}.$next" ;;
          *)   echo "$MAJOR.$MINOR.$PATCH-$next" ;;
        esac
        ;;
    esac
  else
    echo "$MAJOR.$MINOR.$((PATCH + 1))"
  fi
fi
