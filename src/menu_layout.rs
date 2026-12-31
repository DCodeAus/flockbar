//! What the menu bar / tray app's menu says, worked out without touching
//! any menu library, so it can be tested on any system.
//!
//! The menu bar app (src/bin/menu/) asks `layout` for the lines to show and
//! `title` for the text next to the icon, then draws them with tray-icon.
//!
//! The menu comes in two styles, picked in its Settings submenu:
//!   * Simple (the default): one summary line, then one short line per
//!     session ("●  Add login page — Ghostty"). The full machine readings,
//!     each session's folder, CPU, memory and process number, and any local
//!     model servers sit in a "Details" submenu.
//!   * Details in the main menu: everything at the top level, the way it
//!     used to be: machine readings, the session count, full session lines
//!     and local models. There's no Details submenu then.

use crate::models::{self, ModelServer};
use crate::text::safe_text;
use crate::usage::{self, Machine};
use crate::{project, table, Session};
use std::borrow::Cow;

/// At or below this battery level (while not plugged in), the menu bar
/// shows the battery next to the icon, even when CPU and GPU are hidden.
pub const LOW_BATTERY: u8 = 20;

/// The menu settings that change what's shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Show CPU and GPU next to the icon, not just how many are busy.
    pub cpu_gpu_in_title: bool,
    /// Put the full details in the main menu instead of a submenu.
    pub details_in_menu: bool,
}

/// One line of text in the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// What this line stands for, e.g. "session:22572" or
    /// "project:/Users/me/code/app". Only used to tell whether the menu's
    /// structure has changed (see `Layout::shape`); never shown.
    pub key: String,
    /// The text shown.
    pub text: String,
    /// Clicking the line jumps to this session. None means the line is
    /// greyed-out information.
    pub jump: Option<u32>,
}

impl Line {
    fn info(key: impl Into<String>, text: impl Into<String>) -> Line {
        Line {
            key: key.into(),
            text: text.into(),
            jump: None,
        }
    }
}

/// Everything the menu shows that changes from one refresh to the next.
/// Each list is a group of lines; the menu puts a separator between groups.
/// (The settings and the Refresh and Quit items are always the same, so
/// they're not in here.)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// Groups of lines at the top of the main menu.
    pub main: Vec<Vec<Line>>,
    /// Groups of lines in the Details submenu. Empty means no Details
    /// submenu (details are in the main menu, or there's nothing yet).
    pub details: Vec<Vec<Line>>,
    /// The options this was laid out with.
    pub options: Option<Options>,
}

impl Layout {
    /// Every line, main menu first, in the order they appear. The menu bar
    /// app keeps its menu items in this same order, so a refresh can match
    /// each item to its new text.
    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.main.iter().chain(&self.details).flatten()
    }

    /// The menu's structure: which lines there are and which groups they're
    /// in, but not their text. While this stays the same, the menu bar app
    /// only changes the text of each line (a rebuilt menu would close if you
    /// had it open); when it changes, the menu is built again.
    ///
    /// Keys hold folder paths, which can contain any character, so each key
    /// is written with its length in front ("12:session:2257") and each
    /// group with its number of lines. That way no folder name can make two
    /// different menus come out the same (with plain separators, a folder
    /// called "a,b" looked like two lines "a" and "b"), and the menu is
    /// always rebuilt when its structure really changes.
    pub fn shape(&self) -> String {
        use std::fmt::Write;
        let mut out = format!("{:?}", self.options);
        for groups in [&self.main, &self.details] {
            let _ = write!(out, "[{}]", groups.len());
            for g in groups {
                let _ = write!(out, "({})", g.len());
                for l in g {
                    let _ = write!(out, "{}:{}", l.key.len(), l.key);
                    match l.jump {
                        Some(pid) => {
                            let _ = write!(out, ">{pid};");
                        }
                        None => out.push(';'),
                    }
                }
            }
        }
        out
    }
}

