#!/bin/sh
# check-docs.sh: checks the documentation still matches the code.
#
# WHAT IT DOES
#   Reads the docs (README.md, CONTRIBUTING.md, SECURITY.md, AGENTS.md,
#   every .md file under docs/, and the website's site/index.html) and
#   looks for three kinds of drift, the kind that creeps in when code moves
#   on and the docs don't:
#     1. links to files in this repository that don't exist (Markdown
#        links like [text](docs/X.md), and href="..." / src="..." in HTML);
#     2. repository paths written as code, like `src/foo.rs`,
#        `scripts/x.sh`, `.github/workflows/y.yml` or `docs/Z.md`, that
#        don't exist;
#     3. flockbar commands written as code, like `flockbar today --json`,
#        whose subcommand or option the program doesn't have, and lone
#        long options written as code, like `--folder`, that neither
#        flockbar nor the short list of other tools' options below has.
#   Web links (https://...) and links to a heading (#...) aren't checked.
#
# WHAT YOU NEED FIRST
#   A built flockbar, so its own --help can say which subcommands and
#   options exist: `cargo build --release` (or set FLOCKBAR to the program's
#   path). Run it from the top folder of the Flockbar code.
#
# HOW TO RUN IT
#   sh scripts/check-docs.sh
#   FLOCKBAR=target/debug/flockbar sh scripts/check-docs.sh
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   One line per problem, as file:line: what's wrong, then a count. It
#   exits with 1 if it found any (so CI fails too), 2 if it couldn't run,
#   and 0 with "docs check passed" if all is well. CI runs it on Linux
#   after the build.
#
# WHAT NEXT
#   Fix each line it lists: correct the link or path, or update the text to
#   the option's new name. If the docs are right and this script is wrong
#   (another tool's option it doesn't know, say), add it to OTHER_FLAGS
#   below.

set -eu

# Options of other programs that the docs write as lone code, like
# `--port`. Anything here is never reported. Keep it short: each one is a
# place where a renamed flockbar option could slip through.
#   --port            llama.cpp's server
#   --with-tray etc.  install.sh
#   --universal       scripts/build-macos-app.sh
#   --clean           scripts/linux-test-in-docker.sh
#   --locked etc.     cargo
#   --app-name etc.   notify-send
OTHER_FLAGS="--port --with-tray --no-tray --universal --clean --locked --features --app-name --icon"

if [ ! -f Cargo.toml ] || [ ! -d docs ]; then
  echo "check-docs.sh: run this from the top folder of the Flockbar code." >&2
  exit 2
fi

# The program whose --help says what exists.
BIN=${FLOCKBAR:-}
if [ -z "$BIN" ]; then
  for b in target/release/flockbar target/debug/flockbar; do
    if [ -x "$b" ]; then BIN=$b; break; fi
  done
fi
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "check-docs.sh: no built flockbar found. Run 'cargo build --release' first (or set FLOCKBAR)." >&2
  exit 2
fi

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

# 1. What flockbar has: its subcommands, and every option of it and of each
#    subcommand, in long (--json) and short (-j) form. Read from its own
#    --help, so this list can never go stale.
"$BIN" --help > "$WORK/help"
subcommands=$(awk '/^Commands:/ {on = 1; next} on && /^[^ ]/ {on = 0} on && NF {print $1}' "$WORK/help")
for sub in $subcommands; do
  "$BIN" "$sub" --help >> "$WORK/help" 2> /dev/null || true
done
{
  for sub in $subcommands; do echo "$sub"; done
  # Option lines look like "  -j, --json   ..." or "      --no-color ...".
  grep -E '^ +-' "$WORK/help" | tr ',' ' ' | awk '{for (i = 1; i <= NF; i++) if ($i ~ /^-/) print $i; else break}'
  for f in $OTHER_FLAGS; do echo "$f"; done
} | sort -u > "$WORK/known"

# 2. The documents to check.
{
  for f in README.md CONTRIBUTING.md SECURITY.md AGENTS.md site/index.html; do
    if [ -f "$f" ]; then echo "$f"; fi
  done
  find docs -name '*.md' | sort
} > "$WORK/files"

