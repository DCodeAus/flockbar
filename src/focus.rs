//! Bringing a session's window to the front ("jump to it").
//!
//! How exact this can be depends on the app:
//!   * iTerm and Terminal: the exact tab, found by its terminal (tty).
//!   * Ghostty: the exact tab when its title matches the session's name
//!     (Claude Code sets the title to the session name; see
//!     `ghostty_title`), otherwise just Ghostty itself. Ghostty's scripting
//!     can't report a tab's tty yet.
//!   * tmux (any system, including over SSH): the right window and pane
//!     are selected and a terminal showing tmux is switched to that
//!     session, then that terminal is brought forward where possible.
//!   * Any other Mac app (VS Code, Cursor, the Claude desktop app...): the
//!     app is brought forward.
//!   * Windows: the hosting app's window is brought forward.
//!   * Linux on X11: the terminal's window is brought forward with
//!     `wmctrl` (or `xdotool` if that's all there is). Both are optional
//!     extras; without them we say how to install wmctrl.
//!   * Linux on Wayland: Wayland doesn't let one app bring another app's
//!     window forward (on purpose), so only the tmux step can happen.
//!   * Sessions inside a Docker container: never. They have no window on
//!     this computer; we say how to open one instead.
//!
//! The first time it controls iTerm, Terminal or Ghostty, macOS asks
//! whether to allow it ("... wants to control ..."). That's expected.
//!
//! Only checked values are ever handed to other programs: process ids
//! (numbers), window ids we read and re-write ourselves, tmux targets
//! that pass `TmuxTarget::parse`, and a tmux client's terminal path
//! (`/dev/...`, checked by `parse_tmux_clients`) for `switch-client -c`. Session names and folders never are,
//! except to AppleScript as a separate argument (see platform_focus).
//!
//! Every program run from here has a time limit (`run_limited`), so a
//! stuck one can't leave `flockbar focus` waiting for ever.

use crate::host;
use crate::procs::{run_for, system_tool, Proc};
use crate::Session;
use std::collections::HashMap;
use std::time::Duration;

/// How long tmux, `open`, PowerShell, wmctrl or xdotool may take before
/// we give up on it. Each normally answers in well under a second.
const TOOL_LIMIT: Duration = Duration::from_secs(5);

/// How long an AppleScript may take. Longer than TOOL_LIMIT because the
/// first time, macOS holds the script while it asks whether Flockbar may
/// control that app, and the person needs time to read that and answer.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const OSASCRIPT_LIMIT: Duration = Duration::from_secs(30);

/// The least time `run_limited` waits for a finished program's output
/// (see there).
const DRAIN_LIMIT: Duration = Duration::from_millis(200);

/// What running a program with a time limit gave.
#[derive(Debug, PartialEq, Eq)]
enum Ran {
    /// It finished: whether it succeeded, and what it printed.
    Finished { ok: bool, out: String },
    /// It took too long, so it was stopped.
    TimedOut,
    /// It couldn't be started (not installed, say); why.
    NotStarted(String),
}

/// Run `cmd` (already given its program, arguments and anything else it
/// needs), waiting at most `limit`. What it prints is collected; its
/// errors are thrown away. If it's still running at the deadline it's
/// stopped. (procs::run_for does the same for tools named by name; this
/// one takes a ready-made command, so callers can set an environment
/// variable or, on Windows, hide the console window first.)
fn run_limited(mut cmd: std::process::Command, limit: Duration) -> Ran {
    use std::io::Read;
    use std::process::Stdio;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Ran::NotStarted(e.to_string()),
    };
    // Read its output on a helper thread, so a program with a lot to say
    // can't fill the pipe and stall while we wait for it to finish.
    // It hands the output back through a channel, so we can stop waiting
    // for it (see below).
    let output = child.stdout.take().map(|mut stdout| {
        let (send, output) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            let _ = send.send(buf);
        });
        output
    });
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            // Too slow (or we lost track of it): stop it. Its pipe then
            // usually closes and the helper thread finishes by itself; if
            // something it started still holds the pipe, the helper is
            // left to finish whenever that program does.
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Ran::TimedOut;
            }
        }
    };
    // It has finished, so its output is normally all there at once. But a
    // program it left running in the background (osascript, `open` and
    // PowerShell can all start one) may hold the pipe open for ever, so
    // wait only until the time limit, or DRAIN_LIMIT at least, so a busy
    // computer that's slow to run the helper thread doesn't lose the
    // answer. If the output doesn't come, it counts as empty: whether the
    // program succeeded is still known.
    let wait = deadline
        .saturating_duration_since(std::time::Instant::now())
        .max(DRAIN_LIMIT);
    let out = output
        .and_then(|o| o.recv_timeout(wait).ok())
        .map(|buf| String::from_utf8_lossy(&buf).into_owned())
        .unwrap_or_default();
    Ran::Finished {
        ok: status.success(),
        out,
    }
}

/// Run a system tool by name (arguments as a list, no shell) and say
/// whether it succeeded, with TOOL_LIMIT. Too slow counts as failed.
fn run_ok_for(tool: &str, args: &[&str]) -> bool {
    let mut cmd = std::process::Command::new(system_tool(tool));
    cmd.args(args);
    matches!(run_limited(cmd, TOOL_LIMIT), Ran::Finished { ok: true, .. })
}

/// The message for a program that was stopped for taking too long.
fn timed_out(program: &str, limit: Duration) -> String {
    format!(
        "{program} didn't answer within {} seconds (timed out).",
        limit.as_secs()
    )
}

/// What happened, for a message to the user.
#[derive(Debug, PartialEq, Eq)]
pub enum Focused {
    /// The exact tab or pane is now in front.
    Tab,
    /// The app is in front, but we couldn't pick the tab.
    App(String),
    /// The session's tmux pane was selected (the main job), but its
    /// window couldn't be brought forward; the text says why.
    Partial(String),
}

/// The exit code for `flockbar focus`: 0 when something was done (even if
/// only the tmux pane was selected), 1 when nothing was.
pub fn exit_code(result: &Result<Focused, String>) -> i32 {
    match result {
        Ok(_) => 0,
        Err(_) => 1,
    }
}

