#!/bin/sh
# test-next-version.sh: checks scripts/next-version.sh picks the right
# version number.
#
# WHAT IT DOES
#   Runs next-version.sh with a list of example tags and Cargo.toml
#   versions (ordinary ones, short ones like "0.2", test versions like
#   "1.0.0-rc.1", and some it must refuse) and compares each answer with
#   the one expected.
#
# WHAT YOU NEED FIRST
#   Nothing beyond a POSIX shell. CI runs it on Linux.
#
# HOW TO RUN IT
#   sh scripts/test-next-version.sh
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   One line per failed example, then a summary. It exits with 1 if any
#   example failed, so CI fails too.
#
# WHAT NEXT
#   If one fails, fix next-version.sh (or the example, if the rule changed
#   on purpose) and run this again.

set -u

# Find next-version.sh next to this script, wherever it's run from.
HERE=$(cd "$(dirname "$0")" && pwd)
SCRIPT="$HERE/next-version.sh"
failed=0
passed=0

# expect <tag> <cargo-version> <expected answer>
expect() {
  got=$(sh "$SCRIPT" "$1" "$2" 2> /dev/null) || got="(error)"
  if [ "$got" = "$3" ]; then
    passed=$((passed + 1))
  else
    printf 'FAIL: tag %s, Cargo.toml %s: expected %s, got %s\n' "${1:-(none)}" "$2" "$3" "$got"
    failed=$((failed + 1))
  fi
}

# The usual cases.
expect ""        0.1.0  0.1.0
expect v0.1.6    0.1.0  0.1.7
expect v0.1.6    0.2.0  0.2.0
expect v0.1.9    0.1.10 0.1.10
expect v0.1.10   0.1.9  0.1.11
expect v1.2.3    1.2.3  1.2.4

# Missing parts count as 0.
expect v0.2      0.1.0  0.2.1
expect v0.1.6    0.2    0.2.0
expect ""        1      1.0.0
expect v0.2.0    0.2    0.2.1

# Leading zeros are numbers, not octal.
expect v0.1.08   0.1.0  0.1.9

# Test versions (pre-releases) in Cargo.toml: used when newer.
expect v0.9.4    1.0.0-rc.1  1.0.0-rc.1
expect v1.0.0-rc.1 1.0.0-rc.2 1.0.0-rc.2
expect v1.0.0-rc.1 1.0.0     1.0.0
expect v1.0.0-rc.2 1.0.0-rc.1 1.0.0-rc.3
expect v1.0.0-rc.9 1.0.0-rc.10 1.0.0-rc.10
expect v1.0.0-beta 1.0.0-rc.1 1.0.0-rc.1
expect v1.0.0-beta 1.0.0-alpha 1.0.0-beta.1
expect v1.0.0-rc.1 1.0.0-rc.1.1 1.0.0-rc.1.1
expect v1.0.0-2    0.9.0       1.0.0-3
# A released version is newer than its own test versions.
expect v1.0.0    1.0.0-rc.5  1.0.1
# A build note after "+" is ignored.
expect v0.1.6    0.2.0+abc   0.2.0

# Nonsense is refused rather than guessed at.
expect v0.1.6    banana  "(error)"
expect vx.1.0    0.1.0   "(error)"
expect v0.1.6    0.1.2.3 "(error)"
expect v0.1.6    1..2    "(error)"
expect v0.1.6    1.0.0-  "(error)"
expect v0.1.6    ""      "(error)"

printf '%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
