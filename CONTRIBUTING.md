# Contributing to Flockbar

Thanks for helping out. Flockbar lists every AI coding agent session running
on your computer (Claude Code, Codex, Gemini and others), whatever terminal or
app it's in. It comes as a command-line tool (`flockbar`) and as a macOS menu
bar / Windows and Linux tray app (`flockbar-menu`), both written in Rust.

New to the code? Start with **[How it works](docs/HOW-IT-WORKS.md)**. It walks
through every step in plain English, and its
**[Map of the code](docs/HOW-IT-WORKS.md#map-of-the-code)** says what each
file does. You don't need to know much Rust to fix a bug or improve the docs:
every file starts with a plain-English header, and the comments explain why
the code does what it does.

The big choices (why Rust, why Flockbar never reads conversations, why it
only talks to this computer) are written up as
**[decision records](docs/decisions/README.md)**. Read those before
proposing a change that goes against one, and add a new record when you make
a choice like that yourself.

For engineers: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

Working with an AI coding agent? It will read [AGENTS.md](AGENTS.md); keep
it in step with this file.

How fast it is, what the cost depends on and how to measure it
(`cargo bench`) are in **[Performance](docs/PERFORMANCE.md)**.

## Setting up

1. **Install Rust.** The easiest way on any system is [rustup.rs](https://rustup.rs).
   On a Mac, `brew install rust` also works; on Windows,
   `winget install Rustlang.Rustup`. Flockbar needs Rust 1.95 or newer
   (`rustc --version` tells you what you have).
2. **Get the code:**

   ```sh
   git clone https://github.com/DCodeAus/flockbar
   cd flockbar
   ```

3. **Build and run the command-line tool:**

   ```sh
   cargo build              # compile it (the result is target/debug/flockbar)
   cargo run                # build and show the list once
   cargo run -- --watch     # live view; Ctrl+C to quit
   cargo run -- --json      # anything after `--` goes to flockbar itself
   ```

4. **Build and run the menu bar app (macOS).** You also need Xcode Command Line
   Tools (`xcode-select --install`).

   ```sh
   sh scripts/build-macos-app.sh   # makes dist/Flockbar.app and a .dmg
   open dist/Flockbar.app          # start it
   ```

   Quit any installed copy of Flockbar first: only one copy runs at a time.

5. **Build the tray app (Windows):**

   ```powershell
   cargo build --features menubar --bin flockbar-menu
   .\target\debug\flockbar-menu.exe
   ```

6. **Build the tray app (Linux).** It needs the GTK 3 and AppIndicator
   development files. On Debian or Ubuntu:

   ```sh
   sudo apt install libgtk-3-dev libayatana-appindicator3-dev libxdo-dev
   cargo build --features menubar --bin flockbar-menu
   ./target/debug/flockbar-menu &
   ```

   (Fedora: `sudo dnf install gtk3-devel libayatana-appindicator-gtk3-devel`.)
   You need a desktop that shows tray icons; on GNOME that means the
   AppIndicator extension. Running it needs `libayatana-appindicator3-1`
   (or the older `libappindicator3-1`), which it loads at start-up.

   The menu bar / tray app is only built with `--features menubar`, so the
   command-line tool never needs the GUI libraries.

## Checks to run before a pull request

These are the same checks CI runs (see
[.github/workflows/ci.yml](.github/workflows/ci.yml)) on Linux, macOS and
Windows. Running them first saves a round trip.

```sh
cargo fmt --check                                              # formatting (run `cargo fmt` to fix)
cargo clippy --locked --all-targets -- -D warnings             # lint the command-line tool
cargo clippy --locked --all-targets --features menubar -- -D warnings   # lint the menu bar / tray app (Linux needs the packages in step 6)
cargo test --locked                                            # unit, property and integration tests
cargo test --locked --features menubar                         # plus the menu bar / tray app's own tests
cargo build --locked --release
sh scripts/smoke-test.sh target/release/flockbar               # end-to-end test, macOS / Linux (needs a C compiler, `cc`)
sh scripts/check-docs.sh                                       # the docs' links, file paths and flockbar options still match the code
```

On a Mac (or anywhere with Docker), `sh scripts/linux-test-in-docker.sh`
runs the formatting, lint, test, build and smoke-test checks above, plus
ShellCheck, in a Linux container, so you can check the Linux code without
a Linux machine. `--clean` removes what it made.

On Windows the smoke test is the PowerShell twin:

```powershell
pwsh -File scripts/smoke-test.ps1 target\release\flockbar.exe
```

If you changed a script or a workflow, CI also runs these. They're optional
locally (each needs a tool installed), but CI will fail if they complain:

- **ShellCheck** for shell scripts: `shellcheck install.sh scripts/*.sh`
- **PSScriptAnalyzer** for PowerShell scripts (in PowerShell, after
  `Install-Module PSScriptAnalyzer -Scope CurrentUser`):
  `Invoke-ScriptAnalyzer -Path install.ps1 -ExcludeRule PSAvoidUsingWriteHost`
  (and the same for `scripts/smoke-test.ps1`)
- **cargo-deny** for libraries with known vulnerabilities, licences
  that aren't on the allow list, or a source other than crates.io (the
  rules, and why each exception exists, are in `deny.toml`):
  `cargo install --locked cargo-deny`, then `cargo deny check`. Run it
  if you add or update a library.
- **actionlint** for the workflow files in `.github/workflows/`: `actionlint`
  (CI runs it in Docker)
- **The release version rules**, if you changed `scripts/next-version.sh`:
  `sh scripts/test-next-version.sh`

CI's last job, **CI passed**, always runs. It fails if any other job
failed or was cancelled, and passes if they all passed or were skipped.
It's the one check branch protection requires before a pull request can
merge, so the list of jobs can change without touching the branch rules.
(If you add a job to `ci.yml`, add it to the `needs` list of `ci-ok` too.)

To keep runs short, CI on a pull request:

- skips the build and tests if the pull request only changes
  documentation (Markdown files, `docs/`, `site/`, the `LICENSE-*`
  files, or the issue and pull request templates). The first job, `changes`, compares the
  pull request with its base to decide; **CI passed** still reports a
  result, so a documentation-only pull request isn't left waiting. The
  docs check (`sh scripts/check-docs.sh`) has a job of its own that always
  runs, so it checks documentation-only pull requests too;
- cancels its older run when you push again to the same pull request;
- skips the release-only builds (the universal macOS `.dmg`, the Intel Mac,
  ARM Windows and static Linux builds). Those run on every push to `main`
  instead, before the release workflow uses them, so a problem there shows
  up on `main` rather than in your pull request. If you change
  `scripts/build-macos-app.sh` or the release targets, run
  `sh scripts/build-macos-app.sh --universal` locally on a Mac first.

## House rules

Flockbar is meant to be easy to read and safe to trust. Please keep it that way.

**Comments in plain English.**

- Every file opens with a short header saying what it does and why.
- Functions get a doc comment (`///`) that explains *why*, not just what.
  Someone new to Rust should be able to follow along.
- Scripts get a header with these sections, like the existing ones in
  `scripts/` and `install.sh`: **WHAT IT DOES**, **WHAT YOU NEED FIRST**,
  **HOW TO RUN IT**, **WHAT IT ASKS**, **WHAT IT PRODUCES**, **WHAT NEXT**.
- Use Australian spelling (colour, licence, organise).

**Twins change together.** `install.sh` / `install.ps1` and
`scripts/smoke-test.sh` / `scripts/smoke-test.ps1` do the same job on
different systems. If you change one, change the other the same way, with
the same comments.

**Privacy and safety.** These are promises made in [SECURITY.md](SECURITY.md):

- Never read Claude Code's `.key` files, conversation history or any
  credentials. Only the `.json` status files in `~/.claude/sessions`.
- Run other programs only through `procs::system_tool` / `procs::run` in
  [src/procs.rs](src/procs.rs). These find system tools by full path and pass
  arguments as a list, with no shell, so nothing in a session name or folder
  can turn into a command.
- When a value goes to PowerShell or AppleScript, pass it as a separate
  argument or an environment variable. Never paste it into the script text.
- The only network traffic allowed is to `127.0.0.1` (this computer), with a
  timeout, and only to servers that are already running, after checking
  that the server's own process is the one listening on the port (see
  `Ports::check` in [src/models.rs](src/models.rs)). Nothing leaves the
  computer.
