//! Benchmarks for the in-memory steps of a refresh.
//!
//! Every refresh (once for `flockbar`, every 3 seconds in the menu bar app)
//! reads the process list from the operating system and then works through
//! it in memory. This file measures only the in-memory part, on made-up
//! process lists, so the numbers don't depend on what happens to be running
//! on the machine. No real process is started and no file is read.
//! docs/PERFORMANCE.md has the results and the real-world measurements.
//!
//! The load parameters (see docs/PERFORMANCE.md):
//!   N  processes on the machine: 100, 1,000 and 5,000
//!   S  AI coding sessions among them: 5, 50 and 200
//!
//! Not every pair is possible: each session brings a few processes of its
//! own (terminal shell, the agent, an MCP server), so 50 or 200 sessions
//! don't fit in 100 processes. Those pairs are skipped.
//!
//! The steps measured, and the public function each one goes through:
//!   detect    agents::identify on every process, plus the "started by the
//!             same tool" check, as in the first pass of lib.rs's `take`
//!             (building the by-pid and children maps is included)
//!   link      helpers::find_parents (helper agents) and host::find_host
//!             (which app each session lives in)
//!   pipeline  detect + link + building each Session + helpers::order: the
//!             whole in-memory part of a refresh, minus CPU and memory
//!             readings, status files and folders, which need the real OS
//!   group     project::group, for `--by-project`
//!   table     table::render and table::render_by_project
//!   menu      menu_layout::layout, simple and detailed
//!
//! Run them with: cargo bench
//! Just one step: cargo bench -- detect

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use flockbar::menu_layout::{self, Options};
use flockbar::procs::Proc;
use flockbar::usage::{Machine, Usage};
use flockbar::{agents, helpers, host, project, table, Session};
use std::collections::{HashMap, HashSet};
use std::hint::black_box;
use std::time::Duration;

/// Process counts to try.
const PROCS: [usize; 3] = [100, 1_000, 5_000];
/// Session counts to try.
const SESSIONS: [usize; 3] = [5, 50, 200];

/// Builds a made-up but realistic process list, one process at a time.
///
/// The shapes follow what a real Mac shows: launchd (pid 1) at the top,
/// terminal and editor apps under it, a login shell and zsh under each
/// terminal tab, and the agent under that. Times only go down along a chain
/// (a parent always started before its child), because flockbar stops
/// walking up a chain when they don't, and a list that broke that rule
/// would make the walks look cheaper than they are.
struct World {
    procs: Vec<Proc>,
    next_pid: u32,
}

impl World {
    fn new() -> Self {
        World {
            procs: Vec::new(),
            next_pid: 100,
        }
    }

    /// Add one process and return its id.
    fn add(&mut self, ppid: u32, elapsed: u64, exe: &str, args: &str, tty: Option<&str>) -> u32 {
        let pid = self.next_pid;
        self.next_pid += 1;
        self.procs.push(Proc {
            pid,
            ppid,
            tty: tty.map(str::to_string),
            elapsed,
            name: exe.rsplit('/').next().unwrap_or(exe).to_string(),
            exe: exe.to_string(),
            args: args.to_string(),
        });
        pid
    }
}

