// On Windows, run as a normal windowed program, so no console window
// appears when the tray app starts.
#![cfg_attr(windows, windows_subsystem = "windows")]

//! flockbar-menu: the menu bar app (macOS) and system tray app (Windows
//! and Linux).
//!
//! WHAT IT DOES
//!   Puts a small terminal icon in the macOS menu bar. Next to it: how many
//!   Claude Code sessions are busy, the Mac's CPU and GPU use (can be
//!   turned off), and the battery when it's low (e.g.
//!   "2 busy · CPU 23% · GPU 11% · 🪫6%"). Click it to see:
//!     * one summary line ("3 sessions · 1 busy · 2 idle · CPU 23%");
//!     * every AI coding session, with a dot for busy (●), idle (○) or
//!       unknown (◌), its name and the app it's in;
//!     * "Details": the Mac's CPU, GPU, memory, battery and heat; each
//!       session's folder, CPU, memory and process number; and local model
//!       servers (LM Studio, Ollama, llama.cpp) that are running, with the
//!       models they've loaded and what they're using;
//!     * "Today" (only if you tick "Keep a timeline of agent activity" in
//!       Settings): how long each session was busy today, and how long it
//!       waited for you;
//!     * "Settings": notifications, open at login, CPU and GPU in the menu
//!       bar, "Show details in the main menu" for the full view, and the
//!       optional timeline (off unless ticked) with "Clear timeline".
//!   Click a session to jump straight to its window and tab. When the
//!   sessions are in more than one project (git repository), they're
//!   grouped under a greyed-out line naming each project.
//!
//! WHAT YOU NEED FIRST
//!   macOS. Build the app with `sh scripts/build-macos-app.sh`, or download
//!   the .dmg from the Releases page and drag it to Applications.
//!   (Windows and Linux: see README "Install". On Linux the desktop must
//!   show tray icons, which GNOME only does with the AppIndicator
//!   extension, and the GTK 3 and libayatana-appindicator libraries must be
//!   installed.)
//!
//! WHAT IT ASKS
//!   The first time you jump to a session in iTerm, Terminal or Ghostty,
//!   macOS asks whether flockbar may control that app. Say OK, or it
//!   can only bring the app forward, not pick the tab.
//!
//! WHAT IT PRODUCES / WHAT NEXT
//!   Just the menu. Quit it from the bottom of the menu. To remove it, drag
//!   Flockbar.app from Applications to the Bin.
//!   (Windows: clicking a "waiting for you" notification starts a second,
//!   short-lived copy with `--open-session <link>`, which jumps to that
//!   session and exits. See src/session_link.rs.)
//!
//! HOW IT'S BUILT (for anyone changing it)
//!   * The menu bar needs an "event loop": the app sits waiting for things
//!     to happen (a click, a new list of sessions) and reacts to each one.
//!     `tao` provides that loop; `tray-icon` provides the icon and menu.
//!   * Finding sessions reads the process list and runs a few system
//!     tools, which takes a moment. It runs on a separate background thread
//!     every few seconds and posts the result to the event loop, so the
//!     menu never freezes while it works.
//!   * When only the numbers change, each line's text is updated in place;
//!     the menu is only rebuilt when a session starts or ends (or a setting
//!     changes). So it doesn't flicker or close while you're looking at it.
//!   * What the menu says is worked out in src/menu_layout.rs, away from
//!     the menu library, so it can be tested on any system.
//!   * CPU use needs two readings to compare; the background thread keeps
//!     one Refresher (see src/lib.rs) for the app's whole life. It also
//!     keeps the slower readings (GPU, battery, Docker, model servers'
//!     models) between refreshes and takes them less often than sessions,
//!     on the schedules in src/schedule.rs.
//!   * The optional timeline (src/timeline.rs) is recorded here, from the
//!     sessions each update already brings, so it costs no extra looking.
//!     Only this app records it; the command-line tool only reads it.
//!   * The finding and jumping code is shared with the command-line tool
//!     (see src/lib.rs).
//!
//! THE FILES IN THIS FOLDER
//!   main.rs      this file: starting up and the event loop
//!   view.rs      building the menu, and updating its text in place
//!   icon.rs      drawing the menu bar icon
//!   login.rs     "Open at login" (Linux: an autostart file)
//!   settings.rs  settings remembered between launches
//!   notify.rs    "waiting for you" notifications