/// Work out the menu's lines. `m` is None before the first reading.
pub fn layout(
    sessions: &[Session],
    servers: &[ModelServer],
    m: Option<&Machine>,
    opts: Options,
) -> Layout {
    let mut out = Layout {
        options: Some(opts),
        ..Default::default()
    };
    let machine: Vec<Line> = m
        .map(machine_lines)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, t)| Line::info(format!("machine:{i}"), t))
        .collect();
    let models = model_lines(servers);

    if opts.details_in_menu {
        // Everything at the top level: machine, count, full lines, models.
        out.main.push(machine);
        out.main
            .push(vec![Line::info("count", session_count(sessions))]);
        out.main.push(session_lines(sessions, true));
        out.main.push(models);
    } else {
        // A summary and short lines; the rest goes in Details.
        out.main
            .push(vec![Line::info("summary", summary_line(sessions, m))]);
        out.main.push(session_lines(sessions, false));
        out.details.push(machine);
        let mut full = session_lines(sessions, true);
        // In Details the lines are for reading, not clicking.
        for l in &mut full {
            l.jump = None;
        }
        out.details.push(full);
        out.details.push(models);
    }
    out.main.retain(|g| !g.is_empty());
    out.details.retain(|g| !g.is_empty());
    // Names, folders, apps and model names come from outside, so every
    // line is cleaned of control characters before it's shown (see
    // text.rs). Our own text has none, so only outside text changes.
    for l in out.main.iter_mut().chain(&mut out.details).flatten() {
        if let Cow::Owned(clean) = safe_text(&l.text) {
            l.text = clean;
        }
    }
    out
}

/// Most sessions the "Today" submenu lists.
pub const TODAY_MAX: usize = 10;

/// The "Today" submenu's lines, from the optional timeline's totals (see
/// timeline.rs): the busiest sessions first, up to TODAY_MAX, e.g. "Add
/// login page: busy 1h 20m, waited 25m, 6 turns". Only sessions that took
/// a turn, were busy or waited (see timeline::worth_showing); a placeholder line when there are none yet. All
/// greyed out (for reading, not clicking), and cleaned of control
/// characters like every other line.
pub fn today_lines(summaries: Vec<crate::timeline::Summary>) -> Vec<Line> {
    let shown = crate::timeline::worth_showing(summaries);
    if shown.is_empty() {
        return vec![Line::info("today:none", "Nothing recorded yet today")];
    }
    let more = shown.len().saturating_sub(TODAY_MAX);
    let mut lines: Vec<Line> = shown
        .iter()
        .take(TODAY_MAX)
        .map(|s| {
            Line::info(
                format!("today:{}", s.key),
                safe_text(&crate::timeline::summary_text(s)).into_owned(),
            )
        })
        .collect();
    if more > 0 {
        lines.push(Line::info(
            "today:more",
            format!("and {more} more (flockbar today lists them all)"),
        ));
    }
    lines
}

/// The text next to the icon in the menu bar. With CPU and GPU on, e.g.
/// "2 busy · CPU 23% · GPU 87%" (see usage::status_line); with them off,
/// just "2 busy". Sessions waiting for you (see WAITING) come first, as
/// they need you: "1 waiting · 2 busy". A low battery ("🪫6%") shows
/// either way. Can be empty (nothing busy or waiting, CPU and GPU off):
/// then only the icon shows.
pub fn title(sessions: &[Session], m: &Machine, opts: Options) -> String {
    let busy = busy_count(sessions);
    if opts.cpu_gpu_in_title {
        return with_waiting(sessions, usage::status_line(busy, m, LOW_BATTERY));
    }
    let mut parts = Vec::new();
    let waiting = waiting_count(sessions);
    if waiting > 0 {
        parts.push(format!("{waiting} waiting"));
    }
    if busy > 0 {
        parts.push(format!("{busy} busy"));
    }
    if let Some(b) = usage::low_battery_badge(m, LOW_BATTERY) {
        parts.push(b);
    }
    parts.join(" · ")
}

