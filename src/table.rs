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
//!   4. Add colour (bold header, yellow busy, green idle, bold magenta
//!      waiting, dim footer) when printing to a terminal. Colours are the terminal's own numbered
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

    // 2. Too wide even with NAME and FOLDER at their minimum? Drop VERSION,
    //     then TTY, until it fits (or nothing optional is left to drop).
    for optional in [Col::Version, Col::Tty] {
        if min_width(&cols, sessions) <= width {
            break;
        }
        cols.retain(|c| *c != optional);
    }

    // 3. One row of cells per session. A helper agent (see helpers.rs)
    //    sits under its parent with "└ " before its name, indented two
    //    more spaces for each level. A helper with no name of its own
    //    (tools other than Claude Code) shows its tool's name instead.
    let depths = crate::helpers::depths(sessions);
    let mut rows: Vec<Vec<String>> = sessions
        .iter()
        .zip(&depths)
        .map(|(s, &depth)| cols.iter().map(|c| cell_at(*c, s, depth)).collect())
        .collect();

    // 4. Each column is as wide as its widest value...
    let mut w: Vec<usize> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            rows.iter()
                .map(|r| width_of(&r[i]))
                .chain([c.header().len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    // ...then squeeze NAME first, then FOLDER, so the row fits the window.
    let folder = cols
        .iter()
        .position(|c| *c == Col::Folder)
        .expect("FOLDER is always one of the columns");
    let name = cols
        .iter()
        .position(|c| *c == Col::Name)
        .expect("NAME is always one of the columns");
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

    // 5. Colour, and lay the cells out in lines.
    let status = cols.iter().position(|c| *c == Col::Status);
    let header: Vec<String> = cols.iter().map(|c| c.header().to_string()).collect();

    let lines: Vec<String> = rows
        .iter()
        .map(|r| {
            // Yellow while Claude is working, green when it's idle (its
            // turn is done), bold magenta when it's blocked waiting for
            // you (a permission prompt, say), so that one stands out.
            let code = status.and_then(|i| match (colour, r[i].as_str()) {
                (true, "busy") => Some((i, "33")),
                (true, "idle") => Some((i, "32")),
                (true, crate::menu_layout::WAITING) => Some((i, "1;35")),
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

    // 6. Footer: totals, then how many sessions live in each app (and in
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
    // "5 sessions (2 helpers) · 1 busy · 2 idle" (with "1 waiting" before
    // busy when a session is waiting for you), worded exactly as in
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
/// "flockbar · ~/code/flockbar · 2 sessions · 1 busy", or "... · 3 sessions
/// · 1 waiting · 1 busy" when any are waiting for you. The folder is left
/// out when it isn't known. Counted like the footer: helpers are
/// mentioned separately and aren't counted as busy or waiting.
fn project_heading(g: &crate::project::Group) -> String {
    // A project's helpers are always grouped with the session that
    // started them (see project::group), so counting just this group's
    // sessions finds the same helpers as counting them all.
    let own: Vec<crate::Session> = g.sessions.iter().map(|s| (*s).clone()).collect();
    let waiting = match crate::menu_layout::waiting_count(&own) {
        0 => String::new(),
        n => format!(" · {n} waiting"),
    };
    let count = format!(
        "{}{waiting} · {} busy",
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

/// The table `flockbar today` prints: a header, then one row per session
/// in the timeline summary. Columns are sized by terminal width (see
/// `width_of`), not by counting characters, so a session or project named
/// in Chinese or with an emoji still lines up. Long names are shortened
/// with "…" (session to 40 columns, project to 24).
pub fn today_lines(shown: &[crate::timeline::Summary]) -> Vec<String> {
    use crate::timeline;
    let head = [
        "SESSION", "PROJECT", "BUSY", "WAITED", "TURNS", "FIRST", "LAST",
    ]
    .map(String::from);
    let rows: Vec<[String; 7]> = shown
        .iter()
        .map(|s| {
            [
                cut_right(&safe_text(&timeline::label(s)), 40),
                cut_right(&safe_text(&s.project), 24),
                timeline::duration(s.busy_secs),
                timeline::duration(s.waiting_secs),
                s.turns.to_string(),
                timeline::clock(s.first_seen),
                timeline::clock(s.last_seen),
            ]
        })
        .collect();
    let widths: Vec<usize> = (0..head.len())
        .map(|i| {
            rows.iter()
                .map(|r| width_of(&r[i]))
                .chain([width_of(&head[i])])
                .max()
                .unwrap_or(0)
        })
        .collect();
    std::iter::once(&head)
        .chain(&rows)
        .map(|r| line(r, &widths, None))
        .collect()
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
            .map(|(s, &d)| width_of(&cell_at(c, s, d)))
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
            let pad = w[i].saturating_sub(width_of(c));
            s.push_str(&" ".repeat(pad + GAP));
        }
    }
    s
}

/// Shorten from the end: "A very long session name" -> "A very long…".
/// `max` is in terminal columns (see `width_of`).
fn cut_right(s: &str, max: usize) -> String {
    if width_of(s) <= max {
        return s.to_string();
    }
    // Room for the "…" (one column) must be left. A character's width
    // depends only on the ones before it, so the part kept is exactly as
    // wide as counted here.
    let mut end = 0;
    let mut used = 0;
    for (i, w) in widths(s) {
        if used + w + 1 > max {
            break;
        }
        used += w;
        end = i + s[i..].chars().next().map_or(0, char::len_utf8);
    }
    format!("{}…", &s[..end])
}

/// Shorten from the start, so the end of a path stays visible:
/// "~/code/clients/acme/website" -> "…/acme/website".
/// `max` is in terminal columns (see `width_of`).
fn cut_left(s: &str, max: usize) -> String {
    if width_of(s) <= max {
        return s.to_string();
    }
    let mut start = s.len();
    let mut used = 0;
    for (i, w) in widths(s).into_iter().rev() {
        if used + w + 1 > max {
            break;
        }
        start = i;
        used += w;
    }
    // Starting part-way through an emoji can make the result wider than
    // counted above (a skin tone on its own takes two columns, and a
    // U+FE0F straight after the "…" widens it), so check, and drop
    // characters from the front until it fits.
    loop {
        let out = format!("…{}", &s[start..]);
        if start >= s.len() || width_of(&out) <= max.max(1) {
            return out;
        }
        start += s[start..].chars().next().map_or(1, char::len_utf8);
    }
}

/// How many columns a terminal gives this text. Most characters take
/// one, but Chinese, Japanese and Korean characters and most emoji take
/// two, and accents written as separate marks take none, so counting
/// characters would push the following columns out of line.
///
/// This covers the common cases without pulling in a library. Where it
/// can't be exact it errs on the wide side, so a row may get a little
/// extra space but never too little: an emoji built from several joined
/// emoji (a family, a flag) counts as each of its parts, and a symbol
/// asked to be drawn as an emoji (with U+FE0F after it, as in ❤️) counts
/// as two columns even in terminals that draw it in one.
fn width_of(s: &str) -> usize {
    widths(s).into_iter().map(|(_, w)| w).sum()
}

/// Each character's place in `s` (in bytes) and its width in columns,
/// taking the character before it into account:
///   * U+FE0F after a one-column symbol asks for it to be drawn as an
///     emoji, two columns, so it adds the missing column;
///   * a skin tone after an emoji is part of that emoji (no extra
///     columns), but on its own it is drawn as a two-column swatch.
fn widths(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(s.len());
    let mut before: Option<char> = None;
    for (i, c) in s.char_indices() {
        let w = match c {
            '\u{FE0F}' => usize::from(before.is_some_and(|b| char_width(b) == 1)),
            '\u{1F3FB}'..='\u{1F3FF}' if before.is_some_and(|b| char_width(b) == 2) => 0,
            _ => char_width(c),
        };
        out.push((i, w));
        before = Some(c);
    }
    out
}

// Marks drawn on the character before (accents, emoji and text style
// selectors) and invisible joiners take no room. (U+FE0F, the emoji
// style selector, can add a column: see `widths`.)
const ZERO_WIDTH: &[(u32, u32)] = &[
    (0x0300, 0x036F),   // combining accents
    (0x0483, 0x0489),   // Cyrillic marks
    (0x0591, 0x05BD),   // Hebrew marks
    (0x0610, 0x061A),   // Arabic marks
    (0x064B, 0x065F),   // Arabic marks
    (0x0E31, 0x0E31),   // Thai
    (0x0E34, 0x0E3A),   // Thai
    (0x0E47, 0x0E4E),   // Thai
    (0x1AB0, 0x1AFF),   // more combining accents
    (0x1DC0, 0x1DFF),   // more combining accents
    (0x200B, 0x200F),   // zero-width space, joiners, direction marks
    (0x20D0, 0x20FF),   // marks for symbols (as in keycap emoji)
    (0xFE00, 0xFE0F),   // variation selectors (emoji or text style)
    (0xFE20, 0xFE2F),   // half marks
    (0xE0100, 0xE01EF), // more variation selectors
];
// East Asian wide and full-width letters, and emoji.
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115F),   // Hangul leading consonants
    (0x231A, 0x231B),   // watch, hourglass
    (0x23E9, 0x23EC),   // media buttons
    (0x23F0, 0x23F0),   // alarm clock
    (0x23F3, 0x23F3),   // hourglass
    (0x25FD, 0x25FE),   // small squares
    (0x2614, 0x2615),   // umbrella, hot drink
    (0x2648, 0x2653),   // star signs
    (0x267F, 0x267F),   // wheelchair
    (0x2693, 0x2693),   // anchor
    (0x26A1, 0x26A1),   // high voltage
    (0x26AA, 0x26AB),   // circles
    (0x26BD, 0x26BE),   // football, baseball
    (0x26C4, 0x26C5),   // snowman, sun behind cloud
    (0x26CE, 0x26CE),   // Ophiuchus
    (0x26D4, 0x26D4),   // no entry
    (0x26EA, 0x26EA),   // church
    (0x26F2, 0x26F3),   // fountain, golf
    (0x26F5, 0x26F5),   // sailboat
    (0x26FA, 0x26FA),   // tent
    (0x26FD, 0x26FD),   // fuel pump
    (0x2705, 0x2705),   // check mark button
    (0x270A, 0x270B),   // raised fist and hand
    (0x2728, 0x2728),   // sparkles
    (0x274C, 0x274C),   // cross mark
    (0x274E, 0x274E),   // cross mark button
    (0x2753, 0x2755),   // question and exclamation marks
    (0x2757, 0x2757),   // exclamation mark
    (0x2795, 0x2797),   // plus, minus, divide
    (0x27B0, 0x27B0),   // curly loop
    (0x27BF, 0x27BF),   // double curly loop
    (0x2B1B, 0x2B1C),   // large squares
    (0x2B50, 0x2B50),   // star
    (0x2B55, 0x2B55),   // circle
    (0x2E80, 0x303E),   // CJK radicals, symbols and punctuation
    (0x3041, 0x33FF),   // Hiragana, Katakana, Bopomofo, CJK letters
    (0x3400, 0x4DBF),   // CJK ideographs (extension A)
    (0x4E00, 0x9FFF),   // CJK ideographs
    (0xA000, 0xA4CF),   // Yi
    (0xA960, 0xA97F),   // Hangul
    (0xAC00, 0xD7A3),   // Hangul syllables
    (0xF900, 0xFAFF),   // CJK compatibility ideographs
    (0xFE10, 0xFE19),   // vertical punctuation
    (0xFE30, 0xFE6F),   // CJK compatibility forms
    (0xFF00, 0xFF60),   // full-width letters and punctuation
    (0xFFE0, 0xFFE6),   // full-width signs
    (0x16FE0, 0x18CFF), // Tangut, Khitan
    (0x1B000, 0x1B2FF), // Kana supplements
    (0x1F004, 0x1F004), // mahjong tile
    (0x1F0CF, 0x1F0CF), // joker
    (0x1F18E, 0x1F18E), // AB button
    (0x1F191, 0x1F19A), // squared words
    (0x1F200, 0x1F2FF), // enclosed ideographs
    (0x1F300, 0x1F320), // weather, landscapes
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F3FA),
    (0x1F3FB, 0x1F3FF), // skin tones on their own (see `widths`)
    (0x1F400, 0x1F43E), // animals
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC), // people, objects
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567), // clocks
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F), // faces
    (0x1F680, 0x1F6C5), // transport
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D7),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB), // coloured circles and squares
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A), // more faces and people
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FAFF), // newer emoji
    (0x20000, 0x2FFFD), // more CJK ideographs
    (0x30000, 0x3FFFD),
];