mod icon;
mod login;
mod notify;
mod settings;
mod view;

use flockbar::menu_layout::{self, Line, LOW_BATTERY};
use flockbar::models::ModelServer;
use flockbar::timeline::{self, Timeline};
use flockbar::usage::{self, Machine};
use flockbar::{focus, waiting, Refresher, Session};
use std::time::Duration;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::MenuEvent;
use tray_icon::{TrayIcon, TrayIconBuilder};
use view::{build_menu, title, Shown};

/// How often to look for sessions and measure the machine again.
const REFRESH: Duration = Duration::from_secs(3);

/// Only notify about turns that kept a session busy at least this long;
/// after a short one you're probably still watching it.
const WAITING_MIN_BUSY_SECS: u64 = 20;

/// Things that can happen while the app is running.
enum AppEvent {
    /// Someone clicked an item in the menu.
    Menu(MenuEvent),
    /// The background thread has fresh sessions, model servers and machine
    /// readings.
    Update(Vec<Session>, Vec<ModelServer>, Machine),
    /// Someone clicked a "waiting for you" notification for this session.
    NotificationClicked(u32),
    /// Jumping to a session didn't work (or only partly): a title and why.
    FocusProblem(String, String),
}

/// How long a "couldn't jump" note stays at the top of the menu when it
/// can't be shown as a notification: long enough to open the menu again
/// and read it.
const NOTE_SHOWN: Duration = Duration::from_secs(60);

/// The note to show at the top of the menu at `now`, if it's still fresh.
fn live_note(note: &Option<(String, std::time::Instant)>, now: std::time::Instant) -> Option<&str> {
    note.as_ref()
        .filter(|(_, at)| now.saturating_duration_since(*at) < NOTE_SHOWN)
        .map(|(text, _)| text.as_str())
}

/// Don't repeat a "couldn't jump" notification identical to the last one
/// within this long (someone clicking the same session again and again).
const SAME_NOTE_GAP: Duration = Duration::from_secs(10);

/// Should notification (`title`, `why`) be sent at `now`, given the last
/// one sent? Not if it's the same text within SAME_NOTE_GAP.
fn should_notify(
    last: &Option<(String, String, std::time::Instant)>,
    title: &str,
    why: &str,
    now: std::time::Instant,
) -> bool {
    match last {
        Some((t, w, at)) => {
            t != title || w != why || now.saturating_duration_since(*at) >= SAME_NOTE_GAP
        }
        None => true,
    }
}

/// Jump to session `s` (on its own thread: it can take a moment), and
/// report through `proxy` if it didn't work, so the person is told why.
fn jump(s: Session, proxy: EventLoopProxy<AppEvent>) {
    std::thread::spawn(move || {
        let result = focus::focus(&s);
        if let Some((title, why)) = focus::problem_note(&s, &result) {
            let _ = proxy.send_event(AppEvent::FocusProblem(title, why));
        }
    });
}

