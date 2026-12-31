//! Reading the process list on Linux straight from /proc, instead of
//! starting `ps` twice every refresh (`ps` reads these same files).
//!
//! For each process folder /proc/<pid> we read two files:
//!
//! - `stat`: its short name, state, parent, terminal and start time
//!   (a finished "zombie" process is left out: see `Stat::has_exited`).
//! - `cmdline`: its command line.
//!
//! plus the `exe` link for the program's full path, as before. Nothing else
//! is read: not `environ` (its environment variables) or anything that
//! could hold a conversation (see docs/decisions/0002-no-conversation-content.md).
//!
//! If /proc can't be read (an empty list), the caller falls back to `ps`.
//!
//! The parsing functions below are plain text handling, so they're built
//! and tested on every system; only `read` needs Linux.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

/// The fields of /proc/<pid>/stat we use.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stat {
    /// Short program name (up to 15 characters), as `ps -o comm` shows it.
    pub comm: String,
    pub ppid: u32,
    /// The terminal's device number; 0 for none.
    pub tty_nr: u32,
    /// When it started, in clock ticks since the computer started.
    pub start_ticks: u64,
    /// One letter: "R" running, "S" sleeping, ... "Z" for a zombie.
    pub state: char,
}

impl Stat {
    /// A process that has finished but whose parent hasn't collected it
    /// yet ("Z", a zombie, shown as `<defunct>` by `ps`), or one that is
    /// being removed ("X"). It isn't running any more, so it mustn't be
    /// listed as a session. Inside a container with no init program
    /// (plain `docker run`), nothing ever collects these, so they pile up.
    pub fn has_exited(&self) -> bool {
        matches!(self.state, 'Z' | 'X')
    }
}

/// Every process on the machine, or an empty list if /proc can't be read
/// (the caller then runs `ps` instead).
#[cfg(target_os = "linux")]
pub fn read() -> Vec<super::Proc> {
    let Some(uptime) = std::fs::read_to_string("/proc/uptime")
        .ok()
        .as_deref()
        .and_then(parse_uptime)
    else {
        return Vec::new();
    };
    // The one `unsafe` on Linux: libc has no safe way to ask for the clock
    // tick rate (lib.rs denies `unsafe` everywhere else).
    #[allow(unsafe_code)]
    // SAFETY: sysconf only reads a system setting; it takes no pointers.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let hz = u64::try_from(hz).ok().filter(|&h| h > 0).unwrap_or(100);
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in dir.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        // A process that exits while we look is simply left out.
        // Read as bytes: a program can give itself a name that isn't valid
        // text, and that mustn't make it vanish from the list.
        let Some(stat) = std::fs::read(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|raw| parse_stat_bytes(&raw))
            .filter(|s| !s.has_exited())
        else {
            continue;
        };
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let args = join_cmdline(&cmdline, &stat.comm);
        out.push(super::from_parts(
            pid,
            stat.ppid,
            tty_name(stat.tty_nr),
            elapsed(uptime, stat.start_ticks, hz),
            &stat.comm,
            args,
        ));
    }
    out
}

/// Read /proc/<pid>/stat: "<pid> (<name>) <state> <ppid> <pgrp> <session>
/// <tty_nr> ... <starttime> ...". The name can hold spaces and brackets,
/// so it runs from the first "(" to the last ")".
pub(crate) fn parse_stat(text: &str) -> Option<Stat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let comm = text.get(open + 1..close)?.to_string();
    // The fields after the name, starting with the state (field 3).
    let rest: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    Some(Stat {
        comm,
        // Field 3.
        state: rest.first()?.chars().next()?,
        ppid: rest.get(1)?.parse().ok()?,
        // Field 7. A negative or odd value counts as "no terminal".
        tty_nr: rest.get(4)?.parse().unwrap_or(0),
        // Field 22.
        start_ticks: rest.get(19)?.parse().ok()?,
    })
}

/// `parse_stat` for the file's raw bytes. Anything that isn't valid text
/// (only ever the name) becomes the "unknown character" sign, as elsewhere
/// in Flockbar.
pub(crate) fn parse_stat_bytes(raw: &[u8]) -> Option<Stat> {
    parse_stat(&String::from_utf8_lossy(raw))
}

/// Seconds since the computer started, from /proc/uptime ("12345.67 ...").
pub(crate) fn parse_uptime(text: &str) -> Option<f64> {
    let secs: f64 = text.split_whitespace().next()?.parse().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs)
}

/// How long a process has been running, in whole seconds, from the
/// computer's uptime and the process's start time in clock ticks.
pub(crate) fn elapsed(uptime: f64, start_ticks: u64, hz: u64) -> u64 {
    let started = start_ticks / hz.max(1);
    (uptime as u64).saturating_sub(started)
}

