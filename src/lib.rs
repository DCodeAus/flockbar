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
//!   waiting.rs   noticing when an agent finishes and is waiting for you
//!   menu_layout.rs  what the menu bar app's menu says (simple or detailed)
//!   table.rs     drawing the table for the command-line tool
//!   text.rs      cleaning control characters out of text before it's shown
//!   doctor.rs    `flockbar doctor`: a health report for bug reports
//!   desktop_entry.rs  Linux launcher and autostart files (tray app, uninstall)

pub mod agents;
pub mod containers;
pub mod desktop_entry;
pub mod doctor;
pub mod focus;
pub mod host;
pub mod menu_layout;
pub mod models;
pub mod procs;
pub mod project;
pub mod sessions;
pub mod table;
pub mod text;
pub mod usage;
pub mod waiting;

use serde::Serialize;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// One running session.
#[derive(Serialize, Clone, Debug)]
pub struct Session {
    pub pid: u32,
    /// Which tool: "claude", "codex", "gemini", ...
    pub agent: String,
    /// Its friendly name: "Claude Code", "Codex CLI", ...
    pub agent_name: String,
    pub app: String,
    pub tty: Option<String>,
    /// "busy" / "idle" for Claude Code. Other tools don't publish this, so
    /// it's "?" for them rather than a guess.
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
    /// CPU and memory of the session and everything it started.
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

    let mut out = Vec::new();
    for p in &procs {
        let Some(agent) = agents::identify(p) else {
            continue;
        };
        if only.is_some_and(|o| !o.eq_ignore_ascii_case(agent.id)) {
            continue;
        }

        // Only Claude Code writes status files. Trust one only if it really
        // belongs to this process (see sessions::belongs_to).
        let file = if agent.id == "claude" {
            files
                .get(&p.pid)
                .filter(|f| sessions::belongs_to(f, now, p.elapsed))
        } else {
            None
        };

        // A tool started by the same tool is part of that session, not a
        // new one: npm launchers start the real program as a child, and
        // Claude Code runs helpers of its own.
        let parent_same = by_pid
            .get(&p.ppid)
            .and_then(|pp| agents::identify(pp))
            .is_some_and(|pa| pa.id == agent.id);
        if parent_same && file.is_none() {
            continue;
        }

        let f = file.cloned().unwrap_or_default();
        let host = host::find_host(p, &by_pid, &tmux);
        let cwd = f.cwd.or_else(|| procs::cwd_of(p.pid)).unwrap_or_default();
        let project_dir = project::root(&cwd);
        out.push(Session {
            pid: p.pid,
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
            usage: sampler.tree(p.pid, &children),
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
        !by_pid
            .get(&c.pid)
            .is_some_and(|p| agents::identify(p).is_some_and(|a| a.id == c.agent))
    }));

    Snapshot {
        models: models::find(&procs, &by_pid, &children, sampler),
        machine: sampler.machine(),
        sessions: out,
    }
}
