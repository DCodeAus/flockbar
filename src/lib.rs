//! The shared core of flockbar: finding AI coding sessions and the
//! apps they live in. Both programs use it:
//!   * `flockbar`       the command-line tool (src/main.rs)
//!   * `flockbar-menu`  the menu bar app (src/bin/menu/main.rs)
//!
//! The work is split into small files:
//!   agents.rs    which AI tools we recognise and how to spot them
//!   procs.rs     reading the process list
//!   sessions.rs  reading Claude Code's own status files
//!   host.rs      working out which app each session lives in
//!   focus.rs     bringing a session's window to the front
//!   usage.rs     CPU, GPU and memory per session and for the machine, battery, heat
//!   models.rs    local model servers (LM Studio, Ollama, llama.cpp)
//!   containers.rs  sessions inside Docker containers, if Docker is running
//!   schedule.rs  how often the menu app and --watch take each kind of reading
//!   project.rs   which project (git repository) each session is working in
//!   helpers.rs   helper agents: sessions started by another session
//!   waiting.rs   noticing when an agent finishes and is waiting for you
//!   session_link.rs  flockbar:session/<pid> links (clickable Windows notifications)
//!   menu_layout.rs  what the menu bar app's menu says (simple or detailed)
//!   table.rs     drawing the table for the command-line tool
//!   text.rs      cleaning control characters out of text before it's shown
//!   timeline.rs  the optional "today" timeline (menu app records, `flockbar today` reads)
//!   doctor.rs    `flockbar doctor`: a health report for bug reports
//!   paths.rs     where Flockbar keeps its own files (settings, lock, timeline)
//!   debug.rs     the opt-in debug log (FLOCKBAR_DEBUG=1)
//!   desktop_entry.rs  Linux launcher and autostart files (tray app, uninstall)
//!   fuzzing.rs   checks run on random input by the fuzz tests (fuzz/) and `cargo test`

// `unsafe` is only allowed where a function opts in, with a reason (the
// process-list readers in src/procs/). Cargo.toml's [lints.rust] denies it
// for the whole package too. See ARCHITECTURE.md.
#![deny(unsafe_code)]

pub mod agents;
pub mod containers;
pub mod debug;
pub mod desktop_entry;
pub mod doctor;
pub mod focus;
// Entry points for the fuzz tests in fuzz/. Only built for them (the
// `fuzzing` feature) and for `cargo test`, so it isn't part of the API.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing;
pub mod helpers;
pub mod host;
pub mod menu_layout;
pub mod models;
pub mod paths;
pub mod procs;
pub mod project;
pub mod schedule;
pub mod session_link;
pub mod sessions;
pub mod table;
pub mod text;
pub mod timeline;
pub mod usage;
pub mod waiting;

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// One running session.
#[derive(Serialize, Clone, Debug)]
pub struct Session {
    pub pid: u32,
    /// If another session started this one (a helper agent, see
    /// helpers.rs), that session's process id; otherwise None, which is
    /// `"parent_pid": null` in `--json`. It's the nearest session above,
    /// so a helper's helper names the helper.
    pub parent_pid: Option<u32>,
    /// Which tool: "claude", "codex", "gemini", ...
    pub agent: String,
    /// Its friendly name: "Claude Code", "Codex CLI", ...
    pub agent_name: String,
    pub app: String,
    pub tty: Option<String>,
    /// "busy" / "idle" for Claude Code, or "waiting" (newer versions: blocked
    /// until you answer, at a permission prompt, say), passed on as Claude
    /// Code wrote it, so a status added later still shows. Other tools
    /// don't publish this, so it's "?" for them rather than a guess.
    pub status: String,
    pub name: String,
    pub cwd: String,
    /// The project it's working in: the name of the git repository that
    /// holds `cwd` (or of `cwd` itself outside a repository), e.g.
    /// "flockbar". See project.rs.
    pub project: String,
    /// That project's folder.
    pub project_dir: String,
    pub uptime_secs: u64,
    pub version: String,
    pub kind: String,
    pub entrypoint: String,
    pub session_id: String,
    /// CPU and memory of the session and everything it started, except
    /// its helper agents, which have their own rows. Adding up every row
    /// gives each process once.
    #[serde(flatten)]
    pub usage: usage::Usage,
    /// Details used to bring the session's window forward; not printed.
    #[serde(skip)]
    pub host: host::Host,
}