fn main() {
    // Started by a clicked Windows notification, with
    // `--open-session flockbar:session/<pid>` (see src/session_link.rs):
    // jump to that session and exit, without starting a second tray icon.
    // This copy does the jump itself rather than asking the running tray
    // app to: Windows is stricter about which programs may bring another
    // window to the front, and one that a click has just started is the
    // most likely to be allowed. (The jump itself is done by PowerShell,
    // and Windows may still refuse it; then the session's app flashes in
    // the taskbar instead.) Windows only; elsewhere the option is ignored.
    // An argument that isn't valid text is simply "not our option", so an
    // odd one can't crash the app.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.into_string().unwrap_or_default())
        .collect();
    if let (true, Some(pid)) = (cfg!(windows), flockbar::session_link::from_args(&args)) {
        // The exit code says what happened (nobody sees it after a click,
        // but the automated Windows test checks it): 0 jumped, 1 no such
        // session or the jump failed, 2 not a valid session link.
        let code = match pid {
            Some(pid) if open_session(pid) => 0,
            Some(_) => 1,
            None => 2,
        };
        std::process::exit(code);
    }

    // Only one copy at a time: with "Open at login" on, opening the app
    // again would otherwise put a second icon in the menu bar / tray.
    let _only_copy = match single_instance() {
        Some(lock) => lock,
        None => return, // another copy is already running
    };

    // Only macOS changes the loop before it runs (below).
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();

    // A menu bar app shouldn't have a Dock icon or a window of its own.
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }

    // Menu clicks arrive on another thread; pass each one to the event loop.
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(AppEvent::Menu(e));
    }));

    // The background thread that keeps everything up to date. Its
    // Refresher lives as long as the app, so CPU figures cover the last few
    // seconds, and the slower readings are only taken when they're due.
    // It stops on its own when the app quits (sending fails then).
    // "Refresh now" pokes it through `refresh_now`, so it looks again
    // straight away instead of waiting out the rest of its pause.
    let proxy = event_loop.create_proxy();
    let (refresh_now, refresh_asked) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut refresher = Refresher::new();
        loop {
            let snap = refresher.snapshot(None);
            if proxy
                .send_event(AppEvent::Update(snap.sessions, snap.models, snap.machine))
                .is_err()
            {
                break;
            }
            // "Refresh now" means everything, not just the sessions: the
            // GPU, battery, Docker and model servers are taken again too.
            if pause(&refresh_asked, REFRESH) {
                refresher.take_all_next();
            }
        }
    });

    // Clicked notifications are reported to the event loop through this.
    notify::set_proxy(event_loop.create_proxy());
    // Jumps report problems back to the event loop through this.
    let focus_proxy = event_loop.create_proxy();

    // State the event loop keeps between events.
    let mut settings = settings::load();
    let mut watcher = waiting::Watcher::new(WAITING_MIN_BUSY_SECS);
    // A clock that only goes forward (unlike the wall clock, which can jump
    // when it's corrected), for timing how long sessions stay busy.
    let started = std::time::Instant::now();
    let mut notifier: Option<notify::Notifier> = None;
    let mut tray: Option<TrayIcon> = None;
    // The latest update, kept so a changed setting can redraw straight
    // away instead of waiting for the next one.
    let mut sessions: Vec<Session> = Vec::new();
    let mut servers: Vec<ModelServer> = Vec::new();
    let mut machine: Option<Machine> = None;
    let mut shown: Option<Shown> = None;
    // A "couldn't jump" message waiting to be seen, and when it came.
    let mut note: Option<(String, std::time::Instant)> = None;
    // The last "couldn't jump" notification sent, so it isn't repeated.
    let mut last_sent: Option<(String, String, std::time::Instant)> = None;
    // The optional timeline, while it's switched on, and the Today
    // submenu's lines worked out from it (None: no Today submenu).
    let mut recording: Option<Timeline> = None;
    let mut today: Option<Vec<Line>> = None;
    // The local day timeline files were last tidied for (see tidy_timeline).
    let mut tidied: Option<timeline::Day> = None;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            // The loop has started: now it's safe to create the icon.
            Event::NewEvents(StartCause::Init) => {
                if settings.notify_waiting {
                    notifier = notify::Notifier::start();
                }
                // Old timeline files go after 14 days even with the setting
                // off (it may have been on before).
                tidy_timeline(&mut tidied);
                if settings.timeline {
                    recording = start_timeline();
                    today = today_lines(&recording);
                }
                let (menu, s) = build_menu(
                    &[],
                    &[],
                    None,
                    &settings,
                    notifier.is_some(),
                    None,
                    today.as_deref(),
                );
                let builder = TrayIconBuilder::new()
                    .with_tooltip("Flockbar")
                    .with_menu(Box::new(menu));
                // macOS: a "template" icon, which macOS draws in black or
                // white to match the menu bar in light and dark mode.
                // Windows and Linux: a coloured icon (dusty rose), which
                // shows up on both dark and light taskbars and panels.
                #[cfg(target_os = "macos")]
                let builder = builder.with_icon_templated(icon::icon([0, 0, 0, 255]));
                #[cfg(not(target_os = "macos"))]
                let builder = builder.with_icon(icon::icon([231, 161, 193, 255]));
                tray = build_tray(builder);
                shown = Some(s);
            }

            Event::UserEvent(AppEvent::Update(found, found_servers, m)) => {
                // Tell you about sessions that just finished a long turn.
                let now = started.elapsed().as_secs();
                for s in watcher.update(&found, now) {
                    if let (true, Some(n)) = (settings.notify_waiting, &notifier) {
                        n.send(&s);
                    }
                }
                if live_note(&note, std::time::Instant::now()).is_none() {
                    note = None;
                }
                // Note what changed in the timeline, if it's being kept.
                if let Some(tl) = &mut recording {
                    tl.observe(&found, timeline::now());
                    today = today_lines(&recording);
                }
                // Once a day, delete timeline files that are too old.
                tidy_timeline(&mut tidied);
                if let Some(t) = &tray {
                    view::update(
                        t,
                        &mut shown,
                        &found,
                        &found_servers,
                        &m,
                        &settings,
                        notifier.is_some(),
                        live_note(&note, std::time::Instant::now()),
                        today.as_deref(),
                    );
                    t.set_title(Some(title(&found, &m, &settings)));
                    // Hovering shows the details. On Windows, where nothing
                    // can be shown next to a tray icon, this is also where
                    // the "2 busy · CPU 23%" readout appears (always with
                    // CPU, whatever the menu bar setting). Linux gets the
                    // same, though most Linux panels (AppIndicator) don't
                    // show tooltips at all; there the readout is the label
                    // set above, on panels that show labels.
                    let tip = if cfg!(target_os = "macos") {
                        usage::summary(&m)
                    } else {
                        let busy = menu_layout::busy_count(&found);
                        let line = usage::status_line(busy, &m, LOW_BATTERY);
                        format!("Flockbar · {}", menu_layout::with_waiting(&found, line))
                    };
                    // Cleaned like every other line (see text.rs): the
                    // heat and memory readings come from system tools.
                    let tip = flockbar::text::safe_text(&tip).into_owned();
                    let _ = t.set_tooltip(Some(tip));
                }
                sessions = found;
                servers = found_servers;
                machine = Some(m);
            }

            Event::UserEvent(AppEvent::Menu(e)) => match e.id.0.as_str() {
                "quit" => {
                    // Close the timeline's open sessions, so they don't
                    // count on while the app isn't watching.
                    if let Some(tl) = &mut recording {
                        tl.stop(timeline::now());
                    }
                    *control_flow = ControlFlow::Exit;
                }
                "refresh" => {
                    // Rebuild the whole menu with the update this asks for,
                    // which arrives as soon as the background thread has
                    // looked again.
                    shown = None;
                    let _ = refresh_now.send(());
                }
                "notify" => {
                    settings.notify_waiting = !settings.notify_waiting;
                    settings::save(&settings);
                    if settings.notify_waiting && notifier.is_none() {
                        notifier = notify::Notifier::start();
                    }
                    if let Some(s) = &shown {
                        s.notify.set_checked(settings.notify_waiting);
                    }
                    // Rebuild so the item shows whether it actually works.
                    shown = None;
                }
                "cpu_gpu" => {
                    settings.show_cpu_gpu = !settings.show_cpu_gpu;
                    settings::save(&settings);
                    if let Some(s) = &shown {
                        if let Some(item) = &s.cpu_gpu {
                            item.set_checked(settings.show_cpu_gpu);
                        }
                    }
                    // Change the menu bar text now.
                    if let (Some(t), Some(m)) = (&tray, &machine) {
                        t.set_title(Some(title(&sessions, m, &settings)));
                    }
                }
                "details" => {
                    settings.show_details = !settings.show_details;
                    settings::save(&settings);
                    if let Some(s) = &shown {
                        s.details.set_checked(settings.show_details);
                    }
                    // The menu's layout changes: rebuild it now.
                    shown = None;
                    if let (Some(t), Some(m)) = (&tray, &machine) {
                        view::update(
                            t,
                            &mut shown,
                            &sessions,
                            &servers,
                            m,
                            &settings,
                            notifier.is_some(),
                            live_note(&note, std::time::Instant::now()),
                            today.as_deref(),
                        );
                    }
                }
                "timeline" | "timeline_clear" => {
                    if e.id.0 == "timeline" {
                        settings.timeline = !settings.timeline;
                        settings::save(&settings);
                        if let Some(s) = &shown {
                            s.timeline.set_checked(settings.timeline);
                        }
                        if settings.timeline {
                            recording = start_timeline();
                        } else if let Some(mut tl) = recording.take() {
                            // Stop recording; the files stay until cleared.
                            tl.stop(timeline::now());
                        }
                    } else {
                        // Delete every day file, then (if it's on) carry on
                        // recording from now.
                        if let Some(dir) = timeline::dir() {
                            timeline::clear(&dir);
                        }
                        if let Some(tl) = &mut recording {
                            tl.cleared();
                        }
                    }
                    if let Some(tl) = &mut recording {
                        tl.observe(&sessions, timeline::now());
                    }
                    today = today_lines(&recording);
                    // The Today submenu comes or goes: rebuild now.
                    shown = None;
                    if let (Some(t), Some(m)) = (&tray, &machine) {
                        view::update(
                            t,
                            &mut shown,
                            &sessions,
                            &servers,
                            m,
                            &settings,
                            notifier.is_some(),
                            live_note(&note, std::time::Instant::now()),
                            today.as_deref(),
                        );
                    }
                }
                "login" => {
                    // Flip the setting, then show what actually happened
                    // (macOS may need it approving in System Settings).
                    // Asked afresh both times (`refresh`), since Windows
                    // otherwise reuses its last answer (see login.rs).
                    let want = !login::refresh();
                    let _ = login::set(want);
                    let on = login::refresh();
                    if let Some(s) = &shown {
                        s.login.set_checked(on);
                        s.login.set_text(login::menu_text());
                    }
                }
                id => {
                    // Session items have ids like "session:22572".
                    if let Some(pid) = id
                        .strip_prefix("session:")
                        .and_then(|p| p.parse::<u32>().ok())
                    {
                        if let Some(s) = sessions
                            .iter()
                            .find(|s| s.pid == pid && s.host.container.is_none())
                            .cloned()
                        {
                            // Jumping can take a moment (it talks to the
                            // other app), so do it off the event loop.
                            jump(s, focus_proxy.clone());
                        }
                    }
                }
            },

            // A "waiting for you" notification was clicked: jump to it.
            Event::UserEvent(AppEvent::NotificationClicked(pid)) => {
                if let Some(s) = sessions.iter().find(|s| s.pid == pid).cloned() {
                    jump(s, focus_proxy.clone());
                }
            }

            // Jumping didn't work: say why, as a notification if they're
            // on, otherwise as a note at the top of the menu for a while.
            // Both texts were cleaned by focus::problem_note. "On" means
            // the Notify setting is ticked: unticking it stops every
            // notification Flockbar sends, not only "waiting" ones (the
            // notifier is kept once started, so check the setting too).
            Event::UserEvent(AppEvent::FocusProblem(title, why)) => {
                let now = std::time::Instant::now();
                let sender = notifier.as_ref().filter(|_| settings.notify_waiting);
                if let Some(n) = sender {
                    if should_notify(&last_sent, &title, &why, now) {
                        n.send_note(&title, &why);
                        last_sent = Some((title, why, now));
                    }
                } else {
                    // Short, to fit a menu; the notification has it all.
                    note = Some((view::short_note(&title, &why), now));
                    if let (Some(t), Some(m)) = (&tray, &machine) {
                        view::update(
                            t,
                            &mut shown,
                            &sessions,
                            &servers,
                            m,
                            &settings,
                            notifier.is_some(),
                            live_note(&note, std::time::Instant::now()),
                            today.as_deref(),
                        );
                    }
                }
            }

            _ => {}
        }
    });
}

