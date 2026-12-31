//! The optional "today" timeline: a short daily summary of which agents
//! were busy, for how long, and how long each one waited for you.
//!
//! WHAT IT DOES
//!   When you tick Settings › "Keep a timeline of agent activity" in the
//!   menu bar / tray app, the app writes one line to a file each time a
//!   session starts, goes busy, goes idle or ends. `flockbar today` and the
//!   menu's "Today" submenu fold those lines into totals per session:
//!   "Add login page: busy 1h 20m, waited 25m, 6 turns".
//!
//! WHAT IS STORED (and what isn't)
//!   Only: a session key (Claude's session id, or the process id), the
//!   tool's name ("Claude Code"), the session's name (the same one the menu
//!   already shows), the project folder's name, and the time of each change.
//!   Never conversation content, prompts or file contents: the app doesn't
//!   read those in the first place (see
//!   docs/decisions/0002-no-conversation-content.md). Nothing is sent
//!   anywhere. The full reasoning is in docs/decisions/0004-opt-in-timeline.md.
//!
//! WHERE
//!   One file per day, named like 2026-12-30.jsonl, in:
//!     macOS    ~/Library/Application Support/Flockbar/timeline/
//!     Windows  %LOCALAPPDATA%\Flockbar\timeline\
//!     Linux    $XDG_DATA_HOME/flockbar/timeline/ (or ~/.local/share/...)
//!   On macOS and Linux the folder is private to you (0700) and each file
//!   too (0600). Files older than 14 days are deleted when the app starts
//!   and each day after. A day's file stops growing at about 2 MB (a note
//!   says so in the file); that's tens of thousands of changes, far more
//!   than a real day has.
//!
//! WHO WRITES IT
//!   Only the menu bar / tray app, because it runs all day, and only while
//!   the setting is ticked. It doesn't look at anything extra: it reuses
//!   the sessions it already finds every few seconds and writes a line only
//!   when something changed. The command-line tool never records; `flockbar
//!   today` only reads.
//!
//! HOW THE FILE IS WRITTEN
//!   This is the log-structured, append-only pattern (Designing
//!   Data-Intensive Applications, chapter 3): lines are only ever added to
//!   the end of the file, never changed in place, and each line goes out
//!   in one write. A crash can leave at most one half-written last line,
//!   and the reader skips any line it can't understand. The totals are
//!   worked out from the lines when they're read, never stored.

use crate::Session;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Days of files kept, counting today.
pub const KEEP_DAYS: i64 = 14;

/// A day's file stops growing at about this size (bytes).
pub const DAY_CAP: u64 = 2 * 1024 * 1024;

/// No line is ever longer than this (each text field is cut short well
/// below it), so the size check below can never let a file pass the cap.
const MAX_LINE: u64 = 4096;

/// Longest text kept for a name, tool or project, in characters.
const MAX_FIELD: usize = 120;

/// What happened.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The app started recording (it was just opened, or the setting was
    /// ticked). Anything still open from before (the app may have crashed)
    /// is closed at the previous line's time.
    AppStart,
    /// A session was seen for the first time (in this run, or today).
    Started,
    /// The agent started working.
    Busy,
    /// The agent stopped working and is waiting for you.
    Idle,
    /// The agent is blocked mid-turn until you answer (a permission
    /// prompt, say); newer Claude Code versions report it. Written as
    /// "waiting"; older versions of Flockbar skip lines they don't know.
    Waiting,
    /// The session went away (or the app stopped recording).
    Ended,
    /// The day's file reached its size limit; nothing more is written to it.
    Full,
}

/// One line of a timeline file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// When, in seconds since 1970 (UTC), from the wall clock.
    pub t: i64,
    pub ev: Kind,
    /// Which session (Claude's session id, or "pid:1234"). Empty for
    /// app_start and full.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// The tool, e.g. "Claude Code".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// The session's name, as shown in the menu.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The project folder's name (e.g. "flockbar"), not its full path.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
}

impl Event {
    /// An event with no session attached (app_start, full).
    fn bare(t: i64, ev: Kind) -> Event {
        Event {
            t,
            ev,
            key: String::new(),
            agent: String::new(),
            name: String::new(),
            project: String::new(),
        }
    }

    /// An event about a session. Every such line carries the session's
    /// name, so a summary still has it if an earlier line was lost.
    fn about(t: i64, ev: Kind, key: &str, s: &Session) -> Event {
        Event {
            t,
            ev,
            key: cut(key),
            agent: cut(&s.agent_name),
            name: cut(&s.name),
            project: cut(&s.project),
        }
    }
}

/// Text cut to MAX_FIELD characters.
fn cut(s: &str) -> String {
    s.chars().take(MAX_FIELD).collect()
}

// ---------------------------------------------------------------------------
// Where the files live
// ---------------------------------------------------------------------------

/// The timeline folder for a given system, from the environment values
/// that decide it. Pure, so every system's answer can be tested anywhere.
pub fn dir_for(
    os: &str,
    home: Option<OsString>,
    local_app_data: Option<OsString>,
    xdg_data_home: Option<OsString>,
) -> Option<PathBuf> {
    let nonempty = |v: Option<OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
    match os {
        "macos" => nonempty(home).map(|h| h.join("Library/Application Support/Flockbar/timeline")),
        "windows" => nonempty(local_app_data).map(|a| a.join("Flockbar").join("timeline")),
        _ => crate::desktop_entry::data_home(xdg_data_home, home)
            .map(|d| d.join("flockbar").join("timeline")),
    }
}

/// The timeline folder on this computer (None without a home folder).
pub fn dir() -> Option<PathBuf> {
    dir_for(
        std::env::consts::OS,
        std::env::var_os("HOME"),
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("XDG_DATA_HOME"),
    )
}

/// Is the menu app's "Keep a timeline" setting ticked? Read from its
/// settings file (see src/bin/menu/settings.rs); off if there's no file.
pub fn setting_on() -> bool {
    crate::doctor::settings_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| crate::doctor::settings_switches(&t))
        .is_some_and(|(switches, _)| switches.iter().any(|(k, v)| k == "timeline" && *v))
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