/// A process list of `n` processes holding `s` sessions, or None if they
/// don't fit.
///
/// Sessions cycle through ten shapes, so every size has the same mix:
///   0-4  a native `claude` in a terminal tab (Ghostty, iTerm2, Terminal)
///   5    Codex started through its npm launcher (`node .../@openai/codex`),
///        which starts the native `codex` as a child (not a second session)
///   6    Gemini run as a node script (`node /usr/local/bin/gemini`)
///   7    `claude` started by VS Code's extension host (no terminal)
///   8    a helper: `zsh -c` then `claude -p` under an earlier session
///   9    a helper: `codex exec` straight under an earlier session
/// Each session also runs one MCP server (a long node command line, which
/// is the slowest case for agents::identify). The rest of the list is
/// filler: system daemons, browser helpers, language servers, Python and
/// idle shells.
fn build(n: usize, s: usize) -> Option<Vec<Proc>> {
    let mut w = World::new();
    w.procs.push(Proc {
        pid: 1,
        ppid: 0,
        tty: None,
        elapsed: 900_000,
        name: "launchd".into(),
        exe: "/sbin/launchd".into(),
        args: "/sbin/launchd".into(),
    });
    let app = 800_000;
    let terminals = [
        w.add(
            1,
            app,
            "/Applications/Ghostty.app/Contents/MacOS/ghostty",
            "/Applications/Ghostty.app/Contents/MacOS/ghostty",
            None,
        ),
        w.add(
            1,
            app,
            "/Applications/iTerm.app/Contents/MacOS/iTerm2",
            "/Applications/iTerm.app/Contents/MacOS/iTerm2",
            None,
        ),
        w.add(
            1,
            app,
            "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
            "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
            None,
        ),
    ];
    let code = w.add(
        1,
        app,
        "/Applications/Visual Studio Code.app/Contents/MacOS/Electron",
        "/Applications/Visual Studio Code.app/Contents/MacOS/Electron",
        None,
    );
    let ext_host = w.add(
        code,
        app,
        "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Plugin).app/Contents/MacOS/Code Helper (Plugin)",
        "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Plugin).app/Contents/MacOS/Code Helper (Plugin) --type=utility",
        None,
    );
    let chrome = w.add(
        1,
        app,
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        None,
    );

    // The most recent top-level Claude Code session, for helpers to hang off.
    let mut last_claude = None;
    for i in 0..s {
        // Newer sessions have been running for less time.
        let e = 700_000 - (i as u64) * 100;
        let tty = format!("ttys{:03}", i % 1000);
        let tty = Some(tty.as_str());
        let mcp_parent = match i % 10 {
            kind @ 0..=6 => {
                let term = terminals[i % terminals.len()];
                let login = w.add(term, e, "/usr/bin/login", "login -pfl dev /bin/zsh", tty);
                let zsh = w.add(login, e, "/bin/zsh", "-zsh", tty);
                match kind {
                    5 => {
                        let launcher = w.add(
                            zsh,
                            e - 10,
                            "/opt/homebrew/bin/node",
                            "node /opt/homebrew/lib/node_modules/@openai/codex/bin/codex.js",
                            tty,
                        );
                        w.add(
                            launcher,
                            e - 11,
                            "/opt/homebrew/lib/node_modules/@openai/codex/vendor/codex",
                            "codex",
                            tty,
                        )
                    }
                    6 => w.add(
                        zsh,
                        e - 10,
                        "/opt/homebrew/bin/node",
                        "node --no-warnings /usr/local/bin/gemini",
                        tty,
                    ),
                    _ => {
                        let c = w.add(zsh, e - 10, "/Users/dev/.local/bin/claude", "claude", tty);
                        last_claude = Some(c);
                        c
                    }
                }
            }
            7 => w.add(
                ext_host,
                e - 10,
                "/Users/dev/.vscode/extensions/anthropic.claude-code/resources/native-binary/claude",
                "claude --output-format stream-json",
                None,
            ),
            8 => {
                let parent = last_claude?;
                let pe = w.procs.iter().find(|p| p.pid == parent)?.elapsed;
                let sh = w.add(parent, pe - 1, "/bin/zsh", "/bin/zsh -c claude -p 'review the diff'", tty);
                w.add(sh, pe - 2, "/Users/dev/.local/bin/claude", "claude -p review the diff", tty)
            }
            _ => {
                let parent = last_claude?;
                let pe = w.procs.iter().find(|p| p.pid == parent)?.elapsed;
                w.add(
                    parent,
                    pe - 3,
                    "/opt/homebrew/bin/codex",
                    "codex exec 'write the tests'",
                    tty,
                )
            }
        };
        let me = w.procs.last().map(|p| p.elapsed).unwrap_or(1) - 1;
        w.add(
            mcp_parent,
            me,
            "/opt/homebrew/bin/node",
            "node /Users/dev/.npm/_npx/4b2c9a/node_modules/@modelcontextprotocol/server-filesystem/dist/index.js /Users/dev/code",
            None,
        );
    }

    if w.procs.len() > n {
        return None;
    }

    // Filler up to n processes, in a fixed mix so every run is the same.
    let mut i = 0;
    while w.procs.len() < n {
        let e = 600_000 - (i as u64 % 50_000);
        match i % 20 {
            0..=11 => {
                let daemon = format!("/usr/libexec/daemon{i}d");
                w.add(1, e, &daemon, &daemon, None);
            }
            12..=14 => {
                w.add(
                    chrome,
                    e,
                    "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)",
                    "Google Chrome Helper (Renderer) --type=renderer --lang=en-AU --num-raster-threads=4 --enable-zero-copy",
                    None,
                );
            }
            15 | 16 => {
                w.add(
                    ext_host,
                    e,
                    "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Plugin).app/Contents/MacOS/node",
                    "node /Applications/Visual Studio Code.app/Contents/Resources/app/extensions/node_modules/typescript/lib/tsserver.js --serverMode partialSemantic --useInferredProjectPerProjectRoot --disableAutomaticTypingAcquisition --cancellationPipeName /var/folders/xy/T/vscode-typescript501/tscancellation-1.tmp*",
                    None,
                );
            }
            17 => {
                w.add(
                    1,
                    e,
                    "/opt/homebrew/bin/python3",
                    "python3 -m http.server 8000 --directory /Users/dev/code/site",
                    None,
                );
            }
            _ => {
                let tty = format!("ttys{:03}", 500 + i % 400);
                let term = terminals[i % terminals.len()];
                w.add(term, e, "/bin/zsh", "-zsh", Some(&tty));
            }
        }
        i += 1;
    }
    Some(w.procs)
}

