# Flockbar architecture

This is the engineer's guide to the code: how the pieces fit, where each
decision lives, and what to watch out for when changing it. It assumes you
read Rust comfortably. For the plain-English tour (with "try it yourself"
commands), read [How it works](HOW-IT-WORKS.md) first; this guide doesn't
repeat it.

Code is cited by file and item name (`src/lib.rs`, `snapshot`;
`helpers::find_parents`), relative to the repository root, never by line
number, which drifts with every change. Search for the name, or use your
editor's "go to symbol".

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
`flockbar::snapshot` (`src/lib.rs`). A snapshot is a pure pull: read
the process table once, identify AI tools, attach Claude Code status files
that provably belong to the process, work out the hosting app, project and
helper relationships, add CPU and memory from a long-lived `Sampler`, then
append Docker sessions and local model servers. A one-off run keeps
nothing between snapshots. A program that refreshes over and over (the menu
bar app, `--watch`) holds a `Refresher`, which keeps the `Sampler` (CPU
deltas) and the slower readings for their schedule's interval
(`src/schedule.rs`, see section 6); sessions are always found afresh. The
Docker back-off timer is kept either way.
The CLI's `--folder` filter (`keep_within` in `src/main.rs`, using
`project::Within`) runs on the finished snapshot, so helper links and
footers are worked out the same way with or without it. The one thing
Flockbar records over time is the optional timeline (`src/timeline.rs`,
section 6), written by the menu bar app from successive snapshots.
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
    SNAP --> CLI["src/main.rs<br/>--folder filter, table::render / --json / --watch"]
    SNAP --> MENU["src/bin/menu<br/>waiting::Watcher, timeline::Timeline,<br/>menu_layout::layout, view::update"]
```

The same flow as text, with the code that does each step:

```
procs::read_process_table          src/procs.rs (macos::read, linux::read, read_with_ps; sysinfo on Windows)
  -> agents::identify               src/agents.rs
  -> sessions::read_all/belongs_to  src/sessions.rs
  -> helpers::find_parents          src/helpers.rs
  -> host::find_host, cwd_of, project::root
  -> usage::Sampler::tree_without   src/usage.rs
  -> containers::sessions           src/containers.rs
  -> helpers::order                 src/helpers.rs
  -> models::find, Sampler::machine src/models.rs, src/usage.rs
  -> table::render | menu_layout::layout
  -> src/main.rs | src/bin/menu/main.rs