/// One character's width in columns: 0, 1 or 2 (see `width_of`).
fn char_width(c: char) -> usize {
    let c = c as u32;
    let within = |ranges: &[(u32, u32)]| {
        ranges
            .binary_search_by(|&(lo, hi)| {
                if hi < c {
                    std::cmp::Ordering::Less
                } else if lo > c {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    };
    if within(ZERO_WIDTH) {
        0
    } else if within(WIDE) {
        2
    } else {
        1
    }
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
    fn wide_and_combining_characters_are_measured_in_columns() {
        assert_eq!(width_of("abc"), 3);
        assert_eq!(width_of("修复测试"), 8);
        assert_eq!(width_of("テスト"), 6);
        assert_eq!(width_of("한국어"), 6);
        assert_eq!(width_of("ＡＢ"), 4);
        assert_eq!(width_of("🚀 ship"), 7);
        assert_eq!(width_of("👍🏽"), 2);
        // A symbol drawn as an emoji takes two columns; plain, one.
        assert_eq!(width_of("❤\u{fe0f}"), 2);
        assert_eq!(width_of("❤"), 1);
        assert_eq!(width_of("1\u{fe0f}\u{20e3}"), 2);
        // U+FE0F after something already wide adds nothing.
        assert_eq!(width_of("🚀\u{fe0f}"), 2);
        assert_eq!(width_of("\u{fe0f}"), 0);
        // A skin tone on its own is a two-column swatch.
        assert_eq!(width_of("\u{1F3FD}"), 2);
        assert_eq!(width_of("a\u{1F3FD}"), 3);
        // Cutting never splits off a skin tone that would then be wider.
        assert_eq!(cut_left("ab👍🏽", 2), "…");
        assert_eq!(cut_left("ab👍🏽", 3), "…👍🏽");
        assert_eq!(cut_right("❤\u{fe0f}ab", 3), "❤\u{fe0f}…");
        assert_eq!(cut_right("❤\u{fe0f}ab", 2), "❤…");
        assert_eq!(width_of("e\u{301}"), 1);
        assert_eq!(width_of("…"), 1);
        // Cutting stops before a wide character that wouldn't fit.
        assert_eq!(cut_right("修复测试", 6), "修复…");
        assert_eq!(cut_right("修复测试", 5), "修复…");
        assert_eq!(cut_left("~/项目/网站", 6), "…/网站");
        assert_eq!(cut_left("~/项目/网站", 5), "…网站");
        assert_eq!(cut_right("🚀🚀🚀", 4), "🚀…");
        assert_eq!(cut_right("修复测试", 8), "修复测试");
    }

    #[test]
    fn wide_names_line_up() {
        let a = session("Fix tests", "idle", "/tmp");
        let mut b = session("修复测试 🚀", "busy", "/tmp/项目");
        b.pid += 1;
        b.app = "终端".into();
        let lines = render(&[a, b], 200, false, None);
        // The NAME column starts at the same column on every row.
        let name_col = |l: &str, name: &str| width_of(&l[..l.find(name).unwrap()]);
        assert_eq!(
            name_col(&lines[1], "Fix tests"),
            name_col(&lines[2], "修复测试")
        );
        assert_eq!(
            name_col(&lines[0], "NAME"),
            name_col(&lines[1], "Fix tests")
        );
    }

    #[test]
    fn width_tables_are_in_order() {
        // The lookup is a binary search, so each table must be sorted and
        // its ranges must not overlap.
        for table in [ZERO_WIDTH, WIDE] {
            for r in table {
                assert!(r.0 <= r.1, "{r:x?}");
            }
            for pair in table.windows(2) {
                assert!(pair[0].1 < pair[1].0, "{:x?}", pair);
            }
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
            assert!(width_of(l) <= 80, "too wide: {l}");
        }
        assert!(lines
            .last()
            .unwrap()
            .starts_with("2 sessions · 1 busy · 1 idle · Ghostty 2"));
        assert!(render(&[], 80, false, None)[0].starts_with("No AI coding"));
    }

    #[test]
    fn waiting_has_its_own_colour_and_count() {
        let s = vec![
            session("Needs a yes", "waiting", "/tmp"),
            session("Working", "busy", "/tmp"),
            session("Odd", "thinking", "/tmp"),
        ];
        let coloured = render(&s, 200, true, None).join("\n");
        assert!(coloured.contains("\x1b[1;35mwaiting"), "{coloured}");
        let plain = render(&s, 200, false, None);
        // A status Flockbar doesn't know is still shown as it is.
        assert!(plain.iter().any(|l| l.contains("thinking")), "{plain:?}");
        assert!(plain
            .last()
            .unwrap()
            .starts_with("3 sessions · 1 waiting · 1 busy · 0 idle"));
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
    fn by_project_headings_count_waiting_like_the_footer() {
        let mut a = session("Needs a yes", "waiting", "/srv/app");
        a.pid = 1;
        let mut b = session("Working", "busy", "/srv/app");
        b.pid = 2;
        let mut c = session("Done", "idle", "/srv/notes");
        c.pid = 3;
        // A waiting helper isn't counted, as in the footer.
        let mut h = session("Helper", "waiting", "/srv/app");
        h.pid = 4;
        h.parent_pid = Some(2);
        for s in [&mut a, &mut b, &mut h] {
            s.project = "app".into();
            s.project_dir = "/srv/app".into();
        }
        let s = crate::helpers::order(vec![a, b, h, c]);
        let lines = render_by_project(&s, 200, false, None);
        assert!(
            lines.contains(
                &"app · /srv/app · 3 sessions (1 helper) · 1 waiting · 1 busy".to_string()
            ),
            "got: {lines:?}"
        );
        // No waiting session, no "0 waiting".
        assert!(
            lines.contains(&"notes · /srv/notes · 1 session · 0 busy".to_string()),
            "got: {lines:?}"
        );
        assert!(lines
            .last()
            .unwrap()
            .starts_with("4 sessions (1 helper) · 1 waiting · 1 busy · 1 idle"));
    }

    #[test]
    fn today_table_lines_up_wide_characters() {
        let summary = |name: &str, project: &str| crate::timeline::Summary {
            key: name.into(),
            agent: "Claude Code".into(),
            name: name.into(),
            project: project.into(),
            busy_secs: 600,
            waiting_secs: 120,
            turns: 3,
            first_seen: 0,
            last_seen: 3600,
        };
        let lines = today_lines(&[
            summary("修复登录页面", "网站"),
            summary("Ship it 🚀", "app"),
            summary("plain", "notes"),
        ]);
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("SESSION"), "{lines:?}");
        // Every row's BUSY column starts at the same terminal column as
        // the header's, however wide the characters before it are.
        let col = |l: &str, find: &str| width_of(&l[..l.find(find).unwrap()]);
        let busy = col(&lines[0], "BUSY");
        for l in &lines[1..] {
            assert_eq!(col(l, "10m"), busy, "{lines:?}");
        }
        // Long names are cut to 40 columns with "…", counting wide
        // characters as two.
        let long = today_lines(&[summary(&"长".repeat(30), "p")]);
        let cell = long[1].split("  ").next().unwrap();
        assert!(cell.ends_with('…') && width_of(cell) <= 40, "{cell}");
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
        assert_eq!(width_of(&lines[2]), 40, "got: {}", lines[2]);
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
                prop_assert!(width_of(l) <= width, "{} > {}: {:?}", width_of(l), width, l);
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
        fn widths_are_0_1_or_2(c: char) {
            prop_assert!(char_width(c) <= 2);
        }

        /// The same with text made of the awkward cases: wide letters,
        /// emoji, skin tones, U+FE0F and accents, in any order.
        #[test]
        fn cutting_emoji_respects_the_limit(
            s in "[a修🚀👍❤\u{FE0F}\u{1F3FD}\u{301}\u{200D}]{0,12}",
            max in 0usize..20,
        ) {
            for out in [cut_left(&s, max), cut_right(&s, max)] {
                prop_assert!(width_of(&out) <= max.max(1), "{:?} -> {:?}", s, out);
            }
        }

        #[test]
        fn cutting_respects_the_limit(s in any::<String>(), max in 0usize..60) {
            for out in [cut_left(&s, max), cut_right(&s, max)] {
                prop_assert!(width_of(&out) <= max.max(1));
                if width_of(&s) <= max {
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
