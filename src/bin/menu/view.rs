//! The menu itself: building it, and keeping its text up to date.
//!
//! What the menu says is worked out in src/menu_layout.rs (so it can be
//! tested without a menu bar); this file turns that into real menu items.
//! The menu, top to bottom:
//!   * a greyed-out note, for a while after jumping to a session didn't
//!     work and notifications are off (see main.rs);
//!   * a summary line, then one short line per session (or, with "Show
//!     details in the main menu" ticked, the machine readings and full
//!     session lines, the way it used to be);
//!   * "Details": the machine readings, each session's full line and any
//!     local model servers;
//!   * "Today" (only with "Keep a timeline of agent activity" ticked): each
//!     session's busy and waiting time today, from src/timeline.rs. It sits
//!     straight after Details (or where Details would be, when the details
//!     are in the main menu);
//!   * "Settings": the tick boxes, and "Clear timeline";
//!   * "Refresh now" and "Quit".
//!
//! Rebuilding the menu while it's open would close it, so each refresh
//! compares the menu's "shape" (which lines, in which groups, with which
//! settings) with what's shown. If the shape is the same, only the text of
//! each line changes; otherwise the menu is built again.

use crate::{login, settings};
use flockbar::menu_layout::{self, Line};
use flockbar::models::ModelServer;
use flockbar::usage::Machine;
use flockbar::Session;
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::TrayIcon;

/// The menu as it's currently shown, so the next update can change the
/// text of each line in place instead of rebuilding it (a rebuilt menu
/// would close if you had it open).
pub struct Shown {
    /// The menu's shape (see menu_layout::Layout::shape). If this is
    /// unchanged, only the text needs updating.
    pub shape: String,
    /// Every line whose text can change, in the same order as
    /// Layout::lines(): the main menu's, then the Details submenu's.
    pub lines: Vec<MenuItem>,
    /// The "Open at login" tick box.
    pub login: CheckMenuItem,
    /// The "Notify when an agent is waiting" tick box.
    pub notify: CheckMenuItem,
    /// The "Show CPU and GPU in the menu bar" tick box (macOS and Linux:
    /// on Windows nothing can be shown next to a tray icon).
    pub cpu_gpu: Option<CheckMenuItem>,
    /// The "Show details in the main menu" tick box.
    pub details: CheckMenuItem,
    /// The note shown at the top, if any. A different note (or none)
    /// means the menu is built again.
    pub note: Option<String>,
    /// The "Keep a timeline of agent activity" tick box.
    pub timeline: CheckMenuItem,
    /// The "Today" submenu's lines, kept apart from `lines` (which match
    /// Layout::lines() one for one), with their own shape (see
    /// today_shape), None when there's no Today submenu.
    pub today: Vec<MenuItem>,
    pub today_shape: Option<String>,
}

/// The Today submenu's shape: just how many lines it has. They're all
/// greyed out, so when sessions swap places (busy totals change every
/// refresh) the text is updated by position instead of rebuilding the
/// menu, which would close it if it was open.
fn today_shape(today: Option<&[Line]>) -> Option<String> {
    today.map(|lines| lines.len().to_string())
}

/// The text next to the icon in the menu bar, e.g.
/// "2 busy · CPU 23% · GPU 87%", or just "2 busy" with CPU and GPU turned
/// off (see menu_layout::title).
pub fn title(sessions: &[Session], m: &Machine, settings: &settings::Settings) -> String {
    menu_layout::title(sessions, m, settings.menu_options())
}

/// The longest note shown at the top of the menu, in characters.
pub const NOTE_MAX: usize = 80;

/// A "couldn't jump" message short enough for a menu line: the title and
/// the first sentence of the reason, cut to NOTE_MAX characters (ending
/// in "…" if cut). The notification carries the whole text.
pub fn short_note(title: &str, why: &str) -> String {
    let first = match why.find(". ") {
        Some(i) => &why[..=i],
        None => why,
    };
    let text = format!("{title}: {first}");
    if text.chars().count() <= NOTE_MAX {
        text
    } else {
        let mut cut: String = text.chars().take(NOTE_MAX - 1).collect();
        cut.push('…');
        cut
    }
}

