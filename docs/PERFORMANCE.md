# Performance

How much work Flockbar does, what it costs, and how that changes as a
machine gets busier. The approach follows the "describe the load, then
measure" idea from *Designing Data-Intensive Applications*: first say which
numbers drive the cost, then measure against them.

## Load parameters

Three numbers decide how much work a refresh is:

| Parameter | What it is | Typical | Tested up to |
|-----------|------------|---------|--------------|
| **N** | processes on the machine | 400 to 1,000 on a Mac in daily use | 5,000 |
| **S** | AI coding sessions among them (helpers included) | 1 to 10 | 200 |
| **Refresh interval** | how often the work is repeated | `flockbar`: once; `--watch`: every 2 seconds (`-n` changes it); the menu bar / tray app: every 3 seconds (`REFRESH` in `src/bin/menu/main.rs`). Since v0.2.0 only sessions follow this; the slower readings have their own schedules (`src/schedule.rs`, see step 5 below) | |

Other things add fixed costs: whether Docker is installed (Flockbar asks it
for containers), and how many sessions have no Claude Code status file
(their folder is looked up one at a time; see "What dominates" below).

## What a refresh does

From `snapshot` in `src/lib.rs`:

1. **Read the process list** from the operating system (`src/procs.rs`).
   On macOS that's `sysctl` calls, the same ones `ps` makes
   (`src/procs/macos.rs`); on Linux, the files in `/proc`
   (`src/procs/linux.rs`); on Windows, the `sysinfo` library. Before
   v0.2.0, macOS and Linux ran `ps` twice instead, which is still the
   fallback if the direct reading fails (see "Before and after" below).
2. **Take CPU and memory readings** for every process (`src/usage.rs`, via
   `sysinfo`). A fresh reading needs two samples a moment apart, so a
   one-off `flockbar` waits 200 ms between them. The menu bar app and
   `--watch` keep their readings between refreshes and don't wait.
3. **In memory:** spot the AI tools in the list (`agents::identify`), link
   helpers to their parents (`helpers::find_parents`), work out the app
   each session lives in (`host::find_host`), and put the list in order.
4. **Status files and folders:** read Claude Code's status files (one pass
   over the folder), and look up the folder of any session without one
   (`lsof` on macOS, one run per session).
5. **Machine readings** (GPU, battery, heat, memory pressure: `ioreg`,
   `pmset`, `sysctl` on macOS), local model servers (a quick request to
   127.0.0.1) and Docker containers (`docker ps`, if Docker is installed).
   A one-off run takes all of these fresh. The menu bar app and `--watch`
   (through `Refresher` in `src/lib.rs`) take them on their own schedules
   (`src/schedule.rs`) and show the last values in between: machine
   readings every 15 seconds, or every 60 while no AI session is running;
   Docker every 30 seconds; and which models each server has loaded every
   15 seconds, asked on a background thread so a slow server never holds
   up the session list. Model servers' CPU and memory, like every
   session's, are fresh on every refresh.
6. **Show it:** the table (`table::render`), or the menu
   (`menu_layout::layout`), or JSON.

Steps 3 and 6 are pure in-memory work and are covered by the benchmarks.
The rest talks to the operating system and is measured end to end.

## Method

**Machine:** Apple M3 Pro (11 cores, 36 GB), macOS 27.2.1, Rust 1.101.0,
release build (`lto = true`, `codegen-units = 1`). The machine was in
normal use at the time (browser, editor, terminals; load average 8 to 20),
so the numbers are what a busy laptop sees, not a quiet one.

