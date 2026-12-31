# Changelog

Notable changes to Flockbar, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Releases go out
automatically once a week when something has changed (see
[CONTRIBUTING.md](CONTRIBUTING.md#how-changes-become-releases)), and each
release on GitHub also lists the pull requests it includes.

## [Unreleased]

### Changed

- Flockbar is now dual licensed under MIT OR Apache-2.0, the Rust
  convention, which adds Apache-2.0's patent grant. The licence text is in
  `LICENSE-MIT` and `LICENSE-APACHE`. v0.2.0 and earlier stay MIT.

## [0.2.0] - 2026-12-31

### Added

- `AGENTS.md`: the project's rules, commands and pitfalls in one short
  file that AI coding agents read before working on Flockbar.
- Claude Code's newer `waiting` status (a session blocked until you
  answer, at a permission prompt, say) is shown as its own state: bold
  magenta in the table and counted in its footer ("1 waiting"), marked ◐
  in the menu, and put first in the menu bar text ("1 waiting · 2 busy").
  It sends a "waiting for you" notification straight away, once, and
  counts as waiting time in the timeline. `flockbar doctor` counts it, and
  `--json` passes the status on unchanged.
- Clicking a "waiting for you" notification on Windows now jumps to that
  session, as on macOS. `install.ps1` gives Flockbar its own notification
  identity (in the registry and on its Start menu shortcut) and a per-user
  `flockbar:` link type; `flockbar uninstall` removes them. Copies that
  weren't installed with `install.ps1` still show notifications, just not
  clickable ones. Both installers can also install a local build with
  `FLOCKBAR_LOCAL_DIR`, and a new automated Windows test checks the whole
  setup.
- An optional **Today timeline**, off unless you tick **Settings › Keep a
  timeline of agent activity** in the menu bar / tray app. A **Today**
  submenu then shows how long each session was busy today, how long it
  waited for you and how many turns it took, and `flockbar today` (or
  `flockbar today --json`) prints the same. Only session ids, session
  names, tool names, project folder names and times are kept, on this
  computer only, for 14 days.
  **Clear timeline** deletes it, and `flockbar doctor` says whether it's on,
  how many days it holds and how many lines it couldn't read.
- `flockbar --folder <DIR>` (or `-f`) shows only the sessions working in
  that folder or a folder inside it, for example `flockbar --folder .` for
  the repository you're in. It works with `--json`, `--watch`,
  `--by-project` and `--agent`, and the footer counts only what's shown.
- Jumping to a session now works on Linux. On an X11 desktop it brings the
  terminal's window forward with `wmctrl` (or `xdotool`), and says to
  install wmctrl if neither is there. On Wayland, which doesn't let apps
  bring other windows forward, it explains that instead. `flockbar doctor`
  shows which kind of desktop you have and whether those tools are
  installed.
- Jumping to a session inside tmux, on any system and over SSH, now also
  switches a terminal showing tmux to that session if none was, and brings
  that terminal forward.
- The menu bar / tray app now says when jumping to a session didn't work,
  and why: as a notification if they're on, otherwise as a note at the top
  of the menu for a minute. `flockbar focus` counts selecting the tmux pane
  as success (exit code 0) and prints why the window didn't come forward
  as a note.
- For contributors: fuzz testing of the parsers of status files, model
  server replies, `ps` and `docker` output, `.git` files, macOS tools'
  output, the process lists read straight from macOS and Linux, timeline
  files and Windows' `flockbar:` links (run weekly in CI, and on random
  input in `cargo test`),
  benchmarks of a refresh (`cargo bench`, see
  [docs/PERFORMANCE.md](docs/PERFORMANCE.md)),
  `scripts/linux-test-in-docker.sh` to run the Linux checks from a Mac,
  and `scripts/check-docs.sh`, which checks the docs' links, file paths and
  command options against the code.
- Each release now includes a software bill of materials,
  `flockbar-<version>.cdx.json` (CycloneDX JSON), listing every library in
  the downloads with its version and licence, with its own signed build
  record.
- For contributors: CI checks every library with cargo-deny
  (`deny.toml`): known vulnerabilities, licences, duplicate versions and
  where libraries come from. It replaces `cargo audit`.
- An opt-in debug log for bug reports: set `FLOCKBAR_DEBUG=1` (lines go to
  stderr) or `FLOCKBAR_DEBUG=/path/to/file.log`. It lists each outside tool
  Flockbar ran, how long it took and how it ended, each Claude Code status
  file it skipped and why, and any problem writing the timeline. Your home
  folder shows as `~`, and it never contains conversation content, tokens,
  session names or other programs' command lines. `flockbar doctor` says
  whether it's on and how to turn it on.

### Changed

- Lighter on CPU. On macOS and Linux the process list is now read
  straight from the system (`sysctl` on macOS, `/proc` on Linux) instead of
  by running `ps` twice every refresh; `ps` is only a fallback. That nearly
  halves the menu bar app's CPU use (from about 6% of one core to about
  3.5%, counting the commands it runs) and takes about 80 ms off a one-off
  `flockbar`. Grouping sessions by project and laying out the menu no
  longer slow down sharply with many sessions (the menu is about 7 times
  faster with 200).
