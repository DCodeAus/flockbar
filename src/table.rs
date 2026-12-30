//! Drawing the table that people see in the terminal.
//!
//! The steps, in order:
//!   1. Decide which columns to show. AGENT only appears when more than one
//!      kind of tool is running (with only Claude Code it would just repeat
//!      "Claude Code" on every line).
//!   2. Turn each session into one row of text cells.
//!   3. Fit the rows to the window: if they're too wide, drop the least
//!      useful columns first (VERSION, then TTY), then shorten NAME and
//!      FOLDER with "…". Lines never wrap.
//!   4. Add colour (bold header, yellow busy, green idle, dim footer) when
//!      printing to a terminal. Colours are the terminal's own numbered
//!      colours, so they follow whatever theme the person uses.
//!   5. Add a footer with totals, and a line about the whole machine (CPU,
//!      memory, battery, heat) when it's been measured.
//!
//! `render_by_project` (for `flockbar --by-project`) does the same, but
//! puts the rows under a heading per project (see project.rs). The columns
//! are measured across all sessions, so they line up from one project to
//! the next.

use crate::text::safe_text;
use crate::usage::{self, Machine};
use crate::Session;
use std::collections::BTreeMap;

/// The columns, in display order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Col {
    Pid,
    Agent,
    App,
    Tty,
    Status,
    Cpu,
    Mem,
    Uptime,
    Version,
    Folder,
    Name,
}

impl Col {
    /// The column title shown in the first row.
    fn header(self) -> &'static str {
        match self {
            Col::Pid => "PID",
            Col::Agent => "AGENT",
            Col::App => "APP",
            Col::Tty => "TTY",
            Col::Status => "STATUS",
            Col::Cpu => "CPU",
            Col::Mem => "MEM",
            Col::Uptime => "UPTIME",
            Col::Version => "VERSION",
            Col::Folder => "FOLDER",
            Col::Name => "NAME",
        }
    }

    /// The text this column shows for one session.
    /// Text from the session (names, folders, app...) comes from files and
    /// programs we don't control, so it's cleaned of control characters
    /// here, before any colour is added (see text.rs).
    fn cell(self, s: &Session) -> String {
        match self {
            Col::Pid => s.pid.to_string(),
            Col::Agent => safe(&s.agent_name),
            Col::App => safe(&s.app),
            Col::Tty => s.tty.as_deref().map_or_else(|| "-".into(), safe),
            Col::Status => safe(&s.status),
            Col::Cpu => format!("{:.0}%", s.usage.cpu_percent),
            Col::Mem => usage::human_bytes(s.usage.memory_bytes),
            Col::Uptime => human_age(s.uptime_secs),
            Col::Version => safe(&s.version),
            Col::Folder => safe(&tilde(&s.cwd)),
            Col::Name => safe(&s.name),
        }
    }
}

/// A cell's text for a session `depth` levels below the top (0 for an
/// ordinary session): only NAME changes for helpers.
fn cell_at(c: Col, s: &Session, depth: usize) -> String {
    match c {
        Col::Name if depth > 0 => helper_name(s, depth),
        _ => c.cell(s),
    }
}

/// A helper agent's NAME cell: "└ Run the tests", indented two spaces for
/// each level below the first.
fn helper_name(s: &Session, depth: usize) -> String {
    let name = if s.name.is_empty() {
        &s.agent_name
    } else {
        &s.name
    };
    format!("{}└ {}", "  ".repeat(depth - 1), safe(name))
}

/// Outside text, cleaned of control characters, as an owned String.
fn safe(s: &str) -> String {
    safe_text(s).into_owned()
}

/// Two spaces between columns.
const GAP: usize = 2;
/// NAME and FOLDER are never squeezed below this many characters.
const MIN_TEXT: usize = 12;

/// Turn the sessions into lines of text, fitted to `width` characters.
/// `machine`, if given, adds a last line about the whole computer.
pub fn render(
    sessions: &[Session],
    width: usize,
    colour: bool,
    machine: Option<&Machine>,
) -> Vec<String> {
    render_with(sessions, width, colour, machine, false)
}

