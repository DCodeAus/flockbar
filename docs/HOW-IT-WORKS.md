# How Flockbar works

This guide explains, step by step, how `flockbar` finds every AI coding
session on your computer, works out which app each one is in, and jumps to it.
You don't need to know Rust. Each step has a **Try it yourself** box with
commands you can paste into your own terminal to watch that step happen by
hand. They only *read* things; none of them change anything.

For engineers: [docs/ARCHITECTURE.md](ARCHITECTURE.md).

- [The big picture](#the-big-picture)
- [Words you'll see](#words-youll-see)
- [Step 1: list every running program](#step-1-list-every-running-program)
- [Step 2: pick out the AI coding tools](#step-2-pick-out-the-ai-coding-tools)
- [Step 3: read Claude Code's status file](#step-3-read-claude-codes-status-file)
- [Step 4: work out which app it's in](#step-4-work-out-which-app-its-in)
- [Step 5: find its folder](#step-5-find-its-folder)
- [Step 5b: measure CPU, memory, battery and heat](#step-5b-measure-cpu-memory-battery-and-heat)
- [Step 5c: look inside Docker containers](#step-5c-look-inside-docker-containers)
- [Step 6: draw the table](#step-6-draw-the-table)
- [Step 7: jump to a session](#step-7-jump-to-a-session)
- [Checking what it can see: `flockbar doctor`](#checking-what-it-can-see-flockbar-doctor)
- [Step 8: the menu bar app](#step-8-the-menu-bar-app)
- [Installing and uninstalling](#installing-and-uninstalling)
- [Building it yourself](#building-it-yourself)
- [What it reads, and what it never does](#what-it-reads-and-what-it-never-does)
- [Known limits](#known-limits)
- [Map of the code](#map-of-the-code)

---

## The big picture

Every time you run `flockbar` (or the menu bar app refreshes, every
3 seconds), it does this (the menu bar app and `--watch` take the slower
readings in step 5b less often; see "The menu bar app" below):

```
 1. list every running program            the system's process list (what `ps` shows)
          │
 2. keep only AI coding tools             claude, codex, gemini, aider, ...
          │
 3. add Claude Code's own details         ~/.claude/sessions/<pid>.json  → name, busy/idle/waiting, version
          │
 4. work out the app it's in              claude → zsh → login → Ghostty
          │
 5. find the folder it's working in       status file, or ask the system
          │
 5b. measure how hard it's working        CPU and memory per session; the Mac's CPU, GPU,
                                          memory, battery and heat; local model servers
          │
 6. show it                               table in the terminal, or the menu bar
          │
 7. (on request) jump to it               tell Ghostty / iTerm / Terminal to show that tab
```

The program never talks to the AI coding tools themselves. It only looks at
what the operating system already knows about running programs, plus one
small file Claude Code writes about itself. The one exception is local model
servers (LM Studio, Ollama, llama.cpp): if one is already running, it's asked
over 127.0.0.1 (your own computer) which models it has loaded.

## Words you'll see

| Word | Meaning |
|------|---------|
| **Process** | A running program. Every terminal tab, shell and Claude session is one (or more). |
| **PID** | Process ID: the number the system gives each running program, e.g. `22572`. It's unique *while the program runs*; after it exits, the number can be reused. |
| **Parent** | The process that started another one. Your shell (`zsh`) is the parent of the `claude` you typed; the terminal app is the parent's parent, and so on. Each process records its parent's PID (the **PPID**). |
| **TTY** | The "terminal device" a program is attached to: one per tab or pane, named like `ttys004` (macOS) or `pts/2` (Linux). Windows has no equivalent. |
| **App bundle** | On a Mac, an app is a folder ending in `.app`, e.g. `/Applications/Ghostty.app`. The real program sits inside it at `Contents/MacOS/`. |
| **Interpreter** | A program that runs scripts: `node` runs JavaScript, `python` runs Python. Tools installed with npm or pip show up as their interpreter. |
| **AppleScript** | macOS's built-in way for one app to ask another to do something ("show the tab on ttys004"). |

---

## Step 1: list every running program

**What happens.** The program asks the operating system for the same
details the built-in `ps` command prints, which you can see for yourself
with:

```sh
ps -A -ww -o pid=,ppid=,tty=,etime=,comm=   # number, parent, tab, run time, program
ps -A -ww -o pid=,args=                     # number, full command line
```

- `-A` means *all* processes, not just this terminal's.
- `-ww` means "don't cut long lines short".
- `etime` is how long each has been running, like `02:04:59` or `35-19:27:53`
  (35 days, 19 hours...).
- The full command line is what step 2 needs for tools that run under
  `node` or `python`.

It used to run exactly those two commands every refresh. Starting `ps`
twice every 3 seconds turned out to cost more CPU than everything else the
menu bar app does, so now it asks directly:

- On **macOS**, through the same system calls `ps` uses: one call lists
  every process with its parent, terminal and start time, and one more per
  process reads its command line. macOS keeps other users' command lines
  private (`ps` can see them because it's installed with administrator
  rights), so for those, mostly system services, only the program's path is
  known. That never matters for finding sessions.
- On **Linux**, by reading `/proc/<pid>/stat` and `/proc/<pid>/cmdline`, the
  files `ps` reads, and `/proc/<pid>/exe` for the full program path.
- On **Windows** there is no `ps`; the program asks Windows directly for the
  same information (using the `sysinfo` library).

If asking directly ever fails on macOS or Linux, it runs `ps` as before.

On Linux, a program that has finished but whose parent never collected it
(a "zombie", shown as `<defunct>` by `ps`) is left out: it isn't running
any more. These pile up inside containers that have no init program to
collect them.

Every outside program Flockbar runs to build the list (`ps`, `lsof`,
`tmux`, `docker` and the rest) gets a few seconds at most to answer. One that hangs is stopped, and Flockbar
carries on as if it had printed nothing, so a stuck tool can't freeze the
list or the menu.

> **Try it yourself** (macOS / Linux)
> ```sh
> ps -A -o pid=,ppid=,tty=,etime=,comm= | grep -i claude
> ```
> Each line is one process: its PID, its parent's PID, its tab, how long it's
> been running, and the program.
>
> **Windows (PowerShell)**
> ```powershell
> Get-CimInstance Win32_Process | Where-Object Name -like '*claude*' | Select-Object ProcessId, ParentProcessId, Name
> ```

## Step 2: pick out the AI coding tools

**What happens.** Each process is checked against a list of known tools in
[`src/agents.rs`](../src/agents.rs). A process counts as a tool if either:

1. **its program has the tool's exact name**: `claude`, `codex`,
   `opencode`, `cursor-agent`, `crush`. (On Windows the `.exe` is ignored, so
   `claude.exe` counts too.)
2. **it's an interpreter running the tool's script**: for `node`, `bun`,
   `deno` or `python`, the command line is checked for the tool's package name
   (e.g. `@openai/codex`, `@google/gemini-cli`) or its script name (e.g.
   `node /usr/local/bin/gemini`, `python ~/.local/bin/aider`).

The names come from each tool's published package (`npm view <package> bin`
prints them), not from guesses.

A few details matter:

- **Exact, case-sensitive names.** The Claude *desktop app* is a program
  called `Claude` (capital C) with helpers called `Claude Helper`. Those
  aren't coding sessions, and `Claude` ≠ `claude`, so they're skipped.
- **Common words are not enough.** `amp` and `goose` are ordinary words and
  other programs' names, so Amp is only matched by its package path and Goose
  is left out. A wrong match would show a random program as an AI session.
- **No duplicates.** Some tools start as a small launcher that then starts
  the real program as its child, both with the same name. Claude Code also
  starts helpers of its own. So a tool whose *parent* is the same tool is
  treated as part of that session, not a new one, unless it has a Claude
  Code status file of its own (step 3). Then it's a real session, listed as
  a helper (next section).

### Helper agents

**What happens** (see [`src/helpers.rs`](../src/helpers.rs)). Once every
session is found, each one's chain of parents is followed upwards (as in
step 4). If the chain reaches another session before it reaches a terminal
or editor app, the session is a **helper** of that one, and its
`parent_pid` (in `--json`) is that session's process id:

```
Ghostty -> zsh -> claude (12) -> zsh -c -> claude -p "..." (34)
```

Here 34 is a helper of 12. This is what happens when a session runs
`claude -p`, `codex exec` or another agent through its shell.

- **Where they show.** In the table and the menu, a helper sits straight
  under its parent with `└ ` before its name, also with `--by-project` (it
  goes in its parent's project even if its folder is elsewhere). The totals
  say how many there are: "5 sessions (2 helpers)". `flockbar doctor`
  mentions them under "Finding sessions". The busy and idle counts (the
  table's footer and project headings, the menu bar's "2 busy" and the
  menu's summary line) count top-level sessions only.
- **No double counting.** A parent's CPU and memory leave out its helpers
  and what they started; each helper's row has its own. Adding up every row
  counts each process once.
- **Jumping.** A helper has no window of its own, so clicking it in the
  menu (or `flockbar focus <its pid>`) jumps to the top-level session's
  window.
- **No "waiting for you".** A helper reports back to the session that
  started it, not to you, so it never sends a notification. One whose
  parent has gone counts as top-level again.
- **With `--agent`.** Helpers are found among every session, so
  `parent_pid` is still set when the parent is hidden; the helper is then
  drawn as top-level, and its CPU and memory are counted in its own row
  only. A hidden helper's use stays in its parent's row.
- **Why stop at an app.** If a session opens a new terminal window and
  someone starts an agent in it, that agent has its own window: it's a
  session of its own, not a helper.

**What can't be seen.** Claude Code's status files don't say which session
started which: every file seen so far has `kind: "interactive"` and no
parent field. So the process tree is the only reliable clue, and some
helpers leave no trace in it:

- **Sub-agents inside the main program** (Claude Code's Task and agent
  tools, and similar features in other tools) run inside the same process.
  They have no process or status file of their own, so they aren't listed;
  their work is already part of the parent's CPU and memory.
- **Helpers in their own tmux pane** aren't linked: tmux's server isn't a
  child of the session that asked for the pane.
- **Sessions inside Docker containers** are never marked as helpers.

> **Try it yourself**
> ```sh
> ps -A -ww -o pid=,args= | grep -E 'claude|codex|gemini|aider|opencode' | grep -v grep
> ```
> You'll see native tools by name and npm/pip tools as `node ...` or
> `python ...` lines with the tool's package in the path.

## Step 3: read Claude Code's status file

**What happens.** While it runs, Claude Code keeps a small file about each
session at:

- macOS / Linux: `~/.claude/sessions/<pid>.json`
- Windows: `%USERPROFILE%\.claude\sessions\<pid>.json`

(or inside `$CLAUDE_CONFIG_DIR` if you've set that). It looks like this
(shortened):

```json
{
  "pid": 22572,
  "sessionId": "8b2692b9-…",
  "cwd": "/Users/you/code/my-app",
  "startedAt": 1798529792875,
  "version": "2.1.358",
  "kind": "interactive",
  "name": "Add login page",
  "status": "busy"
}
```

From it the program takes the session's **name**, whether it's **busy**
(Claude is working), **idle** (its turn is done, waiting for you) or, in
newer Claude Code versions, **waiting** (blocked mid-turn until you answer,
at a permission prompt, say), its **folder**, and its **version**. Only the
`status` field is read for this, and any other value is shown as it is.

Two safety checks:

1. **Is the file really this process's?** PIDs get reused. If Claude Code
   crashed and left its file behind, a brand-new unrelated program could later
   get the same PID. So the start time in the file (`startedAt`, in
   milliseconds since 1970) is compared with the start time worked out from
   step 1 ("now" minus "how long it's been running"). They must agree within
   two minutes, or the file is ignored. You can see the test cases in
   `belongs_to` in [`src/sessions.rs`](../src/sessions.rs).
2. **Only `<number>.json` files are opened**, named after a process ID
   (`22572.json`, but not `0042.json` or `+42.json`), and only up to 1 MB.
   The same folder holds `.key` files, which are private to Claude Code.
   They are never read.

This file is Claude Code's internal format, not a published API. Every field
is optional, so if a future version renames or drops one, that column just
goes blank. A field with an unexpected type (a number where a name should
be, say) is treated as missing; the rest of the file still counts. Other tools don't write such a file, so their STATUS shows `?`:
the program won't guess busy or idle.

> **Try it yourself** (macOS / Linux): list the status files and read one:
> ```sh
> ls ~/.claude/sessions/*.json
> cat ~/.claude/sessions/*.json | head -c 600; echo
> ```
> Compare the `"pid"` values with the PIDs from step 1.

## Step 4: work out which app it's in

**What happens.** Starting from the session's parent, the program climbs the
chain of parents until it reaches something it can name:

```
22572  claude                                      ← the session
22280  -/bin/zsh                                   ← your shell
22279  /usr/bin/login                              ← macOS's terminal login
 2389  /Applications/Ghostty.app/Contents/MacOS/ghostty   ← an app bundle: "Ghostty"
```

It stops at the first of these:

- **A Mac app bundle**: any path containing `Something.app/`. The *first*
  `.app` in the path is used, so VS Code's helper
  `/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/...`
  counts as "Visual Studio Code", not "Code Helper".
- **A known terminal program** on Linux or Windows: GNOME Terminal, Konsole,
  kitty, Alacritty, WezTerm, Windows Terminal, VS Code, Cursor and others
  (the `KNOWN` list in [`src/host.rs`](../src/host.rs)).

On the way up it also notes:

- **tmux**: the tmux server runs on its own, detached from the terminal that
  started it, so the chain ends at tmux. The program asks tmux which pane
  (`session:window.pane`, e.g. `main:1.0`) the session is in and shows
  "tmux main:1.0". That works too when the session is the pane's own
  program (`tmux new -s work claude`, with no shell in between).
- **ssh**: a chain through `sshd` means you're logged in from another
  machine; it shows "ssh".

Two guards: it gives up after 64 steps (so a loop can never hang it), and it
stops if a "parent" is *younger* than the process below it, checked at
every step. That happens on Windows when
the real parent has exited and Windows has handed its PID to some unrelated
program; better to say "unknown" than name the wrong app.

> **Try it yourself** (macOS / Linux). Replace 22572 with a PID from step 1:
> ```sh
> p=22572; while [ "$p" -gt 1 ]; do ps -o pid=,ppid=,comm= -p "$p"; p=$(ps -o ppid= -p "$p" | tr -d ' '); done
> ```
> You'll see the same chain as above, ending at your terminal app.

## Step 5: find its folder

**What happens.** For Claude Code the folder comes from the status file. For
anything else (or a Claude session without a file) the program asks the
system:

- macOS: `lsof -a -p <pid> -d cwd -Fn` (prints the folder on a line starting
  with `n`)
- Linux: the link `/proc/<pid>/cwd`
- Windows: asks Windows for that one process's current folder

Your home folder is shown as `~`, like the shell does.

**Its project.** From that folder, flockbar looks upwards (the folder, its
parent, and so on) for an entry called `.git`. The first folder that has
one is the git repository the session is working in, and that's its
project; the project's name is that folder's name (e.g. `flockbar`). `.git`
is normally a folder, but in a worktree or submodule it's a small file
pointing elsewhere, so either counts. Only the files are looked at; `git`
isn't run. A folder outside any repository is its own project. See
[`src/project.rs`](../src/project.rs).

> **Try it yourself** (macOS)
> ```sh
> lsof -a -p 22572 -d cwd -Fn
> ```

## Step 5b: measure CPU, memory, battery and heat

**What happens** (see [`src/usage.rs`](../src/usage.rs)):

- **CPU needs two readings.** CPU use is "how busy over the last little
  while", so the program reads the counters, waits, reads again and
  compares. The command-line tool waits a fifth of a second; `--watch` and
  the menu bar app keep the earlier reading and compare over each refresh
  (2 and 3 seconds). This uses the `sysinfo` library on every system.
- **Per session = the whole family.** Using the parent/child links from
  step 1, each session's figure is Claude's own process **plus every
  process it started** (shells, builds, test runners, dev servers), except
  helper agents, which have their own rows (see step 2).
- **100% = one core**, as in Activity Monitor and `top`. The machine total
  is averaged over all cores, so it's 0–100%.
- **Memory** is what's actually in use (resident memory), per process and
  for the machine.
- **GPU** (macOS): `ioreg -r -d 1 -c IOAccelerator` reports
  `"Device Utilization %"` for the whole Mac. macOS doesn't split GPU use by
  app, so it's one figure. Local models do most of their work here.
- **Local model servers** ([`src/models.rs`](../src/models.rs)): LM Studio
  (its main app process, or `llmster`, its background server that runs
  without the app), `ollama serve` and `llama-server` are spotted in
  the process list, and their CPU and memory include all their helper
  processes. If one is running, it's asked over 127.0.0.1 which models it
  has loaded: Ollama `GET /api/ps` (port 11434), LM Studio
  `GET /api/v1/models` (port 1234, needs its server switched on), llama.cpp
  `GET /v1/models` (its `--port`, else 9931 or 8080). Short timeouts, local
  only, and nothing is ever started. Before asking, it checks who is
  listening on the port (`lsof -nP -iTCP:<port> -sTCP:LISTEN -t` on macOS,
  `/proc/net/tcp` plus each server process's `/proc/<pid>/fd` on Linux,
  `netstat -ano` on Windows) and only asks if every listener is the server
  or one of its helper processes. Otherwise the models show as unknown,
  with "port held by another program" or "couldn't check who owns the
  port", so another local program can't pass itself off as the server.
  There's a gap of a few milliseconds between that check and the request:
  if the server quit in exactly that moment and another program took the
  port, that program would be asked instead. The worst it could do is show
  made-up model names (cleaned of control characters, like everything
  shown) until the servers are next asked (up to every 15 seconds in the
  menu bar app and `--watch`). If LM Studio is set to
  require an API token, it refuses the request and shows "models unknown
  (needs an API token)". For LM Studio, a port held by either the app or `llmster` counts. The
  name `llmster` comes from LM Studio's own `lms` tool and hasn't been
  checked against a running copy; if a version runs its server under
  another name, it shows as "port held by another program".
- **Model servers in Docker:** on Linux the server inside the container
  shows in the process list, but the port on your computer is usually
  held by Docker's `docker-proxy` (run as root), so it either counts as
  the server (when the server inside also runs as root, by the
  other-user rule in SECURITY.md) or shows as "port held by another
  program". With Docker's userland proxy turned off nothing listens on
  your computer's side, so it shows as "not answering". On macOS and
  Windows, servers inside Docker run in Docker's own virtual machine and
  aren't listed at all.
- **Battery:** macOS's `pmset -g batt` (percentage, charging or not, time
  left); on Linux, `/sys/class/power_supply/BAT*`. Not shown on Windows yet.
  A reading over 100% (some worn batteries report one) shows as 100%.
- **Heat:** macOS doesn't publish temperatures to normal programs, but
  `pmset -g therm` reports when it has recorded a thermal warning (it's
  slowing the chip down to cool it). "Normal" means none. If `pmset`
  fails or prints something unrecognised, the heat is left out rather
  than shown as normal (and `flockbar doctor` says it couldn't be read).
- **Memory pressure:** macOS's own measure of whether it's running short of
  memory (`sysctl kern.memorystatus_vm_pressure_level`): normal, warning or
  critical. More useful than "GB used", because macOS deliberately fills
  spare memory with caches.

> **Try it yourself** (macOS)
> ```sh
> pmset -g batt
> pmset -g therm
> sysctl -n kern.memorystatus_vm_pressure_level     # 1 = normal
> ioreg -r -d 1 -c IOAccelerator | grep -o '"Device Utilization %"=[0-9]*'
> curl -s http://127.0.0.1:11434/api/ps             # Ollama's loaded models (if it's running)
> ps -o pid,%cpu,rss,comm -p 22572                  # one process; rss is memory in KB
> ```

## Step 5c: look inside Docker containers

**Why.** On macOS and Windows, Docker runs containers in a small Linux
virtual machine. An agent running in a container (for example a
"agent-box" kept away from the rest of your files) doesn't appear in the
process list from step 1 at all.

**What happens** (see [`src/containers.rs`](../src/containers.rs)), only if
the `docker` command is installed:

1. `docker ps --no-trunc --format '{{json .}}'`: the running containers, one
   JSON line each. If Docker isn't running this fails at once and we stop.
2. For each container, `docker top <id> -eo pid,ppid,etime,args` (or plain
   `docker top <id>` if Docker's `ps` doesn't take those options): the
   programs inside. Each command line goes through the same recognising
   rules as step 2, and a tool started by the same tool is skipped as before.
3. `docker inspect --format '{{.Id}} {{.Config.WorkingDir}}' <ids>`: the
   folder each of those containers starts in, used as the session's folder.

They're listed after the normal sessions as `Docker: <container name>`,
with status `?` (Claude's status files are inside the container), no CPU or
memory (`docker stats` takes seconds), and the PID that Docker's virtual
machine uses. All the calls together get **1.5 seconds**; if Docker hangs,
we stop waiting and skip Docker for the next minute, so the menu never
stalls. The menu bar app and `--watch` ask Docker only every 30 seconds and
show the last list in between, so on macOS and Windows a container session
can linger for up to 30 seconds after its container stops (on Linux it goes
as soon as its process does). On Linux, where containers are
ordinary processes, a session already found in step 2 isn't listed twice.

> **Try it yourself** (with Docker running)
> ```sh
> docker ps --format '{{json .}}'
> docker top <container name>
> ```

## Step 6: draw the table

**What happens.** The sessions are sorted newest first and laid out in
columns (see [`src/table.rs`](../src/table.rs)):

1. **Columns.** PID, AGENT, APP, TTY, STATUS, CPU, MEM, UPTIME, VERSION,
   FOLDER, NAME.
   AGENT only appears when more than one kind of tool is running; with only
   Claude Code it would say "Claude Code" on every line.
2. **Fitting the window.** The window's width is measured. If the table is too
   wide, VERSION is dropped, then TTY, then NAME is shortened from the end
   ("A long name…") and FOLDER from the start ("…/acme/website", so the end
   of the path stays visible). Lines never wrap. When the output goes to a
   file or another program (e.g. `| grep`), nothing is cut.
3. **Colour.** Bold header, yellow for busy, green for idle, bold magenta
   for waiting (it needs you), dim footer. These
   are the terminal's own numbered colours, so they follow *your* theme, and
   the font is whatever your terminal uses. Colour is switched off when
   output isn't going to a terminal, with `--no-color`, or when `NO_COLOR` is
   set.
4. **Footer.** Totals (sessions, busy, idle, and waiting when any session
   is, with helpers counted separately) and how many are in each app.

Names, folders and app names come from files and programs Flockbar doesn't
control, so before any of it is shown (here, in the doctor report, the menu
and notifications) control characters and text-direction overrides are
replaced with `?` ([`src/text.rs`](../src/text.rs)). A session name holding
an escape code can't rewrite your screen or retitle your terminal.

`--by-project` (`-p`) lays out the same rows under a heading per project
("flockbar · ~/code/flockbar · 2 sessions · 1 busy"). Projects appear in
order of their newest session. The columns are measured across all
sessions, so they line up from one project to the next.

`--folder <DIR>` (`-f`) keeps only the sessions working in that folder or
a folder inside it (`flockbar --folder .` for the one you're in); the
footer then counts only those.

`--watch` redraws the table every 2 seconds on a separate screen (like `top`
does) and puts your terminal back exactly as it was when you press Ctrl+C.
`--json` prints the same data in a form scripts can read.

## Step 7: jump to a session

`flockbar focus <PID>` (or clicking a session in the menu bar app)
brings that session's window to the front. How exact it can be depends on
what each app lets other programs do:

| App | What happens | How |
|-----|--------------|-----|
| **iTerm** | Exact tab | AppleScript: find the session whose `tty` is `/dev/ttys004`, select it |
| **Terminal** | Exact tab | AppleScript: find the tab whose `tty` matches, select it |
| **Ghostty** | Exact tab when the title matches, otherwise the app | AppleScript: first a tab whose title is exactly the session's name (after Ghostty's status mark), otherwise the one tab whose title ends with it; case-sensitive |
| **tmux** (any system, also over SSH) | Right pane, then its terminal | `tmux select-window` / `select-pane`, and `switch-client` if no terminal shows that tmux session yet |
| **Any other Mac app** (VS Code, Cursor, Claude desktop...) | The app | `open -a /Applications/That.app` |
| **Windows** | The app's window | Windows' `AppActivate` for the app's PID |
| **Linux, X11 desktop** | The terminal's window | `wmctrl -ia <window>` for a window owned by the terminal's PID (or `xdotool windowactivate`) |
| **Linux, Wayland desktop** | Only the tmux pane | Nothing: Wayland doesn't let apps bring other windows forward |
| **Inside a Docker container** | Nothing; it shows the `docker exec` command to open it | Nothing |

Why Ghostty works by title: Ghostty's scripting can list its terminals and
their titles, but (in version 1.4) asking for a terminal's `tty` fails.
Claude Code sets the tab title to the session's name (with a status symbol in
front, like `✳ Add login page`). A tab titled exactly with the name wins.
Only if there's none does a title that *ends* with the name count (some
shells put the folder or command in front), so a session called "tests"
goes to its own tab, not to one titled "Fix tests". Either way it only
jumps when *exactly one* tab matches, so two similar names never send you
to the wrong one. Older sessions whose title differs from their saved name
just bring Ghostty forward.

Every program a jump uses (AppleScript, `open`, tmux, wmctrl, xdotool,
PowerShell) gets a few seconds; AppleScript gets 30, because the first time
macOS holds it while asking you for permission. If one takes longer, it's
stopped and the jump says it timed out.

The names and ttys are passed to AppleScript as separate arguments, never
pasted into the script text, so an unusual session name can't break or
change the script.

**tmux.** tmux's server runs apart from any terminal, so a session inside
tmux doesn't know which app it's in. Flockbar asks tmux which terminals are
attached to it (`tmux list-clients`): if one already shows the session's tmux
session it uses that one, otherwise it switches the most recently used one
over. Then it follows that terminal's chain of parent programs (as in step 4)
to find the app to bring forward. The tmux target (like `work:1.0`) is only
passed on if it's a plain name, a window number and a pane number; anything
else (a name with spaces, say) skips the tmux step. Flockbar puts `=` in
front of the name it passes (`=work:1.0`), so tmux matches it exactly and
`work` never picks `workshop`. If tmux can't select the pane, the tmux step
counts as not done. Only tmux's default
server is looked at, so sessions on a server started with `-L` or `-S` don't
show a pane.

**Linux.** On an X11 desktop, Flockbar lists the windows with `wmctrl -lp`
(window id, desktop, owner's PID, machine, title), skips windows shown on
every desktop (panels and the desktop's own shell), picks one owned by the
terminal app found in step 4 (or its parent: Ptyxis's windows belong to
`ptyxis`, not `ptyxis-agent`) and activates it with `wmctrl -ia`. Without
`wmctrl` it tries `xdotool search --pid` and `xdotool windowactivate`. With
neither, it says to install wmctrl. On Wayland (`XDG_SESSION_TYPE=wayland`
or `WAYLAND_DISPLAY` set), only the desktop itself decides which window is in
front, so Flockbar doesn't try; it picks the tmux pane if there is one and
says why it can't do more. Over SSH or on a text console (no `DISPLAY`), the
tmux step is all there is, and it's enough: the attached terminal now shows
that pane.

> **Try it yourself** (Linux, X11): see what Flockbar reads:
> ```sh
> wmctrl -lp
> ```

**The permission prompt.** The first time it controls iTerm, Terminal or
Ghostty, macOS asks *"Flockbar wants to control …"*. Click OK. If you
say no, it still brings the app forward, just not the exact tab. You can
change your answer later in System Settings › Privacy & Security ›
Automation.

> **Try it yourself** (Ghostty): list your tab titles the same way the program does:
> ```sh
> osascript -e 'tell application "Ghostty" to get name of every terminal'
> ```

## Checking what it can see: `flockbar doctor`

When something doesn't show up as expected, `flockbar doctor` explains why.
It runs each step above and reports what it found, one line per check,
marked ✓ (fine), ! (worth a look), ✗ (broken) or · (just so you know), with
a hint under anything that needs one:

- the version, system, and how it was installed (worked out from where the
  program file is: `~/.local/bin`, Homebrew, inside `Flockbar.app`, cargo...);
- whether the process list can be read, and how many sessions of each tool
  were found;
- Claude Code's status folder, and for each `.json` file whether it matched a
  running session or why it was ignored (no such process, the process id now
  belongs to another program, start time doesn't match, too big, unreadable).
  It counts files; it never prints what's in them, and never opens `.key`
  files;
- for each session, the app it's in, its tty, and whether jumping to it should
  reach the exact tab, only the app, or nothing on this system. This is a
  prediction from the same rules as step 7 (`focus::likely`); nothing is
  brought forward. On Linux it also says whether the desktop is X11 or
  Wayland and whether `wmctrl` and `xdotool` are installed;
- which machine readings work here (CPU, memory, GPU, battery, heat, memory
  pressure), whether tmux and Docker are running (Docker gets the usual
  1.5 seconds and is never started), and whether local model servers answered;
- the menu bar / tray app: where it's installed, whether it's running, its
  settings (just on/off switches) and lock file, and on Windows whether it
  starts at sign-in.

The output is plain text (`ok` / `warn` / `fail` / `info` instead of symbols)
when it isn't going to a terminal, so it pastes cleanly into a bug report.
`--redact` swaps session names, folders, tmux session names and container
names for placeholders like `[session 1]`; the same name always gets the same
placeholder, so you can still see which sessions share a folder. The home
folder is always shown as `~`. The code is in
[`src/doctor.rs`](../src/doctor.rs).

### The debug log

When the report isn't enough, set `FLOCKBAR_DEBUG=1` and run the command
(or the app) again. Each step above then writes a line to stderr as it
happens: every outside tool run (name, number of arguments, time taken, how
it ended), every status file skipped and why, and every problem writing the
timeline. `FLOCKBAR_DEBUG=/path/file.log` writes to that file instead,
which is the way to see it for the menu bar app. Your home folder shows as
`~`, and arguments, names and file contents are never written. When it's
off it costs nothing: the check is a single flag, read once. The code is in
[`src/debug.rs`](../src/debug.rs); SECURITY.md has the full list of what it
contains.

## Step 8: the menu bar app

The menu bar app ([`src/bin/menu/`](../src/bin/menu/)) uses exactly the
same code for steps 1–7. What's different is how it runs:

- **An event loop.** A menu bar app is always running, waiting for something
  to happen (a click, a new list of sessions) and reacting to each event.
  The `tao` library provides that loop; `tray-icon` provides the icon and
  menu.
- **A background thread.** Finding sessions reads the process list and runs
  a few system tools, which takes a moment. It runs on a separate thread every 3 seconds and posts the result to the
  loop, so the menu never freezes.
- **Slower readings on their own schedules.** Sessions are looked for on
  every refresh (every 3 seconds here, every 2 in `--watch`), but the rest
  changes more slowly and costs more to read, so it's taken less often and
  the last value is shown in between ([`src/schedule.rs`](../src/schedule.rs)):
  the machine's GPU, battery, heat and memory pressure every 15 seconds (60
  while no AI session is running), Docker's containers every 30 seconds (so
  on macOS and Windows a container session can stay listed up to 30 seconds
  after its container stops), and which models the local model servers have loaded every 15
  seconds, asked on a background thread so a slow server never holds up the
  list (a newly started server shows "checking" until it answers). Their
  CPU and memory are still fresh every refresh. After the computer wakes
  from sleep, every reading is taken again straight away. A one-off `flockbar`,
  `--json` or `doctor` takes every reading fresh.
- **Only rebuild when something changed.** Each update is compared with what
  the menu currently shows. If only the text changed, the lines are updated
  in place; the whole menu is rebuilt only when its shape changes (a session
  comes or goes, a project or setting changes). So it doesn't flicker or
  close while you're reading it. **Refresh now** asks the background thread
  to look again straight away, taking every reading afresh.
- **When a jump doesn't work** (the app can't be found, or on Wayland,
  say), the app says why: as a notification if **Notify when an agent is
  waiting** is ticked, otherwise as a greyed note at the top of the menu for
  a minute.
- **A simple menu, with details a click away.** The top of the menu is one
  summary line ("3 sessions · 1 busy · 2 idle · CPU 23%") and one short line
  per session ("●  Add login page — Ghostty": ● busy, ○ idle, ◐ waiting
  for your answer, ◌ unknown). The full machine readings,
  each session's folder, CPU, memory and PID, and local model servers are in
  a **Details** submenu. **Settings › Show details in the main menu** puts
  all of that back in the main menu instead. What the menu says is worked
  out in [`src/menu_layout.rs`](../src/menu_layout.rs), separately from the
  menu library, so it has ordinary unit tests.
- **Projects.** When the sessions are in more than one project, each
  project's sessions sit under a greyed-out line with its name. Which
  project each session is in is part of what's compared, so the menu is
  rebuilt when the groups change (and when a setting changes the menu's
  layout).
- **The icon.** It's drawn in code (a little terminal window with `>_`), so
  there's no image file to ship. It's a "template" icon, which macOS colours
  black or white to match the menu bar in light and dark mode. The text
  next to it is how many Claude sessions are waiting for your answer and
  how many are busy (each left out when none are), then CPU and GPU, which **Settings › Show CPU and GPU in the menu bar**
  turns off. A low battery shows either way.
- **No Dock icon.** The app tells macOS it's an "accessory" (and its
  Info.plist sets `LSUIElement`), so it lives only in the menu bar.
- **"Waiting for you" notifications** ([`src/waiting.rs`](../src/waiting.rs)).
  Each refresh, every session's status is compared with the last one seen.
  A Claude Code session that was **busy** for at least 20 seconds and is
  now **idle** has just finished and is waiting for you, so a notification
  is sent. One that goes **waiting** (blocked on a prompt) is announced
  straight away, with no minimum, and only once until it goes busy or idle
  again. On macOS it uses the system's notifications (UserNotifications):
  the notification's id carries the session, so clicking it jumps there. On
  Windows it's a standard toast (see "On Windows" below); on Linux,
  `notify-send`. The on/off switch (like the other tick
  boxes under **Settings**) is saved in a small settings file (`~/Library/Application Support/Flockbar/settings.json`;
  `%APPDATA%\Flockbar\settings.json` on Windows,
  `~/.config/flockbar/settings.json` on Linux).
- **The optional "today" timeline** ([`src/timeline.rs`](../src/timeline.rs)),
  off unless you tick **Settings › Keep a timeline of agent activity**. Each
  refresh already brings the list of sessions, so the app compares it with
  the last one (a `Recorder`, a sibling of the waiting watcher) and writes a
  line only when a session started, went busy, went idle, went waiting or
  ended. No extra
  looking happens. A line holds the time, the session key, the tool, the
  session's name and the project folder's name, nothing more. Lines are
  only ever added to the end of that day's file (`2026-12-30.jsonl`), each
  in one write: the append-only log of Designing Data-Intensive
  Applications, chapter 3. So a crash leaves at most one broken last line,
  which the reader skips. It also skips kinds of line it doesn't know, so
  a file written by a newer version still reads in an older one;
  `flockbar doctor` says how many lines were skipped, if any. To show the **Today** submenu, `summarise` folds
  the day's lines into totals per session: busy time, waiting time (idle
  after a busy turn, until the next turn or the end, plus time blocked on
  a prompt; going busy again after a prompt is the same turn), turns, and first and
  last seen. Sessions still open count up to now; a run that crashed is
  closed at its last line; a clock that jumps back adds nothing. Today's
  lines are kept in memory too, so the menu never re-reads the file. Files
  live in `~/Library/Application Support/Flockbar/timeline/`
  (`%LOCALAPPDATA%\Flockbar\timeline\` on Windows,
  `~/.local/share/flockbar/timeline/` on Linux), private to you, for 14
  days, and stop at about 2 MB a day. `flockbar today` reads the same files
  and prints a table; the command-line tool never records. Why it's opt-in
  and what it may store is in
  [decision 0004](decisions/0004-opt-in-timeline.md).
- **Open at login.** The tick box uses macOS's own login items
  (`SMAppService`, macOS 13+), the method Apple recommends: nothing is
  installed, it shows under System Settings › General › Login Items, and if
  macOS wants you to approve it the menu item says so.
- **The app icon** (`assets/AppIcon.icns`) is drawn by
  `scripts/make-icon.py` (a plum tile with a rose kelpie herding three
  terminal windows, the top one with an orange busy light; a simpler
  version with one window for 64 pixels and under) and packed by
  `scripts/make-icon.sh`, which also writes the PNGs the Linux download
  and the website use. The menu bar / tray glyph is separate: a small
  `>_` drawn in `src/bin/menu/icon.rs`.
- **System font.** Menus are drawn by macOS, so they use the system font,
  not your terminal's font or colours.

**On Windows** the same program is a tray app by the clock. Notifications
are the part that works differently:

- **Shown through PowerShell.** The toast is built and shown by a hidden
  Windows PowerShell, with the text passed in environment variables (never
  pasted into the script). It runs on a thread of its own and is stopped
  if it hasn't finished within 10 seconds, so a stuck one can't pile up.
- **Clickable when installed.** A normal Windows program can't be called
  back when its notification is clicked (only packaged Store-style apps and
  COM servers can). Instead, `install.ps1` registers two things for your
  user: Flockbar's notification identity (`DCodeAus.Flockbar`, its
  AppUserModelID, with the display name "Flockbar"; the same ID is also set
  on its Start menu shortcut, the older documented way) and a `flockbar:` link
  type ([`src/session_link.rs`](../src/session_link.rs)). Each toast is
  shown under that identity and carries a link such as
  `flockbar:session/1234`. Clicking it makes Windows open the link, which
  starts `flockbar-menu.exe --open-session "flockbar:session/1234"`. That
  copy checks the link is exactly that shape, looks up the sessions running
  now, and if it's one of them asks PowerShell to bring its window forward
  (as in step 7), then exits without showing a second icon. It does the
  jump itself (rather than asking the running tray app) because Windows is
  strict about which programs may bring another window to the front, and
  one that a click has just started is the most likely to be allowed.
  Windows can still refuse; then the session's app flashes in the taskbar
  instead of coming forward.
- **Fallback.** If those registry entries aren't there (installed by an
  older `install.ps1`), or the link starts a different copy of Flockbar
  (say, this one was unzipped by hand), toasts are shown under Windows
  PowerShell's identity instead: they still appear, but clicking them does
  nothing.

**On Linux** the same program is a tray app. What's different there:

- **GTK underneath.** On Linux `tao`'s event loop is GTK's, and `tray-icon`
  shows the icon through AppIndicator (the StatusNotifierItem standard most
  Linux panels use). So the program is linked to GTK 3 and can't be a
  single static file like the command-line tool; it's built on an older
  Ubuntu so it runs on newer distributions too. The AppIndicator library is
  loaded when the icon is created; if it's missing, the app says which
  package to install and stops.
- **Where it shows.** KDE, Cinnamon, MATE, Xfce, Budgie and Ubuntu's GNOME
  show the icon. Other GNOME desktops need the AppIndicator extension.
- **Coloured icon and no tooltip.** The icon is the same dusty rose as on
  Windows. AppIndicator has no tooltips, so the "2 busy · CPU 23%" readout
  is set as the icon's label instead (shown beside it on panels that
  support labels, such as Ubuntu's); **Settings › Show CPU and GPU next to
  the icon** shortens it to the busy count.
- **Open at login** writes an autostart file,
  `~/.config/autostart/flockbar.desktop` (under `$XDG_CONFIG_HOME` if
  that's set), whose `Exec=` line runs this same program by its full path,
  quoted as the Desktop Entry spec asks
  ([`src/desktop_entry.rs`](../src/desktop_entry.rs)). Unticking deletes it.
- **Notifications** go through the desktop's `notify-send` command, run by
  full path with the text as separate arguments (no shell), stopped if it
  takes more than 5 seconds (a stuck notification service). If it isn't
  installed, the menu says notifications aren't available.
- **Settings and lock file** are in `~/.config/flockbar/` (or
  `$XDG_CONFIG_HOME/flockbar/`).
- **Jumping to a session** works on X11 with `wmctrl` or `xdotool`
  installed; on Wayland only the tmux pane is picked (see step 7).

The app is packaged by [`scripts/build-macos-app.sh`](../scripts/build-macos-app.sh):
the program goes in `Flockbar.app/Contents/MacOS/`, an `Info.plist`
describes it, it's signed "ad hoc" (no Apple certificate, but enough for
macOS to run it), and it's put in a `.dmg` with an Applications shortcut.

## Installing and uninstalling

| | macOS / Linux | Windows |
|---|---|---|
| **Install** | `install.sh` downloads the build for your processor from GitHub Releases, checks its SHA-256 checksum, and puts it in `~/.local/bin` (it swaps the new file into place, so it can update a copy that's running); on a Linux desktop it also installs the tray app (below) | `install.ps1` does the same into `%LOCALAPPDATA%\Programs\flockbar`, adds that to your user PATH, and adds an entry to Settings › Apps |
| **Uninstall** | `flockbar uninstall` deletes the program (and on Linux the tray app files below, if they belong to that install) | `flockbar uninstall` (or the Uninstall button in Settings › Apps) removes the program, its folder, its PATH entry and its Settings entry |
| **Menu bar / tray app** | macOS: drag `Flockbar.app` to Applications (or `brew install --cask dcodeaus/tap/flockbar`); to remove, quit it and drag it to the Bin. Linux: `install.sh` (on a desktop, or with `--with-tray`) puts `flockbar-menu` beside the command, a launcher in `~/.local/share/applications` and an icon in `~/.local/share/icons`; `flockbar uninstall` removes them and the autostart file (only ones pointing at that copy) | `install.ps1` installs `flockbar-menu.exe` beside the command, adds a Start menu shortcut, registers the `flockbar:` link type for clickable notifications, and starts it; `flockbar uninstall` removes it too, with its shortcut, startup entry and link type (only ones pointing at that copy) |

A **checksum** is a fingerprint of a file: if even one byte of the download
is different, the fingerprint won't match the published one and the
installer refuses to continue.

On Windows a running program can't delete itself, so `uninstall` starts a
small hidden PowerShell helper that waits for it to exit and then does the
removal. It only removes the folder (and its PATH entry) if nothing else is
in it, and only removes the Settings entry if it points at that same folder.

If you installed with Homebrew or cargo, `uninstall` tells you to use
`brew uninstall` or `cargo uninstall` instead, so those tools don't lose
track of what's installed. If the command came with the Mac app (inside
`Flockbar.app`, from the .dmg or `brew install --cask`), it leaves it alone
and says to remove the whole app instead: taking one file out of the app
would break it.

## Building it yourself

You need [Rust](https://rustup.rs) (on a Mac, `brew install rust` also works).

```sh
git clone https://github.com/DCodeAus/flockbar
cd flockbar

cargo test                                   # run the tests
cargo build --release                        # build the command-line tool
./target/release/flockbar             # run it (Windows: .\target\release\flockbar.exe)

sh scripts/build-macos-app.sh                # macOS: build the menu bar app + .dmg into dist/
open dist/Flockbar.app                # and start it
```

To install your own build: `cargo install --path . --root ~/.local`.

End-to-end check, which starts harmless stand-in "claude" and "codex"
programs and checks they're found:

```sh
sh scripts/smoke-test.sh target/release/flockbar                 # macOS / Linux
pwsh -File scripts/smoke-test.ps1 target\release\flockbar.exe    # Windows
```

## What it reads, and what it never does

**Reads:** the system's process list, with each process's CPU and memory
use; the `.json` files in Claude Code's `sessions` folder; each session's
current folder; tmux's pane list (if tmux is running); on macOS, the GPU
use (`ioreg`), battery and thermal state (`pmset`) and memory pressure
(`sysctl`); on Linux, the battery folder in `/sys`; the loaded models of
local model servers that are already running, asked over 127.0.0.1; if
Docker is installed and running, its list of containers and the programs in
them (`docker ps`, `docker top`, `docker inspect`);
which process is listening on a local model server's port, before asking
it anything (`lsof` on macOS, `/proc/net/tcp` on Linux, `netstat` on
Windows); Ghostty/iTerm/Terminal tab titles and ttys, tmux's attached
terminals (`tmux list-clients`) and, on Linux, the desktop's window list
(`wmctrl -lp` or `xdotool`), all only when you ask it to jump;
with `flockbar doctor`, the menu bar app's settings switches, how many days
the optional timeline holds and how many of its lines couldn't be read
(only the counts, not what's in them) and, on Windows, its
"start at sign-in" registry entry; with `flockbar today`, the optional
timeline's own files.

**Never:** reads the `.key` files or any conversation content; sends
anything off your computer (the only connections are to 127.0.0.1); starts
a model server; changes, stops or types into a session; needs admin rights.
The only things it changes are bringing a window forward when you ask
(inside tmux, that also selects the pane and may switch a terminal showing
tmux over to that session), turning "Open at login" on or off when you tick it, writing the optional
timeline when you've ticked that (on this computer only), adding to a
debug log file only if you set `FLOCKBAR_DEBUG` to that file's path, and
removing itself when you run `uninstall`. System tools are run by full path from the system
folders, so a look-alike program elsewhere on your PATH can't stand in for
them. See [SECURITY.md](../SECURITY.md) for the full list and how to report
a vulnerability.

## Known limits

- **Busy/idle/waiting is Claude Code only**, and **waiting** only from
  versions that report it (older ones go straight from busy to idle). Other tools don't publish their state, so
  they show `?`.
- **Ghostty exact-tab jumping depends on titles** (see step 7).
- **Jumping on Linux** brings the terminal's window forward, not a
  particular tab, and needs X11 plus `wmctrl` or `xdotool`. On Wayland it
  can't bring windows forward at all (only the tmux pane is picked).
- **Windows has no TTY**, so that column is always `-`, and jumping brings
  the app forward but can't pick a Windows Terminal tab.
- **The tray app on Linux** needs a panel that shows AppIndicator icons
  (GNOME needs an extension) and has no tooltip; jumping from it has the
  same limits as above. It's only built in CI on Intel/AMD; the ARM build
  is made at release time.
- **Sessions in Docker containers show less**: no busy/idle, no CPU or
  memory, and their PID is Docker's, not your computer's (step 5c).
- **GPU is one figure for the whole Mac.** macOS doesn't report GPU use per
  app. Not shown on Linux or Windows yet.
- **Battery isn't shown on Windows** yet; heat and memory pressure are
  macOS only.
- **LM Studio's models only show while its server is on** (Developer tab ›
  Start server); otherwise it's listed as "models unknown (server off)".
- **Sub-agents that run inside the main program aren't listed** (step 2,
  helper agents); only helpers with a process of their own are.
- **CPU per session is the session plus everything it started**, measured
  over the last refresh, so a short burst between refreshes can be missed.
- **A very quick finish can go unnoticed**: "waiting for you" is noticed by
  looking every few seconds, so a turn that ends and a new one that starts
  between two looks sends no notification (you were already there).
- **The today timeline is approximate**: it's only recorded while the menu
  bar / tray app runs, the app looks every few seconds, other tools than
  Claude Code show no turns, and a turn past midnight counts in both days.
- **The status file is Claude Code's internal format**, so a future version
  could change it; the program then shows blanks rather than breaking.
- **Unsigned app.** Without a paid Apple Developer ID, a downloaded app is
  blocked the first time; use System Settings › Privacy & Security › Open
  Anyway.

## Map of the code

| File | What it does |
|------|--------------|
| [`src/lib.rs`](../src/lib.rs) | Puts steps 1–5 together (`collect`) and defines a `Session` |
| [`src/procs.rs`](../src/procs.rs) | Step 1: reading the process list on each system (the `ps` fallback and Windows), and running other programs safely, with a time limit |
| [`src/procs/`](../src/procs/) | Step 1: reading the process list directly: `macos.rs` (the system calls `ps` uses), `linux.rs` (`/proc`) |
| [`src/agents.rs`](../src/agents.rs) | Step 2: the list of AI tools and how to spot them |
| [`src/helpers.rs`](../src/helpers.rs) | Step 2: helper agents, found from the process tree, and putting them under their parent |
| [`src/sessions.rs`](../src/sessions.rs) | Step 3: Claude Code's status files and the start-time check |
| [`src/host.rs`](../src/host.rs) | Step 4: walking up the parents to name the app |
| [`src/project.rs`](../src/project.rs) | Step 5: which project (git repository) a session is in, and grouping by it |
| [`src/table.rs`](../src/table.rs) | Step 6: drawing the table |
| [`src/text.rs`](../src/text.rs) | Step 6: cleaning control characters out of outside text before it's shown |
| [`src/focus.rs`](../src/focus.rs) | Step 7: jumping to a session |
| [`src/waiting.rs`](../src/waiting.rs) | Step 8: noticing when an agent finishes and is waiting for you |
| [`src/menu_layout.rs`](../src/menu_layout.rs) | Step 8: what the menu bar app's menu says (simple, or with details, and the Today lines) |
| [`src/timeline.rs`](../src/timeline.rs) | Step 8: the optional "today" timeline: recording changes, its files, and summing up a day |
| [`src/usage.rs`](../src/usage.rs) | Step 5b: CPU, GPU, memory, battery and heat |
| [`src/models.rs`](../src/models.rs) | Step 5b: local model servers (LM Studio, Ollama, llama.cpp) |
| [`src/containers.rs`](../src/containers.rs) | Step 5c: AI tools running inside Docker containers |
| [`src/main.rs`](../src/main.rs) | The command line: options, `--watch`, `focus`, `doctor`, `today`, `uninstall` |
| [`src/doctor.rs`](../src/doctor.rs) | `flockbar doctor`: the health report for bug reports |
| [`src/debug.rs`](../src/debug.rs) | The opt-in debug log (`FLOCKBAR_DEBUG=1`) |
| [`src/paths.rs`](../src/paths.rs) | Where Flockbar keeps its own files (settings, lock, timeline) on each system |
| [`src/uninstall.rs`](../src/uninstall.rs) | Removing the program again |
| [`src/session_link.rs`](../src/session_link.rs) | `flockbar:session/<pid>` links, which make Windows notifications clickable |
| [`src/desktop_entry.rs`](../src/desktop_entry.rs) | Linux launcher and autostart files: their `Exec=` quoting, and checking which program they start |
| [`src/fuzzing.rs`](../src/fuzzing.rs) | The "never crash" checks the fuzz tests in [`fuzz/`](../fuzz/) run on every parser of outside text (see [Fuzz testing](../CONTRIBUTING.md#fuzz-testing)) |
| [`src/bin/menu/`](../src/bin/menu/) | Step 8: the menu bar app (macOS) and tray app (Windows, Linux): `main.rs` (event loop), `view.rs` (the menu), `icon.rs`, `login.rs`, `settings.rs`, `notify.rs` |
| [`install.sh`](../install.sh) / [`install.ps1`](../install.ps1) | Installers (twins: keep them in step) |
| [`tests/`](../tests) | Integration tests: run the real program against stand-in sessions (see [Tests](../CONTRIBUTING.md#tests)) |
| [`benches/refresh.rs`](../benches/refresh.rs) | Benchmarks of the in-memory steps of a refresh, on made-up process lists (see [Performance](PERFORMANCE.md)) |
| [`scripts/windows-integration-test.ps1`](../scripts/windows-integration-test.ps1) | Installs a build on Windows and checks clickable notifications end to end, then uninstalls (run by [`windows-integration.yml`](../.github/workflows/windows-integration.yml)) |
| [`scripts/smoke-test.sh`](../scripts/smoke-test.sh) / [`.ps1`](../scripts/smoke-test.ps1) | End-to-end checks (twins) |
| [`scripts/linux-test-in-docker.sh`](../scripts/linux-test-in-docker.sh) | Runs the Linux build and checks in a Docker container, from a Mac |
| [`scripts/build-macos-app.sh`](../scripts/build-macos-app.sh) | Builds the menu bar `.app` and `.dmg` |
| [`scripts/make-icon.py`](../scripts/make-icon.py) / [`make-icon.sh`](../scripts/make-icon.sh) | Draws the app icon at every size and packs `assets/AppIcon.icns` |
| [`scripts/next-version.sh`](../scripts/next-version.sh) / [`test-next-version.sh`](../scripts/test-next-version.sh) | Picks the next release's version number, and checks it picks right |
| [`scripts/check-docs.sh`](../scripts/check-docs.sh) | Checks the docs' links, file paths and `flockbar` options still match the code |
| [`scripts/make-cask.sh`](../scripts/make-cask.sh) | Writes the Homebrew cask for each release |
| [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) | Runs every check on Linux, macOS and Windows for each change |
| [`.github/workflows/release.yml`](../.github/workflows/release.yml) | Once a week, if something changed and the checks passed on main, builds and publishes a new release (and the Homebrew cask) |
| [`.github/workflows/fuzz.yml`](../.github/workflows/fuzz.yml) | Runs the fuzz tests once a week |
| [`.github/workflows/pages.yml`](../.github/workflows/pages.yml) / [`scorecard.yml`](../.github/workflows/scorecard.yml) | Publishes the website in `site/`; runs the OpenSSF Scorecard security check |
