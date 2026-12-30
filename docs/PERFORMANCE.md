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
| **Refresh interval** | how often the work is repeated | `flockbar`: once; `--watch` and the menu bar / tray app: every 3 seconds (`REFRESH` in `src/bin/menu/main.rs`) | |

Other things add fixed costs: whether Docker is installed (Flockbar asks it
for containers), and how many sessions have no Claude Code status file
(their folder is looked up one at a time; see "What dominates" below).

## What a refresh does

From `snapshot` in `src/lib.rs`:

1. **Read the process list** from the operating system. On macOS and Linux
   that's two runs of `ps` (`src/procs.rs`); on Windows, the `sysinfo`
   library.
2. **Take CPU and memory readings** for every process (`src/usage.rs`, via
   `sysinfo`). A fresh reading needs two samples a moment apart, so a
   one-off `flockbar` waits 200 ms between them. The menu bar app and
   `--watch` keep their readings between refreshes and don't wait.
3. **In memory:** spot the AI tools in the list (`agents::identify`), link
   helpers to their parents (`helpers::find_parents`), work out the app
   each session lives in (`host::find_host`), and put the list in order.
4. **Per session:** read Claude Code's status files, and look up the folder
   of any session without one (`lsof` on macOS).
5. **Machine readings** (GPU, battery, heat, memory pressure: `ioreg`,
   `pmset`, `sysctl` on macOS), local model servers (a quick request to
   127.0.0.1) and Docker containers (`docker ps`, if Docker is installed).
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
   sampled with `ps -o rss,%cpu -p <pid>`, and total CPU time was read with
   `ps -o time` at the start and end.

## Results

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

The steps that only look at the sessions (N doesn't matter to them):

| S sessions | project::group | table | table by project | menu (simple) | menu (detailed) |
|-----------:|---------------:|------:|-----------------:|--------------:|----------------:|
| 5 | 0.7 µs | 16 µs | 15 µs | 12 µs | 7 µs |
| 50 | 48 µs | 131 µs | 179 µs | 305 µs | 179 µs |
| 200 | 712 µs | 541 µs | 1.4 ms | 3.7 ms | 1.5 ms |

### `flockbar --json` end to end

About 750 to 790 processes, 3 sessions, 10 runs, done twice about half an
hour apart (the second set in brackets):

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
| `ps` for the short columns | 59 ms |
| `ps` for the full command lines | 55 ms |
| `ioreg` (GPU) | 25 ms |
| `pmset -g batt` and `pmset -g therm` | 22 ms |
| `sysctl` (memory pressure) | 3 ms |
| Everything else: CPU and memory readings for every process, status files, folder lookups, model server checks, starting up | about 75 ms |
| In-memory work for this list (benchmarks, N = 1,000, S = 5) | 0.1 ms |

### Menu bar app at rest

Started as above and left alone. The samples were meant to be 5 seconds
apart, but on the busy machine the sampling loop itself ran slowly, so 24
samples covered 29 minutes rather than 2. That is a longer and more useful
test, but the gaps between samples are uneven.

| | Value |
|---|---:|
| Resident memory (RSS) | 78 to 83 MB (first sample 81 MB, last 78 MB) |
| `%cpu` per sample | 0.0 in 17 of 24 samples, highest 11.2 |
| Average CPU over the whole run | 1.6 s of CPU in 1,735 s: **0.09% of one core** |

Memory went up by about 2.5 MB in the first ten minutes and then dropped
back, so there's no sign of a leak. Most of the 78 to 83 MB is the macOS
menu and drawing libraries every menu bar app loads. The CPU figure is the
app's own work; the `ps`, `ioreg`, `pmset` and `docker` it runs each
refresh are separate processes and aren't included in it.

## What dominates

**The operating system, not Flockbar's own code.** On this Mac a one-off
`flockbar` takes about 0.58 s, and the in-memory work is about 0.1 ms of
that. The rest is the 200 ms CPU-sampling wait, running `ps` twice
(about 115 ms), `docker ps` when Docker is installed (about 135 ms), and
the machine readings. The menu bar app skips the wait but repeats the rest
every 3 seconds, which is still well under 1% of one core.

Ways to make it faster, if it ever matters, in order of payoff:

- Ask Docker less often than every refresh, or only when the Docker
  Desktop process is running.
- Read the process list with one `ps` call instead of two.
- Read machine readings (GPU, battery, heat) less often than sessions.

## How it scales

- **With N (processes):** linear. Detecting AI tools costs about 0.1 µs
  per process (480 µs for 5,000). `ps` itself also grows with N.
- **With S (sessions):** the walks up the process tree are capped at 64
  steps per session (`host::find_host`, `helpers::find_parents`), so
  linking grows linearly with S.
- **Grouping by project and laying out the menu grow faster than S.**
  `project::group` and the menu's session lines call
  `helpers::top_level` once per session, and each call builds a lookup
  table of every session again, so the cost grows with S squared: going
  from 50 to 200 sessions (4 times as many) made `project::group` 15 times
  slower and the simple menu 12 times slower. At 200 sessions the simple
  menu takes 3.7 ms, still small next to `ps`, and few people run more
  than a handful of sessions. If it ever needs fixing, build the parent
  table once and pass it in.

## Reproducing

```sh
# 1. The benchmarks (a few minutes; results also land in target/criterion)
cargo bench
cargo bench -- detect          # just one step

# 2. flockbar --json end to end
cargo build --locked --release
ps -A | wc -l                  # processes on the machine (minus 1 for the header)
for i in $(seq 10); do /usr/bin/time -l target/release/flockbar --json >/dev/null; done

# 3. The menu bar app at rest (macOS). An empty config folder means no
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
```

CI builds the benchmarks on every pull request (`cargo bench --no-run`, on
Linux) so they keep compiling, but doesn't run them: shared CI machines are
too noisy for timings.

## Caveats

- One machine, one day. A quieter Mac, an Intel Mac, Linux (which reads
  folders from `/proc` instead of running `lsof`) and Windows (no `ps`)
  will all differ. Numbers from other machines are welcome.
- The machine was busy during the measurements. That makes the
  end-to-end times a little slower than on an idle machine, and it slowed
  the menu app sampling loop (see above).
- The benchmark lists are made up. They follow real shapes, but a real
  machine can have longer command lines or deeper trees.
- The end-to-end breakdown times each outside command on its own, one
  after another, so it's an estimate of where the time goes, not a
  profile of one run.
- Only 3 sessions were running. Each extra session without a Claude Code
  status file adds one `lsof` run (macOS) to every refresh.
