//! `flockbar doctor`: a plain-English health report for bug reports.
//!
//! WHAT IT DOES
//!   Checks each thing Flockbar relies on and says what it can see and why:
//!   the process list, Claude Code's status files (and why any were
//!   ignored), which app each session is in and whether jumping to it should
//!   work, the machine readings, tmux, Docker, local model servers, and the
//!   menu bar / tray app with its settings. Each line is marked ✓ (fine),
//!   ! (worth a look), ✗ (broken) or · (just so you know), with a one-line
//!   hint under anything that needs one. When the output isn't going to a
//!   terminal, or NO_COLOR is set, the marks are plain words instead
//!   (ok / warn / fail / info), so it pastes cleanly into a bug report.
//!
//! WHAT IT NEVER DOES
//!   It only looks. It never brings a window forward, never starts Docker or
//!   a model server, never prints a status file's contents or a program's
//!   command line, and never opens Claude Code's `.key` files. With
//!   `--redact`, session names, folders, tmux session names and container
//!   names are swapped for placeholders like "[session 1]".
//!
//! HOW IT'S BUILT
//!   `gather` collects the facts into a `Report` (lists of lines in
//!   sections); `render` turns a `Report` into text. Keeping the two apart
//!   means the tests can check the wording and redaction without needing
//!   real sessions.

use crate::focus::{self, Likely};
use crate::models::ModelServer;
use crate::procs::{self, Proc};
use crate::sessions::{self, SessionFile};
use crate::text::safe_text;
use crate::{agents, containers, host, table, usage, Session};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// How a line is marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Working as it should.
    Ok,
    /// Works, but something may not be as you expect.
    Warn,
    /// Broken.
    Fail,
    /// Neither good nor bad: a fact, or something this system doesn't have.
    Info,
}

/// One line of the report, with optional extra lines under it and a hint
/// saying what to do about a problem.
#[derive(Debug, Clone)]
pub struct Line {
    pub level: Level,
    pub text: String,
    pub more: Vec<String>,
    pub hint: Option<String>,
}

impl Line {
    fn new(level: Level, text: impl Into<String>) -> Self {
        Line {
            level,
            text: text.into(),
            more: Vec::new(),
            hint: None,
        }
    }
    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    fn more(mut self, more: impl Into<String>) -> Self {
        self.more.push(more.into());
        self
    }
}

/// A titled group of lines, e.g. "Machine readings".
#[derive(Debug, Clone)]
pub struct Section {
    pub title: String,
    pub lines: Vec<Line>,
}

/// The whole report.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub sections: Vec<Section>,
    /// Something Flockbar can't work without failed (the process list), so
    /// the command exits with 1.
    pub essential_failed: bool,
    /// Names and folders were replaced (`--redact`); changes the footer.
    pub redacted: bool,
}

/// The note at the bottom, so people know what they're sharing.
pub const FOOTER: &str = "Paste this into a bug report. It contains no conversation content; \
it does include session names and folders, so remove any you'd rather not share.";

/// The same note when `--redact` was used.
pub const FOOTER_REDACTED: &str = "Paste this into a bug report. It contains no conversation \
content; session names and their folders, tmux session names and container names have been \
replaced with placeholders.";

/// Run the doctor and print the report. `fancy` = symbols and colour (a
/// terminal that can show them, and NO_COLOR not set). Returns the exit
/// code: 1 only if something essential failed.
pub fn run(version: &str, redact: bool, fancy: bool) -> i32 {
    let report = gather(version, redact);
    print!("{}", render(&report, fancy));
    i32::from(report.essential_failed)
}

// ---------------------------------------------------------------------------
// Drawing the report
// ---------------------------------------------------------------------------

