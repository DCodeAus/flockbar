# Flockbar

Flockbar lists the AI coding agent sessions running on a computer: a Rust
command-line tool (`flockbar`) and a macOS menu bar / Windows and Linux tray
app (`flockbar-menu`) sharing one library. People trust it to watch their
agents, so privacy and safety come before features: it only reads, and
nothing leaves the computer. This file is for AI coding agents and the people
driving them; [CONTRIBUTING.md](CONTRIBUTING.md) is the full guide.

## Commands
Run from the repo root. These match what CI runs on Linux, macOS and Windows.

```sh
cargo build                                                     # CLI: target/debug/flockbar
cargo fmt --check                                               # `cargo fmt` fixes it
cargo clippy --locked --all-targets -- -D warnings              # lint the CLI
cargo clippy --locked --all-targets --features menubar -- -D warnings   # lint the tray app too
cargo test --locked                                             # unit, property, integration
cargo test --locked --features menubar                          # plus the tray app's tests
cargo build --locked --release
sh scripts/smoke-test.sh target/release/flockbar                # end to end (needs `cc`)
sh scripts/check-docs.sh                                        # docs' paths, links, options
cargo deny check                                                # after adding or updating a library
sh scripts/linux-test-in-docker.sh                              # Linux checks + ShellCheck, from a Mac
sh scripts/build-macos-app.sh                                   # dist/Flockbar.app and a .dmg
```

- Windows smoke test: `pwsh -File scripts/smoke-test.ps1 target\release\flockbar.exe`.
- Quick test subsets: `cargo test --lib props::` (property tests),
  `cargo test --test cli` (integration).
- Changed a script? `shellcheck install.sh scripts/*.sh`. Changed
  `scripts/next-version.sh`? `sh scripts/test-next-version.sh`.
- Fuzzing needs nightly Rust through rustup:
  `cargo +nightly fuzz run ps_output -- -max_total_time=60`. On stable,
  `cargo check --manifest-path fuzz/Cargo.toml` type-checks the targets.
- Windows code from a Mac or Linux machine (clippy for the GNU target, in Docker):

```sh
docker run --rm -v "$(pwd):/src:ro" -e CARGO_TARGET_DIR=/tmp/t -w /src rust:1.95 sh -c 'apt-get update -qq && apt-get install -y -qq gcc-mingw-w64-x86-64 && rustup target add x86_64-pc-windows-gnu && rustup component add clippy && cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets --features menubar -- -D warnings'
```

## Where things live
- `src/lib.rs`: `Session`, `Snapshot` and the detection pipeline both programs share.
- `src/procs.rs`, `src/procs/`: process table per OS, and the only way to run other programs.
- `src/agents.rs`: the table of AI tools and how to spot each one.
- `src/sessions.rs`: reads the agents' small status files. `src/models.rs`: local model servers.
- `src/text.rs`: `safe_text`, the cleaner for anything from outside before it's shown.
- `src/main.rs`: the CLI. `src/bin/menu/`: the menu bar / tray app.
- `src/fuzzing.rs` and `fuzz/`: fuzz checks. `tests/`: integration tests. `tests/json_contract.rs` pins `--json`.
- Depth: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (module map, "How to..." recipes),
  [docs/HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md), [docs/decisions/](docs/decisions/README.md).

## Conventions: privacy and safety
These are promises made in [SECURITY.md](SECURITY.md) and the decision records.
A change that breaks one is a security bug, however useful it looks.
- Read only the process list and the `.json` status files `src/sessions.rs`
  reads. Never open conversation transcripts, `.key` files or credentials
  (decision 0002): what people type to an agent is theirs.
- Network traffic goes only to `127.0.0.1`, to servers already running, with
  time limits and a size cap, after `Ports::check` in `src/models.rs` confirms
  the listener (decision 0003). No telemetry, crash reports or update checks.
- Run other programs only through `procs::system_tool`, `procs::run` or
  `procs::run_for`: full path, arguments as a list, no shell, a time limit.
  That way a session name or folder can never become a command.
- Values passed to PowerShell or AppleScript go in a separate argument or an
  environment variable, never pasted into the script text.
- Pass any text from outside (status files, command output, server replies)
  through `text::safe_text` before it's printed or shown, so escape codes
  can't reach the terminal or menu.