/// A notification for when jumping to `s` failed or only partly worked:
/// ("Couldn't jump to <session>", why), cleaned of control characters
/// because both include outside text. None when it simply worked.
pub fn problem_note(s: &Session, result: &Result<Focused, String>) -> Option<(String, String)> {
    let why = match result {
        Ok(Focused::Partial(why)) | Err(why) => why,
        Ok(_) => return None,
    };
    let who = if s.name.is_empty() {
        format!("{} in {}", s.agent_name, s.project)
    } else {
        s.name.clone()
    };
    let clean = |t: &str| crate::text::safe_text(t).into_owned();
    Some((clean(&format!("Couldn't jump to {who}")), clean(why)))
}

/// Bring session `s` to the front. Returns whether we reached the exact
/// tab, or only the app, or an error message to show the person.
pub fn focus(s: &Session) -> Result<Focused, String> {
    // A session inside a container runs in Docker's own virtual machine,
    // not in any app here, so there's nothing to bring forward.
    if let Some(name) = &s.host.container {
        return Err(format!(
            "This session is inside the Docker container \"{name}\"; \
             open it with: docker exec -it {name} sh"
        ));
    }
    let mut s = s.clone();
    // tmux first: choose the pane, so whichever terminal shows that tmux
    // session is already on the right one when it comes forward. A target
    // that doesn't pass the check is skipped (never passed on), and the
    // rest of the jump still happens.
    // If tmux couldn't select the pane (say the session has just closed),
    // the tmux step counts as not done.
    let selected = s
        .host
        .tmux_target
        .as_deref()
        .and_then(TmuxTarget::parse)
        .is_some_and(|t| tmux_select(&t, &mut s));
    if !selected {
        s.host.tmux_target = None;
    }
    match platform_focus(&s) {
        // The pane is chosen, which was the main job; say why the window
        // didn't come forward without calling the whole thing a failure.
        Err(why) if s.host.tmux_target.is_some() => Ok(Focused::Partial(why)),
        result => result,
    }
}

/// Select tmux target `t`, and point a terminal that shows tmux at it.
///
/// tmux's server runs apart from any terminal, so a session inside tmux
/// doesn't know which app it's in. The terminal that does is the one
/// running a tmux *client*: if we find one, the session's app details are
/// filled in from that client, so the right app (and, in iTerm and
/// Terminal, the right tab) comes forward afterwards.
///
/// Returns whether the window and pane were selected.
fn tmux_select(t: &TmuxTarget, s: &mut Session) -> bool {
    if !run_ok_for("tmux", &["select-window", "-t", &t.window])
        || !run_ok_for("tmux", &["select-pane", "-t", &t.pane])
    {
        return false;
    }
    let listed = run_for("tmux", &["list-clients", "-F", CLIENT_FORMAT], TOOL_LIMIT);
    let clients = parse_tmux_clients(&listed.unwrap_or_default());
    let Some((client, switch)) = choose_client(&clients, &t.name) else {
        return true;
    };
    // No terminal is showing this tmux session: switch the one used most
    // recently to it. `-c` names that client, because when the menu bar
    // app runs this there's no "current" client to default to. If that
    // fails, no terminal shows the pane, so don't take the app from it.
    if switch
        && !run_ok_for(
            "tmux",
            &["switch-client", "-c", &client.tty, "-t", &t.session],
        )
    {
        return true;
    }
    if s.host.app_pid.is_none() {
        let procs = crate::procs::read_process_table();
        if let Some(app) = host_of_client(client.pid, &procs) {
            s.host.label = format!("{} / {}", app.label, s.host.label);
            s.host.app_pid = app.app_pid;
            s.host.app_exe = app.app_exe;
            // The client's terminal is the one the app knows about.
            s.tty = client.tty.strip_prefix("/dev/").map(str::to_string);
        }
    }
    true
}

/// The app hosting tmux client `pid`, if we can name it.
fn host_of_client(pid: u32, procs: &[Proc]) -> Option<host::Host> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let client = by_pid.get(&pid)?;
    let h = host::find_host(client, &by_pid, &HashMap::new());
    h.app_pid.is_some().then_some(h)
}

/// What we ask `tmux list-clients` for, one client per line. The session
/// name goes last because it's the only part that may contain spaces.
const CLIENT_FORMAT: &str = "#{client_activity} #{client_pid} #{client_tty} #{client_session}";

/// A tmux pane address split into the forms tmux's commands want. The
/// forms passed to tmux start with "=", which makes tmux match the session
/// name exactly ("work" never picks "workshop"). It's added after the
/// check, by us.
#[derive(Debug, PartialEq, Eq)]
pub struct TmuxTarget {
    /// "work", for comparing with what tmux reports (never passed on).
    pub name: String,
    /// "=work"
    pub session: String,
    /// "=work:1"
    pub window: String,
    /// "=work:1.0"
    pub pane: String,
}

/// The longest tmux target we accept.
const MAX_TARGET: usize = 100;

impl TmuxTarget {
    /// Check and split a target such as "work:1.0" (session, window
    /// number, pane number, the way host::tmux_panes records it).
    ///
    /// This is outside text (you choose tmux session names), and it's
    /// passed to tmux, so only a strict shape is accepted: letters,
    /// digits, `_` and `-` in the name (tmux itself doesn't allow `:` or
    /// `.` in one), not starting with `-` (which tmux would read as an
    /// option), and digits for the window and pane. Anything else gives
    /// None, and the tmux step is skipped.
    pub fn parse(target: &str) -> Option<TmuxTarget> {
        if target.is_empty() || target.len() > MAX_TARGET {
            return None;
        }
        let (session, rest) = target.split_once(':')?;
        let (window, pane) = rest.split_once('.')?;
        let name_ok = !session.is_empty()
            && !session.starts_with('-')
            && session
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        let digits = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
        (name_ok && digits(window) && digits(pane)).then(|| TmuxTarget {
            name: session.to_string(),
            session: format!("={session}"),
            window: format!("={session}:{window}"),
            pane: format!("={target}"),
        })
    }
}

/// One terminal attached to tmux, from `tmux list-clients`.
#[derive(Debug, PartialEq, Eq)]
pub struct TmuxClient {
    /// When it was last used (seconds since 1970).
    pub activity: u64,
    /// The tmux client program's process id.
    pub pid: u32,
    /// Its terminal, e.g. "/dev/pts/3" or "/dev/ttys004".
    pub tty: String,
    /// The tmux session it's showing. Only compared, never passed on.
    pub session: String,
}

