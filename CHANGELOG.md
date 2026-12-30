# Changelog

Notable changes to Flockbar, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Releases go out
automatically once a week when something has changed (see
[CONTRIBUTING.md](CONTRIBUTING.md#how-changes-become-releases)), and each
release on GitHub also lists the pull requests it includes.

## [Unreleased]

### Changed

- Releases now go out once a week (Mondays at 9am Queensland time, with
  retries that afternoon) when something has changed, instead of after
  every merge.

### Added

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