/// Turn the report into text. With `fancy`, lines are marked ✓ ! ✗ · in
/// colour; without it, with the words ok / warn / fail / info, so the text
/// reads the same anywhere it's pasted.
pub fn render(report: &Report, fancy: bool) -> String {
    let (bold, dim, reset) = if fancy {
        ("\x1b[1m", "\x1b[2m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    let mut out = String::new();
    if fancy {
        out.push_str(&format!("{bold}Flockbar doctor{reset}\n"));
    } else {
        out.push_str("Flockbar doctor\n===============\n");
    }
    // Report text includes names, folders and replies from other programs,
    // so each piece is cleaned of control characters (see text.rs) before
    // our own colour codes go around it.
    for section in &report.sections {
        out.push('\n');
        out.push_str(&format!("{bold}{}{reset}\n", safe_text(&section.title)));
        for line in &section.lines {
            out.push_str(&format!(
                "  {} {}\n",
                mark(line.level, fancy),
                safe_text(&line.text)
            ));
            // Extra lines and hints sit under the text, lined up with it.
            let indent = if fancy { "    " } else { "         " };
            for m in &line.more {
                out.push_str(&format!("{indent}{}\n", safe_text(m)));
            }
            if let Some(h) = &line.hint {
                let h = safe_text(h);
                if fancy {
                    out.push_str(&format!("{indent}{dim}→ {h}{reset}\n"));
                } else {
                    out.push_str(&format!("{indent}hint: {h}\n"));
                }
            }
        }
    }
    out.push('\n');
    let footer = if report.redacted {
        FOOTER_REDACTED
    } else {
        FOOTER
    };
    out.push_str(&format!("{dim}{footer}{reset}\n"));
    out
}

/// The mark at the start of a line.
fn mark(level: Level, fancy: bool) -> &'static str {
    match (level, fancy) {
        (Level::Ok, true) => "\x1b[32m✓\x1b[0m",
        (Level::Warn, true) => "\x1b[33m!\x1b[0m",
        (Level::Fail, true) => "\x1b[31m✗\x1b[0m",
        (Level::Info, true) => "\x1b[2m·\x1b[0m",
        (Level::Ok, false) => "ok  ",
        (Level::Warn, false) => "warn",
        (Level::Fail, false) => "fail",
        (Level::Info, false) => "info",
    }
}

// ---------------------------------------------------------------------------
// Redaction
// ---------------------------------------------------------------------------

/// Swaps private names for placeholders when `--redact` is on. The same
/// name always gets the same placeholder ("[folder 1]" every time), so the
/// report still shows which sessions share a folder. Paths always have the
/// home folder shown as "~", redacted or not, so your user name isn't in
/// the report.
pub struct Redactor {
    on: bool,
    home: Option<String>,
    seen: HashMap<(&'static str, String), usize>,
    counts: HashMap<&'static str, usize>,
}

impl Redactor {
    pub fn new(on: bool, home: Option<String>) -> Self {
        Redactor {
            on,
            home,
            seen: HashMap::new(),
            counts: HashMap::new(),
        }
    }

    /// "[kind N]" for this value, numbering new values in order.
    fn placeholder(&mut self, kind: &'static str, value: &str) -> String {
        let key = (kind, value.to_string());
        let n = match self.seen.get(&key) {
            Some(n) => *n,
            None => {
                let n = self.counts.entry(kind).or_insert(0);
                *n += 1;
                let n = *n;
                self.seen.insert(key, n);
                n
            }
        };
        format!("[{kind} {n}]")
    }

    /// A path of Flockbar's own (its program, settings, Claude's status
    /// folder): never replaced, but with the home folder shown as "~".
    pub fn path(&self, p: &str) -> String {
        match &self.home {
            Some(h) => table::tilde_with(p, h),
            None => p.to_string(),
        }
    }

    /// A session's name.
    pub fn name(&mut self, n: &str) -> String {
        if n.is_empty() {
            "(no name)".into()
        } else if self.on {
            self.placeholder("session", n)
        } else {
            format!("\"{n}\"")
        }
    }

    /// A session's folder.
    pub fn folder(&mut self, f: &str) -> String {
        if f.is_empty() {
            "(unknown)".into()
        } else if self.on {
            self.placeholder("folder", f)
        } else {
            self.path(f)
        }
    }

    /// The app label, e.g. "Ghostty / tmux work:2.0" or "Docker: agent-box".
    /// tmux session names and container names are chosen by you, so they
    /// are replaced too; the app's own name is kept, as it matters for
    /// debugging.
    pub fn host(&mut self, label: &str) -> String {
        if !self.on {
            return label.to_string();
        }
        if let Some(name) = label.strip_prefix("Docker: ") {
            return format!("Docker: {}", self.placeholder("container", name));
        }
        label
            .split(" / ")
            .map(|part| match part.strip_prefix("tmux ") {
                // "tmux work:2.0": keep the window and pane numbers.
                Some(target) => match target.rsplit_once(':') {
                    Some((session, pane)) => {
                        format!("tmux {}:{pane}", self.placeholder("tmux", session))
                    }
                    None => format!("tmux {}", self.placeholder("tmux", target)),
                },
                None => part.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

// ---------------------------------------------------------------------------
// Pure checks (tested below)
// ---------------------------------------------------------------------------

/// How this copy of Flockbar was installed, worked out from where its
/// program file is. `raw` is the path it was started from, `real` the same
/// with any shortcut (symlink) followed: Homebrew's cask, for example, links
/// /opt/homebrew/bin/flockbar to the copy inside Flockbar.app. None when
/// the place isn't one any installer uses (copied there by hand, say).
pub fn install_method(raw: &str, real: &str) -> Option<&'static str> {
    let raw = raw.replace('\\', "/");
    let real = real.replace('\\', "/");
    let brew = |p: &str| {
        p.contains("/Cellar/")
            || p.contains("/Caskroom/")
            || p.contains("/homebrew/")
            || p.contains("/linuxbrew/")
    };
    if real.contains("/Flockbar.app/Contents/MacOS/") {
        if brew(&raw) || raw.starts_with("/usr/local/bin/") {
            return Some("Homebrew cask (the copy inside Flockbar.app)");
        }
        return Some(".dmg (the copy inside Flockbar.app)");
    }
    if brew(&real) {
        return Some("Homebrew");
    }
    if real.contains("/.cargo/bin/") {
        return Some("cargo install");
    }
    if real.contains("/target/release/") || real.contains("/target/debug/") {
        return Some("development build (cargo build)");
    }
    if real.contains("/.local/bin/") {
        return Some("install script (install.sh)");
    }
    if real
        .to_ascii_lowercase()
        .contains("/appdata/local/programs/flockbar/")
    {
        return Some("install script (install.ps1)");
    }
    None
}

/// What became of one status file in Claude Code's sessions folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FileState {
    /// Belongs to a running Claude Code session and is used.
    Matched,
    /// No process has that id any more: left behind by a session that ended.
    Ended,
    /// The id now belongs to a program that isn't Claude Code (ids get
    /// reused).
    OtherProgram,
    /// The id is a Claude Code process, but not the one that wrote the file
    /// (its start time doesn't match).
    StartMismatch,
    /// Over the size limit, so not opened.
    Oversized,
    /// Couldn't be read as a status file.
    Unparsable,
    /// Not named "<process id>.json", so not one of Claude Code's.
    BadName,
}

impl FileState {
    /// Plain-English reason, for the report.
    fn reason(self) -> &'static str {
        match self {
            FileState::Matched => "match a running session",
            FileState::Ended => "left by sessions that have ended (no such process)",
            FileState::OtherProgram => "process id now used by another program",
            FileState::StartMismatch => "start time doesn't match the running process",
            FileState::Oversized => "over 1 MB, so not opened",
            FileState::Unparsable => "couldn't be read as a status file",
            FileState::BadName => "not named <process id>.json",
        }
    }
}

/// What we learnt about one status file without judging it yet.
#[derive(Debug, Default)]
pub struct FileFacts {
    /// The process id in its name, if it is "<number>.json".
    pub pid: Option<u32>,
    pub oversized: bool,
    /// Its contents, if they could be read.
    pub parsed: Option<SessionFile>,
}

/// Decide what one status file is, using the same rules as the normal
/// search (`crate::snapshot` and `sessions::belongs_to`).
pub fn classify(f: &FileFacts, by_pid: &HashMap<u32, &Proc>, now_secs: u64) -> FileState {
    let Some(pid) = f.pid else {
        return FileState::BadName;
    };
    if f.oversized {
        return FileState::Oversized;
    }
    let Some(file) = &f.parsed else {
        return FileState::Unparsable;
    };
    let Some(p) = by_pid.get(&pid) else {
        return FileState::Ended;
    };
    if agents::identify(p).is_none_or(|a| a.id != "claude") {
        return FileState::OtherProgram;
    }
    if !sessions::belongs_to(file, now_secs, p.elapsed) {
        return FileState::StartMismatch;
    }
    FileState::Matched
}

/// The settings file's switches, e.g. [("notify_waiting", true)], plus how
/// many other values it holds (not shown; there shouldn't be any). None if
/// it isn't a JSON object.
pub fn settings_switches(text: &str) -> Option<(Vec<(String, bool)>, usize)> {
    let v: serde_json::Value = serde_json::from_str(crate::text::strip_bom(text)).ok()?;
    let obj = v.as_object()?;
    let mut switches = Vec::new();
    let mut other = 0;
    for (k, v) in obj {
        match v.as_bool() {
            Some(b) => switches.push((k.clone(), b)),
            None => other += 1,
        }
    }
    Some((switches, other))
}

/// "2 Claude Code, 1 Codex CLI", in the order tools are listed in agents.rs.
pub fn count_by_tool(sessions: &[Session]) -> String {
    agents::AGENTS
        .iter()
        .filter_map(|a| {
            let n = sessions.iter().filter(|s| s.agent == a.id).count();
            (n > 0).then(|| format!("{n} {}", a.name))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A line about timeline lines the reader skipped, if there were any. The
/// totals in the menu and `flockbar today` leave those lines out, so this
/// explains a total that looks short.
fn timeline_skipped(s: crate::timeline::Skipped) -> Option<Line> {
    if s.total() == 0 {
        return None;
    }
    let mut why = Vec::new();
    if s.newer > 0 {
        why.push(format!("{} from a newer version of Flockbar", s.newer));
    }
    if s.unreadable > 0 {
        why.push(format!("{} unreadable", s.unreadable));
    }
    Some(
        Line::new(
            Level::Info,
            format!(
                "Timeline: skipped {} ({})",
                plural(s.total(), "line", "lines"),
                why.join(", ")
            ),
        )
        .hint(
            "Their time isn't counted. Newer lines are expected after going back to an older version; \
             an unreadable line is usually one cut short when the app was stopped suddenly",
        ),
    )
}

/// "1 process" / "3 processes".
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

// ---------------------------------------------------------------------------
// Gathering the facts
// ---------------------------------------------------------------------------

/// Look at everything and build the report.
pub fn gather(version: &str, redact: bool) -> Report {
    let mut r = Redactor::new(redact, sessions::home_dir());
    let os = std::env::consts::OS;
    let procs = procs::read_process_table();
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    // The same snapshot the table shows: sessions (including any in
    // Docker), model servers and machine readings.
    let snap = crate::snapshot(None, &mut usage::Sampler::new());

    let mut report = Report {
        essential_failed: procs.is_empty(),
        redacted: redact,
        ..Default::default()
    };
    report.sections.push(about(version, &r));
    report.sections.push(finding(&procs, &snap.sessions));
    report
        .sections
        .push(status_files(&by_pid, &snap.sessions, &r));
    report.sections.push(each_session(
        &snap.sessions,
        os,
        focus::Desktop::current(),
        &mut r,
    ));
    report.sections.push(machine(&snap.machine, os));
    report.sections.push(other_programs(&snap.models));
    report.sections.push(app(&procs, os, &r));
    report
}

/// Version, system and how it was installed.
fn about(version: &str, r: &Redactor) -> Section {
    let mut lines = vec![Line::new(Level::Info, format!("Version {version}"))];
    let system =
        sysinfo::System::long_os_version().unwrap_or_else(|_| std::env::consts::OS.to_string());
    lines.push(Line::new(
        Level::Info,
        format!("System: {system} ({})", std::env::consts::ARCH),
    ));
    let raw = std::env::current_exe().ok();
    let real = raw.as_ref().and_then(|p| p.canonicalize().ok());
    match (raw, real) {
        (Some(raw), Some(real)) => {
            let shown = r.path(&plain(&real));
            match install_method(&raw.to_string_lossy(), &real.to_string_lossy()) {
                Some(how) => {
                    lines.push(Line::new(Level::Info, format!("Installed with: {how}")).more(shown))
                }
                None => lines.push(
                    Line::new(
                        Level::Info,
                        "Installed with: couldn't tell (copied by hand?)",
                    )
                    .more(shown),
                ),
            }
        }
        _ => lines.push(Line::new(
            Level::Info,
            "Couldn't work out where flockbar is",
        )),
    }
    Section {
        title: "Flockbar".into(),
        lines,
    }
}

/// Windows' "\\?\C:\..." form of a path, shown as plain "C:\...".
fn plain(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

/// Can we read the process list, and what did we find in it?
fn finding(procs: &[Proc], found: &[Session]) -> Section {
    let mut lines = Vec::new();
    if procs.is_empty() {
        lines.push(
            Line::new(Level::Fail, "Couldn't read the list of running programs").hint(
                if cfg!(windows) {
                    "Windows didn't answer; try again, or from a new terminal window"
                } else {
                    "Flockbar asks the system, then falls back to the `ps` command; check /bin/ps works"
                },
            ),
        );
    } else {
        lines.push(Line::new(
            Level::Ok,
            format!(
                "Process list readable: {}",
                plural(procs.len(), "process", "processes")
            ),
        ));
    }
    if found.is_empty() {
        lines.push(
            Line::new(Level::Info, "No AI coding sessions running")
                .hint("Start one (e.g. `claude`) and run `flockbar doctor` again"),
        );
    } else {
        lines.push(Line::new(
            Level::Ok,
            format!(
                "{} found: {}{}",
                plural(found.len(), "AI coding session", "AI coding sessions"),
                count_by_tool(found),
                // Helper agents (see helpers.rs), only when there are some.
                match crate::helpers::count(found) {
                    0 => String::new(),
                    n => format!(
                        " ({} started by another session)",
                        plural(n, "helper", "helpers")
                    ),
                }
            ),
        ));
    }
    Section {
        title: "Finding sessions".into(),
        lines,
    }
}

/// Read the facts about each `.json` file in the sessions folder. Only
/// `.json` files are looked at; the `.key` files beside them are never
/// opened. Contents are parsed, never printed.
fn scan(dir: &Path) -> Vec<FileFacts> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let pid = path
            .file_stem()
            .and_then(|s| s.to_str())
            // The same strict rule as the session list ("42", not "0042" or
            // "+42"), so the doctor and the list agree on which files count.
            .and_then(sessions::pid_from_stem);
        let oversized = entry
            .metadata()
            .map(|m| m.len() > sessions::MAX_FILE_BYTES)
            .unwrap_or(true);
        let parsed = if pid.is_some() && !oversized {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| sessions::parse(&t))
        } else {
            None
        };
        out.push(FileFacts {
            pid,
            oversized,
            parsed,
        });
    }
    out
}

/// Claude Code's status files: where, how many, and why any were ignored.
fn status_files(by_pid: &HashMap<u32, &Proc>, found: &[Session], r: &Redactor) -> Section {
    let mut lines = Vec::new();
    let claude_running = found
        .iter()
        .filter(|s| s.agent == "claude" && s.host.container.is_none())
        .count();
    let from_env = std::env::var_os("CLAUDE_CONFIG_DIR").is_some();
    let Some(dir) = sessions::sessions_dir() else {
        lines.push(
            Line::new(Level::Warn, "Couldn't work out your home folder")
                .hint("Set HOME (USERPROFILE on Windows), or CLAUDE_CONFIG_DIR"),
        );
        return Section {
            title: "Claude Code status files".into(),
            lines,
        };
    };
    let shown = r.path(&dir.to_string_lossy());
    let source = if from_env {
        " (from CLAUDE_CONFIG_DIR)"
    } else {
        ""
    };
    if !dir.is_dir() {
        let level = if claude_running > 0 {
            Level::Warn
        } else {
            Level::Info
        };
        lines.push(
            Line::new(level, format!("Folder not found: {shown}{source}")).hint(
                "Claude Code makes it when a session starts. If you keep Claude's settings \
                 somewhere else, set CLAUDE_CONFIG_DIR to that folder",
            ),
        );
        return Section {
            title: "Claude Code status files".into(),
            lines,
        };
    }
    lines.push(Line::new(Level::Ok, format!("Folder: {shown}{source}")));

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let facts = scan(&dir);
    let states: Vec<(Option<u32>, FileState)> = facts
        .iter()
        .map(|f| (f.pid, classify(f, by_pid, now)))
        .collect();
    let mut counts: Vec<(FileState, usize)> = Vec::new();
    for (_, s) in &states {
        match counts.iter_mut().find(|(k, _)| k == s) {
            Some((_, n)) => *n += 1,
            None => counts.push((*s, 1)),
        }
    }
    counts.sort();
    let matched = counts
        .iter()
        .find(|(s, _)| *s == FileState::Matched)
        .map_or(0, |(_, n)| *n);
    let mut summary = Line::new(
        Level::Ok,
        format!(
            "{}: {matched} in use, {} ignored",
            plural(facts.len(), ".json file", ".json files"),
            facts.len() - matched
        ),
    );
    for (state, n) in &counts {
        if *state != FileState::Matched {
            summary = summary.more(format!("{n} {}", state.reason()));
        }
    }
    lines.push(summary);
    if let Some(text) = status_counts(found) {
        lines.push(Line::new(Level::Ok, text));
    }
    if counts
        .iter()
        .any(|(s, _)| matches!(s, FileState::Oversized | FileState::Unparsable))
    {
        lines.push(
            Line::new(Level::Warn, "Some status files couldn't be used").hint(
                "If a running session is missing its name, restart it; Claude Code \
                 writes a fresh file. Files left by ended sessions are harmless",
            ),
        );
    }

    // Running Claude Code sessions with no usable status file.
    let used: Vec<u32> = states
        .iter()
        .filter(|(_, s)| *s == FileState::Matched)
        .filter_map(|(p, _)| *p)
        .collect();
    let missing = found
        .iter()
        .filter(|s| s.agent == "claude" && s.host.container.is_none() && !used.contains(&s.pid))
        .count();
    if missing > 0 {
        lines.push(
            Line::new(
                Level::Warn,
                format!(
                    "{} without a status file, so no name or busy/idle",
                    plural(missing, "Claude Code session", "Claude Code sessions")
                ),
            )
            .hint("Older Claude Code versions don't write one; update Claude Code and restart the session"),
        );
    }
    Section {
        title: "Claude Code status files".into(),
        lines,
    }
}

/// What the running Claude Code sessions' status files say, e.g.
/// "Sessions: 1 busy, 2 idle, 1 waiting for you". Counts only, never
/// names. A status this version doesn't know is counted as "other" (the
/// table still shows it as it is). None when no Claude Code session is
/// running.
fn status_counts(found: &[Session]) -> Option<String> {
    let claude: Vec<&Session> = found.iter().filter(|s| s.agent == "claude").collect();
    if claude.is_empty() {
        return None;
    }
    let n = |status: &str| claude.iter().filter(|s| s.status == status).count();
    let (busy, idle, waiting) = (n("busy"), n("idle"), n(crate::menu_layout::WAITING));
    let mut text = format!("Sessions: {busy} busy, {idle} idle, {waiting} waiting for you");
    let other = claude.len() - busy - idle - waiting;
    if other > 0 {
        text.push_str(&format!(", {other} other or unknown"));
    }
    Some(text)
}

/// One entry per session: tool, app, terminal, folder, and whether jumping
/// to it should work here.
fn each_session(found: &[Session], os: &str, desktop: focus::Desktop, r: &mut Redactor) -> Section {
    let mut lines = Vec::new();
    for s in found {
        let (likely, why) = focus::likely(s, os, desktop);
        let jump = match likely {
            Likely::ExactTab => "exact tab",
            Likely::AppOnly => "app only",
            Likely::NotSupported => "not supported",
        };
        let unknown_app = s.host.label == "unknown";
        let level = if unknown_app {
            Level::Warn
        } else {
            match likely {
                Likely::ExactTab | Likely::AppOnly => Level::Ok,
                Likely::NotSupported => Level::Info,
            }
        };
        let mut line = Line::new(
            level,
            format!("{} {} (PID {})", s.agent_name, r.name(&s.name), s.pid),
        )
        .more(format!(
            "app: {} · tty: {} · folder: {}",
            r.host(&s.host.label),
            s.tty.as_deref().unwrap_or("none"),
            r.folder(&s.cwd)
        ))
        .more(format!("jump: {jump} ({why})"));
        if unknown_app {
            line = line.hint(
                "Flockbar names the app by following the programs that started this one; \
                 the chain ended before reaching an app (started by a background service, \
                 or its terminal was closed). It's still listed; only jumping is affected",
            );
        }
        lines.push(line);
    }
    let in_ghostty = found
        .iter()
        .any(|s| s.host.label.split(" / ").next() == Some("Ghostty"));
    if found.is_empty() {
        lines.push(Line::new(Level::Info, "None running"));
    }
    if os == "macos" && in_ghostty {
        lines.push(Line::new(
            Level::Info,
            "Ghostty: if jumping only brings Ghostty forward, that tab's title no longer \
             matches the session's name",
        ));
    }
    if os == "linux" {
        lines.extend(linux_jumping(
            desktop.display,
            procs::find_tool("wmctrl").is_some(),
            procs::find_tool("xdotool").is_some(),
        ));
    }
    if os == "macos" && !found.is_empty() {
        lines.push(Line::new(
            Level::Info,
            "macOS asks once whether Flockbar may control iTerm, Terminal or Ghostty; \
             if you said no, change it in System Settings › Privacy & Security › Automation",
        ));
    }
    Section {
        title: "Sessions".into(),
        lines,
    }
}

/// On Linux, what jumping to a session can use: the kind of desktop
/// (X11, Wayland or none) and whether the window tools are installed.
fn linux_jumping(display: focus::Display, wmctrl: bool, xdotool: bool) -> Vec<Line> {
    use focus::Display;
    let found = |yes: bool| if yes { "found" } else { "not installed" };
    let mut desk = Line::new(
        Level::Info,
        format!("Desktop: {} (for jumping to sessions)", display.name()),
    );
    desk = match display {
        Display::X11 => desk,
        Display::Wayland => desk.hint(
            "Wayland doesn't let apps bring other windows forward; jumping can only pick the \
             tmux pane",
        ),
        Display::None => desk.hint("No desktop: jumping can only pick the tmux pane"),
    };
    let mut tools = Line::new(
        if display == Display::X11 && !wmctrl && !xdotool {
            Level::Warn
        } else {
            Level::Info
        },
        format!("wmctrl: {} · xdotool: {}", found(wmctrl), found(xdotool)),
    );
    if display == Display::X11 && !wmctrl && !xdotool {
        tools = tools.hint(focus::INSTALL_WMCTRL);
    }
    vec![desk, tools]
}

/// Which machine readings work on this computer.
fn machine(m: &usage::Machine, os: &str) -> Section {
    let mac = os == "macos";
    let mut lines = Vec::new();
    if m.cores > 0 {
        lines.push(Line::new(
            Level::Ok,
            format!("CPU: {:.0}% across {} cores", m.cpu_percent, m.cores),
        ));
    } else {
        lines.push(Line::new(Level::Warn, "CPU: couldn't be read"));
    }
    if m.memory_total_bytes > 0 {
        lines.push(Line::new(
            Level::Ok,
            format!(
                "Memory: {} of {} in use",
                usage::human_bytes(m.memory_used_bytes),
                usage::human_bytes(m.memory_total_bytes)
            ),
        ));
    } else {
        lines.push(Line::new(Level::Warn, "Memory: couldn't be read"));
    }
    lines.push(match (&m.memory_pressure, mac) {
        (Some(p), _) => Line::new(Level::Ok, format!("Memory pressure: readable (now {p})")),
        (None, true) => Line::new(Level::Warn, "Memory pressure: couldn't be read")
            .hint("Flockbar asks `sysctl kern.memorystatus_vm_pressure_level`"),
        (None, false) => Line::new(Level::Info, "Memory pressure: only read on macOS"),
    });
    lines.push(match (m.gpu_percent, mac) {
        (Some(g), _) => Line::new(Level::Ok, format!("GPU: {g:.0}%")),
        (None, true) => Line::new(Level::Warn, "GPU: couldn't be read")
            .hint("`ioreg` didn't report the GPU's use; some older Macs don't"),
        (None, false) => Line::new(Level::Info, "GPU: not read on this system yet"),
    });
    lines.push(match (&m.battery, os) {
        (Some(b), _) => Line::new(Level::Ok, usage::battery_text(b)),
        (None, "windows") => Line::new(Level::Info, "Battery: not read on Windows yet"),
        (None, _) => Line::new(Level::Info, "Battery: none found (normal on a desktop)"),
    });
    lines.push(match (&m.thermal, mac) {
        (Some(t), _) => Line::new(Level::Ok, format!("Thermal state: readable (now {t})")),
        (None, true) => Line::new(Level::Warn, "Thermal: couldn't be read")
            .hint("Flockbar asks `pmset -g therm`"),
        (None, false) => Line::new(Level::Info, "Thermal: only read on macOS"),
    });
    Section {
        title: "Machine readings".into(),
        lines,
    }
}

/// tmux, Docker and local model servers.
fn other_programs(models: &[ModelServer]) -> Section {
    let mut lines = Vec::new();

    let panes = host::tmux_panes().len();
    let tmux_installed = procs::find_tool("tmux").is_some();
    lines.push(if panes > 0 {
        Line::new(
            Level::Ok,
            format!("tmux: running, {}", plural(panes, "pane", "panes")),
        )
    } else if tmux_installed {
        Line::new(Level::Info, "tmux: installed, not running")
    } else {
        Line::new(Level::Info, "tmux: not installed")
    });

    lines.push(match containers::probe() {
        containers::DockerStatus::NotInstalled => Line::new(Level::Info, "Docker: not installed"),
        containers::DockerStatus::NotAnswering => {
            Line::new(Level::Info, "Docker: installed, not running")
                .hint("Only matters if your agents run in containers; Flockbar never starts Docker")
        }
        containers::DockerStatus::TimedOut => {
            Line::new(Level::Warn, "Docker: didn't answer within 1.5 seconds")
                .hint("Docker may be stuck; restarting Docker Desktop usually fixes it")
        }
        containers::DockerStatus::Running(n) => Line::new(
            Level::Ok,
            format!("Docker: running, {}", plural(n, "container", "containers")),
        ),
    });

    if models.is_empty() {
        lines.push(Line::new(
            Level::Info,
            "Local model servers: none running (LM Studio, Ollama, llama.cpp)",
        ));
    }
    for m in models {
        lines.push(match (&m.models, &m.note) {
            (Some(loaded), _) => Line::new(
                Level::Ok,
                format!(
                    "{}: answered, {} loaded",
                    m.name,
                    plural(loaded.len(), "model", "models")
                ),
            ),
            (None, note) => {
                let why = note.as_deref().unwrap_or("no reply");
                let hint = match m.kind.as_str() {
                    "lmstudio" => {
                        "Turn its server on: Developer tab › Start server (or `lms server start`)"
                    }
                    "ollama" => "Flockbar asks 127.0.0.1:11434; check Ollama is listening there",
                    _ => "Flockbar asks the --port it was started with, or 9931 and 8080",
                };
                Line::new(
                    Level::Warn,
                    format!("{}: running, but didn't answer ({why})", m.name),
                )
                .hint(hint)
            }
        });
    }
    Section {
        title: "Other programs".into(),
        lines,
    }
}

/// Where the menu bar app keeps its settings. Must match `settings::path`
/// in src/bin/menu/settings.rs. (`flockbar today` uses it too, to tell
/// whether the timeline is switched on.)
pub fn settings_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support/Flockbar"));
    #[cfg(windows)]
    let dir = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Flockbar"));
    #[cfg(not(any(target_os = "macos", windows)))]
    let dir = crate::desktop_entry::config_home(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
    .map(|c| c.join("flockbar"));
    dir.map(|d| d.join("settings.json"))
}

/// The menu bar app's lock file (so only one copy runs). Must match
/// `single_instance` in src/bin/menu/main.rs. Note it isn't the same
/// folder as the settings on Windows (LOCALAPPDATA, not APPDATA).
pub fn lock_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support/Flockbar"));
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("Flockbar"));
    #[cfg(not(any(target_os = "macos", windows)))]
    let dir = crate::desktop_entry::config_home(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
    .map(|c| c.join("flockbar"));
    dir.map(|d| d.join("running.lock"))
}

/// The menu bar / tray app: installed, running, starting at sign-in, and
/// its settings.
fn app(procs: &[Proc], os: &str, r: &Redactor) -> Section {
    let mut lines = Vec::new();
    let menu_procs: Vec<&Proc> = procs.iter().filter(|p| p.name == "flockbar-menu").collect();
    let running: Vec<u32> = menu_procs.iter().map(|p| p.pid).collect();
    // A running copy says where it's installed, even somewhere unusual.
    let running_app = menu_procs
        .iter()
        .find_map(|p| host::app_bundle_path(&p.exe))
        .map(PathBuf::from);
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .map(|d| {
            d.join(if os == "windows" {
                "flockbar-menu.exe"
            } else {
                "flockbar-menu"
            })
        })
        .filter(|p| p.is_file());

    let title = if os == "macos" {
        "Menu bar app"
    } else {
        "Tray app"
    };

    if os == "macos" {
        let mut places = vec![PathBuf::from("/Applications/Flockbar.app")];
        if let Some(h) = sessions::home_dir() {
            places.push(PathBuf::from(h).join("Applications/Flockbar.app"));
        }
        match places
            .iter()
            .find(|p| p.is_dir())
            .or(running_app.as_ref())
            .or(beside.as_ref())
        {
            Some(p) => lines.push(Line::new(
                Level::Ok,
                format!("Installed: {}", r.path(&p.to_string_lossy())),
            )),
            None => lines.push(
                Line::new(
                    Level::Info,
                    "Flockbar.app isn't in /Applications or ~/Applications",
                )
                .hint("Only needed for the menu bar icon: get the .dmg, or `brew install --cask dcodeaus/tap/flockbar`"),
            ),
        }
    } else {
        match &beside {
            Some(p) => lines.push(Line::new(
                Level::Ok,
                format!(
                    "Installed beside the command-line tool: {}",
                    r.path(&plain(p))
                ),
            )),
            None => lines.push(Line::new(
                Level::Info,
                "Not installed beside the command-line tool",
            )),
        }
    }

    lines.push(if running.is_empty() {
        Line::new(Level::Info, "Not running")
    } else {
        let pids: Vec<String> = running.iter().map(u32::to_string).collect();
        Line::new(Level::Ok, format!("Running (PID {})", pids.join(", ")))
    });

    if os == "macos" {
        lines.push(Line::new(
            Level::Info,
            "Notifications: can't be checked from the command line; look in \
             System Settings › Notifications › Flockbar",
        ));
    }
    if os == "windows" {
        // The "start at sign-in" entry the tray app adds (see `login` in
        // src/bin/menu/login.rs). `reg query` prints the entry only if it exists.
        let out = procs::run(
            "reg.exe",
            &[
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Flockbar",
            ],
        );
        lines.push(if out.contains("Flockbar") {
            Line::new(Level::Ok, "Starts at sign-in")
        } else {
            Line::new(Level::Info, "Doesn't start at sign-in")
                .hint("Tick Open at login in the tray menu to have it start by itself")
        });
    }

    if os == "linux" {
        // The autostart file the tray app's "Open at login" writes (see
        // `login` in src/bin/menu/login.rs). Only its on/off state and the
        // program it starts are shown.
        if let Some(f) = crate::desktop_entry::autostart_file() {
            let text = std::fs::read_to_string(&f).ok();
            lines.push(match text {
                Some(t) if crate::desktop_entry::autostart_enabled(&t) => {
                    let starts = crate::desktop_entry::exec_program(&t).unwrap_or_default();
                    Line::new(Level::Ok, "Starts at login")
                        .more(format!("Autostart file: {}", r.path(&plain(&f))))
                        .more(format!("Starts: {}", r.path(&starts)))
                }
                Some(_) => Line::new(
                    Level::Info,
                    "Doesn't start at login (switched off in the autostart file)",
                ),
                None => Line::new(Level::Info, "Doesn't start at login")
                    .hint("Tick Open at login in the tray menu to have it start by itself"),
            });
        }
        lines.push(match procs::find_tool("notify-send") {
            Some(notify_send) => {
                Line::new(Level::Ok, format!("Notifications: {notify_send} found"))
            }
            None => Line::new(Level::Info, "Notifications: notify-send isn't installed")
                .hint("On Debian or Ubuntu: sudo apt install libnotify-bin"),
        });
    }

    match settings_path() {
        Some(p) if p.is_file() => {
            let shown = r.path(&plain(&p));
            match std::fs::read_to_string(&p)
                .ok()
                .and_then(|t| settings_switches(&t))
            {
                Some((switches, other)) => {
                    let mut line = Line::new(Level::Ok, format!("Settings: {shown}"));
                    for (k, v) in switches {
                        line = line.more(format!("{k}: {v}"));
                    }
                    if other > 0 {
                        line = line.more(format!("({other} other values not shown)"));
                    }
                    lines.push(line);
                }
                None => lines.push(
                    Line::new(Level::Warn, format!("Settings file can't be read: {shown}"))
                        .hint("The app uses its defaults; delete the file and it makes a new one"),
                ),
            }
        }
        Some(p) => lines.push(Line::new(
            Level::Info,
            format!(
                "Settings: none saved yet, defaults in use ({})",
                r.path(&plain(&p))
            ),
        )),
        None => lines.push(Line::new(
            Level::Info,
            "Settings: no home folder to keep them in",
        )),
    }
    // The optional timeline: on or off, how many days are stored and how
    // many of their lines couldn't be read. Never what's in them.
    if let Some(dir) = crate::timeline::dir() {
        let days = crate::timeline::days_stored(&dir);
        let stored = plural(days, "day", "days");
        let shown = r.path(&plain(&dir));
        lines.push(if crate::timeline::setting_on() {
            Line::new(
                Level::Info,
                format!("Timeline: on, {stored} stored ({shown})"),
            )
        } else if days > 0 {
            Line::new(
                Level::Info,
                format!("Timeline: off, {stored} still stored ({shown})"),
            )
            .hint("Clear timeline in the app's Settings deletes them")
        } else {
            Line::new(Level::Info, "Timeline: off (the default)")
        });
        if let Some(l) = timeline_skipped(crate::timeline::skipped_lines(&dir)) {
            lines.push(l);
        }
    }
    if let Some(p) = lock_path() {
        let shown = r.path(&plain(&p));
        lines.push(if p.is_file() {
            // The file stays after the app quits; whether the app is
            // running comes from the process list above.
            Line::new(Level::Info, format!("Lock file: present ({shown})"))
        } else {
            Line::new(
                Level::Info,
                format!("Lock file: none, the app hasn't run yet ({shown})"),
            )
        });
    }
    Section {
        title: title.into(),
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::fake;

    #[test]
    fn skipped_timeline_lines_are_reported_only_when_there_are_some() {
        use crate::timeline::Skipped;
        assert!(timeline_skipped(Skipped::default()).is_none());
        let l = timeline_skipped(Skipped {
            newer: 3,
            unreadable: 1,
        })
        .unwrap();
        assert_eq!(
            l.text,
            "Timeline: skipped 4 lines (3 from a newer version of Flockbar, 1 unreadable)"
        );
        assert!(l.hint.is_some());
        let l = timeline_skipped(Skipped {
            newer: 0,
            unreadable: 2,
        })
        .unwrap();
        assert_eq!(l.text, "Timeline: skipped 2 lines (2 unreadable)");
    }

    #[test]
    fn linux_jumping_lines() {
        use focus::Display;
        let text = |d, w, x| {
            render(
                &Report {
                    sections: vec![Section {
                        title: "t".into(),
                        lines: linux_jumping(d, w, x),
                    }],
                    essential_failed: false,
                    redacted: false,
                },
                false,
            )
        };
        let none = text(Display::X11, false, false);
        assert!(none.contains("Desktop: X11") && none.contains("sudo apt install wmctrl"));
        let ok = text(Display::X11, true, false);
        assert!(ok.contains("wmctrl: found · xdotool: not installed"));
        assert!(!ok.contains("apt install"));
        assert!(text(Display::Wayland, false, false).contains("Wayland doesn't let"));
    }

    fn report(redact: bool) -> Report {
        Report {
            sections: vec![Section {
                title: "Test".into(),
                lines: vec![
                    Line::new(Level::Ok, "fine"),
                    Line::new(Level::Warn, "hmm").hint("do this"),
                    Line::new(Level::Fail, "broken").more("detail"),
                    Line::new(Level::Info, "fact"),
                ],
            }],
            essential_failed: false,
            redacted: redact,
        }
    }

    #[test]
    fn plain_output_uses_words_and_no_escape_codes() {
        let text = render(&report(false), false);
        assert!(!text.contains('\x1b'));
        for word in ["ok   fine", "warn hmm", "fail broken", "info fact"] {
            assert!(text.contains(word), "missing {word:?} in\n{text}");
        }
        assert!(text.contains("hint: do this"));
        assert!(text.contains("detail"));
        assert!(text.trim_end().ends_with(FOOTER));
        assert!(!text.contains('✓'));
    }

    #[test]
    fn fancy_output_uses_symbols() {
        let text = render(&report(false), true);
        for sym in ['✓', '!', '✗', '·', '→'] {
            assert!(text.contains(sym), "missing {sym}");
        }
        assert!(text.contains('\x1b'));
    }

    #[test]
    fn control_characters_in_report_text_are_cleaned() {
        let report = Report {
            sections: vec![Section {
                title: "T\u{1b}[2J".into(),
                lines: vec![Line::new(Level::Info, "name \u{1b}]0;pwned\u{7}")
                    .more("folder \u{202e}x")
                    .hint("app \u{9b}31m")],
            }],
            essential_failed: false,
            redacted: false,
        };
        let plain = render(&report, false);
        assert!(
            !plain.contains(['\u{1b}', '\u{7}', '\u{9b}', '\u{202e}']),
            "{plain:?}"
        );
        assert!(plain.contains("name ?]0;pwned?"), "{plain}");
        // Fancy output still has our own colour codes, and only those.
        let fancy = render(&report, true);
        assert!(fancy.contains("\x1b[1m"));
        assert!(
            !fancy.contains("\x1b[2J") && !fancy.contains("\x1b]0"),
            "{fancy:?}"
        );
    }

    #[test]
    fn redacted_report_says_so() {
        let text = render(&report(true), false);
        assert!(text.contains(FOOTER_REDACTED));
        assert!(!text.contains(FOOTER));
    }

    #[test]
    fn redaction_replaces_names_consistently() {
        let mut r = Redactor::new(true, Some("/Users/sam".into()));
        assert_eq!(r.name("Secret project"), "[session 1]");
        assert_eq!(r.name("Other"), "[session 2]");
        assert_eq!(r.name("Secret project"), "[session 1]");
        assert_eq!(r.name(""), "(no name)");
        assert_eq!(r.folder("/Users/sam/code/acme"), "[folder 1]");
        assert_eq!(r.folder("/Users/sam/code/acme"), "[folder 1]");
        assert_eq!(
            r.host("Ghostty / tmux work:2.0"),
            "Ghostty / tmux [tmux 1]:2.0"
        );
        assert_eq!(r.host("Docker: agent-box"), "Docker: [container 1]");
        assert_eq!(r.host("iTerm"), "iTerm");
        // Our own paths keep their shape, without the user name.
        assert_eq!(r.path("/Users/sam/.claude/sessions"), "~/.claude/sessions");

        let mut off = Redactor::new(false, Some("/Users/sam".into()));
        assert_eq!(off.name("Fix tests"), "\"Fix tests\"");
        assert_eq!(off.folder("/Users/sam/code/acme"), "~/code/acme");
        assert_eq!(off.host("tmux work:2.0"), "tmux work:2.0");
    }

    #[test]
    fn redacted_session_lines_leak_nothing() {
        let mut r = Redactor::new(true, Some("/Users/sam".into()));
        let s = Session {
            pid: 42,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: "Ghostty / tmux clientwork:1.0".into(),
            tty: Some("ttys004".into()),
            status: "idle".into(),
            name: "Acme merger notes".into(),
            cwd: "/Users/sam/clients/acme".into(),
            project: "acme".into(),
            project_dir: "/Users/sam/clients/acme".into(),
            uptime_secs: 10,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: host::Host {
                label: "Ghostty / tmux clientwork:1.0".into(),
                tmux_target: Some("clientwork:1.0".into()),
                ..Default::default()
            },
        };
        let desktop = focus::Desktop {
            display: focus::Display::X11,
            window_tool: true,
        };
        let section = each_session(&[s], "macos", desktop, &mut r);
        let text = render(
            &Report {
                sections: vec![section],
                essential_failed: false,
                redacted: true,
            },
            false,
        );
        for secret in ["Acme", "acme", "clientwork", "sam"] {
            assert!(!text.contains(secret), "{secret:?} leaked:\n{text}");
        }
        assert!(text.contains("[session 1]") && text.contains("[folder 1]"));
    }

    #[test]
    fn install_method_from_path() {
        let same = |p: &str| install_method(p, p);
        assert_eq!(
            same("/Users/sam/.local/bin/flockbar"),
            Some("install script (install.sh)")
        );
        assert_eq!(
            same("/opt/homebrew/Cellar/flockbar/0.1.7/bin/flockbar"),
            Some("Homebrew")
        );
        assert_eq!(
            install_method(
                "/opt/homebrew/bin/flockbar",
                "/Applications/Flockbar.app/Contents/MacOS/flockbar"
            ),
            Some("Homebrew cask (the copy inside Flockbar.app)")
        );
        assert_eq!(
            same("/Applications/Flockbar.app/Contents/MacOS/flockbar"),
            Some(".dmg (the copy inside Flockbar.app)")
        );
        assert_eq!(same("/home/sam/.cargo/bin/flockbar"), Some("cargo install"));
        assert_eq!(
            same("/home/sam/code/flockbar/target/release/flockbar"),
            Some("development build (cargo build)")
        );
        assert_eq!(
            same(r"C:\Users\Sam\AppData\Local\Programs\flockbar\flockbar.exe"),
            Some("install script (install.ps1)")
        );
        assert_eq!(same("/srv/tools/flockbar"), None);
    }

    #[test]
    fn status_counts_include_waiting_and_unknown() {
        let claude = |status: &str| Session {
            pid: 1,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: String::new(),
            tty: None,
            status: status.into(),
            name: String::new(),
            cwd: String::new(),
            project: String::new(),
            project_dir: String::new(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: Default::default(),
        };
        assert_eq!(status_counts(&[]), None);
        let found = [
            claude("busy"),
            claude("waiting"),
            claude("idle"),
            claude("idle"),
            claude("thinking"),
        ];
        assert_eq!(
            status_counts(&found).as_deref(),
            Some("Sessions: 1 busy, 2 idle, 1 waiting for you, 1 other or unknown")
        );
    }

    #[test]
    fn status_file_classification() {
        let now = 1_800_000_000;
        let claude = Proc {
            elapsed: 3600,
            ..fake(100, 1, "claude", "claude")
        };
        let other = fake(200, 1, "/usr/bin/vim", "vim");
        let procs = [claude, other];
        let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        let file = |pid: Option<u32>, started: Option<u64>| FileFacts {
            pid,
            oversized: false,
            parsed: Some(SessionFile {
                started_at: started,
                ..Default::default()
            }),
        };
        let right_start = Some((now - 3600) * 1000);

        assert_eq!(
            classify(&file(Some(100), right_start), &by_pid, now),
            FileState::Matched
        );
        assert_eq!(
            classify(&file(Some(100), Some(1000)), &by_pid, now),
            FileState::StartMismatch
        );
        assert_eq!(
            classify(&file(Some(200), right_start), &by_pid, now),
            FileState::OtherProgram
        );
        assert_eq!(
            classify(&file(Some(999), right_start), &by_pid, now),
            FileState::Ended
        );
        assert_eq!(
            classify(&file(None, right_start), &by_pid, now),
            FileState::BadName
        );
        let big = FileFacts {
            pid: Some(100),
            oversized: true,
            parsed: None,
        };
        assert_eq!(classify(&big, &by_pid, now), FileState::Oversized);
        let junk = FileFacts {
            pid: Some(100),
            oversized: false,
            parsed: None,
        };
        assert_eq!(classify(&junk, &by_pid, now), FileState::Unparsable);
    }

    #[test]
    fn settings_show_only_switches() {
        let (sw, other) = settings_switches(r#"{"notify_waiting": false, "secret": "x"}"#).unwrap();
        assert_eq!(sw, vec![("notify_waiting".to_string(), false)]);
        assert_eq!(other, 1);
        assert!(settings_switches("not json").is_none());
        assert!(settings_switches("[true]").is_none());
    }

    #[test]
    fn counts_sessions_by_tool() {
        let mk = |agent: &str| Session {
            pid: 1,
            parent_pid: None,
            agent: agent.into(),
            agent_name: String::new(),
            app: String::new(),
            tty: None,
            status: String::new(),
            name: String::new(),
            cwd: String::new(),
            project: String::new(),
            project_dir: String::new(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: Default::default(),
        };
        let found = [mk("codex"), mk("claude"), mk("claude")];
        assert_eq!(count_by_tool(&found), "2 Claude Code, 1 Codex CLI");
        assert_eq!(count_by_tool(&[]), "");
    }

    #[test]
    fn finding_sessions_mentions_helpers() {
        let mk = |pid: u32, parent: Option<u32>| Session {
            parent_pid: parent,
            agent: "claude".into(),
            ..crate::helpers::tests::session(pid, None)
        };
        let text = |found: &[Session]| {
            finding(&[crate::procs::fake(1, 0, "x", "x")], found).lines[1]
                .text
                .clone()
        };
        let one = [mk(12, None)];
        assert_eq!(text(&one), "1 AI coding session found: 1 Claude Code");
        let three = [mk(12, None), mk(34, Some(12)), mk(35, Some(12))];
        assert_eq!(
            text(&three),
            "3 AI coding sessions found: 3 Claude Code (2 helpers started by another session)"
        );
    }
}