/// Read `tmux list-clients -F CLIENT_FORMAT`. Lines that don't fit are
/// skipped. The terminal is passed back to tmux, so it must look like a
/// device path: "/dev/" then letters, digits, `/`, `_`, `.` or `-`, with
/// no "..".
pub fn parse_tmux_clients(out: &str) -> Vec<TmuxClient> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, ' ');
            let activity = parts.next()?.parse().ok()?;
            let pid: u32 = parts.next()?.parse().ok()?;
            let tty = parts.next()?;
            let session = parts.next().unwrap_or("");
            let tty_ok = tty.len() <= 64
                && tty.starts_with("/dev/")
                && !tty.contains("..")
                && tty
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/_.-".contains(c));
            (pid > 1 && tty_ok).then(|| TmuxClient {
                activity,
                pid,
                tty: tty.to_string(),
                session: session.to_string(),
            })
        })
        .collect()
}

/// Which tmux client to use for `session`, and whether it needs switching
/// to it. A terminal already showing that session is left as it is (the
/// most recently used one, if several are); otherwise the most recently
/// used terminal is switched over. None when no terminal shows tmux.
pub fn choose_client<'a>(
    clients: &'a [TmuxClient],
    session: &str,
) -> Option<(&'a TmuxClient, bool)> {
    let newest = |want: &dyn Fn(&TmuxClient) -> bool| {
        clients
            .iter()
            .filter(|c| want(c))
            .max_by_key(|c| c.activity)
    };
    if let Some(c) = newest(&|c| c.session == session) {
        return Some((c, false));
    }
    newest(&|_| true).map(|c| (c, true))
}

/// What kind of Linux desktop flockbar is running in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    /// X11: any app may bring a window forward.
    X11,
    /// Wayland: only the desktop itself decides which window is in front.
    Wayland,
    /// No desktop at all, for example over SSH or on a text console.
    None,
}

impl Display {
    /// Work it out from the environment variables `XDG_SESSION_TYPE`,
    /// `WAYLAND_DISPLAY` and `DISPLAY` ("" when unset). Wayland is checked
    /// first because its X11 compatibility layer also sets DISPLAY, and a
    /// window tool talking to that layer can't raise Wayland windows.
    pub fn from_env(session_type: &str, wayland_display: &str, display: &str) -> Display {
        if session_type.eq_ignore_ascii_case("wayland") || !wayland_display.is_empty() {
            Display::Wayland
        } else if !display.is_empty() {
            Display::X11
        } else {
            Display::None
        }
    }

    /// This computer's desktop, read from the environment.
    pub fn current() -> Display {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        Display::from_env(
            &var("XDG_SESSION_TYPE"),
            &var("WAYLAND_DISPLAY"),
            &var("DISPLAY"),
        )
    }

    /// A short name for messages and `flockbar doctor`.
    pub fn name(self) -> &'static str {
        match self {
            Display::X11 => "X11",
            Display::Wayland => "Wayland",
            Display::None => "no desktop",
        }
    }
}

/// What jumping can use on a Linux desktop: the display kind and whether a
/// window tool (`wmctrl` or `xdotool`) is installed. A parameter of
/// `likely` so the tests can try every combination on any computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desktop {
    pub display: Display,
    pub window_tool: bool,
}

impl Desktop {
    /// This computer's desktop and tools.
    pub fn current() -> Desktop {
        Desktop {
            display: Display::current(),
            window_tool: crate::procs::find_tool("wmctrl").is_some()
                || crate::procs::find_tool("xdotool").is_some(),
        }
    }
}

/// Shown when no window tool is installed on an X11 desktop.
pub const INSTALL_WMCTRL: &str = "Install wmctrl to jump to sessions (sudo apt install wmctrl).";

/// Shown on Wayland, where no app may bring another app's window forward.
pub const WAYLAND_NOTE: &str = "Wayland doesn't let one app bring another app's window to the \
     front (that's on purpose, for safety), so switch to the terminal yourself. Running your \
     sessions inside tmux lets Flockbar at least pick the right pane.";

/// One window from `wmctrl -lp`.
#[derive(Debug, PartialEq, Eq)]
pub struct Window {
    /// The X11 window id.
    pub id: u32,
    /// The process that owns it (0 when the window doesn't say).
    pub pid: u32,
}

/// Read `wmctrl -lp`, one window per line:
/// `0x03a00007  0 12345  hostname  Window title`
/// (id in hex, desktop number, owner's pid, machine, then the title, which
/// may contain spaces and is ignored). Lines that don't fit are skipped,
/// and so are windows on every desktop at once (desktop -1): those are
/// panels and the desktop's own shell (plasmashell, say), and walking up
/// to a terminal's parents must never bring one of them forward.
pub fn parse_wmctrl(out: &str) -> Vec<Window> {
    out.lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let hex = f.next()?.strip_prefix("0x")?;
            if hex.is_empty() || hex.len() > 8 {
                return None;
            }
            let id = u32::from_str_radix(hex, 16).ok()?;
            let desktop: i64 = f.next()?.parse().ok()?;
            if desktop == -1 {
                return None;
            }
            let pid = f.next()?.parse().ok()?;
            f.next()?; // the machine's name
            Some(Window { id, pid })
        })
        .collect()
}

/// Read `xdotool search --pid`: decimal window ids, one per line.
pub fn parse_xdotool(out: &str) -> Vec<u32> {
    out.lines().filter_map(|l| l.trim().parse().ok()).collect()
}

/// The window to bring forward: the first one owned by the first process
/// in `pids` that owns any (they're in order of preference: the app
/// itself, then its parents).
pub fn choose_window(windows: &[Window], pids: &[u32]) -> Option<u32> {
    pids.iter()
        .find_map(|pid| windows.iter().find(|w| w.pid == *pid && *pid > 1))
        .map(|w| w.id)
}

/// `pid` and up to `extra` of its parents, nearest first, stopping at the
/// system's starter (pid 1) and never including flockbar itself. Some
/// terminals' windows belong to a parent of the program we recognise
/// (Ptyxis's agent runs under Ptyxis), so those are tried too.
pub fn window_owners(pid: u32, procs: &[Proc], extra: usize, me: u32) -> Vec<u32> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut out = Vec::new();
    let mut cur = Some(pid);
    while let Some(p) = cur {
        if p <= 1 || p == me || out.contains(&p) || out.len() > extra {
            break;
        }
        out.push(p);
        cur = by_pid.get(&p).map(|q| q.ppid);
    }
    out
}