/// The maps every later step looks things up in, built the way lib.rs's
/// `take` (behind `snapshot`) builds them.
fn index(procs: &[Proc]) -> (HashMap<u32, Vec<u32>>, HashMap<u32, &Proc>) {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs {
        children.entry(p.ppid).or_default().push(p.pid);
    }
    let by_pid = procs.iter().map(|p| (p.pid, p)).collect();
    (children, by_pid)
}

/// The first pass of lib.rs's `take`: which processes are sessions.
/// (Without status files, so a same-tool child is always skipped.)
fn detect<'a>(
    procs: &'a [Proc],
    by_pid: &HashMap<u32, &Proc>,
) -> Vec<(&'a Proc, &'static agents::Agent)> {
    let mut found = Vec::new();
    for p in procs {
        let Some(agent) = agents::identify(p) else {
            continue;
        };
        let parent_same = by_pid
            .get(&p.ppid)
            .and_then(|pp| agents::identify(pp))
            .is_some_and(|pa| pa.id == agent.id);
        if !parent_same {
            found.push((p, agent));
        }
    }
    found
}

/// Everything in memory, from a process list to the ordered sessions. The
/// steps and their order follow lib.rs's `take`; CPU and memory, status
/// files and folders are left out (they need the real OS) and filled with
/// made-up values. Projects are spread over about a quarter as many
/// folders as there are sessions.
fn pipeline(procs: &[Proc]) -> Vec<Session> {
    let (_children, by_pid) = index(procs);
    let tmux = HashMap::new();
    let found = detect(procs, &by_pid);
    let pids: Vec<u32> = found.iter().map(|(p, _)| p.pid).collect();
    let parents = helpers::find_parents(&pids, &by_pid);
    let projects = (found.len() / 4).max(1);
    let mut out = Vec::with_capacity(found.len());
    for (i, (p, agent)) in found.into_iter().enumerate() {
        let host = host::find_host(p, &by_pid, &tmux);
        let project_dir = format!("/Users/dev/code/project-{}", i % projects);
        out.push(Session {
            pid: p.pid,
            parent_pid: parents.get(&p.pid).copied(),
            agent: agent.id.into(),
            agent_name: agent.name.into(),
            app: host.label.clone(),
            tty: p.tty.clone(),
            status: if i % 3 == 0 { "busy" } else { "idle" }.into(),
            name: format!("session {i}: fix the flaky test"),
            cwd: format!("{project_dir}/src"),
            project: project::name(&project_dir),
            project_dir,
            uptime_secs: p.elapsed,
            version: "2.1.0".into(),
            kind: "interactive".into(),
            entrypoint: "cli".into(),
            session_id: format!("00000000-0000-0000-0000-{i:012}"),
            usage: Usage {
                cpu_percent: (i % 40) as f32 * 2.5,
                memory_bytes: 300_000_000 + i as u64 * 1_000_000,
            },
            host,
        });
    }
    out.sort_by_key(|s| (s.uptime_secs, s.pid));
    helpers::order(out)
}