- The menu bar / tray app and `flockbar --watch` take each kind of
  reading on its own schedule. Sessions still refresh every 3 seconds (2
  for `--watch`), but the GPU, battery, heat and memory pressure are read
  every 15 seconds (60 when no AI session is running), Docker's containers
  every 30 seconds, and local model servers are asked on a background
  thread every 15 seconds, so a slow model server no longer holds up the
  session list. That cuts the CPU used by the commands the menu bar app
  starts by about 60%. **Refresh now** still takes every reading again,
  and a one-off `flockbar`, `--json` or `doctor` still takes every reading
  fresh (and now asks model servers all at once). After the computer
  wakes from sleep, every reading is taken again straight away.
- The command-line table's "busy" and "idle" counts (in the footer and the
  `--by-project` headings) now count only sessions you started, like the
  menu bar; helper agents are shown separately as "(N helpers)".
- **Refresh now** in the menu bar / tray app looks again straight away,
  instead of waiting for the next regular update.
- Unticking **Notify when an agent is waiting** now stops every
  notification, including "couldn't jump" ones, which show at the top of
  the menu instead.
- CI reports one "CI passed" result for each pull request, and a pull
  request that only changes documentation skips the build and tests.
- Release notes now start with that version's section of this changelog,
  followed by the list of merged pull requests.
- The Homebrew cask's homepage is the Flockbar website.
- New icon: a kelpie (the Australian working sheepdog) herding three
  terminal windows, with a simpler version for small sizes so it stays
  clear at 16 to 64 pixels. It's used for the Mac app, the Linux app list,
  the website and the social preview. The menu bar / tray glyph is
  unchanged. The icon is now drawn by `scripts/make-icon.py`.
- New tagline in the README, on the website and in the Homebrew cask:
  "Flockbar herds your AI coding agents: who's busy, who's waiting on you,
  and how hard your computer is working."
- Where Flockbar keeps its settings, its lock file and the timeline is now
  worked out in one place (`src/paths.rs`) for every system, instead of
  four copies that had to be kept in step. The locations are unchanged. A
  set but empty `HOME` on macOS, or a set but empty `APPDATA` or
  `LOCALAPPDATA` on Windows, now counts as no folder, rather than giving a
  path relative to the current folder.
- `unsafe` code is now refused by the compiler everywhere, in both programs,
  their tests and benchmarks, except the few functions that call the
  system directly (reading the process list on macOS and Linux, and macOS
  login items and notifications in the menu bar app), each of which opts
  in with a stated reason.

### Fixed

- `flockbar uninstall` no longer deletes the command from inside
  `Flockbar.app` (the .dmg or Homebrew cask install), which broke the app.
  It now says to remove the whole app instead.
- A system tool that hangs (tmux, lsof, ps and others) can no longer freeze
  a refresh, `flockbar focus` or a jump from the menu: each is stopped after
  a few seconds (AppleScript after 30, to leave time to answer macOS's
  permission question), and a jump says it timed out.
- `install.sh` can now update flockbar while it's running (for example in
  `--watch` mode): it swaps the new file into place instead of copying over
  the old one. On Windows, `install.ps1` says to close it first instead of
  stopping with Windows' own error.
- Linux: an AI tool that has exited but whose parent never collected it
  (a "zombie", which piles up inside containers with no init program) is
  no longer listed as a running session.
- A session started as a tmux pane's own program (`tmux new -s work
  claude`, with no shell in between) now shows its pane, such as
  `tmux work:0.1`, and jumping to it selects that pane.
- Jumping to a Ghostty tab now prefers the tab titled exactly with the
  session's name, so a session called "tests" no longer misses its tab
  because another is titled "Fix tests".
- A node session running Codex with a Claude Code folder somewhere in its
  command line is no longer listed as Claude Code: the script being run
  now decides. On Windows, node and script paths with spaces (such as
  `C:\Program Files\nodejs\node.exe`) are read correctly.
- A Claude Code status file with one field of an unexpected type no
  longer loses the whole session's name and status; only that field is
  ignored. Status files named like `0042.json` or `+42.json` are ignored,
  in `flockbar doctor` too.
- One setting of the wrong type in the menu bar / tray app's settings file
  (say, after editing it by hand) no longer resets all the others, a file
  saved by Windows Notepad (with a byte order mark) is read instead of
  quietly ignored, and the file is flushed to disk before it replaces the
  old one.
- The table lines up when names or folders contain Chinese, Japanese or
  Korean text or emoji, which take two columns in a terminal.
- The menu bar / tray app now always rebuilds its menu when the list of
  sessions or projects changes shape. A folder name containing `,`, `|`,
  `#` or `>` could make it keep the old menu and put text on the wrong
  lines.
