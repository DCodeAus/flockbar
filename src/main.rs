//! flockbar: list every AI coding session running on this machine.
//!
//! WHAT IT DOES
//!   Shows one row per running session of Claude Code (and other AI coding
//!   tools: Codex CLI, Gemini CLI, Copilot CLI, Cursor Agent, opencode,
//!   Aider, Mistral Vibe, Qwen Code, Amp, Crush), whichever app it lives in: Ghostty,
//!   iTerm, Terminal, the VS Code / Cursor terminal, the Claude desktop app,
//!   tmux, ssh, and so on. Each row shows its process id, the tool, the app,
//!   the terminal tab, whether it is busy, waiting for you or idle (Claude
//!   Code only), the
//!   CPU and memory it's using, how long it has run, its version, its
//!   folder and its name. Underneath: the whole machine (CPU, GPU, memory,
//!   battery, heat) and any local model servers that are running.
//!
//! WHAT YOU NEED FIRST
//!   macOS, Linux or Windows 10/11. Nothing else: it reads the process list,
//!   the small status files Claude Code keeps in ~/.claude/sessions
//!   (%USERPROFILE%\.claude\sessions on Windows), and the system's own
//!   readings. Nothing leaves your computer; the only connections are to
//!   local model servers that are already running, at 127.0.0.1. If Docker
//!   is installed and running, it also asks Docker which AI tools are
//!   running inside containers.
//!
//! HOW TO RUN IT
//!   flockbar               print the table once
//!   flockbar --watch       keep it on screen, refreshing (Ctrl+C stops)
//!   flockbar --json        the same data as JSON, for other tools
//!   flockbar --agent codex only one tool's sessions
//!   flockbar --folder .    only sessions working in this folder (or inside it)
//!   flockbar --by-project  group the table by project (git repository)
//!   flockbar focus <PID>   bring that session's window to the front (a
//!                          helper's PID jumps to the session that started it)
//!   flockbar doctor        a health report to paste into a bug report
//!                          (add --redact to hide session names and folders)
//!   flockbar today         today's busy and waiting times per session, from
//!                          the menu bar app's optional timeline (--json too)
//!   flockbar uninstall     remove flockbar from this computer
//!
//! WHAT IT ASKS
//!   Nothing. Apart from `focus` (which brings a window forward), it never
//!   changes, stops or talks to any session. `doctor` only looks.
//!
//! WHAT IT PRODUCES / WHAT NEXT
//!   The table on screen. Use `focus <PID>` to jump to a session, or the PID
//!   to stop a stuck one with `kill <pid>`.
//!
//! The finding-sessions code is shared with the menu bar app and lives in
//! src/lib.rs and the files it lists. This file is just the command line:
//! options, watch mode, and the uninstall command (uninstall.rs). The
//! doctor report lives in src/doctor.rs.

mod uninstall;

use clap::{Parser, Subcommand};
use flockbar::text::safe_text;
use flockbar::{agents, collect, doctor, focus, project, snapshot, table, usage, Refresher};
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The version shown by --version. Release builds are stamped with their
/// release number (the release workflow sets FLOCKBAR_VERSION, e.g.
/// "0.1.7"); a build from source shows the version in Cargo.toml.
const VERSION: &str = match option_env!("FLOCKBAR_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// List every Claude Code (and other AI coding tool) session running on this
/// machine, whichever terminal or app it lives in.
#[derive(Parser)]
#[command(
    version = VERSION,
    about,
    args_conflicts_with_subcommands = true,
    after_help = "\
Columns:
  PID      process id (use with `focus` to jump to it, or `kill` to stop it)
  AGENT    which tool: Claude Code, Codex CLI, Gemini CLI, Aider...
           (only shown when more than one kind of tool is running)
  APP      the app it runs in: Ghostty, iTerm, Terminal, VS Code, tmux, ssh...
  TTY      the terminal tab it's attached to, e.g. ttys004
  STATUS   busy = Claude is working
           waiting = Claude is stuck until you answer (a permission prompt)
           idle = Claude has finished its turn and it's your move
           (other tools don't report this, so they show ?)
  CPU      processor use of the session and everything it started
           (100% = one core fully busy, like Activity Monitor)
  MEM      memory in use by the session and everything it started
  UPTIME   how long the session has been open
  VERSION  Claude Code version
  FOLDER   the folder it's working in
  NAME     the session's title; a helper agent (a session another one
           started) is shown indented under the session that started it

The footer counts sessions (busy, waiting and idle count the ones you
started, not helpers) and shows the whole computer: CPU, GPU, memory,
battery and heat."
)]
struct Cli {
    /// Keep the table on screen and refresh it (Ctrl+C to stop)
    #[arg(short, long)]
    watch: bool,