```

---

## 2. Module map

### Library (`src/`)

| Module | Responsibility | Key items | Called by |
|---|---|---|---|
| `lib.rs` | `Session`, `Snapshot`, the pipeline | `Session`, `collect`, `collect_with`, `snapshot` | both binaries, `doctor` |
| `procs.rs` | Process table (the `ps` fallback, Windows); running external tools with a time limit | `Proc`, `read_process_table`, `read_with_ps`, `from_parts`, `could_be_parent`, `cwd_of`, `parse_etime`, `find_tool`, `system_tool`, `run`, `run_for`, `encode_powershell`, `fake` (test only) | everything that runs a tool |
| `procs/macos.rs` | Process table on macOS without `ps` | `read`, `parse_records` (module `kinfo` for offsets), `parse_procargs`, `wipe` | `procs::read_process_table` |
| `procs/linux.rs` | Process table on Linux from `/proc` | `read`, `parse_stat`, `Stat::has_exited`, `tty_name`, `join_cmdline` | `procs::read_process_table` |
| `agents.rs` | Which AI tools exist and how to spot them | `AGENTS`, `identify`, `by_id` | `lib.rs`, `containers.rs`, `doctor.rs`, `main.rs` (`--agent` parser) |
| `sessions.rs` | Claude Code status files | `SessionFile`, `MAX_FILE_BYTES`, `read_all`, `sessions_dir`, `home_dir`, `belongs_to` | `lib.rs`, `doctor.rs`, `table::tilde` |
| `host.rs` | Hosting app, tmux pane | `Host`, `find_host`, `tmux_panes`, `app_bundle_path`/`_name`, `is_app` | `lib.rs`, `helpers.rs`, `focus.rs`, `doctor.rs` |
| `project.rs` | Git repository per session; grouping; the `--folder` test | `root`, `name`, `group`, `Within` | `lib.rs`, `table.rs`, `menu_layout.rs`, `main.rs` |
| `helpers.rs` | Sessions started by sessions | `find_parents`, `order`, `depths`, `Tree`, `top_level`, `count`, `session_words` | `lib.rs`, renderers, `waiting.rs`, `timeline.rs`, `main.rs` (`focus`) |
| `usage.rs` | CPU, memory, GPU, battery, thermal | `Usage`, `Machine`, `Battery`, `Sampler`, `status_line` | `lib.rs`, `models.rs`, renderers |
| `models.rs` | Local model servers over loopback HTTP | `ModelServer`, `find`, `get`, `describe` | `lib.rs`, renderers, `doctor.rs` |
| `containers.rs` | Sessions inside Docker | `sessions`, `probe`, `run_checked` | `lib.rs`, `doctor.rs` |
| `focus.rs` | Bring a session's window forward | `focus`, `likely`, per-OS `platform_focus` | `main.rs`, menu `main.rs`, `doctor.rs` (`likely`) |
| `waiting.rs` | Busy-to-idle and entering-`waiting` detection for notifications | `Watcher`, `message` | menu `main.rs`, `notify.rs` |
| `menu_layout.rs` | Pure menu model | `Options`, `Line`, `Layout`, `layout`, `today_lines`, `title`, `busy_count`, `waiting_count`, `with_waiting`, `status_dot`, `WAITING`, `shape` | menu `view.rs`, `main.rs` |
| `timeline.rs` | The optional timeline: events, day files, summaries | `Event`, `Kind`, `Recorder`, `Timeline`, `parse_counting`, `summarise`, `prune`, `clear`, `dir` | menu `main.rs`, `main.rs` (`today`), `doctor.rs`, `uninstall.rs` |
| `table.rs` | CLI table | `render`, `render_by_project`, `model_lines`, `tilde`, `human_age` | `main.rs`, `waiting.rs`, `menu_layout.rs`, `doctor.rs` |
| `text.rs` | Control-character sanitising | `safe_text`, `strip_bom` | every renderer |
| `fuzzing.rs` | The "never crash" checks the fuzz targets and property tests share | one `pub fn` per target | `fuzz/fuzz_targets/*.rs`, its own `mod props` |
| `doctor.rs` | `flockbar doctor` report | `gather`, `render`, `Redactor`, `classify`, `install_method` | `main.rs` |
| `session_link.rs` | `flockbar:session/<pid>` links that make Windows notifications clickable | `APP_ID` (`DCodeAus.Flockbar`), `SCHEME`, `OPEN_FLAG`, `link`, `parse`, `from_args`, `reg_default_value`, `opens_this_copy` | menu `main.rs` (its `OPEN_FLAG` option), `notify.rs` |
| `desktop_entry.rs` | Freedesktop `.desktop` files | `exec_value`, `exec_program`, `autostart_entry`, `autostart_file` | menu `login.rs`; `uninstall.rs`; `doctor.rs` |
| `debug.rs` | Opt-in debug log | `log!`, `enabled`, `mode_from`, `redact_with` | `procs.rs`, `sessions.rs`, `containers.rs`, `lib.rs`, `timeline.rs`, `doctor.rs` |
| `paths.rs` | Where Flockbar's own files live on each system (settings, lock, timeline; XDG rules) | `Env`, `settings_file`, `lock_file`, `timeline_dir` and their pure `*_for(os, &Env)` forms, `config_home`, `data_home` | menu `settings.rs`, `main.rs`; `doctor.rs`; `timeline.rs`; `desktop_entry.rs` |

### CLI-only

| File | Responsibility |
|---|---|
| `src/main.rs` | clap definitions, `--folder` (`keep_within`), `--json`, one-shot table, `--watch` loop, `focus`, `today`, ANSI and width helpers |
| `src/uninstall.rs` | `flockbar uninstall`; a module of the binary, not the library (`src/main.rs`) |

### Menu bar / tray app (`src/bin/menu/`)

| File | Responsibility |
|---|---|
| `main.rs` | Single-instance lock, `tao` event loop, background snapshot thread (with a "Refresh now" channel), menu event dispatch, jump problems, the timeline recorder |
| `view.rs` | Turns a `menu_layout::Layout` into `tray_icon::menu` items; in-place text updates |
| `settings.rs` | `settings.json` load/save |
| `login.rs` | "Open at login" (SMAppService, `HKCU\...\Run`, XDG autostart) |
| `notify.rs` | Notifications (UserNotifications, PowerShell toast, `notify-send`); on Windows, clickable only if the `flockbar:` link registered in HKCU opens this same copy and the `DCodeAus.Flockbar` identity exists |
| `icon.rs` | The 36x36 RGBA icon drawn in code |

---

## 3. Core data model and the JSON contract

### `Session`

`Session` (`src/lib.rs`) is the one type every consumer uses. Fields
are plain owned values; "unknown" is an empty string or `"?"`, never an
`Option`, except `tty` and `parent_pid`. Notable details:

- `usage: usage::Usage` is `#[serde(flatten)]`, so
  `cpu_percent` and `memory_bytes` appear at the top level of each JSON
  object.
- `host: host::Host` is `#[serde(skip)]`. It carries
  focus-only details (app pid and exe, tmux target, container name and id;
  `src/host.rs`) and is deliberately not part of the contract.
- `status` is copied from the status file, or `"?"`.
  Only Claude Code writes status files, so every other tool is `"?"`.
- `cwd` prefers the status file and falls back to the OS
  (`procs::cwd_of`); `project_dir` and `project` derive from it via
  `project::root` and `project::name`, all in `snapshot`.
- Docker sessions are built separately in `containers::to_session`
  (`src/containers.rs`): `project` is the container name and
  `project_dir` is `docker:<name>`, `usage` is zero, `status` is `"?"`.

`Session` has no `Default`; every construction site is a full struct
literal. That matters when you add a field (see [section 10](#add-a-field-to---json)).

Related types:

| Type | Where | Notes |
|---|---|---|
| `procs::Proc` | `src/procs.rs` | One process: pid, ppid, tty, elapsed seconds, short name, full exe, full args |
| `sessions::SessionFile` | `src/sessions.rs` | All fields `Option`, camelCase, unknown fields ignored; each read on its own (`text`, `whole_number`), so a field of the wrong type is `None` rather than failing the file |
| `host::Host` | `src/host.rs` | Label plus focus details |
| `usage::Usage` / `Machine` / `Battery` | `src/usage.rs` | Serialisable, though `Machine` isn't in `--json` today |
| `models::ModelServer` / `LoadedModel` | `src/models.rs` | Serialisable, not in `--json` today |
| `Snapshot` | `src/lib.rs` | `sessions`, `models`, `machine` |

### What `--json` prints

`flockbar --json` serialises `collect(only)`, which is
`snapshot(...).sessions`, then applies `--folder` (`keep_within`). It is a
JSON array of sessions only; model servers and machine readings are not
included. Because `collect` builds a fresh `Sampler`, CPU figures in
`--json` cover the roughly 200 ms between the two samples in
`Sampler::sample` (`src/usage.rs`).

Text in `--json` is not passed through `safe_text`; serde_json escapes
control characters itself (see the header of `src/text.rs`). Consumers that print
fields to a terminal must sanitise them.

### The contract test and its rule

`tests/json_contract.rs` pins the exact key set and allowed JSON types
(`FIELDS`) and checks that `pid`,
`uptime_secs` and `memory_bytes` are non-negative integers. It
runs twice: against a hand-built `Session` with no processes, and against the real binary's output with a stand-in Claude
session, which also checks every real session on the machine.

The compatibility rule: **only add fields**. Renaming, removing or changing
a field's type breaks scripts built on `--json`. Adding one still fails the
test until `FIELDS` is updated, which is intentional: it forces the change to
be deliberate and recorded in `CHANGELOG.md`.

The output is a bare top-level array, so each session object is the only
place it can grow. Wrapping it in an envelope (`{"sessions": [...]}`) or
adding a format version would break every script, so it would need a new
flag rather than a change to `--json`.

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
  `login` from every terminal's chain. The `KERN_PROCARGS2` buffer is
  reused across processes and wiped (`wipe`) after each one, since it also
  holds the process's environment. `macos::tests::matches_ps` (ignored)
  compares the result with `ps` field by field.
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
- **Windows:** `sysinfo` with exe and cmd only (`read_process_table` in
  `src/procs.rs`);
  `.exe` is stripped from names (`strip_exe`) so tables are
  shared across platforms. `tty` is always `None`.
- **cwd** is fetched lazily per session (`procs::cwd_of`, called from
  `snapshot`) only when the status file doesn't supply it:
  `/proc/<pid>/cwd` on Linux, `lsof -a -p <pid> -d cwd -Fn` on macOS, a
  single-process `sysinfo` refresh on Windows.
- **Parent checks:** `procs::could_be_parent` is the one rule for "this
  process can be that one's parent": the parent must have started no later
  than the child, with one second of slack (`START_SLACK_SECS`) for
  whole-second rounding. `host::find_host` and `helpers::find_parents`
  both use it at every step.

### 4.2 Recognising AI tools (`agents.rs`)

Each `Agent` row in `AGENTS` has three match lists, tried in this order by
`identify`:

1. `programs`: exact, case-sensitive match on `Proc::name`. Case
   sensitivity is what keeps the desktop app `Claude` from matching CLI
   `claude`.
2. Only if the process is an interpreter (`node*`, `bun`, `deno`,
   `python*`; `is_interpreter`), the script it runs decides.
   `script_path` finds the first non-option argument after the interpreter
   (splitting with `words`, which follows Windows' quoting rules, so
   `C:\Program Files\nodejs\node.exe` and quoted script paths work). A
   `packages` entry inside that path wins; then `scripts`, matched against
   the script's basename without `.js/.mjs/.cjs/.ts/.py/.exe` (`stem`).
3. Only if neither matched, `packages` anywhere in the command line (for
   `node --require x .../cli.js` style starts). Paths are compared after
   normalising `\` to `/`. So a node process running Codex with a Claude
   Code folder elsewhere in its command line is Codex.

Ambiguous names (`amp`, `vibe`) are only matched by package or by
script-under-interpreter, never as a bare program (their `AGENTS` rows
and the tests below them).

### 4.3 npm launcher de-duplication

An npm-installed tool usually appears twice: a launcher and the real
program as its child, both identifying as the same agent. The first pass in
`snapshot` drops any process whose direct parent identifies as the same
agent, **unless it has its own status file**. The
exception is what lets a `claude -p` helper started directly by a Claude
session survive: it writes a status file, so it's a real session and is
later linked as a helper. `containers::agents_in` applies the same rule
inside containers, without the status-file
exception because container status files aren't visible.

### 4.4 Status files and pid reuse

`sessions::read_all` lists `$CLAUDE_CONFIG_DIR/sessions` or
`~/.claude/sessions` (`sessions_dir`). It opens only `<pid>.json` files
whose stem is all ASCII digits without a leading zero (so not `0042.json`
or `+42.json`; `doctor` uses the same rule), skips anything over
`MAX_FILE_BYTES` (1 MiB, checked from metadata before reading), strips a
UTF-8 BOM, and drops anything that isn't a JSON object. Each field is
read on its own, so one of the wrong type is `None` and the rest still
count. `.key` files are never opened.

A file is attached only if the process is identified as `claude` (in
`snapshot`) **and** `belongs_to` agrees: `startedAt / 1000` must be within 120 s of
`now - elapsed`. This defeats a stale file from a crashed session being
pinned on a new process that inherited its pid. A file with no `startedAt`
is trusted (older Claude Code versions). `doctor` replays the same rules
through `doctor::classify` to explain each
ignored file.

### 4.5 Host app and tmux

`host::find_host` first checks whether the session itself is a tmux
pane's process (`tmux new -s work claude`, no shell in between), then
walks parents from the session's ppid, up to 64 hops, stopping at pid 1.
At each step:

- a parent that started after the process below it
  (`procs::could_be_parent` fails) means the real parent exited and the
  pid was reused, so the walk stops;
- tmux panes (from one `tmux list-panes -a` call per snapshot,
  `tmux_panes`), `tmux*`, `screen` and `sshd*` are noted as "via"
  labels;
- the first process with a `.app/` in its exe path (outermost bundle,
  `app_bundle_name`) or a name in `KNOWN` is the
  app; its pid and exe are kept for focusing.

The label joins app and via parts with `" / "` (`describe`).
Renderers and `focus` split on `" / "` to get the app name, so that
separator is load-bearing.

### 4.6 Helper agents and the accounting rule

`helpers::find_parents` runs over **every** found session before the
`--agent` filter (in `snapshot`), so a Codex
helper of a Claude session is still a helper when only Codex is shown. For
each session it walks up the parent chain and records the nearest other
session, stopping at pid 1, at a loop, at 64 hops, at any step
where the parent started after the process below it
(`procs::could_be_parent`, as in `find_host`), or at a terminal/editor app (`host::is_app`), because an agent
launched in a new window is its own session. Background on what can't be
seen (in-process sub-agents, separate tmux panes) is in
[How it works: Helper agents](HOW-IT-WORKS.md#helper-agents).

**CPU and memory accounting.** Each row is its process subtree minus the
subtrees of helpers that are themselves shown:

```rust
// snapshot, src/lib.rs
let shown: HashSet<u32> = found.iter().map(|(p, _, _)| p.pid).collect();
usage: sampler.tree_without(p.pid, &children, &shown),
```

`tree_pids` (`src/usage.rs`) always includes the root pid even if
it's in `skip`, and guards against pid loops with a `seen` set. The result:
summing every row counts each process once, and a helper hidden by
`--agent` stays inside its parent's figure rather than vanishing.

After containers are appended, `helpers::order` re-orders depth-first so every helper follows its parent; anything left
over (a parent loop from pathological pid reuse) is appended rather than
lost. `depths`, `top_level` and `Tree` (a parent lookup built once, so
callers that ask for many sessions stay linear) treat a helper whose
parent isn't in the list as top-level. `count` and `session_words` give
the "5 sessions (2 helpers)" wording that the table footer, project
headings and menu all share.

### 4.7 Docker containers

On macOS and Windows container processes live in Docker's VM, invisible to
`ps`. `containers::sessions`:

- finds `docker` only at absolute paths: `procs::find_tool("docker")`,
  `~/.docker/bin/docker`, Docker.app's bundled CLI, or
  `%ProgramFiles%\Docker\Docker\resources\bin\docker.exe`
  (`docker_path`); otherwise returns nothing;
- runs `docker ps --no-trunc --format '{{json .}}'`, then per container
  `docker top <id> -eo pid,ppid,etime,args` with a fallback to plain
  `docker top`, then one `docker inspect` for the working
  directories of containers with sessions;
- shares one 1.5 s deadline (`BUDGET`) across all calls. Each call
  goes through `run_checked`, which drains stdout on a thread
  (capped at 4 MiB) and kills the child at the deadline. A timeout
  sets `STUCK_UNTIL` for 60 s (`BACK_OFF`) so a hung
  Docker can't slow every refresh;
- on Linux, container processes are also host processes, so
  `snapshot` drops a container session whose pid already identifies as the
  same agent on the host.

`parse_top` locates columns from the header
and requires the command column to be last, since commands contain spaces.

### 4.8 Local model servers

`models::find` classifies processes (`classify`): the main `LM Studio` /
`lm-studio` process or `llmster` (LM Studio's background server),
`ollama serve` (not `ollama run` or `ollama runner`), and `llama-server`.
A `llama-server` under Ollama or LM Studio is skipped
(`has_server_ancestor`). Usage is the full subtree
(`Sampler::tree`, not `tree_without`).

`ask` queries fixed ports for Ollama (11434, `/api/ps`) and LM Studio
(1234, `/api/v1/models`, then `/api/v0/models`), and for llama.cpp the
`--port`/`--port=` value from its command line (`flag_value`) or 9931
then 8080.

Before any request, `Ports::check` asks who is listening on the port
(`lsof -nP -iTCP:<port> -sTCP:LISTEN -t` on macOS, parsed by
`parse_lsof`; `/proc/net/tcp` and `/proc/<pid>/fd` socket inodes on Linux,
`parse_proc_net_tcp` and `decide_linux`; `netstat -ano` on Windows,
`parse_netstat`). `decide` allows the request only if every listener is in
the server's process tree; otherwise the note is "port held by another
program" (`HELD`), or "couldn't check who owns the port" (`UNCHECKED`) if
the owner can't be read. On Linux, a listener whose sockets can't be read
counts as the server's when it runs as the same other user as the server
(the Ollama-as-its-own-user case). For LM Studio, a port held by either
the app or `llmster` counts. The hand-rolled client `get`:

- connects only to `SocketAddr::from(([127, 0, 0, 1], port))`,
  with a 300 ms connect timeout and 500 ms write timeout;
- sends one `HTTP/1.0` request in a single write (no chunked replies to
  parse; a single write avoids a Windows reset when a small server closes
  early);
- reads until EOF with an 8 MiB cap and a 2 s overall deadline,
  recomputing the read timeout each iteration so a dripping server can't
  extend it;
- accepts only a `200` status line.

Parse failures become a `note` ("not answering", "server off", "needs an
API token", "unexpected reply"); the server is still listed.

---

## 5. Platform layers

### macOS

| Concern | Mechanism | Code |
|---|---|---|
| Processes | `sysctl` `KERN_PROC_ALL` and `KERN_PROCARGS2` (`/bin/ps` as a fallback) | `src/procs/macos.rs` |
| cwd fallback | `lsof -Fn` | `src/procs.rs` |
| GPU | `ioreg -r -d 1 -c IOAccelerator`, busiest `"Device Utilization %"` | `src/usage.rs` |
| Battery / thermal | `pmset -g batt`, `pmset -g therm` | `src/usage.rs` |
| Memory pressure | `sysctl -n kern.memorystatus_vm_pressure_level` | `src/usage.rs` |
| Focus | `osascript -e <fixed script> <argv>` for iTerm and Terminal (by tty) and Ghostty (by title, only if exactly one matches); else `open -a <bundle>` | `src/focus.rs` |
| Notifications | UserNotifications with a delegate for clicks | `src/bin/menu/notify.rs` |
| Open at login | `SMAppService::mainAppService()` | `src/bin/menu/login.rs` |
| No Dock icon | `ActivationPolicy::Accessory` at runtime, `LSUIElement` in the plist | `src/bin/menu/main.rs`, `scripts/build-macos-app.sh` |

AppleScript inputs (tty path, session name) are passed as `argv` items and
read with `item 1 of argv`, never interpolated (the `ITERM`, `TERMINAL`
and `GHOSTTY_*` scripts in `src/focus.rs`). If `osascript` exits with an
error (usually Automation permission denied), `osascript()` returns an
empty string and focus falls back to `open -a`; if it takes longer than
`OSASCRIPT_LIMIT` (30 s, to leave time for the permission prompt) it's
killed and the jump reports a timeout. Every other program focus runs
gets `TOOL_LIMIT` (5 s) through `run_limited`. Notifications require a
bundle identifier, so `Notifier::start` returns `None` outside
`Flockbar.app` and the menu says "not available in this build"
(`view::build_menu`).

#### Every `unsafe` in the codebase

Every `unsafe` block has a `// SAFETY:` comment directly above it. In the
library, it is confined to reading the process list; everything else in
`src/` is safe Rust. The rest is in the menu binary, behind
`cfg(target_os = "macos")`. The compiler holds this line:
`unsafe_code = "deny"` under `[lints.rust]` in `Cargo.toml` (every
program, test and benchmark in the package, the CLI included; `src/lib.rs`
and `src/bin/menu/main.rs` also say `#![deny(unsafe_code)]`), with
`#[allow(unsafe_code)]` (and a one-line reason) only on the functions in
`src/procs/macos.rs` that call the system (not its parsers, which are
fuzzed) and its layout test, the `sysconf` statement
in `src/procs/linux.rs`, `mod mac` in `src/bin/menu/notify.rs`, and
`status` and the macOS block of `set` in `src/bin/menu/login.rs`.

| Location | Kind | Safety argument (the `SAFETY:` comment) |
|---|---|---|
| `src/procs/macos.rs`, `all_records` | two `libc::sysctl` calls (`KERN_PROC_ALL`: size, then fill) | `mib` holds the names passed; the buffer is live and `len` is its length; no new value is set |
| `src/procs/macos.rs`, `command_line` and `arg_max` | `libc::sysctl` (`KERN_PROCARGS2`, `KERN_ARGMAX`) | the same |
| `src/procs/macos.rs`, `tty_name` | `devname_r` (declared in the file; libc doesn't) | `name` is a live buffer of the length passed; the result is NUL-terminated or null |
| `src/procs/macos.rs`, `program_path` | `libc::proc_pidpath` | `path` is a live, writable buffer of the length passed |
| `src/procs/macos.rs`, `wipe` | `std::ptr::write_volatile` | each `b` is a valid, exclusive reference to one byte; volatile so the wipe isn't optimised away |
| `src/procs/macos.rs`, tests | `std::mem::zeroed` and `proc_pidinfo` (offset check only) | plain-data struct; exact size passed |
| `src/procs/linux.rs`, `read` | `libc::sysconf(_SC_CLK_TCK)` | reads a system setting; no pointers |
| `src/bin/menu/notify.rs` | `#[unsafe(super(NSObject))]` in `define_class!` | NSObject has no subclassing requirements; the class has no ivars and no `Drop` |
| `src/bin/menu/notify.rs` | `unsafe impl NSObjectProtocol`, `unsafe impl UNUserNotificationCenterDelegate` | the protocol adds no requirements of its own; every delegate method is optional and the two implemented match Apple's signatures |
| `src/bin/menu/notify.rs` | `#[unsafe(method(...))]` (two) | selector strings and argument types match the Objective-C protocol |
| `src/bin/menu/notify.rs` | `unsafe { msg_send![super(this), init] }` | NSObject's `init` on a class with no fields |
| `src/bin/menu/notify.rs` | `unsafe { error.as_ref() }` (two callbacks) | macOS passes null or a valid `NSError` |
| `src/bin/menu/login.rs` | `SMAppService::mainAppService()` and its `status` / `register` / `unregister` calls | plain framework calls about the app's own login item, reporting failure as an `NSError` |

The objc2 delegate is retained in `Notifier` because macOS holds it weakly.
Notification ids are `session:<pid>:<counter>`;
the counter avoids macOS silently replacing a still-present notification
with the same id.

### Windows

| Concern | Mechanism | Code |
|---|---|---|
| Processes | `sysinfo` (exe, cmd) | `src/procs.rs` |
| cwd fallback | single-pid `sysinfo` refresh with cwd | `src/procs.rs` |
| Focus | `powershell.exe -NoProfile -NonInteractive -Command "<fixed script>"`, `AppActivate([int]$env:CS_PID)` | `src/focus.rs` |
| Toasts | `powershell.exe -EncodedCommand <fixed script>`, text in `FB_TITLE` / `FB_BODY`, on a helper thread through `procs::run_command_for` with `TOAST_LIMIT` (10 s) | `src/bin/menu/notify.rs` |
| Open at login | `reg.exe add/delete/query HKCU\...\CurrentVersion\Run /v Flockbar`, `reg.exe` found only through `procs::find_tool` (shown as unavailable without it), each call limited to `REG_LIMIT` (2 s) through `procs::run_status_for`; the `query` answer is cached until the box is toggled (`login::refresh`) | `src/bin/menu/login.rs` |
| Uninstall | detached `powershell.exe -EncodedCommand`, paths in `CS_PID` / `CS_EXE` / `CS_DIR` | Windows `remove` in `src/uninstall.rs` |
| No console | `windows_subsystem = "windows"` for the tray app; `CREATE_NO_WINDOW` (`0x0800_0000`) on spawned tools | `src/bin/menu/main.rs`, `src/containers.rs` |
| ANSI | `enable_ansi_support` before colour or redraw codes | `src/main.rs` |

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
`doctor::plain` does the same for display.

### Linux

| Concern | Mechanism | Code |
|---|---|---|
| Processes | `/proc/<pid>/stat`, `cmdline` and `exe` (`ps` as a fallback) | `src/procs/linux.rs`, `full_exe` in `src/procs.rs` |
| cwd fallback | `/proc/<pid>/cwd` | `src/procs.rs` |
| Battery | first `type=Battery` in `/sys/class/power_supply` without `scope=Device` | `src/usage.rs` |
| Tray | `tray-icon` (GTK 3 + libayatana-appindicator, loaded at runtime); panic caught into a readable message | `build_tray` in `src/bin/menu/main.rs` |
| Notifications | `notify-send --app-name=Flockbar --icon=flockbar -- <title> <body>` found by name in the system folders only, run on a helper thread through `procs::run_for` with `NOTIFY_LIMIT` (5 s), so it's reaped (no zombies) and killed if stuck | `mod other` in `src/bin/menu/notify.rs` |
| Open at login | `$XDG_CONFIG_HOME/autostart/flockbar.desktop`, written atomically | `src/bin/menu/login.rs`, `src/desktop_entry.rs` |
| Focus | X11 (`DISPLAY` set, not Wayland): `wmctrl -lp` to find a window owned by the terminal's pid (skipping sticky windows), then `wmctrl -ia`; else `xdotool search --pid` and `windowactivate`. Wayland (`XDG_SESSION_TYPE=wayland` or `WAYLAND_DISPLAY`): only the tmux step, with a note saying why | `src/focus.rs` |

On every OS, a session inside tmux first gets the tmux step in
`src/focus.rs`: `TmuxTarget::parse` checks the target (plain name, window
and pane numbers; passed as `=name:w.p` so tmux matches exactly),
`parse_tmux_clients` reads `tmux list-clients`, and if no attached client
shows that tmux session, the most recently active one is switched over
(`switch-client -c <tty>`). The client's terminal then stands in for the
session when finding the app to bring forward. The result says whether
the pane was selected and why the window wasn't raised; `flockbar focus`
exits 0 when the pane was selected, and the menu app turns any problem
into a `FocusProblem` event (section 6).

`desktop_entry.rs` implements both escaping layers of the Desktop Entry
`Exec=` key (`exec_value`) and its inverse (`exec_program`), and refuses
paths with control characters. `install.sh`
writes the launcher with a simpler quoting rule and skips it for folder
names that would need escaping.
`without_deleted_suffix` handles
`current_exe()` returning `... (deleted)` after an in-place upgrade.

### What has no automated coverage

CI compiles and unit-tests the menu binary on macOS, Windows and Linux
x86_64 (the "Menu bar app" and "tray app" steps in
`.github/workflows/ci.yml`), but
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
  is a different folder from `settings.json` (`%APPDATA%`). Every one of
  these locations comes from `src/paths.rs`.
- **Event loop.** `tao::EventLoop<AppEvent>`, with
  `AppEvent::{Menu, Update, NotificationClicked, FocusProblem}`. Menu
  clicks arrive on another thread and are forwarded through a proxy;
  notification clicks go through a `OnceLock<Mutex<EventLoopProxy>>`
  (`notify::set_proxy`).
- **Refresh thread.** One background thread owns a `Refresher`
  (`src/lib.rs`) for the app's lifetime, calls `refresher.snapshot(None)`,
  posts `Update`, then waits `REFRESH` (3 s) in `pause`, which returns
  early when "Refresh now" sends on the `refresh_now` channel (that also
  calls `take_all_next`, so every reading is taken again). The cadences
  come from `src/schedule.rs`: sessions (process table and status files)
  every refresh, 3 s in the menu and 2 s in `--watch`; machine readings
  (GPU, battery, heat, memory pressure) every 15 s, or 60 s while no AI
  session is running; Docker every 30 s; local model servers' CPU and
  memory every refresh, but their loaded models every 15 s, asked by
  `models::ask_all` (servers in parallel) on one background thread that
  the snapshot never waits for, so a new server shows "checking" until
  its answer arrives. In between, the last value is shown. A one-off run
  (`flockbar`, `--json`, `doctor`) calls `snapshot` and takes every reading
  fresh. Because the Docker list is kept for up to 30 s, a container
  session can linger that long after its container stops on macOS and
  Windows; on Linux, where its pid is in the host's process table, a kept
  session whose process has gone is dropped at the next refresh
  (`still_running`). `Instant` doesn't advance while a Mac sleeps, so
  `Refresher::snapshot` also compares wall-clock time with the last
  snapshot and, after a gap of more than 30 s (`schedule::woke_up`), makes
  every reading due again. The effective
  cadence is 3 s plus snapshot time, which is now mostly the process
  table, plus a Docker or machine reading when one is due. The thread
  exits when `send_event` fails after the loop ends.
- **Tray creation** waits for `StartCause::Init`:
  macOS uses a template (monochrome) icon, others a coloured one.
- **Focus** runs on a short-lived thread so AppleScript/PowerShell can't
  block the loop. If the jump fails or only partly works, the thread posts
  `FocusProblem(title, why)`: a notification when notifications are on
  (not repeated within `SAME_NOTE_GAP`), otherwise a disabled note at the
  top of the menu for `NOTE_SHOWN` (60 s, `live_note`).

### Pure layout vs view

`menu_layout.rs` is the testable half: given sessions, servers, an optional
`Machine` and `Options`, `layout` returns groups of
`Line { key, text, jump }`. All outside text is sanitised in one pass at
the end. Helpers are indented and their `jump` is the top-level session's
pid; container sessions have no `jump`. `today_lines` turns the timeline's
summaries into the Today submenu's lines (at most `TODAY_MAX`).

`Layout::shape` is an unambiguous encoding of the options, the line keys
and jump targets, but not the text (each part is length-prefixed, so a
folder name containing `,`, `|`, `#` or `>` can't make two different menus
look the same). `view::update` compares shapes: if equal, it calls
`set_text` on each kept `MenuItem` in `Layout::lines()` order; otherwise it
rebuilds the whole menu and calls `set_menu`. Rebuilding while the menu is
open would close it, so this is what keeps the menu usable during
refreshes. `Shown` holds the item handles.

Item ids (`view::build_menu`): session lines get `session:<pid>`; greyed
lines have auto ids and are disabled. Settings items use fixed ids
`notify`, `login`, `cpu_gpu`, `details`, `timeline` and `timeline_clear`;
plus `refresh` and `quit`. The `AppEvent::Menu` match in `main.rs`
dispatches on them.

### Settings

`Settings` (`src/bin/menu/settings.rs`) has four booleans; defaults are
notifications on, CPU/GPU in title on, details off, timeline off. `parse`
reads each key on its own: a missing key or one that isn't `true`/`false`
gets its default and the others are kept; text that isn't a JSON object
gives the defaults; a UTF-8 BOM is skipped (`text::strip_bom`, as
`doctor` does). `save` writes `settings.json.tmp`, flushes it
(`write_synced`), renames it over the old file and flushes the folder
(`sync_folder`, Unix). `menu_options` maps it to `menu_layout::Options`.
The CPU/GPU item is omitted on Windows, where nothing can be shown beside
a tray icon.

### The optional timeline

Off unless `Settings::timeline` is ticked (ADR 0004). The event loop owns
a `timeline::Timeline` (started by `start_timeline`), which wraps a
`Recorder`: on each `Update`, `Recorder::observe` compares the sessions
with the last ones and returns `Event`s only for changes (`Kind`:
`Started`, `Busy`, `Idle`, `Waiting`, `Ended`, plus `AppStart` when recording begins
and `Full` when the day's file reaches its cap). Stopping (the app quits or
the setting is unticked) records `Ended` for every open session
(`Recorder::stop`). Each event is one JSON line
appended to that local day's file (`YYYY-MM-DD.jsonl`, `Day::file_name`)
in a single write (`append`), so a crash leaves at most one broken last
line. Text fields are cut to `MAX_FIELD` characters, which keeps every line
under `MAX_LINE` bytes, so the size check in `append` can stop a day's file
at `DAY_CAP` (2 MiB) without ever passing it. Helpers aren't recorded.

Reading is `parse_counting`, which skips broken lines and kinds it
doesn't know (a newer version's) and counts them (`Skipped`, shown by
`doctor`). `summarise` folds a day's events into a `Summary` per session
(busy time, waiting time, turns, first and last seen; `Waiting` time
always counts as waiting, and `Busy` after `Waiting` is the same turn);
open sessions count
up to now if the app is running (`app_running` checks its lock), or to
their last event if not; a clock that jumps back adds nothing. The day is
the computer's local day, through `jiff` (`local_day`). `tidy_timeline`
in the menu's `main.rs` calls `prune` once a day to delete files older
than `KEEP_DAYS` (14); `clear` deletes only files whose names parse as a
day, then the folder if empty. On Unix the folder is created 0700
(`ensure_dir`) and each file 0600 (`append`). `flockbar today` in `src/main.rs` only
reads.

### The waiting-notification state machine

`waiting::Watcher` (`src/waiting.rs`) keeps
`busy_since: HashMap<String, u64>` and `told_waiting: HashSet<String>`,
both keyed by Claude's `session_id`, or
`pid:<n>` if absent (`key`), so a reused pid with a new session
id is a new session. Time is `Instant`-based seconds since app start
(`started` in `src/bin/menu/main.rs`), so wall-clock jumps don't matter.

Per `update(sessions, now)`:

| Observed | Action |
|---|---|
| depth > 0 (a shown helper) | remove any `busy_since` and `told_waiting` entry and skip |
| `"waiting"` (`menu_layout::WAITING`) | notify if not in `told_waiting`, then add it; `busy_since` kept (the turn goes on) |
| `"busy"` | remove from `told_waiting`; insert `now` in `busy_since` if absent |
| `"idle"` | remove from `told_waiting`; remove `busy_since` entry; notify if `now - since >= min_busy_secs` |
| anything else (`"?"`, mid-write) | keep state |
| session gone | entries dropped by `retain` |

The threshold is `WAITING_MIN_BUSY_SECS = 20` (menu `main.rs`).
Notifications only fire if the setting is on and a `Notifier` started.
A property test in `waiting::props` checks the watcher against a reference
model over random histories.

---

## 7. Security model

The policy is stated in [SECURITY.md](../SECURITY.md) and ADRs
[0002](decisions/0002-no-conversation-content.md) and
[0003](decisions/0003-local-only.md). This section maps it to code.

### Untrusted inputs

| Input | Controlled by | Where it's parsed | Guards |
|---|---|---|---|
| Process list (`sysctl` buffers, `/proc` files, `ps` / `sysinfo` output), process names, args | any local process | `procs.rs`, `procs/macos.rs`, `procs/linux.rs` | never panics (property tests); args never printed |
| Status files | Claude Code, or anything that can write to `~/.claude/sessions` | `sessions.rs` | 1 MiB cap before read, canonical numeric stem (`pid_from_stem`), all-optional fields each read leniently, start-time check |
| Timeline files | Flockbar itself, or anything that can write to its folder | `timeline.rs` | 0700 folder, 0600 files, at most `DAY_CAP + MAX_LINE` bytes read per day, unknown kinds and broken lines skipped and counted |
| `settings.json` | the user (or anything running as them) | menu `settings.rs`, `doctor.rs` | each key read on its own; only booleans used |
| `.git` files | project contents | `project.rs` | read only if `.git` is a file; no git invoked |
| HTTP replies | the process listening on the port | `models.rs` | asked only if the listener is the server (`Ports::check`); loopback only, timeouts, 8 MiB cap, 200 only |
| `lsof`, `netstat`, `/proc/net/tcp` output | system | `models.rs` | tolerant parsers with property tests; anything unreadable means "couldn't check", never "allowed" |
| `docker` output | container contents | `containers.rs` | 1.5 s budget, 4 MiB cap, header-driven parsing |
| `ioreg`, `pmset`, `sysctl`, `tmux` output | system / user | `usage.rs`, `host.rs`, `focus.rs` | tolerant parsers with property tests; tmux targets and client ttys validated (`TmuxTarget::parse`, `parse_tmux_clients`) before being passed back to tmux |
| `wmctrl` / `xdotool` output | the desktop | `focus.rs` | only numeric window ids and pids are used; the id is written out again from the number read |
| `.desktop` files (uninstall, doctor) | user | `desktop_entry.rs` | only the `Exec` key of `[Desktop Entry]` is used |

### Control-character sanitising

`text::safe_text` replaces C0 (including tab and newline), DEL, C1
(U+0080 to U+009F, which covers the single-byte CSI U+009B), and bidi
embeddings/overrides/isolates (U+202A to U+202E, U+2066 to U+2069) with
`?` (`is_unsafe`). It returns `Cow::Borrowed` when
nothing changes. It is applied at output boundaries, before Flockbar's own
colour codes are added:

| Output | Where |
|---|---|
| CLI table cells, footer, project headings, machine line | `src/table.rs` |
| Model server lines (CLI and menu) | `src/models.rs` |
| Every menu line, including Today lines | `src/menu_layout.rs` |
| "Couldn't jump" notes and notifications | `focus::problem_note` |
| `flockbar today` table | `src/main.rs` (`today`) |
| Tray tooltip | the `AppEvent::Update` handler in `src/bin/menu/main.rs` |
| Notification title and body | `src/waiting.rs` |
| `focus` messages | `src/main.rs` |
| `doctor` report (every title, line, extra and hint) | `src/doctor.rs` |
| `uninstall` messages | `src/uninstall.rs` |

`--json` (and `flockbar today --json`) are the exception by design.

### Running external programs

The rule (CONTRIBUTING, House rules) is: go through `procs::system_tool` /
`procs::run`, pass argv, never a shell. `find_tool` looks only in
`TOOL_DIRS` (`/bin`, `/usr/bin`, `/usr/sbin`, `/sbin`, then the Homebrew,
Linuxbrew and Snap folders) and refuses names containing `/`; on Windows
it builds `%SystemRoot%\System32\...` paths for `powershell.exe`,
`reg.exe` and `netstat.exe` and knows nothing else. PATH is never
searched. If a tool isn't found, `system_tool` returns `""`, so
`Command::new("")` fails like any missing program and the caller carries
on without it.

`run` gives each tool `RUN_LIMIT` (5 s) through `run_for`, which reads
stdout on a helper thread, kills the child at the deadline and stops
waiting for output `DRAIN_LIMIT` after it exits (in case something it
left running holds the pipe). The `ps` fallback uses `PS_LIMIT`.

Spawn sites that don't go through `run` still use full paths and argv.
`focus.rs` (`osascript`, `open`, tmux, wmctrl, xdotool, PowerShell,
through `run_limited`) and `containers.rs` (`docker`, through
`run_checked` with the shared budget) also have a time limit. `notify.rs`
(`notify-send` through `run_for`, the PowerShell toast through
`run_command_for`) runs them on a helper thread, never the event loop,
with a 5 s and 10 s limit; `login.rs` gives `reg.exe` 2 s through
`run_status_for` (it does run on the event loop). The
Windows `uninstall.rs` helper is deliberately detached: it waits for the
CLI to exit and then removes it.

### Network

The only sockets are in `models::get`, hard-wired to `127.0.0.1`, and
only for processes already classified as model servers whose port passed
`Ports::check`. There's no telemetry or update check
([ADR 0003](decisions/0003-local-only.md)).

### Never reading transcripts or keys

`sessions::read_all` filters on the `.json` extension and
`pid_from_stem` before opening anything, and `doctor::scan` does the
same. Nothing else reads under `~/.claude`.
[ADR 0002](decisions/0002-no-conversation-content.md) makes any change to
that a design decision, not a code review detail.

### Uninstall safety

- Refuses without a TTY unless `--yes` (`confirm`).
- Refuses a copy inside an app bundle (`.app/Contents/`, or a Caskroom
  path), and Homebrew, cargo and build-tree copies, with the right command
  (`managed_elsewhere`). It checks the canonical path, so the cask's
  `/opt/homebrew/bin/flockbar` link resolves into `Flockbar.app` and is
  refused too.
- The timeline's files go only when the tray app that records them goes
  too (`tidy_timeline`, Linux and Windows); otherwise it says where they
  are.
- Linux: removes the tray binary beside it, and the autostart file and
  launcher only if their `Exec` resolves (canonicalised) to that same
  `flockbar-menu`; the icon only if the launcher was ours
  (`tray_leftovers`).
- Windows: the detached helper waits for the CLI to exit, kills only the
  tray process whose path matches, removes the Start menu shortcut and Run
  value only if they point at this copy, removes the `flockbar:` link type
  and the `DCodeAus.Flockbar` identity only if the link opens this copy, removes the folder and PATH entry
  only if the folder is empty, and the Installed Apps entry only if its
  `InstallLocation` matches and the folder is gone
  (the `SCRIPT` in Windows `remove`).

---

## 8. Testing strategy

`cargo test --locked` runs unit, property and integration tests on every
OS. Anything that can't run on a machine skips itself with a `skipping:`
message and passes. The only `#[ignore]` tests are the two `matches_ps`
comparisons in `src/procs/macos.rs` and `src/procs/linux.rs`, which
compare the direct process listing with real `ps` output and time both
(run them with `cargo test --release --lib matches_ps -- --ignored
--nocapture`; see [PERFORMANCE.md](PERFORMANCE.md)).

### Unit tests

`#[cfg(test)] mod tests` at the bottom of each module, using literal tool
output (real `ps` lines, `docker top` tables, server replies) and
`procs::fake` to build process tables. Session
literals for tests live in several modules; `helpers::tests::session` is
`pub(crate)` and reused by `doctor.rs`.

### Property tests (proptest)

`mod props` exists in: `agents`, `containers`, `focus`, `fuzzing`,
`helpers`, `host`, `models`, `procs`, `procs::macos`, `procs::linux`,
`project`, `sessions`, `table`, `timeline`, `usage`, `waiting`. The recurring
properties are "never panics on any input", round-trips for well-formed
input (`ps` lines, `docker top`, `pmset`, status files, PowerShell
encoding), structural invariants (`helpers::order` neither adds nor loses
sessions, `find_host` terminates on cyclic tables, table rows fit the width
when the minimum layout fits, the linear `helpers::Tree` agrees with the
old per-session lookups) and model-checking (`waiting`). Tests that write
files reduce their case counts (`ProptestConfig::with_cases`).

### Fuzz tests (`fuzz/`)

`fuzz/` is a separate Cargo project (kept out of the main workspace and
build) with one target per kind of outside input in `fuzz/fuzz_targets/`:
`ps_output`, `status_file`, `model_replies`, `docker_output`, `git_file`,
`system_tools`, `text_sanitiser`, `mac_records`, `mac_procargs`,
`linux_proc`, `timeline_file` and `session_link` (the two `mac_` ones
check nothing off macOS, so fuzz.yml runs them in a macOS job). Each is a one-line call into
`src/fuzzing.rs`, which the main crate exposes only with the `fuzzing`
feature. The checks assert the same invariants as the property tests (no
panic, no control characters left by `safe_text`, percentages in 0 to 100),
and `fuzzing::props` runs them on random input in `cargo test`.
`.github/workflows/fuzz.yml` runs every target for 60 s each Monday on
nightly Rust and keeps any crash as a run artefact; seeds are
`fuzz/corpus/<target>/seed-*`. See CONTRIBUTING, "Fuzz testing".

### Integration tests (`tests/`)

| File | What it covers |
|---|---|
| `tests/cli.rs` | `--help`, `--version`, bad `--agent` and `--folder`, flag conflicts, `focus` errors, status-file trust rules, `--agent`, `--folder`, `--by-project`, footer counts, `today` with and without a timeline file, llama.cpp end to end, colour only in a pty, control-code defusing, uninstall, helper detection with a real process tree |
| `tests/json_contract.rs` | The `--json` field contract (section 3) |
| `tests/models.rs` | `models::find` through the library against a fake HTTP server |

How the harness works (`tests/common/mod.rs`):

- **Isolation.** Every run sets `CLAUDE_CONFIG_DIR` to a scene folder or an
  empty one under `CARGO_TARGET_TMPDIR`, and removes `NO_COLOR`, so a developer's real `~/.claude` and
  environment never leak in.
- **Stand-ins.** Detection is by program name, so a script won't do (it
  would appear as `sh`). On unix the harness compiles
  `int main(void){sleep(120);}` with `cc` once per test binary and copies
  it under each tool's name; without `cc` it falls back to `/bin/sleep`
  (which macOS refuses to run when copied, so those tests skip there). On
  Windows it copies `PING.EXE -n 120 127.0.0.1`. Every stand-in is a `Drop` guard that
  kills and reaps it, and it exits by itself after two minutes anyway.
- **Helper tree.** `start_pair` compiles a second program that forks and
  `execv`s a child stand-in and exits when its parent goes; unix only.
- **Polling, not sleeping.** `json_until` and `table_until` re-run the
  binary until a predicate passes or `PATIENCE` (30 s) elapses. `finish` kills a run after 60 s so a hang
  fails rather than freezes.
- **Coexisting with real sessions.** Assertions find stand-ins by pid,
  and counts include only the test's own stand-ins, so the tests pass with
  real sessions open (even when run from inside one).
- **Platform skips** (all in `tests/cli.rs`). The llama.cpp CLI test needs
  a stand-in that ignores `--port`, so it skips with `sleep`/`ping`; the
  colour test needs `script(1)`; the helper test is `cfg(unix)`.

### Known flaky areas and mitigations

| Symptom | Cause | Mitigation |
|---|---|---|
| `ETXTBSY` ("Text file busy") on Linux when starting a just-copied stand-in | another test's `fork` briefly holds the new file's write fd | retry up to 50 times, 20 ms apart (`tests/common/mod.rs`); the C launcher retries `execv` the same way |
| A stand-in exits immediately | OS refuses renamed system binaries | 100 ms liveness check, then skip (`tests/common/mod.rs`) |
| A fresh process's cwd occasionally unreadable | race with process start | poll until cwd is non-empty (`tests/cli.rs`) |
| Temp folders not deleted on Windows | file locks linger after kill | `TempDir::drop` retries 20 times (`tests/common/mod.rs`) |
| HTTP reply lost on Windows | server closed with unread request bytes, causing RST | fake servers read the whole request first (`tests/common/mod.rs`); client sends in one write (`models::get`) |

### Smoke tests

`scripts/smoke-test.sh` (macOS, Linux) and `scripts/smoke-test.ps1`
(Windows) run against a release build in CI (the "Smoke test" steps in
`.github/workflows/ci.yml`): stand-in `claude` and `codex`, status
files including a stale one, `--json`, table, `--agent`, `doctor` and
`doctor --redact`, and uninstall on a copy. The PowerShell twin also checks
the tray app, folder and Start menu shortcut handling.

### Coverage

A separate `coverage` job runs `cargo llvm-cov` on Linux and writes a
summary to the run page. It has `continue-on-error: true` (on the job and
each step, so "CI passed" never counts it as failed) and no threshold.

### Running each layer

```sh
cargo test --locked                         # everything
cargo test --lib --bins tests::             # unit tests only
cargo test --lib props::                    # property tests only
cargo test --test cli                       # one integration file
cargo test --locked --features menubar      # adds the menu binary's tests (settings, notes)
sh scripts/smoke-test.sh target/release/flockbar
cargo +nightly fuzz run ps_output           # one fuzz target (needs nightly and cargo-fuzz)
cargo llvm-cov --summary-only               # coverage (needs llvm-tools-preview)
```

---

## 9. Build, CI and release

### Crate layout and features

All in `Cargo.toml` unless noted:

- `[lib]` plus two `[[bin]]` targets; `default-run = "flockbar"`.
- `flockbar-menu` has `required-features = ["menubar"]`. The `menubar`
  feature enables `tray-icon`, `tao` and the macOS-only objc2 crates.
  Non-feature builds never pull GUI dependencies.
- The `fuzzing` feature only makes `src/fuzzing.rs` reachable from `fuzz/`;
  it adds nothing to the programs.
- Target-specific dependencies: `enable-ansi-support` on Windows; `libc` on
  Unix (for `src/procs/`); the objc2 family on macOS, all optional.
- `sysinfo` with `default-features = false, features = ["system"]`;
  `jiff` for the timeline's local day (with a bundled time zone database
  only on Windows); dev-dependencies `proptest` (only `std`) and `criterion`
  (only `cargo_bench_support`, for `benches/refresh.rs`).
- Release profile: `strip`, `lto`, `codegen-units = 1`.
- MSRV is `rust-version = "1.95"`.
- The CLI's version is `option_env!("FLOCKBAR_VERSION")` at compile time,
  else `CARGO_PKG_VERSION` (`VERSION` in `src/main.rs`). Release jobs set
  it.

### CI (`.github/workflows/ci.yml`)

Three jobs feed one result:

- **`changes`** decides whether code changed. On a pull request it runs
  `git diff --name-only BASE...HEAD` minus the documentation paths
  (`**/*.md`, `docs/**`, `site/**`, `LICENSE-MIT`, `LICENSE-APACHE`, the
  issue templates and the pull request template) and outputs `code=true|false`; pushes to main are
  always `true`.
- **`test`** (matrix `ubuntu-latest`, `ubuntu-24.04-arm`, `macos-15`,
  `windows-latest`, `fail-fast: false`) and **`coverage`** run only when
  `code == 'true'`.
- **`ci-ok`**, named **CI passed**, runs `if: always()` with
  `needs: [changes, test, coverage, docs]` and fails only if a needed job failed
  or was cancelled (skipped counts as passed). It is the single check
  branch protection requires, so jobs can change without touching the
  branch rules. A new job must be added to its `needs`.

`test` job steps, by name:

| Step | Runs on | PR? |
|---|---|---|
| Formatting, Lint (`clippy --all-targets -D warnings`) | all | yes |
| Benchmarks build (`cargo bench --no-run`) | ubuntu-latest | yes |
| Tests, Build (release), Smoke test (`.sh` / `.ps1`) | all | yes |
| Docs check (`scripts/check-docs.sh`) | ubuntu-latest | yes |
| ShellCheck, Release version rules (`scripts/test-next-version.sh`), Supply chain (`cargo deny check`, rules in `deny.toml`), actionlint | ubuntu-latest | yes |
| PSScriptAnalyzer | Windows | yes |
| Static Linux build (musl) | Linux | main only |
| Linux tray app: clippy, test, build with `menubar` | ubuntu-latest | yes |
| Intel Mac build | macOS | main only |
| Menu bar app: clippy and tests | macOS | yes |
| Universal `.app` and `.dmg`, kept as an artefact | macOS | main only |
| Windows tray app: clippy, test, build | Windows | yes |
| ARM Windows CLI and tray | Windows | main only |

`coverage` is non-blocking (`continue-on-error` on the job and each step).
Newer pushes to the same ref cancel older runs (`concurrency`).
`Swatinem/rust-cache` is keyed per OS and only saved from main, so PRs read
main's cache but can't poison it. All actions are pinned by commit SHA.

Other workflows: `fuzz.yml` (weekly, section 8), `pages.yml` (publishes
`site/` to GitHub Pages when it changes on main) and `scorecard.yml`
(OpenSSF Scorecard weekly and on pushes to main, results under Security ›
Code scanning).

### Release pipeline (`.github/workflows/release.yml`)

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
    contains only docs paths (`*.md`, `docs/`, `site/`, `LICENSE-*`,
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
- **`sbom` job.** `cargo cyclonedx --format json --all-features --target all`
  (pinned version, CycloneDX 1.5) with `Cargo.toml`'s version set to the
  release version in its own checkout and `SOURCE_DATE_EPOCH` set to the
  commit time, giving `flockbar-<version>.cdx.json`. It fails the release
  if the file is missing or names the wrong version.
- **`publish` job.** The only job with `contents: write`, and it runs no
  build code. It generates a signed build-provenance attestation for every
  `.tar.gz`, `.zip`, `.dmg` and `.cdx.json` with `actions/attest-build-provenance`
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

`scripts/next-version.sh`: no tags, or Cargo.toml newer than the latest
tag, gives the Cargo.toml version; otherwise latest tag plus one in the
last number. Bump `version` in `Cargo.toml` to start a minor or major
series (0.2.0 was started this way). Short versions are padded (`0.2` is
`0.2.0`), a pre-release (`1.0.0-rc.1`) sorts before its release and counts
up its last number (`1.0.0-rc.2`), and anything unreadable stops the
script rather than guessing. `scripts/test-next-version.sh` holds the
examples, and CI runs it.

### Artefacts and packaging

- `scripts/build-macos-app.sh` builds `flockbar-menu` and `flockbar`
  (per-arch then `lipo` for `--universal`), assembles
  `Flockbar.app` with both binaries in `Contents/MacOS`, writes `Info.plist`
  (bundle id `io.github.dcodeaus.flockbar`, `LSUIElement`,
  `LSMinimumSystemVersion` 13.0, `NSAppleEventsUsageDescription`), signs
  ad hoc and verifies, and makes a UDZO
  `.dmg` with an `/Applications` symlink.
- `scripts/make-cask.sh` writes a cask with the `.dmg` URL and SHA-256,
  `app "Flockbar.app"`, and
  `binary "#{appdir}/Flockbar.app/Contents/MacOS/flockbar"`, so the
  Homebrew CLI is a symlink into the app bundle.

### Install scripts

- `install.sh` picks a target from `uname`, downloads the tarball
  and `.sha256` from the latest or a pinned release, verifies with
  `sha256sum` or `shasum`, and installs to `~/.local/bin` (or
  `FLOCKBAR_DIR`) by copying to a temporary name in the same folder and
  renaming it into place, so a running `flockbar --watch` keeps its old
  file and the update doesn't fail with "Text file busy". On a Linux
  desktop (or `--with-tray`) it installs the tray app the same way, plus
  the launcher and the icon.
- `install.ps1` picks x64 or ARM64 from `OSArchitecture`,
  verifies the hash, stops only this folder's running tray app,
  installs both binaries to `%LOCALAPPDATA%\Programs\flockbar` (and says
  to close a running `flockbar.exe` first if Windows won't replace it),
  registers an HKCU Uninstall entry whose `UninstallString` is
  `flockbar.exe uninstall --yes`, adds a Start menu shortcut carrying
  the AppUserModelID `DCodeAus.Flockbar`, registers that ID under
  `HKCU\Software\Classes\AppUserModelId` and the `flockbar:` link type
  under `HKCU\Software\Classes\flockbar` (opening
  `flockbar-menu.exe --open-session "%1"`), updates user PATH, and starts
  the tray app.
- They are twins with `scripts/smoke-test.*`: change one, change the other.

---

## 10. How to...

### Add a new AI tool

1. Add an `Agent` row to `AGENTS` in `src/agents.rs`. Take names from
   the published package (`npm view <pkg> bin`, or the PyPI entry points).
   Prefer `packages`; use `programs` only for distinctive native binary
   names; use `scripts` only for names that are safe when run by an
   interpreter.
2. Add positive and look-alike cases to the `src/agents.rs` tests. The
   property tests in `agents::props` automatically cover the new row's
   programs and packages.
3. Update the `--agent` help text (the `agent` field of `Cli` in
   `src/main.rs`), the README tool list and the module header of
   `src/main.rs`.
4. If the tool writes its own status files, that's a new data source:
   extend `sessions.rs` (or a sibling module) with the same size cap and
   ownership check, keep `snapshot` the only place a file is attached, and
   update SECURITY.md and ADR 0002 if it reads anything new.

### Add a field to `--json`

1. Add the field to `Session` in `src/lib.rs` with a doc comment.
2. Populate it in `snapshot` and in `containers::to_session`.
3. Fix every test literal. `Session` has no `Default`, so the compiler will
   list them (`helpers.rs`, `focus.rs`, `waiting.rs`, `menu_layout.rs`,
   `table.rs`, `timeline.rs`, `project.rs`, `doctor.rs`,
   `tests/json_contract.rs`).
4. Add it to `FIELDS` in `tests/json_contract.rs` with its JSON types.
5. Never rename or remove; add a `CHANGELOG.md` line. If it must not be
   exported, mark it `#[serde(skip)]` and put it in `Host` instead.

### Add a menu item or setting

1. Add a `bool` to `Settings` and its `Default` in
   `src/bin/menu/settings.rs`, and read it in `parse` with
   `flag("<key>", d.<field>)` so older files (without the key) load with
   the default; extend the `older_files_still_load` test.
2. If it changes what the menu shows, add it to `menu_layout::Options` and
   `Settings::menu_options`. Because `shape()` starts with `{:?}` of the
   options, toggling it forces a rebuild automatically. Test the layout in
   `menu_layout.rs`.
3. Add a `CheckMenuItem::with_id("<id>", ...)` to the Settings submenu in
   `view::build_menu`, and store it in `Shown` if you need to update its
   tick later.
4. Handle `"<id>"` in the `AppEvent::Menu` match in `src/bin/menu/main.rs`: flip,
   `settings::save`, update the item, and set `shown = None` (or call
   `view::update` directly) if the layout changed.
5. `doctor` prints every boolean in `settings.json` automatically
   (`doctor::settings_switches`). Update SECURITY.md's list of settings.

### Add a platform-specific feature safely

- Keep decision logic pure and OS-parameterised so every OS's behaviour is
  testable on any runner. Patterns to copy: `focus::likely(s, os)`,
  `desktop_entry.rs` (built everywhere, no I/O in the
  logic), `uninstall::tray_leftovers`, and the
  `other` notifier compiled on all OSes with `allow(dead_code)`
  (`mod other` in `src/bin/menu/notify.rs`).
- Run tools through `procs::system_tool`/`run` (or `run_for` for a
  different time limit), which never search PATH; to check whether a tool
  is installed, use `procs::find_tool`. Pass argv, never a shell. For PowerShell, put values in environment variables and
  prefer `-EncodedCommand` for anything multi-line. Add `CREATE_NO_WINDOW`
  for anything the tray app spawns.
- Anything blocking goes off the event loop (see how `main.rs` runs
  `focus::focus` on a thread) and needs a time limit if it talks to
  another process (`procs::run_for`, `focus::run_limited`,
  `containers::run_checked`).
- Write files atomically (temp, flush, then rename), as `settings::save`
  and `login::autostart_set` do.
- If it's `unsafe`, keep it as small as possible and inside the module
  that needs it (`src/procs/` or `src/bin/menu/`), add a `// SAFETY:`
  comment, and add it to the table in section 5. The build refuses it
  anywhere else (`[lints.rust] unsafe_code = "deny"`), so the function needs an
  `#[allow(unsafe_code)]` with a one-line reason.
- Teach `doctor` to report it, and update SECURITY.md if it reads, runs or
  writes something new.

### Debug detection

- `flockbar doctor` (add `--redact` for sharing) explains each status file's
  fate (`doctor::FileState`), each session's host label and
  predicted focus result (and, on Linux, X11 or Wayland and whether
  wmctrl and xdotool are installed), machine readings, tmux, Docker and
  model servers, the tray app's install, autostart, settings and lock, and
  the timeline's state (on or off, days held, lines skipped).
- `flockbar --json` shows exactly what the library produced, including
  `parent_pid`, `project_dir` and unsanitised names.
- `flockbar --agent <id>` narrows the table; helper linking is computed
  before the filter, so `parent_pid` is unchanged. `--folder <dir>`
  narrows it to one folder tree after the snapshot.
- Environment variables that change behaviour at run time:
  `CLAUDE_CONFIG_DIR` (status-file location, `sessions::sessions_dir`),
  `NO_COLOR` (`src/main.rs`), `HOME`/`USERPROFILE`
  (`sessions::home_dir`), on Linux `XDG_CONFIG_HOME`
  and `XDG_DATA_HOME` (both in `src/paths.rs`),
  and for jumping on Linux `XDG_SESSION_TYPE`, `WAYLAND_DISPLAY` and
  `DISPLAY` (`src/focus.rs`). The one runtime `FLOCKBAR_*` variable is
  `FLOCKBAR_DEBUG` (the debug log, below). `FLOCKBAR_VERSION` is read at
  compile time only, and
  `FLOCKBAR_DIR`/`FLOCKBAR_VERSION` are inputs to the install scripts.
- To reproduce by hand, do what the tests do: copy any long-running binary
  to a file named `claude`, start it, and write
  `<pid>.json` with a correct `startedAt` into a throwaway
  `CLAUDE_CONFIG_DIR`.
- Menu app logs go to stderr: Console.app on macOS (search "Flockbar"),
  the terminal on Linux if started from one.
- **The debug log** (`src/debug.rs`). `FLOCKBAR_DEBUG=1` writes timestamped
  lines to stderr; any other value that isn't off (`0`, `false`, `no`,
  `off`, empty) is a file path, opened for appending with mode 0600 and
  `O_NOFOLLOW` on Unix (a symlink there is refused). Writing stops at
  `MAX_BYTES` (10 MiB, counting the file's existing size) after one "log
  limit reached" line, and status-file skips go through
  `debug::first_time(pid, reason)` so each is logged once. The
  setting is read once into a `OnceLock`; `debug::log!` checks it before
  formatting, so a disabled log costs one load. It records
  `procs::run_command_for` (program file name, argument count, duration,
  exit status, timeout or held pipe), tools that aren't installed, the
  process-table size, status files skipped by `sessions::read_all` (too
  big, metadata error, unreadable, not an object), start-time mismatches
  (logged where `snapshot` calls `sessions::belongs_to`, with the pid and
  the gap), Docker calls in `containers::run_checked` (subcommand, argument
  count, duration, exit status or timeout; never the container ids) and
  the 60-second back-off in `containers::sessions`, and timeline write
  failures (`append`, `ensure_dir`). Every line goes through
  `debug::redact_with` (home folder to `~`, control characters replaced).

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
by another program. It never writes to either. Its own records are
`settings.json` (four booleans), a lock file and, only if you turn it on,
the timeline: an append-only log of session events, one file per day
(section 6, ADR 0004).

That rules out much of the book:

| DDIA topic | Applies? | Why |
|---|---|---|
| Replication, partitioning | No | One machine, one copy of the data, owned by the OS |
| Transactions, isolation | No | Flockbar never writes the data it reads, so there are no conflicting writes to order |
| Consensus, leader election | No | No second node to agree with; the single-instance lock is the nearest thing |
| Storage engines, indexes | Barely | The optional timeline is the simplest storage engine in the book, an append-only log read by a full scan; two `HashMap`s built per refresh (`children`, `by_pid` in `snapshot`) are the only indexes |
| Reliability, scalability, maintainability | Yes | Sections 11.2 to 11.4 |
| Encoding and schema evolution | Yes | `--json` output, status-file input, `settings.json`, timeline lines |
| Derived data | Yes | Every snapshot is a view derived from OS state; the Today totals are derived from the timeline's events |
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
and recomputed. What's kept between snapshots is small and disposable:
the `Sampler` (CPU deltas, `src/usage.rs`), the Docker back-off timer
(`STUCK_UNTIL` in `src/containers.rs`) and, in a `Refresher`, the slower
readings with when they were taken (`src/schedule.rs`). Sessions are rebuilt
every refresh, so a bad session list is replaced by the next one 3 s later
(`REFRESH` in `src/bin/menu/main.rs`). A bad slow reading can last for its
schedule's interval: up to 15 s for machine readings (60 s while no AI
session is running), 30 s for Docker and 15 s for the models a server has
loaded. **Refresh now** (`Refresher::take_all_next`) and waking from sleep
(`schedule::woke_up`) throw all of it away at once; when the first session
appears, machine readings move to the 15 s schedule, so one older than that
is taken again straight away, and a newly seen model server is asked at
once. The files Flockbar writes are built to survive a
crash. `settings.json` is written to a temporary file, flushed to disk and
renamed (`settings::save`), so a crash or power cut mid-write leaves the
old file or the new one, never half of one. The timeline only ever appends
whole lines, each in one write (`Timeline::observe`), so a crash leaves at
most one broken last line, which `timeline::parse_counting` skips and
counts.

**Events as the system of record.** The timeline stores what happened
(`Event`: a session started, went busy, went idle, went waiting, ended),
never totals.
`timeline::summarise` derives busy time, waiting time and turns when the
Today menu or `flockbar today` asks, so the totals can't drift from the
events, and changing how they're worked out needs no migration. That is
the book's event-sourcing idea at the size of a few hundred lines a day.

**Treating outside input as faulty.** `sessions::read_all` caps each
status file at `MAX_FILE_BYTES` (1 MiB) before reading, opens only files
named `<number>.json`, and drops anything that doesn't parse. A
half-written file therefore disappears for one refresh rather than
breaking it. That session then shows status `"?"`, and
`waiting::Watcher::update` deliberately keeps its previous state for any
status other than `"busy"`, `"idle"` or `"waiting"`, so one bad read can't lose a long
turn or fire a false notification (section 6).

**Identity is harder than it looks.** Process ids are reused, which is a
small version of the book's warning that names and identifiers need care
in a distributed system. Flockbar defends in three places:

- `sessions::belongs_to` accepts a status file only if its recorded start
  time is within 120 s of the start time implied by the process's age.
- `host::find_host` and `helpers::find_parents` stop walking up the parent
  chain, at every step, when a "parent" started after the process below
  it (`procs::could_be_parent`). Elapsed time is whole seconds, so the
  rule allows one second of slack for a parent and child started in the
  same second.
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
- Every other program Flockbar starts is a peer too: `procs::run` gives
  each one `RUN_LIMIT` (5 s) and treats a timeout as empty output, and
  `focus` does the same for jumps (`TOOL_LIMIT`, `OSASCRIPT_LIMIT`), so a
  tmux waiting on a dead server can't freeze a refresh or a jump.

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
  ordinary skew and rounding. A large clock jump between Claude Code
  starting and Flockbar reading could still defeat it; the cost is one
  status file wrongly trusted or ignored, not a crash.
- The timeline has to use wall-clock time, because it's a record of your
  day. `summarise` treats a step backwards (a clock correction) as adding
  nothing, rather than as negative time.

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
- the refresh interval: 3 s plus the time a snapshot takes, in the menu
  (2 s in `--watch`), with slower readings on their own schedules
  (section 6); once per run for the CLI.

Cost per refresh:

- one process listing (`sysctl` on macOS, `/proc` on Linux, `sysinfo` on
  Windows) and one `Sampler::sample`, both linear in N;
- building `children` and `by_pid` in `snapshot`, linear in N;
- per session, an ancestor walk capped at 64 hops (`find_host`,
  `find_parents`) and a subtree sum (`tree_pids` in `src/usage.rs`), so
  roughly S times a small constant plus each session's own subtree;
- grouping by project and laying out the menu, linear in S (the parent
  lookups are built once per call, `helpers::Tree`);
- per model server, a port-owner check and up to two loopback HTTP
  requests; servers are asked in parallel, and in the menu app and
  `--watch` only every 15 s, on a background thread the refresh doesn't
  wait for.

[PERFORMANCE.md](PERFORMANCE.md) measures these against N and S (the
benchmarks in `benches/refresh.rs` go up to N = 5,000 and S = 200).

Nothing grows with history: memory is the current process table and the
current sessions, dropped at the end of each snapshot. (The timeline keeps
only today's events in memory, and its files are capped at 2 MiB a day and
14 days.) Linear work over a
few thousand short records is small next to the 3 s interval, which is why
N isn't the limit. In practice the refresh time is dominated by the
outside programs and I/O (Docker, `ioreg`, `pmset`, model servers) rather
than by N, which is why the menu app and `--watch` take those on their own
slower schedules (`src/schedule.rs`, see [section 6](#6-the-menu-bar--tray-app)).
Windows' two process scans are listed in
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
- **Own file, `settings.json`.** `settings::parse` reads each key on its
  own: a file from an older version, missing a newer setting, loads with
  that setting's default; an older Flockbar reading a newer file ignores
  the extra keys; and one bad value (edited by hand) costs only that
  setting. The `older_files_still_load` test covers the first case.
- **Own log, the timeline.** Each line is a self-describing JSON object
  with a `ev` kind. A reader skips kinds it doesn't know and counts them,
  so a file written by a newer version still reads in an older one
  (forward compatibility), and new kinds or fields can be added without
  rewriting old files.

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
- **Authenticate the peer, cheaply.** Before trusting a model server's
  answer, `Ports::check` confirms that the process listening on the port
  is the server it found in the process list (section 4.8).

### 11.6 Further reading

Chapter numbers are from the first edition; the titles are the better
guide if your copy differs.

- Ch. 1, *Reliable, Scalable, and Maintainable Applications*: sections
  11.2 to 11.4.
- Ch. 3, *Storage and Retrieval*: the append-only log behind the
  timeline, and why Flockbar needs nothing more.
- Ch. 4, *Encoding and Evolution*: `--json`, status files, `settings.json`.
- Ch. 8, *The Trouble with Distributed Systems*: timeouts, back-off and
  clocks in 11.2.
- Ch. 11, *Stream Processing*, and ch. 12, *The Future of Data Systems*:
  systems of record versus derived views, as in `snapshot`, and event
  logs with totals derived on read, as in the timeline.

---

## 12. Known limitations and refactor candidates

User-facing limits are listed in
[How it works: Known limits](HOW-IT-WORKS.md#known-limits). These are the
engineering ones.

### Behaviour

- **Fixed ports** for Ollama (11434) and LM Studio (1234) in `models::ask`;
  `OLLAMA_HOST` and custom LM Studio ports aren't honoured.
- **Docker output over 4 MiB is cut off.** The reader thread in
  `containers::run_checked` stops at the cap and drops the pipe, so that
  call yields nothing (docker exits on the broken pipe) or a truncated
  list. There's no timeout or back-off in that case, and no sign of it in
  `doctor`.
- **Relative worktree pointers.** `project::worktree_main_repo` returns the
  `gitdir:` prefix as written; git's relative worktree paths would give a
  relative project folder.
- **`doctor` reads the process table twice** (`doctor::gather` calls
  `procs::read_process_table`, then `snapshot` reads it again), so status
  files are classified against a slightly different table than the
  sessions shown.
- **The timeline only records while the app runs**, and looks every 3 s,
  so its times are approximate (ADR 0004 lists the trade-offs).

### Code health

- **No size caps** on `settings.json`, `.git` pointer files or `.desktop`
  files (`settings::load`, `project::worktree_main_repo`,
  `uninstall::tray_leftovers`), unlike status files and timeline lines.
- **`Session` has no `Default` or builder.** About twenty full struct
  literals across modules and tests must change for every new field.
- **Windows does two full process scans per snapshot**: `read_process_table`
  and `Sampler::refresh` each refresh all processes through separate
  `sysinfo::System` instances.