/// Start keeping the timeline (None if there's no folder to keep it in).
fn start_timeline() -> Option<Timeline> {
    timeline::dir().map(|d| Timeline::start(d, timeline::now()))
}

/// Delete timeline files older than 14 days, at most once per local day
/// (`tidied` remembers the last one), and only if the folder exists. This
/// is the only place old files are deleted (timeline::Timeline doesn't),
/// so they go even while the timeline is off.
fn tidy_timeline(tidied: &mut Option<timeline::Day>) {
    tidy_timeline_in(
        tidied,
        timeline::local_day(timeline::now()),
        timeline::dir(),
    );
}

/// `tidy_timeline` for a given day and folder (so a test can use its own).
/// True if it tidied.
fn tidy_timeline_in(
    tidied: &mut Option<timeline::Day>,
    day: timeline::Day,
    dir: Option<std::path::PathBuf>,
) -> bool {
    if *tidied == Some(day) {
        return false;
    }
    *tidied = Some(day);
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        timeline::prune(&dir, day);
    }
    true
}

/// The Today submenu's lines, or None when the timeline is off.
fn today_lines(recording: &Option<Timeline>) -> Option<Vec<Line>> {
    recording
        .as_ref()
        .map(|tl| menu_layout::today_lines(tl.summary(timeline::now())))
}