    /// Seconds between refreshes in --watch mode (at least 0.5)
    #[arg(short = 'n', long, default_value_t = 2.0, value_name = "SECS")]
    interval: f64,

    /// Print JSON instead of a table
    ///
    /// Every session, helpers included, with its status passed on as
    /// reported. Not with --watch or --by-project.
    #[arg(short, long, conflicts_with = "watch")]
    json: bool,

    /// Don't use colour (also honours the NO_COLOR variable)
    #[arg(long)]
    no_color: bool,

    /// Only show one tool's sessions: claude, codex, gemini, copilot,
    /// cursor, opencode, aider, vibe, qwen, amp, crush
    #[arg(short, long, value_name = "TOOL", value_parser = parse_agent)]
    agent: Option<String>,

    /// Only show sessions working in this folder or a folder inside it
    ///
    /// For example `--folder .` for the one you're in. The footer then
    /// counts only those sessions. The folder must exist.
    #[arg(short, long, value_name = "DIR")]
    folder: Option<std::path::PathBuf>,

    /// Group sessions by project, with a heading per project
    ///
    /// A project is the git repository a session is working in (or its
    /// folder, outside a repository). Each heading counts that project's
    /// sessions, like the footer. Works with --watch.
    #[arg(short = 'p', long, conflicts_with = "json")]
    by_project: bool,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Bring a session's window to the front
    ///
    /// The exact tab in iTerm, Terminal and (when its title matches)
    /// Ghostty, the right pane in tmux, otherwise the app it runs in.
    Focus {
        /// The session's PID, from the first column of the table
        ///
        /// A helper agent's PID jumps to the session that started it.
        pid: u32,
    },
    /// Print a health report to paste into a bug report: what Flockbar can
    /// see on this computer, and why
    Doctor {
        /// Replace session names, folders, tmux session names and container
        /// names with placeholders
        #[arg(long)]
        redact: bool,
    },
    /// Today's busy and waiting times per session, from the optional timeline
    ///
    /// How long each session was busy, how long it waited for you (idle
    /// after a turn, or stuck at a prompt) and how many turns it took. This
    /// only reads: the menu bar / tray app records the timeline, once you
    /// tick Settings > Keep a timeline of agent activity.
    Today {
        /// Print JSON instead of a table
        #[arg(short, long)]
        json: bool,
    },
    /// Remove flockbar from this computer, and the tray app if it was
    /// installed beside it (Claude Code is not touched)
    Uninstall {
        /// Don't ask "are you sure?" first
        #[arg(short, long)]
        yes: bool,
    },
}

/// Check the --agent value is a tool we know, so a typo gets a helpful
/// message listing the real names instead of silently showing nothing.
fn parse_agent(s: &str) -> Result<String, String> {
    agents::by_id(s).map(|a| a.id.to_string()).ok_or_else(|| {
        let ids: Vec<&str> = agents::AGENTS.iter().map(|a| a.id).collect();
        format!("unknown tool '{s}'; choose one of: {}", ids.join(", "))
    })
}