/// Made-up machine readings for the table's and menu's last lines.
fn machine() -> Machine {
    Machine {
        cpu_percent: 23.5,
        cores: 11,
        memory_used_bytes: 24_000_000_000,
        memory_total_bytes: 36_000_000_000,
        gpu_percent: Some(12.0),
        memory_pressure: Some("normal".into()),
        battery: None,
        thermal: Some("normal".into()),
    }
}

/// Shorter runs than criterion's default, so `cargo bench` takes a few
/// minutes rather than half an hour. The steps are steady enough for this.
fn config() -> Criterion {
    Criterion::default()
        .sample_size(30)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2))
}

/// The steps that work over the whole process list, for every (N, S) pair
/// that fits.
fn per_process(c: &mut Criterion) {
    for (step, run) in [
        ("detect", run_detect as fn(&[Proc]) -> usize),
        ("link", run_link),
        ("pipeline", |p: &[Proc]| pipeline(p).len()),
    ] {
        let mut g = c.benchmark_group(step);
        for n in PROCS {
            for s in SESSIONS {
                let Some(procs) = build(n, s) else { continue };
                // Check the made-up list really holds S sessions, so the
                // labels can be trusted.
                assert_eq!(pipeline(&procs).len(), s, "n={n} s={s}");
                g.bench_with_input(
                    BenchmarkId::new(format!("n{n}"), format!("s{s}")),
                    &procs,
                    |b, p| b.iter(|| run(black_box(p))),
                );
            }
        }
        g.finish();
    }
}

/// Index and detect; returns how many sessions were found.
fn run_detect(procs: &[Proc]) -> usize {
    let (children, by_pid) = index(procs);
    black_box(&children);
    detect(procs, &by_pid).len()
}

/// Helper and app links for already-detected sessions.
fn run_link(procs: &[Proc]) -> usize {
    let (_, by_pid) = index(procs);
    let found = detect(procs, &by_pid);
    let pids: Vec<u32> = found.iter().map(|(p, _)| p.pid).collect();
    let tmux = HashMap::new();
    let parents = helpers::find_parents(&pids, &by_pid);
    let hosts: HashSet<String> = found
        .iter()
        .map(|(p, _)| host::find_host(p, &by_pid, &tmux).label)
        .collect();
    parents.len() + hosts.len()
}

/// The steps that only see the sessions, for each S (N doesn't matter to
/// them, so 5,000 processes are used for all three).
fn per_session(c: &mut Criterion) {
    let m = machine();
    let lists: Vec<(usize, Vec<Session>)> = SESSIONS
        .iter()
        .map(|&s| (s, pipeline(&build(5_000, s).expect("fits"))))
        .collect();

    let mut g = c.benchmark_group("group");
    for (s, sessions) in &lists {
        g.bench_with_input(
            BenchmarkId::from_parameter(format!("s{s}")),
            sessions,
            |b, ss| b.iter(|| project::group(black_box(ss)).len()),
        );
    }
    g.finish();

    let mut g = c.benchmark_group("table");
    for (s, sessions) in &lists {
        g.bench_with_input(
            BenchmarkId::new("plain", format!("s{s}")),
            sessions,
            |b, ss| b.iter(|| table::render(black_box(ss), 160, true, Some(&m)).len()),
        );
        g.bench_with_input(
            BenchmarkId::new("by_project", format!("s{s}")),
            sessions,
            |b, ss| b.iter(|| table::render_by_project(black_box(ss), 160, true, Some(&m)).len()),
        );
    }
    g.finish();

    let mut g = c.benchmark_group("menu");
    for (s, sessions) in &lists {
        for (label, details) in [("simple", false), ("detailed", true)] {
            let opts = Options {
                cpu_gpu_in_title: true,
                details_in_menu: details,
            };
            g.bench_with_input(
                BenchmarkId::new(label, format!("s{s}")),
                sessions,
                |b, ss| {
                    b.iter(|| {
                        menu_layout::layout(black_box(ss), &[], Some(&m), opts)
                            .lines()
                            .count()
                    })
                },
            );
        }
    }
    g.finish();
}

criterion_group! {
    name = benches;
    config = config();
    targets = per_process, per_session
}
criterion_main!(benches);