/// How well jumping to a session is likely to work, without trying it.
/// Used by `flockbar doctor`.
#[derive(Debug, PartialEq, Eq)]
pub enum Likely {
    /// The exact tab or pane should come to the front.
    ExactTab,
    /// The app should come to the front, but not a particular tab.
    AppOnly,
    /// Jumping won't work for this session.
    NotSupported,
}

/// Predict what `focus` would manage for session `s` on system `os`
/// (`std::env::consts::OS`: "macos", "windows", "linux", ...), with a short
/// reason. On Linux it also depends on `desktop`. It follows the same
/// choices as `focus` and `platform_focus` below, so keep the two in step.
/// The system is a parameter so the tests can check every system's answer
/// on any computer.
pub fn likely(s: &Session, os: &str, desktop: Desktop) -> (Likely, &'static str) {
    use Likely::*;
    if s.host.container.is_some() {
        return (NotSupported, "it runs inside a Docker container");
    }
    let tmux = s
        .host
        .tmux_target
        .as_deref()
        .and_then(TmuxTarget::parse)
        .is_some();
    match os {
        "macos" => {
            let app = s.host.label.split(" / ").next().unwrap_or("");
            match app {
                "iTerm" | "Terminal" if s.tty.is_some() => {
                    (ExactTab, "found by its terminal (tty)")
                }
                "Ghostty" if !s.name.is_empty() => (
                    ExactTab,
                    "found by its tab title, if one tab clearly matches the name",
                ),
                _ if s
                    .host
                    .app_exe
                    .as_deref()
                    .and_then(crate::host::app_bundle_path)
                    .is_some() =>
                {
                    if tmux {
                        (
                            AppOnly,
                            "selects the tmux pane, then brings the app forward",
                        )
                    } else {
                        (AppOnly, "this app can't be asked for a particular tab")
                    }
                }
                _ if tmux => (
                    AppOnly,
                    "selects the tmux pane, then brings forward the terminal showing tmux",
                ),
                _ => (NotSupported, "couldn't find which app it's in"),
            }
        }
        "windows" if s.host.app_pid.is_some() => (AppOnly, "brings the app's window forward"),
        "windows" => (NotSupported, "couldn't find which app it's in"),
        "linux" => match desktop.display {
            Display::Wayland if tmux => (
                AppOnly,
                "selects the tmux pane; Wayland doesn't let apps bring other windows forward",
            ),
            Display::Wayland => (
                NotSupported,
                "Wayland doesn't let apps bring other windows forward",
            ),
            Display::None if tmux => (ExactTab, "selects its tmux pane"),
            Display::None => (NotSupported, "no desktop here; use tmux to jump over SSH"),
            // `focus` still selects the pane, and reports the missing
            // tool as a partial success (Focused::Partial).
            Display::X11 if !desktop.window_tool && tmux => (
                AppOnly,
                "selects the tmux pane; install wmctrl to bring its window forward \
                 (sudo apt install wmctrl)",
            ),
            Display::X11 if !desktop.window_tool => {
                (NotSupported, "install wmctrl (sudo apt install wmctrl)")
            }
            Display::X11 if tmux => (
                ExactTab,
                "selects the tmux pane, then brings the terminal's window forward",
            ),
            Display::X11 if s.host.app_pid.is_some() => {
                (AppOnly, "brings the terminal's window forward")
            }
            Display::X11 => (NotSupported, "couldn't find which app it's in"),
        },
        _ => (NotSupported, "jumping isn't supported on this system yet"),
    }
}

#[cfg(target_os = "macos")]
fn platform_focus(s: &Session) -> Result<Focused, String> {
    let app = s.host.label.split(" / ").next().unwrap_or("");
    let tty = s.tty.as_deref().map(|t| format!("/dev/{t}"));

    // Each script receives the tty or name as an argument (argv), never
    // pasted into the script text, so odd names can't break it.
    let exact_tab = match (app, &tty) {
        ("iTerm", Some(tty)) => osascript(ITERM, &[tty])?.trim() == "tab",
        ("Terminal", Some(tty)) => osascript(TERMINAL, &[tty])?.trim() == "tab",
        ("Ghostty", _) if !s.name.is_empty() => ghostty_tab(&s.name)?,
        _ => false,
    };
    if exact_tab {
        return Ok(Focused::Tab);
    }

    // Fallback: bring the whole app forward. `open -a` needs no special
    // permission.
    let bundle = s
        .host
        .app_exe
        .as_deref()
        .and_then(host::app_bundle_path)
        .ok_or_else(|| format!("Couldn't find the app for this session ({}).", s.host.label))?;
    let mut open = std::process::Command::new(system_tool("open"));
    open.args(["-a", &bundle]);
    match run_limited(open, TOOL_LIMIT) {
        Ran::Finished { ok: true, .. } => Ok(Focused::App(app.to_string())),
        Ran::TimedOut => Err(timed_out("open", TOOL_LIMIT)),
        _ => Err(format!("Couldn't bring {app} to the front.")),
    }
}

/// Ghostty: pick the tab for session `name` from the tabs' titles (in
/// Rust, see `ghostty_title`), then focus the one tab with that title.
/// Whether it did.
#[cfg(target_os = "macos")]
fn ghostty_tab(name: &str) -> Result<bool, String> {
    let listed = osascript(GHOSTTY_TITLES, &[])?;
    let titles: Vec<&str> = listed
        .strip_suffix('\n')
        .unwrap_or(&listed)
        .lines()
        .collect();
    match ghostty_title(&titles, name) {
        Some(title) => Ok(osascript(GHOSTTY_FOCUS, &[title])?.trim() == "tab"),
        None => Ok(false),
    }
}

/// Run an AppleScript with arguments and return what it printed (as it
/// printed it), "" if it failed, or an error if it couldn't run in time.
#[cfg(target_os = "macos")]
fn osascript(script: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = std::process::Command::new(system_tool("osascript"));
    cmd.arg("-e").arg(script).args(args);
    match run_limited(cmd, OSASCRIPT_LIMIT) {
        Ran::Finished { ok: true, out } => Ok(out),
        // Most often: permission to control the app was declined. Fall
        // back to bringing the app forward rather than failing outright.
        Ran::Finished { ok: false, .. } => Ok(String::new()),
        Ran::TimedOut => Err(timed_out("AppleScript (osascript)", OSASCRIPT_LIMIT)),
        Ran::NotStarted(e) => Err(format!("Couldn't run osascript: {e}")),
    }
}