1. **Benchmarks** (`benches/refresh.rs`, with
   [criterion](https://docs.rs/criterion)). They build made-up process
   lists of N = 100, 1,000 and 5,000 holding S = 5, 50 and 200 sessions, in
   realistic shapes: terminal apps, login shells, `zsh`, native `claude`,
   Codex through its npm launcher, Gemini as a node script, Claude Code in
   VS Code, helpers started through `zsh -c`, an MCP server per session,
   and filler (system daemons, browser helpers, TypeScript servers, Python,
   idle shells). Process start times only go down along each chain, as on a
   real machine, so the walks up the tree go their full length. No real
   process is started and no file is read. Pairs that can't fit (50 or 200
   sessions in 100 processes) are skipped. Each number is criterion's
   middle estimate; its confidence range was within about 10% for most.
2. **`flockbar --json` end to end:**
   `/usr/bin/time -l target/release/flockbar --json >/dev/null`, 10 runs,
   with about 750 to 790 processes on the machine (`ps -A | wc -l`, minus
   the header line) and 3 sessions found. Docker was installed. Each
   outside command was also timed on its own (10 runs each) to see where
   the time goes.
3. **Menu bar app at rest:** the app from `sh scripts/build-macos-app.sh`,
   started with `CLAUDE_CONFIG_DIR` pointing at an empty folder and `HOME`
   at a scratch folder (so it doesn't clash with an installed copy's
   single-instance lock or settings). It still finds real `claude`
   processes by name; it just can't read their status. RSS and CPU were
   sampled with `ps -o rss,%cpu -p <pid>`, the app's total CPU time was
   read with `ps -o time` at the start and end, and a second run under
   `/usr/bin/time -l` counted the CPU of the commands it starts as well.

## Results

**At a glance (v0.2.0, this Mac):** a one-off `flockbar --json` takes about
0.47 s and 0.11 s of CPU, most of it the 200 ms CPU-sampling wait and
`docker ps`; the menu bar app and the commands it runs use about 3.5% of
one core, in about 79 MB of memory, and about a third less since the
slower readings got their own schedules (see "Before and after: reading
schedules"); the in-memory work for a typical machine is about 0.1 ms. The details follow. The tables under
"`flockbar --json` end to end" and "Menu bar app at rest" are the first
measurements, from before v0.2.0, when the process list still came from
`ps`; "Before and after" has the current numbers next to them.

### In-memory steps (benchmarks)

Time per call. "Detect" includes building the by-process-id and children
maps; "link" includes detect; "pipeline" is every in-memory step of a
refresh together (detect, link, building each session, ordering).

| N processes | S sessions | detect | link | pipeline |
|------------:|-----------:|-------:|-----:|---------:|
| 100 | 5 | 10 µs | 13 µs | 19 µs |
| 1,000 | 5 | 90 µs | 90 µs | 123 µs |
| 1,000 | 50 | 103 µs | 131 µs | 177 µs |
| 1,000 | 200 | 158 µs | 275 µs | 436 µs |
| 5,000 | 5 | 479 µs | 461 µs | 580 µs |
| 5,000 | 50 | 489 µs | 513 µs | 648 µs |
| 5,000 | 200 | 578 µs | 677 µs | 866 µs |

The steps that only look at the sessions (N doesn't matter to them),
after grouping and the menu were made linear (before in brackets, measured
the same day; see "Before and after"):

| S sessions | project::group | table | table by project | menu (simple) | menu (detailed) |
|-----------:|---------------:|------:|-----------------:|--------------:|----------------:|
| 5 | 0.6 µs (0.6 µs) | 13 µs | 16 µs (16 µs) | 10 µs (11 µs) | 7 µs (7 µs) |
| 50 | 7.5 µs (51 µs) | 120 µs | 156 µs (182 µs) | 100 µs (293 µs) | 65 µs (167 µs) |
| 200 | 28 µs (935 µs) | 470 µs | 609 µs (1.1 ms) | 390 µs (2.9 ms) | 256 µs (1.8 ms) |

The plain table didn't change (it doesn't group).

### `flockbar --json` end to end (before v0.2.0)

The first measurements, while the process list still came from `ps`. About
750 to 790 processes, 3 sessions, 10 runs, done twice about half an hour
apart (the second set in brackets). The current numbers are under "Before
and after".

| | median | range |
|---|---:|---:|
| Wall time | 0.58 s (0.58 s) | 0.54 to 0.85 s (0.55 to 0.88 s) |
| CPU time (user + system, first set) | 0.21 s | 0.19 to 0.23 s |
| Maximum resident set size | 30.7 MB (30.8 MB) | 30.4 to 30.9 MB |
| Peak memory footprint (private memory) | 4.9 MB (4.5 MB) | 4.3 to 5.0 MB |

The slow run in each set was the first one (programs not yet in the disk
cache). Resident set size counts the shared system libraries every
program maps in; the footprint is Flockbar's own memory. (MB here is
millions of bytes.)

Where the time goes, from timing each outside command on its own:

| Step | Median |
|------|-------:|
| Wait between the two CPU samples (one-off runs only) | 200 ms |
| `docker ps` (only when Docker is installed) | 136 ms |
| `ps` for the short columns (now replaced, see below) | 59 ms |
| `ps` for the full command lines (now replaced) | 55 ms |
| `ioreg` (GPU) | 25 ms |
| `pmset -g batt` and `pmset -g therm` | 22 ms |
| `sysctl` (memory pressure) | 3 ms |
| Everything else: CPU and memory readings for every process, status files, folder lookups, model server checks, starting up | about 75 ms |
| In-memory work for this list (benchmarks, N = 1,000, S = 5) | 0.1 ms |

### Menu bar app at rest (before v0.2.0)

The first measurements, with `ps`; the current ones are under "Before and
after". Started as above and left alone for 2 minutes, sampled every 5 seconds
(24 samples). It found the 3 real Claude Code sessions by name, without
their status files.

| | Value |
|---|---:|
| Resident memory (RSS) | 78 to 83 MB (first sample 83 MB, last 79 MB) |
| `%cpu` per sample | 0.0 to 7.6 |
| The app's own CPU | 1.46 s of CPU in 120 s: **1.2% of one core** |
| Including the commands it runs | 6.2 s of CPU in 62 s: **10% of one core** |

Memory didn't grow over the run, so there's no sign of a leak. Most of the
78 to 83 MB is the macOS menu and drawing libraries every menu bar app
loads.

The app's own CPU leaves out the `ps`, `ioreg`, `pmset`, `docker` and
`lsof` runs it starts every refresh, which are separate processes. The
second figure counts them too: it comes from a separate 62-second run
under `/usr/bin/time -l`, which adds up the CPU of the app and every
command it ran. Timing the CPU of each command on its own (10 runs each,
to about 5 ms):

| Command, per refresh | CPU |
|------|----:|
| `ps` for the short columns (now replaced) | 55 ms |
| `ps` for the full command lines (now replaced) | 50 ms |
| `docker ps` (only when Docker is installed) | 30 ms |
| `ioreg` (GPU) | 20 ms |
| `pmset -g batt` and `pmset -g therm` | 15 ms |
| `sysctl` (memory pressure) | under 5 ms |
| `lsof`, once per session without a Claude Code status file | 40 ms each |

So a refresh costs about 170 ms of CPU in outside commands, plus 40 ms for
each session without a status file. In this test all 3 sessions lacked
one (the empty config folder), which explains most of the gap up to 10%.
In normal use, with status files, the estimate was about 170 ms every 3
seconds plus the app's own 1.2%: **about 7% of one core**. The side-by-side
run below measured 6.3% for the same build.

### Before and after

Two changes came out of the numbers above: reading the process list
directly instead of running `ps` twice (macOS and Linux), and building the
lookups for grouping and the menu once per refresh instead of once per
session. Measured on the same Mac and day as each other, about 770 to 790
processes, 3 Claude Code sessions. "Before" is the build just before the
change; the two builds were run alternately (one-off runs) or side by side
(menu bar app) so both saw the same load.

**Reading the process list** (20 times each in one test process, release
build; `cargo test --release --lib matches_ps -- --ignored --nocapture`):

| | Before (`ps` twice) | After (direct) |
|---|---:|---:|
| Time per listing | 112 ms | 15 ms |
| CPU per listing | about 110 ms (in two `ps` processes) | about 15 ms (in Flockbar) |

**`flockbar --json`**, 10 runs each, alternating, after one untimed warm-up
run of each:

| | Before | After |
|---|---:|---:|
| Wall time, median | 0.55 s (0.53 to 0.57) | 0.47 s (0.44 to 0.47) |
| CPU time (user + system, with the commands it runs), median | 0.19 s | 0.11 s |
| Maximum resident set size | 30.6 MB | 30.8 MB |

The rest of a one-off run is mostly the 200 ms wait between CPU samples
and `docker ps`.

**Menu bar app**, both builds running side by side for 123 s under
`/usr/bin/time -l` (which adds up the CPU of the app and every command it
ran), with the Mac kept awake (`caffeinate -i`; an earlier attempt was
thrown away because the Mac slept part way through). Run twice: once with
status files for the 3 sessions, as in normal use, and once with an empty
config folder as in the first measurements, which adds an `lsof` per
session per refresh:

| | Before | After |
|---|---:|---:|
| With status files: the app and its commands | 7.7 s of CPU: **6.3% of one core** | 4.3 s: **3.5% of one core** |
| With status files: the app's own CPU | 1.4 s: 1.1% | 2.1 s: 1.7% |
| No status files: the app and its commands | 11.7 s: 9.5% | 8.8 s: 7.1% |
| Resident memory (RSS) at the end | 80 MB | 79 MB |

The app's own CPU goes up a little because it now does the listing itself,
but that's far less than the two `ps` processes it no longer starts. (The
status files were made up for the test: the right process ids and start
times, a placeholder name and folder.)