/// The background thread's wait between updates: `period`, or less if
/// "Refresh now" is clicked meanwhile. Several clicks while it's busy
/// count as one, so they don't queue up a run of back-to-back updates.
/// True if it was cut short by "Refresh now".
fn pause(asked: &std::sync::mpsc::Receiver<()>, period: Duration) -> bool {
    use std::sync::mpsc::RecvTimeoutError;
    match asked.recv_timeout(period) {
        Ok(()) => {
            while asked.try_recv().is_ok() {}
            true
        }
        Err(RecvTimeoutError::Timeout) => false,
        // Nobody can ask any more (the app is closing): just wait, rather
        // than spin round the loop.
        Err(RecvTimeoutError::Disconnected) => {
            std::thread::sleep(period);
            false
        }
    }
}

/// Jump to session `pid`, but only if it's one of the sessions running
/// right now (and not inside a container, which has no window here). The
/// number came from a link, which anything on the computer could have
/// opened, so nothing else is done with it. True if it jumped.
fn open_session(pid: u32) -> bool {
    flockbar::collect(None)
        .into_iter()
        .find(|s| s.pid == pid && s.host.container.is_none())
        .is_some_and(|s| focus::focus(&s).is_ok())
}

/// Create the icon in the menu bar / tray. None if it couldn't be created.
///
/// On Linux the tray library loads libayatana-appindicator (or the older
/// libappindicator) when the first icon is made, and stops the program
/// with a confusing message if neither is installed. That's caught here
/// and replaced with one that says what to install.
fn build_tray(builder: TrayIconBuilder) -> Option<TrayIcon> {
    if cfg!(any(target_os = "macos", windows)) {
        return builder.build().ok();
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| builder.build())) {
        Ok(tray) => tray.ok(),
        Err(_) => {
            eprintln!(
                "Flockbar: couldn't create the tray icon. It needs the AppIndicator \
                 library: on Debian or Ubuntu, `sudo apt install libayatana-appindicator3-1`; \
                 on Fedora, `sudo dnf install libayatana-appindicator-gtk3`."
            );
            std::process::exit(1);
        }
    }
}

