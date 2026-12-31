# Security

## Reporting a vulnerability

Please **don't open a public issue** for a security problem.

Report it privately through GitHub instead: on this repository, go to
**Security › Report a vulnerability**. That sends it only to the maintainer.
Include what you found, how to reproduce it, and what an attacker could do
with it.

You'll get a reply as soon as possible. Once a fix is ready it's released
straight away (security fixes are released by hand rather than waiting for
the weekly release), and the advisory credits you
unless you'd rather it didn't.

Only the latest release is supported; fixes aren't backported.

## What this tool can and can't do

Flockbar is designed to see a lot and change almost nothing. Knowing
its boundaries helps you judge reports, and judge whether to trust it.

**It reads:**

- the system's list of running programs, including their command lines and
  CPU and memory use (command lines are kept in memory only: never printed,
  saved, logged or included in `--json`);
- the `.json` status files in Claude Code's `~/.claude/sessions` folder (files
  over 1 MB are skipped);
- each session's current folder;
- on macOS, GPU use (`ioreg`), battery and thermal state (`pmset`) and memory
  pressure (`sysctl`); on Linux, the battery folder in `/sys`;
- tmux's pane list, if tmux is running;
- which models local model servers have loaded (see network, below);
- if the `docker` command is installed and Docker is running, the list of
  running containers, the programs inside them (with command lines, kept in
  memory only as above) and each container's starting folder (`docker ps`,
  `docker top`, `docker inspect`, with a 1.5-second limit in total);
- Ghostty, iTerm and Terminal tab titles and terminals, only when you ask it
  to jump to a session; likewise tmux's list of attached terminals
  (`tmux list-clients`) and, on Linux, the list of windows and their owners'
  process ids (`wmctrl -lp` or `xdotool search --pid`);