**What the direct listing gives up.** macOS shows a process's command line
only to its owner and to root, and `ps` is installed setuid root. So for
other users' processes, mostly system services, Flockbar now knows the
program's path but not its options. None of those are sessions or the apps
sessions live in. Comparing the two listings field by field on this Mac
(the `matches_ps` test), the parent, terminal, run time, name and path
agreed for every process of the user's own, and only those other users'
options differed. (One more small difference: `ps` writes control
characters in a command line as `\012` and so on; the direct listing keeps
them as they are. Command lines are never shown.)

### Before and after: reading schedules

The menu bar app used to run every outside command on every refresh.
Now only the session readings do (see step 5 under "What a refresh
does"). Measured the same way as above: both builds side by side for 122
s under `/usr/bin/time -l` with `caffeinate -i`, with status files for the
3 sessions (copies of the real ones), about 660 processes, Docker running
with 1 to 3 containers. The Mac was much busier than for the earlier
measurements (load average 20 to 40, from builds in other windows), which
makes every figure higher, so compare the two columns with each other
rather than with the tables above. Run twice:

| | Before (every refresh) | After (own schedules) |
|---|---:|---:|
| First run: the app and its commands | 5.05 s of CPU: **4.1% of one core** | 3.53 s: **2.9%** |
| Second run: the app and its commands | 6.39 s: **5.2%** | 3.75 s: **3.1%** |
| The app's own CPU (both runs) | 2.1 s: 1.7% | 2.3 to 2.4 s: 1.9% |
| The commands it starts (the difference) | 3.0 to 4.3 s | 1.2 to 1.5 s |
| Resident memory (RSS) at the end | 72 to 78 MB | 76 to 80 MB |

The commands the app starts use about 60% less CPU, and the app as a
whole about a third less. The app's own CPU and memory are a little
higher (it keeps the last readings, and the side-by-side runs differ by
about this much anyway).

Model servers: before, a refresh waited for every server in turn, up to
2 seconds for `lsof` and about 2.3 seconds for the server's reply, so a
slow or stuck server could hold the session list back by several
seconds. Now the menu bar app and `--watch` never wait for them, and a
one-off run asks them all at once, so it waits only for the slowest.
(No model server was running for these measurements, so this isn't in
the table; the `model_servers_are_asked_in_the_background_on_schedule`
test checks a refresh returns at once.)

**`flockbar --json`** is unchanged, as it should be (it still takes every
reading fresh): 10 runs each, alternating, median 0.40 s before and 0.39
s after (0.34 to 0.52 s and 0.34 to 0.44 s), 0.11 s of CPU both.

## What dominates

**The operating system, not Flockbar's own code.** On this Mac a one-off
`flockbar` takes about 0.47 s, and the in-memory work is about 0.1 ms of
that. The rest is the 200 ms CPU-sampling wait, `docker ps` when Docker
is installed (about 135 ms), the machine readings, and reading the process
list (about 15 ms, down from about 115 ms for the two `ps` runs it
replaced).

The menu bar app skips the wait. With the process list read directly,
the app and its commands used about 3.5% of one core in normal use, down
from about 6%; taking the machine readings, Docker and model servers on
their own schedules cut the commands it starts by about 60% more.

Ways to make it cheaper still, roughly in order of payoff:

- Remember each session's folder instead of running `lsof` for it on
  every refresh (a process's folder rarely changes).
- Read the GPU, battery and heat through the system's own interfaces
  instead of running `ioreg` and `pmset`.

(Done in v0.2.0: asking Docker every 30 seconds instead of every refresh,
and taking machine readings less often than sessions.)

## How it scales

- **With N (processes):** linear. Detecting AI tools costs about 0.1 µs
  per process (480 µs for 5,000). Reading the process list also grows with
  N: on macOS it reads one command line per process.
- **With S (sessions):** the walks up the process tree are capped at 64
  steps per session (`host::find_host`, `helpers::find_parents`), so
  linking grows linearly with S.
- **Grouping by project and laying out the menu** are linear in S. They
  used to grow with S squared: `project::group` and the menu's session
  lines called `helpers::top_level` once per session, and each call built
  a lookup table of every session again (and the project view of the
  table searched the list for each row). Going from 50 to 200 sessions
  made `project::group` about 18 times slower and the simple menu 10 times
  slower. Now `helpers::Tree` and the other lookups are built once per
  call, and the same step takes about 4 times as long for 4 times the
  sessions (see the table above). A property test checks the results are
  the same as the old code's on random session lists.

## Reproducing

```sh
# 1. The benchmarks (a few minutes; results also land in target/criterion)
cargo bench
cargo bench -- detect          # just one step

# 2. The process list, read directly and through ps, compared field by
#    field and timed (macOS)
cargo test --release --lib matches_ps -- --ignored --nocapture

# 3. flockbar --json end to end
cargo build --locked --release
ps -A | wc -l                  # processes on the machine (minus 1 for the header)
for i in $(seq 10); do /usr/bin/time -l target/release/flockbar --json >/dev/null; done

# 4. The menu bar app at rest (macOS). Keep the Mac awake for the whole
#    run (caffeinate -i in front of the commands below), or a sleep in the
#    middle makes the CPU share look smaller than it is. An empty config folder means no
#    status files; a separate HOME keeps it apart from an installed copy.
sh scripts/build-macos-app.sh
scratch=$(mktemp -d)
mkdir -p "$scratch/home" "$scratch/claude"
HOME="$scratch/home" CLAUDE_CONFIG_DIR="$scratch/claude" \
  ./dist/Flockbar.app/Contents/MacOS/flockbar-menu &
pid=$!
ps -o time= -p "$pid"          # CPU time so far
for i in $(seq 24); do ps -o rss=,%cpu= -p "$pid"; sleep 5; done
ps -o time= -p "$pid"
kill "$pid"                    # only the copy started above

# The app plus every command it starts: let it run a minute, then quit it
# (Quit in its menu, or kill the flockbar-menu process this started).
HOME="$scratch/home" CLAUDE_CONFIG_DIR="$scratch/claude" \
  /usr/bin/time -l ./dist/Flockbar.app/Contents/MacOS/flockbar-menu
```

CI builds the benchmarks on every pull request (`cargo bench --no-run`, on
Linux) so they keep compiling, but doesn't run them: shared CI machines are
too noisy for timings.

## Caveats

- One machine, one day. A quieter Mac, an Intel Mac, Linux (which reads
  processes and folders from `/proc` instead of running `ps` and `lsof`)
  and Windows (`sysinfo`) will all differ. The Linux listing hasn't been
  timed yet. Numbers from other machines are welcome.
- The machine was busy during the measurements. That makes the
  end-to-end times a little slower than on an idle machine.
- CPU times of the outside commands come from the system's process
  accounting, which counts in steps of a few milliseconds, so treat them
  as rough.
- The benchmark lists are made up. They follow real shapes, but a real
  machine can have longer command lines or deeper trees.
- The end-to-end breakdown times each outside command on its own, one
  after another, so it's an estimate of where the time goes, not a
  profile of one run.
- Only 3 sessions were running. Each extra session without a Claude Code
  status file adds one `lsof` run (macOS) to every refresh.
- The reading-schedule measurements were taken on a much busier Mac than
  the others, and with other people's Docker containers starting and
  stopping, so their two columns are fair to compare with each other but
  not with the earlier tables.