/// Like `render`, but with the sessions grouped under a heading for each
/// project, e.g. "flockbar · ~/code/flockbar · 2 sessions · 1 busy".
pub fn render_by_project(
    sessions: &[Session],
    width: usize,
    colour: bool,
    machine: Option<&Machine>,
) -> Vec<String> {
    render_with(sessions, width, colour, machine, true)
}

/// The work behind `render` and `render_by_project`.
fn render_with(
    sessions: &[Session],
    width: usize,
    colour: bool,
    machine: Option<&Machine>,
    by_project: bool,
) -> Vec<String> {
    let paint = |code: &str, text: String| {
        if colour {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text
        }
    };
    let machine_line = machine.map(|m| paint("2", safe(&usage::summary(m))));

    if sessions.is_empty() {
        let mut out = vec!["No AI coding sessions running.".to_string()];
        out.extend(machine_line);
        return out;
    }

    // 1. Which columns. Only show AGENT when there's a mix of tools.
    let kinds: std::collections::BTreeSet<&str> =
        sessions.iter().map(|s| s.agent.as_str()).collect();
    let mut cols = vec![
        Col::Pid,
        Col::Agent,
        Col::App,
        Col::Tty,
        Col::Status,
        Col::Cpu,
        Col::Mem,
        Col::Uptime,
        Col::Version,
        Col::Folder,
        Col::Name,
    ];
    if kinds.len() < 2 {
        cols.retain(|c| *c != Col::Agent);
    }

    // 3a. Too wide even with NAME and FOLDER at their minimum? Drop VERSION,
    //     then TTY, until it fits (or nothing optional is left to drop).
    for optional in [Col::Version, Col::Tty] {
        if min_width(&cols, sessions) <= width {
            break;
        }
        cols.retain(|c| *c != optional);
    }

    // 2. One row of cells per session. A helper agent (see helpers.rs)
    //    sits under its parent with "└ " before its name, indented two
    //    more spaces for each level. A helper with no name of its own
    //    (tools other than Claude Code) shows its tool's name instead.
    let depths = crate::helpers::depths(sessions);
    let mut rows: Vec<Vec<String>> = sessions
        .iter()
        .zip(&depths)
        .map(|(s, &depth)| cols.iter().map(|c| cell_at(*c, s, depth)).collect())
        .collect();

    // 3b. Each column is as wide as its widest value...
    let mut w: Vec<usize> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            rows.iter()
                .map(|r| r[i].chars().count())
                .chain([c.header().len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    // ...then squeeze NAME first, then FOLDER, so the row fits the window.
    let folder = cols.iter().position(|c| *c == Col::Folder).unwrap();
    let name = cols.iter().position(|c| *c == Col::Name).unwrap();
    let fixed: usize = w[..folder].iter().sum::<usize>() + GAP * (cols.len() - 1);
    let room = width.saturating_sub(fixed);
    if w[folder] + w[name] > room {
        w[name] = w[name].min(room.saturating_sub(w[folder]).max(MIN_TEXT));
        if w[folder] + w[name] > room {
            w[folder] = w[folder].min(room.saturating_sub(w[name]).max(MIN_TEXT));
        }
    }
    for r in &mut rows {
        r[folder] = cut_left(&r[folder], w[folder]);
        r[name] = cut_right(&r[name], w[name]);
    }

    // 4. Colour, and lay the cells out in lines.
    let status = cols.iter().position(|c| *c == Col::Status);
    let header: Vec<String> = cols.iter().map(|c| c.header().to_string()).collect();

    let lines: Vec<String> = rows
        .iter()
        .map(|r| {
            // Yellow while Claude is working, green when it's waiting for you.
            let code = status.and_then(|i| match (colour, r[i].as_str()) {
                (true, "busy") => Some((i, "33")),
                (true, "idle") => Some((i, "32")),
                _ => None,
            });
            line(r, &w, code)
        })
        .collect();

    let mut out = Vec::with_capacity(rows.len() + 3);
    out.push(paint("1", line(&header, &w, None)));
    if by_project {
        // Each session's row number, found by where it sits in `sessions`
        // (built once, rather than searching the list for every row).
        let row: std::collections::HashMap<*const Session, usize> = sessions
            .iter()
            .enumerate()
            .map(|(i, s)| (s as *const Session, i))
            .collect();
        // A blank line and a heading before each project's rows.
        for g in crate::project::group(sessions) {
            out.push(String::new());
            out.push(paint("1", cut_right(&project_heading(&g), width)));
            for s in &g.sessions {
                if let Some(&i) = row.get(&(*s as *const Session)) {
                    out.push(lines[i].clone());
                }
            }
        }
    } else {
        out.extend(lines);
    }

    // 5. Footer: totals, then how many sessions live in each app (and in
    //    each tool, when more than one kind is running).
    let mut per_app: BTreeMap<&str, usize> = BTreeMap::new();
    let mut per_agent: BTreeMap<&str, usize> = BTreeMap::new();
    for s in sessions {
        let app = s.app.split(" / ").next().unwrap_or(&s.app);
        *per_app.entry(app).or_default() += 1;
        *per_agent.entry(&s.agent_name).or_default() += 1;
    }
    let count = |m: &BTreeMap<&str, usize>| {
        m.iter()
            .map(|(k, n)| format!("{} {n}", safe_text(k)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // "5 sessions (2 helpers) · 1 busy · 2 idle", worded exactly as in
    // the menu: helpers are mentioned only when there are some, and busy
    // and idle count top-level sessions only, so "1 busy" means one
    // session you started is working, however many helpers it has.
    let mut footer = format!(
        "{} · {}",
        crate::menu_layout::session_count(sessions),
        count(&per_app)
    );
    if per_agent.len() > 1 {
        footer.push_str(&format!(" · {}", count(&per_agent)));
    }
    out.push(String::new());
    out.push(paint("2", footer));
    out.extend(machine_line);
    out
}

/// The heading above one project's rows in `render_by_project`:
/// "flockbar · ~/code/flockbar · 2 sessions · 1 busy". The folder is left
/// out when it isn't known. Counted like the footer: helpers are
/// mentioned separately and aren't counted as busy.
fn project_heading(g: &crate::project::Group) -> String {
    // A project's helpers are always grouped with the session that
    // started them (see project::group), so counting just this group's
    // sessions finds the same helpers as counting them all.
    let own: Vec<crate::Session> = g.sessions.iter().map(|s| (*s).clone()).collect();
    let count = format!(
        "{} · {} busy",
        crate::helpers::session_words(&own),
        crate::menu_layout::busy_count(&own)
    );
    let name = safe_text(g.name);
    if g.dir.is_empty() {
        format!("{name} · {count}")
    } else {
        format!("{name} · {} · {count}", safe_text(&tilde(g.dir)))
    }
}

/// The "Local models" section under the table: one line per running
/// LM Studio, Ollama or llama.cpp server. Nothing when none are running.
pub fn model_lines(servers: &[crate::models::ModelServer], colour: bool) -> Vec<String> {
    if servers.is_empty() {
        return Vec::new();
    }
    let title = if colour {
        "\x1b[1mLocal models\x1b[0m".to_string()
    } else {
        "Local models".to_string()
    };
    let mut out = vec![String::new(), title];
    out.extend(
        servers
            .iter()
            .map(|s| format!("  {}", crate::models::describe(s))),
    );
    out
}

/// The narrowest these columns could possibly be: every column at full
/// width except NAME and FOLDER, which can shrink to MIN_TEXT.
fn min_width(cols: &[Col], sessions: &[Session]) -> usize {
    let depths = crate::helpers::depths(sessions);
    let widest = |c: Col| {
        sessions
            .iter()
            .zip(&depths)
            .map(|(s, &d)| cell_at(c, s, d).chars().count())
            .chain([c.header().len()])
            .max()
            .unwrap_or(0)
    };
    cols.iter()
        .map(|c| match c {
            Col::Folder | Col::Name => widest(*c).min(MIN_TEXT),
            _ => widest(*c),
        })
        .sum::<usize>()
        + GAP * (cols.len() - 1)
}

/// Lay out one row: each cell padded to its column's width, two spaces
/// apart, with an optional colour on one cell. The last column isn't padded,
/// so there are no trailing spaces.
fn line(cells: &[String], w: &[usize], coloured: Option<(usize, &str)>) -> String {
    let last = cells.len() - 1;
    let mut s = String::new();
    for (i, c) in cells.iter().enumerate() {
        match coloured {
            Some((ci, code)) if ci == i => s.push_str(&format!("\x1b[{code}m{c}\x1b[0m")),
            _ => s.push_str(c),
        }
        if i != last {
            let pad = w[i].saturating_sub(c.chars().count());
            s.push_str(&" ".repeat(pad + GAP));
        }
    }
    s
}

/// Shorten from the end: "A very long session name" -> "A very long…".
fn cut_right(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let keep: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{keep}…")
}

/// Shorten from the start, so the end of a path stays visible:
/// "~/code/clients/acme/website" -> "…/acme/website".
fn cut_left(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let keep: String = s.chars().skip(n - max.saturating_sub(1)).collect();
    format!("…{keep}")
}

/// Show the home folder as "~", like the shell does.
pub fn tilde(path: &str) -> String {
    match crate::sessions::home_dir() {
        Some(h) => tilde_with(path, &h),
        None => path.to_string(),
    }
}

/// The work behind `tilde`, with the home folder passed in so tests can use
/// any home folder. Handles "/" (macOS/Linux) and "\" (Windows), and only
/// matches whole folder names ("/Users/sam" is not the home of
/// "/Users/samuel").
pub fn tilde_with(path: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(['/', '\\'])) => {
            format!("~{rest}")
        }
        _ => path.to_string(),
    }
}

/// 75 -> "1m", 7_500 -> "2h 5m", 300_000 -> "3d 11h".
pub fn human_age(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, (secs % 86400) / 3600, (secs % 3600) / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str, status: &str, cwd: &str) -> Session {
        Session {
            pid: 4242,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: "Ghostty".into(),
            tty: Some("ttys001".into()),
            status: status.into(),
            name: name.into(),
            cwd: cwd.into(),
            project: crate::project::name(cwd),
            project_dir: cwd.into(),
            uptime_secs: 7500,
            version: "2.1.0".into(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: Default::default(),
        }
    }

    #[test]
    fn control_characters_in_session_text_are_cleaned_but_colour_kept() {
        let mut s = session("\u{1b}]0;pwned\u{7}name", "busy", "/tmp/\u{1b}[2Jdir");
        s.app = "Ghost\u{9b}ty".into();
        s.project = "proj\u{202e}".into();
        let hostile = |out: &[String]| {
            let text = out.join("\n");
            assert!(
                !text.contains("\x1b]") && !text.contains("\x1b[2J"),
                "{text:?}"
            );
            assert!(!text.contains(['\u{7}', '\u{9b}', '\u{202e}']), "{text:?}");
            text
        };
        let plain = hostile(&render(std::slice::from_ref(&s), 200, false, None));
        assert!(!plain.contains('\x1b'), "{plain:?}");
        assert!(plain.contains("?]0;pwned?name"), "{plain}");
        assert!(plain.contains("Ghost?ty"), "{plain}");
        hostile(&render_by_project(
            std::slice::from_ref(&s),
            200,
            false,
            None,
        ));
        // With colour on, the bold header and yellow "busy" still work.
        let coloured = hostile(&render(std::slice::from_ref(&s), 200, true, None));
        assert!(coloured.contains("\x1b[1m") && coloured.contains("\x1b[33mbusy"));
    }

    #[test]
    fn ages() {
        assert_eq!(human_age(5), "5s");
        assert_eq!(human_age(75), "1m");
        assert_eq!(human_age(7500), "2h 5m");
        assert_eq!(human_age(300_000), "3d 11h");
    }

    #[test]
    fn home_shortening() {
        assert_eq!(
            tilde_with("/Users/sam/code/app", "/Users/sam"),
            "~/code/app"
        );
        assert_eq!(tilde_with("/Users/sam", "/Users/sam"), "~");
        assert_eq!(
            tilde_with("/Users/samuel/x", "/Users/sam"),
            "/Users/samuel/x"
        );
        assert_eq!(tilde_with(r"C:\Users\sam\code", r"C:\Users\sam"), r"~\code");
        assert_eq!(tilde_with("/tmp", "/Users/sam"), "/tmp");
    }

    #[test]
    fn cutting() {
        assert_eq!(cut_right("abcdef", 4), "abc…");
        assert_eq!(cut_left("abcdef", 4), "…def");
        assert_eq!(cut_right("abc", 4), "abc");
    }

    #[test]
    fn fits_narrow_window_and_counts() {
        let s = vec![
            session(
                "A really quite long session name that goes on",
                "busy",
                "/srv/projects/clients/acme/website",
            ),
            session("short", "idle", "/tmp"),
        ];
        let lines = render(&s, 80, false, None);
        for l in &lines {
            assert!(l.chars().count() <= 80, "too wide: {l}");
        }
        assert!(lines
            .last()
            .unwrap()
            .starts_with("2 sessions · 1 busy · 1 idle · Ghostty 2"));
        assert!(render(&[], 80, false, None)[0].starts_with("No AI coding"));
    }

    #[test]
    fn agent_column_only_with_a_mix_of_tools() {
        let one = vec![session("a", "idle", "/tmp")];
        assert!(!render(&one, 200, false, None)[0].contains("AGENT"));

        let mut codex = session("", "?", "/tmp");
        codex.agent = "codex".into();
        codex.agent_name = "Codex CLI".into();
        let two = vec![session("a", "idle", "/tmp"), codex];
        let lines = render(&two, 200, false, None);
        assert!(lines[0].contains("AGENT"));
        assert!(lines
            .last()
            .unwrap()
            .ends_with("· Claude Code 1, Codex CLI 1"));
    }

    #[test]
    fn narrow_window_drops_version_then_tty() {
        let s = vec![session("A name", "idle", "/tmp")];
        let wide = &render(&s, 200, false, None)[0];
        assert!(wide.contains("VERSION") && wide.contains("TTY"));
        let narrow = &render(&s, 60, false, None)[0];
        assert!(!narrow.contains("VERSION"), "got: {narrow}");
    }

    #[test]
    fn short_folder_never_padded_wider() {
        // A very narrow window squeezes NAME, but a short FOLDER must not
        // be stretched to the minimum width.
        let s = vec![session("Some long session name here", "idle", "/tmp")];
        let header = &render(&s, 60, false, None)[0];
        assert!(header.contains("FOLDER  NAME"), "got: {header}");
    }

    #[test]
    fn by_project_groups_under_headings() {
        let mut a1 = session("first", "busy", "/srv/app/src");
        a1.pid = 1;
        let mut b = session("other", "idle", "/srv/notes");
        b.pid = 2;
        let mut a2 = session("second", "idle", "/srv/app");
        a2.pid = 3;
        for s in [&mut a1, &mut a2] {
            s.project = "app".into();
            s.project_dir = "/srv/app".into();
        }
        let lines = render_by_project(&[a1, b, a2], 200, false, None);
        let text = lines.join("\n");

        // One heading per project, in order of their first session, each
        // followed by its own sessions.
        let app = lines
            .iter()
            .position(|l| l == "app · /srv/app · 2 sessions · 1 busy")
            .unwrap_or_else(|| panic!("no app heading in:\n{text}"));
        let notes = lines
            .iter()
            .position(|l| l == "notes · /srv/notes · 1 session · 0 busy")
            .unwrap_or_else(|| panic!("no notes heading in:\n{text}"));
        assert!(app < notes);
        assert!(lines[app + 1].starts_with("1 ") && lines[app + 1].contains("first"));
        assert!(lines[app + 2].starts_with("3 ") && lines[app + 2].contains("second"));
        assert!(lines[notes + 1].starts_with("2 ") && lines[notes + 1].contains("other"));

        // Same column header and footer as the plain table.
        assert!(lines[0].starts_with("PID"));
        assert!(lines
            .last()
            .unwrap()
            .starts_with("3 sessions · 1 busy · 2 idle"));
    }

    #[test]
    fn helpers_sit_under_their_parent() {
        let mut parent = session("Add login page", "busy", "/Users/sam/code/app");
        parent.pid = 12;
        let mut helper = session("Run the tests", "busy", "/Users/sam/code/app");
        helper.pid = 34;
        helper.parent_pid = Some(12);
        let mut codex = session("", "?", "/Users/sam/code/other");
        codex.pid = 35;
        codex.parent_pid = Some(34);
        codex.agent = "codex".into();
        codex.agent_name = "Codex CLI".into();
        let mut other = session("Write docs", "idle", "/Users/sam/code/site");
        other.pid = 50;
        let s = crate::helpers::order(vec![other, helper, codex, parent]);

        let lines = render(&s, 200, false, None);
        assert!(lines[1].starts_with("50 ") && lines[1].ends_with("Write docs"));
        assert!(lines[2].starts_with("12 ") && lines[2].ends_with("Add login page"));
        assert!(lines[3].starts_with("34 ") && lines[3].ends_with("└ Run the tests"));
        assert!(lines[4].starts_with("35 ") && lines[4].ends_with("  └ Codex CLI"));
        assert!(
            lines
                .last()
                .unwrap()
                .starts_with("4 sessions (2 helpers) · 1 busy · 1 idle"),
            "got: {lines:?}"
        );

        // By project, the helpers stay under their parent even though the
        // Codex helper works in another folder.
        let lines = render_by_project(&s, 200, false, None);
        let app = lines
            .iter()
            .position(|l| l.starts_with("app · "))
            .unwrap_or_else(|| panic!("no app heading in {lines:?}"));
        // Counted like the footer: the busy helper isn't counted as busy.
        assert!(
            lines[app].ends_with("3 sessions (2 helpers) · 1 busy"),
            "got: {}",
            lines[app]
        );
        assert!(lines[app + 1].starts_with("12 "));
        assert!(lines[app + 2].ends_with("└ Run the tests"));
        assert!(lines[app + 3].ends_with("└ Codex CLI"));
        assert!(!lines.iter().any(|l| l.starts_with("other · ")));
    }

    #[test]
    fn by_project_fits_narrow_window() {
        let mut s = session("x", "idle", "/srv/a-very-long-project-folder-name-indeed");
        s.project = "a-very-long-project-folder-name-indeed".into();
        // The heading is shortened with "…" rather than wrapping.
        let lines = render_by_project(&[s], 40, false, None);
        assert_eq!(lines[2].chars().count(), 40, "got: {}", lines[2]);
        assert!(lines[2].ends_with('…'));
    }

    #[test]
    fn plain_render_has_no_project_headings() {
        let s = vec![
            session("a", "idle", "/srv/one"),
            session("b", "idle", "/srv/two"),
        ];
        assert!(!render(&s, 200, false, None)
            .iter()
            .any(|l| l.contains("1 session · ")));
    }
}

/// Property tests: proptest makes up hundreds of session lists (odd names,
/// long folders, any window width) and checks rules that must hold for
/// all of them: drawing never panics, the shape is always header / rows /
/// footer, and when the window is wide enough for the narrowest layout,
/// no line is wider than the window.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    /// Printable text with no control characters or bidi overrides. (Real
    /// names and folders *can* hold them: a status file's JSON may contain
    /// "\n" or an escape code, and so may a folder name. The table shows
    /// them as "?" (see text.rs), so a name wouldn't appear as it is; these
    /// tests are about layout, so they leave them out. The test after them
    /// covers any text at all.)
    const TEXT: &str = "[^\\p{Cc}\u{202a}-\u{202e}\u{2066}-\u{2069}]{0,40}";

    fn any_session() -> impl Strategy<Value = Session> {
        (
            any::<u32>(),
            prop_oneof![Just("claude"), Just("codex"), Just("gemini")],
            TEXT,
            proptest::option::of("[a-z0-9/]{1,8}"),
            prop_oneof![Just("busy"), Just("idle"), Just("?")],
            TEXT,
            TEXT,
            any::<u64>(),
            (any::<f32>(), any::<u64>()),
        )
            .prop_map(
                |(pid, agent, app, tty, status, name, cwd, uptime, (cpu, mem))| Session {
                    pid,
                    parent_pid: None,
                    agent: agent.into(),
                    agent_name: format!("{agent} tool"),
                    app,
                    tty,
                    status: status.into(),
                    name,
                    project: crate::project::name(&cwd),
                    project_dir: cwd.clone(),
                    cwd,
                    uptime_secs: uptime,
                    version: "1.0".into(),
                    kind: String::new(),
                    entrypoint: String::new(),
                    session_id: String::new(),
                    usage: crate::usage::Usage {
                        cpu_percent: cpu,
                        memory_bytes: mem,
                    },
                    host: Default::default(),
                },
            )
    }

    /// One ordinary session, for tests that change a field or two.
    fn sessions_one() -> Session {
        Session {
            pid: 1,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: String::new(),
            tty: None,
            status: "idle".into(),
            name: String::new(),
            cwd: String::new(),
            project: String::new(),
            project_dir: String::new(),
            uptime_secs: 0,
            version: "1.0".into(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: Default::default(),
        }
    }

    proptest! {
        #[test]
        fn drawing_never_panics_and_keeps_its_shape(
            sessions in prop::collection::vec(any_session(), 0..6),
            width in 0usize..300,
            colour: bool,
            by_project: bool,
        ) {
            let draw = if by_project { render_by_project } else { render };
            let lines = draw(&sessions, width, colour, None);
            if sessions.is_empty() {
                prop_assert_eq!(lines, vec!["No AI coding sessions running.".to_string()]);
                return Ok(());
            }
            let footer = lines.last().unwrap();
            let want = format!("{} {}", sessions.len(), if sessions.len() == 1 { "session" } else { "sessions" });
            prop_assert!(footer.contains(&want), "footer: {}", footer);
            if !colour {
                prop_assert!(lines[0].starts_with("PID"));
                prop_assert!(lines.iter().all(|l| !l.contains('\x1b')));
                if !by_project {
                    // Header, one row per session, blank line, footer.
                    prop_assert_eq!(lines.len(), sessions.len() + 3);
                }
            }
        }

        /// If the window can fit the narrowest layout (NAME and FOLDER
        /// shortened, optional columns dropped), the header and every row
        /// fit inside it: lines never wrap.
        #[test]
        fn rows_fit_any_window_that_can_hold_them(
            sessions in prop::collection::vec(any_session(), 1..6),
            width in 0usize..300,
        ) {
            let mut narrowest = vec![Col::Pid, Col::Agent, Col::App, Col::Status, Col::Cpu, Col::Mem, Col::Uptime, Col::Folder, Col::Name];
            let kinds: std::collections::BTreeSet<&str> = sessions.iter().map(|s| s.agent.as_str()).collect();
            if kinds.len() < 2 {
                narrowest.retain(|c| *c != Col::Agent);
            }
            prop_assume!(min_width(&narrowest, &sessions) <= width);
            let lines = render(&sessions, width, false, None);
            for l in &lines[..=sessions.len()] {
                prop_assert!(l.chars().count() <= width, "{} > {}: {:?}", l.chars().count(), width, l);
            }
        }

        /// With a wide window nothing is shortened: every name appears in
        /// full.
        #[test]
        fn nothing_is_cut_in_a_wide_window(sessions in prop::collection::vec(any_session(), 1..6)) {
            let text = render(&sessions, usize::MAX / 4, false, None).join("\n");
            for s in &sessions {
                prop_assert!(text.contains(&s.name));
            }
        }

        /// Whatever a session's name, app or folder holds, no control
        /// character reaches the screen: without colour there is no ESC at
        /// all.
        #[test]
        fn no_control_characters_get_through(
            name in any::<String>(),
            app in any::<String>(),
            cwd in any::<String>(),
            by_project: bool,
        ) {
            let mut s = sessions_one();
            s.name = name;
            s.app = app;
            s.project = crate::project::name(&cwd);
            s.project_dir = cwd.clone();
            s.cwd = cwd;
            let draw = if by_project { render_by_project } else { render };
            for l in draw(&[s], 80, false, None) {
                prop_assert!(crate::text::safe_text(&l) == l.as_str(), "{:?}", l);
            }
        }

        #[test]
        fn cutting_respects_the_limit(s in any::<String>(), max in 0usize..60) {
            for out in [cut_left(&s, max), cut_right(&s, max)] {
                prop_assert!(out.chars().count() <= max.max(1));
                if s.chars().count() <= max {
                    prop_assert_eq!(&out, &s);
                }
            }
        }

        #[test]
        fn tilde_never_panics(path in any::<String>(), home in any::<String>()) {
            let out = tilde_with(&path, &home);
            prop_assert!(out == path || out.starts_with('~'));
        }

        #[test]
        fn ages_always_have_a_unit(secs: u64) {
            let a = human_age(secs);
            prop_assert!(["s", "m", "h"].iter().any(|u| a.ends_with(u)), "{}", a);
        }
    }
}
