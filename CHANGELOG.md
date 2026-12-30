# Changelog

Notable changes to Flockbar, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Every merged
change is released automatically (see [CONTRIBUTING.md](CONTRIBUTING.md#how-changes-become-releases)),
and each release on GitHub also lists the pull requests it includes.

## [Unreleased]

### Added

- Fuzz testing for every parser of text that other programs control
  (Claude Code's status files, local model servers' replies, `ps` and
  `docker` output, `.git` files, macOS tools' output) and for the cleaner
  that makes such text safe to show. It runs weekly in CI, and `cargo test`
  runs the same checks on random input.

### Fixed

- A nonsense GPU reading from `ioreg` (a very long number) showed as
  "GPU inf%"; GPU use and battery level are now capped at 100%.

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