/// Find every AI coding session running right now, newest first.
/// `only` limits it to one tool, e.g. Some("claude").
///
/// This takes a fresh CPU reading (a fifth of a second). Programs that
/// refresh repeatedly should keep a `Refresher` (or at least a
/// `usage::Sampler` for `collect_with`) instead, so CPU is measured over the
/// time between calls.
pub fn collect(only: Option<&str>) -> Vec<Session> {
    collect_with(only, &mut usage::Sampler::new())
}

/// Like `collect`, using (and updating) the given sampler.
pub fn collect_with(only: Option<&str>, sampler: &mut usage::Sampler) -> Vec<Session> {
    snapshot(only, sampler).sessions
}

/// Everything at one moment: AI coding sessions, local model servers, and
/// the machine's readings.
pub struct Snapshot {
    pub sessions: Vec<Session>,
    pub models: Vec<models::ModelServer>,
    pub machine: usage::Machine,
}

/// Take a full snapshot, using (and updating) the given sampler. Every
/// reading is taken fresh, which suits a one-off run (`flockbar`,
/// `--json`, `doctor`). Programs that refresh over and over use a
/// `Refresher`, which takes the slower readings less often.
pub fn snapshot(only: Option<&str>, sampler: &mut usage::Sampler) -> Snapshot {
    take(only, sampler, None, Instant::now())
}

/// Keeps everything needed between refreshes for programs that refresh
/// over and over (the menu bar app and `flockbar --watch`): the CPU
/// sampler, and the slower readings with when they were taken. Sessions
/// are found afresh every time; the rest follows schedule.rs.
#[derive(Default)]
pub struct Refresher {
    sampler: usage::Sampler,
    kept: Kept,
    /// The wall-clock time of the last snapshot, to notice a sleep
    /// (see `schedule::woke_up`).
    last_wall: Option<SystemTime>,
}

impl Refresher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Make every reading due, so the next snapshot takes them all again
    /// (the menu's "Refresh now"). Model servers are still asked in the
    /// background: a new round starts at once, unless one is under way.
    pub fn take_all_next(&mut self) {
        self.kept.slow.expire();
        self.kept.docker.expire();
        self.kept.models.last = None;
    }

    /// Take a snapshot: sessions fresh, other readings when they're due.
    /// Never waits for a model server (see `ModelAnswers`).
    pub fn snapshot(&mut self, only: Option<&str>) -> Snapshot {
        let wall = SystemTime::now();
        if schedule::woke_up(self.last_wall, wall) {
            self.take_all_next();
        }
        self.last_wall = Some(wall);
        take(
            only,
            &mut self.sampler,
            Some(&mut self.kept),
            Instant::now(),
        )
    }
}

/// The readings a `Refresher` keeps between refreshes.
#[derive(Default)]
struct Kept {
    slow: schedule::Cached<usage::SlowReadings>,
    /// Every session in Docker containers, whatever `only` says (it's
    /// applied each time they're used).
    docker: schedule::Cached<Vec<Session>>,
    models: ModelAnswers,
}

/// Local model servers' answers, asked on a background thread so a slow or
/// stuck server never holds up a refresh. Each refresh shows the latest
/// answers; a server seen for the first time shows "checking" until its
/// answer arrives (normally by the next refresh).
#[derive(Default)]
struct ModelAnswers {
    answers: HashMap<models::Key, models::Answer>,
    /// The round of asks under way, if any: which servers, and the thread.
    asking: Option<(
        Vec<models::Key>,
        std::thread::JoinHandle<Vec<models::Answer>>,
    )>,
    /// When the last round started.
    last: Option<Instant>,
}