/// A calendar day, e.g. (2026, 12, 30).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Day {
    /// The file name for this day: "2026-12-30.jsonl".
    pub fn file_name(self) -> String {
        format!("{self}.jsonl")
    }

    /// Days since 1970-01-01, for counting how old a file is. (The
    /// well-known "days from civil" calculation, by Howard Hinnant.)
    fn number(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// The day a file name stands for, if it's exactly one of ours
/// ("2026-12-30.jsonl"). Anything else in the folder is left alone.
pub fn day_of_file(name: &str) -> Option<Day> {
    let stem = name.strip_suffix(".jsonl")?;
    let b = stem.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !digits(0..4) {
        return None;
    }
    if !digits(5..7) || !digits(8..10) {
        return None;
    }
    let day = Day {
        year: stem[0..4].parse().ok()?,
        month: stem[5..7].parse().ok()?,
        day: stem[8..10].parse().ok()?,
    };
    ((1..=12).contains(&day.month) && (1..=31).contains(&day.day)).then_some(day)
}

/// The local date and time (hour, minute) of a moment, in the given time
/// zone. Pure apart from the zone, so it's tested with fixed zones.
pub fn local_in(t: i64, tz: &jiff::tz::TimeZone) -> (Day, u32, u32) {
    let ts = jiff::Timestamp::from_second(t).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let dt = tz.to_datetime(ts);
    (
        Day {
            year: i32::from(dt.year()),
            month: dt.month() as u32,
            day: dt.day() as u32,
        },
        dt.hour() as u32,
        dt.minute() as u32,
    )
}

/// The local day of a moment, in this computer's time zone.
pub fn local_day(t: i64) -> Day {
    local_in(t, &jiff::tz::TimeZone::system()).0
}

/// "14:05", the local time of a moment.
pub fn clock(t: i64) -> String {
    let (_, h, m) = local_in(t, &jiff::tz::TimeZone::system());
    format!("{h:02}:{m:02}")
}

/// Is the menu bar / tray app running right now? It holds a lock on its
/// `running.lock` file for as long as it runs (see single_instance in
/// src/bin/menu/main.rs), so if the lock can be taken, it isn't. Taken
/// and let go at once; no file, or any doubt, counts as not running.
pub fn app_running(lock: Option<&Path>) -> bool {
    let Some(f) = lock.and_then(|p| std::fs::File::open(p).ok()) else {
        return false;
    };
    matches!(f.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock))
}

/// Where to stop counting sessions still open in today's file: now, if the
/// app is running and so still recording; otherwise at the last thing it
/// recorded (None), since it can't know what happened after it quit.
pub fn today_until(app_running: bool, now: i64) -> Option<i64> {
    app_running.then_some(now)
}

/// Seconds since 1970 now, from the wall clock.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Which of these file names are too old to keep on `today`: files for
/// days KEEP_DAYS or more before it. Files dated in the future (the
/// clock was wrong once) are kept, and names that aren't ours are never
/// picked.
pub fn expired(names: &[String], today: Day) -> Vec<String> {
    names
        .iter()
        .filter(|n| day_of_file(n).is_some_and(|d| today.number() - d.number() >= KEEP_DAYS))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// The events in a file's text, one per line. Lines that can't be read (a
/// half-written last line after a crash, or a hand edit) are skipped, and
/// so are events of a kind this version doesn't know (written by a newer
/// Flockbar), so an older one can still read the rest of the file.
pub fn parse(text: &str) -> Vec<Event> {
    parse_counting(text).0
}

/// Lines `parse` skipped, counted so `flockbar doctor` can mention them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Well-formed events of a kind this version doesn't know (from a
    /// newer Flockbar). Expected after a downgrade; harmless.
    pub newer: usize,
    /// Lines that aren't an event at all: a line cut short by a crash, or
    /// a hand edit. Blank lines don't count.
    pub unreadable: usize,
}

impl Skipped {
    pub fn total(self) -> usize {
        self.newer + self.unreadable
    }
}

/// `parse`, also counting the lines it skipped and why.
pub fn parse_counting(text: &str) -> (Vec<Event>, Skipped) {
    let mut skipped = Skipped::default();
    let mut events = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match serde_json::from_str::<Event>(l) {
            Ok(e) => events.push(e),
            Err(_) => {
                // An event from a newer version still has a time and a
                // kind, just one this version doesn't have.
                let v: Option<serde_json::Value> = serde_json::from_str(l).ok();
                let newer = v.is_some_and(|v| v["t"].is_i64() && v["ev"].is_string());
                if newer {
                    skipped.newer += 1;
                } else {
                    skipped.unreadable += 1;
                }
            }
        }
    }
    (events, skipped)
}

/// The events stored for a day (none if there's no file).
pub fn read_day(dir: &Path, day: Day) -> Vec<Event> {
    read_day_counting(dir, day).0
}

/// How many lines were skipped across every stored day, for `flockbar
/// doctor`. Only the count is reported, never what the lines say.
pub fn skipped_lines(dir: &Path) -> Skipped {
    let mut all = Skipped::default();
    for day in day_files(dir).iter().filter_map(|n| day_of_file(n)) {
        let (_, s) = read_day_counting(dir, day);
        all.newer += s.newer;
        all.unreadable += s.unreadable;
    }
    all
}

/// `read_day`, also counting the lines it skipped.
fn read_day_counting(dir: &Path, day: Day) -> (Vec<Event>, Skipped) {
    use std::io::Read;
    let mut bytes = Vec::new();
    // Read at most a little more than the cap, so a huge file put there
    // by something else can't use up the memory.
    if let Ok(f) = std::fs::File::open(dir.join(day.file_name())) {
        let _ = f.take(DAY_CAP + MAX_LINE).read_to_end(&mut bytes);
    }
    // A crash can cut a name in the middle of a character (an emoji, say).
    // Reading the text "lossily" keeps every other line readable; only the
    // cut one is skipped.
    parse_counting(&String::from_utf8_lossy(&bytes))
}

/// The names of the day files in the folder.
fn day_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| day_of_file(n).is_some())
                .collect()
        })
        .unwrap_or_default()
}

/// How many days are stored (for `flockbar doctor`; this doesn't open them).
pub fn days_stored(dir: &Path) -> usize {
    day_files(dir).len()
}

/// Delete every day file, then the folder if nothing else is in it. Only
/// files named like ours are touched, so a wrong folder can't be emptied.
/// Returns how many files were deleted.
pub fn clear(dir: &Path) -> usize {
    let mut n = 0;
    for name in day_files(dir) {
        if std::fs::remove_file(dir.join(name)).is_ok() {
            n += 1;
        }
    }
    // remove_dir only removes an empty folder.
    let _ = std::fs::remove_dir(dir);
    n
}

/// Delete the files that are too old (see `expired`).
pub fn prune(dir: &Path, today: Day) {
    for name in expired(&day_files(dir), today) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

// ---------------------------------------------------------------------------
// Summarising
// ---------------------------------------------------------------------------

/// One session's totals for a day.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub key: String,
    pub agent: String,
    pub name: String,
    pub project: String,
    /// Seconds the agent was working.
    pub busy_secs: u64,
    /// Seconds it was waiting for you: idle after a busy turn, until it
    /// went busy again or ended, plus any time blocked on you mid-turn
    /// ("waiting", a permission prompt, say).
    pub waiting_secs: u64,
    /// How many turns it took: times it went busy, plus a turn that was
    /// already stuck at a prompt ("waiting") when it was first seen.
    pub turns: u32,
    /// First and last time it was seen, in seconds since 1970.
    pub first_seen: i64,
    pub last_seen: i64,
}