- Flockbar only reads. It must never start, stop or type into a session.
- Nothing secret goes in the debug log ([src/debug.rs](src/debug.rs)): when
  you add a `debug::log!` line, write what happened and why (a tool, a file
  name, an error), never a token, an environment variable, conversation
  content, a session name or another program's command line.
- `unsafe` is denied for the whole package (`[lints.rust]` in
  `Cargo.toml`, plus `#![deny(unsafe_code)]` in `src/lib.rs` and
  `src/bin/menu/main.rs`). Code that truly needs it (a system call with no
  safe wrapper) opts in, on the smallest item it can, with `#[allow(unsafe_code)]` and a one-line
  comment saying why, and each block gets a `// SAFETY:` comment.

**Keep the docs true.** If you change what Flockbar does, update
[README.md](README.md), [docs/HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md) and, if it
touches what Flockbar reads, runs or changes, [SECURITY.md](SECURITY.md).
`sh scripts/check-docs.sh` catches links, file paths and `flockbar` options
that no longer exist. It asks the built `flockbar` which options exist, so
build first: an old `target/release/flockbar` reports today's options as
missing. Refer to code by file and function name, not line
number: line numbers drift with every change.

**Add tests.** New parsing or logic gets unit tests next to the code (look
for `#[cfg(test)] mod tests` at the bottom of each file). Tests must not need
real external tools or real sessions: give them sample text or fake
processes (`procs::fake`) instead, the way the existing tests do. A new
parser of anything that comes from outside (a command's output, a file, a
server's reply) also gets a property test in that file's `mod props`. See
[Tests](#tests) below.

## Tests

There are six layers. `cargo test` runs the first three, on every system.

| Layer | Where | What it checks | Run it |
|-------|-------|----------------|--------|
| **Unit** | `mod tests` at the bottom of each file in `src/` | One function at a time, with hand-picked examples: a real `ps` line, a real `docker top` table, a real server reply | `cargo test --lib --bins tests::` |
| **Property** | `mod props` at the bottom of each file in `src/` | Rules that must hold for *any* input. The [proptest](https://docs.rs/proptest) library makes up hundreds of inputs per test (random text, and random but well-formed command output) and checks, for example, that odd output never crashes flockbar and that what's written comes back the same when read. If one fails, it shrinks the input to the smallest one that still fails and prints it | `cargo test --lib props::` |
| **Integration** | `tests/` | The real `flockbar` program, end to end. Each test starts harmless stand-in programs named like AI tools (`claude`, `codex`, ...), points flockbar at a throwaway Claude config folder with fake status files, and checks the table, `--json`, `--agent`, `--folder`, `--by-project`, `focus`, `today`, `uninstall`, colour and local model servers. Helpers are in `tests/common/mod.rs` | `cargo test --test cli` (also `--test json_contract`, `--test models`) |
| **Smoke** | `scripts/smoke-test.sh` / `.ps1` | A quick end-to-end check of a release build, the way CI does it | `sh scripts/smoke-test.sh target/release/flockbar` |
| **Fuzz** | `fuzz/`, with the checks in `src/fuzzing.rs` | The same "never crash" rules for every parser of outside text, searched far longer: cargo-fuzz generates millions of inputs, guided by which code each one reaches. Runs weekly in CI ([fuzz.yml](.github/workflows/fuzz.yml)); `cargo test` runs the same checks on random input | see [Fuzz testing](#fuzz-testing) |
| **Coverage** | CI's `coverage` job | Which lines the tests run, as a table per file. For information; it never fails the build | see below |

A few things worth knowing:

- **Your real sessions are safe.** The integration tests set
  `CLAUDE_CONFIG_DIR` to a throwaway folder, so `~/.claude` is never read,
  and every stand-in and temporary folder is cleaned up when a test ends,
  even if it fails. They look for their own stand-ins by process id, so
  they pass with real Claude sessions open (even when run from inside one).
- **Stand-ins are a three-line C program that waits**, compiled with `cc`
  (on a Mac, from Xcode Command Line Tools). Without `cc`, macOS skips
  those tests (they print "skipping" and pass) and Linux uses a renamed
  copy of `sleep` instead. Windows always uses a copy of its own `ping`.
  `sleep` and `ping` can't accept a `--port` option, so with them the
  llama.cpp end-to-end test is skipped; `tests/models.rs` covers that
  part on every system.
- **`tests/json_contract.rs` pins the fields of `--json`.** People build
  scripts on that output, so if you rename, remove or add a field, that
  test fails until you update its list. Prefer adding a field to renaming
  one, and mention the change in the pull request.
- **A property test failure** prints the smallest failing input, and
  proptest saves it under `proptest-regressions/` so it's tried first next
  time. Fix the bug, then add that input as an ordinary unit test.

**Coverage locally** (optional). Install the tool once, then run it:

```sh
rustup component add llvm-tools-preview         # with rustup
cargo install --locked cargo-llvm-cov
cargo llvm-cov --summary-only                    # runs every test, prints the table
cargo llvm-cov --open                            # the same as a web page, line by line
```

With Homebrew's Rust (no rustup), `brew install llvm` and point the tool at
it first: `export LLVM_COV=$(brew --prefix llvm)/bin/llvm-cov
LLVM_PROFDATA=$(brew --prefix llvm)/bin/llvm-profdata`. Its version needs to
match `rustc -vV`'s LLVM version.

### Fuzz testing

Optional locally; CI runs every target for a minute each week (the two
`mac_` ones on a macOS runner, the rest on Linux). It needs
nightly Rust through rustup (Homebrew's Rust can't do it) and runs on macOS
and Linux:

```sh
rustup toolchain install nightly --profile minimal
cargo install --locked cargo-fuzz
cargo +nightly fuzz list                            # the targets
cargo +nightly fuzz run ps_output                   # runs until stopped (Ctrl-C) or a crash
cargo +nightly fuzz run ps_output -- -max_total_time=60   # one minute, as CI does
```

The targets, one per kind of outside input:

| Target | What it feeds |
|---|---|
| `status_file` | Claude Code's status files (`~/.claude/sessions/<pid>.json`) |
| `model_replies` | local model servers' replies, and a server's `--port` |
| `docker_output` | `docker ps`, `docker top` and `docker inspect` output |
| `ps_output` | `ps` output and its elapsed-time format |
| `text_sanitiser` | `safe_text`, the cleaner for anything shown |
| `git_file` | a worktree's `.git` file |
| `system_tools` | `ioreg` and `pmset` output (macOS) |
| `mac_records`, `mac_procargs` | the process list and command lines macOS hands over (built only on macOS: elsewhere they check nothing, so CI runs them in a separate macOS job) |
| `linux_proc` | Linux's `/proc/<pid>/stat` (and the terminal number in it), `uptime` and `cmdline` |
| `timeline_file` | a day's timeline file, including lines cut short and kinds of event from a newer version |
| `session_link` | `flockbar:session/<pid>` links and the registry's link command (Windows) |

The menu app's settings file isn't fuzzed: its parser is in the app
(`src/bin/menu/settings.rs`), which the fuzz project can't reach.

Each target is a one-line file in `fuzz/fuzz_targets/` that calls a check
in [src/fuzzing.rs](src/fuzzing.rs); the checks run the parsers and assert
rules that must always hold (no crash, no control characters left by
`safe_text`, percentages from 0 to 100, and so on). The property tests at
the bottom of that file run the same checks in `cargo test`, so a new
parser of outside text gets a check there and, if it's a new kind of
input, a new target. `fuzz/` is its own Cargo project, kept out of the
main build; `cargo check --manifest-path fuzz/Cargo.toml` type-checks it on
stable Rust.

Each target starts from the `seed-*` files in `fuzz/corpus/<target>/`
(small real examples) and adds the new inputs it finds there; those extra
files are ignored by git. A crash is saved under `fuzz/artifacts/<target>/`
(in CI, as the run's "fuzz-artifacts" download). To reproduce and fix one:

```sh
cargo +nightly fuzz run ps_output fuzz/artifacts/ps_output/crash-<hash>
```

then fix the bug and add that input as an ordinary unit test.

## Adding support for another AI tool

The list of tools lives in the `AGENTS` table at the top of
[src/agents.rs](src/agents.rs). Each entry says how to spot that tool in the
process list:

- **`programs`**: the name of its own native program, e.g. `codex`. Matched
  exactly.
- **`packages`**: text that appears in the command line when it runs from an
  npm or other package, e.g. `@openai/codex`. This is the safest match.
- **`scripts`**: the script name when node, bun or python runs it, e.g.
  `gemini` for `node /usr/local/bin/gemini`.

Take the names from the tool's published package (for npm tools,
`npm view <package> bin`). Avoid names that are common words or another
popular program (`amp`, `goose`): match those by package path only, so
unrelated programs never show up. Then add cases to the tests at the bottom
of `agents.rs`: one showing the tool is found, and one showing a look-alike
isn't. Add the tool to the list in the README too.

## How changes become releases

You don't need to do anything to release. Every Monday at 9am Queensland
time (with retries at 1pm and 5pm) the release workflow
([.github/workflows/release.yml](.github/workflows/release.yml)) looks at
`main`: if something people download has changed since the last release and
CI passed on the newest commit, it builds every download and publishes a new
release. Changes merged during the week go out together.

The version number comes from
[scripts/next-version.sh](scripts/next-version.sh):

- normally the newest release plus one in the last number (v0.1.6 → v0.1.7);
- if `version` in `Cargo.toml` has been raised above the newest release (say
  to `0.2.0`), that version is used, starting a new series. Leave this to the
  maintainer unless asked.
- a test version such as `1.0.0-rc.1` in `Cargo.toml` works the same way;
  later releases count up its last number (`1.0.0-rc.2`) until `Cargo.toml`
  says `1.0.0`. `sh scripts/test-next-version.sh` checks these rules.

If only documentation changed since the last release (`.md` files, `docs/`,
the website in `site/`, the `LICENSE-*` files, the issue templates,
`dependabot.yml` or the Pages workflow), the weekly run makes no release.

If your change is one users will notice (a new feature, a fix, something
that looks or behaves differently), add a line for it under **Unreleased**
in [CHANGELOG.md](CHANGELOG.md), in plain English.

## Maintainer notes

### Releases

Releases go out automatically every Monday at 9am Queensland time when main has changed and
its checks passed (v0.1.0, v0.1.1, …). Documentation-only changes are
skipped. For an urgent fix, release straight away by hand: Actions › release
› Run workflow. To start a new series, raise `version` in `Cargo.toml`.

Every download carries a signed build record (provenance). To check one:
`gh attestation verify <file> --repo DCodeAus/flockbar`.

Each release also attaches `flockbar-<version>.cdx.json`, a software bill
of materials (SBOM): every library in the downloads, with its version and
licence, in CycloneDX JSON. It has a build record too. If it can't be made,
the release fails rather than going out without one. To make one locally:
`cargo install --locked cargo-cyclonedx`, then
`cargo cyclonedx --format json --all-features --target all`.

### Reproducible builds

Releases aren't promised to be bit-for-bit reproducible, but most of what
goes into them is fixed:

- **Pinned:** every library's exact version (`Cargo.lock`, and every build
  uses `--locked`, so a build fails rather than picking a newer one); every
  GitHub Action, by full commit hash; and the build tools CI installs
  (cargo-deny, cargo-cyclonedx, cargo-llvm-cov) by version.
- **Not pinned:** the Rust compiler (CI and releases use the latest stable
  release on the day, so two builds weeks apart can differ); the build
  machines' images; and timestamps, such as the file dates inside the
  `.dmg`, `.tar.gz` and `.zip` files, so their checksums change from one
  build to the next even from the same commit.

So rebuilding a release's commit gives a program that behaves the same,
from the same library versions, but not necessarily identical files.

Each release's notes on GitHub list its merged pull requests automatically.
[CHANGELOG.md](CHANGELOG.md) is the human-written summary: from time to time,
and always when starting a new series, move the lines under **Unreleased**
into a new heading with the latest release's version and date (for example
`## [0.3.0] - 2027-03-01`), and update the comparison links at the bottom.

### Homebrew

Each release writes the cask recipe (`scripts/make-cask.sh`), attaches
`flockbar.rb`, and publishes the recipe to the public tap repo
`DCodeAus/homebrew-tap` as `Casks/flockbar.rb`, so
`brew install --cask dcodeaus/tap/flockbar` (after a one-time
`brew trust --cask dcodeaus/tap/flockbar`) and `brew upgrade` pick it up.

The release workflow writes to the tap with the Actions secret
`HOMEBREW_TAP_TOKEN`: a fine-grained token with access to only that repo
(Contents: Read and write) and an expiry date. When it expires, make a new
one the same way and save it under the same name. Without the secret the
tap step is skipped and the release still goes out.

### Build notes

- `install.sh`/`install.ps1` and `scripts/smoke-test.sh`/`.ps1` are twins.
  Change one, change the other.
- `sh scripts/build-macos-app.sh` builds the menu bar app and .dmg (it needs
  `--features menubar`, which the script adds).
- To check Windows code from a Mac or Linux machine (CI does the real
  Windows build), run clippy for the GNU Windows target in Docker. It needs
  the MinGW C compiler for one dependency's build script:
  `docker run --rm -v "$(pwd):/src:ro" -e CARGO_TARGET_DIR=/tmp/t -w /src rust:1.95 sh -c 'apt-get update -qq && apt-get install -y -qq gcc-mingw-w64-x86-64 && rustup target add x86_64-pc-windows-gnu && rustup component add clippy && cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets --features menubar -- -D warnings'`
- The Linux command-line builds are static (musl) and run on any distro.
  The Linux tray app can't be: it links to the desktop's GTK 3, so releases
  build it on Ubuntu 22.04 (older glibc, so it also runs on newer systems).
- After editing `scripts/make-icon.py`, run `sh scripts/make-icon.sh` (it
  needs uv) and look at the small sizes before committing.
- The one-page website lives in `site/`. `.github/workflows/pages.yml`
  publishes it to GitHub Pages (Settings › Pages › Source: GitHub Actions)
  when it changes on main.
- The repo's social preview (the picture shown when a link to it is shared
  on Slack, LinkedIn and so on) is uploaded by hand in Settings › General ›
  Social preview, using `docs/images/social-preview.png` (1280×640). If you
  change that image, upload it again there; the website uses its own copy,
  `site/social-preview.png`.
- `.github/workflows/scorecard.yml` runs the OpenSSF Scorecard weekly and on
  every push to main. Its findings appear under Security › Code scanning.

## Reporting a security problem

Please **don't** open a public issue. Follow [SECURITY.md](SECURITY.md) to
report it privately (**Security › Report a vulnerability** on GitHub).

## Licence of contributions

Flockbar is licensed under either of
[Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT),
at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in Flockbar by you, as defined in the Apache-2.0
licence, shall be dual licensed as above, without any additional terms or
conditions.

## Where to start

New to Rust or to this codebase? Read [Onboarding](docs/ONBOARDING.md) first.

Look for issues labelled
[**good first issue**](https://github.com/DCodeAus/flockbar/labels/good%20first%20issue).
If you'd like to work on one, say so in the issue so nobody doubles up. Bug
reports, testing on a system we haven't tried, and clearer docs are all
welcome too. With a bug report, please include the output of
`flockbar doctor --redact`: it shows what Flockbar can see on your computer,
without session names or folders. If that doesn't explain it, set
`FLOCKBAR_DEBUG=1`, run the command again and attach the output to the bug
report (or `FLOCKBAR_DEBUG=/path/to/file.log` to write it to a file, for the
menu bar / tray app). SECURITY.md lists what the debug log contains.
