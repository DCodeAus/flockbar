# Changelog

Notable changes to Flockbar, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Releases go out
automatically once a week when something has changed (see
[CONTRIBUTING.md](CONTRIBUTING.md#how-changes-become-releases)), and each
release on GitHub also lists the pull requests it includes.

## [Unreleased]

### Changed

- Lighter on CPU. On macOS and Linux the process list is now read
  straight from the system instead of by running `ps` twice every
  refresh. That nearly halves the menu bar app's CPU use (from about 6% of
  one core to about 3.5%, counting the commands it runs) and takes about
  85 ms off a one-off `flockbar`. Grouping sessions by project
  and laying out the menu no longer slow down sharply with many sessions
  (the menu is about 7 times faster with 200).

- Releases now go out once a week (Mondays at 9am Queensland time, with
  retries that afternoon) when something has changed, instead of after
  every merge.

### Added

- `flockbar --folder <DIR>` (or `-f`) shows only the sessions working in
  that folder or a folder inside it, for example `flockbar --folder .` for
  the repository you're in. It works with `--json`, `--watch`,
  `--by-project` and `--agent`, and the footer counts only what's shown.
- Every download carries a signed build record. Check one with
  `gh attestation verify <file> --repo DCodeAus/flockbar`.

### Added

- Jumping to a session now works on Linux. On an X11 desktop it brings the
  terminal's window forward with `wmctrl` (or `xdotool`), and says to install
  wmctrl if neither is there. On Wayland, which doesn't let apps bring other
  windows forward, it explains that instead. `flockbar doctor` shows which
  kind of desktop you have and whether those tools are installed.
- Jumping to a session inside tmux, on any system and over SSH, now also
  switches a terminal showing tmux to that session if none was, and brings
  that terminal forward. tmux names are checked before they're passed on.
- The menu bar / tray app now says when jumping to a session didn't work,
  and why: as a notification if they're on, otherwise as a note at the top
  of the menu for a minute. `flockbar focus` counts selecting the tmux pane
  as success (exit code 0) and prints why the window didn't come forward
  as a note.
- An optional **Today timeline**, off unless you tick **Settings › Keep a
  timeline of agent activity** in the menu bar / tray app. A **Today**
  submenu then shows how long each session was busy today, how long it
  waited for you and how many turns it took, and `flockbar today` (or
  `flockbar today --json`) prints the same. Only names, project folder
  names and times are kept, on this computer only, for 14 days.
  **Clear timeline** deletes it, and `flockbar doctor` says whether it's on
  and how many days it holds.

### Fixed

- Linux: an AI tool that has exited but whose parent never collected it
  (a "zombie", which piles up inside containers with no init program) is
  no longer listed as a running session.
- A session started as a tmux pane's own program (`tmux new -s work
  claude`, with no shell in between) now shows its pane, such as
  `tmux work:0.1`, and jumping to it selects that pane.
- A node session running Codex with a Claude Code folder somewhere in its
  command line is no longer listed as Claude Code: the script being run
  now decides. On Windows, node and script paths with spaces (such as
  `C:\Program Files\nodejs\node.exe`) are read correctly.
- A Claude Code status file with one field of an unexpected type no
  longer loses the whole session's name and status; only that field is
  ignored. Status files named like `0042.json` or `+42.json` are ignored.
- The table lines up when names or folders contain Chinese, Japanese or
  Korean text or emoji, which take two columns in a terminal.
- A system tool that hangs (tmux, lsof, ps and others) can no longer
  freeze the refresh: each is stopped after a few seconds.
- On Windows, an Ollama server installed under a folder with a space in
  its name (such as a user folder) is now recognised.
- `flockbar uninstall` no longer deletes the command from inside
  `Flockbar.app` (the .dmg or Homebrew cask install), which broke the app.
  It now says to remove the whole app instead.
- Other programs Flockbar uses (such as `tmux`) are now only ever run from
  the known system and Homebrew folders. Before, one that wasn't found there
  was looked up on PATH, where a look-alike could stand in for it.
- **Refresh now** in the menu bar / tray app now looks again straight away,
  instead of waiting for the next regular update.
- `install.sh` can now update flockbar while it's running (for example in
  `--watch` mode): it swaps the new file into place instead of copying over
  the old one. On Windows, `install.ps1` says to close it first instead of
  stopping with Windows' own error.
- The command-line table's "busy" and "idle" counts (in the footer and the
  `--by-project` headings) now count only sessions you started, like the
  menu bar; helper agents are shown separately as "(N helpers)".
- The menu bar / tray app now reads a settings file saved by Windows
  Notepad (with a byte order mark), instead of quietly using the defaults.
- Release numbering copes with short versions such as `0.2` and test
  versions such as `1.0.0-rc.1` in `Cargo.toml`.
- On macOS, the heat reading is left out (and `flockbar doctor` says it
  couldn't be read) when `pmset` fails or prints something unexpected,
  instead of showing "Thermal normal".
- On Linux, a battery that reports more than 100% now shows as 100%.
- LM Studio set to require an API token now shows as "models unknown
  (needs an API token)" instead of "server off".
- The menu bar / tray app now always rebuilds its menu when the list of
  sessions or projects changes shape. A folder name containing `,`, `|`,
  `#` or `>` could make it keep the old menu and put text on the wrong
  lines.
- `flockbar doctor` now says how many lines of the optional timeline were
  skipped (from a newer version, or cut short by a crash), since their time
  isn't counted in the totals.
- Jumping to a Ghostty tab now prefers the tab titled exactly with the
  session's name, so a session called "tests" no longer misses its tab
  because another is titled "Fix tests".
- `flockbar focus` and jumping from the menu can no longer hang: every
  program they use (AppleScript, `open`, tmux, wmctrl, xdotool,
  PowerShell) is stopped after a few seconds and the jump says it timed out.
- `flockbar doctor` no longer says jumping is "not supported" for a tmux
  session on an X11 desktop without wmctrl; it does select the pane.
- One setting of the wrong type in the tray app's settings file (say, after
  editing it by hand) no longer resets all the others, and the file is
  flushed to disk before it replaces the old one.
