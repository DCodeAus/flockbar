# Flockbar

[![CI](https://github.com/DCodeAus/flockbar/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/DCodeAus/flockbar/actions/workflows/ci.yml?query=branch%3Amain)
[![Latest release](https://img.shields.io/github/v/release/DCodeAus/flockbar)](https://github.com/DCodeAus/flockbar/releases/latest)
[![Licence: MIT OR Apache-2.0](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)](#licence)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/DCodeAus/flockbar/badge)](https://scorecard.dev/viewer/?uri=github.com/DCodeAus/flockbar)
![Platforms: macOS, Windows, Linux](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)

Flockbar herds your AI coding agents: who's busy, who's waiting on you, and
how hard your computer is working. It finds every agent on your computer,
whatever terminal or app it's in. (The icon's dog is a kelpie, the Australian
working sheepdog that herds the flock.)

Run `flockbar` in a terminal and you get something like this:

```
PID    APP                 TTY      STATUS  CPU   MEM     UPTIME  VERSION  FOLDER         NAME
51234  Ghostty             ttys003  busy    112%  1.4 GB  4m      2.1.358  ~/code/my-app  Add login page
50871  Visual Studio Code  ttys007  idle    0%    210 MB  38m     2.1.358  ~/code/api     Fix flaky tests
48210  iTerm               ttys001  idle    0%    188 MB  2h 10m  2.1.354  ~/notes        Weekly write-up

3 sessions · 1 busy · 2 idle · Ghostty 1, Visual Studio Code 1, iTerm 1
CPU 23% · GPU 87% · Memory 31.0 of 36.0 GB · Battery 64%, discharging (5:10 left) · Thermal normal

Local models
  LM Studio · qwen3-32b (19.1 GB) · CPU 4% · 21.3 GB
```

On a Mac, the menu bar app shows the same thing at a glance, like
`>_ 1 busy · CPU 23% · GPU 87%`. Click it to see every session and jump to one.

<img src="docs/images/menu.jpg" width="700" alt="The Flockbar menu open in the Mac menu bar, listing sessions grouped by project, with the Details submenu showing each session's folder">

When an agent finishes and is waiting for you, Flockbar can tell you:

<img src="docs/images/notification.png" width="350" alt="A Mac notification: Add login page is waiting for you">

> Unofficial community tool. Not made by or affiliated with Anthropic,
> OpenAI, Google, GitHub, Cursor or any other vendor.

## Install

**Mac app** (macOS 13 Ventura or later). Download `flockbar-<version>.dmg` from the
[latest release](https://github.com/DCodeAus/flockbar/releases/latest), open
it and drag Flockbar into Applications. The app isn't notarised yet, so the
first time you open it macOS may say it can't check it. Go to System Settings ›
Privacy & Security, scroll down and click **Open Anyway**. When it asks about
notifications, click **Allow** so it can tell you when an agent is waiting.

**Homebrew (Mac).** This installs the app and the `flockbar` command, and
`brew upgrade` keeps them current. Homebrew asks you to trust a cask from
outside its main collection once, before the first install. Run
`brew update` first, so Homebrew's own latest security fixes are in place:

```sh
brew update
brew trust --cask dcodeaus/tap/flockbar
brew install --cask dcodeaus/tap/flockbar
```

**Windows.** In PowerShell. This installs the tray app and the `flockbar`
command, adds Flockbar to the Start menu and starts it:

```powershell
irm https://raw.githubusercontent.com/DCodeAus/flockbar/main/install.ps1 | iex
```

**macOS or Linux command line.** In Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/DCodeAus/flockbar/main/install.sh | sh
```

On a Linux desktop the same command also installs the tray app and adds
Flockbar to your app list (see [Linux tray app](#linux-tray-app)). Add
`sh -s -- --no-tray` instead of `sh` to skip it, or `sh -s -- --with-tray`
to install it from an ssh session.

The one-liners download the right build, check it and install it for your
user only, with no admin rights needed. You can read
[install.sh](install.sh) and [install.ps1](install.ps1) first.

<details>
<summary>Download a file yourself, or build from source</summary>

Pick the file for your computer from the
[latest release](https://github.com/DCodeAus/flockbar/releases/latest):

| Computer | File |
|---|---|
| Mac with Apple Silicon (M1 and later) | `flockbar-aarch64-apple-darwin.tar.gz` |
| Intel Mac | `flockbar-x86_64-apple-darwin.tar.gz` |
| Linux, Intel/AMD 64-bit | `flockbar-x86_64-unknown-linux-musl.tar.gz` |
| Linux, ARM 64-bit (Raspberry Pi 4/5, Graviton) | `flockbar-aarch64-unknown-linux-musl.tar.gz` |
| Linux tray app, Intel/AMD or ARM 64-bit | `flockbar-menu-x86_64-linux.tar.gz` / `flockbar-menu-aarch64-linux.tar.gz` |
| Windows, Intel/AMD | `flockbar-x86_64-pc-windows-msvc.zip` |
| Windows on ARM (Snapdragon, Surface Pro X) | `flockbar-aarch64-pc-windows-msvc.zip` |

On macOS or Linux, unpack it and put it on your PATH:

```sh
tar -xzf flockbar-*.tar.gz
mkdir -p ~/.local/bin && mv flockbar ~/.local/bin/
```

The Linux tray app's download holds `flockbar-menu`, a `flockbar.desktop`
launcher (its `Exec=` line expects `flockbar-menu` on your PATH; change it
to the full path if not) and the icon `flockbar.png`.

On a Mac, a file downloaded in a browser is blocked the first time. Clear
that with:

```sh
xattr -d com.apple.quarantine ~/.local/bin/flockbar
```

On Windows, right-click the .zip, choose Extract All, and move
`flockbar.exe` into a folder on your PATH (or run it in place with
`.\flockbar.exe`).

Each program download has a `.sha256` file next to it (its checksum).
Download both into the same folder and check the file wasn't damaged on the
way:

```sh
shasum -a 256 -c flockbar-aarch64-apple-darwin.tar.gz.sha256    # Linux: sha256sum -c
```

On Windows, `Get-FileHash flockbar-x86_64-pc-windows-msvc.zip` in
PowerShell prints the checksum to compare with the one in the `.sha256` file.

Every download also has a signed build record showing which commit built
it. With the [GitHub CLI](https://cli.github.com) you can check a file
really came from this project:

```sh
gh attestation verify flockbar-aarch64-apple-darwin.tar.gz --repo DCodeAus/flockbar
```

Each release also lists every library in the downloads, with its version
and licence, in `flockbar-<version>.cdx.json` (a software bill of
materials, or SBOM, in CycloneDX format). It has a build record too, so
`gh attestation verify flockbar-0.2.0.cdx.json --repo DCodeAus/flockbar`
works the same way.

To build from source you need Rust (`brew install rust`,
`winget install Rustlang.Rustup`, or [rustup.rs](https://rustup.rs)):

```sh
cargo install --git https://github.com/DCodeAus/flockbar
```

</details>

## Using it

```sh
flockbar                  # list every session once
flockbar --watch          # live view, refreshes every 2 seconds (-n 5 for every 5)
flockbar --by-project     # group sessions by git repository (also -p)
flockbar --agent codex    # only one tool's sessions
flockbar --folder .       # only sessions working in this folder or inside it (also -f)
flockbar --json           # output for scripts
flockbar focus 51234      # jump to that session's window and tab
flockbar doctor           # health report for bug reports (--redact hides names)
flockbar today            # today's busy and waiting times (needs the timeline, below)
flockbar uninstall        # remove Flockbar
flockbar --help           # everything else
```

`focus` finds the exact tab in iTerm, Terminal and tmux, and in Ghostty
when the tab's title matches the session's name. For other apps, and on
Windows, it brings the window forward.

On Linux, it brings the terminal's window forward on an X11 desktop. That
needs `wmctrl` (or `xdotool`), which most systems don't have yet: install
it with `sudo apt install wmctrl` (Fedora: `sudo dnf install wmctrl`).
Wayland desktops (the default on recent GNOME and KDE) don't let one app
bring another app's window to the front, on purpose, so there `focus` can
only pick the right tmux pane. Run your sessions inside tmux to jump to
them anywhere, including over SSH. `flockbar doctor` says which kind of
desktop you have and whether `wmctrl` is installed.

### The menu bar app

The readout next to the `>_` icon shows how many Claude Code sessions are
busy, plus CPU and GPU use. Sessions stuck waiting for you to answer (a
permission prompt, say) come first: `1 waiting · 2 busy · CPU 23%`. A low battery shows up too when you're unplugged.
A high GPU figure with low CPU usually means a local model is answering.

Click the icon and you get a short menu:

```
3 sessions · 1 busy · 2 idle · CPU 23% · GPU 11%
──────────────
●  Add login page — Ghostty
○  Fix flaky test — iTerm
○  Write docs — Visual Studio Code
──────────────
Details  ›
Settings ›
──────────────
Refresh now
Quit menu bar app (sessions keep running)
```

Each line is one session (● busy, ○ idle, ◐ waiting for your answer,
◌ unknown) and the app it's in.
Click one to jump to it. The first time, macOS asks if Flockbar may control
iTerm, Terminal or Ghostty. Click OK, or it can only bring the app forward.
If a jump doesn't work, Flockbar says why: in a notification if those are
on, otherwise in a note at the top of the menu for a minute. Sessions in
different projects are grouped under the project's name.

**Details** has the numbers: the machine's CPU, GPU, memory, battery and
heat, each session's folder, CPU, memory and process ID, and any local model
servers.

Sessions refresh every 3 seconds. The slower readings have their own
timings, to keep the app light: GPU, battery, heat and memory pressure
every 15 seconds (every 60 while no AI session is running), Docker
containers every 30 seconds, and which models a local server has loaded
every 15 seconds. **Refresh now**, and waking the computer from sleep,
take every reading again straight away.

**Settings** has the switches:

- **Notify when an agent is waiting** (see below).
- **Open at login** starts Flockbar by itself.
- **Show CPU and GPU in the menu bar**: untick it to show only the busy
  count next to the icon.
- **Show details in the main menu**: tick it to get the full view in the
  main menu instead of the Details submenu.
- **Keep a timeline of agent activity** (off unless you tick it) and
  **Clear timeline**: see below.

**Quit** closes only Flockbar; your sessions keep running.

When a Claude Code session finishes a turn that took 20 seconds or more, you
get a "waiting for you" notification. Click it to jump to that session.
Short turns don't notify. Newer Claude Code versions also say when a
session is blocked mid-turn waiting for you (a permission prompt, say);
that notifies straight away, once, however long the turn has run.
Turn it off with **Notify when an agent is waiting** under **Settings**.

On Windows the icon sits in the system tray by the clock, with the same menu
(minus the menu bar setting: hover over the icon for the busy count and CPU).
If you can't see it, it may be hidden under the **^** arrow; drag it onto the
taskbar. Clicking a "waiting for you" notification jumps to that session's
window, as on a Mac, when the tray app was installed with `install.ps1`
(it registers Flockbar's notification identity and a `flockbar:` link for
that; see [SECURITY.md](SECURITY.md)). Windows sometimes won't let the
window come forward; then the app flashes in the taskbar instead. A copy
started without installing still shows notifications, under Windows
PowerShell's name, but clicking them does nothing. Battery, GPU and heat
aren't shown on Windows yet (on Linux, battery is shown but GPU and heat
aren't).

### Today timeline (optional)

Tick **Settings › Keep a timeline of agent activity** and the menu bar /
tray app keeps a short record of your day. A **Today** submenu appears after
**Details**, with a line per session, busiest first:

```
Add login page: busy 1h 20m, waited 25m, 6 turns
```

"Busy" is time the agent spent working. "Waited" is time it sat idle after
a turn, or blocked mid-turn on a prompt, waiting for you. `flockbar today` prints the same as a table
(`flockbar today --json` for scripts). It only reads; only the menu bar /
tray app records, while it's running. Times are approximate: the app looks
every few seconds, and only Claude Code reports busy and idle. A session
that's busy while the app restarts counts one extra turn, and waiting time
starts again at midnight and after the app restarts.

What's kept: each session's key (Claude Code's session id, or the process
ID), its name, its tool, its project folder's name and the times it started,
went busy, went idle, waited for you and ended. Never what you or the agent wrote. Claude
Code may make up a session's name from the conversation, so a stored name
can hint at what that session was about; the timeline stores the same names
the menu shows, and **Clear timeline** removes them. It stays on this
computer, in one file per day
(`~/Library/Application Support/Flockbar/timeline/` on a Mac,
`%LOCALAPPDATA%\Flockbar\timeline\` on Windows,
`~/.local/share/flockbar/timeline/` on Linux), and files older than 14 days
are deleted. Unticking stops recording but keeps the files;
**Clear timeline** deletes them.

### Linux tray app

On Linux the icon sits in the desktop's tray (the panel's status area) with
the same menu. `install.sh` installs it on a desktop for Intel/AMD and ARM
computers. Open **Flockbar** from your app list, then tick **Settings › Open
at login** to have it start by itself (that writes
`~/.config/autostart/flockbar.desktop`).

- **GNOME** (Fedora, Debian and others) doesn't show tray icons out of the
  box. Install the **AppIndicator and KStatusNotifierItem Support**
  extension. Ubuntu already includes it; KDE, Cinnamon, MATE, Xfce and
  Budgie show tray icons as they are.
- It needs GTK 3 and the AppIndicator library, which most desktops
  already have. If it says it can't create the icon, on Debian or Ubuntu run
  `sudo apt install libgtk-3-0 libayatana-appindicator3-1`.
- Notifications use `notify-send` (`sudo apt install libnotify-bin` if it's
  missing; the menu says when it is).
- Tray icons on Linux don't show a tooltip. Panels that support labels show
  the "2 busy · CPU 23%" readout beside the icon instead; others show only
  the icon, and the menu's first line has the same figures.
- Clicking a session jumps to it on an X11 desktop with `wmctrl` installed,
  and picks the right tmux pane anywhere (see `focus` above). On Wayland it
  can't bring the window forward.

Agents running inside Docker containers (for example a sandbox container for an agent) are
listed too while Docker is running. You can't jump to those ones.

## What it finds

AI tools: Claude Code, Codex CLI, Gemini CLI, Copilot CLI, Cursor Agent,
opencode, Aider, Mistral Vibe, Qwen Code, Amp and Crush. Busy, idle or
waiting is only shown for Claude Code, because the others don't report it. A tool started by
another session (say `claude -p` or `codex exec` run from a Claude Code
session's shell) is listed as a helper, indented under that session.

Local model servers: LM Studio, Ollama and llama.cpp, with the models they
have loaded. LM Studio only answers when its server is on (Developer tab ›
Start server).

It runs on macOS, Linux (including Raspberry Pi) and Windows 10/11.

What the columns mean:

| Column | Meaning |
|---|---|
| PID | Process id, for `flockbar focus <pid>` (or `kill <pid>` if one is stuck) |
| AGENT | Which tool. Only shown when more than one kind is running |
| APP | Where it's running: Ghostty, iTerm, VS Code, tmux, ssh, Windows Terminal… |
| TTY | The terminal tab. `-` means none (always `-` on Windows) |
| STATUS | `busy` = working, `idle` = its turn is done, waiting for you, `waiting` = blocked mid-turn until you answer (a permission prompt, say; newer Claude Code versions), `?` = unknown. Any other state Claude Code reports is shown as it is |
| CPU, MEM | Use by the session and everything it started, like builds and tests, except helpers listed under it. 100% CPU is one full core |
| UPTIME, VERSION, FOLDER, NAME | How long it's been open, its Claude Code version, its folder and its title |

## Privacy

Flockbar only reads. It never starts, stops or types into a session, and
never reads Claude Code's key files or conversations. Nothing leaves your
computer. The only network traffic is asking local model servers that are
already running what they've loaded, at 127.0.0.1 (your own machine). The
optional [Today timeline](#today-timeline-optional) is off unless you turn
it on, and stays on your computer.
[SECURITY.md](SECURITY.md) lists exactly what it touches and how to report a
problem privately.

## Troubleshooting

- **`command not found: flockbar`**: add
  `export PATH="$HOME/.local/bin:$PATH"` to `~/.zshrc` (or `~/.bashrc`) and
  open a new terminal.
- **Windows says "not recognized"**: open a new terminal window after
  installing.
- **Jumping brings the app forward but not the tab**: allow Flockbar in
  System Settings › Privacy & Security › Automation.
- **The menu bar icon is missing**: on a crowded menu bar, especially on a
  notched MacBook, it can hide behind the notch. Quit a few other menu bar
  apps.
- **A session shows `?` and no name**: it's an older Claude Code that doesn't
  write a status file. Restart it on a newer version.
- **Something else**: run `flockbar doctor` and paste the output into a bug
  report. It says what Flockbar can see and why, with a hint for each
  problem. `flockbar doctor --redact` hides session names and folders.
- **Still stuck**: run it again with the debug log on and attach what it
  prints: `FLOCKBAR_DEBUG=1 flockbar` (PowerShell:
  `$env:FLOCKBAR_DEBUG=1; flockbar`). For the menu bar / tray app, give a
  file instead, e.g. `FLOCKBAR_DEBUG=~/flockbar-debug.log`, quit the app and
  start it from a terminal: on a Mac,
  `FLOCKBAR_DEBUG=~/flockbar-debug.log /Applications/Flockbar.app/Contents/MacOS/flockbar-menu`;
  on Linux, `FLOCKBAR_DEBUG=~/flockbar-debug.log flockbar-menu`; on Windows,
  `$env:FLOCKBAR_DEBUG="$HOME\flockbar-debug.log"; & "$env:LOCALAPPDATA\Programs\flockbar\flockbar-menu.exe"`. It lists the tools Flockbar ran and the files it skipped,
  never conversation content; see [SECURITY.md](SECURITY.md) for exactly
  what's in it. Unset it when you're done: the app adds to the file on
  every refresh.

## Uninstall

Run `flockbar uninstall`. It asks first, then removes the program (on Windows
also the tray app, its Start menu shortcut, startup entry and notification
entries, the folder, its PATH entry, the Installed apps entry and the
optional timeline's files; on Linux also the tray
app, its app-list entry, icon and autostart file, and the optional
timeline's files when the tray app goes too). If you installed with cargo
it tells you to use `cargo uninstall flockbar` instead. Claude Code and your `~/.claude` folder
are never touched.

If the `flockbar` command came with the Mac app (the .dmg or
`brew install --cask`), it lives inside `Flockbar.app`, so `flockbar
uninstall` leaves it alone and tells you to remove the whole app instead:
`brew uninstall --cask flockbar`, or the steps below.

For the Mac app on its own, untick **Open at login**, choose **Settings ›
Clear timeline** if you kept one, choose **Quit**, and drag Flockbar from
Applications to the Bin.

## Contributing

Help is welcome. Pick the guide that fits:

- [CONTRIBUTING.md](CONTRIBUTING.md): setting up, the checks to run, and the house rules.
- [AGENTS.md](AGENTS.md): the rules, commands and pitfalls in brief, for anyone working with an AI coding agent.
- [Onboarding](docs/ONBOARDING.md): new to Rust or this codebase? From clone to your first change, fast.
- [Architecture](docs/ARCHITECTURE.md): the engineer's deep dive into how every part fits together.
- [How it works](docs/HOW-IT-WORKS.md): a plain-English tour for anyone curious.
- [Decision records](docs/decisions/README.md): why it's written in Rust, why it never reads conversations, and other big choices.
- [Performance](docs/PERFORMANCE.md): measurements, benchmarks and what the cost depends on.

## For maintainers

Releases, the Homebrew tap and build notes are in
[CONTRIBUTING.md](CONTRIBUTING.md#maintainer-notes).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT licence](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in Flockbar by you, as defined in the Apache-2.0
licence, shall be dual licensed as above, without any additional terms or
conditions.