#[cfg(target_os = "macos")]
const ITERM: &str = r#"
on run argv
    set want to item 1 of argv
    tell application "iTerm"
        repeat with w in windows
            repeat with t in tabs of w
                repeat with s in sessions of t
                    if tty of s is want then
                        select w
                        select t
                        select s
                        activate
                        return "tab"
                    end if
                end repeat
            end repeat
        end repeat
    end tell
    return "none"
end run
"#;

#[cfg(target_os = "macos")]
const TERMINAL: &str = r#"
on run argv
    set want to item 1 of argv
    tell application "Terminal"
        repeat with w in windows
            repeat with t in tabs of w
                if tty of t is want then
                    set selected of t to true
                    set index of w to 1
                    activate
                    return "tab"
                end if
            end repeat
        end repeat
    end tell
    return "none"
end run
"#;

/// A Ghostty tab title without the status symbol Claude Code puts in
/// front ("✳ Fix tests" -> "Fix tests"): one character that isn't a letter
/// or digit, then a space. Other titles are returned as they are.
pub fn strip_status(title: &str) -> &str {
    let mut chars = title.chars();
    match (chars.next(), chars.next()) {
        (Some(c), Some(' ')) if !c.is_alphanumeric() => chars.as_str(),
        _ => title,
    }
}

/// Which of Ghostty's tab titles is session `name`'s, if one clearly is.
/// A title that is the name exactly (after `strip_status`) wins. Only if
/// none is does a title that ends with " name" count (some shells add the
/// folder or command in front), and then only if exactly one does, so a
/// session called "tests" never jumps to a tab titled "Fix tests" when a
/// "tests" tab exists, or picks between two lookalikes. Two tabs with the
/// same exact title: none (we can't tell them apart).
pub fn ghostty_title<'a>(titles: &[&'a str], name: &str) -> Option<&'a str> {
    if name.is_empty() {
        return None;
    }
    let only = |found: Vec<&'a str>| (found.len() == 1).then(|| found[0]);
    let exact: Vec<&str> = titles
        .iter()
        .copied()
        .filter(|t| *t == name || strip_status(t) == name)
        .collect();
    if !exact.is_empty() {
        return only(exact);
    }
    let suffix = format!(" {name}");
    only(
        titles
            .iter()
            .copied()
            .filter(|t| t.ends_with(&suffix))
            .collect(),
    )
}

/// Every Ghostty tab's title, one per line, for `ghostty_title`.
#[cfg(target_os = "macos")]
const GHOSTTY_TITLES: &str = r#"
on run argv
    set out to ""
    tell application "Ghostty"
        repeat with t in terminals
            set out to out & (name of t) & linefeed
        end repeat
    end tell
    return out
end run
"#;

/// Focus the Ghostty tab titled exactly item 1 of argv (case and all),
/// but only if exactly one has that title, so a tab renamed in between
/// is never mistaken for it.
#[cfg(target_os = "macos")]
const GHOSTTY_FOCUS: &str = r#"
on run argv
    set want to item 1 of argv
    tell application "Ghostty"
        set found to {}
        considering case
            repeat with t in terminals
                if (name of t) is want then set end of found to t
            end repeat
        end considering
        if (count of found) is 1 then
            focus (item 1 of found)
            activate
            return "tab"
        end if
    end tell
    return "none"
end run
"#;

#[cfg(windows)]
fn platform_focus(s: &Session) -> Result<Focused, String> {
    let pid = s
        .host
        .app_pid
        .ok_or_else(|| format!("Couldn't find the app for this session ({}).", s.host.label))?;
    // WScript.Shell's AppActivate brings a process's main window forward.
    // The pid goes in through an environment variable, not the script text.
    use std::os::windows::process::CommandExt;
    // No console window flashing up when this runs from the tray app.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(system_tool("powershell.exe"));
    cmd.creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "if ((New-Object -ComObject WScript.Shell).AppActivate([int]$env:CS_PID)) { 'ok' }",
        ])
        .env("CS_PID", pid.to_string());
    match run_limited(cmd, TOOL_LIMIT) {
        Ran::Finished { out, .. } if out.trim() == "ok" => Ok(Focused::App(s.host.label.clone())),
        Ran::TimedOut => Err(timed_out("PowerShell", TOOL_LIMIT)),
        Ran::NotStarted(e) => Err(format!("Couldn't run PowerShell: {e}")),
        Ran::Finished { .. } => Err(format!(
            "Windows didn't let {} come to the front.",
            s.host.label
        )),
    }
}

#[cfg(target_os = "linux")]
fn platform_focus(s: &Session) -> Result<Focused, String> {
    // `focus` only leaves the tmux target in place if it passed the check
    // and the tmux step ran.
    let in_tmux = s.host.tmux_target.is_some();
    match Display::current() {
        // Over SSH or on a console, choosing the pane is all there is to
        // do: the terminal showing tmux now shows it.
        Display::None if in_tmux => Ok(Focused::Tab),
        Display::None => Err(
            "There's no desktop here (DISPLAY isn't set), so there's no window to bring \
             forward. Run your sessions inside tmux to jump to them over SSH."
                .into(),
        ),
        // `focus` reports this as Focused::Partial: the pane is chosen.
        Display::Wayland if in_tmux => Err(
            "Wayland doesn't let one app bring another app's window to the front, \
             so switch to that terminal yourself."
                .into(),
        ),
        Display::Wayland => Err(WAYLAND_NOTE.into()),
        Display::X11 => x11_focus(s, in_tmux),
    }
}