- when you run `flockbar doctor`: the same things again, plus the menu bar
  app's settings file (only its on/off switches are shown), how many days
  the optional timeline holds and how many of its lines couldn't be read
  (only those counts, never what's in them), whether its lock
  file and `Flockbar.app` exist, and on Windows its "start at sign-in" entry
  in the registry (`reg query`). The report counts Claude Code's status files
  and says why any were ignored, but never prints their contents or anyone's
  command line;
- on Windows, when the tray app starts its notifications: its own
  `flockbar:` link and notification identity entries in the registry
  (`reg query`), to check they open this same copy.

**It never:**

- reads Claude Code's `.key` files, conversation history or any credentials;
- sends anything off your computer;
- starts, stops, or types into any session or program;
- passes control characters or escape codes from other programs' text on to
  your terminal;
- needs or asks for admin rights;
- installs anything beyond itself (no background services, helpers or login
  hooks; "Open at login" uses macOS's own login items, the registry's
  per-user startup list on Windows, or one autostart file on Linux, and is
  off by default). The one addition is on Windows: `install.ps1` registers
  a per-user `flockbar:` link type so notifications can be clicked (see
  "Clickable notifications on Windows" below).

**Network:** the only connections are to local model servers that are
**already running** (LM Studio on port 1234, Ollama on 11434, llama.cpp on
its own port), always at `127.0.0.1` (your own computer), with time
limits (0.3 seconds to connect, 2 seconds for the whole reply) and an 8 MB
cap on the reply.

Before asking, Flockbar checks which process is listening on that port
(`lsof` on macOS, `/proc/net/tcp`, `/proc/net/tcp6` and `/proc/<pid>/fd` on Linux,
`netstat -ano` on Windows). It only asks if every listener is the server
it found in the process list or one of the processes that server
started. If another program holds the port, the server is listed as
"models unknown (port held by another program)"; if the owner can't be
checked, "models unknown (couldn't check who owns the port)". This stops
another program on your computer from opening the port first and feeding
Flockbar made-up model names. There is a gap of a few milliseconds between
this check and the request; if the server quit in exactly that moment and
another program took the port, the worst it could do is show made-up model
names (cleaned like all shown text) until the servers are next asked (the
menu bar app and `--watch` ask again up to every 15 seconds). It
doesn't protect against a program that
already runs as you and sets out to tamper with Flockbar itself: such a
program could change what Flockbar shows in other ways. On macOS, `lsof`
without admin rights only sees your own programs' sockets, so a
listener opened by another user account on the computer isn't seen. On
Linux, when a
server runs as a separate user (as Ollama's installer sets it up) and its
open sockets can't be read, a listener opened by that same user counts as
the server's, since a program running as you can't open one as someone
else.

**Other processes' environment variables:** on macOS the kernel returns a
process's environment variables in the same buffer as its command line;
Flockbar reads only the command-line part and wipes the buffer after use.

**Other programs it runs:** only built-in system tools (`ps`, only if
reading the process list directly fails; `lsof`,
`pmset`, `ioreg`, `sysctl`, `osascript`, `open`; PowerShell, `reg.exe` and
`netstat.exe` on Windows; `notify-send` for the Linux tray app's notifications, and only if
it's in a system folder), plus
`tmux` if you use it, `wmctrl` or `xdotool` on Linux if installed (only to
list windows and bring one forward when you ask to jump), and `docker` if
it's installed (only ever to list and
inspect containers; it never starts, stops or enters one). They're run by
full path from a fixed list of system folders (including Homebrew's and
Snap's, and Docker's own install folders for `docker`), never looked up on
your PATH, so a look-alike program elsewhere on your PATH can't stand in for
them, and with arguments passed directly (no shell), so nothing in a
session name or path can become a command. Values handed to AppleScript or PowerShell go in as
separate arguments or environment variables, never pasted into script text.
When jumping to a session, the only values passed to tmux, wmctrl and
xdotool are numbers (process and window ids, the window id written out again
from the number Flockbar read), tmux targets that are a plain name, a
window number and a pane number (letters, digits, `_` and `-`, at most 100
characters, not starting with `-`, with `=` put in front by Flockbar so tmux
matches the name exactly), and the terminal path of an attached tmux
client (`/dev/` then letters, digits, `/`, `_`, `.` or `-`, no `..`) for
`tmux switch-client -c`; anything else skips that step.

**Text from other programs** (session names, folders, app, model and
container names) is cleaned of control characters before it's shown in the
table, the doctor report, the menu or a notification: escape codes, other
control characters and the Unicode characters that reverse text direction
are shown as `?`, so a name can't clear your screen, retitle your terminal
window, plant a clickable link or disguise itself. `--json` keeps the text
exactly as it was, with those characters escaped by the JSON format.

**Changes it can make:** bring a window to the front when you ask (inside
tmux, that also selects the session's window and pane, and may switch the
terminal you used last over to that tmux session); turn
"Open at login" on or off when you tick it (on Linux this writes or deletes
`~/.config/autostart/flockbar.desktop`, which only starts the tray app by its
own full path); show a notification when an
agent is waiting (only its name, tool, app and folder, which stay on your
computer), or when jumping to a session didn't work (its name and why), only
while the Notify setting is ticked; save its settings (the tick boxes under Settings: notifications, CPU and GPU in the
menu bar, details in the main menu, the optional timeline) in a small file
(`~/Library/Application Support/Flockbar/settings.json`, or
`%APPDATA%\Flockbar\settings.json` on Windows, `~/.config/flockbar/settings.json`
on Linux) and a lock file beside it so only one copy runs (in
`%LOCALAPPDATA%\Flockbar` on Windows); only if you set `FLOCKBAR_DEBUG` to a
file path, add lines to that debug log file (see below); remove itself when you run
`flockbar uninstall` (after asking; on Linux also the tray app, its launcher
and icon, and its autostart file, the last two only if they start the tray
app in the same folder). On Linux the tray library also writes the icon as
a small picture in `$XDG_RUNTIME_DIR/tray-icon` (or `/tmp/tray-icon`) for
the panel to read, and removes it on exit.

**The optional timeline** (off by default; see
[decision 0004](docs/decisions/0004-opt-in-timeline.md)): only if you tick
**Keep a timeline of agent activity**, the menu bar / tray app writes a line
each time a session starts, goes busy, goes idle or ends. Each line holds
only the time, which of those happened, a session key (Claude Code's session id, or the process ID),
the tool's name, the session's name and the project folder's name (not its
path). Never prompts, conversation content or file contents, which Flockbar
doesn't read in the first place. Claude Code may make up a session's name
from the conversation, so a stored name can hint at what that session was
about; the timeline stores the same names the menu shows, and **Clear
timeline** removes them. It's written only to this computer, one
file per day, in `~/Library/Application Support/Flockbar/timeline/` (macOS),
`%LOCALAPPDATA%\Flockbar\timeline\` (Windows) or
`$XDG_DATA_HOME/flockbar/timeline/` (Linux, `~/.local/share/...` by default),
with the folder readable only by you (0700) and each file too (0600) on
macOS and Linux. Files older than 14 days are deleted at start-up and daily,
and a day's file stops at about 2 MB. Unticking stops recording and keeps
the files; **Clear timeline** deletes them (only files named like
`2026-12-30.jsonl`, then the folder if it's empty), as does
`flockbar uninstall` on Linux and Windows when it removes the tray app too.
`flockbar today` only reads them; the command-line tool never records.

**What the debug log contains** (off unless you set `FLOCKBAR_DEBUG`):
with `FLOCKBAR_DEBUG=1` both programs write extra lines to stderr, and with
`FLOCKBAR_DEBUG=/path/to/file.log` they add them to that file instead
(created readable only by you on macOS and Linux; if a symbolic link is in
the file's place, it's refused rather than followed). It stops after about
10 MB, with a last line saying so, and a status file skipped for the same
reason is mentioned once rather than on every refresh. Each line is one of:
an outside tool Flockbar ran (its program name, how many arguments it was
given, how long it took and its exit status, or that it timed out or isn't
installed; for Docker, which `docker` subcommand, never its arguments,
and when Flockbar leaves an unresponsive Docker alone for a minute); how
many processes the process list held; a Claude Code status
file that was skipped and why (by file name, like `12345.json`: too big,
unreadable, not a JSON object, or a start time that doesn't match its
process); or a problem writing the optional timeline (which file, and the
system's error). It never contains tokens, environment variables,
conversation content, session names, what's in a status or timeline file,
the arguments of the tools it runs (they can hold window titles) or the
command lines of other programs. Your home folder is written as `~`
wherever it appears, and control characters are replaced. Nothing is sent
anywhere; you choose whether to attach it to a bug report. The code is in
`src/debug.rs`.

**Clickable notifications on Windows:** `install.ps1` adds two entries to
your own part of the registry (HKCU, no admin rights):
`HKCU\Software\Classes\AppUserModelId\DCodeAus.Flockbar` (just the name
"Flockbar", so notifications show under it; the Start menu shortcut it
creates carries the same ID) and
`HKCU\Software\Classes\flockbar`, a `flockbar:` link type that starts
`flockbar-menu.exe --open-session "<link>"`. Each notification carries a
link like `flockbar:session/1234`. Any program on your computer can open
such a link, and so can a web page (browsers ask first), so the tray app
treats it as untrusted: it accepts only that exact shape with a plain
number, and the only thing it does is ask PowerShell to bring forward the
window of a session that's in its list at that moment (Windows may refuse,
and flash the app in the taskbar instead). Nothing from the link is run,
passed to a shell or written anywhere. `flockbar uninstall` removes both
entries if the link starts the tray app in the same folder. Without them,
or if the link starts a different copy (for example one unzipped by hand
runs while another is installed), notifications are shown under Windows
PowerShell's name and clicking them does nothing.

## How releases are built

- Every release is built by GitHub Actions from a commit on `main` that has
  already passed all checks; nothing is built on a personal machine.
- The checks include unit and end-to-end tests on macOS, Linux and Windows,
  linting, and supply-chain checks on every library used, with cargo-deny
  ([deny.toml](deny.toml)): known vulnerabilities and unsound code (the
  RustSec database), licences (only permissive ones on an allow list, plus
  one MPL-2.0 library deep in the tray app's dependencies), and source
  (crates.io only, no git repositories). Any exception is listed in
  `deny.toml` with the reason.
- Each release includes a software bill of materials,
  `flockbar-<version>.cdx.json` (CycloneDX JSON), listing every library in
  the downloads with its version and licence, so you can check a release
  against new advisories yourself. A release can't go out without it.
- The parsers of Claude Code's status files, model servers' replies,
  `ps` and `docker` output, `.git` files, macOS tools' output (`ioreg`,
  `pmset`), the direct process-list readers (macOS and Linux), timeline
  files and `flockbar:` links, and the cleaner for shown text, are fuzz
  tested weekly ([.github/workflows/fuzz.yml](.github/workflows/fuzz.yml),
  the macOS process-list targets on a macOS runner) and property tested
  on every change. The tmux,
  `wmctrl` and port-check parsers are property tested on every change but
  not fuzzed, and neither is the menu app's settings file.
- GitHub Actions are pinned to exact versions (commit hashes), and
  Dependabot proposes updates to them and to the Rust libraries.
- The Linux command-line tool is a static build; the Linux tray app is
  linked to the system's GTK 3 and loads the AppIndicator library at start,
  so it uses whatever versions your distribution has installed.
- Each download is published with a SHA-256 checksum, which `install.sh` and
  `install.ps1` verify before installing anything.
- Each download, and the SBOM, also gets a signed build record (GitHub
  artifact attestation) saying which commit and workflow built it. Check one with
  `gh attestation verify <file> --repo DCodeAus/flockbar`.
- The [OpenSSF Scorecard](https://scorecard.dev/viewer/?uri=github.com/DCodeAus/flockbar)
  checks the repository's security habits every week and on every change to
  `main` ([.github/workflows/scorecard.yml](.github/workflows/scorecard.yml)).
  Anything it flags shows up under **Security › Code scanning**.

**Known limits:**

- The checksum proves a download wasn't corrupted, not who made it: it comes
  from the same GitHub release as the file. The installers check only the
  checksum; to check who built a file, verify its build record with
  `gh attestation verify` as above.
- The macOS app is signed "ad hoc", not with an Apple Developer ID, so it
  isn't notarised by Apple and macOS asks you to confirm it the first time
  (System Settings › Privacy & Security › Open Anyway). Developer ID signing
  and notarisation are planned.
- Windows binaries aren't code-signed.
- The supply-chain checks ignore one advisory: unsound code in `glib`
  (RUSTSEC-2024-0429), which the Linux tray app's GTK libraries pull in.
  Flockbar doesn't use the affected part, and there's no fixed version it
  can move to yet. Notices that a library is no longer maintained are only
  checked for the libraries Flockbar chooses directly, not for the ones
  those bring in.