fn main() {
    let cli = Cli::parse();

    match cli.command {
        Some(Cmd::Uninstall { yes }) => std::process::exit(uninstall::run(yes)),
        Some(Cmd::Focus { pid }) => std::process::exit(focus_pid(pid)),
        Some(Cmd::Today { json }) => std::process::exit(today(json)),
        Some(Cmd::Doctor { redact }) => {
            // Symbols and colour only on a terminal that shows them, and
            // never with NO_COLOR; piped into a bug report it's plain text.
            let fancy = std::env::var_os("NO_COLOR").is_none()
                && std::io::stdout().is_terminal()
                && ansi_ok();
            std::process::exit(doctor::run(VERSION, redact, fancy))
        }
        None => {}
    }
    let only = cli.agent.as_deref();
    let within = match cli.folder.as_deref().map(project::Within::new) {
        Some(Err(e)) => {
            eprintln!("flockbar: {e}");
            std::process::exit(2);
        }
        Some(Ok(w)) => Some(w),
        None => None,
    };
    let within = within.as_ref();

    if cli.json {
        let mut sessions = collect(only);
        keep_within(&mut sessions, within);
        let out = serde_json::to_string_pretty(&sessions).expect("sessions serialise");
        println!("{out}");
        return;
    }

    let stdout = std::io::stdout();
    let colour = !cli.no_color
        && std::env::var_os("NO_COLOR").is_none()
        && stdout.is_terminal()
        && ansi_ok();

    if !cli.watch {
        let mut sampler = usage::Sampler::new();
        let mut snap = snapshot(only, &mut sampler);
        keep_within(&mut snap.sessions, within);
        let mut lines = draw(&snap, colour, cli.by_project);
        lines.extend(table::model_lines(&snap.models, colour));
        for l in lines {
            println!("{l}");
        }
        return;
    }

    watch(cli.interval.max(0.5), colour, only, within, cli.by_project);
}

/// The --folder option: drop sessions working outside the folder, before
/// the table is drawn, so the footer's counts are for what's shown.
fn keep_within(sessions: &mut Vec<flockbar::Session>, within: Option<&project::Within>) {
    if let Some(w) = within {
        sessions.retain(|s| w.contains(&s.cwd));
    }
}

/// The table for one snapshot: plain, or grouped by project.
fn draw(snap: &flockbar::Snapshot, colour: bool, by_project: bool) -> Vec<String> {
    let render = if by_project {
        table::render_by_project
    } else {
        table::render
    };
    render(&snap.sessions, width(), colour, Some(&snap.machine))
}

/// Watch mode: draw on a separate screen (like `top` does) so your scrollback
/// is untouched, redraw in place to avoid flicker, and put the terminal back
/// exactly as it was when you press Ctrl+C.
fn watch(
    interval: f64,
    colour: bool,
    only: Option<&str>,
    within: Option<&project::Within>,
    by_project: bool,
) {
    // Windows consoles need switching into a mode that understands the
    // redraw codes below, even when colour is off.
    let _ = ansi_ok();
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        // If this fails we still work; Ctrl+C just won't tidy up the screen.
        let _ = ctrlc::set_handler(move || stop.store(true, Ordering::SeqCst));
    }

    // One Refresher for the whole watch, so CPU is measured over each
    // refresh interval rather than a fresh fifth of a second each time, and
    // the slower readings (GPU, battery, Docker, model servers' models) are
    // taken on their own schedules (src/schedule.rs) instead of every time.
    let mut refresher = Refresher::new();

    let mut out = std::io::stdout().lock();
    // Switch to the alternate screen and hide the cursor.
    let _ = write!(out, "\x1b[?1049h\x1b[?25l");

    while !stop.load(Ordering::SeqCst) {
        let mut frame = String::from("\x1b[H"); // cursor to top-left
        let mut snap = refresher.snapshot(only);
        keep_within(&mut snap.sessions, within);
        let mut lines = draw(&snap, colour, by_project);
        lines.extend(table::model_lines(&snap.models, colour));
        for l in lines {
            frame.push_str(&l);
            frame.push_str("\x1b[K\r\n"); // clear the rest of each line
        }
        frame.push_str(&format!(
            "\r\n\x1b[2mRefreshing every {interval}s · Ctrl+C to quit\x1b[0m\x1b[K\x1b[J"
        ));
        let _ = out.write_all(frame.as_bytes());
        let _ = out.flush();

        // Sleep in short steps so Ctrl+C feels instant.
        let mut waited = 0.0;
        while waited < interval && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
            waited += 0.1;
        }
    }

    // Show the cursor again and go back to the normal screen.
    let _ = write!(out, "\x1b[?25h\x1b[?1049l");
    let _ = out.flush();
}