/// Bring the session's terminal window forward on X11 with wmctrl, or
/// xdotool if wmctrl isn't installed or found nothing.
#[cfg(target_os = "linux")]
fn x11_focus(s: &Session, in_tmux: bool) -> Result<Focused, String> {
    use crate::procs::find_tool;
    let wmctrl = find_tool("wmctrl");
    let xdotool = find_tool("xdotool");
    if wmctrl.is_none() && xdotool.is_none() {
        return Err(INSTALL_WMCTRL.into());
    }
    let app = s.host.label.split(" / ").next().unwrap_or("").to_string();
    let pid = s
        .host
        .app_pid
        .ok_or_else(|| format!("Couldn't find the app for this session ({}).", s.host.label))?;
    let procs = crate::procs::read_process_table();
    let pids = window_owners(pid, &procs, 2, std::process::id());
    let done = if in_tmux {
        Focused::Tab
    } else {
        Focused::App(app.clone())
    };

    // Set if a tool took too long; that's then the message shown.
    let mut slow = None;
    if let Some(tool) = &wmctrl {
        let listed = tool_output(tool.as_str(), &["-lp"], &mut slow);
        let windows = parse_wmctrl(&listed.unwrap_or_default());
        if let Some(id) = choose_window(&windows, &pids) {
            // The id is written out again from the number we read, never
            // passed on as the text wmctrl printed.
            let id = format!("0x{id:08x}");
            if tool_output(tool.as_str(), &["-ia", &id], &mut slow).is_some() {
                return Ok(done);
            }
        }
    }
    if let Some(tool) = &xdotool {
        for p in &pids {
            // Any tool timing out (wmctrl included) most likely means the X
            // server itself is stuck, so don't keep waiting on xdotool too.
            if slow.is_some() {
                break;
            }
            let found = tool_output(
                tool.as_str(),
                &["search", "--onlyvisible", "--pid", &p.to_string()],
                &mut slow,
            );
            if let Some(id) = parse_xdotool(&found.unwrap_or_default()).into_iter().next() {
                let id = id.to_string();
                if tool_output(tool.as_str(), &["windowactivate", &id], &mut slow).is_some() {
                    return Ok(done);
                }
            }
        }
    }
    Err(slow.unwrap_or_else(|| format!("Couldn't find a window for {app} to bring forward.")))
}