/// Build the whole menu, and remember its items for in-place updates.
pub fn build_menu(
    sessions: &[Session],
    servers: &[ModelServer],
    m: Option<&Machine>,
    settings: &settings::Settings,
    notifications_work: bool,
    note: Option<&str>,
    today: Option<&[Line]>,
) -> (Menu, Shown) {
    let layout = menu_layout::layout(sessions, servers, m, settings.menu_options());
    let menu = Menu::new();
    let mut lines = Vec::new();

    // A message that couldn't be shown as a notification, greyed out
    // (information, not something to click). main.rs cleans it first.
    if let Some(note) = note {
        let _ = menu.append(&MenuItem::new(note, false, None));
        let _ = menu.append(&PredefinedMenuItem::separator());
    }

    // The summary and sessions (or everything, in the detailed style),
    // with a separator after each group.
    append_groups(
        &|i| {
            let _ = menu.append(i);
        },
        &layout.main,
        &mut lines,
        true,
    );

    // The Details submenu, for anyone who wants the numbers.
    if !layout.details.is_empty() {
        let details = Submenu::new("Details", true);
        append_groups(
            &|i| {
                let _ = details.append(i);
            },
            &layout.details,
            &mut lines,
            false,
        );
        let _ = menu.append(&details);
    }

    // The Today submenu, only while the timeline is being kept.
    let mut today_items = Vec::new();
    if let Some(lines) = today {
        let today_menu = Submenu::new("Today", true);
        for line in lines {
            let item = MenuItem::new(&line.text, false, None);
            let _ = today_menu.append(&item);
            today_items.push(item);
        }
        let _ = menu.append(&today_menu);
    }

    // The Settings submenu.
    let settings_menu = Submenu::new("Settings", true);
    // If notifications can't work here (a development build outside the
    // .app on macOS; no `notify-send` on Linux), say so rather than offer a
    // tick box that does nothing.
    let notify_text = if notifications_work || !settings.notify_waiting {
        "Notify when an agent is waiting"
    } else if cfg!(any(target_os = "macos", windows)) {
        "Notify when an agent is waiting (not available in this build)"
    } else {
        "Notify when an agent is waiting (needs notify-send, not installed)"
    };
    let notify = CheckMenuItem::with_id("notify", notify_text, true, settings.notify_waiting, None);
    let _ = settings_menu.append(&notify);
    // Start automatically when you log in (macOS's own login items, removed
    // by macOS if you drag the app to the Bin; the registry's startup list
    // on Windows; an autostart file on Linux).
    let login = CheckMenuItem::with_id(
        "login",
        login::menu_text(),
        login::available(),
        login::is_on(),
        None,
    );
    let _ = settings_menu.append(&login);
    // Windows can't show text next to a tray icon, so it doesn't get this
    // one. Linux shows it as a label beside the icon, on desktops whose
    // panel supports labels (not all do).
    let cpu_gpu = (!cfg!(windows)).then(|| {
        let text = if cfg!(target_os = "macos") {
            "Show CPU and GPU in the menu bar"
        } else {
            "Show CPU and GPU next to the icon"
        };
        let item = CheckMenuItem::with_id("cpu_gpu", text, true, settings.show_cpu_gpu, None);
        let _ = settings_menu.append(&item);
        item
    });
    let details = CheckMenuItem::with_id(
        "details",
        "Show details in the main menu",
        true,
        settings.show_details,
        None,
    );
    let _ = settings_menu.append(&details);
    // The optional timeline (off unless ticked; what it keeps is in
    // SECURITY.md and src/timeline.rs), and a way to delete it.
    let _ = settings_menu.append(&PredefinedMenuItem::separator());
    let timeline = CheckMenuItem::with_id(
        "timeline",
        "Keep a timeline of agent activity",
        true,
        settings.timeline,
        None,
    );
    let _ = settings_menu.append(&timeline);
    let _ = settings_menu.append(&MenuItem::with_id(
        "timeline_clear",
        "Clear timeline",
        true,
        None,
    ));
    let _ = menu.append(&settings_menu);

    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&MenuItem::with_id("refresh", "Refresh now", true, None));
    let _ = menu.append(&MenuItem::with_id(
        "quit",
        "Quit menu bar app (sessions keep running)",
        true,
        None,
    ));
    let shown = Shown {
        shape: layout.shape(),
        lines,
        login,
        notify,
        cpu_gpu,
        details,
        note: note.map(str::to_string),
        timeline,
        today: today_items,
        today_shape: today_shape(today),
    };
    (menu, shown)
}

/// Add groups of lines to a menu or submenu (`add` appends one item),
/// with a separator between groups (and after the last one if
/// `separator_after`), keeping each line's item in `items`.
fn append_groups(
    add: &dyn Fn(&dyn IsMenuItem),
    groups: &[Vec<Line>],
    items: &mut Vec<MenuItem>,
    separator_after: bool,
) {
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            add(&PredefinedMenuItem::separator());
        }
        for line in group {
            let item = match line.jump {
                // Session items have ids like "session:22572"; clicking
                // one jumps to that session.
                Some(pid) => MenuItem::with_id(format!("session:{pid}"), &line.text, true, None),
                // Greyed out: information, not something to click.
                None => MenuItem::new(&line.text, false, None),
            };
            add(&item);
            items.push(item);
        }
    }
    if separator_after && !groups.is_empty() {
        add(&PredefinedMenuItem::separator());
    }
}

/// Bring the menu up to date with a fresh update: change each line's text
/// in place when the shape is the same, or rebuild it when something was
/// added or removed (or a setting changed).
// Each argument is one piece of what the menu shows; grouping them into
// a struct just for this call wouldn't make it clearer.
#[allow(clippy::too_many_arguments)]
pub fn update(
    t: &TrayIcon,
    shown: &mut Option<Shown>,
    found: &[Session],
    servers: &[ModelServer],
    machine: &Machine,
    settings: &settings::Settings,
    notifications_work: bool,
    note: Option<&str>,
    today: Option<&[Line]>,
) {
    let layout = menu_layout::layout(found, servers, Some(machine), settings.menu_options());
    match shown {
        // Same lines, the same note and the same Today lines: just update
        // the text.
        Some(s)
            if s.shape == layout.shape()
                && s.note.as_deref() == note
                && s.today_shape == today_shape(today) =>
        {
            for (item, line) in s.lines.iter().zip(layout.lines()) {
                item.set_text(&line.text);
            }
            for (item, line) in s.today.iter().zip(today.unwrap_or_default()) {
                item.set_text(&line.text);
            }
        }
        // Something was added or removed: rebuild.
        _ => {
            let (menu, s) = build_menu(
                found,
                servers,
                Some(machine),
                settings,
                notifications_work,
                note,
                today,
            );
            t.set_menu(Some(Box::new(menu)));
            *shown = Some(s);
        }
    }
}