- On macOS, the heat reading is left out (and `flockbar doctor` says it
  couldn't be read) when `pmset` fails or prints something unexpected,
  instead of showing "Thermal normal".
- A nonsense GPU reading from `ioreg` showed as "GPU inf%"; GPU use and
  battery level are now capped at 100%, so a battery that reports more
  than 100% (on Linux) shows as 100%.
- LM Studio set to require an API token now shows as "models unknown
  (needs an API token)" instead of "server off".
- On Windows, an Ollama server installed under a folder with a space in
  its name (such as a user folder) is now recognised.
- `flockbar doctor` no longer says jumping is "not supported" for a tmux
  session on an X11 desktop without wmctrl; it does select the pane.
- Release numbering copes with short versions such as `0.2` and test
  versions such as `1.0.0-rc.1` in `Cargo.toml`.
- The menu bar / tray app no longer closes its open menu when a "couldn't
  jump" note expires, and its "Open at login" check, Linux notifications
  and Windows notifications can no longer hang: each has a time limit.
- `flockbar --help` (and each command's help) is up to date: it explains
  the `waiting` status, what the footer and `--by-project` headings count,
  `--folder`, that `--interval` is at least half a second, what `focus`
  does with tmux and helper agents, that `today` only reads the tray app's
  timeline, and what `uninstall` removes.
- `flockbar today` lines up its columns when a session or project name has
  Chinese, Japanese or Korean characters or emoji, and shortens long names
  with "…".
- The `--by-project` headings count sessions waiting for you ("1 waiting"),
  like the footer.
- The Today timeline no longer hides a session whose first state of the day
  was `waiting` (the app was opened, or midnight passed, while it sat at a
  prompt): its waiting time counts, that prompt counts as a turn, and any
  session that was busy or waited is shown.
- A timeline file edited by hand with absurd times can no longer overflow
  the day's totals; they stop at their largest value instead.
- A `flockbar:` link with zeros before the session number (`0042`) is
  now refused rather than read as session 42.
- A Docker container listed with an unusual id (one with a comma, a
  space or a control character in it, or starting with "-") is now
  skipped, so it can no longer show up with a broken name.
- A worktree's `.git` file whose path contains a stray carriage return or
  other control character is now ignored, so the project folder name can
  no longer pick up hidden characters.

### Security

- Local model servers are only asked which models they have loaded if
  the server's own process is the one listening on the port. Another
  program holding the port is shown as "models unknown (port held by
  another program)" instead of being believed.
- Other programs Flockbar uses (such as `tmux`) are now only ever run from
  the known system and Homebrew folders. Before, one that wasn't found
  there was looked up on PATH, where a look-alike could stand in for it.
  On Windows, "Open at login" only ever runs `reg.exe` from the Windows
  folder, and shows as unavailable if it can't be found.
- tmux session names are checked before they're passed to tmux when
  jumping.
- On macOS, other processes' environment variables arrive in the same
  buffer as their command lines; Flockbar reads only the command line and
  wipes the buffer after use.

## [0.1.1] - 2026-12-31

### Added

- Install with Homebrew: `brew trust --cask dcodeaus/tap/flockbar` once,
  then `brew install --cask dcodeaus/tap/flockbar`. `brew upgrade` keeps
  the app and the `flockbar` command current.
- Every download carries a signed build record (provenance). Check one with
  `gh attestation verify <file> --repo DCodeAus/flockbar`.

### Changed

- Releases now go out once a week (Mondays at 9am Queensland time, with
  retries at 1pm and 5pm) when something has changed, instead of after
  every merge. A skipped week says why on the run's summary page.
- The Homebrew cask uses Homebrew's current `depends_on` style.
- CI and releases build on GitHub's `macos-15` machines, which are free far
  more often than the newest image.

## [0.1.0] - 2026-12-30

The first public version.

### Added

- `flockbar` command-line tool: lists every AI coding agent session on the
  computer (Claude Code, Codex CLI, Gemini CLI, Copilot CLI, Cursor Agent,
  opencode, Aider, Mistral Vibe, Qwen Code, Amp and Crush), whichever
  terminal or app it's in, with its status (busy or idle, for Claude Code),
  CPU, memory, uptime, folder and name.
- Helper agents (a tool started by another session, such as `claude -p`
  run from a Claude Code session's shell) are listed under the session
  that started them.
- A summary line with the machine's CPU, GPU, memory, battery and thermal
  state.
- `--watch` for a live view, `--by-project` to group sessions by git
  repository, `--agent` to show one tool, and `--json` for scripts.
- `flockbar focus <pid>` to jump to a session's window and tab.
- Local model servers (LM Studio, Ollama, llama.cpp) and the models they
  have loaded, asked over 127.0.0.1 only.
- Agents running inside Docker containers, while Docker is running.
- `flockbar doctor`: a health report for bug reports, with `--redact` to
  hide session names and folders.
- macOS menu bar app: a busy count with CPU and GPU next to the icon, a menu
  of sessions grouped by project, a Details submenu, click to jump, "Open at
  login", and a notification when an agent is waiting for you.
- Windows and Linux tray apps with the same menu and notifications.
- One-line installers for macOS, Linux and Windows (`install.sh`,
  `install.ps1`), a universal .dmg for the Mac, and `flockbar uninstall` to
  remove it all again.

[Unreleased]: https://github.com/DCodeAus/flockbar/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/DCodeAus/flockbar/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/DCodeAus/flockbar/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/DCodeAus/flockbar/releases/tag/v0.1.0