# 3. Pull out everything worth checking, one candidate per line:
#      LINK <file> <line> <target>   a link to a file
#      PATH <file> <line> <path>     a repository path written as code
#      SUB  <file> <line> <word>     the word after "flockbar " in code
#      FLAG <file> <line> <option>   an option of a flockbar command, or a
#                                    lone option written as code
#    Fenced code blocks (``` lines) are skipped except for flockbar
#    commands, and links inside `code` don't count as links.
while IFS= read -r file; do
  awk -v file="$file" '
    function flockbar_words(text,    n, w, i, j, word) {
      # Every "flockbar" (alone or at the end of a path, like
      # target/release/flockbar) followed by a space starts a command.
      while (match(text, /(^|[ (\/])flockbar /)) {
        text = substr(text, RSTART + RLENGTH)
        n = split(text, w, " ")
        for (i = 1; i <= n; i++) {
          word = w[i]
          # The command ends at a pipe, redirect, comment, ";" or "&".
          if (word ~ /^(\||;|&|#|>|2>|\))/) break
          if (word ~ /^--?[A-Za-z]/) {
            sub(/=.*/, "", word)
            gsub(/[.,:;)]+$/, "", word)
            print "FLAG", file, NR, word
          } else if (i == 1 && word ~ /^[a-z][a-z-]*$/) {
            print "SUB", file, NR, word
          }
        }
      }
    }
    function paths_and_links(line,    rest, code, n, parts, i, t) {
      # Inline code: the odd pieces between backticks.
      n = split(line, parts, "`")
      prose = ""
      for (i = 1; i <= n; i++) {
        if (i % 2 == 0 && i < n) {
          code = parts[i]
          t = code
          sub(/:[0-9]+(-[0-9]+)?$/, "", t)
          if (t ~ /^(src|scripts|docs|tests|benches|fuzz|assets|site|\.github)\// && t !~ /[ <>*{}$]/ && t !~ /\.\.\./)
            print "PATH", file, NR, t
          # A lone long option, like `--folder`. Lone short ones, like
          # `-A`, are too often options of other programs (ps, tmux,
          # PowerShell), so they are only checked after "flockbar".
          if (code ~ /^--[A-Za-z][A-Za-z0-9-]*$/)
            print "FLAG", file, NR, code
          flockbar_words(code)
        } else {
          prose = prose parts[i]
        }
      }
      # Markdown links [text](target "title") in the prose.
      rest = prose
      while (match(rest, /\]\([^) ]+/)) {
        print "LINK", file, NR, substr(rest, RSTART + 2, RLENGTH - 2)
        rest = substr(rest, RSTART + RLENGTH)
      }
      # Reference definitions: [name]: target
      if (match(prose, /^\[[^]]+\]:[ \t]+[^ \t]+/)) {
        t = substr(prose, RSTART, RLENGTH)
        sub(/^\[[^]]+\]:[ \t]+/, "", t)
        print "LINK", file, NR, t
      }
      # HTML attributes (images in the README, the website).
      rest = prose
      while (match(rest, /(href|src)="[^"]+"/)) {
        t = substr(rest, RSTART, RLENGTH)
        sub(/^(href|src)="/, "", t)
        sub(/"$/, "", t)
        print "LINK", file, NR, t
        rest = substr(rest, RSTART + RLENGTH)
      }
    }
    /^[ \t]*(```|~~~)/ { fenced = !fenced; next }
    fenced { line = $0; sub(/#.*/, "", line); flockbar_words(line); next }
    { paths_and_links($0) }
  ' "$file"
done < "$WORK/files" > "$WORK/candidates"

# 4. Check each candidate.
problems=0
report() {
  echo "$1:$2: $3"
  problems=$((problems + 1))
}
while read -r kind file line what; do
  case "$kind" in
    LINK)
      # Only links to files here: not web links, e-mail or headings.
      case "$what" in
        http:* | https:* | mailto:* | data:* | \#*) continue ;;
      esac
      target=${what%%#*}
      target=${target%%\?*}
      [ -n "$target" ] || continue
      # Relative to the document's own folder.
      dir=$(dirname "$file")
      if [ ! -e "$dir/$target" ]; then
        report "$file" "$line" "link to a missing file: $what"
      fi
      ;;
    PATH)
      # Relative to the top of the repository.
      if [ ! -e "$what" ]; then
        report "$file" "$line" "no such file or folder: $what"
      fi
      ;;
    SUB)
      if ! grep -qx -- "$what" "$WORK/known"; then
        report "$file" "$line" "flockbar has no subcommand '$what'"
      fi
      ;;
    FLAG)
      if ! grep -qx -- "$what" "$WORK/known"; then
        report "$file" "$line" "flockbar has no option '$what'"
      fi
      ;;
  esac
done < "$WORK/candidates"

if [ "$problems" -gt 0 ]; then
  echo "docs check FAILED: $problems problem(s) above" >&2
  exit 1
fi
echo "docs check passed ($(wc -l < "$WORK/candidates" | tr -d ' ') links, paths and options checked)"