/// The terminal's name, as `ps` shows it ("pts/3", "tty1", "ttyS0"), from
/// its device number. None for no terminal, and for the rare kinds of
/// terminal Flockbar has no use for (it only matches terminals with tmux
/// and terminal windows, which use "pts/N").
pub(crate) fn tty_name(tty_nr: u32) -> Option<String> {
    if tty_nr == 0 {
        return None;
    }
    // Linux packs the major and minor device numbers like this.
    let major = (tty_nr >> 8) & 0xfff;
    let minor = (tty_nr & 0xff) | ((tty_nr >> 12) & 0xfff00);
    match major {
        // Pseudo-terminals (terminal windows, ssh, tmux panes).
        136..=143 => Some(format!("pts/{}", (major - 136) * 256 + minor)),
        // Text consoles and serial ports.
        4 if minor < 64 => Some(format!("tty{minor}")),
        4 => Some(format!("ttyS{}", minor - 64)),
        _ => None,
    }
}

/// The command line from /proc/<pid>/cmdline (words separated by zero
/// bytes), joined with spaces as `ps -o args` shows it. Kernel threads
/// have none, and `ps` shows their name in brackets ("[kthreadd]"), so
/// that's done here too.
pub(crate) fn join_cmdline(raw: &[u8], comm: &str) -> String {
    let words: Vec<String> = raw
        .split(|&b| b == 0)
        .map(|w| String::from_utf8_lossy(w).into_owned())
        .collect();
    let joined = words.join(" ");
    let joined = joined.trim();
    if joined.is_empty() {
        format!("[{comm}]")
    } else {
        joined.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_stat_lines() {
        // A shell on a terminal window (pts/2: major 136, minor 2).
        let s = parse_stat("4242 (zsh) S 4200 4242 4242 34818 4300 4194560 2000 0 0 0 10 5 0 0 20 0 1 0 987654 9000000 1200 18446744073709551615 0 0 0 0 0 0 2 0 65536 0 0 0 17 3 0 0 0 0 0").unwrap();
        assert_eq!(
            s,
            Stat {
                comm: "zsh".into(),
                ppid: 4200,
                tty_nr: 34818,
                start_ticks: 987654,
                state: 'S',
            }
        );
        assert_eq!(tty_name(s.tty_nr).as_deref(), Some("pts/2"));
        // A name with spaces and a ")" in it.
        let s = parse_stat("7 (a b) c)) R 1 7 7 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 55 0 0").unwrap();
        assert_eq!(s.comm, "a b) c)");
        assert_eq!(s.ppid, 1);
        assert_eq!(s.tty_nr, 0);
        assert_eq!(s.start_ticks, 55);
        assert!(!s.has_exited());
        assert!(parse_stat("").is_none());
        assert!(parse_stat("1 (x) S 0").is_none());
    }

    #[test]
    fn finished_processes_are_recognised() {
        // A stand-in "codex" that has exited but hasn't been collected.
        let z =
            parse_stat("5659 (codex) Z 1 5600 5600 0 -1 4227084 0 0 0 0 0 0 0 0 20 0 1 0 900 0 0")
                .unwrap();
        assert_eq!(z.state, 'Z');
        assert!(z.has_exited());
        let x = parse_stat("5 (x) X 1 5 5 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 9 0 0").unwrap();
        assert!(x.has_exited());
        let r = parse_stat("6 (claude) R 1 6 6 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 9 0 0").unwrap();
        assert!(!r.has_exited());
    }

    #[test]
    fn a_name_that_isnt_text_still_counts() {
        let mut raw = b"99 (bad".to_vec();
        raw.extend_from_slice(&[0xff, 0xfe]);
        raw.extend_from_slice(b"name) S 42 99 99 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 777 0 0");
        let s = parse_stat_bytes(&raw).unwrap();
        assert_eq!(s.comm, "bad\u{fffd}\u{fffd}name");
        assert_eq!(s.ppid, 42);
        assert_eq!(s.start_ticks, 777);
    }

    #[test]
    fn terminal_names() {
        assert_eq!(tty_name(0), None);
        assert_eq!(tty_name(136 << 8).as_deref(), Some("pts/0"));
        // pts/300: major 137, minor 44.
        assert_eq!(tty_name((137 << 8) | 44).as_deref(), Some("pts/300"));
        assert_eq!(tty_name((4 << 8) | 1).as_deref(), Some("tty1"));
        assert_eq!(tty_name((4 << 8) | 64).as_deref(), Some("ttyS0"));
        // pts/1000: minor 1000 = 0x3e8, its top bits packed higher up.
        let nr = (136 << 8) | 0xe8 | (0x300 << 12);
        assert_eq!(tty_name(nr).as_deref(), Some("pts/1000"));
    }

    #[test]
    fn command_lines() {
        assert_eq!(
            join_cmdline(
                b"node\0/usr/lib/node_modules/@openai/codex/bin/codex.js\0",
                "node"
            ),
            "node /usr/lib/node_modules/@openai/codex/bin/codex.js"
        );
        assert_eq!(join_cmdline(b"", "kthreadd"), "[kthreadd]");
        assert_eq!(join_cmdline(b"_\0\0\0", "x"), "_");
    }

    #[test]
    fn running_time() {
        assert_eq!(parse_uptime("12345.67 9999.00\n"), Some(12345.67));
        assert_eq!(parse_uptime("nan 1"), None);
        assert_eq!(parse_uptime(""), None);
        // Started 100 seconds after boot (10,000 ticks at 100 a second),
        // uptime 12,345.67 s: running 12,245 s.
        assert_eq!(elapsed(12345.67, 10_000, 100), 12_245);
        // A start time after "now" (clock oddities) is 0, not a crash.
        assert_eq!(elapsed(1.0, 10_000, 100), 0);
        assert_eq!(elapsed(1.0, 10_000, 0), 0);
    }

    /// Compares this reading with `ps` field by field on the real machine
    /// (the same check procs/macos.rs has). Processes that start or stop
    /// between the two readings are left out; every other one must match.
    /// Run by hand on Linux: cargo test --lib linux::tests::matches_ps -- --ignored --nocapture
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn matches_ps() {
        use std::collections::HashMap;
        let ps: HashMap<u32, super::super::Proc> = super::super::read_with_ps()
            .into_iter()
            .map(|p| (p.pid, p))
            .collect();
        let ours: HashMap<u32, super::super::Proc> =
            read().into_iter().map(|p| (p.pid, p)).collect();
        println!("ps: {} processes, direct: {}", ps.len(), ours.len());
        assert!(!ours.is_empty(), "reading /proc found nothing");
        let mut bad = Vec::new();
        for (pid, a) in &ps {
            // The `ps` processes themselves, and anything that came or went.
            // (Zombies are only in ps's list, on purpose: see has_exited.)
            let Some(b) = ours.get(pid) else { continue };
            if a.name == "ps" {
                continue;
            }
            let mut diffs = Vec::new();
            if a.ppid != b.ppid {
                diffs.push(format!("ppid {} vs {}", a.ppid, b.ppid));
            }
            if a.tty != b.tty {
                diffs.push(format!("tty {:?} vs {:?}", a.tty, b.tty));
            }
            if a.name != b.name {
                diffs.push(format!("name {:?} vs {:?}", a.name, b.name));
            }
            if a.exe != b.exe {
                diffs.push(format!("exe {:?} vs {:?}", a.exe, b.exe));
            }
            // `ps` shows a line break in a command line as a space.
            let flat = b.args.replace(|c: char| c.is_control(), " ");
            if a.args != flat {
                diffs.push(format!("args {:?} vs {:?}", a.args, b.args));
            }
            if a.elapsed.abs_diff(b.elapsed) > 2 {
                diffs.push(format!("elapsed {} vs {}", a.elapsed, b.elapsed));
            }
            if !diffs.is_empty() {
                bad.push(format!("{pid}: {}", diffs.join("; ")));
            }
        }
        assert!(bad.is_empty(), "differences from ps:\n{}", bad.join("\n"));
    }
}

/// Property tests: proptest makes up hundreds of inputs and checks rules
/// that must hold for all of them. Any process can name itself anything,
/// so no file content may crash flockbar.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        /// Whatever the files hold, reading them never panics.
        #[test]
        fn odd_text_never_panics(text in any::<String>(), raw in any::<Vec<u8>>(), nr: u32) {
            let _ = parse_stat(&text);
            let _ = parse_uptime(&text);
            let _ = join_cmdline(&raw, &text);
            let _ = tty_name(nr);
        }

        /// A well-formed stat line gives back what was written.
        #[test]
        fn stat_round_trips(comm in "[^\u{0}]{0,15}", ppid: u32, tty: u32, start: u64) {
            let line = format!("12 ({comm}) S {ppid} 12 12 {tty} -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0");
            let s = parse_stat(&line).unwrap();
            prop_assert_eq!(s, Stat { comm, ppid, tty_nr: tty, start_ticks: start, state: 'S' });
        }
    }
}