impl ModelAnswers {
    /// Pick up finished answers, start a new round if one is due (or a new
    /// server has appeared), and forget servers that have gone. Returns
    /// each server's answer, in the same order as `found`.
    fn update(&mut self, found: &[models::Found], now: Instant) -> Vec<Option<models::Answer>> {
        if self.asking.as_ref().is_some_and(|(_, t)| t.is_finished()) {
            if let Some((keys, thread)) = self.asking.take() {
                let answers = thread
                    .join()
                    .unwrap_or_else(|_| vec![Err("couldn't ask".into()); keys.len()]);
                self.answers = keys.into_iter().zip(answers).collect();
            }
        }
        let keys: Vec<models::Key> = found.iter().map(models::Found::key).collect();
        let new_server = keys.iter().any(|k| !self.answers.contains_key(k));
        // Only one round at a time: if a server is stuck, its thread ends
        // at its time limits, and no more pile up meanwhile.
        if self.asking.is_none()
            && !found.is_empty()
            && (new_server || schedule::due(self.last, schedule::MODELS_EVERY, now))
        {
            let list = found.to_vec();
            let thread = std::thread::spawn(move || models::ask_all(&list));
            self.asking = Some((keys.clone(), thread));
            self.last = Some(now);
        }
        self.answers.retain(|k, _| keys.contains(k));
        keys.iter().map(|k| self.answers.get(k).cloned()).collect()
    }
}

