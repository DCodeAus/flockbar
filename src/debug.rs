//! The opt-in debug log, for working out what went wrong on someone
//! else's computer.
//!
//! WHAT IT DOES
//!   Off unless the FLOCKBAR_DEBUG environment variable asks for it. When
//!   on, Flockbar writes one line for each outside program it runs (which
//!   tool, how many arguments, how long it took and how it ended), each
//!   Claude Code status file it skips and why, and each problem writing
//!   the optional timeline. Both programs (the command-line tool and the
//!   menu bar / tray app) use it.
//!
//! HOW TO TURN IT ON
//!   FLOCKBAR_DEBUG=1 flockbar               lines go to stderr
//!   FLOCKBAR_DEBUG=~/flockbar-debug.log flockbar
//!                                           lines are added to that file
//!   (Unset, empty, "0", "false", "no" or "off" means off. The file is
//!   created private to you on macOS and Linux, and a symbolic link in its
//!   place is refused, so the log can't be pointed at another file.)
//!
//! HOW BIG IT GETS
//!   It stops, with a last line saying so, after about 10 MB (MAX_BYTES,
//!   counting what was already in the file), and a status file skipped
//!   for the same reason is mentioned once, not on every refresh.
//!
//! WHAT IT NEVER CONTAINS
//!   Tokens, environment variables, conversation content, session names,
//!   or the command lines of other programs. Arguments of the tools we run
//!   are counted, not written (an AppleScript or tmux argument can carry a
//!   window title). Your home folder is written as "~" wherever it
//!   appears, and control characters are replaced (see text.rs). SECURITY.md
//!   "What the debug log contains" is the user-facing version of this.
//!
//! COST WHEN OFF
//!   `debug::log!(...)` checks one already-worked-out flag and stops: the
//!   message isn't even formatted.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// What FLOCKBAR_DEBUG asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Stderr,
    File(PathBuf),
}

/// Read a FLOCKBAR_DEBUG value. Pure, so it's tested without touching
/// the real environment.
pub fn mode_from(value: Option<&OsStr>) -> Mode {
    let Some(v) = value else {
        return Mode::Off;
    };
    match v.to_str().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("" | "0" | "false" | "no" | "off") => Mode::Off,
        Some("1" | "true" | "yes" | "on") => Mode::Stderr,
        _ => Mode::File(PathBuf::from(v)),
    }
}

enum Sink {
    Stderr,
    File(Mutex<std::fs::File>),
}

/// The most the log writes (including what an existing file already
/// held) before it stops: enough for hours of a busy menu bar app.
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;

struct Log {
    sink: Sink,
    started: Instant,
    home: Option<String>,
    /// Bytes written so far (an existing file's size to start with).
    written: AtomicU64,
}

/// Worked out once, the first time anything asks. None means off.
static LOG: OnceLock<Option<Log>> = OnceLock::new();

fn log_state() -> Option<&'static Log> {
    LOG.get_or_init(|| open(mode_from(std::env::var_os("FLOCKBAR_DEBUG").as_deref())))
        .as_ref()
}

fn open(mode: Mode) -> Option<Log> {
    let home = crate::sessions::home_dir();
    let (sink, problem) = match mode {
        Mode::Off => return None,
        Mode::Stderr => (Sink::Stderr, None),
        Mode::File(path) => {
            let mut options = std::fs::OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                // A new file is readable only by you, and a symbolic link
                // in the file's place is refused rather than followed.
                options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
            }
            match options.open(&path) {
                Ok(f) => (Sink::File(Mutex::new(f)), None),
                // Still log, to stderr, and say why.
                Err(e) => (
                    Sink::Stderr,
                    Some(format!(
                        "couldn't open {} ({e}), logging to stderr instead",
                        path.display()
                    )),
                ),
            }
        }
    };
    let already = match &sink {
        Sink::File(f) => f
            .lock()
            .ok()
            .and_then(|f| f.metadata().ok())
            .map_or(0, |m| m.len()),
        Sink::Stderr => 0,
    };
    let log = Log {
        sink,
        started: Instant::now(),
        home,
        written: AtomicU64::new(already),
    };
    // An opening line, so the log always says what wrote it, even when
    // nothing else happens (a plain `flockbar` on macOS may run no
    // outside programs at all).
    let program = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "flockbar".into());
    log.write_line(&format!(
        "debug log on: {program} {} on {} ({})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    if let Some(p) = problem {
        log.write_line(&p);
    }
    Some(log)
}

