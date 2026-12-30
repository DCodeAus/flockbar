# Flockbar architecture

This is the engineer's guide to the code: how the pieces fit, where each
decision lives, and what to watch out for when changing it. It assumes you
read Rust comfortably. For the plain-English tour (with "try it yourself"
commands), read [How it works](HOW-IT-WORKS.md) first; this guide doesn't
repeat it.

References are written as `path:line` or `path:first-last`, relative to the
repository root, against `main` at the time of writing. Code that is likely
to change soon is cited by function name only. If a reference has drifted,
search for the function name next to it.

- [1. Overview](#1-overview)
- [2. Module map](#2-module-map)
- [3. Core data model and the JSON contract](#3-core-data-model-and-the-json-contract)
- [4. The detection pipeline](#4-the-detection-pipeline)
- [5. Platform layers](#5-platform-layers)
- [6. The menu bar / tray app](#6-the-menu-bar--tray-app)
- [7. Security model](#7-security-model)
- [8. Testing strategy](#8-testing-strategy)
- [9. Build, CI and release](#9-build-ci-and-release)
- [10. How to...](#10-how-to)
- [11. Flockbar in the terms of DDIA](#11-flockbar-in-the-terms-of-designing-data-intensive-applications)
- [12. Known limitations and refactor candidates](#12-known-limitations-and-refactor-candidates)

---

## 1. Overview

Flockbar is one library crate (`src/lib.rs`) and two binaries: the CLI
(`src/main.rs`) and the menu bar / tray app (`src/bin/menu/main.rs`, built
only with `--features menubar`). Everything that finds and describes sessions
lives in the library, and both binaries call the same entry point,
`flockbar::snapshot` (`src/lib.rs:110-217`). A snapshot is a pure pull: read
the process table once, identify AI tools, attach Claude Code status files
that provably belong to the process, work out the hosting app, project and
helper relationships, add CPU and memory from a long-lived `Sampler`, then
append Docker sessions and local model servers. Nothing is cached between
snapshots except the `Sampler` (CPU deltas) and the Docker back-off timer.
Rendering is a separate, pure layer: `table.rs` for the CLI, `menu_layout.rs`
for the menu, with `src/bin/menu/view.rs` as a thin adaptor onto `tray-icon`.

```mermaid
flowchart TD
    PS["procs::read_process_table<br/>sysctl (macOS) / /proc (Linux) / sysinfo (Windows)<br/>ps -A fallback"] --> ID
    SF["sessions::read_all<br/>~/.claude/sessions/&lt;pid&gt;.json"] --> ID
    ID["agents::identify<br/>+ npm launcher de-dup<br/>+ sessions::belongs_to"] --> HP
    HP["helpers::find_parents<br/>(all tools, before --agent)"] --> F["--agent filter"]
    F --> B["per session:<br/>host::find_host (tmux_panes)<br/>procs::cwd_of / project::root<br/>Sampler::tree_without"]
    B --> D["containers::sessions<br/>docker ps / top / inspect"]
    D --> O["helpers::order"]
    O --> SNAP["Snapshot { sessions, models, machine }"]
    PS --> M["models::find<br/>HTTP GET 127.0.0.1"] --> SNAP
    U["usage::Sampler::machine<br/>sysinfo, ioreg, pmset, sysctl, /sys"] --> SNAP
    SNAP --> CLI["src/main.rs<br/>table::render / --json / --watch"]
    SNAP --> MENU["src/bin/menu<br/>waiting::Watcher, menu_layout::layout, view::update"]
```

The same flow as text, with the code that does each step:

```
procs::read_process_table          src/procs.rs:39 (unix), :62 (Windows)
  -> agents::identify               src/agents.rs:123
  -> sessions::read_all/belongs_to  src/sessions.rs:35, :99
  -> helpers::find_parents          src/helpers.rs:45
  -> host::find_host, cwd_of, project::root
  -> usage::Sampler::tree_without   src/usage.rs:144
  -> containers::sessions           src/containers.rs:60
  -> helpers::order                 src/helpers.rs:88
  -> models::find, Sampler::machine src/models.rs:107, src/usage.rs:160
  -> table::render | menu_layout::layout
  -> src/main.rs | src/bin/menu/main.rs
```

---

## 2. Module map

### Library (`src/`)

| Module | Responsibility | Key items | Called by |
|---|---|---|---|
| `lib.rs` | `Session`, `Snapshot`, the pipeline | `Session` (`:46-84`), `collect` (`:92`), `collect_with` (`:97`), `snapshot` (`:110`) | both binaries, `doctor` |
| `procs.rs` | Process table; running external tools | `Proc` (`:13-32`), `read_process_table`, `cwd_of` (`:153`), `parse_etime` (`:186`), `system_tool`, `run`, `encode_powershell`, `fake` (test only) | everything that runs a tool |
| `agents.rs` | Which AI tools exist and how to spot them | `AGENTS` (`:33-115`), `identify` (`:123`), `by_id` (`:118`) | `lib.rs`, `containers.rs`, `doctor.rs`, `main.rs` (`--agent` parser) |
| `sessions.rs` | Claude Code status files | `SessionFile` (`:14-24`), `MAX_FILE_BYTES` (`:29`), `read_all`, `sessions_dir` (`:77`), `home_dir` (`:86`), `belongs_to` (`:99`) | `lib.rs`, `doctor.rs`, `table::tilde` |
| `host.rs` | Hosting app, tmux pane | `Host` (`:72-88`), `find_host` (`:97`), `tmux_panes` (`:52`), `app_bundle_path`/`_name` (`:172`, `:179`), `is_app` (`:188`) | `lib.rs`, `helpers.rs`, `focus.rs`, `doctor.rs` |
| `project.rs` | Git repository per session; grouping | `root` (`:24`), `name` (`:68`), `group` (`:96`) | `lib.rs`, `table.rs`, `menu_layout.rs` |
| `helpers.rs` | Sessions started by sessions | `find_parents` (`:45`), `order` (`:88`), `depths` (`:123`), `top_level` (`:151`), `session_words` (`:171`) | `lib.rs`, renderers, `waiting.rs`, `main.rs` (`focus`) |
| `usage.rs` | CPU, memory, GPU, battery, thermal | `Usage`, `Machine`, `Battery` (`:44-75`), `Sampler` (`:78`), `status_line` (`:244`) | `lib.rs`, `models.rs`, renderers |
| `models.rs` | Local model servers over loopback HTTP | `ModelServer` (`:36`), `find` (`:107`), `get` (`:206`), `describe` (`:346`) | `lib.rs`, renderers, `doctor.rs` |
| `containers.rs` | Sessions inside Docker | `sessions` (`:60`), `probe` (`:321`), `run_checked` (`:355`) | `lib.rs`, `doctor.rs` |
| `focus.rs` | Bring a session's window forward | `focus` (`:36`), `likely` (`:71`), per-OS `platform_focus` | `main.rs`, menu `main.rs`, `doctor.rs` (`likely`) |
| `waiting.rs` | Busy-to-idle detection for notifications | `Watcher` (`:27`), `message` (`:96`) | menu `main.rs`, `notify.rs` |
| `menu_layout.rs` | Pure menu model | `Options`, `Line`, `Layout` (`:28-72`), `layout` (`:112`), `title` (`:169`), `shape` (`:86`) | menu `view.rs`, `main.rs` |
| `table.rs` | CLI table | `render` (`:114`), `render_by_project` (`:125`), `model_lines` (`:312`), `tilde` (`:392`), `human_age` (`:414`) | `main.rs`, `waiting.rs`, `menu_layout.rs`, `doctor.rs` |
| `text.rs` | Control-character sanitising | `safe_text` (`:38`) | every renderer |
| `doctor.rs` | `flockbar doctor` report | `gather` (`:440`), `render` (`:122`), `Redactor` (`:194`), `classify` (`:379`), `install_method` (`:295`) | `main.rs` |
| `desktop_entry.rs` | Freedesktop `.desktop` files | `exec_value` (`:43`), `exec_program` (`:66`), `autostart_entry` (`:127`), `config_home` (`:161`) | menu `login.rs`, `settings.rs`, `main.rs`; `uninstall.rs`; `doctor.rs` |

### CLI-only

| File | Responsibility |
|---|---|
| `src/main.rs` | clap definitions (`:88-140`), `--json` (`:169-173`), one-shot table (`:181-190`), `--watch` loop (`:208-253`), `focus` (`:256-288`), ANSI and width helpers |
| `src/uninstall.rs` | `flockbar uninstall`; a module of the binary, not the library (`src/main.rs:47`) |

### Menu bar / tray app (`src/bin/menu/`)

| File | Responsibility |
|---|---|
| `main.rs` | Single-instance lock, `tao` event loop, background snapshot thread, menu event dispatch |
| `view.rs` | Turns a `menu_layout::Layout` into `tray_icon::menu` items; in-place text updates |
| `settings.rs` | `settings.json` load/save |
| `login.rs` | "Open at login" (SMAppService, `HKCU\...\Run`, XDG autostart) |
| `notify.rs` | Notifications (UserNotifications, PowerShell toast, `notify-send`) |
| `icon.rs` | The 36x36 RGBA icon drawn in code |

---

## 3. Core data model and the JSON contract

### `Session`

`Session` (`src/lib.rs:46-84`) is the one type every consumer uses. Fields
are plain owned values; "unknown" is an empty string or `"?"`, never an
`Option`, except `tty` and `parent_pid`. Notable details:

- `usage: usage::Usage` is `#[serde(flatten)]` (`src/lib.rs:79-80`), so
  `cpu_percent` and `memory_bytes` appear at the top level of each JSON
  object.
- `host: host::Host` is `#[serde(skip)]` (`src/lib.rs:82-83`). It carries
  focus-only details (app pid and exe, tmux target, container name and id;
  `src/host.rs:72-88`) and is deliberately not part of the contract.
- `status` is copied from the status file, or `"?"` (`src/lib.rs:182`).
  Only Claude Code writes status files, so every other tool is `"?"`.
- `cwd` prefers the status file and falls back to the OS
  (`src/lib.rs:173`); `project_dir` and `project` derive from it via
  `project::root` and `project::name` (`src/lib.rs:174`, `:185`).
- Docker sessions are built separately in `containers::to_session`
  (`src/containers.rs:141-170`): `project` is the container name and
  `project_dir` is `docker:<name>`, `usage` is zero, `status` is `"?"`.

`Session` has no `Default`; every construction site is a full struct
literal. That matters when you add a field (see [section 10](#add-a-field-to---json)).

Related types:

| Type | Where | Notes |
|---|---|---|
| `procs::Proc` | `src/procs.rs:13-32` | One process: pid, ppid, tty, elapsed seconds, short name, full exe, full args |
| `sessions::SessionFile` | `src/sessions.rs:12-24` | All fields `Option`, camelCase, unknown fields ignored |
| `host::Host` | `src/host.rs:71-88` | Label plus focus details |
| `usage::Usage` / `Machine` / `Battery` | `src/usage.rs:43-75` | Serialisable, though `Machine` isn't in `--json` today |
| `models::ModelServer` / `LoadedModel` | `src/models.rs:35-56` | Serialisable, not in `--json` today |
| `Snapshot` | `src/lib.rs:103-107` | `sessions`, `models`, `machine` |

### What `--json` prints

`flockbar --json` serialises `collect(only)`, which is
`snapshot(...).sessions` (`src/main.rs:170`, `src/lib.rs:97-99`). It is a
JSON array of sessions only; model servers and machine readings are not
included. Because `collect` builds a fresh `Sampler`, CPU figures in
`--json` cover the roughly 200 ms between the two samples in
`Sampler::sample` (`src/usage.rs:102-108`).

Text in `--json` is not passed through `safe_text`; serde_json escapes
control characters itself (`src/text.rs:13-14`). Consumers that print
fields to a terminal must sanitise them.

### The contract test and its rule

`tests/json_contract.rs` pins the exact key set and allowed JSON types
(`FIELDS`, `tests/json_contract.rs:27-47`) and checks that `pid`,
`uptime_secs` and `memory_bytes` are non-negative integers (`:80-86`). It
runs twice: against a hand-built `Session` with no processes
(`:92-138`), and against the real binary's output with a stand-in Claude
session (`:142-160`), which also checks every real session on the machine.

The compatibility rule: **only add fields**. Renaming, removing or changing
a field's type breaks scripts built on `--json`. Adding one still fails the
test until `FIELDS` is updated, which is intentional: it forces the change to
be deliberate and recorded in `CHANGELOG.md`.

---

## 4. The detection pipeline

### 4.1 Process table

- **macOS** (`src/procs/macos.rs`): no `ps`. One `sysctl`
  `KERN_PROC_ALL` call returns a `struct kinfo_proc` per process, read at
  fixed byte offsets (module `kinfo`; a test checks them against
  `proc_pidinfo` for the test's own process) for pid, ppid, `e_tdev` and
  `p_starttime`. Then one `sysctl` `KERN_PROCARGS2` per process gives
  argv. `argv[0]` becomes `comm` (so `exe` and `name` are what `ps -o comm`
  printed: `claude`, `-/bin/zsh`, a full app path; `proc_pidpath` would give
  Claude Code's versioned file name instead). Only the `argc` words are
  parsed; the environment that follows in the same buffer is never read
  (ADR 0002). `args` is argv joined with spaces and trimmed, as `ps -o args`
  shows it, except that control characters are no longer escaped. The tty
  name comes from `devname_r` (`NODEV` is no tty). Elapsed is
  `now - p_starttime` in whole seconds, as `etime`. `KERN_PROCARGS2` is
  refused for other users' processes (`ps` is setuid root and isn't), so
  for those `comm` and `args` are the `proc_pidpath` path, or the 16-letter
  `p_comm` if even that is refused. `proc_pidinfo` isn't used for the list
  because it refuses other users' processes outright, which would drop
  `login` from every terminal's chain.
- **Linux** (`src/procs/linux.rs`): no `ps`. `/proc/<pid>/stat` gives comm
  (between the first `(` and the last `)`), ppid, `tty_nr` (decoded to
  `pts/N`, `ttyN`, `ttySN`; other kinds are `None`) and start time in clock
  ticks (elapsed is `/proc/uptime` minus that over `sysconf(_SC_CLK_TCK)`).
  `/proc/<pid>/cmdline` gives `args` (`[comm]` for kernel threads, as `ps`
  shows them), and `full_exe` reads `/proc/<pid>/exe` as before. Processes
  in state `Z` (zombie, `<defunct>` in `ps`) or `X` are skipped: they have
  exited, and in a container with no init they are never reaped. The parsers
  are plain functions, built and tested on every system;
  `linux::tests::matches_ps` (ignored) compares the result with `ps`.
- **Fallback:** if the direct reading comes back empty, `read_with_ps` runs
  the two old `ps` calls: `pid=,ppid=,tty=,etime=,comm=` with `comm` last
  because macOS paths contain spaces, and `pid=,args=` for full command
  lines, joined by pid. `parse_ps_line` maps `??`, `?` and `-` to no tty,
  and `parse_etime` uses checked arithmetic so absurd values return `None`.
  Both paths build their `Proc` through `procs::from_parts`, so names and
  paths come out the same way.
- **Windows:** `sysinfo` with exe and cmd only (`src/procs.rs:62-103`);
  `.exe` is stripped from names (`strip_exe`, `:107-114`) so tables are
  shared across platforms. `tty` is always `None`.
- **cwd** is fetched lazily per session only when the status file doesn't
  supply it (`src/lib.rs:173`): `/proc/<pid>/cwd` on Linux,
  `lsof -a -p <pid> -d cwd -Fn` on macOS, a single-process `sysinfo`
  refresh on Windows (`src/procs.rs:153-182`).

### 4.2 Recognising AI tools (`agents.rs`)

Each `Agent` row (`src/agents.rs:33-115`) has three match lists, tried in
this order by `identify` (`src/agents.rs:123-147`):

1. `programs`: exact, case-sensitive match on `Proc::name`
   (`:126-131`). Case sensitivity is what keeps the desktop app `Claude`
   from matching CLI `claude`.
2. Only if the process is an interpreter (`node*`, `bun`, `deno`,
   `python*`; `is_interpreter`, `:151-154`): `packages` as a substring of
   the command line, after normalising `\` to `/` (`:138-144`).
3. Then `scripts`: the first non-option argument's basename without
   `.js/.mjs/.cjs/.ts/.py/.exe` (`script_name`, `:159-170`).

Ambiguous names (`amp`, `vibe`) are only matched by package or by
script-under-interpreter, never as a bare program (`src/agents.rs:84-93`,
`:101-107`, tests at `:265-273`).

### 4.3 npm launcher de-duplication

An npm-installed tool usually appears twice: a launcher and the real
program as its child, both identifying as the same agent. The first pass in
`snapshot` drops any process whose direct parent identifies as the same
agent, **unless it has its own status file** (`src/lib.rs:148-154`). The
exception is what lets a `claude -p` helper started directly by a Claude
session survive: it writes a status file, so it's a real session and is
later linked as a helper. `containers::agents_in` applies the same rule
inside containers (`src/containers.rs:176-192`), without the status-file
exception because container status files aren't visible.

### 4.4 Status files and pid reuse

`sessions::read_all` (`src/sessions.rs:35-73`) lists
`$CLAUDE_CONFIG_DIR/sessions` or `~/.claude/sessions`
(`sessions_dir`, `:77-82`). It opens only `*.json` whose stem parses as a
`u32`, skips anything over `MAX_FILE_BYTES` (1 MiB, `:29`, checked from
metadata before reading at `:56-62`), strips a UTF-8 BOM (`:66`), and
silently drops anything that doesn't parse. `.key` files are never opened.

A file is attached only if the process is identified as `claude`
(`src/lib.rs:136-142`) **and** `belongs_to` agrees
(`src/sessions.rs:99-109`): `startedAt / 1000` must be within 120 s of
`now - elapsed`. This defeats a stale file from a crashed session being
pinned on a new process that inherited its pid. A file with no `startedAt`
is trusted (older Claude Code versions). `doctor` replays the same rules
through `doctor::classify` (`src/doctor.rs:379-399`) to explain each
ignored file.

### 4.5 Host app and tmux

`host::find_host` (`src/host.rs:97-157`) first checks whether the session
itself is a tmux pane's process (`tmux new -s work claude`, no shell in
between), then walks parents from the session's ppid, up to 64 hops,
stopping at pid 1. At each step:

- a parent that started after the session (`q.elapsed < p.elapsed`)
  means the real parent exited and the pid was reused, so the walk
  stops;
- tmux panes (from one `tmux list-panes -a` call per snapshot,
  `src/host.rs:52-68`), `tmux*`, `screen` and `sshd*` are noted as "via"
  labels (`:118-129`);
- the first process with a `.app/` in its exe path (outermost bundle,
  `app_bundle_name`, `:179-183`) or a name in `KNOWN` (`:15-48`) is the
  app; its pid and exe are kept for focusing (`:131-139`).

The label joins app and via parts with `" / "` (`describe`, `:151-164`).
Renderers and `focus` split on `" / "` to get the app name, so that
separator is load-bearing.

### 4.6 Helper agents and the accounting rule

`helpers::find_parents` (`src/helpers.rs:45-83`) runs over **every** found
session before the `--agent` filter (`src/lib.rs:159-162`), so a Codex
helper of a Claude session is still a helper when only Codex is shown. For
each session it walks up the parent chain and records the nearest other
session, stopping at pid 1, at a loop, at 64 hops, at any step
where the parent started after the process below it (checked at
every step, unlike `find_host` which compares only against the session),
or at a terminal/editor app (`host::is_app`), because an agent
launched in a new window is its own session. Background on what can't be
seen (in-process sub-agents, separate tmux panes) is in
[How it works: Helper agents](HOW-IT-WORKS.md#helper-agents).

**CPU and memory accounting.** Each row is its process subtree minus the
subtrees of helpers that are themselves shown:

```rust
// src/lib.rs:167, :192
let shown: HashSet<u32> = found.iter().map(|(p, _, _)| p.pid).collect();
usage: sampler.tree_without(p.pid, &children, &shown),
```

`tree_pids` (`src/usage.rs:180-199`) always includes the root pid even if
it's in `skip`, and guards against pid loops with a `seen` set. The result:
summing every row counts each process once, and a helper hidden by
`--agent` stays inside its parent's figure rather than vanishing.

After containers are appended, `helpers::order` (`src/helpers.rs:88-117`)
re-orders depth-first so every helper follows its parent; anything left
over (a parent loop from pathological pid reuse) is appended rather than
lost. `depths` (`:123-147`) and `top_level` (`:151-162`) treat a helper
whose parent isn't in the list as top-level.

### 4.7 Docker containers

On macOS and Windows container processes live in Docker's VM, invisible to
`ps`. `containers::sessions` (`src/containers.rs:60-82`):

- finds `docker` only at absolute paths: `system_tool("docker")`,
  `~/.docker/bin/docker`, Docker.app's bundled CLI, or
  `%ProgramFiles%\Docker\Docker\resources\bin\docker.exe`
  (`docker_path`, `:280-301`); otherwise returns nothing;
- runs `docker ps --no-trunc --format '{{json .}}'`, then per container
  `docker top <id> -eo pid,ppid,etime,args` with a fallback to plain
  `docker top` (`:88-107`), then one `docker inspect` for the working
  directories of containers with sessions (`:120-137`);
- shares one 1.5 s deadline (`BUDGET`, `:39`) across all calls. Each call
  goes through `run_checked` (`:355-400`), which drains stdout on a thread
  (capped at 4 MiB, `:377`) and kills the child at the deadline. A timeout
  sets `STUCK_UNTIL` for 60 s (`BACK_OFF`, `:42`, `:75-80`) so a hung
  Docker can't slow every refresh;
- on Linux, container processes are also host processes, so
  `snapshot` drops a container session whose pid already identifies as the
  same agent on the host (`src/lib.rs:204-208`).

`parse_top` (`src/containers.rs:221-262`) locates columns from the header
and requires the command column to be last, since commands contain spaces.

### 4.8 Local model servers

`models::find` (`src/models.rs:107-136`) classifies processes
(`classify`, `:84-104`): the main `LM Studio` / `lm-studio` process,
`ollama serve` (not `ollama run` or `ollama runner`), and `llama-server`.
A `llama-server` under Ollama or LM Studio is skipped
(`has_server_ancestor`, `:138-152`). Usage is the full subtree
(`Sampler::tree`, not `tree_without`).

`ask` (`src/models.rs:155-187`) queries fixed ports for Ollama (11434,
`/api/ps`) and LM Studio (1234, `/api/v1/models`, then `/api/v0/models`),
and for llama.cpp the `--port`/`--port=` value from its command line or
9931 then 8080. The hand-rolled client `get` (`src/models.rs:206-254`):

- connects only to `SocketAddr::from(([127, 0, 0, 1], port))` (`:207`),
  with a 300 ms connect timeout and 500 ms write timeout (`:209-210`);
- sends one `HTTP/1.0` request in a single write (no chunked replies to
  parse; a single write avoids a Windows reset when a small server closes
  early, `:211-217`);
- reads until EOF with an 8 MiB cap and a 2 s overall deadline,
  recomputing the read timeout each iteration so a dripping server can't
  extend it (`:222-242`);
- accepts only a `200` status line (`:245-248`).

Parse failures become a `note` ("not answering", "server off", "needs an
API token", "unexpected reply"); the server is still listed.

---

## 5. Platform layers

### macOS

| Concern | Mechanism | Code |
|---|---|---|
| Processes | `sysctl` `KERN_PROC_ALL` and `KERN_PROCARGS2` (`/bin/ps` as a fallback) | `src/procs/macos.rs` |
| cwd fallback | `lsof -Fn` | `src/procs.rs:175-181` |
| GPU | `ioreg -r -d 1 -c IOAccelerator`, busiest `"Device Utilization %"` | `src/usage.rs:285-310` |
| Battery / thermal | `pmset -g batt`, `pmset -g therm` | `src/usage.rs:316-341`, `:385-412` |
| Memory pressure | `sysctl -n kern.memorystatus_vm_pressure_level` | `src/usage.rs:414-427` |
| Focus | `osascript -e <fixed script> <argv>` for iTerm and Terminal (by tty) and Ghostty (by title, only if exactly one matches); else `open -a <bundle>` | `src/focus.rs:113-230` |
| Notifications | UserNotifications with a delegate for clicks | `src/bin/menu/notify.rs:40-172` |
| Open at login | `SMAppService::mainAppService()` | `src/bin/menu/login.rs:8-17`, `:60-73` |
| No Dock icon | `ActivationPolicy::Accessory` at runtime, `LSUIElement` in the plist | `src/bin/menu/main.rs:116-120`, `scripts/build-macos-app.sh:105` |

AppleScript inputs (tty path, session name) are passed as `argv` items and
read with `item 1 of argv`, never interpolated (`src/focus.rs:117-124`,
`:150-156`). If `osascript` fails (usually Automation permission denied),
`osascript()` returns an empty string and focus falls back to `open -a`
(`:157-163`). Notifications require a bundle identifier, so `Notifier::start`
returns `None` outside `Flockbar.app` (`notify.rs:120`) and the menu says
"not available in this build" (`view.rs:97-103`).

#### Every `unsafe` in the codebase

The library crate has no `unsafe` at all. All of it is in the menu binary,
behind `cfg(target_os = "macos")`:

| Location | Kind | Safety argument |
|---|---|---|
| `src/bin/menu/notify.rs:56` | `#[unsafe(super(NSObject))]` in `define_class!` | Comment at `:54-55`: NSObject has no subclassing requirements; the class has no ivars and no `Drop`. |
| `src/bin/menu/notify.rs:60` | `unsafe impl NSObjectProtocol` | No comment. Sound because the class is a plain NSObject subclass; this is the standard objc2 pattern. |
| `src/bin/menu/notify.rs:62` | `unsafe impl UNUserNotificationCenterDelegate` | No comment. Soundness rests on the two `#[unsafe(method(...))]` selectors and signatures (`:64`, `:85`) matching Apple's protocol exactly, including the completion block types. |
| `src/bin/menu/notify.rs:64`, `:85` | `#[unsafe(method(...))]` | As above: selector strings must match the Objective-C protocol; argument types are the objc2-generated ones. |
| `src/bin/menu/notify.rs:103` | `unsafe { msg_send![super(this), init] }` | Comment at `:102`: NSObject's `init` on a class with no fields. |
| `src/bin/menu/notify.rs:129` | `unsafe { error.as_ref() }` in the authorisation callback | Comment at `:128`: macOS passes null or a valid `NSError`. |
| `src/bin/menu/notify.rs:161` | `unsafe { error.as_ref() }` in the add-request callback | Comment at `:160`: same. |
| `src/bin/menu/login.rs:16` | `SMAppService::mainAppService().status()` | Comment at `:14-15`: plain framework call about the app's own login item. |
| `src/bin/menu/login.rs:64` | `SMAppService::mainAppService()` | Comment at `:63`. |
| `src/bin/menu/login.rs:65-71` | `registerAndReturnError` / `unregisterAndReturnError` | Covered by the comment at `:63`. |

The objc2 delegate is retained in `Notifier` because macOS holds it weakly
(`notify.rs:107-112`). Notification ids are `session:<pid>:<counter>`;
the counter avoids macOS silently replacing a still-present notification
with the same id (`:150-156`).

### Windows

| Concern | Mechanism | Code |
|---|---|---|
| Processes | `sysinfo` (exe, cmd) | `src/procs.rs:62-103` |
| cwd fallback | single-pid `sysinfo` refresh with cwd | `src/procs.rs:154-168` |
| Focus | `powershell.exe -NoProfile -NonInteractive -Command "<fixed script>"`, `AppActivate([int]$env:CS_PID)` | `src/focus.rs:233-262` |
| Toasts | `powershell.exe -EncodedCommand <fixed script>`, text in `FB_TITLE` / `FB_BODY` | `src/bin/menu/notify.rs:176-217` |
| Open at login | `reg.exe add/delete/query HKCU\...\CurrentVersion\Run /v Flockbar` | `src/bin/menu/login.rs:19-41`, `:74-91` |
| Uninstall | detached `powershell.exe -EncodedCommand`, paths in `CS_PID` / `CS_EXE` / `CS_DIR` | Windows `remove` in `src/uninstall.rs` |
| No console | `windows_subsystem = "windows"` for the tray app; `CREATE_NO_WINDOW` (`0x0800_0000`) on spawned tools | `src/bin/menu/main.rs:3`, `src/containers.rs:361-366` |
| ANSI | `enable_ansi_support` before colour or redraw codes | `src/main.rs:303-312` |

Two PowerShell styles exist. Focus uses `-Command` with a fixed one-line
script and the pid in an environment variable. Toasts and uninstall use
`-EncodedCommand` (UTF-16LE then Base64, `procs::encode_powershell`)
because their scripts are multi-line and contain
quotes that Windows command-line quoting could mangle. In every case
untrusted values travel through environment variables, never script text.

`\\?\` verbatim paths: `canonicalize()` on Windows yields them and some
PowerShell cmdlets reject them, so `uninstall::plain_path` strips the prefix
for drive paths only, leaving `\\?\UNC\` alone, and the helper script
strips it again defensively.
`doctor::plain` does the same for display (`src/doctor.rs:507-510`).

### Linux

| Concern | Mechanism | Code |
|---|---|---|
| Processes | `/proc/<pid>/stat`, `cmdline` and `exe` (`ps` as a fallback) | `src/procs/linux.rs`, `full_exe` in `src/procs.rs` |
| cwd fallback | `/proc/<pid>/cwd` | `src/procs.rs:169-174` |
| Battery | first `type=Battery` in `/sys/class/power_supply` without `scope=Device` | `src/usage.rs:343-374` |
| Tray | `tray-icon` (GTK 3 + libayatana-appindicator, loaded at runtime); panic caught into a readable message | `build_tray` in `src/bin/menu/main.rs` |
| Notifications | `notify-send --app-name=Flockbar --icon=flockbar -- <title> <body>` from an absolute path only, waited on a thread to avoid zombies | `mod other` in `src/bin/menu/notify.rs` |
| Open at login | `$XDG_CONFIG_HOME/autostart/flockbar.desktop`, written atomically | `src/bin/menu/login.rs:104-136`, `src/desktop_entry.rs:127-139` |
| Focus | not supported | `src/focus.rs:264-267` |

`desktop_entry.rs` implements both escaping layers of the Desktop Entry
`Exec=` key (`src/desktop_entry.rs:30-60`) and its inverse
(`:66-104`), and refuses paths with control characters. `install.sh`
writes the launcher with a simpler quoting rule and skips it for folder
names that would need escaping.
`without_deleted_suffix` (`src/desktop_entry.rs:110-115`) handles
`current_exe()` returning `... (deleted)` after an in-place upgrade.

### What has no automated coverage

CI compiles and unit-tests the menu binary on macOS, Windows and Linux
x86_64 (`.github/workflows/ci.yml:143-149`, `:157-161`, `:178-183`), but
nothing drives a real menu bar, tray, notification centre, login-item
service or AppleScript target. Specifically untested by automation:
`focus::platform_focus` on every OS, `notify.rs` on every OS, `login.rs` on
every OS, `view.rs`, and the event loop. The ARM Linux tray app is only
built at release time (`docs/HOW-IT-WORKS.md`, Known limits). The Windows
uninstall helper is exercised by `scripts/smoke-test.ps1` in CI.

---

## 6. The menu bar / tray app

### Process structure

- **Single instance.** `single_instance` (`src/bin/menu/main.rs`)
  opens `running.lock` and calls `std::fs::File::try_lock`. The OS
  releases it on exit or crash. `WouldBlock` means another copy is running
  and `main` returns; any other error runs anyway rather than refusing to
  start. The lock lives in `~/Library/Application Support/Flockbar`,
  `%LOCALAPPDATA%\Flockbar` or `$XDG_CONFIG_HOME/flockbar`. On Windows that
  is a different folder from `settings.json` (`%APPDATA%`).
- **Event loop.** `tao::EventLoop<AppEvent>` (`main.rs:113`), with
  `AppEvent::{Menu, Update, NotificationClicked}` (`:93-101`). Menu clicks
  arrive on another thread and are forwarded through a proxy (`:124-126`);
  notification clicks go through a `OnceLock<Mutex<EventLoopProxy>>`
  (`notify.rs:23-36`).
- **Refresh thread.** One background thread owns a `Sampler` for the app's
  lifetime, calls `snapshot(None, ...)`, posts `Update`, then sleeps
  `REFRESH` (3 s). The effective cadence is 3 s
  plus snapshot time (which includes any model-server HTTP and Docker
  calls). The thread exits when `send_event` fails after the loop ends.
- **Tray creation** waits for `StartCause::Init`:
  macOS uses a template (monochrome) icon, others a coloured one.
- **Focus** runs on a short-lived thread so AppleScript/PowerShell can't
  block the loop.

### Pure layout vs view

`menu_layout.rs` is the testable half: given sessions, servers, an optional
`Machine` and `Options`, `layout` (`src/menu_layout.rs:112-163`) returns
groups of `Line { key, text, jump }`. All outside text is sanitised in one
pass at the end (`:157-161`). Helpers are indented and their `jump` is the
top-level session's pid; container sessions have no `jump`
(`:269-305`).

`Layout::shape` (`src/menu_layout.rs:86-108`) is a string of the options,
the line keys and jump targets, but not the text. `view::update`
(`src/bin/menu/view.rs:186-210`) compares shapes: if equal, it calls
`set_text` on each kept `MenuItem` in `Layout::lines()` order; otherwise it
rebuilds the whole menu and calls `set_menu`. Rebuilding while the menu is
open would close it, so this is what keeps the menu usable during
refreshes. `Shown` (`view.rs:30-46`) holds the item handles.

Item ids: session lines get `session:<pid>` (`view.rs:170`); greyed lines
have auto ids and are disabled. Settings items use fixed ids `notify`,
`login`, `cpu_gpu`, `details`; plus `refresh` and `quit`
(`view.rs:104-141`). The `AppEvent::Menu` match in `main.rs` dispatches
on them.

### Settings

`Settings` (`src/bin/menu/settings.rs:13-34`) is `#[serde(default)]` with
three booleans; defaults are notifications on, CPU/GPU in title on,
details off. `load` falls back to defaults on any error; `save`
writes `settings.json.tmp` then renames. `menu_options`
(`:38-43`) maps it to `menu_layout::Options`. The CPU/GPU item is omitted on
Windows, where nothing can be shown beside a tray icon (`view.rs:114-123`).

### The waiting-notification state machine

`waiting::Watcher` (`src/waiting.rs:27-82`) keeps
`busy_since: HashMap<String, u64>` keyed by Claude's `session_id`, or
`pid:<n>` if absent (`key`, `:85-91`), so a reused pid with a new session
id is a new session. Time is `Instant`-based seconds since app start
(`started` in `src/bin/menu/main.rs`), so wall-clock jumps don't matter.

Per `update(sessions, now)`:

| Observed | Action |
|---|---|
| depth > 0 (a shown helper) | remove any `busy_since` entry and skip (`:54-60`) |
| `"busy"` | insert `now` if absent (`:62-64`) |
| `"idle"` | remove entry; notify if `now - since >= min_busy_secs` (`:65-71`) |
| anything else (`"?"`, mid-write) | keep state (`:74`) |
| session gone | entry dropped by `retain` (`:78-79`) |

The threshold is `WAITING_MIN_BUSY_SECS = 20` (`main.rs:90`). Notifications
only fire if the setting is on and a `Notifier` started.
The property test in `src/waiting.rs:312-349` checks the watcher against a
reference model over random histories.

---

## 7. Security model

The policy is stated in [SECURITY.md](../SECURITY.md) and ADRs
[0002](decisions/0002-no-conversation-content.md) and
[0003](decisions/0003-local-only.md). This section maps it to code.

### Untrusted inputs

| Input | Controlled by | Where it's parsed | Guards |
|---|---|---|---|
| Process list (`sysctl` buffers, `/proc` files, `ps` / `sysinfo` output), process names, args | any local process | `procs.rs`, `procs/macos.rs`, `procs/linux.rs` | never panics (property tests); args never printed |
| Status files | Claude Code, or anything that can write to `~/.claude/sessions` | `sessions.rs:35-73` | 1 MiB cap before read, numeric stem, serde with all-optional fields, start-time check |
| `.git` files | project contents | `project.rs:54-63` | read only if `.git` is a file; no git invoked |
| HTTP replies | any process listening on the port | `models.rs:206-342` | loopback only, timeouts, 8 MiB cap, 200 only |
| `docker` output | container contents | `containers.rs:196-273` | 1.5 s budget, 4 MiB cap, header-driven parsing |
| `ioreg`, `pmset`, `sysctl`, `tmux` output | system / user | `usage.rs`, `host.rs` | tolerant parsers with property tests |
| `.desktop` files (uninstall, doctor) | user | `desktop_entry.rs:66-104` | only the `Exec` key of `[Desktop Entry]` is used |

### Control-character sanitising

`text::safe_text` (`src/text.rs:38-47`) replaces C0 (including tab and
newline), DEL, C1 (U+0080 to U+009F, which covers the single-byte CSI
U+009B), and bidi embeddings/overrides/isolates (U+202A to U+202E, U+2066 to
U+2069) with `?` (`src/text.rs:20-33`). It returns `Cow::Borrowed` when
nothing changes. It is applied at output boundaries, before Flockbar's own
colour codes are added:

| Output | Where |
|---|---|
| CLI table cells, footer, project headings, machine line | `src/table.rs:65-79`, `:99`, `:149`, `:272`, `:302-306` |
| Model server lines (CLI and menu) | `src/models.rs:349-368` |
| Every menu line | `src/menu_layout.rs:157-161` |
| Tray tooltip | the `AppEvent::Update` handler in `src/bin/menu/main.rs` |
| Notification title and body | `src/waiting.rs:105-118` |
| `focus` messages | `src/main.rs:271-285` |
| `doctor` report (every title, line, extra and hint) | `src/doctor.rs:139-157` |
| `uninstall` messages | `src/uninstall.rs:25-27` |

`--json` is the exception by design (`src/text.rs:13-14`).

### Running external programs

The rule (CONTRIBUTING, House rules) is: go through `procs::system_tool` /
`procs::run`, pass argv, never a shell. `system_tool`
looks in `/bin`, `/usr/bin`, `/usr/sbin`, `/sbin`,
then Homebrew and Linuxbrew prefixes, and on Windows builds
`%SystemRoot%\System32\...` paths for `powershell.exe` and `reg.exe`.

Be precise about the fallback: if no candidate exists, `system_tool`
returns the **bare name**, and `Command::new` then does
a PATH lookup. That happens on every refresh for `tmux` on machines without
tmux in one of those folders (`host::tmux_panes`). Call sites that must not
fall back check for an absolute path themselves: `notify-send`
(the Linux `Notifier::start`), `docker` (`containers::docker_path`), and
doctor's "installed" checks for tmux and `notify-send`.
`login.rs` builds its own `reg.exe` path instead of calling `system_tool`
(`src/bin/menu/login.rs:29-34`).

Other spawn sites that bypass `procs::run` but still use full paths and
argv: `focus.rs` (`osascript`, `open`, PowerShell), `containers.rs`
(`docker`), `notify.rs`, `uninstall.rs`.

### Network

The only sockets are in `models::get`, hard-wired to `127.0.0.1`
(`src/models.rs:207`), and only for processes already classified as model
servers. There's no telemetry or update check
([ADR 0003](decisions/0003-local-only.md)).

### Never reading transcripts or keys

`sessions::read_all` filters on the `.json` extension before opening
anything (`src/sessions.rs:45`), and `doctor::scan` does the same
(`src/doctor.rs:573`). Nothing else reads under `~/.claude`.
[ADR 0002](decisions/0002-no-conversation-content.md) makes any change to
that a design decision, not a code review detail.

### Uninstall safety

- Refuses without a TTY unless `--yes` (`confirm`, `src/uninstall.rs`).
- Refuses Homebrew, cargo and build-tree copies, with the right command
  (`managed_elsewhere`). See
  [section 12](#12-known-limitations-and-refactor-candidates) for a gap
  here.
- Linux: removes the tray binary beside it, and the autostart file and
  launcher only if their `Exec` resolves (canonicalised) to that same
  `flockbar-menu`; the icon only if the launcher was ours
  (`tray_leftovers`).
- Windows: the detached helper waits for the CLI to exit, kills only the
  tray process whose path matches, removes the Start menu shortcut and Run
  value only if they point at this copy, removes the folder and PATH entry
  only if the folder is empty, and the Installed Apps entry only if its
  `InstallLocation` matches and the folder is gone
  (the `SCRIPT` in Windows `remove`).

---

## 8. Testing strategy

`cargo test --locked` runs unit, property and integration tests on every
OS. There are no ignored tests; anything that can't run on a machine skips
itself with a `skipping:` message and passes.

### Unit tests

`#[cfg(test)] mod tests` at the bottom of each module, using literal tool
output (real `ps` lines, `docker top` tables, server replies) and
`procs::fake` to build process tables. Session
literals for tests live in several modules; `helpers::tests::session`
(`src/helpers.rs:199-220`) is `pub(crate)` and reused by `doctor.rs`.

### Property tests (proptest)

`mod props` exists in: `agents`, `containers`, `helpers`, `host`, `models`,
`procs`, `project`, `sessions`, `table`, `usage`, `waiting`. The recurring
properties are "never panics on any input", round-trips for well-formed
input (`ps` lines, `docker top`, `pmset`, status files, PowerShell
encoding), structural invariants (`helpers::order` neither adds nor loses
sessions, `find_host` terminates on cyclic tables, table rows fit the width
when the minimum layout fits) and model-checking (`waiting`). Tests that
write files reduce their case counts (`src/project.rs:245`,
`src/usage.rs:764`).

### Integration tests (`tests/`)

| File | What it covers |
|---|---|
| `tests/cli.rs` | `--help`, `--version`, bad `--agent` and `--folder`, flag conflicts, `focus` errors, status-file trust rules, `--agent`, `--folder`, `--by-project`, footer counts, llama.cpp end to end, colour only in a pty, control-code defusing, uninstall, helper detection with a real process tree |
| `tests/json_contract.rs` | The `--json` field contract (section 3) |
| `tests/models.rs` | `models::find` through the library against a fake HTTP server |

How the harness works (`tests/common/mod.rs`):

- **Isolation.** Every run sets `CLAUDE_CONFIG_DIR` to a scene folder or an
  empty one under `CARGO_TARGET_TMPDIR`, and removes `NO_COLOR`
  (`tests/common/mod.rs:502-527`), so a developer's real `~/.claude` and
  environment never leak in.
- **Stand-ins.** Detection is by program name, so a script won't do (it
  would appear as `sh`). On unix the harness compiles
  `int main(void){sleep(120);}` with `cc` once per test binary and copies
  it under each tool's name; without `cc` it falls back to `/bin/sleep`
  (which macOS refuses to run when copied, so those tests skip there). On
  Windows it copies `PING.EXE -n 120 127.0.0.1`
  (`tests/common/mod.rs:133-196`). Every stand-in is a `Drop` guard that
  kills and reaps it, and it exits by itself after two minutes anyway.
- **Helper tree.** `start_pair` compiles a second program that forks and
  `execv`s a child stand-in and exits when its parent goes
  (`tests/common/mod.rs:248-333`); unix only.
- **Polling, not sleeping.** `json_until` and `table_until` re-run the
  binary until a predicate passes or `PATIENCE` (30 s) elapses
  (`tests/common/mod.rs:424-459`). `finish` kills a run after 60 s so a hang
  fails rather than freezes (`:531-567`).
- **Coexisting with real sessions.** Assertions find stand-ins by pid;
  tests needing exact counts use tools nobody runs (Crush, opencode), one
  tool per test so parallel tests don't pollute each other
  (`tests/cli.rs:312-314`, `:392-395`).
- **Platform skips.** The llama.cpp CLI test needs a stand-in that ignores
  `--port`, so it skips with `sleep`/`ping` (`tests/cli.rs:442-445`); the
  colour test needs `script(1)` (`tests/cli.rs:476-524`); the helper test
  is `cfg(unix)` (`tests/cli.rs:640`).

### Known flaky areas and mitigations

| Symptom | Cause | Mitigation |
|---|---|---|
| `ETXTBSY` ("Text file busy") on Linux when starting a just-copied stand-in | another test's `fork` briefly holds the new file's write fd | retry up to 50 times, 20 ms apart (`tests/common/mod.rs:215-236`, `:307-325`); the C launcher retries `execv` the same way (`:266`) |
| A stand-in exits immediately | OS refuses renamed system binaries | 100 ms liveness check, then skip (`tests/common/mod.rs:238-244`) |
| A fresh process's cwd occasionally unreadable | race with process start | poll until cwd is non-empty (`tests/cli.rs:331-335`, `:350-355`) |
| Temp folders not deleted on Windows | file locks linger after kill | `TempDir::drop` retries 20 times (`tests/common/mod.rs:87-98`) |
| HTTP reply lost on Windows | server closed with unread request bytes, causing RST | fake servers read the whole request first (`tests/common/mod.rs:707-714`); client sends in one write (`src/models.rs:211-217`) |

### Smoke tests

`scripts/smoke-test.sh` (macOS, Linux) and `scripts/smoke-test.ps1`
(Windows) run against a release build in CI
(`.github/workflows/ci.yml:93-100`): stand-in `claude` and `codex`, status
files including a stale one, `--json`, table, `--agent`, `doctor` and
`doctor --redact`, and uninstall on a copy. The PowerShell twin also checks
the tray app, folder and Start menu shortcut handling.

### Coverage

A separate `coverage` job runs `cargo llvm-cov` on Linux and writes a
summary to the run page. It has `continue-on-error: true` and no threshold
(`.github/workflows/ci.yml:200-228`).

### Running each layer

```sh
cargo test --locked                         # everything
cargo test --lib --bins tests::             # unit tests only
cargo test --lib props::                    # property tests only
cargo test --test cli                       # one integration file
cargo test --locked --features menubar      # adds the menu binary's tests (settings)
sh scripts/smoke-test.sh target/release/flockbar
cargo llvm-cov --summary-only               # coverage (needs llvm-tools-preview)
```

---

## 9. Build, CI and release

### Crate layout and features

- `[lib]` plus two `[[bin]]` targets; `default-run = "flockbar"`
  (`Cargo.toml:7`, `:15-31`).
- `flockbar-menu` has `required-features = ["menubar"]`. The `menubar`
  feature enables `tray-icon`, `tao` and the macOS-only objc2 crates
  (`Cargo.toml:60-70`). Non-feature builds never pull GUI dependencies.
- Target-specific dependencies: `enable-ansi-support` on Windows; the objc2
  family on macOS, all optional (`Cargo.toml:48-58`).
- `sysinfo` with `default-features = false, features = ["system"]`
  (`Cargo.toml:38`); proptest with only `std` (`Cargo.toml:74`).
- Release profile: `strip`, `lto`, `codegen-units = 1` (`Cargo.toml:43-46`).
- MSRV is `rust-version = "1.95"` (`Cargo.toml:5`).
- The CLI's version is `option_env!("FLOCKBAR_VERSION")` at compile time,
  else `CARGO_PKG_VERSION` (`src/main.rs:60-63`). Release jobs set it.

### CI (`.github/workflows/ci.yml`)

Matrix: `ubuntu-latest`, `ubuntu-24.04-arm`, `macos-latest`,
`windows-latest`, `fail-fast: false` (`:55-59`).

| Step | Runs on | PR? | Lines |
|---|---|---|---|
| `cargo fmt --check`, `clippy --all-targets -D warnings`, `cargo test --locked`, release build | all | yes | `:81-91` |
| Smoke test (`.sh` / `.ps1`) | all | yes | `:93-100` |
| ShellCheck, `cargo audit`, actionlint | ubuntu-latest | yes | `:102-116` |
| PSScriptAnalyzer | Windows | yes | `:118-126` |
| Static musl build | Linux | main only | `:131-137` |
| Linux tray: clippy, test, build with `menubar` | ubuntu-latest | yes | `:143-149` |
| Intel Mac build | macOS | main only | `:151-155` |
| Menu bar clippy and tests | macOS | yes | `:157-161` |
| Universal `.app` and `.dmg`, uploaded as an artefact | macOS | main only | `:163-176` |
| Windows tray clippy, test, build | Windows | yes | `:178-183` |
| ARM Windows CLI and tray | Windows | main only | `:185-190` |
| Coverage (non-blocking) | ubuntu-latest | yes | `:200-228` |

PRs that touch only Markdown, `docs/`, `site/`, `LICENSE` or GitHub
templates skip CI entirely (`:34-42`); newer pushes cancel older runs
(`:49-51`). `Swatinem/rust-cache` is keyed per OS and only saved from main,
so PRs read main's cache but can't poison it (`:75-79`). All actions are
pinned by commit SHA.

### Release pipeline (`.github/workflows/release.yml`)

Job names are cited rather than line numbers.

- **Triggers.** A weekly schedule on Monday at 9am Queensland time
  (`0 23 * * 0` UTC; Queensland is UTC+10 all year, so it never shifts
  with daylight saving), with retries at 1pm and 5pm Queensland time
  (`0 3 * * 1`, `0 7 * * 1`) so a week isn't skipped if CI on main was
  still running or briefly red; plus `workflow_dispatch` for urgent fixes.
  Releases are only ever cut from `main` (the `plan` job is guarded on
  `github.ref == 'refs/heads/main'`), and every job checks out
  `github.sha`, the commit the run started from.
- **`plan` job.** Computes the next version with
  `scripts/next-version.sh <latest tag> <Cargo.toml version>`, then
  decides `release`:
  - false if HEAD already has a `v*` tag (this exact commit is already
    released);
  - false unless the `ci` workflow has a successful `push` run for exactly
    this SHA on main (queried with `gh api .../workflows/ci.yml/runs`);
  - for the 1pm and 5pm retries only, false if the latest release was
    published less than 12 hours ago, so a retry releases only when the
    9am run didn't, even if something merged in between;
  - for scheduled runs only, false if `git diff --name-only <latest> HEAD`
    contains only docs paths (`*.md`, `docs/`, `site/`, `LICENSE`,
    `dependabot.yml`, issue templates, `pages.yml`). A manual dispatch
    skips this check and releases whenever CI passed.

  Either way it writes the outcome (releasing, or the reason for skipping)
  to the run's summary page, so a skipped week is easy to spot.
- **`build` job.** Matrix of `aarch64-apple-darwin`, `x86_64-apple-darwin`,
  `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`,
  `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`. Unix targets ship
  `flockbar-<target>.tar.gz`; Windows ships a `.zip` with both `flockbar.exe`
  and `flockbar-menu.exe`. Each gets a `.sha256`.
- **`menubar` job.** `scripts/build-macos-app.sh --universal`, then
  `scripts/make-cask.sh` to write `flockbar.rb`.
- **`linux-tray` job.** Built on Ubuntu 22.04 (x86_64 and arm64) for an old
  glibc baseline, packaged with `assets/flockbar.desktop` and the icon.
- **`publish` job.** The only job with `contents: write`, and it runs no
  build code. It generates a signed build-provenance attestation for every
  `.tar.gz`, `.zip` and `.dmg` with `actions/attest-build-provenance`
  (verifiable with `gh attestation verify <file> --repo DCodeAus/flockbar`),
  then `gh release create v<version> --target <sha> --generate-notes`.
- **`homebrew` job.** If the `HOMEBREW_TAP_TOKEN` secret exists (a
  fine-grained token scoped to `DCodeAus/homebrew-tap` only), it PUTs
  `Casks/flockbar.rb` through the GitHub contents API, passing the
  existing blob SHA when updating. Without the secret it logs and succeeds.
  Users install from the tap with `brew trust --cask dcodeaus/tap/flockbar`
  then `brew install --cask dcodeaus/tap/flockbar`.
  Release builds never use the CI cache.

### Versioning

`scripts/next-version.sh` (`:26-47`): no tags, or Cargo.toml newer than the
latest tag, gives the Cargo.toml version; otherwise latest tag plus one
patch. Bump `version` in `Cargo.toml` to start a minor or major series. It
assumes plain `X.Y.Z` (see section 12).

### Artefacts and packaging

- `scripts/build-macos-app.sh` builds `flockbar-menu` and `flockbar`
  (per-arch then `lipo` for `--universal`, `:57-72`), assembles
  `Flockbar.app` with both binaries in `Contents/MacOS`, writes `Info.plist`
  (bundle id `io.github.dcodeaus.flockbar`, `LSUIElement`,
  `LSMinimumSystemVersion` 13.0, `NSAppleEventsUsageDescription`;
  `:91-111`), signs ad hoc and verifies (`:115-116`), and makes a UDZO
  `.dmg` with an `/Applications` symlink (`:120-126`).
- `scripts/make-cask.sh` writes a cask with the `.dmg` URL and SHA-256,
  `app "Flockbar.app"`, and
  `binary "#{appdir}/Flockbar.app/Contents/MacOS/flockbar"` (`:45`), so the
  Homebrew CLI is a symlink into the app bundle.

### Install scripts

- `install.sh` picks a target from `uname` (`:71-81`), downloads the tarball
  and `.sha256` from the latest or a pinned release, verifies with
  `sha256sum` or `shasum` (`:100-109`), installs to `~/.local/bin` (or
  `FLOCKBAR_DIR`). On a Linux desktop (or `--with-tray`) it also installs
  the tray app via copy-then-rename to survive a running copy, the
  launcher and the icon.
- `install.ps1` picks x64 or ARM64 from `OSArchitecture` (`:59-66`),
  verifies the hash (`:85-89`), stops only this folder's running tray app,
  installs both binaries to `%LOCALAPPDATA%\Programs\flockbar`,
  registers an HKCU Uninstall entry whose `UninstallString` is
  `flockbar.exe uninstall --yes`, adds a Start menu shortcut,
  updates user PATH, and starts the tray app.
- They are twins with `scripts/smoke-test.*`: change one, change the other.

---

## 10. How to...

### Add a new AI tool

1. Add an `Agent` row to `AGENTS` (`src/agents.rs:33-115`). Take names from
   the published package (`npm view <pkg> bin`, or the PyPI entry points).
   Prefer `packages`; use `programs` only for distinctive native binary
   names; use `scripts` only for names that are safe when run by an
   interpreter.
2. Add positive and look-alike cases to `src/agents.rs` tests. The property
   tests (`:297-349`) automatically cover the new row's programs and
   packages.
3. Update the `--agent` help text (`src/main.rs:105-106`), the README tool
   list and the module header in `src/main.rs:4-6`.
4. If the tool writes its own status files, that's a new data source:
   extend `sessions.rs` (or a sibling module) with the same size cap and
   ownership check, keep `src/lib.rs:136-142` the only place a file is
   attached, and update SECURITY.md and ADR 0002 if it reads anything new.

### Add a field to `--json`

1. Add the field to `Session` (`src/lib.rs:46-84`) with a doc comment.
2. Populate it in `snapshot` (`src/lib.rs:175-194`) and in
   `containers::to_session` (`src/containers.rs:143-169`).
3. Fix every test literal. `Session` has no `Default`, so the compiler will
   list them (`helpers.rs`, `focus.rs`, `waiting.rs`, `menu_layout.rs`,
   `table.rs`, `doctor.rs`, `tests/json_contract.rs`).
4. Add it to `FIELDS` in `tests/json_contract.rs:27-47` with its JSON
   types.
5. Never rename or remove; add a `CHANGELOG.md` line. If it must not be
   exported, mark it `#[serde(skip)]` and put it in `Host` instead.

### Add a menu item or setting

1. Add a `bool` to `Settings` and its default
   (`src/bin/menu/settings.rs:13-34`). `#[serde(default)]` keeps older files
   loading; extend the `older_files_still_load` test.
2. If it changes what the menu shows, add it to `menu_layout::Options`
   (`src/menu_layout.rs:28-33`) and `Settings::menu_options`. Because
   `shape()` includes `{:?}` of the options (`:103-107`), toggling it forces
   a rebuild automatically. Test the layout in `menu_layout.rs`.
3. Add a `CheckMenuItem::with_id("<id>", ...)` to the Settings submenu in
   `view::build_menu` (`src/bin/menu/view.rs:93-132`), store it in `Shown` if you need to
   update its tick later.
4. Handle `"<id>"` in the `AppEvent::Menu` match in `src/bin/menu/main.rs`: flip,
   `settings::save`, update the item, and set `shown = None` (or call
   `view::update` directly) if the layout changed.
5. `doctor` prints every boolean in `settings.json` automatically
   (`src/doctor.rs:404-416`). Update SECURITY.md's list of settings.

### Add a platform-specific feature safely

- Keep decision logic pure and OS-parameterised so every OS's behaviour is
  testable on any runner. Patterns to copy: `focus::likely(s, os)`
  (`src/focus.rs:71`), `desktop_entry.rs` (built everywhere, no I/O in the
  logic), `uninstall::tray_leftovers`, and the
  `other` notifier compiled on all OSes with `allow(dead_code)`
  (`mod other` in `src/bin/menu/notify.rs`).
- Run tools through `procs::system_tool`/`run`; if a PATH fallback would be
  unsafe, require an absolute path as the Linux `Notifier::start` in
  `notify.rs` does. Pass argv,
  never a shell. For PowerShell, put values in environment variables and
  prefer `-EncodedCommand` for anything multi-line. Add `CREATE_NO_WINDOW`
  for anything the tray app spawns.
- Anything blocking goes off the event loop (see how `main.rs` runs
  `focus::focus` on a thread) and
  needs a timeout if it talks to another process (see `containers.rs`).
- Write files atomically (temp then rename), as `settings::save` and
  `login::autostart_set` do.
- If it's `unsafe`, keep it in `src/bin/menu/`, add a `// SAFETY:` comment,
  and add it to the table in section 5.
- Teach `doctor` to report it, and update SECURITY.md if it reads, runs or
  writes something new.

### Debug detection

- `flockbar doctor` (add `--redact` for sharing) explains each status file's
  fate (`FileState`, `src/doctor.rs:333-365`), each session's host label and
  predicted focus result, machine readings, tmux, Docker and model servers,
  and the tray app's install, autostart, settings and lock.
- `flockbar --json` shows exactly what the library produced, including
  `parent_pid`, `project_dir` and unsanitised names.
- `flockbar --agent <id>` narrows the table; helper linking is computed
  before the filter, so `parent_pid` is unchanged.
- Environment variables that change behaviour at run time:
  `CLAUDE_CONFIG_DIR` (status-file location, `src/sessions.rs:78`),
  `NO_COLOR` (`src/main.rs:160`, `:177`), `HOME`/`USERPROFILE`
  (`src/sessions.rs:86-91`), and on Linux `XDG_CONFIG_HOME`/`XDG_DATA_HOME`
  (`src/desktop_entry.rs:161-177`). There is no runtime `FLOCKBAR_*`
  variable. `FLOCKBAR_VERSION` is read at compile time only, and
  `FLOCKBAR_DIR`/`FLOCKBAR_VERSION` are inputs to the install scripts.
- To reproduce by hand, do what the tests do: copy any long-running binary
  to a file named `claude`, start it, and write
  `<pid>.json` with a correct `startedAt` into a throwaway
  `CLAUDE_CONFIG_DIR`.
- Menu app logs go to stderr: Console.app on macOS (search "Flockbar"),
  the terminal on Linux if started from one.

---

## 11. Flockbar in the terms of *Designing Data-Intensive Applications*

Martin Kleppmann's book (DDIA) gives a vocabulary for judging any system
that handles data. Flockbar is tiny by the book's standards, but most of its
design choices map onto the book's ideas. This section names them and points
at the code, so you can read a chapter and then see the idea in a codebase.
The wording is a paraphrase, not the book's.

### 11.1 What kind of system this is

Flockbar is a local, single-machine, read-only monitor. Its "database" is
the operating system's process table plus a folder of status files written
by another program. It never writes to either. It keeps no records of its
own apart from `settings.json` (three booleans) and a lock file.

That rules out much of the book:

| DDIA topic | Applies? | Why |
|---|---|---|
| Replication, partitioning | No | One machine, one copy of the data, owned by the OS |
| Transactions, isolation | No | Flockbar never writes the data it reads, so there are no conflicting writes to order |
| Consensus, leader election | No | No second node to agree with; the single-instance lock is the nearest thing |
| Storage engines, indexes | Barely | Two `HashMap`s built per refresh (`children`, `by_pid` in `snapshot`) are the only indexes |
| Reliability, scalability, maintainability | Yes | Sections 11.2 to 11.4 |
| Encoding and schema evolution | Yes | `--json` output, status-file input, `settings.json` |
| Derived data | Yes | Every snapshot is a view derived from OS state |
| Unreliable clocks and networks | Yes, in miniature | Wall-clock comparisons, loopback HTTP, Docker calls |

### 11.2 Reliability

The book separates a **fault** (one part misbehaving) from a **failure**
(the whole system stops giving the user what they need), and argues for
designs that tolerate faults so they don't become failures. Flockbar's
faults come almost entirely from outside input: other programs' files,
process listings that change while being read, and local servers that may
be slow or hostile.

**A derived view, rebuilt from scratch.** `flockbar::snapshot`
(`src/lib.rs`) reads the process table once and builds every `Session`
afresh. In DDIA's terms the snapshot is derived data: the OS is the system
of record, and Flockbar's output is a view that can always be thrown away
and recomputed. Nothing is cached between snapshots except the `Sampler`
(CPU deltas, `src/usage.rs`) and the Docker back-off timer
(`STUCK_UNTIL` in `src/containers.rs`). So there is no state to corrupt: a
bad refresh is replaced by the next one 3 s later (`REFRESH` in
`src/bin/menu/main.rs`). The one file Flockbar writes, `settings.json`, is
written to a temporary file and renamed (`settings::save`), so a crash
mid-write leaves the old file intact.

**Treating outside input as faulty.** `sessions::read_all` caps each
status file at `MAX_FILE_BYTES` (1 MiB) before reading, opens only files
named `<number>.json`, and drops anything that doesn't parse. A
half-written file therefore disappears for one refresh rather than
breaking it. That session then shows status `"?"`, and
`waiting::Watcher::update` deliberately keeps its previous state for any
status other than `"busy"` or `"idle"`, so one bad read can't lose a long
turn or fire a false notification (section 6).

**Identity is harder than it looks.** Process ids are reused, which is a
small version of the book's warning that names and identifiers need care
in a distributed system. Flockbar defends in three places:

- `sessions::belongs_to` accepts a status file only if its recorded start
  time is within 120 s of the start time implied by the process's age.
- `host::find_host` and `helpers::find_parents` stop walking up the parent
  chain when a "parent" started after the process below it
  (`q.elapsed < ...`). Elapsed time is whole seconds, so a parent and child
  started in the same second compare equal and pass. `find_parents` checks
  every step; `find_host` compares only against the session, a gap listed
  in [section 12](#12-known-limitations-and-refactor-candidates).
- `waiting::Watcher` keys sessions by Claude's `session_id` where known
  (`key` in `src/waiting.rs`), so a reused pid is a new session.

**Timeouts as the "unreliable network" lesson.** The book's point is that
you can't tell a slow peer from a dead one, so every remote call needs a
deadline and a plan for when it passes. Flockbar applies this to two
local peers:

- `models::get` (`src/models.rs`) connects only to `127.0.0.1` with a
  300 ms connect timeout and 500 ms write timeout, then reads against one
  total deadline of 2 s, recomputing the remaining time on each read so a
  server that drips one byte at a time can't stretch it. Replies over
  8 MiB or without a `200` status are rejected, and the server is still
  listed with a note.
- `containers::sessions` shares one 1.5 s budget (`BUDGET`) across every
  `docker` call, kills a call that overruns (`run_checked`), and after a
  timeout skips Docker for 60 s (`BACK_OFF`). That is timeout plus
  back-off, so a hung Docker daemon degrades one feature instead of
  slowing every refresh.

**Unreliable clocks.** The book distinguishes time-of-day clocks (which
can jump) from monotonic clocks (which only move forward). Flockbar uses
both, on purpose:

- `waiting::Watcher` measures "busy for at least 20 s" with seconds from
  an `Instant` taken at app start (`started` in `src/bin/menu/main.rs`),
  so a clock change or NTP correction can't trigger or suppress a
  notification.
- `sessions::belongs_to` has no choice but to compare wall clocks:
  `startedAt` was written by another process, and Flockbar computes
  `SystemTime::now()` minus the process's age. The 120 s window absorbs
  ordinary skew and `ps` rounding. A large clock jump between Claude Code
  starting and Flockbar reading could still defeat it; the cost is one
  status file wrongly trusted or ignored, not a crash.

**Other fault guards.** `flockbar uninstall` checks that each file,
autostart entry and shortcut points at this copy before removing it
(section 7, "Uninstall safety"). The tray app takes an OS file lock
(`single_instance` in `src/bin/menu/main.rs`) that the OS releases even on
a crash, so a stale lock can't stop the next launch.

### 11.3 Scalability

The book asks you to describe load with **load parameters** before
talking about scale. For Flockbar they are:

- **N**, processes on the machine (hundreds to a few thousand);
- **S**, AI sessions found (usually under 20);
- **M**, local model servers (usually 0 to 2);
- the refresh interval: 3 s plus the time a snapshot takes, in the menu;
  once per run for the CLI.

Cost per refresh:

- one process listing (`sysctl` on macOS, `/proc` on Linux, `sysinfo` on
  Windows) and
  one `Sampler::sample`, both linear in N;
- building `children` and `by_pid` in `snapshot`, linear in N;
- per session, an ancestor walk capped at 64 hops (`find_host`,
  `find_parents`) and a subtree sum (`tree_pids` in `src/usage.rs`), so
  roughly S times a small constant plus each session's own subtree;
- per model server, up to two loopback HTTP requests, run one after
  another.

Nothing grows with history: memory is the current process table and the
current sessions, dropped at the end of each snapshot. Linear work over a
few thousand short records is small next to the 3 s interval, which is why
N isn't the limit. In practice the refresh time is dominated by waiting
on I/O (Docker and model servers) rather than by N; serial model-server
queries and Windows' two process scans are both listed in
[section 12](#12-known-limitations-and-refactor-candidates).

The real limit is human. A menu of more than a few dozen sessions stops
being readable long before the code slows down. The layout already
handles that: `menu_layout::layout` groups sessions by project
(`project::group`) and, by default, puts full lines, machine readings and
model servers in a Details submenu, leaving one short line per session.

If the load parameters ever changed by orders of magnitude, the book's
trade-offs would apply. Incremental updates (diffing the process table
instead of rebuilding) would cut CPU but bring back state that can drift
from the truth. Event-driven process notifications from the OS would
remove polling but tie Flockbar to a different API on each platform.
Neither is planned; the full rebuild is what keeps 11.2 simple.

### 11.4 Maintainability

The book splits maintainability into operability, simplicity and
evolvability.

**Operability** (easy to keep running):

- `flockbar doctor` (`doctor::gather`) explains why each status file was
  used or ignored, what each session's host and focus result would be, and
  the tray app's install and lock state; `--redact` makes it safe to share.
- Releases are automatic and weekly, cut only from `main` and only when CI
  passed for that exact commit, with a signed build-provenance attestation
  on every artefact (section 9).

**Simplicity** (keeping accidental complexity out):

- One library, two thin binaries; one entry point (`snapshot`) for both.
- Decisions are separate from side effects: `menu_layout.rs` is pure and
  tested on any OS, and `src/bin/menu/view.rs` only adapts its output to
  `tray-icon` (section 6). `focus::likely` and `desktop_entry.rs` follow
  the same pattern.
- Design decisions with lasting effect are written down in
  [docs/decisions](decisions/README.md) (Rust, no conversation content,
  local only).

**Evolvability** (easy to change). Chapter 4 of the book is about
changing data formats while old and new code keep working. Flockbar has
one format in each direction:

- **Output, `--json`.** Scripts read it, so it must stay backward
  compatible: new Flockbar output must still work with old scripts. The
  rule is "only add fields" (section 3), and `tests/json_contract.rs`
  pins the exact field set and types so any change is deliberate.
- **Input, status files.** Claude Code's format is someone else's and may
  change without notice. `sessions::SessionFile` makes every field
  optional and ignores unknown ones, so Flockbar keeps working with both
  older files (missing fields) and newer ones (extra fields).
- **Own file, `settings.json`.** `Settings` (`src/bin/menu/settings.rs`)
  is `#[serde(default)]`: a file from an older version, missing a newer
  setting, loads with that setting's default. An older Flockbar reading a
  newer file ignores the extra keys. The `older_files_still_load` test
  covers the first case.

### 11.5 Security as part of reliability

The book treats faults broadly, and a hostile input is just a fault with
intent behind it. Flockbar's trust boundary is every byte that comes from
another program; section 7 lists each one. In this section's terms:

- **Validate at the boundary.** Size caps, parsers that never panic
  (property tests), start-time checks.
- **Sanitise on the way out.** `text::safe_text` strips control and bidi
  characters before anything reaches a terminal, menu or notification.
- **No shell.** External programs are run with argument lists through
  `procs::system_tool` and `procs::run`; PowerShell values travel in
  environment variables.
- **Smallest network surface.** The only socket is `models::get`, fixed to
  `127.0.0.1`, with no telemetry or update check.
- **Being added:** Flockbar checks that the process listening on a model
  server's port is the server it found before trusting its answer.

### 11.6 Further reading

Chapter numbers are from the first edition; the titles are the better
guide if your copy differs.

- Ch. 1, *Reliable, Scalable, and Maintainable Applications*: sections
  11.2 to 11.4.
- Ch. 3, *Storage and Retrieval*: why Flockbar needs no storage engine.
- Ch. 4, *Encoding and Evolution*: `--json`, status files, `settings.json`.
- Ch. 8, *The Trouble with Distributed Systems*: timeouts, back-off and
  clocks in 11.2.
- Ch. 11, *Stream Processing*, and ch. 12, *The Future of Data Systems*:
  systems of record versus derived views, as in `snapshot`.

---

## 12. Known limitations and refactor candidates

User-facing limits are listed in
[How it works: Known limits](HOW-IT-WORKS.md#known-limits). These are the
engineering ones.

### Behaviour

- **`flockbar uninstall` and the app-bundle copy.**
  `uninstall::run` canonicalises `current_exe()`, so
  a Homebrew cask symlink or a `.dmg` install resolves to
  `/Applications/Flockbar.app/Contents/MacOS/flockbar`. `managed_elsewhere`
  has no case for that path (doctor's `install_method` does), so
  `uninstall --yes` deletes the CLI from inside the signed bundle and
  leaves the cask installed.
- **Model-server queries are serial and inside the snapshot.** Each server
  can cost up to about 2.8 s per endpoint (300 ms connect, 500 ms write,
  2 s read),
  LM Studio tries two endpoints and llama.cpp two ports
  (`src/models.rs:155-187`). That delays the CLI and the menu's refresh. A
  per-server cache or parallel queries would bound it.
- **Fixed ports** for Ollama (11434) and LM Studio (1234)
  (`src/models.rs:158`, `:162`, `:167`); `OLLAMA_HOST` and custom LM Studio
  ports aren't honoured.
- **"Refresh now" waits for the next refresh.** It only clears `shown` so
  the next scheduled update rebuilds the menu; the background thread has no
  wake-up channel.
- **Busy counts differ between the CLI and the menu.** The table footer and
  project headings count helpers (`table::render_with` and
  `table::project_heading`); the menu title and summary count top-level sessions only
  (`menu_layout::status_count`).
- **`find_host` checks start order only against the session**, while
  `find_parents` checks every step; a reused pid higher up the chain can
  still name the wrong app.
- **`system_tool` falls back to a PATH lookup**, which `run` then uses;
  `tmux` hits this on machines without it in a known folder.
- **Docker output over 4 MiB is cut off.** The reader thread stops at the
  cap and drops the pipe (`src/containers.rs:373-380`), so that call yields
  nothing (docker exits on the broken pipe) or a truncated list. There's no
  timeout or back-off in that case, and no sign of it in `doctor`.
- **Relative worktree pointers.** `project::worktree_main_repo` returns the
  `gitdir:` prefix as written (`src/project.rs:59-62`); git's relative
  worktree paths would give a relative project folder.
- **`doctor` reads the process table twice** (`src/doctor.rs:443` and again
  inside `snapshot` at `:447`), so status files are classified against a
  slightly different table than the sessions shown.
- **`next-version.sh` assumes `X.Y.Z`** (`scripts/next-version.sh:32-46`).
  A two-part Cargo version such as `0.2` is printed as is (not `0.2.0`), and
  a pre-release tag such as `v0.2.0-rc1` stops the script with "unbound
  variable".
- **`install.sh` copies the CLI in place**, which can fail with "Text file
  busy" on Linux if `flockbar --watch` is running; the tray app already
  uses copy-then-rename.

### Code health

- **Path logic is duplicated three times.** Settings and lock locations are
  computed in `settings::path`, `single_instance` (menu `main.rs`)
  and `doctor::settings_path`, with "must match" comments. Moving them into
  a small library module would remove the drift risk.
- **Stale references.** `src/doctor.rs:910` and `:1029` point at
  `src/bin/menu.rs`, which is now `src/bin/menu/settings.rs` and
  `src/bin/menu/login.rs`.
- **Misplaced doc comment.** `src/host.rs:166-171` documents
  `app_bundle_name` but sits on `app_bundle_path`.
- **`login.rs` re-implements the `reg.exe` path** (`src/bin/menu/login.rs:29-34`)
  instead of using `procs::system_tool("reg.exe")`.
- **BOM handling differs.** `settings::load` doesn't strip a UTF-8 BOM;
  `doctor::settings_switches` does, so doctor can report a file as valid
  that the app ignores.
- **No size caps** on `settings.json`, `.git` pointer files or `.desktop`
  files (`settings::load`, `project::worktree_main_repo`,
  `uninstall::tray_leftovers`), unlike status files.
- **`Session` has no `Default` or builder.** About ten full struct literals
  across tests must change for every new field.
- **No `#![forbid(unsafe_code)]`** on the library, though it has no `unsafe`;
  adding it would make that a guarantee.
- **Two `unsafe impl`s lack `SAFETY` comments** (`src/bin/menu/notify.rs:60`,
  `:62`), despite ADR 0001 saying each spot is commented.
- **Windows does two full process scans per snapshot**: `read_process_table`
  and `Sampler::refresh` each refresh all processes through separate
  `sysinfo::System` instances (`src/procs.rs:70-79`, `src/usage.rs:110-120`).