/// A snapshot, with every reading fresh (`kept` None) or the slower ones
/// taken from `kept` when they aren't due (see schedule.rs).
fn take(
    only: Option<&str>,
    sampler: &mut usage::Sampler,
    mut kept: Option<&mut Kept>,
    now: Instant,
) -> Snapshot {
    sampler.sample();
    let procs = procs::read_process_table();
    // Who started whom, for adding up each session's child processes.
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in &procs {
        children.entry(p.ppid).or_default().push(p.pid);
    }
    let by_pid: HashMap<u32, &procs::Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let files = sessions::read_all();
    let tmux = host::tmux_panes();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // First pass: every session on this computer, whatever `only` says,
    // so helpers are recognised even when their parent isn't shown.
    let mut found = Vec::new();
    for p in &procs {
        let Some(agent) = agents::identify(p) else {
            continue;
        };

        // Only Claude Code writes status files. Trust one only if it really
        // belongs to this process (see sessions::belongs_to).
        let file = if agent.id == "claude" {
            files.get(&p.pid).filter(|f| {
                let ok = sessions::belongs_to(f, now_secs, p.elapsed);
                if !ok && crate::debug::enabled() && crate::debug::first_time(p.pid, "reused") {
                    // For the debug log (see debug.rs), once per process:
                    // the file name is the process id, so it's no secret.
                    crate::debug::log!(
                        "status files: ignored {}.json: it says its session started {} s \
                             away from when its process did, so the process id was reused",
                        p.pid,
                        f.started_at
                            .map(|ms| (ms / 1000).abs_diff(now_secs.saturating_sub(p.elapsed)))
                            .unwrap_or(0)
                    );
                }
                ok
            })
        } else {
            None
        };

        // A tool started directly by the same tool is part of that session,
        // not a new one: npm launchers start the real program as a child,
        // and Claude Code runs helpers of its own. (One with its own status
        // file is a real session: it's listed, as a helper, see below.)
        let parent_same = by_pid
            .get(&p.ppid)
            .and_then(|pp| agents::identify(pp))
            .is_some_and(|pa| pa.id == agent.id);
        if parent_same && file.is_none() {
            continue;
        }
        found.push((p, agent, file));
    }

    // Any AI session at all on this computer, before `--agent` narrows
    // it: with none, the machine readings can wait longer.
    let mut session_count = found.len();
    // Which sessions were started by another one (see helpers.rs).
    let pids: Vec<u32> = found.iter().map(|(p, _, _)| p.pid).collect();
    let parents = helpers::find_parents(&pids, &by_pid);
    // Now keep only the tools asked for (`--agent`).
    found.retain(|(_, agent, _)| only.is_none_or(|o| o.eq_ignore_ascii_case(agent.id)));
    // Each row counts its own processes only: a parent's CPU and memory
    // leave out its helpers, which have rows of their own. Only helpers
    // that are shown are left out; a helper hidden by `--agent` stays in
    // its parent's figure, so its use isn't lost from the table.
    let shown: HashSet<u32> = found.iter().map(|(p, _, _)| p.pid).collect();

    let mut out = Vec::new();
    for (p, agent, file) in found {
        let f = file.cloned().unwrap_or_default();
        let host = host::find_host(p, &by_pid, &tmux);
        let cwd = f.cwd.or_else(|| procs::cwd_of(p.pid)).unwrap_or_default();
        let project_dir = project::root(&cwd);
        out.push(Session {
            pid: p.pid,
            parent_pid: parents.get(&p.pid).copied(),
            agent: agent.id.into(),
            agent_name: agent.name.into(),
            app: host.label.clone(),
            tty: p.tty.clone(),
            status: f.status.unwrap_or_else(|| "?".into()),
            name: f.name.unwrap_or_default(),
            cwd,
            project: project::name(&project_dir),
            project_dir,
            uptime_secs: p.elapsed,
            version: f.version.unwrap_or_default(),
            kind: f.kind.unwrap_or_default(),
            entrypoint: f.entrypoint.unwrap_or_default(),
            session_id: f.session_id.unwrap_or_default(),
            usage: sampler.tree_without(p.pid, &children, &shown),
            host,
        });
    }
    out.sort_by_key(|s| (s.uptime_secs, s.pid));

    // Then sessions inside Docker containers, which this computer's own
    // process list can't see on macOS and Windows (Docker runs them in a
    // Linux virtual machine). Nothing is added if Docker isn't running.
    // A Refresher asks Docker every 30 seconds and keeps the list between.
    let in_docker = match kept.as_deref_mut() {
        Some(k) => {
            let list = k
                .docker
                .get(schedule::DOCKER_EVERY, now, || containers::sessions(None))
                .clone();
            let list = aged(list, k.docker.age(now));
            // On Linux a container's programs are ordinary processes here,
            // with the same ids, so a kept session whose process has ended
            // is dropped now rather than shown for up to 30 seconds. (On
            // macOS and Windows the ids are the Docker virtual machine's,
            // so they can't be checked against this list.)
            if cfg!(target_os = "linux") {
                still_running(list, |pid| by_pid.contains_key(&pid))
            } else {
                list
            }
        }
        None => containers::sessions(None),
    };
    session_count += in_docker.len();
    // On Linux, Docker's containers are ordinary processes here too, so a
    // session already found above (same process id, same tool) is
    // left out rather than listed twice.
    out.extend(in_docker.into_iter().filter(|c| {
        let wanted = only.is_none_or(|o| o.eq_ignore_ascii_case(&c.agent));
        let already_listed = by_pid
            .get(&c.pid)
            .is_some_and(|p| agents::identify(p).is_some_and(|a| a.id == c.agent));
        wanted && !already_listed
    }));
    // Each helper straight after its parent (see helpers.rs).
    let out = helpers::order(out);

    // Local model servers: found in the process list every time, with fresh
    // CPU and memory. A Refresher takes their loaded models from its
    // background asks; a one-off run asks them now.
    let servers = models::servers(&procs, &by_pid, &children);
    let answers = match kept.as_deref_mut() {
        Some(k) => k.models.update(&servers, now),
        None => models::ask_all(&servers).into_iter().map(Some).collect(),
    };
    let models = models::rows(&servers, answers, &children, sampler);

    // GPU, battery, heat and memory pressure: every 15 seconds for a
    // Refresher (60 with no sessions), fresh for a one-off run.
    let slow = match kept {
        Some(k) => k
            .slow
            .get(
                schedule::machine_every(session_count),
                now,
                usage::SlowReadings::read,
            )
            .clone(),
        None => usage::SlowReadings::read(),
    };

    Snapshot {
        models,
        machine: sampler.machine_with(slow),
        sessions: out,
    }
}

/// Only the sessions whose process is still running, by `alive`.
fn still_running(list: Vec<Session>, alive: impl Fn(u32) -> bool) -> Vec<Session> {
    list.into_iter().filter(|s| alive(s.pid)).collect()
}