/// `flockbar focus <PID>`: bring that session's window forward.
fn focus_pid(pid: u32) -> i32 {
    let sessions = collect(None);
    // A helper agent has no window of its own: jump to the session that
    // started it (see helpers.rs). Anything else is its own top level.
    let top = flockbar::helpers::top_level(&sessions, pid);
    let Some(s) = sessions.into_iter().find(|s| s.pid == top) else {
        eprintln!("No AI coding session with PID {pid} is running. Run `flockbar` to see them.");
        return 1;
    };
    // These messages repeat the session's name, app and folder, which come
    // from outside, so they're cleaned of control characters first.
    let result = focus::focus(&s);
    match &result {
        Ok(focus::Focused::Tab) => {
            println!(
                "Switched to {} ({}).",
                safe_text(&label(&s)),
                safe_text(&s.host.label)
            );
        }
        Ok(focus::Focused::App(app)) => {
            println!(
                "Brought {} to the front (couldn't pick out the exact tab).",
                safe_text(app)
            );
        }
        // The pane was chosen, so this counts as done (exit 0); the note
        // says why the window itself didn't come forward.
        Ok(focus::Focused::Partial(why)) => {
            println!("Selected the tmux pane for {}.", safe_text(&label(&s)));
            eprintln!("Note: {}", safe_text(why));
        }
        Err(e) => eprintln!("{}", safe_text(e)),
    }
    focus::exit_code(&result)
}

/// `flockbar today`: fold today's timeline file into a table (or JSON).
/// It only reads: the command-line tool never records a timeline, the
/// menu bar / tray app does (see src/timeline.rs).
fn today(json: bool) -> i32 {
    use flockbar::timeline;
    let now = timeline::now();
    let day = timeline::local_day(now);
    let events = timeline::dir()
        .map(|d| timeline::read_day(&d, day))
        .unwrap_or_default();
    // While the menu bar / tray app runs, today's file is still being
    // written, so sessions still open count up to now. If it isn't
    // running, they stop at the last thing it recorded.
    let running = timeline::app_running(flockbar::doctor::lock_path().as_deref());
    let all = timeline::summarise(&events, timeline::today_until(running, now));
    let shown = timeline::worth_showing(all);
    if json {
        let out = serde_json::to_string_pretty(&shown).expect("summaries serialise");
        println!("{out}");
        return 0;
    }
    if events.is_empty() {
        if timeline::setting_on() {
            println!(
                "Nothing recorded yet today. The menu bar / tray app records while it's running."
            );
        } else {
            println!("The timeline is off, so there's nothing to show.");
            println!(
                "To keep one, open the menu bar / tray app and tick Settings > Keep a timeline \
                 of agent activity."
            );
            println!(
                "It stores only session names, project names and when each one was busy or \
                 waiting, on this computer, for 14 days."
            );
        }
        return 0;
    }
    println!("Today ({day})");
    if shown.is_empty() {
        println!("No agent turns recorded yet today.");
        return 0;
    }
    for l in table::today_lines(&shown) {
        println!("{l}");
    }
    let busy: u64 = shown.iter().map(|s| s.busy_secs).sum();
    let waited: u64 = shown.iter().map(|s| s.waiting_secs).sum();
    println!(
        "Total: busy {}, waited {}. Times are approximate (checked every few seconds).",
        timeline::duration(busy),
        timeline::duration(waited)
    );
    0
}

/// How to refer to a session in a message: its name, or the tool and
/// folder when it has no name.
fn label(s: &flockbar::Session) -> String {
    if s.name.is_empty() {
        format!("{} in {}", s.agent_name, table::tilde(&s.cwd))
    } else {
        format!("\"{}\"", s.name)
    }
}

/// Can this terminal show colours and redraw in place? Always on macOS and
/// Linux. On Windows the console has to be told to understand them first;
/// Windows 10 and later can, older consoles can't.
fn ansi_ok() -> bool {
    #[cfg(windows)]
    {
        enable_ansi_support::enable_ansi_support().is_ok()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Width of the terminal window. When the output goes to a file or another
/// program (e.g. `| grep`), nothing is shortened.
fn width() -> usize {
    if !std::io::stdout().is_terminal() {
        return usize::MAX / 4;
    }
    match terminal_size::terminal_size() {
        Some((terminal_size::Width(w), _)) => w as usize,
        None => usize::MAX / 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// clap's own checks on the options (no clashing names, conflicts that
    /// point at real options), which otherwise only run when parsing.
    #[test]
    fn options_are_well_formed() {
        Cli::command().debug_assert();
    }
}
