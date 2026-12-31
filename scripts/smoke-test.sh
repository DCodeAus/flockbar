#!/bin/sh
# smoke-test.sh: checks flockbar end to end, on a real machine.
#
# WHAT IT DOES
#   Starts a harmless stand-in program called "claude" (it just waits a few
#   seconds), gives it a status file like Claude Code would, then runs
#   flockbar and checks that:
#     1. the stand-in shows up, with the name from its status file
#     2. a leftover status file for a process that no longer exists is
#        ignored
#     3. the plain table and --help work
#     4. a second AI tool (a stand-in named "codex") is found too, and
#        `--agent` picks out just that tool
#     5. `doctor` reports the stand-in and the leftover file, prints no
#        colour codes when piped, and `doctor --redact` hides the session's
#        name and folder
#     6. `uninstall` refuses without confirmation, then removes a copy of
#        the program when told --yes
#   CI runs this on Linux and macOS for every pull request.
#
# WHAT YOU NEED FIRST
#   A C compiler (`cc`, which comes with Xcode Command Line Tools on a Mac)
#   and a built copy of flockbar (`cargo build --release`).
#
# HOW TO RUN IT
#   sh scripts/smoke-test.sh target/release/flockbar
#
# WHAT IT ASKS / PRODUCES
#   Asks nothing. Prints "smoke test passed" or says what went wrong.
#   It uses a throwaway folder, so your real Claude sessions aren't touched.
#
# WHAT NEXT
#   If it fails, the message says which check broke; run the tool by hand
#   with CLAUDE_CONFIG_DIR pointed at a test folder to look closer.

set -eu

BIN=${1:?usage: sh scripts/smoke-test.sh path/to/flockbar}

# A throwaway folder for the stand-in program and its fake config, removed
# again when the script ends (even if a check fails).
WORK=$(mktemp -d)
FAKE_PID=""
CODEX_PID=""
cleanup() {
  if [ -n "$FAKE_PID" ]; then kill "$FAKE_PID" 2>/dev/null || true; fi
  if [ -n "$CODEX_PID" ]; then kill "$CODEX_PID" 2>/dev/null || true; fi
  rm -rf "$WORK"
}
trap cleanup EXIT

fail() {
  echo "smoke test FAILED: $1" >&2
  exit 1
}

# 1. Build the stand-in. It has to be a real compiled program, because the
#    tool recognises Claude by the program's name, and a shell script would
#    show up as "sh" instead.
printf '#include <unistd.h>\nint main(void){sleep(20);return 0;}\n' > "$WORK/fake.c"
cc -o "$WORK/claude" "$WORK/fake.c"

# 2. Start it in the background and note its process id.
"$WORK/claude" &
FAKE_PID=$!
# The same stand-in under another tool's name.
cp "$WORK/claude" "$WORK/codex"
"$WORK/codex" &
CODEX_PID=$!
sleep 1

# 3. Write status files the way Claude Code does: one for our stand-in (with
#    the right start time), and one for a process id that isn't running.
mkdir -p "$WORK/config/sessions"
NOW_MS=$(( $(date +%s) * 1000 ))
printf '{"pid":%s,"name":"smoke test","cwd":"/smoke-secret-folder","status":"idle","startedAt":%s,"version":"0.0.0"}\n' \
  "$FAKE_PID" "$NOW_MS" > "$WORK/config/sessions/$FAKE_PID.json"
printf '{"pid":999999,"name":"stale file","status":"busy","startedAt":1}\n' \
  > "$WORK/config/sessions/999999.json"

# 4. Run the tool against the fake config and check what it reports.
JSON=$(CLAUDE_CONFIG_DIR="$WORK/config" "$BIN" --json)

echo "$JSON" | grep -q "\"pid\": $FAKE_PID," || fail "stand-in process (pid $FAKE_PID) not listed"
echo "$JSON" | grep -q '"name": "smoke test"' || fail "status file name not read"
echo "$JSON" | grep -q 'stale file' && fail "leftover status file was not ignored"

# The table and help should also work. Piped output must carry no colour
# codes.
TABLE=$(CLAUDE_CONFIG_DIR="$WORK/config" "$BIN")
echo "$TABLE" | grep -q "smoke test" || fail "table missing the stand-in"
ESC=$(printf '\033')
echo "$TABLE" | grep -q "$ESC" && fail "colour codes in piped output"
"$BIN" --help > /dev/null || fail "--help failed"

# Another AI tool: listed as Codex CLI, and --agent filters to it alone.
echo "$JSON" | grep -q "\"pid\": $CODEX_PID," || fail "codex stand-in not listed"
ONLY=$(CLAUDE_CONFIG_DIR="$WORK/config" "$BIN" --json --agent codex)
echo "$ONLY" | grep -q '"agent": "codex"' || fail "--agent codex found nothing"
echo "$ONLY" | grep -q '"agent": "claude"' && fail "--agent codex still listed Claude"

# 5. The doctor report: it should see the stand-in and explain the leftover
#    file, print plain text when piped, and with --redact leave out the
#    session's name and folder.
DOC=$(CLAUDE_CONFIG_DIR="$WORK/config" "$BIN" doctor) || fail "doctor exited with an error"
echo "$DOC" | grep -q '"smoke test"' || fail "doctor missing the stand-in"
echo "$DOC" | grep -q 'smoke-secret-folder' || fail "doctor missing the stand-in's folder"
echo "$DOC" | grep -q 'sessions that have ended' || fail "doctor didn't explain the leftover file"
echo "$DOC" | grep -q "$ESC" && fail "colour codes in piped doctor output"
RED=$(CLAUDE_CONFIG_DIR="$WORK/config" "$BIN" doctor --redact) || fail "doctor --redact exited with an error"
echo "$RED" | grep -q 'smoke test' && fail "doctor --redact showed the session name"
echo "$RED" | grep -q 'smoke-secret-folder' && fail "doctor --redact showed the session folder"
echo "$RED" | grep -q '\[session 1\]' || fail "doctor --redact has no placeholder"

# 6. Uninstall, on a throwaway copy so the real build is left alone. The
#    home and data folders point into the throwaway folder too, so it can
#    never touch your real timeline (see src/timeline.rs).
mkdir -p "$WORK/bin" "$WORK/home" "$WORK/data"
cp "$BIN" "$WORK/bin/flockbar"
HOME="$WORK/home" XDG_DATA_HOME="$WORK/data" "$WORK/bin/flockbar" uninstall < /dev/null > /dev/null 2>&1 && fail "uninstall ran without confirmation"
[ -f "$WORK/bin/flockbar" ] || fail "uninstall removed the file without confirmation"
HOME="$WORK/home" XDG_DATA_HOME="$WORK/data" "$WORK/bin/flockbar" uninstall --yes > /dev/null || fail "uninstall --yes failed"
[ -f "$WORK/bin/flockbar" ] && fail "uninstall --yes left the file behind"

echo "smoke test passed"