/// Hold a lock file so only one copy of the app runs. Returns the open,
/// locked file (keep it for the app's lifetime), or None if another copy
/// already holds the lock. The lock is released automatically when the app
/// exits, even if it crashes. If the lock can't be set up at all, the app
/// runs anyway rather than refusing to start.
fn single_instance() -> Option<Option<std::fs::File>> {
    #[cfg(target_os = "macos")]
    let dir = std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join("Library/Application Support/Flockbar"));
    #[cfg(windows)]
    let dir =
        std::env::var_os("LOCALAPPDATA").map(|a| std::path::PathBuf::from(a).join("Flockbar"));
    // Linux: next to the settings, in $XDG_CONFIG_HOME/flockbar or
    // ~/.config/flockbar.
    #[cfg(not(any(target_os = "macos", windows)))]
    let dir = flockbar::desktop_entry::config_home(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
    .map(|c| c.join("flockbar"));
    let Some(dir) = dir else { return Some(None) };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("running.lock"))
    else {
        return Some(None);
    };
    match file.try_lock() {
        Ok(()) => Some(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => None,
        Err(_) => Some(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn same_jump_note_isnt_repeated_at_once() {
        let at = Instant::now();
        let last = Some(("t".to_string(), "why".to_string(), at));
        assert!(should_notify(&None, "t", "why", at));
        assert!(!should_notify(
            &last,
            "t",
            "why",
            at + Duration::from_secs(9)
        ));
        assert!(should_notify(&last, "t", "why", at + SAME_NOTE_GAP));
        assert!(should_notify(&last, "t", "other", at));
        assert!(should_notify(&last, "t2", "why", at));
    }

    #[test]
    fn menu_notes_are_short() {
        assert_eq!(
            view::short_note(
                "Couldn't jump to x",
                "Wayland doesn't allow it. Use tmux instead."
            ),
            "Couldn't jump to x: Wayland doesn't allow it."
        );
        let long = view::short_note("Couldn't jump to x", &"a".repeat(200));
        assert_eq!(long.chars().count(), view::NOTE_MAX);
        assert!(long.ends_with('…'));
        assert_eq!(view::short_note("T", "No full stop"), "T: No full stop");
    }

    #[test]
    fn old_timeline_files_are_tidied_once_a_day() {
        use flockbar::timeline::{days_stored, Day};
        let dir = std::env::temp_dir().join(format!("fb-tidy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = |day| Day {
            year: 2001,
            month: 1,
            day,
        };
        let today = Day {
            year: 2026,
            month: 12,
            day: 31,
        };
        std::fs::write(dir.join(old(1).file_name()), "").unwrap();
        let mut tidied = None;
        assert!(tidy_timeline_in(&mut tidied, today, Some(dir.clone())));
        assert_eq!(days_stored(&dir), 0);
        // Later the same day: not again.
        std::fs::write(dir.join(old(2).file_name()), "").unwrap();
        assert!(!tidy_timeline_in(&mut tidied, today, Some(dir.clone())));
        assert_eq!(days_stored(&dir), 1);
        // The next day: yes.
        let tomorrow = Day {
            year: 2027,
            month: 1,
            day: 1,
        };
        assert!(tidy_timeline_in(&mut tidied, tomorrow, Some(dir.clone())));
        assert_eq!(days_stored(&dir), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jump_notes_stay_for_a_while() {
        let at = Instant::now();
        let note = Some(("Couldn't jump to x: why".to_string(), at));
        assert_eq!(live_note(&note, at), Some("Couldn't jump to x: why"));
        assert!(live_note(&note, at + NOTE_SHOWN - Duration::from_secs(1)).is_some());
        assert_eq!(live_note(&note, at + NOTE_SHOWN), None);
        assert_eq!(live_note(&None, at), None);
    }

    #[test]
    fn refresh_now_cuts_the_pause_short() {
        let (ask, asked) = std::sync::mpsc::channel();
        // Asked (three times, quickly): returns at once, and all three
        // asks are used up, so the next pause is a full one.
        for _ in 0..3 {
            ask.send(()).unwrap();
        }
        let t = Instant::now();
        assert!(pause(&asked, Duration::from_secs(30)));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(asked.try_recv().is_err());

        // Not asked: waits the whole period.
        let t = Instant::now();
        assert!(!pause(&asked, Duration::from_millis(150)));
        assert!(t.elapsed() >= Duration::from_millis(150));

        // Asked from another thread partway through: wakes up early.
        let t = Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let _ = ask.send(());
        });
        assert!(pause(&asked, Duration::from_secs(30)));
        assert!(t.elapsed() < Duration::from_secs(5));
    }
}
