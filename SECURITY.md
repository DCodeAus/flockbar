# Security

## Reporting a vulnerability

Please **don't open a public issue** for a security problem.

Report it privately through GitHub instead: on this repository, go to
**Security › Report a vulnerability**. That sends it only to the maintainer.
(This option appears once the repository is public; until then, contact
the maintainer through GitHub.)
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
  to jump to a session;
- when you run `flockbar doctor`: the same things again, plus the menu bar
  app's settings file (only its on/off switches are shown), whether its lock
  file and `Flockbar.app` exist, and on Windows its "start at sign-in" entry
  in the registry (`reg query`). The report counts Claude Code's status files
  and says why any were ignored, but never prints their contents or anyone's
  command line.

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
its own port), always at `127.0.0.1` (your own computer), with a 2-second
limit and an 8 MB cap on the reply.

**Other programs it runs:** only built-in system tools (`ps`, `lsof`,
`pmset`, `ioreg`, `sysctl`, `osascript`, `open`; PowerShell and `reg.exe` on
Windows; `notify-send` for the Linux tray app's notifications, and only if
it's in a system folder), plus
`tmux` if you use it and `docker` if it's installed (only ever to list and
inspect containers; it never starts, stops or enters one). They're run by
full path from the system folders (and Docker's own install folders for
`docker`), so a look-alike program elsewhere on your PATH can't stand in for
them, and with arguments passed directly (no shell), so nothing in a
session name or path can become a command. Values handed to AppleScript or PowerShell go in as
separate arguments or environment variables, never pasted into script text.

**Text from other programs** (session names, folders, app, model and
container names) is cleaned of control characters before it's shown in the
table, the doctor report, the menu or a notification: escape codes, other
control characters and the Unicode characters that reverse text direction
are shown as `?`, so a name can't clear your screen, retitle your terminal
window, plant a clickable link or disguise itself. `--json` keeps the text
exactly as it was, with those characters escaped by the JSON format.

**Changes it can make:** bring a window to the front when you ask; turn
"Open at login" on or off when you tick it (on Linux this writes or deletes
`~/.config/autostart/flockbar.desktop`, which only starts the tray app by its
own full path); show a notification when an
agent is waiting (only its name, tool, app and folder, which stay on your
computer); save its settings (the tick boxes under Settings: notifications, CPU and GPU in the
menu bar, details in the main menu) in a small file
(`~/Library/Application Support/Flockbar/settings.json`, or
`%APPDATA%\Flockbar\settings.json` on Windows, `~/.config/flockbar/settings.json`
on Linux) and a lock file beside it so only one copy runs; remove itself when you run
`flockbar uninstall` (after asking; on Linux also the tray app, its launcher
and icon, and its autostart file, the last two only if they start the tray
app in the same folder). On Linux the tray library also writes the icon as
a small picture in `$XDG_RUNTIME_DIR/tray-icon` (or `/tmp/tray-icon`) for
the panel to read, and removes it on exit.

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
  linting, and `cargo audit` against the RustSec database of known
  vulnerabilities in the libraries used.
- GitHub Actions are pinned to exact versions (commit hashes), and
  Dependabot proposes updates to them and to the Rust libraries.
- The Linux command-line tool is a static build; the Linux tray app is
  linked to the system's GTK 3 and loads the AppIndicator library at start,
  so it uses whatever versions your distribution has installed.
- Each download is published with a SHA-256 checksum, which `install.sh` and
  `install.ps1` verify before installing anything.
- The [OpenSSF Scorecard](https://scorecard.dev/viewer/?uri=github.com/DCodeAus/flockbar)
  checks the repository's security habits every week and on every change to
  `main` ([.github/workflows/scorecard.yml](.github/workflows/scorecard.yml)).
  Anything it flags shows up under **Security › Code scanning**.

**Known limits:**

- The checksum proves a download wasn't corrupted, not who made it: it comes
  from the same GitHub release as the file.
- The macOS app is signed "ad hoc", not with an Apple Developer ID, so it
  isn't notarised by Apple and macOS asks you to confirm it the first time
  (System Settings › Privacy & Security › Open Anyway). Developer ID signing
  and notarisation are planned.
- Windows binaries aren't code-signed.
