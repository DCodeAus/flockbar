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

// `unsafe` is only allowed where a module opts in, with a reason (the
// process-list readers in src/procs/). See ARCHITECTURE.md.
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
pub mod session_link;
pub mod sessions;
pub mod table;
pub mod text;
pub mod timeline;
pub mod usage;
pub mod waiting;

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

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
/// refresh repeatedly should keep a `usage::Sampler` and use
/// `collect_with` instead, so CPU is measured over the time between calls.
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

/// Take a full snapshot, using (and updating) the given sampler.
pub fn snapshot(only: Option<&str>, sampler: &mut usage::Sampler) -> Snapshot {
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
    let now = SystemTime::now()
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
            files
                .get(&p.pid)
                .filter(|f| sessions::belongs_to(f, now, p.elapsed))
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
    // On Linux, Docker's containers are ordinary processes here too, so a
    // session already found above (same process id, same tool) is
    // left out rather than listed twice.
    out.extend(containers::sessions(only).into_iter().filter(|c| {
        let already_listed = by_pid
            .get(&c.pid)
            .is_some_and(|p| agents::identify(p).is_some_and(|a| a.id == c.agent));
        !already_listed
    }));
    // Each helper straight after its parent (see helpers.rs).
    let out = helpers::order(out);

    Snapshot {
        models: models::find(&procs, &by_pid, &children, sampler),
        machine: sampler.machine(),
        sessions: out,
    }
}
