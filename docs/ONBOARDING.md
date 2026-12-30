# Onboarding: get productive on Flockbar fast

This guide is for developers who know another language (Python, JavaScript,
C#, Go...) but not much Rust. By the end you'll have Flockbar running, know
enough Rust to read every file, and have made your first change. If you want
to fork it and make it your own, the last part covers that too.

Other docs, for when you want more:

- [How it works](HOW-IT-WORKS.md): a plain-English tour, step by step.
- [Architecture](ARCHITECTURE.md): the deep dive.
- [CONTRIBUTING.md](../CONTRIBUTING.md): checks, house rules, releases.

Line numbers below (`src/agents.rs:123`) were right when this was written.
If one has drifted, search for the function name instead.

## 1. In 10 minutes

**Install Rust.** Use [rustup.rs](https://rustup.rs) on any system. On a Mac,
`brew install rust` also works; on Windows, `winget install Rustlang.Rustup`.
Flockbar needs Rust 1.95 or newer (`rust-version` in `Cargo.toml`);
check with `rustc --version`.

**Get the code and run it:**

```sh
git clone https://github.com/DCodeAus/flockbar
cd flockbar
cargo run                # build and print the table once
cargo run -- --watch     # live view; Ctrl+C to quit
cargo run -- --json      # the same data as JSON
cargo run -- doctor      # what Flockbar can see, and why
cargo test               # unit, property and integration tests
```

Anything after `--` goes to Flockbar rather than to cargo. The first build
downloads and compiles the libraries, so give it a minute; after that it's
quick. `cargo run` runs the command-line tool because `Cargo.toml` says
`default-run = "flockbar"`.

**The menu bar app (macOS).** You also need Xcode Command Line Tools
(`xcode-select --install`). Quit any installed copy of Flockbar first: only
one copy runs at a time.

```sh
sh scripts/build-macos-app.sh   # makes dist/Flockbar.app and a .dmg
open dist/Flockbar.app
```

**The tray app (Windows and Linux).** It's only built with the `menubar`
feature, so the command-line tool never needs GUI libraries:

```sh
cargo run --features menubar --bin flockbar-menu
```

On Linux, install the GTK 3 and AppIndicator development files first
(Debian or Ubuntu: `sudo apt install libgtk-3-dev
libayatana-appindicator3-dev libxdo-dev`; Fedora and GNOME notes in
[CONTRIBUTING.md › Setting up](../CONTRIBUTING.md#setting-up)).

## 2. Why Rust

The full reasoning is in [decision record 0001](decisions/0001-rust.md). In
short:

- **One small file per platform, nothing else to install.** No Python, Node
  or .NET runtime for users to set up.
- **Light enough to leave running all day.** A monitor shouldn't show up in
  the CPU figures it reports.
- **Memory safety for untrusted input.** Status files, `ps` output and
  server replies all come from outside; Rust rules out buffer overruns and
  use-after-free bugs when parsing them.
- **One codebase for both programs.** The CLI and the menu bar app share
  `src/lib.rs`, so they always agree on what they see.
- **Good cross-platform libraries:** `sysinfo`, `tray-icon` and `tao`,
  `serde`, `clap`.

The cost: slower builds and a steeper learning curve. The rest of this guide
is about flattening that curve.

## 3. Rust in one hour, using Flockbar's own code

Each idea below has a short explanation, a real snippet, and where to look
for more. Read them in order; they build on each other.

### Ownership and borrowing: `String` vs `&str`, `PathBuf` vs `&Path`

Every value in Rust has one owner. When the owner goes away, the value is
freed: no garbage collector, no manual `free`. To let a function *look at*
a value without taking it, you pass a **reference** (`&`), called
borrowing.

That's why there are two kinds of most things:

| Owned (you hold it, can change it) | Borrowed (a view of someone else's) |
|---|---|
| `String` | `&str` |
| `PathBuf` | `&Path` |
| `Vec<T>` | `&[T]` |

Functions usually *take* the borrowed kind, so callers can pass either.
`safe_text` takes a `&str` and only copies when it has to
(`src/text.rs:38`):

```rust
pub fn safe_text(s: &str) -> Cow<'_, str> {
    if !s.chars().any(is_unsafe) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(
        s.chars()
            .map(|c| if is_unsafe(c) { '?' } else { c })
            .collect(),
    )
}
```

`Cow` ("clone on write") is either a borrowed `&str` or an owned `String`.
Ordinary text comes back without any copying.

**A real bug this caused.** `shown` takes a `&Path` (`src/uninstall.rs:25`).
On Windows, `plain_path` returns an owned `PathBuf`, and the Windows
`remove` function rebinds `exe` to that `PathBuf`. The call was written
`shown(exe)`, which passes the `PathBuf` itself where a `&Path` was
expected. The compiler said "expected `&Path`, found `PathBuf`", and the fix
was one character, `shown(&exe)` (the "Removing ..." message in that
function). Because that code
is inside `#[cfg(windows)]`, it only failed on the Windows build. Lesson:
when you see "expected `&X`, found `Y`", try adding `&`; and run CI on every
platform.

More: `src/lib.rs:92` (`Option<&str>`), `src/table.rs:103` (`&str` in,
`String` out).

### `Option`, `Result` and `?`

Rust has no `null` and no exceptions. A value that might be missing is an
`Option<T>`: `Some(value)` or `None`. An operation that can fail returns a
`Result<T, E>`: `Ok(value)` or `Err(error)`. The compiler won't let you use
the value without handling the other case.

`?` means "if this is `None` / `Err`, return it from my function now;
otherwise unwrap it". It replaces most `if err != nil` checks
(`src/agents.rs:159`):

```rust
fn script_name(args: &str) -> Option<String> {
    let arg = args
        .split_whitespace()
        .skip(1)
        .find(|a| !a.starts_with('-'))?;
    let base = arg.rsplit(['/', '\\']).next()?;
```

For `Result`, `map_err` turns one error type into another before `?`
(`src/focus.rs:150`):

```rust
fn osascript(script: &str, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new(crate::procs::system_tool("osascript"))
        .arg("-e")
        .arg(script)
        .args(args)
        .output()
        .map_err(|e| format!("Couldn't run osascript: {e}"))?;
```

You'll also see `let ... else`, which handles the "missing" case up front
(`src/lib.rs:130`):

```rust
let Some(agent) = agents::identify(p) else {
    continue;
};
```

And `.unwrap_or_default()`, `.unwrap_or_else(...)`, `.ok()` (turn a
`Result` into an `Option`), `.as_deref()` (turn `Option<String>` into
`Option<&str>`, as at `src/main.rs:167`). `.unwrap()` and `.expect()` crash
on `None`/`Err`; Flockbar only uses them in tests and where failure is
impossible.

More: `src/sessions.rs:35` (`read_all`: every failure skips one file
instead of crashing), `src/main.rs:144` (`parse_agent` returns a
`Result` that clap shows as an error message).

### Structs and `impl`

A `struct` is a record of named fields, like a class without inheritance.
Methods go in a separate `impl` block. `pub` on a field makes it visible
outside the module. From `src/agents.rs:17`:

```rust
#[derive(Debug, PartialEq, Eq)]
pub struct Agent {
    /// Short id used in JSON and `--agent`, e.g. "claude".
    pub id: &'static str,
    /// Friendly name for the table and menu, e.g. "Claude Code".
    pub name: &'static str,
    /// Native program names (on Windows, without ".exe").
    programs: &'static [&'static str],
```

`&'static str` is a string that lives for the whole program (text written in
the source code). `'static` is a **lifetime**; you'll rarely need to write
others yourself.

For an `impl` with a constructor, see `Watcher::new` in
`src/waiting.rs:35`. `Self` means "this type".

More: the `Session` struct in `src/lib.rs:47`, the one row type everything
else works with.

### Enums and `match`

Rust enums are "one of these", and each variant can carry data (like a
tagged union). `match` must cover every variant, so adding a variant makes
the compiler point at every place you need to update. The table's columns
are an enum (`src/table.rs:29` and `:65`):

```rust
enum Col {
    Pid,
    Agent,
    App,
    // ...
}

    fn cell(self, s: &Session) -> String {
        match self {
            Col::Pid => s.pid.to_string(),
            Col::Agent => safe(&s.agent_name),
            Col::App => safe(&s.app),
            Col::Tty => s.tty.as_deref().map_or_else(|| "-".into(), safe),
```

More: `match` on a tuple with guards (`if ...`) in `src/focus.rs:119`;
`AppEvent` in `src/bin/menu/main.rs:93`, an enum whose variants carry data.

### Traits: `derive`, `Serialize`/`Deserialize`, `Default`

A trait is an interface. `#[derive(...)]` asks the compiler to write the
implementation for you. Flockbar leans on **serde** for JSON: deriving
`Deserialize` turns Claude Code's status file into a struct
(`src/sessions.rs:12`):

```rust
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionFile {
    pub session_id: Option<String>,
    pub cwd: Option<String>,
```

Every field is an `Option`, so a missing field becomes `None` instead of an
error. Going the other way, `Session` derives `Serialize`, which is all
`--json` needs (`src/main.rs:170`). Field attributes shape the output:
`#[serde(flatten)]` and `#[serde(skip)]` at `src/lib.rs:79-83`.

You can also implement a trait by hand. `Default` for the menu settings
(`src/bin/menu/settings.rs:26`):

```rust
impl Default for Settings {
    fn default() -> Self {
        Settings {
            notify_waiting: true,
            show_cpu_gpu: true,
            show_details: false,
        }
    }
}
```

`Debug` (derived) is what `{:?}` prints. `Display` is the trait behind
plain `{}`; Flockbar doesn't implement it on its own types and builds text
with `format!` instead, but it's how you'd make `println!("{session}")` work.

More: `clap`'s `#[derive(Parser)]` in `src/main.rs:67` turns a struct into
the whole command-line parser.

### Iterators and closures

Instead of index loops, Rust chains iterator methods: `iter()`, `map`,
`filter`, `find`, `any`, `collect`. A closure is an inline function:
`|p| p.pid`. `collect()` builds whatever type you ask for. From
`src/lib.rs:115-118`:

```rust
for p in &procs {
    children.entry(p.ppid).or_default().push(p.pid);
}
let by_pid: HashMap<u32, &procs::Proc> = procs.iter().map(|p| (p.pid, p)).collect();
```

Counting busy top-level sessions (`src/menu_layout.rs:192`):

```rust
fn status_count(sessions: &[Session], status: &str) -> usize {
    sessions
        .iter()
        .zip(crate::helpers::depths(sessions))
        .filter(|(s, depth)| *depth == 0 && s.status == status)
        .count()
}
```

Closures can capture local variables, like `colour` in the `paint` helper
at `src/table.rs:142`. `retain` keeps only the items a closure accepts
(`src/lib.rs:162`, `src/table.rs:174`).

More: `identify` in `src/agents.rs:123`, which is almost all iterator
calls.

### Modules and `pub`

Each file is a module. `src/lib.rs:24-39` declares them (`pub mod agents;`
and so on), which is what makes `src/agents.rs` part of the crate. Items
are private unless marked `pub`. Inside the library, paths start with
`crate::` (`use crate::procs::Proc;` in `src/agents.rs:15`); the two
programs use the library by its name, `flockbar::` (`src/main.rs:51`).

There are two binaries: `src/main.rs` (the CLI) and `src/bin/menu/main.rs`
(the menu bar app), each with private modules of their own (`mod settings;`
and so on). Both are listed in `Cargo.toml` under `[[bin]]`.

### `cfg(target_os)` and cargo features

`#[cfg(...)]` includes code only when a condition holds at compile time.
That's how one codebase does three platforms. Settings live in a different
folder on each (`src/bin/menu/settings.rs:46`):

```rust
fn path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support/Flockbar"));
    #[cfg(windows)]
    let dir = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Flockbar"));
```

Code behind a `cfg` for another platform **isn't compiled at all** on yours,
so it can't fail your build either (see the `&Path` bug above). CI builds on
macOS, Windows and Linux for this reason. `cfg!(...)` (with `!`) is the
runtime-looking version that still compiles both branches
(the tray tooltip in `src/bin/menu/main.rs`).

**Features** are optional parts of a crate. `menubar` in `Cargo.toml` pulls
in the GUI libraries, and the `flockbar-menu` binary has
`required-features = ["menubar"]`. That's why the menu bar app needs
`--features menubar` and why clippy and tests are run both with and
without it.

### `unsafe`

`unsafe` marks code the compiler can't check, usually calls into the
operating system. Flockbar keeps it to the menu bar app on macOS:
`src/bin/menu/login.rs` ("Open at login") and `src/bin/menu/notify.rs`
(notifications). Each `unsafe` block has a `SAFETY:` comment saying why
it's fine (`src/bin/menu/login.rs:14`); the two `unsafe impl` lines in
`notify.rs` don't yet, and adding them is a good first change:

```rust
// SAFETY: a plain call into Apple's ServiceManagement framework,
// asking about this app's own login item.
unsafe { SMAppService::mainAppService().status() }
```

The command-line tool and the shared library have none. Keep it that way.

### Testing

Unit tests live at the bottom of the file they test, inside
`#[cfg(test)] mod tests`, so they can call private functions. A test is a
function marked `#[test]` (`src/agents.rs:264`):

```rust
#[test]
fn ordinary_programs_are_ignored() {
    assert_eq!(id("node", "node server.js"), None);
    assert_eq!(id("node", "node /srv/app/index.js --port 3000"), None);
```

They never touch real processes: `procs::fake` (in `src/procs.rs`) builds a
pretend process.

**Property tests** (`mod props`, using the
[proptest](https://docs.rs/proptest) crate) generate hundreds of random
inputs and check a rule holds for all of them, for example "identify never
panics" (`src/agents.rs:299`). If one fails, proptest shrinks it to the
smallest failing input.

**Integration tests** in `tests/` run the real `flockbar` binary against
stand-in programs named like AI tools and a throwaway `CLAUDE_CONFIG_DIR`,
so your real sessions are never read. Start with `tests/cli.rs`; the
helpers are in `tests/common/mod.rs`. `tests/json_contract.rs` pins the
`--json` fields.

More: [CONTRIBUTING.md › Tests](../CONTRIBUTING.md#tests) has the full
table of test layers and how to run each.

## 4. Getting up to speed fast

### Read the code in this order

1. `src/lib.rs`: the `Session` struct and `snapshot()`, the whole pipeline
   in one function.
2. `src/agents.rs`: the table of AI tools and how each is recognised.
3. `src/procs.rs`: reading the process list on each platform.
4. `src/sessions.rs`: Claude Code's status files (serde in action).
5. `src/host.rs`: which app (Ghostty, iTerm, VS Code...) a session is in.
6. `src/main.rs`: the CLI options (clap) and watch mode.
7. `src/table.rs`: drawing the table to fit the terminal.
8. `src/menu_layout.rs`: what the menu says, kept free of GUI code so it
   can be tested anywhere.
9. `src/bin/menu/main.rs`: the menu bar app's event loop and background
   thread.
10. `tests/cli.rs`: how the real program is tested end to end.

Every file opens with a plain-English header. The
[map of the code](HOW-IT-WORKS.md#map-of-the-code) covers the rest.

### The commands you'll use every day

```sh
cargo fmt                                                     # format everything
cargo clippy --all-targets -- -D warnings                     # lint the CLI
cargo clippy --all-targets --features menubar -- -D warnings  # lint the menu bar / tray app
cargo test                                                    # CLI tests
cargo test --features menubar                                 # plus the menu bar app's tests
```

CI adds `--locked` (use exactly the versions in `Cargo.lock`) and a release
build plus smoke test; the full list is in
[CONTRIBUTING.md](../CONTRIBUTING.md#checks-to-run-before-a-pull-request).
Run one test by name with `cargo test identify` or one file with
`cargo test --test cli`.

### Tools

- **rust-analyzer** (VS Code extension, also in most other editors): types
  on hover, go to definition, inline errors. Install it before anything
  else; it makes Rust far easier to read.
- **cargo watch** (optional): `cargo install cargo-watch`, then
  `cargo watch -x test` reruns the tests on every save.

### Reading a compiler error

Rust's errors are long but helpful. Read them top to bottom:

1. The first line says what's wrong (`error[E0308]: mismatched types`).
2. The arrow points at the file, line and column.
3. `expected ..., found ...` is usually the whole story.
4. `help:` lines often contain the exact fix. Try it.
5. `rustc --explain E0308` prints a longer explanation with examples.

Fix the first error first; later ones are often knock-on effects.

### Debugging what Flockbar detects

- `cargo run -- doctor` reports what it can see on this computer and why,
  with a hint for each problem. Add `--redact` before pasting it anywhere.
- `cargo run -- --json` shows every field, including ones the table hides
  (`agent`, `parent_pid`, `project`, `session_id`).
- `cargo run -- --agent codex` limits it to one tool.
- `CLAUDE_CONFIG_DIR=/some/folder cargo run` points it at a different
  Claude config folder (`src/sessions.rs:77`). Drop hand-made
  `<pid>.json` files in `/some/folder/sessions` to try odd inputs without
  touching your real sessions; this is what the integration tests do.

## 5. Your first change: support a new AI tool

Say a new tool called "Quill" ships as the npm package `@quill/cli`, with a
command named `quill`. (It's made up; swap in a real one.)

**Step 1: find its real names.** For npm tools:

```sh
npm view @quill/cli bin
```

That lists the command names. Decide how it can show up:
`programs` (a native binary, matched exactly), `packages` (text in the
command line, the safest match), `scripts` (a script name run by node, bun
or python). If the command is a common word or another popular program,
leave `programs` and `scripts` empty and match by package only, like `amp`
(`src/agents.rs:101`).

**Step 2: add a table entry** to `AGENTS` in `src/agents.rs` (it ends at
line 115):

```rust
    Agent {
        id: "quill",
        name: "Quill",
        programs: &["quill"],
        packages: &["@quill/cli"],
        scripts: &["quill"],
    },
```

That's the only code change. `identify` (`src/agents.rs:123`) walks the
table, `--agent quill` works through `by_id`, and the property tests in
`mod props` automatically try every way your entry says the tool can show
up.

**Step 3: add tests** in `mod tests` at the bottom of `src/agents.rs`: one
showing it's found, one showing a look-alike isn't.

```rust
    #[test]
    fn quill() {
        assert_eq!(id("quill", "quill"), Some("quill"));
        assert_eq!(
            id("node", "node /x/node_modules/@quill/cli/dist/index.js"),
            Some("quill")
        );
        // A different program run by bash isn't Quill.
        assert_eq!(id("bash", "bash /usr/local/bin/quill"), None);
    }
```

**Step 4: run it.**

```sh
cargo test agents::          # just the agents.rs tests (unit and property)
cargo test                   # everything
cargo fmt && cargo clippy --all-targets -- -D warnings
```

**Step 5: update the docs.** Add the tool to the list in README's "What it
finds", the tool list in the header of `src/main.rs` and in the `--agent`
help text (`src/main.rs:105`), and a line under **Unreleased** in
`CHANGELOG.md`. Then open a pull request.

The same steps are in
[CONTRIBUTING.md › Adding support for another AI tool](../CONTRIBUTING.md#adding-support-for-another-ai-tool).

## 6. Make it your own (forking)

Flockbar is MIT-licensed: you can fork it, rename it and ship it. **Keep the
copyright notice and licence text in `LICENSE`** (add your own line above or
below it). That's the only obligation.

### What to rename

Search first so nothing is missed:

```sh
git grep -n -i dcodeaus
git grep -n 'io.github'
git grep -n -i flockbar | wc -l     # the app's own name: lots of hits
```

| What | Where |
|---|---|
| Crate, library and binary names, repository URL | `Cargo.toml` (`name`, `[lib] name`, both `[[bin]] name`s, `repository`). Renaming the library means changing every `use flockbar::` in `src/` and `tests/`; the tests also find the binary via `CARGO_BIN_EXE_flockbar` (`tests/common/mod.rs:44`) |
| Version variable | `FLOCKBAR_VERSION` in `src/main.rs:60`, `scripts/build-macos-app.sh`, `.github/workflows/release.yml` |
| Mac bundle id and app name | `scripts/build-macos-app.sh:51-57` (`APP`, `BIN`, `CLI`) and the Info.plist at `:96-108`, including `io.github.dcodeaus.flockbar` |
| Icon | `scripts/make-icon.swift`, then `sh scripts/make-icon.sh` to rebuild `assets/AppIcon.icns`, `AppIcon.png` and `AppIcon-512.png` |
| Settings and lock-file folders | `src/bin/menu/settings.rs:46-60` and `single_instance` in `src/bin/menu/main.rs` |
| Tray tooltip and messages | `with_tooltip("Flockbar")` and the `"Flockbar · ..."` tooltip in `src/bin/menu/main.rs`; `src/bin/menu/notify.rs:57` and the `--app-name` / `--icon` arguments for `notify-send` |
| Login item / startup entry | `RUN_NAME` in `src/bin/menu/login.rs:25` |
| Linux launcher | `src/desktop_entry.rs:21-28` and `:131`, `assets/flockbar.desktop` |
| Windows notifications | No app id of its own: toasts borrow PowerShell's (`src/bin/menu/notify.rs:190`). Register your own AppUserModelID if you want your name on them |
| Install scripts | `REPO` in `install.sh:51`, `$Repo` and `Publisher` in `install.ps1:48` and `:125`, plus the one-liners in their headers |
| Homebrew cask and tap | `scripts/make-cask.sh:30-39`, the `homebrew` job in `.github/workflows/release.yml`, the `brew trust --cask` / `brew install --cask dcodeaus/tap/flockbar` lines in README, `docs/HOW-IT-WORKS.md` and `src/doctor.rs:994` |
| Uninstall messages | `managed_elsewhere` in `src/uninstall.rs` (`brew` / `cargo uninstall flockbar`) |
| GitHub bits | README badges (lines 3-7), `.github/CODEOWNERS`, `.github/ISSUE_TEMPLATE/config.yml`, links in `CONTRIBUTING.md`, `SECURITY.md`, `CHANGELOG.md`, `docs/HOW-IT-WORKS.md` |
| Website | `site/index.html` (URLs and `og:` tags) |

After renaming, run the full check list from section 4 on every platform
you care about. Remember the `cfg` lesson: a typo in Windows-only code
won't show up on a Mac.

### Ideas for customising

- **Add a column.** Add a field to `Session` (`src/lib.rs:47`) and fill it
  in `snapshot()`. Add a variant to `Col` (`src/table.rs:29`); the compiler
  will then point at `header` and `cell`, which need a case each. Add it to
  the list in `render_with` (`src/table.rs:160`). New JSON fields also need
  adding to `tests/json_contract.rs`.
- **Change the menu bar text.** It's `title()` in
  `src/menu_layout.rs:169`, plain Rust with tests below it, no GUI code.
- **Add a notification rule.** `Watcher` in `src/waiting.rs:27` decides when
  a session "finished a turn"; the minimum busy time is
  `WAITING_MIN_BUSY_SECS` in `src/bin/menu/main.rs:90`. A new rule (say,
  "busy for over 10 minutes") fits in the same place, with a test.

If your change could be useful to everyone, consider sending it upstream
as a pull request too.

## 7. Where to go next

- [docs/ARCHITECTURE.md](ARCHITECTURE.md): the deep dive into how the
  pieces fit.
- [docs/HOW-IT-WORKS.md](HOW-IT-WORKS.md): the plain-English tour, step by
  step, with the map of the code.
- [CONTRIBUTING.md](../CONTRIBUTING.md): checks, house rules (plain-English
  comments, privacy promises), how releases work.
- [Decision records](decisions/README.md): why Rust, why Flockbar never
  reads conversations, why it stays local.
- [Good first issues](https://github.com/DCodeAus/flockbar/labels/good%20first%20issue):
  pick one, say so in the issue, and go.

Welcome aboard.