/// What a session was doing, while folding.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Not known (just seen, or the tool doesn't report it).
    Unknown,
    Busy,
    /// Blocked until you answer: always counts as waiting for you.
    Waiting,
    /// Idle; `after_busy` is whether a busy turn came before it today,
    /// which is what makes it "waiting for you".
    Idle {
        after_busy: bool,
    },
    /// Gone (ended, or the app stopped recording).
    Closed,
}

struct Open {
    state: State,
    since: i64,
    summary: Summary,
}

impl Open {
    /// Add the time since the last change to the right total. A negative
    /// interval (the clock went backwards) adds nothing. Times from a
    /// hand-edited file can be absurd, so the sums stop at their limits
    /// instead of overflowing.
    fn close_at(&mut self, t: i64) {
        let d = u64::try_from(t.saturating_sub(self.since)).unwrap_or(0);
        match self.state {
            State::Busy => self.summary.busy_secs = self.summary.busy_secs.saturating_add(d),
            State::Idle { after_busy: true } | State::Waiting => {
                self.summary.waiting_secs = self.summary.waiting_secs.saturating_add(d);
            }
            _ => {}
        }
        if self.state != State::Closed {
            self.summary.last_seen = self.summary.last_seen.max(t);
        }
        self.since = t;
    }
}

/// Fold a day's events (in the order they were written) into totals per
/// session, busiest first.
///
/// `until` is when to stop counting for sessions still open at the end:
/// now, for today. None means the last event's time (a past day, or the
/// app quit or crashed without saying the sessions ended).
pub fn summarise(events: &[Event], until: Option<i64>) -> Vec<Summary> {
    let mut open: HashMap<String, Open> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut last_t: Option<i64> = None;
    for e in events {
        if e.ev == Kind::AppStart {
            // The previous run may have crashed: close what it left open
            // at the last time anything was heard from it.
            let at = last_t.unwrap_or(e.t);
            for o in open.values_mut() {
                o.close_at(at);
                o.state = State::Closed;
            }
        }
        last_t = Some(e.t);
        if e.key.is_empty() {
            continue;
        }
        let o = open.entry(e.key.clone()).or_insert_with(|| {
            order.push(e.key.clone());
            Open {
                state: State::Unknown,
                since: e.t,
                summary: Summary {
                    key: e.key.clone(),
                    agent: String::new(),
                    name: String::new(),
                    project: String::new(),
                    busy_secs: 0,
                    waiting_secs: 0,
                    turns: 0,
                    first_seen: e.t,
                    last_seen: e.t,
                },
            }
        });
        // The newest name wins (a session can be renamed).
        for (field, new) in [
            (&mut o.summary.agent, &e.agent),
            (&mut o.summary.name, &e.name),
            (&mut o.summary.project, &e.project),
        ] {
            if !new.is_empty() {
                field.clone_from(new);
            }
        }
        o.summary.first_seen = o.summary.first_seen.min(e.t);
        o.summary.last_seen = o.summary.last_seen.max(e.t);
        o.close_at(e.t);
        let was = o.state;
        o.state = match e.ev {
            Kind::Started => State::Unknown,
            Kind::Busy => {
                // Going on after a prompt is the same turn, not a new one.
                if !matches!(was, State::Busy | State::Waiting) {
                    o.summary.turns += 1;
                }
                State::Busy
            }
            Kind::Waiting => {
                // A prompt is always part of a turn. Seen without the busy
                // part before it (the app was opened, or midnight passed,
                // while it was waiting), it's a turn we'd otherwise miss.
                if !matches!(was, State::Busy | State::Waiting) {
                    o.summary.turns += 1;
                }
                State::Waiting
            }
            Kind::Idle => State::Idle {
                after_busy: matches!(
                    was,
                    State::Busy | State::Waiting | State::Idle { after_busy: true }
                ),
            },
            Kind::Ended => State::Closed,
            // Never carry a key; handled above.
            Kind::AppStart | Kind::Full => was,
        };
    }
    let end = until.or(last_t).unwrap_or(0);
    let mut out: Vec<Summary> = order
        .into_iter()
        .filter_map(|k| open.remove(&k))
        .map(|mut o| {
            if o.state != State::Closed {
                o.close_at(end);
            }
            o.summary
        })
        .collect();
    out.sort_by(|a, b| {
        b.busy_secs
            .cmp(&a.busy_secs)
            .then(a.first_seen.cmp(&b.first_seen))
    });
    out
}