- Flockbar never starts, stops or types into a session.
- `--json` output only ever gains fields. Scripts depend on it, and
  `tests/json_contract.rs` fails on any change until its list is updated.
- `unsafe` is denied crate-wide. The allowed places are listed in
  docs/ARCHITECTURE.md ("Every `unsafe` in the codebase"); anything new
  needs `#[allow(unsafe_code)]` on the smallest item, a reason and a
  `// SAFETY:` comment.
- Parsing of status files and the menu app's settings stays lenient: a
  missing or odd field gets its default and the rest are kept, because other
  programs write these files and a newer version may add keys.
- `debug::log!` lines say what happened (a tool, a file name, an error),
  never a token, environment variable, session name or command line.

## Conventions: code and docs
- Every file opens with a plain-English header; functions get a `///` comment
  saying why. Scripts use the WHAT IT DOES / WHAT YOU NEED FIRST / HOW TO RUN
  IT / WHAT IT ASKS / WHAT IT PRODUCES / WHAT NEXT header. Australian spelling.
- Twins change together, with the same comments: `install.sh` / `install.ps1`
  and `scripts/smoke-test.sh` / `scripts/smoke-test.ps1`.
- If behaviour changes, update README.md, docs/HOW-IT-WORKS.md and (if it
  changes what Flockbar reads, runs or writes) SECURITY.md in the same PR.
- Refer to code by file and function name, never line number. Backticked
  paths and `flockbar` options in the docs (this file included) are checked
  by `sh scripts/check-docs.sh`.
- Tests sit next to the code (`mod tests`, `mod props`). They use sample text
  or `procs::fake`, never real tools or sessions. A new parser of outside text
  also gets a property test and a check in `src/fuzzing.rs`.

## Done means
- Work is on a branch with a pull request; nothing is pushed to `main` directly.
- The **CI passed** check is green. It's the one check branch protection
  requires; a new CI job goes in the `needs` list of `ci-ok` in
  `.github/workflows/ci.yml`.
- Every bug fix has a test that failed before the fix.
- User-visible changes have a plain-English line under `## [Unreleased]` in
  CHANGELOG.md.
- Docs, twins and decision records are in step with the code.
- The PR says what changed, why, and how it was checked.

## Check with the maintainer before
- Raising `version` in Cargo.toml (it starts a new release series).
- Going against an accepted decision record. Propose a new record instead.
- Renaming or removing a `--json` field, or a CLI option people may script.
- Adding `unsafe`, a network connection, an external program, or a file
  Flockbar writes.
- Changing the release workflow or what branch protection requires.

## Gotchas
- Code under `cfg(windows)` or `cfg(target_os = "linux")` doesn't compile on
  a Mac. Use the Docker commands above, or expect CI to be the first to see it.
- Tests that build Unix paths (`/tmp/...`) need `#[cfg(unix)]`, or they fail
  on Windows. See the tests in `src/paths.rs`.
- After a merge or rebase, check for leftover conflict markers:
  `git grep -nE '^(<<<<<<<|>>>>>>>)( |$)'` should print nothing.
- Leave the menu bar `>_` glyph in `src/bin/menu/icon.rs` alone. It's a
  one-colour template icon macOS tints for light and dark mode, and it's
  deliberately not the app icon.
- The macOS process reader reuses one buffer that also holds each process's
  environment; `wipe` in `src/procs/macos.rs` clears it after every process.
  Keep that call on every path.
- `scripts/check-docs.sh` reads the options from `target/release/flockbar`
  (or `FLOCKBAR`). Build first, or an old binary reports new options as missing.
- Integration tests start stand-in processes named like real agents and use
  a throwaway config folder. They pass `--folder` with their temp folder so
  real sessions on the machine don't show up; do the same in new tests.
- Two fuzz targets (`mac_records`, `mac_procargs`) only do anything on macOS.
- A CI run on a docs-only PR skips build and tests; the docs check still runs.

## Questions and security reports
- Questions and bugs: GitHub issues. Include `flockbar doctor --redact` output.
- Security problems: never in a public issue. Follow [SECURITY.md](SECURITY.md)
  (Security > Report a vulnerability).