/// How many top-level sessions are busy. Helper agents (see helpers.rs)
/// aren't counted: "2 busy" in the menu bar means two sessions you started
/// are working, however many helpers they've handed work to.
pub fn busy_count(sessions: &[Session]) -> usize {
    status_count(sessions, "busy")
}

/// Claude Code's status while a session is blocked until you answer it
/// (a permission prompt, say). Newer Claude Code versions report it;
/// older ones go straight from "busy" to "idle".
pub const WAITING: &str = "waiting";

/// How many top-level sessions are waiting for you (see WAITING).
/// Helpers aren't counted, as with busy_count.
pub fn waiting_count(sessions: &[Session]) -> usize {
    status_count(sessions, WAITING)
}

/// `text` with "N waiting · " in front when any session is waiting for
/// you, e.g. "1 waiting · 2 busy · CPU 23%".
pub fn with_waiting(sessions: &[Session], text: String) -> String {
    match waiting_count(sessions) {
        0 => text,
        n if text.is_empty() => format!("{n} waiting"),
        n => format!("{n} waiting · {text}"),
    }
}

/// How many top-level sessions have this status.
fn status_count(sessions: &[Session], status: &str) -> usize {
    sessions
        .iter()
        .zip(crate::helpers::depths(sessions))
        .filter(|(s, depth)| *depth == 0 && s.status == status)
        .count()
}

/// "3 sessions · 1 busy · 2 idle", "5 sessions (2 helpers) · 1 busy ·
/// 2 idle", "3 sessions · 1 waiting · 1 busy · 1 idle" (waiting only
/// when there are some), or "No AI coding sessions running". Waiting,
/// busy and idle count top-level sessions only, like the menu bar title.
pub fn session_count(sessions: &[Session]) -> String {
    let busy = busy_count(sessions);
    let idle = status_count(sessions, "idle");
    if sessions.is_empty() {
        return "No AI coding sessions running".to_string();
    }
    let waiting = match waiting_count(sessions) {
        0 => String::new(),
        n => format!(" · {n} waiting"),
    };
    format!(
        "{}{waiting} · {busy} busy · {idle} idle",
        crate::helpers::session_words(sessions)
    )
}

/// The simple menu's top line: the session count, then CPU and GPU, e.g.
/// "3 sessions · 1 busy · 2 idle · CPU 23% · GPU 11%".
pub fn summary_line(sessions: &[Session], m: Option<&Machine>) -> String {
    let mut line = session_count(sessions);
    if let Some(m) = m {
        line.push_str(&format!(" · CPU {:.0}%", m.cpu_percent));
        if let Some(g) = m.gpu_percent {
            line.push_str(&format!(" · GPU {g:.0}%"));
        }
    }
    line
}

/// The machine's full readings, one line each: CPU, GPU and memory; the
/// battery; heat and memory pressure. Lines with nothing to say are left
/// out.
pub fn machine_lines(m: &Machine) -> Vec<String> {
    let mut lines = Vec::new();
    let mut first = format!("CPU {:.0}% of {} cores", m.cpu_percent, m.cores);
    if let Some(g) = m.gpu_percent {
        first.push_str(&format!("  ·  GPU {g:.0}%"));
    }
    if m.memory_total_bytes > 0 {
        first.push_str(&format!(
            "  ·  Memory {} of {}",
            usage::human_bytes(m.memory_used_bytes).trim_end_matches(" GB"),
            usage::human_bytes(m.memory_total_bytes)
        ));
    }
    lines.push(first);
    if let Some(b) = &m.battery {
        lines.push(usage::battery_text(b));
    }
    let mut health = Vec::new();
    if let Some(t) = &m.thermal {
        health.push(format!("Thermal {t}"));
    }
    if let Some(p) = &m.memory_pressure {
        health.push(format!("memory pressure {p}"));
    }
    if !health.is_empty() {
        lines.push(health.join("  ·  "));
    }
    lines
}