/// "1h 20m", "25m", "under 1m".
pub fn duration(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    match (h, m) {
        (0, 0) => "under 1m".into(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// What a session is called in a summary: its name, or the tool and
/// project ("Claude Code in flockbar") when it has none.
pub fn label(s: &Summary) -> String {
    match (s.name.is_empty(), s.project.is_empty()) {
        (false, _) => s.name.clone(),
        (true, false) => format!("{} in {}", s.agent, s.project),
        (true, true) => s.agent.clone(),
    }
}

/// One line for the menu: "Add login page: busy 1h 20m, waited 25m,
/// 6 turns". Not yet cleaned of control characters (the caller does that).
pub fn summary_text(s: &Summary) -> String {
    format!(
        "{}: busy {}, waited {}, {} {}",
        label(s),
        duration(s.busy_secs),
        duration(s.waiting_secs),
        s.turns,
        if s.turns == 1 { "turn" } else { "turns" }
    )
}

/// The sessions worth showing: those that took a turn, were busy or
/// waited for you. (Tools that don't report busy and idle are recorded
/// but have nothing to say.)
pub fn worth_showing(summaries: Vec<Summary>) -> Vec<Summary> {
    summaries
        .into_iter()
        .filter(|s| s.turns > 0 || s.busy_secs > 0 || s.waiting_secs > 0)
        .collect()
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

/// Turns each refresh's list of sessions into events: what started, ended,
/// went busy or went idle since the last refresh. A sibling of
/// waiting::Watcher, which only cares about busy-to-idle after a long turn.
/// Pure (no files), so it's tested on its own.
#[derive(Default)]
pub struct Recorder {
    /// Each session being followed, and its last known status ("busy",
    /// "idle", "waiting", or "" when not known yet).
    known: HashMap<String, &'static str>,
    /// The time and local day of the last refresh.
    last: Option<(i64, Day)>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The events for this refresh, at time `now` on local day `day`.
    ///
    /// Helper agents (sessions started by another session) are left out:
    /// they report to that session, not to you, so "waited for you" means
    /// nothing for them. A helper whose parent has exited counts as
    /// top-level, the same rule as everywhere else.
    pub fn observe(&mut self, sessions: &[Session], now: i64, day: Day) -> Vec<Event> {
        let mut out = Vec::new();
        match self.last {
            None => out.push(Event::bare(now, Kind::AppStart)),
            // A new day: close every session in yesterday's file (at the
            // last refresh, a few seconds before midnight), then start
            // afresh so today's file says what each one is doing.
            Some((last_t, last_day)) if last_day != day => {
                out.extend(self.ended_all(last_t));
            }
            _ => {}
        }
        let depths = crate::helpers::depths(sessions);
        let mut live = Vec::new();
        for (s, depth) in sessions.iter().zip(depths) {
            if depth > 0 {
                continue;
            }
            let key = crate::waiting::key(s);
            let status: &'static str = match s.status.as_str() {
                "busy" => "busy",
                "idle" => "idle",
                "waiting" => "waiting",
                // Not reported, or unreadable this time: keep what we know.
                _ => "",
            };
            match self.known.get(&key) {
                None => {
                    out.push(Event::about(now, Kind::Started, &key, s));
                    if let Some(ev) = kind(status) {
                        out.push(Event::about(now, ev, &key, s));
                    }
                    self.known.insert(key.clone(), status);
                }
                Some(&was) if !status.is_empty() && status != was => {
                    if let Some(ev) = kind(status) {
                        out.push(Event::about(now, ev, &key, s));
                    }
                    self.known.insert(key.clone(), status);
                }
                _ => {}
            }
            live.push(key);
        }
        // Sessions that have gone away.
        let mut gone: Vec<String> = self
            .known
            .keys()
            .filter(|k| !live.contains(k))
            .cloned()
            .collect();
        gone.sort();
        for k in gone {
            self.known.remove(&k);
            out.push(Event {
                key: k,
                ..Event::bare(now, Kind::Ended)
            });
        }
        self.last = Some((now, day));
        out
    }

    /// Recording is stopping (the app is quitting, or the setting was
    /// unticked): every session followed so far has ended, as far as the
    /// timeline knows.
    pub fn stop(&mut self, now: i64) -> Vec<Event> {
        self.last = None;
        self.ended_all(now)
    }

    fn ended_all(&mut self, t: i64) -> Vec<Event> {
        let mut keys: Vec<String> = self.known.drain().map(|(k, _)| k).collect();
        keys.sort();
        keys.into_iter()
            .map(|key| Event {
                key,
                ..Event::bare(t, Kind::Ended)
            })
            .collect()
    }
}

fn kind(status: &str) -> Option<Kind> {
    match status {
        "busy" => Some(Kind::Busy),
        "idle" => Some(Kind::Idle),
        "waiting" => Some(Kind::Waiting),
        _ => None,
    }
}

/// The recorder plus its files: what the menu bar / tray app keeps while
/// the setting is ticked. Today's events are also kept in memory (at most
/// a day file's worth), so the menu's summary never re-reads the file.
pub struct Timeline {
    dir: PathBuf,
    recorder: Recorder,
    today: Day,
    events: Vec<Event>,
}

impl Timeline {
    /// Start recording into `dir`, loading what's already been recorded
    /// today (the app may have been restarted). Old files aren't deleted
    /// here: the menu bar app does that once a day, whether or not it's
    /// recording (`tidy_timeline` in its main.rs, calling `prune`).
    pub fn start(dir: PathBuf, now: i64) -> Timeline {
        let today = local_day(now);
        // The folder is made here (and after clearing), never by a write:
        // if it's deleted while the app runs (by uninstall, or by hand),
        // it stays deleted.
        let _ = ensure_dir(&dir);
        let events = read_day(&dir, today);
        Timeline {
            dir,
            recorder: Recorder::new(),
            today,
            events,
        }
    }

    /// Record what changed in this refresh. Called with the sessions the
    /// app found anyway, so recording costs no extra looking.
    pub fn observe(&mut self, sessions: &[Session], now: i64) {
        let day = local_day(now);
        if day != self.today {
            // A new day: start today's summary from nothing. (Old files
            // are tidied by the app once a day; see `start`.)
            self.today = day;
            self.events.clear();
        }
        let events = self.recorder.observe(sessions, now, day);
        self.write(events);
    }

    /// Stop recording (quitting, or the setting was unticked).
    pub fn stop(&mut self, now: i64) {
        let events = self.recorder.stop(now);
        self.write(events);
    }

    /// Everything was deleted ("Clear timeline"): forget today's events and
    /// start again, so the next refresh records each session afresh.
    pub fn cleared(&mut self) {
        self.recorder = Recorder::new();
        self.events.clear();
        let _ = ensure_dir(&self.dir);
    }

    /// Today's totals so far, for the menu.
    pub fn summary(&self, now: i64) -> Vec<Summary> {
        summarise(&self.events, Some(now))
    }

    fn write(&mut self, events: Vec<Event>) {
        for e in events {
            let day = local_day(e.t);
            if append(&self.dir, day, &e) && day == self.today {
                self.events.push(e);
            }
        }
    }
}

/// Add one event to its day's file. Returns whether it was written.
///
/// The line and its newline go out in one write to a file opened for
/// appending, so a crash can't leave more than one partial line. Once the
/// file passes the cap (less one line's worth), a "full" note is added and
/// nothing more is written to it. Nothing is written if the folder has
/// gone (see Timeline::start).
fn append(dir: &Path, day: Day, e: &Event) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    if !real_dir(dir) {
        return false;
    }
    let path = dir.join(day.file_name());
    // Never follow a link put where the day file should be: it could point
    // anywhere. (Checked just before opening; something running as you
    // could still swap it in between, but that could do worse anyway.)
    if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return false;
    }
    let mut options = std::fs::OpenOptions::new();
    // Read too, to look at the last byte below; writes always go to the end.
    options.create(true).read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let Ok(mut f) = options.open(&path) else {
        return false;
    };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let limit = DAY_CAP - MAX_LINE;
    if size > limit {
        return false; // full for today
    }
    let line = |e: &Event| {
        let mut l = serde_json::to_string(e).unwrap_or_default();
        l.push('\n');
        l
    };
    let mut text = line(e);
    // A crash may have left a half-written last line. Start on a fresh
    // line, so this event isn't glued onto the broken one (which the
    // reader then skips on its own).
    let mut last = [0u8; 1];
    if size > 0
        && f.seek(SeekFrom::Start(size - 1)).is_ok()
        && f.read_exact(&mut last).is_ok()
        && last[0] != b'\n'
    {
        text.insert(0, '\n');
    }
    if f.write_all(text.as_bytes()).is_err() {
        return false;
    }
    if size + text.len() as u64 > limit {
        let _ = f.write_all(line(&Event::bare(e.t, Kind::Full)).as_bytes());
    }
    true
}

/// Is this a real folder (not a link to one)?
fn real_dir(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
}

/// Make the folder if needed, private to you on macOS and Linux. A link
/// where the folder should be is refused, never followed.
fn ensure_dir(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // `mut` is only needed for the Unix permissions below.
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    match b.create(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !real_dir(dir) {
                return Err(std::io::Error::other("not a real folder"));
            }
            // Made earlier, perhaps with looser permissions: tighten them.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
            Ok(())
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(t: i64, ev: Kind, key: &str) -> Event {
        Event {
            key: key.into(),
            name: if key.is_empty() {
                String::new()
            } else {
                format!("task {key}")
            },
            ..Event::bare(t, ev)
        }
    }

    pub(super) fn session(pid: u32, id: &str, status: &str) -> Session {
        Session {
            pid,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: "Ghostty".into(),
            tty: None,
            status: status.into(),
            name: "Add login page".into(),
            cwd: "/tmp/my-app".into(),
            project: "my-app".into(),
            project_dir: "/tmp/my-app".into(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: id.into(),
            usage: Default::default(),
            host: Default::default(),
        }
    }

    const D: Day = Day {
        year: 2026,
        month: 12,
        day: 30,
    };

    #[test]
    fn busy_then_waiting_then_busy_again() {
        let e = [
            ev(0, Kind::AppStart, ""),
            ev(0, Kind::Started, "a"),
            ev(0, Kind::Idle, "a"), // idle at the start: not waiting
            ev(100, Kind::Busy, "a"),
            ev(400, Kind::Idle, "a"),   // 300 busy
            ev(1000, Kind::Busy, "a"),  // 600 waiting
            ev(1060, Kind::Idle, "a"),  // 60 busy
            ev(1100, Kind::Ended, "a"), // 40 waiting
        ];
        let s = summarise(&e, Some(5000));
        assert_eq!(s.len(), 1);
        let s = &s[0];
        assert_eq!((s.busy_secs, s.waiting_secs, s.turns), (360, 640, 2));
        assert_eq!((s.first_seen, s.last_seen), (0, 1100));
        assert_eq!(s.name, "task a");
    }

    #[test]
    fn a_prompt_mid_turn_counts_as_waiting_not_a_new_turn() {
        let e = [
            ev(0, Kind::Started, "a"),
            ev(0, Kind::Busy, "a"),
            ev(100, Kind::Waiting, "a"), // 100 busy
            ev(130, Kind::Busy, "a"),    // 30 waiting, same turn
            ev(200, Kind::Idle, "a"),    // 70 busy
            ev(260, Kind::Ended, "a"),   // 60 waiting
        ];
        let s = &summarise(&e, None)[0];
        assert_eq!((s.busy_secs, s.waiting_secs, s.turns), (170, 90, 1));
        // Written as "waiting".
        assert!(serde_json::to_string(&ev(1, Kind::Waiting, "a"))
            .unwrap()
            .contains(r#""ev":"waiting""#));
    }

    #[test]
    fn a_session_first_seen_waiting_is_counted_and_shown() {
        // The app was opened (or midnight passed) while a session sat at a
        // permission prompt: its first event today is "waiting".
        let e = [
            ev(0, Kind::AppStart, ""),
            ev(0, Kind::Waiting, "a"),
            ev(90, Kind::Busy, "a"),   // 90 waiting, same turn
            ev(150, Kind::Idle, "a"),  // 60 busy
            ev(200, Kind::Ended, "a"), // 50 waiting
        ];
        let s = summarise(&e, None);
        assert_eq!(
            (s[0].busy_secs, s[0].waiting_secs, s[0].turns),
            (60, 140, 1)
        );
        assert_eq!(worth_showing(s).len(), 1);

        // Still waiting when the day's file ends: shown, with its waiting
        // time counted up to now.
        let e = [ev(0, Kind::Waiting, "b")];
        let s = summarise(&e, Some(300));
        assert_eq!((s[0].busy_secs, s[0].waiting_secs, s[0].turns), (0, 300, 1));
        assert_eq!(worth_showing(s).len(), 1);

        // A tool that never reports busy or idle still isn't shown.
        let e = [ev(0, Kind::Started, "c"), ev(500, Kind::Ended, "c")];
        assert!(worth_showing(summarise(&e, None)).is_empty());
    }

    #[test]
    fn waiting_is_recorded() {
        let mut r = Recorder::new();
        r.observe(&[session(1, "a", "busy")], 100, D);
        let e = r.observe(&[session(1, "a", "waiting")], 103, D);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].ev, Kind::Waiting);
        let e = r.observe(&[session(1, "a", "busy")], 106, D);
        assert_eq!(e[0].ev, Kind::Busy);
    }

    #[test]
    fn open_sessions_are_counted_up_to_now_or_the_last_event() {
        let e = [ev(0, Kind::Busy, "a"), ev(50, Kind::Started, "b")];
        // Today: up to now.
        let s = summarise(&e, Some(200));
        let a = s.iter().find(|x| x.key == "a").unwrap();
        assert_eq!((a.busy_secs, a.last_seen), (200, 200));
        // A past day (or the app quit): up to the last event.
        let s = summarise(&e, None);
        let a = s.iter().find(|x| x.key == "a").unwrap();
        assert_eq!(a.busy_secs, 50);
    }

    #[test]
    fn a_crashed_run_is_closed_at_its_last_event() {
        let e = [
            ev(0, Kind::AppStart, ""),
            ev(0, Kind::Busy, "a"),
            ev(100, Kind::Busy, "b"),
            // The app crashed; it was opened again much later.
            ev(9000, Kind::AppStart, ""),
            ev(9000, Kind::Started, "a"),
            ev(9000, Kind::Idle, "a"),
        ];
        let s = summarise(&e, Some(9100));
        let a = s.iter().find(|x| x.key == "a").unwrap();
        // 0..100 busy, then nothing until the restart; idle after the
        // restart isn't "waiting" (no busy turn seen since).
        assert_eq!((a.busy_secs, a.waiting_secs, a.turns), (100, 0, 1));
        let b = s.iter().find(|x| x.key == "b").unwrap();
        assert_eq!(b.busy_secs, 0);
    }

    #[test]
    fn the_clock_going_backwards_adds_nothing() {
        let e = [
            ev(1000, Kind::Busy, "a"),
            ev(400, Kind::Idle, "a"), // clock set back
            ev(500, Kind::Busy, "a"),
            ev(600, Kind::Ended, "a"),
        ];
        let s = &summarise(&e, None)[0];
        assert_eq!((s.busy_secs, s.waiting_secs, s.turns), (100, 100, 2));
        assert_eq!(s.first_seen, 400);
    }

    #[test]
    fn busiest_first_and_names_fall_back() {
        let mut e = vec![ev(0, Kind::Busy, "a"), ev(0, Kind::Busy, "b")];
        e.push(ev(10, Kind::Ended, "a"));
        e.push(ev(20, Kind::Ended, "b"));
        let s = summarise(&e, None);
        assert_eq!(s[0].key, "b");
        let mut x = s[0].clone();
        x.name.clear();
        x.agent = "Claude Code".into();
        x.project = "flockbar".into();
        assert_eq!(label(&x), "Claude Code in flockbar");
        x.project.clear();
        assert_eq!(label(&x), "Claude Code");
    }

    #[test]
    fn menu_wording() {
        let s = Summary {
            key: "k".into(),
            agent: "Claude Code".into(),
            name: "Add login page".into(),
            project: String::new(),
            busy_secs: 4800,
            waiting_secs: 1500,
            turns: 6,
            first_seen: 0,
            last_seen: 0,
        };
        assert_eq!(
            summary_text(&s),
            "Add login page: busy 1h 20m, waited 25m, 6 turns"
        );
        assert_eq!(duration(30), "under 1m");
        assert_eq!(duration(7200), "2h");
        let one = Summary { turns: 1, ..s };
        assert!(summary_text(&one).ends_with("1 turn"));
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let text = concat!(
            "{\"t\":1,\"ev\":\"app_start\"}\n",
            "not json\n",
            "\n",
            "{\"t\":2,\"ev\":\"busy\",\"key\":\"a\",\"name\":\"x\"}\n",
            "{\"t\":3,\"ev\":\"teleported\",\"key\":\"a\"}\n",
            "{\"t\":4,\"ev\":\"idle\",\"key\":\"a\",\"future_field\":7}\n",
            "{\"t\":5,\"ev\":\"idle\",\"ke", // cut off by a crash
        );
        let (e, skipped) = parse_counting(text);
        assert_eq!(
            e.iter().map(|e| e.t).collect::<Vec<_>>(),
            [1, 2, 4],
            "{e:?}"
        );
        assert_eq!(e, parse(text));
        // "teleported" is from a newer version; "not json" and the cut
        // line are unreadable; the blank line isn't counted.
        assert_eq!(
            skipped,
            Skipped {
                newer: 1,
                unreadable: 2
            }
        );
        assert_eq!(parse_counting("").1.total(), 0);
    }

    #[test]
    fn skipped_lines_are_counted_across_days() {
        let dir = std::env::temp_dir().join(format!("fb-timeline-skipped-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(skipped_lines(&dir), Skipped::default());
        std::fs::write(
            dir.join(D.file_name()),
            "{\"t\":1,\"ev\":\"busy\",\"key\":\"a\"}\n{\"t\":2,\"ev\":\"paused\"}\n",
        )
        .unwrap();
        let other = Day {
            day: D.day - 1,
            ..D
        };
        std::fs::write(dir.join(other.file_name()), "{\"t\":3,\"ev\"").unwrap();
        // Not a day file: never read.
        std::fs::write(dir.join("notes.txt"), "junk\n").unwrap();
        let got = skipped_lines(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            got,
            Skipped {
                newer: 1,
                unreadable: 1
            }
        );
    }

    #[test]
    fn a_line_cut_inside_a_character_loses_only_that_line() {
        let dir = std::env::temp_dir().join(format!("fb-timeline-utf8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut bytes = b"{\"t\":1,\"ev\":\"busy\",\"key\":\"a\"}\n".to_vec();
        let cut = "{\"t\":2,\"ev\":\"idle\",\"key\":\"a\",\"name\":\"\u{1F600}";
        bytes.extend_from_slice(&cut.as_bytes()[..cut.len() - 2]);
        std::fs::write(dir.join(D.file_name()), bytes).unwrap();
        let e = read_day(&dir, D);
        assert_eq!(e.len(), 1, "{e:?}");
        assert_eq!(e[0].ev, Kind::Busy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_written_once_the_folder_is_gone() {
        let dir = std::env::temp_dir().join(format!("fb-timeline-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let now = now();
        let mut tl = Timeline::start(dir.clone(), now);
        tl.observe(&[session(1, "a", "busy")], now);
        assert_eq!(clear(&dir), 1);
        assert!(!dir.exists());
        // Quitting after an uninstall (or a hand delete) writes nothing.
        tl.stop(now + 1);
        assert!(!dir.exists());
        // Clear timeline in the menu makes it again for what comes next.
        tl.cleared();
        tl.observe(&[session(1, "a", "busy")], now + 2);
        assert_eq!(days_stored(&dir), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_torn_last_line_isnt_glued_to_the_next() {
        let dir = std::env::temp_dir().join(format!("fb-timeline-torn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good = "{\"t\":1,\"ev\":\"busy\",\"key\":\"a\"}\n";
        std::fs::write(
            dir.join(D.file_name()),
            format!("{good}{{\"t\":2,\"ev\":\"id"),
        )
        .unwrap();
        assert!(append(&dir, D, &ev(3, Kind::Idle, "a")));
        let text = std::fs::read_to_string(dir.join(D.file_name())).unwrap();
        assert!(text.ends_with("\n"), "{text:?}");
        assert_eq!(
            read_day(&dir, D).iter().map(|e| e.t).collect::<Vec<_>>(),
            [1, 3]
        );
        // A tidy file gets no blank line.
        assert!(append(&dir, D, &ev(4, Kind::Busy, "a")));
        let text = std::fs::read_to_string(dir.join(D.file_name())).unwrap();
        assert!(!text.contains("\n\n"), "{text:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("fb-timeline-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        // A linked folder: refused, and nothing written through it.
        let linked = root.join("timeline");
        symlink(&elsewhere, &linked).unwrap();
        assert!(ensure_dir(&linked).is_err());
        assert!(!append(&linked, D, &ev(1, Kind::Busy, "a")));
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
        // A linked day file in a real folder: refused too.
        let real = root.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let target = elsewhere.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        symlink(&target, real.join(D.file_name())).unwrap();
        assert!(!append(&real, D, &ev(1, Kind::Busy, "a")));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn open_sessions_count_to_now_only_while_the_app_runs() {
        assert_eq!(today_until(true, 500), Some(500));
        assert_eq!(today_until(false, 500), None);
        // The lock file: none, free, then held by "the app".
        let dir = std::env::temp_dir().join(format!("fb-timeline-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lock = dir.join("running.lock");
        assert!(!app_running(Some(&lock)));
        assert!(!app_running(None));
        let held = std::fs::File::create(&lock).unwrap();
        assert!(!app_running(Some(&lock)));
        held.try_lock().unwrap();
        assert!(app_running(Some(&lock)));
        held.unlock().unwrap();
        assert!(!app_running(Some(&lock)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lines_round_trip() {
        let e = ev(7, Kind::Busy, "a");
        let line = serde_json::to_string(&e).unwrap();
        assert_eq!(line, r#"{"t":7,"ev":"busy","key":"a","name":"task a"}"#);
        assert_eq!(parse(&line), vec![e]);
    }

    #[test]
    fn day_file_names() {
        assert_eq!(day_of_file("2026-12-30.jsonl"), Some(D));
        assert_eq!(D.file_name(), "2026-12-30.jsonl");
        for bad in [
            "2026-12-30.json",
            "2026-1-30.jsonl",
            "2026-13-01.jsonl",
            "x026-12-30.jsonl",
            "notes.txt",
            "2026-12-30.jsonl.bak",
            "+026-12-30.jsonl",
            "2026-12-+3.jsonl",
        ] {
            assert_eq!(day_of_file(bad), None, "{bad}");
        }
    }

    #[test]
    fn retention_keeps_fourteen_days() {
        let names: Vec<String> = [
            "2026-12-30.jsonl", // today
            "2026-12-17.jsonl", // 13 days ago: kept
            "2026-12-16.jsonl", // 14 days ago: deleted
            "2025-12-30.jsonl", // a year ago: deleted
            "2027-01-05.jsonl", // the future: kept
            "readme.txt",       // not ours: never picked
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            expired(&names, D),
            vec!["2026-12-16.jsonl".to_string(), "2025-12-30.jsonl".into()]
        );
        // Across a year and a leap day.
        let mar1 = Day {
            year: 2028,
            month: 3,
            day: 1,
        };
        let names = vec!["2028-02-16.jsonl".to_string(), "2028-02-17.jsonl".into()];
        assert_eq!(expired(&names, mar1), vec!["2028-02-16.jsonl".to_string()]);
    }

    #[test]
    fn day_numbers() {
        let n = |y, m, d| {
            Day {
                year: y,
                month: m,
                day: d,
            }
            .number()
        };
        assert_eq!(n(1970, 1, 1), 0);
        assert_eq!(n(2000, 3, 1), 11_017);
        assert_eq!(n(2027, 1, 1) - n(2026, 12, 31), 1);
    }

    #[test]
    fn local_days_follow_the_time_zone() {
        use jiff::tz::{Offset, TimeZone};
        // 2026-12-30 13:30 UTC.
        let t = 1_798_637_400;
        let utc = local_in(t, &TimeZone::UTC);
        assert_eq!(utc, (D, 13, 30));
        // Canberra in summer (UTC+11): already the next day.
        let syd = local_in(t, &TimeZone::fixed(Offset::constant(11)));
        assert_eq!(syd.0.to_string(), "2026-12-31");
        assert_eq!((syd.1, syd.2), (0, 30));
        // Los Angeles (UTC-8): still the same day, in the morning.
        let la = local_in(t, &TimeZone::fixed(Offset::constant(-8)));
        assert_eq!(la, (D, 5, 30));
    }

    #[test]
    fn folders_per_system() {
        let s = |v: &str| Some(OsString::from(v));
        // The macOS and Linux rules use Unix-style paths ("/home/sam"),
        // which aren't full paths on Windows, so they're checked on Unix
        // systems only. The Windows rule is checked everywhere.
        #[cfg(unix)]
        assert_eq!(
            dir_for("macos", s("/Users/sam"), None, None).unwrap(),
            Path::new("/Users/sam/Library/Application Support/Flockbar/timeline")
        );
        assert_eq!(
            dir_for(
                "windows",
                s("C:/Users/sam"),
                s(r"C:\Users\sam\AppData\Local"),
                None
            )
            .unwrap(),
            Path::new(r"C:\Users\sam\AppData\Local")
                .join("Flockbar")
                .join("timeline")
        );
        #[cfg(unix)]
        {
            assert_eq!(
                dir_for("linux", s("/home/sam"), None, None).unwrap(),
                Path::new("/home/sam/.local/share/flockbar/timeline")
            );
            assert_eq!(
                dir_for("linux", s("/home/sam"), None, s("/data")).unwrap(),
                Path::new("/data/flockbar/timeline")
            );
            // A relative XDG_DATA_HOME is ignored, as the spec says.
            assert_eq!(
                dir_for("freebsd", s("/home/sam"), None, s("rel")).unwrap(),
                Path::new("/home/sam/.local/share/flockbar/timeline")
            );
        }
        assert_eq!(dir_for("macos", s(""), None, None), None);
        assert_eq!(dir_for("windows", s("/home/sam"), None, None), None);
    }

    #[test]
    fn recorder_emits_only_changes() {
        let mut r = Recorder::new();
        let kinds = |v: Vec<Event>| v.into_iter().map(|e| e.ev).collect::<Vec<_>>();
        let e = r.observe(&[session(1, "a", "busy")], 100, D);
        assert_eq!(kinds(e), [Kind::AppStart, Kind::Started, Kind::Busy]);
        assert!(r.observe(&[session(1, "a", "busy")], 103, D).is_empty());
        // Unreadable status: nothing.
        assert!(r.observe(&[session(1, "a", "?")], 106, D).is_empty());
        let e = r.observe(&[session(1, "a", "idle")], 109, D);
        assert_eq!(e.len(), 1);
        assert_eq!(
            (e[0].ev, e[0].name.as_str(), e[0].project.as_str()),
            (Kind::Idle, "Add login page", "my-app")
        );
        // A tool that doesn't report status: started only.
        let e = r.observe(&[session(1, "a", "idle"), session(2, "", "?")], 112, D);
        assert_eq!(kinds(e.clone()), [Kind::Started]);
        assert_eq!(e[0].key, "pid:2");
        // Both go away.
        let e = r.observe(&[], 115, D);
        assert_eq!(kinds(e), [Kind::Ended, Kind::Ended]);
    }

    #[test]
    fn recorder_skips_helpers() {
        let mut r = Recorder::new();
        let parent = session(12, "p", "busy");
        let mut helper = session(34, "h", "busy");
        helper.parent_pid = Some(12);
        let e = r.observe(&[parent, helper], 100, D);
        assert!(e.iter().all(|e| e.key != "h"), "{e:?}");
    }

    #[test]
    fn a_new_day_closes_yesterday_and_starts_today() {
        let mut r = Recorder::new();
        r.observe(&[session(1, "a", "busy")], 100, D);
        let next = Day { day: 31, ..D };
        let e = r.observe(&[session(1, "a", "busy")], 103, next);
        let got: Vec<(i64, Kind)> = e.iter().map(|e| (e.t, e.ev)).collect();
        assert_eq!(
            got,
            [(100, Kind::Ended), (103, Kind::Started), (103, Kind::Busy)]
        );
        // Stopping ends everything; starting again says so.
        let e = r.stop(200);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].ev, Kind::Ended);
        let e = r.observe(&[session(1, "a", "busy")], 300, next);
        assert_eq!(e[0].ev, Kind::AppStart);
    }

    #[test]
    fn a_new_day_leaves_old_files_to_the_daily_tidy() {
        let dir = std::env::temp_dir().join(format!("fb-timeline-newday-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let now = now();
        let mut tl = Timeline::start(dir.clone(), now);
        tl.observe(&[session(1, "a", "busy")], now);
        let old = Day {
            year: 2001,
            month: 1,
            day: 1,
        };
        std::fs::write(dir.join(old.file_name()), "").unwrap();
        // Two days on (whatever the time zone), the day rolls over and the
        // summary starts again, but the old file is still there: only the
        // app's once-a-day tidy (`prune`) deletes it.
        let later = now + 2 * 86_400;
        tl.observe(&[session(1, "a", "busy")], later);
        assert!(dir.join(old.file_name()).is_file());
        prune(&dir, local_day(later));
        assert!(!dir.join(old.file_name()).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_are_written_read_capped_and_cleared() {
        let root = std::env::temp_dir().join(format!("fb-timeline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("timeline");
        std::fs::create_dir_all(&root).unwrap();
        let now = now();
        let mut tl = Timeline::start(dir.clone(), now);
        tl.observe(&[session(1, "a", "busy")], now);
        tl.observe(&[session(1, "a", "idle")], now + 5);
        let today = local_day(now);
        let stored = read_day(&dir, today);
        assert!(stored.len() >= 3, "{stored:?}");
        assert_eq!(tl.summary(now + 5)[0].busy_secs, 5);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(&dir.join(today.file_name())), 0o600);
        }
        // A restart picks up what's already there.
        let tl2 = Timeline::start(dir.clone(), now + 6);
        assert_eq!(tl2.summary(now + 6)[0].busy_secs, 5);

        // The cap: fill a day's file nearly to the limit, then add more.
        let full = Day {
            year: 2001,
            ..today
        };
        let big = "x".repeat((DAY_CAP - MAX_LINE) as usize - 10);
        std::fs::write(dir.join(full.file_name()), &big).unwrap();
        let e = ev(1, Kind::Busy, "a");
        assert!(append(&dir, full, &e)); // crosses the line: written, plus the note
        assert!(!append(&dir, full, &e)); // full: nothing more
        let text = std::fs::read_to_string(dir.join(full.file_name())).unwrap();
        assert!(text.len() as u64 <= DAY_CAP);
        assert_eq!(text.matches("\"full\"").count(), 1);

        // Starting (or a new day) leaves old files to `prune`, which the
        // app runs once a day.
        assert_eq!(days_stored(&dir), 2);
        let _ = Timeline::start(dir.clone(), now);
        assert_eq!(days_stored(&dir), 2);
        prune(&dir, local_day(now));
        assert_eq!(days_stored(&dir), 1);

        // Clearing deletes only our files, and keeps a folder with others.
        std::fs::write(dir.join("keep.txt"), "mine").unwrap();
        assert_eq!(clear(&dir), 1);
        assert!(dir.join("keep.txt").is_file());
        std::fs::remove_file(dir.join("keep.txt")).unwrap();
        tl.cleared();
        assert!(tl.summary(now).is_empty());
        assert_eq!(clear(&dir), 0);
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Property tests: proptest makes up random event histories and random
/// file text, and checks the rules that must hold for any of them.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    fn event() -> impl Strategy<Value = Event> {
        let kind = prop_oneof![
            Just(Kind::AppStart),
            Just(Kind::Started),
            Just(Kind::Busy),
            Just(Kind::Idle),
            Just(Kind::Waiting),
            Just(Kind::Ended),
            Just(Kind::Full),
        ];
        (
            0i64..10_000,
            kind,
            prop_oneof![Just("a"), Just("b"), Just("c")],
        )
            .prop_map(|(t, ev, key)| Event {
                key: if matches!(ev, Kind::AppStart | Kind::Full) {
                    String::new()
                } else {
                    key.into()
                },
                ..Event::bare(t, ev)
            })
    }

    proptest! {
        /// Whatever the order and times (even a clock that jumps back and
        /// forth), it never panics, first seen is never after last seen,
        /// and each step between events adds at most the whole span.
        #[test]
        fn totals_fit_in_the_day(events in prop::collection::vec(event(), 0..60), extra in 0i64..1000) {
            let lo = events.iter().map(|e| e.t).min().unwrap_or(0);
            let hi = events.iter().map(|e| e.t).max().unwrap_or(0) + extra;
            for s in summarise(&events, Some(hi)) {
                prop_assert!(s.first_seen <= s.last_seen);
                prop_assert!(s.busy_secs + s.waiting_secs <= u64::try_from(hi - lo).unwrap() * (events.len() as u64 + 1));
                prop_assert!(s.turns as usize <= events.len());
            }
        }

        /// With time only going forward, busy plus waiting never exceeds
        /// the time between the session's first event and the end.
        #[test]
        fn forward_time_is_never_double_counted(mut events in prop::collection::vec(event(), 0..60)) {
            events.sort_by_key(|e| e.t);
            let end = events.last().map(|e| e.t).unwrap_or(0) + 10;
            for s in summarise(&events, Some(end)) {
                prop_assert!(s.busy_secs + s.waiting_secs <= u64::try_from(end - s.first_seen).unwrap());
            }
        }

        /// Any text at all: parsing never panics, and what's written reads
        /// back the same.
        #[test]
        fn parse_never_panics(text in ".{0,400}") {
            let _ = parse(&text);
        }

        #[test]
        fn written_lines_read_back(events in prop::collection::vec(event(), 0..20), junk in "[^\n]{0,40}") {
            let mut text = String::new();
            for e in &events {
                text.push_str(&serde_json::to_string(e).unwrap());
                text.push('\n');
                // A junk line between real ones is skipped (unless it
                // happens to be a valid event itself, which is fine).
                if serde_json::from_str::<Event>(&junk).is_err() {
                    text.push_str(&junk);
                    text.push('\n');
                }
            }
            prop_assert_eq!(parse(&text), events);
        }

        /// Any file name: only exact day names are ours.
        #[test]
        fn only_exact_day_names_count(name in ".{0,24}") {
            if let Some(d) = day_of_file(&name) {
                prop_assert_eq!(d.file_name(), name);
            }
        }
    }
}