/// Sessions kept from an earlier refresh, with their running time moved on
/// by `age` (how long ago they were read). A running time of 0 means Docker
/// didn't say, so it's left at 0.
fn aged(list: Vec<Session>, age: Duration) -> Vec<Session> {
    list.into_iter()
        .map(|mut s| {
            if s.uptime_secs > 0 {
                s.uptime_secs += age.as_secs();
            }
            s
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found_none() -> Vec<models::Found> {
        Vec::new()
    }

    #[test]
    fn kept_container_sessions_age() {
        let mut s = helpers::tests::session(7, None);
        s.uptime_secs = 100;
        let mut unknown = s.clone();
        unknown.uptime_secs = 0;
        let aged = aged(vec![s, unknown], Duration::from_secs(12));
        assert_eq!(aged[0].uptime_secs, 112);
        assert_eq!(aged[1].uptime_secs, 0);
    }

    #[test]
    fn kept_container_sessions_whose_process_ended_are_dropped() {
        let list = vec![
            helpers::tests::session(7, None),
            helpers::tests::session(8, None),
        ];
        let left = still_running(list, |pid| pid == 8);
        assert_eq!(left.iter().map(|s| s.pid).collect::<Vec<_>>(), [8]);
    }

    /// A llama.cpp server on a port nothing listens on: asking it is quick
    /// and gives a reason ("not answering") rather than models.
    fn quiet_server() -> Vec<models::Found> {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .unwrap_or(9);
        let procs = vec![procs::Proc {
            pid: u32::MAX - 7,
            ppid: 1,
            tty: None,
            elapsed: 60,
            name: "llama-server".into(),
            exe: "/usr/local/bin/llama-server".into(),
            args: format!("llama-server --port {port}"),
        }];
        let by_pid = procs.iter().map(|p| (p.pid, p)).collect();
        models::servers(&procs, &by_pid, &HashMap::new())
    }

    fn wait_for_round(m: &ModelAnswers) {
        for _ in 0..200 {
            if m.asking.as_ref().is_none_or(|(_, t)| t.is_finished()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the model servers were never answered");
    }

    #[test]
    fn model_servers_are_asked_in_the_background_on_schedule() {
        let found = quiet_server();
        assert_eq!(found.len(), 1);
        let mut m = ModelAnswers::default();
        let t0 = Instant::now();

        // A new server: asked straight away, on another thread, so the
        // refresh doesn't wait and shows it as not yet answered.
        let started = Instant::now();
        assert!(matches!(m.update(&found, t0)[..], [None]));
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(m.asking.is_some());

        // Once the answer is in, later refreshes show it without asking
        // again until MODELS_EVERY has passed.
        wait_for_round(&m);
        let t1 = t0 + Duration::from_secs(3);
        assert!(matches!(m.update(&found, t1)[..], [Some(Err(_))]));
        assert!(m.asking.is_none());
        assert!(matches!(m.update(&found, t1)[..], [Some(Err(_))]));
        assert!(m.asking.is_none());

        // Due again: a new round starts, and the last answer is shown
        // meanwhile.
        let t2 = t0 + schedule::MODELS_EVERY;
        assert!(matches!(m.update(&found, t2)[..], [Some(Err(_))]));
        assert!(m.asking.is_some());

        // "Refresh now": asked again straight away once the round is in.
        wait_for_round(&m);
        let t3 = t2 + Duration::from_secs(3);
        assert!(matches!(m.update(&found, t3)[..], [Some(Err(_))]));
        assert!(m.asking.is_none());
        m.last = None;
        assert!(matches!(m.update(&found, t3)[..], [Some(Err(_))]));
        assert!(m.asking.is_some());

        // The server goes away: its answer is forgotten.
        wait_for_round(&m);
        assert!(m.update(&[], t2).is_empty());
        assert!(m.answers.is_empty());
    }

    #[test]
    fn no_model_servers_means_no_asking() {
        let mut m = ModelAnswers::default();
        assert!(m.update(&found_none(), Instant::now()).is_empty());
        assert!(m.asking.is_none());
        assert!(m.last.is_none());
    }
}