/// The session lines, project by project. When the sessions are in more
/// than one project (git repository), each project's sessions sit under a
/// greyed-out line naming it. Sessions inside Docker containers are greyed
/// out too: there's no window on this computer to jump to.
///
/// A helper agent (see helpers.rs) is indented under its parent
/// ("    └ ●  Run the tests"). Clicking it jumps to the parent's window,
/// since that's where the helper's work shows up.
fn session_lines(sessions: &[Session], full: bool) -> Vec<Line> {
    let mixed = mixed(sessions);
    let groups = project::group(sessions);
    // Built once for all the sessions (see helpers::Tree).
    let tree = crate::helpers::Tree::new(sessions);
    let depths: std::collections::HashMap<u32, usize> = sessions
        .iter()
        .map(|s| s.pid)
        .zip(crate::helpers::depths(sessions))
        .collect();
    let mut out = Vec::new();
    for g in &groups {
        if groups.len() > 1 {
            out.push(Line::info(format!("project:{}", g.dir), g.name));
        }
        for s in &g.sessions {
            let text = if full {
                full_text(s, mixed)
            } else {
                short_text(s, mixed)
            };
            let depth = depths.get(&s.pid).copied().unwrap_or(0);
            out.push(Line {
                key: format!("session:{}", s.pid),
                text: if depth > 0 {
                    format!("{}└ {text}", "    ".repeat(depth))
                } else {
                    text
                },
                jump: s.host.container.is_none().then(|| tree.top_level(s.pid)),
            });
        }
    }
    out
}

/// "Local models", then one line per running model server. Nothing when
/// none are running.
fn model_lines(servers: &[ModelServer]) -> Vec<Line> {
    if servers.is_empty() {
        return Vec::new();
    }
    let mut out = vec![Line::info("models", "Local models")];
    for srv in servers {
        out.push(Line::info(
            format!("model:{}", srv.pid),
            models::describe(srv),
        ));
    }
    out
}

/// Is more than one kind of tool running? (Then each line names its tool.)
fn mixed(sessions: &[Session]) -> bool {
    sessions.iter().any(|s| s.agent != sessions[0].agent)
}

/// A session's short line, e.g. "●  Add login page — Ghostty".
pub fn short_text(s: &Session, mixed: bool) -> String {
    let dot = status_dot(&s.status);
    let title = if s.name.is_empty() {
        s.agent_name.clone()
    } else if mixed {
        format!("{} ({})", s.name, s.agent_name)
    } else {
        s.name.clone()
    };
    // Just the app: "Ghostty", not "Ghostty / tmux". Left out when it
    // couldn't be worked out, rather than saying "unknown".
    let app = s.app.split(" / ").next().unwrap_or(&s.app);
    if app.is_empty() || app == "unknown" {
        format!("{dot}  {title}")
    } else {
        format!("{dot}  {title} — {app}")
    }
}

/// The mark in front of a session in the menu: ● busy, ○ idle, ◐ waiting
/// for you (see WAITING), ◌ not known (or a status Flockbar doesn't know
/// yet, which the command-line table still shows as it is).
pub fn status_dot(status: &str) -> &'static str {
    match status {
        "busy" => "●",
        "idle" => "○",
        WAITING => "◐",
        _ => "◌",
    }
}