- Unticking **Notify when an agent is waiting** now stops every
  notification, including "couldn't jump" ones, which show at the top of
  the menu instead.
- On Windows, "Open at login" only ever runs `reg.exe` from the Windows
  folder, and shows as unavailable if it can't be found.

### Security

- Local model servers are only asked which models they have loaded if
  the server's own process is the one listening on the port. Another
  program holding the port is shown as "models unknown (port held by
  another program)" instead of being believed.

### Added

- Fuzz testing for every parser of text that other programs control
  (Claude Code's status files, local model servers' replies, `ps` and
  `docker` output, `.git` files, macOS tools' output) and for the cleaner
  that makes such text safe to show. It runs weekly in CI, and `cargo test`
  runs the same checks on random input.

### Fixed

- A nonsense GPU reading from `ioreg` (a very long number) showed as
  "GPU inf%"; GPU use and battery level are now capped at 100%.

- Install with Homebrew: `brew install --cask dcodeaus/tap/flockbar`.
- Every download carries a signed build record. Check one with
  `gh attestation verify <file> --repo DCodeAus/flockbar`.

## [0.1.0] - 2026-12-30

The first public version.

### Added

- `flockbar` command-line tool: lists every AI coding agent session on the
  computer (Claude Code, Codex CLI, Gemini CLI, Copilot CLI, Cursor Agent,
  opencode, Aider, Mistral Vibe, Qwen Code, Amp and Crush), whichever
  terminal or app it's in, with its status (busy or idle, for Claude Code),
  CPU, memory, uptime, folder and name.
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

[Unreleased]: https://github.com/DCodeAus/flockbar/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/DCodeAus/flockbar/releases/tag/v0.1.0