impl Log {
    fn write_line(&self, message: &str) {
        let mut line = format!(
            "flockbar debug +{:.3}s {}\n",
            self.started.elapsed().as_secs_f64(),
            redact_with(message, self.home.as_deref())
        );
        let len = line.len() as u64;
        let before = self.written.fetch_add(len, Ordering::Relaxed);
        match limit_state(before, len) {
            Limit::Under => {}
            Limit::Reached => {
                line = format!(
                    "flockbar debug +{:.3}s log limit reached ({} MB), nothing more is written\n",
                    self.started.elapsed().as_secs_f64(),
                    MAX_BYTES / (1024 * 1024)
                );
            }
            Limit::Over => return,
        }
        // A log that can't be written is dropped: it must never stop
        // Flockbar working.
        match &self.sink {
            Sink::Stderr => {
                let _ = std::io::stderr().lock().write_all(line.as_bytes());
            }
            Sink::File(f) => {
                if let Ok(mut f) = f.lock() {
                    let _ = f.write_all(line.as_bytes());
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Limit {
    /// Write the line.
    Under,
    /// This line would cross MAX_BYTES: write the "limit reached" line
    /// instead, once.
    Reached,
    /// Already stopped.
    Over,
}

/// Where a line of `len` bytes, written after `before` bytes, falls
/// against MAX_BYTES.
fn limit_state(before: u64, len: u64) -> Limit {
    if before >= MAX_BYTES {
        Limit::Over
    } else if before + len > MAX_BYTES {
        Limit::Reached
    } else {
        Limit::Under
    }
}

/// True the first time it's asked about this process id and reason, false
/// after that, so a status file skipped on every refresh is logged once.
/// (Remembers up to 10,000; past that it starts again.)
pub fn first_time(pid: u32, reason: &'static str) -> bool {
    static SEEN: Mutex<Option<HashSet<(u32, &'static str)>>> = Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else {
        return true;
    };
    let seen = seen.get_or_insert_with(HashSet::new);
    if seen.len() >= 10_000 {
        seen.clear();
    }
    seen.insert((pid, reason))
}

/// Is the debug log on? Cheap after the first call.
pub fn enabled() -> bool {
    log_state().is_some()
}

/// Write one line. Use `debug::log!` instead, which doesn't format the
/// message when the log is off.
pub fn write(args: std::fmt::Arguments<'_>) {
    if let Some(log) = log_state() {
        log.write_line(&args.to_string());
    }
}

/// Run `make` and write what it returns, but only if `on`. What
/// `debug::log!` does, as a function, so a test can show nothing is
/// built when the log is off.
pub fn log_with(on: bool, make: impl FnOnce() -> String) -> Option<String> {
    on.then(make)
}

/// `debug::log!("ran {tool} in {ms} ms")`: like `format!`, but writes to
/// the debug log, and does nothing at all (no formatting) when it's off.
#[macro_export]
#[doc(hidden)]
macro_rules! __flockbar_debug_log {
    ($($arg:tt)*) => {
        if $crate::debug::enabled() {
            $crate::debug::write(::std::format_args!($($arg)*));
        }
    };
}
pub use crate::__flockbar_debug_log as log;

/// The text with control characters replaced and the home folder written
/// as "~" wherever it appears as a whole folder name ("/Users/sam/x" and
/// "in /Users/sam:" are shortened, "/Users/samuel" isn't).
pub fn redact_with(text: &str, home: Option<&str>) -> String {
    let text = crate::text::safe_text(text);
    let home = home.map(|h| h.trim_end_matches(['/', '\\'])).unwrap_or("");
    // A home of "/" or "" would match everywhere.
    if home.len() < 2 {
        return text.into_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest: &str = &text;
    while let Some(at) = rest.find(home) {
        let after = &rest[at + home.len()..];
        let whole = after
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.')));
        out.push_str(&rest[..at]);
        out.push_str(if whole { "~" } else { home });
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_stops_once_at_its_size_limit() {
        assert_eq!(limit_state(0, 100), Limit::Under);
        assert_eq!(limit_state(MAX_BYTES - 100, 100), Limit::Under);
        assert_eq!(limit_state(MAX_BYTES - 50, 100), Limit::Reached);
        assert_eq!(limit_state(MAX_BYTES, 100), Limit::Over);
        assert_eq!(limit_state(MAX_BYTES + 50, 100), Limit::Over);
    }

    #[test]
    fn a_skip_is_reported_once_per_process_and_reason() {
        // A pid no real test uses, so other tests can't have asked first.
        assert!(first_time(4_000_000_001, "too big"));
        assert!(!first_time(4_000_000_001, "too big"));
        assert!(first_time(4_000_000_001, "unreadable"));
        assert!(first_time(4_000_000_002, "too big"));
    }

    #[test]
    fn the_setting_is_read_strictly() {
        for off in [
            None,
            Some(""),
            Some("0"),
            Some("false"),
            Some(" OFF "),
            Some("no"),
        ] {
            assert_eq!(mode_from(off.map(OsStr::new)), Mode::Off, "{off:?}");
        }
        for on in ["1", "true", "YES", "on"] {
            assert_eq!(mode_from(Some(OsStr::new(on))), Mode::Stderr, "{on}");
        }
        assert_eq!(
            mode_from(Some(OsStr::new("/home/sam/flockbar-debug.log"))),
            Mode::File(PathBuf::from("/home/sam/flockbar-debug.log"))
        );
    }

    #[test]
    fn nothing_is_built_when_off() {
        let mut built = false;
        assert_eq!(
            log_with(false, || {
                built = true;
                "x".into()
            }),
            None
        );
        assert!(!built);
        assert_eq!(log_with(true, || "x".into()).as_deref(), Some("x"));
    }

    #[test]
    fn the_macro_is_quiet_without_the_variable() {
        // Tests never set FLOCKBAR_DEBUG, so the log is off and the
        // arguments are never evaluated.
        if std::env::var_os("FLOCKBAR_DEBUG").is_none() {
            let mut touched = false;
            log!("{}", {
                touched = true;
                1
            });
            assert!(!touched);
            assert!(!enabled());
        }
    }

    #[test]
    fn home_is_shortened_everywhere_it_appears() {
        let home = Some("/Users/sam");
        assert_eq!(
            redact_with("couldn't open /Users/sam/x.log, see /Users/sam", home),
            "couldn't open ~/x.log, see ~"
        );
        assert_eq!(redact_with("(/Users/sam)", home), "(~)");
        // Only whole folder names.
        assert_eq!(redact_with("/Users/samuel/x", home), "/Users/samuel/x");
        assert_eq!(redact_with("/Users/sam.old", home), "/Users/sam.old");
        // A trailing slash on the home folder doesn't matter.
        assert_eq!(redact_with("/Users/sam/a", Some("/Users/sam/")), "~/a");
        // Windows-style.
        assert_eq!(
            redact_with(r"C:\Users\sam\AppData", Some(r"C:\Users\sam")),
            r"~\AppData"
        );
        // No home, or a useless one: unchanged.
        assert_eq!(redact_with("/a/b", None), "/a/b");
        assert_eq!(redact_with("/a/b", Some("/")), "/a/b");
    }

    #[test]
    fn control_characters_are_replaced() {
        assert_eq!(redact_with("a\u{1b}[2Jb\nc", None), "a?[2Jb?c");
    }
}