/// A session's full line, e.g.
/// "●  Add login page — Ghostty · ~/code/my-app · 8% CPU · 266 MB · PID 22572".
pub fn full_text(s: &Session, mixed: bool) -> String {
    format!(
        "{} · {} · {:.0}% CPU · {} · PID {}",
        short_text(s, mixed),
        table::tilde(&s.cwd),
        s.usage.cpu_percent,
        usage::human_bytes(s.usage.memory_bytes),
        s.pid
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::{Battery, Usage};

    fn session(pid: u32, status: &str, project: &str) -> Session {
        Session {
            pid,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: "Ghostty / tmux".into(),
            tty: None,
            status: status.into(),
            name: "Add login page".into(),
            cwd: "/tmp/my-app".into(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Usage {
                cpu_percent: 8.2,
                memory_bytes: 266 * 1024 * 1024,
            },
            project: project.into(),
            project_dir: format!("/code/{project}"),
            host: Default::default(),
        }
    }

    fn machine() -> Machine {
        Machine {
            cpu_percent: 23.4,
            cores: 12,
            gpu_percent: Some(11.0),
            memory_used_bytes: 31 << 30,
            memory_total_bytes: 36 << 30,
            ..Default::default()
        }
    }

    fn battery(percent: u8, state: &str) -> Option<Battery> {
        Some(Battery {
            percent,
            state: state.into(),
            remaining: None,
        })
    }

    fn server(pid: u32) -> ModelServer {
        ModelServer {
            kind: "ollama".into(),
            name: "Ollama".into(),
            pid,
            usage: Default::default(),
            models: Some(Vec::new()),
            note: None,
        }
    }

    const SIMPLE: Options = Options {
        cpu_gpu_in_title: true,
        details_in_menu: false,
    };
    const ADVANCED: Options = Options {
        cpu_gpu_in_title: true,
        details_in_menu: true,
    };

    fn texts(groups: &[Vec<Line>]) -> Vec<Vec<&str>> {
        groups
            .iter()
            .map(|g| g.iter().map(|l| l.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn control_characters_never_reach_the_menu() {
        let mut a = session(1, "busy", "app");
        a.name = "\u{1b}]8;;https://x\u{7}link".into();
        let mut b = session(2, "idle", "other\u{202e}");
        b.cwd = "/code/\u{1b}[2J".into();
        let mut srv = server(3);
        srv.models = Some(vec![models::LoadedModel {
            name: "llama\u{9b}31m".into(),
            size_bytes: None,
        }]);
        for opts in [SIMPLE, ADVANCED] {
            let l = layout(
                &[a.clone(), b.clone()],
                &[srv.clone()],
                Some(&machine()),
                opts,
            );
            for line in l.lines() {
                assert!(
                    !line
                        .text
                        .contains(['\u{1b}', '\u{7}', '\u{9b}', '\u{202e}']),
                    "{:?}",
                    line.text
                );
            }
            assert!(l.lines().any(|x| x.text.contains("?]8;;https://x?link")));
        }
    }

    #[test]
    fn short_line_is_dot_name_and_app() {
        let s = session(1, "busy", "app");
        assert_eq!(short_text(&s, false), "●  Add login page — Ghostty");
        let mut s = session(2, "idle", "app");
        s.agent_name = "Codex CLI".into();
        assert_eq!(
            short_text(&s, true),
            "○  Add login page (Codex CLI) — Ghostty"
        );
        s.name.clear();
        s.status = "?".into();
        assert_eq!(short_text(&s, true), "◌  Codex CLI — Ghostty");
    }

    #[test]
    fn full_line_adds_folder_cpu_memory_and_pid() {
        let s = session(22572, "busy", "app");
        assert_eq!(
            full_text(&s, false),
            "●  Add login page — Ghostty · /tmp/my-app · 8% CPU · 266 MB · PID 22572"
        );
    }

    #[test]
    fn summary_line_counts_and_adds_cpu_gpu() {
        let s = [session(1, "busy", "a"), session(2, "idle", "a")];
        let mut m = machine();
        assert_eq!(
            summary_line(&s, Some(&m)),
            "2 sessions · 1 busy · 1 idle · CPU 23% · GPU 11%"
        );
        m.gpu_percent = None;
        assert_eq!(
            summary_line(&s[..1], Some(&m)),
            "1 session · 1 busy · 0 idle · CPU 23%"
        );
        assert_eq!(summary_line(&[], None), "No AI coding sessions running");
    }

    #[test]
    fn machine_lines_skip_what_is_unknown() {
        let mut m = machine();
        assert_eq!(
            machine_lines(&m),
            vec!["CPU 23% of 12 cores  ·  GPU 11%  ·  Memory 31.0 of 36.0 GB"]
        );
        m.battery = battery(64, "charging");
        m.thermal = Some("normal".into());
        m.memory_pressure = Some("warning".into());
        let lines = machine_lines(&m);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "Battery 64%, charging");
        assert_eq!(lines[2], "Thermal normal  ·  memory pressure warning");
    }

    #[test]
    fn title_can_hide_cpu_gpu_but_keeps_low_battery() {
        let s = [session(1, "busy", "a"), session(2, "busy", "a")];
        let mut m = machine();
        let hide = Options {
            cpu_gpu_in_title: false,
            ..SIMPLE
        };
        assert_eq!(title(&s, &m, SIMPLE), "2 busy · CPU 23% · GPU 11%");
        assert_eq!(title(&s, &m, hide), "2 busy");
        // Nothing busy and CPU hidden: no text at all, just the icon.
        assert_eq!(title(&[], &m, hide), "");
        m.battery = battery(6, "discharging");
        assert_eq!(title(&[], &m, hide), "🪫6%");
        assert_eq!(title(&s, &m, hide), "2 busy · 🪫6%");
        // Plugged in: no warning, however low.
        m.battery = battery(6, "charging");
        assert_eq!(title(&[], &m, hide), "");
    }

    #[test]
    fn waiting_sessions_have_their_own_mark_and_lead_the_title() {
        let s = [
            session(1, "waiting", "a"),
            session(2, "busy", "a"),
            session(3, "busy", "a"),
        ];
        let m = machine();
        let hide = Options {
            cpu_gpu_in_title: false,
            ..SIMPLE
        };
        assert_eq!(title(&s, &m, hide), "1 waiting · 2 busy");
        assert_eq!(
            title(&s, &m, SIMPLE),
            "1 waiting · 2 busy · CPU 23% · GPU 11%"
        );
        assert_eq!(title(&s[..1], &m, hide), "1 waiting");
        assert_eq!(
            session_count(&s),
            "3 sessions · 1 waiting · 2 busy · 0 idle"
        );
        assert!(short_text(&s[0], false).starts_with("◐  "));
        // A status Flockbar doesn't know yet gets the "not known" mark.
        assert_eq!(status_dot("thinking"), "◌");
        // A waiting helper isn't counted (it waits on its parent, not you).
        let mut helper = session(4, "waiting", "a");
        helper.parent_pid = Some(2);
        assert_eq!(waiting_count(&[s[1].clone(), helper]), 0);
    }

    #[test]
    fn simple_layout_has_summary_short_lines_and_details() {
        let s = [session(1, "busy", "a"), session(2, "idle", "a")];
        let l = layout(&s, &[server(9)], Some(&machine()), SIMPLE);
        assert_eq!(
            texts(&l.main),
            vec![
                vec!["2 sessions · 1 busy · 1 idle · CPU 23% · GPU 11%"],
                vec!["●  Add login page — Ghostty", "○  Add login page — Ghostty"],
            ]
        );
        assert_eq!(l.main[1][0].jump, Some(1));
        // Details: machine, full session lines (not clickable), models.
        assert_eq!(l.details.len(), 3);
        assert!(l.details[0][0].text.starts_with("CPU 23% of 12 cores"));
        assert!(l.details[1][0].text.ends_with("PID 1"));
        assert!(l.details[1].iter().all(|x| x.jump.is_none()));
        assert_eq!(l.details[2][0].text, "Local models");
        assert_eq!(l.lines().count(), 1 + 2 + 1 + 2 + 2);
    }

    #[test]
    fn helpers_are_indented_and_jump_to_their_parent() {
        let mut helper = session(34, "busy", "a");
        helper.parent_pid = Some(12);
        helper.name = "Run the tests".into();
        let mut helpers_helper = session(35, "idle", "b");
        helpers_helper.parent_pid = Some(34);
        helpers_helper.name = "Check the docs".into();
        let s = crate::helpers::order(vec![helper, session(12, "busy", "a"), helpers_helper]);
        let l = layout(&s, &[], Some(&machine()), SIMPLE);
        assert_eq!(
            texts(&l.main),
            vec![
                vec!["3 sessions (2 helpers) · 1 busy · 0 idle · CPU 23% · GPU 11%"],
                vec![
                    "●  Add login page — Ghostty",
                    "    └ ●  Run the tests — Ghostty",
                    "        └ ○  Check the docs — Ghostty",
                ],
            ]
        );
        // The menu bar counts only the top-level session as busy.
        assert_eq!(busy_count(&s), 1);
        let hide = Options {
            cpu_gpu_in_title: false,
            ..SIMPLE
        };
        assert_eq!(title(&s, &machine(), hide), "1 busy");
        // Every line jumps to the top-level session's window.
        assert!(l.main[1].iter().all(|x| x.jump == Some(12)));
        // Each keeps its own key, so the menu can tell them apart.
        assert_eq!(l.main[1][2].key, "session:35");
        // The helper in another project stays under its parent: no
        // project headings.
        assert_eq!(l.main[1].len(), 3);
        // Details show the full lines, indented the same way.
        assert!(l.details[1][1].text.starts_with("    └ ●  Run the tests"));
    }

    #[test]
    fn advanced_layout_puts_everything_in_the_main_menu() {
        let s = [session(1, "busy", "a")];
        let l = layout(&s, &[server(9)], Some(&machine()), ADVANCED);
        assert!(l.details.is_empty());
        assert_eq!(l.main.len(), 4);
        assert!(l.main[0][0].text.starts_with("CPU 23% of 12 cores"));
        assert_eq!(l.main[1][0].text, "1 session · 1 busy · 0 idle");
        assert!(l.main[2][0].text.ends_with("PID 1"));
        assert_eq!(l.main[2][0].jump, Some(1));
        assert_eq!(l.main[3][0].text, "Local models");
    }

    #[test]
    fn projects_get_headings_only_when_there_are_several() {
        let one = [session(1, "busy", "a"), session(2, "idle", "a")];
        let l = layout(&one, &[], None, SIMPLE);
        assert!(l.main[1].iter().all(|x| x.key.starts_with("session:")));

        let two = [
            session(1, "busy", "a"),
            session(2, "idle", "b"),
            session(3, "idle", "a"),
        ];
        let l = layout(&two, &[], None, SIMPLE);
        let keys: Vec<&str> = l.main[1].iter().map(|x| x.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "project:/code/a",
                "session:1",
                "session:3",
                "project:/code/b",
                "session:2"
            ]
        );
        assert_eq!(l.main[1][0].text, "a");
        assert_eq!(l.main[1][0].jump, None);
    }

    #[test]
    fn container_sessions_cannot_be_clicked() {
        let mut s = session(5, "busy", "a");
        s.host.container = Some("agent-box".into());
        let l = layout(&[s], &[], None, SIMPLE);
        assert_eq!(l.main[1][0].jump, None);
    }

    #[test]
    fn before_the_first_reading_there_are_no_details() {
        let l = layout(&[], &[], None, SIMPLE);
        assert_eq!(texts(&l.main), vec![vec!["No AI coding sessions running"]]);
        assert!(l.details.is_empty());
    }

    #[test]
    fn today_lines_list_the_busiest_and_clean_names() {
        use crate::timeline::Summary;
        let sum = |key: &str, busy: u64, turns: u32| Summary {
            key: key.into(),
            agent: "Claude Code".into(),
            name: format!("task {key}\u{1b}[2J"),
            project: String::new(),
            busy_secs: busy,
            waiting_secs: 60,
            turns,
            first_seen: 0,
            last_seen: 0,
        };
        assert_eq!(today_lines(vec![])[0].text, "Nothing recorded yet today");
        // A session with no turns and no busy or waiting time (a tool
        // that doesn't report busy) is left out.
        let quiet = Summary {
            waiting_secs: 0,
            ..sum("q", 0, 0)
        };
        assert_eq!(today_lines(vec![quiet])[0].key, "today:none");
        let many: Vec<Summary> = (0..12).map(|i| sum(&i.to_string(), 600, 1)).collect();
        let l = today_lines(many);
        assert_eq!(l.len(), TODAY_MAX + 1);
        assert_eq!(l[0].text, "task 0?[2J: busy 10m, waited 1m, 1 turn");
        assert!(l[TODAY_MAX].text.starts_with("and 2 more"));
        assert!(l.iter().all(|x| x.jump.is_none()));
    }

    /// Folder names can hold the characters a simpler shape used as
    /// separators. Menus that differ must still have different shapes.
    #[test]
    fn shape_cant_be_fooled_by_folder_names() {
        let line = |key: &str, jump: Option<u32>| Line {
            key: key.into(),
            text: String::new(),
            jump,
        };
        let menu = |main: Vec<Vec<Line>>, details: Vec<Vec<Line>>| Layout {
            main,
            details,
            options: Some(SIMPLE),
        };
        let pairs = [
            // One line for a folder called "a,project:/b" vs two lines.
            (
                menu(vec![vec![line("project:/a,project:/b", None)]], vec![]),
                menu(
                    vec![vec![line("project:/a", None), line("project:/b", None)]],
                    vec![],
                ),
            ),
            // A '|' in a folder name vs two groups.
            (
                menu(vec![vec![line("project:/a|project:/b", None)]], vec![]),
                menu(
                    vec![
                        vec![line("project:/a", None)],
                        vec![line("project:/b", None)],
                    ],
                    vec![],
                ),
            ),
            // A '#' in a folder name vs a line in Details.
            (
                menu(vec![vec![line("project:/a#project:/b", None)]], vec![]),
                menu(
                    vec![vec![line("project:/a", None)]],
                    vec![vec![line("project:/b", None)]],
                ),
            ),
            // A '>' in a folder name vs a line you can click.
            (
                menu(vec![vec![line("project:/a>7", None)]], vec![]),
                menu(vec![vec![line("project:/a", Some(7))]], vec![]),
            ),
        ];
        for (a, b) in &pairs {
            assert_ne!(a, b);
            assert_ne!(a.shape(), b.shape(), "{a:?} vs {b:?}");
            // The same menu always has the same shape.
            assert_eq!(a.shape(), a.clone().shape());
        }
    }

    #[test]
    fn shape_ignores_numbers_but_not_structure() {
        let s = [session(1, "busy", "a")];
        let mut m = machine();
        let base = layout(&s, &[], Some(&m), SIMPLE).shape();

        // Only numbers change: same shape, so the text is updated in place.
        m.cpu_percent = 80.0;
        let mut busier = s.clone();
        busier[0].status = "idle".into();
        assert_eq!(layout(&busier, &[], Some(&m), SIMPLE).shape(), base);

        // A battery line appears in Details: different shape.
        m.battery = battery(50, "charging");
        assert_ne!(layout(&s, &[], Some(&m), SIMPLE).shape(), base);
        m.battery = None;

        // A session starts, a server starts, a project splits, or a setting
        // changes: different shape.
        let more = [session(1, "busy", "a"), session(2, "busy", "a")];
        assert_ne!(layout(&more, &[], Some(&m), SIMPLE).shape(), base);
        assert_ne!(layout(&s, &[server(9)], Some(&m), SIMPLE).shape(), base);
        let split = [session(1, "busy", "a"), session(2, "busy", "b")];
        assert_ne!(
            layout(&split, &[], Some(&m), SIMPLE).shape(),
            layout(&more, &[], Some(&m), SIMPLE).shape()
        );
        assert_ne!(layout(&s, &[], Some(&m), ADVANCED).shape(), base);
        let hide = Options {
            cpu_gpu_in_title: false,
            ..SIMPLE
        };
        assert_ne!(layout(&s, &[], Some(&m), hide).shape(), base);
    }
}