/// Run window tool `tool` (a full path from `find_tool`) with fixed
/// arguments, no shell, within TOOL_LIMIT, and return what it printed if
/// it succeeded. If it was too slow, that's noted in `slow`, so the
/// person is told it timed out rather than that no window was found.
#[cfg(target_os = "linux")]
fn tool_output(tool: &str, args: &[&str], slow: &mut Option<String>) -> Option<String> {
    let mut cmd = std::process::Command::new(tool);
    cmd.args(args);
    match run_limited(cmd, TOOL_LIMIT) {
        Ran::Finished { ok: true, out } => Some(out),
        Ran::TimedOut => {
            let name = tool.rsplit('/').next().unwrap_or(tool);
            slow.get_or_insert_with(|| timed_out(name, TOOL_LIMIT));
            None
        }
        _ => None,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn platform_focus(_s: &Session) -> Result<Focused, String> {
    Err("Jumping to a session's window isn't supported on this system yet.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::procs::fake;

    /// An X11 desktop with wmctrl installed.
    const X11: Desktop = Desktop {
        display: Display::X11,
        window_tool: true,
    };

    /// A session in `label`, with an app path when `exe` is given.
    fn session(label: &str, exe: Option<&str>, tty: Option<&str>, name: &str) -> Session {
        Session {
            pid: 1,
            parent_pid: None,
            agent: "claude".into(),
            agent_name: "Claude Code".into(),
            app: label.into(),
            tty: tty.map(str::to_string),
            status: "?".into(),
            name: name.into(),
            cwd: String::new(),
            project: String::new(),
            project_dir: String::new(),
            uptime_secs: 0,
            version: String::new(),
            kind: String::new(),
            entrypoint: String::new(),
            session_id: String::new(),
            usage: Default::default(),
            host: Host {
                label: label.into(),
                app_pid: exe.map(|_| 10),
                app_exe: exe.map(str::to_string),
                ..Default::default()
            },
        }
    }

    #[test]
    fn predicts_jumping_on_macos() {
        let iterm = session(
            "iTerm",
            Some("/Applications/iTerm.app/Contents/MacOS/iTerm2"),
            Some("ttys004"),
            "",
        );
        assert_eq!(likely(&iterm, "macos", X11).0, Likely::ExactTab);

        let ghostty = "/Applications/Ghostty.app/Contents/MacOS/ghostty";
        let named = session("Ghostty", Some(ghostty), Some("ttys001"), "Fix tests");
        assert_eq!(likely(&named, "macos", X11).0, Likely::ExactTab);
        let unnamed = session("Ghostty", Some(ghostty), Some("ttys001"), "");
        assert_eq!(likely(&unnamed, "macos", X11).0, Likely::AppOnly);

        let code = session(
            "Visual Studio Code",
            Some("/Applications/Visual Studio Code.app/Contents/MacOS/Electron"),
            Some("ttys002"),
            "",
        );
        assert_eq!(likely(&code, "macos", X11).0, Likely::AppOnly);

        let unknown = session("unknown", None, None, "");
        assert_eq!(likely(&unknown, "macos", X11).0, Likely::NotSupported);
    }

    #[test]
    fn predicts_jumping_elsewhere() {
        let wt = session(
            "Windows Terminal",
            Some(r"C:\x\WindowsTerminal.exe"),
            None,
            "",
        );
        assert_eq!(likely(&wt, "windows", X11).0, Likely::AppOnly);
        assert_eq!(
            likely(&session("unknown", None, None, ""), "windows", X11).0,
            Likely::NotSupported
        );

        let mut boxed = session("Docker: agent-box", None, None, "");
        boxed.host.container = Some("agent-box".into());
        assert_eq!(likely(&boxed, "macos", X11).0, Likely::NotSupported);
    }

    #[test]
    fn predicts_jumping_on_linux() {
        let desk = |display, window_tool| Desktop {
            display,
            window_tool,
        };
        let konsole = session("Konsole", Some("/usr/bin/konsole"), Some("pts/1"), "");
        assert_eq!(likely(&konsole, "linux", X11).0, Likely::AppOnly);
        let no_tool = desk(Display::X11, false);
        assert_eq!(likely(&konsole, "linux", no_tool).0, Likely::NotSupported);
        assert!(likely(&konsole, "linux", no_tool).1.contains("wmctrl"));
        let wayland = desk(Display::Wayland, true);
        assert_eq!(likely(&konsole, "linux", wayland).0, Likely::NotSupported);
        let ssh = desk(Display::None, false);
        assert_eq!(likely(&konsole, "linux", ssh).0, Likely::NotSupported);

        let mut tmux = session("tmux work:1.0", None, Some("pts/4"), "");
        tmux.host.tmux_target = Some("work:1.0".into());
        assert_eq!(likely(&tmux, "linux", ssh).0, Likely::ExactTab);
        assert_eq!(likely(&tmux, "linux", X11).0, Likely::ExactTab);
        assert_eq!(likely(&tmux, "linux", wayland).0, Likely::AppOnly);
        // No window tool: `focus` still selects the pane (Focused::Partial,
        // a success), so this isn't "not supported".
        let (got, why) = likely(&tmux, "linux", no_tool);
        assert_eq!(got, Likely::AppOnly);
        assert!(why.contains("tmux pane") && why.contains("wmctrl"));
        // A target that fails the check counts as no tmux at all.
        tmux.host.tmux_target = Some("my work:1.0".into());
        assert_eq!(likely(&tmux, "linux", ssh).0, Likely::NotSupported);
    }

    #[test]
    fn ghostty_status_symbols_are_stripped() {
        assert_eq!(strip_status("✳ Fix tests"), "Fix tests");
        assert_eq!(strip_status("⠐ Fix tests"), "Fix tests");
        assert_eq!(strip_status("Fix tests"), "Fix tests");
        assert_eq!(strip_status("A tests"), "A tests");
        assert_eq!(strip_status("✳"), "✳");
        assert_eq!(strip_status(""), "");
    }

    #[test]
    fn ghostty_tabs_are_matched_exactly_first() {
        // An exact title beats one that only ends with the name.
        let titles = ["✳ Fix tests", "✳ tests", "~/code"];
        assert_eq!(ghostty_title(&titles, "tests"), Some("✳ tests"));
        assert_eq!(ghostty_title(&titles, "Fix tests"), Some("✳ Fix tests"));
        // Without the status symbol too.
        assert_eq!(
            ghostty_title(&["tests", "Fix tests"], "tests"),
            Some("tests")
        );
        // No exact title: one that ends with the name, if only one does.
        assert_eq!(
            ghostty_title(&["✳ Fix tests", "zsh"], "tests"),
            Some("✳ Fix tests")
        );
        assert_eq!(ghostty_title(&["Fix tests", "Run tests"], "tests"), None);
        // Two tabs with the same title can't be told apart.
        assert_eq!(
            ghostty_title(&["✳ tests", "⠐ tests", "Fix tests"], "tests"),
            None
        );
        // Nothing matching, no name, no tabs.
        assert_eq!(ghostty_title(&["zsh"], "tests"), None);
        assert_eq!(ghostty_title(&["✳ tests"], ""), None);
        assert_eq!(ghostty_title(&[], "tests"), None);
        // "ends with" means a whole word: "contests" isn't "tests".
        assert_eq!(ghostty_title(&["contests"], "tests"), None);
    }

    #[cfg(unix)]
    #[test]
    fn slow_programs_are_stopped() {
        let sh = || std::process::Command::new(system_tool("sh"));
        let mut quick = sh();
        quick.args(["-c", "echo hi"]);
        assert_eq!(
            run_limited(quick, Duration::from_secs(10)),
            Ran::Finished {
                ok: true,
                out: "hi\n".into()
            }
        );
        let mut fails = sh();
        fails.args(["-c", "exit 3"]);
        assert!(matches!(
            run_limited(fails, Duration::from_secs(10)),
            Ran::Finished { ok: false, .. }
        ));
        let started = std::time::Instant::now();
        let mut stuck = sh();
        stuck.args(["-c", "exec sleep 30"]);
        assert_eq!(
            run_limited(stuck, Duration::from_millis(200)),
            Ran::TimedOut
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        let missing = std::process::Command::new("");
        assert!(matches!(
            run_limited(missing, Duration::from_secs(1)),
            Ran::NotStarted(_)
        ));
        // A program that finishes but leaves one of its own running in the
        // background, holding the output open: the answer comes at the
        // time limit, not when the background program ends, and success
        // is still reported.
        let started = std::time::Instant::now();
        let mut leaves_one = sh();
        leaves_one.args(["-c", "sleep 30 & echo hi"]);
        assert!(matches!(
            run_limited(leaves_one, Duration::from_secs(1)),
            Ran::Finished { ok: true, .. }
        ));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        assert!(timed_out("tmux", TOOL_LIMIT).contains("timed out"));
    }

    #[test]
    fn outcomes_and_exit_codes() {
        assert_eq!(exit_code(&Ok(Focused::Tab)), 0);
        assert_eq!(exit_code(&Ok(Focused::App("kitty".into()))), 0);
        assert_eq!(exit_code(&Ok(Focused::Partial("Wayland".into()))), 0);
        assert_eq!(exit_code(&Err("nothing".into())), 1);
    }

    #[test]
    fn problem_notes() {
        let mut s = session("kitty", None, None, "Fix tests");
        assert_eq!(problem_note(&s, &Ok(Focused::Tab)), None);
        assert_eq!(problem_note(&s, &Ok(Focused::App("kitty".into()))), None);
        let (title, body) = problem_note(&s, &Err(INSTALL_WMCTRL.into())).unwrap();
        assert_eq!(title, "Couldn't jump to Fix tests");
        assert_eq!(body, INSTALL_WMCTRL);
        assert!(problem_note(&s, &Ok(Focused::Partial("why".into()))).is_some());
        // Outside text is cleaned; an unnamed session is named by tool.
        s.name = "evil\x1b]0;x\x07".into();
        let (title, _) = problem_note(&s, &Err("x".into())).unwrap();
        assert!(!title.contains('\x1b'));
        s.name.clear();
        s.project = "app".into();
        let (title, _) = problem_note(&s, &Err("x".into())).unwrap();
        assert_eq!(title, "Couldn't jump to Claude Code in app");
    }

    #[test]
    fn tmux_targets_are_checked() {
        assert_eq!(
            TmuxTarget::parse("work:1.0"),
            Some(TmuxTarget {
                name: "work".into(),
                session: "=work".into(),
                window: "=work:1".into(),
                pane: "=work:1.0".into(),
            })
        );
        assert!(TmuxTarget::parse("my_proj-2:12.3").is_some());
        for bad in [
            "",
            "work",
            "work:1",
            ":1.0",
            "-t:1.0",
            "work:a.0",
            "work:1.",
            "my work:1.0",
            "work;rm:1.0",
            "wörk:1.0",
            "work:1.0\n",
            "a.b:1.0",
        ] {
            assert_eq!(TmuxTarget::parse(bad), None, "{bad:?}");
        }
        let long = format!("{}:1.0", "a".repeat(MAX_TARGET));
        assert_eq!(TmuxTarget::parse(&long), None);
    }

    #[test]
    fn tmux_clients() {
        let out = "1700000100 4242 /dev/pts/3 work\n\
                   1700000200 4343 /dev/ttys004 other session\n\
                   bad line\n\
                   1700000300 4444 /dev/../etc/x work\n\
                   1700000400 1 /dev/pts/9 work\n";
        let clients = parse_tmux_clients(out);
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[1].session, "other session");
        assert_eq!(clients[1].tty, "/dev/ttys004");

        // A terminal already on that session is used as it is.
        let (c, switch) = choose_client(&clients, "work").unwrap();
        assert_eq!((c.pid, switch), (4242, false));
        // Otherwise the most recently used one is switched over.
        let (c, switch) = choose_client(&clients, "elsewhere").unwrap();
        assert_eq!((c.pid, switch), (4343, true));
        assert_eq!(choose_client(&[], "work"), None);
    }

    #[test]
    fn display_from_environment() {
        assert_eq!(Display::from_env("x11", "", ":0"), Display::X11);
        assert_eq!(Display::from_env("", "", ":0"), Display::X11);
        assert_eq!(Display::from_env("wayland", "", ":0"), Display::Wayland);
        assert_eq!(Display::from_env("", "wayland-0", ":0"), Display::Wayland);
        assert_eq!(Display::from_env("tty", "", ""), Display::None);
    }

    #[test]
    fn wmctrl_windows() {
        let out = "0x03a00007  0 4100   laptop Konsole: ~/code\n\
                   0x01e00003 -1 900    laptop Top panel\n\
                   0x04000001  1 0      N/A    No pid\n\
                   0x0400000g  1 77     laptop bad id\n\
                   0x123456789 1 77     laptop too long\n\
                   nonsense\n";
        let w = parse_wmctrl(out);
        assert_eq!(
            w,
            vec![
                Window {
                    id: 0x03a0_0007,
                    pid: 4100
                },
                Window {
                    id: 0x0400_0001,
                    pid: 0
                },
            ]
        );
        assert_eq!(choose_window(&w, &[4100]), Some(0x03a0_0007));
        // The app itself has no window; its parent does.
        assert_eq!(choose_window(&w, &[55, 4100]), Some(0x03a0_0007));
        // A panel on every desktop is never chosen.
        assert_eq!(choose_window(&w, &[900]), None);
        // Windows that don't name their owner never match.
        assert_eq!(choose_window(&w, &[0]), None);
        assert_eq!(choose_window(&w, &[1234]), None);
    }

    #[test]
    fn xdotool_windows() {
        assert_eq!(parse_xdotool("62914567\n\nabc\n12\n"), vec![62914567, 12]);
    }

    #[test]
    fn window_owner_chain() {
        let procs = [
            fake(50, 1, "/usr/bin/ptyxis", ""),
            fake(60, 50, "/usr/libexec/ptyxis-agent", ""),
            fake(70, 70, "/loop", ""),
        ];
        assert_eq!(window_owners(60, &procs, 2, 999), vec![60, 50]);
        assert_eq!(window_owners(60, &procs, 0, 999), vec![60]);
        // Never flockbar itself, never pid 1, and loops stop.
        assert_eq!(window_owners(60, &procs, 2, 50), vec![60]);
        assert_eq!(window_owners(1, &procs, 2, 999), Vec::<u32>::new());
        assert_eq!(window_owners(70, &procs, 5, 999), vec![70]);
    }

    #[test]
    fn host_found_through_tmux_client() {
        let procs = [
            fake(10, 1, "/usr/bin/kitty", ""),
            fake(11, 10, "bash", ""),
            fake(12, 11, "tmux", ""),
        ];
        let h = host_of_client(12, &procs).unwrap();
        assert_eq!((h.label.as_str(), h.app_pid), ("kitty", Some(10)));
        assert_eq!(host_of_client(99, &procs), None);
    }
}

/// Property tests for the parsers of other programs' output: any text at
/// all must never crash them, and whatever they accept is safe to pass on.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn wmctrl_parser_never_panics(out in any::<String>()) {
            let _ = parse_wmctrl(&out);
        }

        #[test]
        fn wmctrl_lines_read_back(
            rows in prop::collection::vec((any::<u32>(), 0i64..10, any::<u32>(), "[a-z]{1,8}", "[ -~]{0,20}"), 0..10)
        ) {
            let out: String = rows
                .iter()
                .map(|(id, desk, pid, host, title)| format!("0x{id:08x} {desk} {pid} {host} {title}\n"))
                .collect();
            let got = parse_wmctrl(&out);
            prop_assert_eq!(got.len(), rows.len());
            for (w, row) in got.iter().zip(&rows) {
                prop_assert_eq!(w.id, row.0);
                prop_assert_eq!(w.pid, row.2);
            }
        }

        #[test]
        fn xdotool_parser_never_panics(out in any::<String>()) {
            let _ = parse_xdotool(&out);
        }

        #[test]
        fn accepted_tmux_clients_have_safe_ttys(out in any::<String>()) {
            for c in parse_tmux_clients(&out) {
                prop_assert!(c.tty.starts_with("/dev/"));
                prop_assert!(!c.tty.contains(".."));
                prop_assert!(c.tty.chars().all(|ch| ch.is_ascii_alphanumeric() || "/_.-".contains(ch)));
                prop_assert!(c.pid > 1);
            }
        }

        #[test]
        fn accepted_tmux_targets_are_safe(t in any::<String>()) {
            if let Some(p) = TmuxTarget::parse(&t) {
                prop_assert!(!p.session.starts_with('-'));
                prop_assert!(t.len() <= MAX_TARGET);
                prop_assert!(t.chars().all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c)));
                prop_assert_eq!(p.pane, format!("={t}"));
                prop_assert!(!p.name.starts_with('-'));
            }
        }

        #[test]
        fn well_formed_tmux_targets_are_accepted(
            name in "[A-Za-z0-9_][A-Za-z0-9_-]{0,20}", w in 0u32..1000, p in 0u32..100
        ) {
            let t = format!("{name}:{w}.{p}");
            let parsed = TmuxTarget::parse(&t).unwrap();
            prop_assert_eq!(parsed.window, format!("={name}:{w}"));
            prop_assert_eq!(parsed.session, format!("={name}"));
            prop_assert_eq!(parsed.name, name);
        }
    }
}
