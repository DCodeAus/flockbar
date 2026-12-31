//! Reading the process list on macOS straight from the system, instead of
//! starting `ps` twice every refresh (which cost more CPU than everything
//! else Flockbar does put together; see docs/PERFORMANCE.md).
//!
//! It asks the same questions `ps` asks, through the same system calls:
//!
//! - `sysctl` with `KERN_PROC_ALL`: one record per process on the machine,
//!   with its id, parent, terminal and start time. (`proc_pidinfo` would
//!   be simpler but refuses other users' processes, such as the `login`
//!   that sits between a terminal app and its shell.)
//! - `sysctl` with `KERN_PROCARGS2`: each one's command line. The first
//!   word is the program as it was started ("claude", "-/bin/zsh",
//!   "/Applications/Ghostty.app/Contents/MacOS/ghostty"), which is what
//!   `ps -o comm` shows and what the rest of Flockbar expects as the
//!   program's path and name. (The real file on disk can have a different
//!   name: Claude Code's own installer runs it from a file named after its
//!   version.)
//!
//! The kernel hands back a process's environment variables in the same
//! buffer as its command line. They're never read: only the command-line
//! words are taken, and the part of the buffer the kernel filled is wiped
//! (set to zeroes) straight after each process, and the whole buffer once
//! more before it's freed, so no other process's environment is left lying
//! in Flockbar's memory (see docs/decisions/0002-no-conversation-content.md).
//!
//! If any of this fails (an empty list), the caller falls back to `ps`.

// Reading the process list means calling the system (sysctl,
// proc_pidpath, devname_r) through libc, which is `unsafe`; the crate
// denies it everywhere else. Only the functions that make those calls
// opt in (`#[allow(unsafe_code)]`), so the parsers that read what they
// return (parse_records, parse_procargs, fuzzed) stay under the deny.
// Each block has a SAFETY comment.

use super::Proc;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::time::{SystemTime, UNIX_EPOCH};

extern "C" {
    /// The terminal's name ("ttys003") for a device number. Part of
    /// macOS's C library (<stdlib.h>), but not in the libc crate. The `_r`
    /// version writes into our buffer, so it's safe to call from more than
    /// one thread at once (jumping to a window reads the list off the
    /// refresh thread).
    fn devname_r(dev: libc::dev_t, kind: libc::mode_t, buf: *mut c_char, len: c_int)
        -> *mut c_char;
}

/// Where the fields we need sit in one `struct kinfo_proc` record (from
/// <sys/sysctl.h>; the same on Apple silicon and Intel Macs). The libc
/// crate doesn't describe this struct, so the bytes are read at these
/// places directly, with no `unsafe`. A test checks them against
/// `proc_pidinfo` for this test's own process.
pub(crate) mod kinfo {
    /// Size of one record.
    pub const SIZE: usize = 648;
    /// kp_proc.p_starttime.tv_sec: when it started, seconds since 1970.
    pub const START_SECS: usize = 0;
    /// kp_proc.p_pid.
    pub const PID: usize = 40;
    /// kp_proc.p_comm: its short name, up to 16 characters.
    pub const COMM: usize = 243;
    pub const COMM_LEN: usize = 17;
    /// kp_eproc.e_ppid: its parent.
    pub const PPID: usize = 560;
    /// kp_eproc.e_tdev: its terminal's device number.
    pub const TDEV: usize = 572;
}

/// One process's record, as read from the `KERN_PROC_ALL` list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub pid: u32,
    pub ppid: u32,
    pub tdev: u32,
    pub start_secs: i64,
    pub comm: String,
}

/// Every process on the machine, or an empty list if the system wouldn't
/// say (the caller then runs `ps` instead).
pub fn read() -> Vec<Proc> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // One buffer for every command line, sized to the longest the system
    // allows, so it's not allocated afresh for each process.
    let mut buf = vec![0u8; arg_max()];
    let out = all_records()
        .into_iter()
        .map(|r| one(r, now, &mut buf))
        .collect();
    // Each use is already wiped (see command_line); this is a last sweep
    // before the memory goes back to the system.
    wipe(&mut buf);
    out
}

/// Set every byte to zero in a way the compiler can't skip. An ordinary
/// fill of memory that's about to be freed or overwritten can be optimised
/// away as pointless; volatile writes can't be, and the fence stops later
/// code being moved before them.
#[allow(unsafe_code)] // calls the system, see the top of this file
pub(crate) fn wipe(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid, aligned, exclusive reference to one byte
        // of `buf`, so writing through it is sound.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Turn one record into a Proc, adding its command line and terminal name.
fn one(r: Record, now: u64, buf: &mut [u8]) -> Proc {
    let (comm, args) = match command_line(r.pid, buf) {
        // Joined with spaces and trimmed, as `ps -o args` shows it.
        Some(words) if !words[0].is_empty() => {
            (words[0].clone(), words.join(" ").trim().to_string())
        }
        // Another user's process (a system service running as root, say):
        // macOS only shows its command line to that user or to root, and
        // `ps` is installed setuid root, so it can see it but we can't.
        // Use the program's path instead, which is what `ps` shows first
        // for these anyway; only its options are missing. If even that is
        // refused, the short name the system keeps (up to 16 letters).
        _ => match program_path(r.pid) {
            Some(path) => (path.clone(), path),
            None => (r.comm.clone(), r.comm.clone()),
        },
    };
    let elapsed = now.saturating_sub(u64::try_from(r.start_secs).unwrap_or(0));
    super::from_parts(r.pid, r.ppid, tty_name(r.tdev), elapsed, &comm, args)
}

/// Every process's record, from `sysctl` `KERN_PROC_ALL`.
#[allow(unsafe_code)] // calls the system, see the top of this file
fn all_records() -> Vec<Record> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0];
    // Processes can start between asking for the size and reading the
    // list, making it too small; try again a few times if so.
    for _ in 0..3 {
        let mut len = 0usize;
        // SAFETY: `mib` holds the 4 names passed. With a null buffer,
        // sysctl only sets `len` to the size needed; it writes nothing
        // else. No new value is set (null, 0).
        let ok = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                4,
                std::ptr::null_mut(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        if !ok || len == 0 {
            return Vec::new();
        }
        // Room for some more, in case processes start in between.
        let mut buf = vec![0u8; len + len / 8 + kinfo::SIZE * 16];
        let mut len = buf.len();
        // SAFETY: `buf` is a live, writable buffer and `len` its length,
        // so sysctl writes at most that many bytes (and sets `len` to how
        // many it wrote). No new value is set.
        let ok = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                4,
                buf.as_mut_ptr().cast::<c_void>(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        } == 0;
        if ok {
            return parse_records(&buf[..len.min(buf.len())]);
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOMEM) {
            return Vec::new();
        }
    }
    Vec::new()
}

/// Read the records out of a `KERN_PROC_ALL` buffer. Anything that isn't
/// a whole number of records gives an empty list, so a layout we don't
/// recognise falls back to `ps` instead of giving wrong answers.
pub(crate) fn parse_records(data: &[u8]) -> Vec<Record> {
    if data.is_empty() || !data.len().is_multiple_of(kinfo::SIZE) {
        return Vec::new();
    }
    let u32_at = |r: &[u8], at: usize| u32::from_ne_bytes(r[at..at + 4].try_into().unwrap());
    data.as_chunks::<{ kinfo::SIZE }>()
        .0
        .iter()
        .map(|r| {
            let comm = &r[kinfo::COMM..kinfo::COMM + kinfo::COMM_LEN];
            let comm_end = comm.iter().position(|&b| b == 0).unwrap_or(comm.len());
            Record {
                pid: u32_at(r, kinfo::PID),
                ppid: u32_at(r, kinfo::PPID),
                tdev: u32_at(r, kinfo::TDEV),
                start_secs: i64::from_ne_bytes(
                    r[kinfo::START_SECS..kinfo::START_SECS + 8]
                        .try_into()
                        .unwrap(),
                ),
                comm: String::from_utf8_lossy(&comm[..comm_end]).into_owned(),
            }
        })
        .collect()
}

/// "ttys003" for a terminal's device number, None for no terminal.
#[allow(unsafe_code)] // calls the system, see the top of this file
fn tty_name(dev: u32) -> Option<String> {
    // NODEV (all ones) means the process has no terminal.
    if dev == u32::MAX {
        return None;
    }
    let mut name = [0 as c_char; 64];
    // SAFETY: `name` is a live buffer of the length passed. devname_r
    // writes a NUL-terminated name into it (cut short if needed) and
    // returns a pointer to it, or null if it can't.
    let p = unsafe {
        devname_r(
            dev as libc::dev_t,
            libc::S_IFCHR,
            name.as_mut_ptr(),
            name.len() as c_int,
        )
    };
    if p.is_null() {
        return None;
    }
    let text = c_text(&name);
    // devname_r makes up a "#C..." placeholder for a device it can't name.
    (!text.is_empty() && !text.starts_with('#')).then_some(text)
}

/// The program's file, from `proc_pidpath`, or None if it can't be read.
#[allow(unsafe_code)] // calls the system, see the top of this file
fn program_path(pid: u32) -> Option<String> {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `path` is a live, writable buffer of the length passed;
    // proc_pidpath writes at most that many bytes and returns how many
    // (0 on failure).
    let n = unsafe {
        libc::proc_pidpath(
            c_int::try_from(pid).ok()?,
            path.as_mut_ptr().cast::<c_void>(),
            path.len() as u32,
        )
    };
    let n = usize::try_from(n).ok().filter(|&n| n > 0)?;
    Some(String::from_utf8_lossy(&path[..n.min(path.len())]).into_owned())
}

/// The longest command line (with environment) the system allows, from
/// `sysctl kern.argmax`. 1 MiB if it won't say (the usual value).
#[allow(unsafe_code)] // calls the system, see the top of this file
fn arg_max() -> usize {
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    let mut value: c_int = 0;
    let mut len = std::mem::size_of::<c_int>();
    // SAFETY: `mib` holds the 2 names passed; `value` is a live c_int and
    // `len` its size, so sysctl writes at most that many bytes. No new
    // value is set (null, 0).
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut value).cast::<c_void>(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    match ok && value > 0 {
        true => value as usize,
        false => 1 << 20,
    }
}

/// The process's command-line words, from `KERN_PROCARGS2`, or None if
/// it can't be read.
#[allow(unsafe_code)] // calls the system, see the top of this file
fn command_line(pid: u32, buf: &mut [u8]) -> Option<Vec<String>> {
    let mut mib = [
        libc::CTL_KERN,
        libc::KERN_PROCARGS2,
        c_int::try_from(pid).ok()?,
    ];
    let mut len = buf.len();
    // SAFETY: `mib` holds the 3 names passed; `buf` is a live, writable
    // buffer and `len` its length, so sysctl writes at most that many
    // bytes (and sets `len` to how many it wrote). No new value is set.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast::<c_void>(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if !ok {
        // The kernel refuses (another user's process, or it has exited)
        // before copying anything, so there's nothing to wipe here.
        return None;
    }
    let used = len.min(buf.len());
    let words = parse_procargs(&buf[..used]);
    // The words are copied out; wipe what the kernel wrote, environment
    // included, before the next process.
    wipe(&mut buf[..used]);
    words
}

/// Read the command-line words out of a `KERN_PROCARGS2` buffer. Its
/// layout: the number of words (a 4-byte number), the program's path,
/// some zero bytes, then the words, each ending in a zero byte, then the
/// environment variables, which are left alone. None if the buffer
/// doesn't hold that many words.
pub(crate) fn parse_procargs(data: &[u8]) -> Option<Vec<String>> {
    let argc = i32::from_ne_bytes(data.get(..4)?.try_into().ok()?);
    let argc = usize::try_from(argc).ok()?;
    let rest = &data[4..];
    // Skip the program's path and the zero bytes after it.
    let path_end = rest.iter().position(|&b| b == 0)?;
    let mut at = path_end;
    while rest.get(at) == Some(&0) {
        at += 1;
    }
    // A limit worth knowing: a program can rewrite its own title in place
    // (some servers do), leaving fewer zero-ended words than the count at
    // the start says. Then the first environment strings are read as its
    // last words. `ps` has the same limitation. It's harmless here because
    // command lines are only used to recognise programs: they're never
    // shown in full and never put in `--json`. (Stopping at the first word
    // with "=" in it isn't an option: real options look like
    // "--port=8080".)
    let mut words = Vec::with_capacity(argc.min(64));
    for _ in 0..argc {
        let tail = rest.get(at..)?;
        let end = tail.iter().position(|&b| b == 0)?;
        words.push(String::from_utf8_lossy(&tail[..end]).into_owned());
        at += end + 1;
    }
    // Stop here: what follows is the environment, which is never read.
    (!words.is_empty()).then_some(words)
}

/// A fixed-size C string field as text (up to its first zero byte).
fn c_text(field: &[c_char]) -> String {
    let bytes: Vec<u8> = field.iter().map(|&c| c as u8).collect();
    CStr::from_bytes_until_nul(&bytes)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
#[allow(unsafe_code)] // checks the record layout against proc_pidinfo
mod tests {
    use super::*;

    /// A KERN_PROCARGS2 buffer as the kernel lays it out.
    fn procargs(path: &str, words: &[&str], env: &[&str]) -> Vec<u8> {
        let mut b = (words.len() as i32).to_ne_bytes().to_vec();
        b.extend_from_slice(path.as_bytes());
        b.extend_from_slice(&[0, 0, 0, 0]);
        for w in words.iter().chain(env) {
            b.extend_from_slice(w.as_bytes());
            b.push(0);
        }
        b
    }

    #[test]
    fn command_line_stops_before_the_environment() {
        let b = procargs(
            "/Users/sam/.local/share/claude/versions/2.1.0",
            &["claude", "--resume"],
            &["SECRET=1", "HOME=/Users/sam"],
        );
        assert_eq!(parse_procargs(&b).unwrap(), ["claude", "--resume"]);
    }

    #[test]
    fn wipe_zeroes_every_byte() {
        let mut b: Vec<u8> = (0..=255).cycle().take(5000).collect();
        wipe(&mut b[10..20]);
        assert!(b[10..20].iter().all(|&x| x == 0));
        assert_eq!(b[9], 9);
        assert_eq!(b[20], 20);
        wipe(&mut b);
        assert!(b.iter().all(|&x| x == 0));
        wipe(&mut []);
    }

    #[test]
    fn short_or_odd_buffers_are_refused() {
        assert!(parse_procargs(&[]).is_none());
        assert!(parse_procargs(&[1, 0, 0]).is_none());
        assert!(parse_procargs(&(-1i32).to_ne_bytes()).is_none());
        // Says 3 words but holds 1.
        let mut b = procargs("/bin/zsh", &["-zsh"], &[]);
        b[..4].copy_from_slice(&3i32.to_ne_bytes());
        assert!(parse_procargs(&b).is_none());
    }

    #[test]
    fn this_process_is_listed() {
        let me = std::process::id();
        let all = read();
        let p = all.iter().find(|p| p.pid == me).expect("own process");
        assert_eq!(p.ppid, std::os::unix::process::parent_id());
        assert!(!p.args.is_empty());
        assert!(all.len() > 10);
    }

    /// The record layout (module `kinfo`) agrees with what proc_pidinfo
    /// says about this test's own process, which it's allowed to ask.
    #[test]
    fn record_layout_matches_proc_pidinfo() {
        let me = std::process::id();
        let records = all_records();
        let r = records.iter().find(|r| r.pid == me).expect("own record");
        // SAFETY: proc_bsdinfo is plain data, so all zeroes is valid.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as c_int;
        // SAFETY: `info` is a live proc_bsdinfo and `size` its exact size;
        // the call writes at most that many bytes into it.
        let got = unsafe {
            libc::proc_pidinfo(
                me as c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&raw mut info).cast::<c_void>(),
                size,
            )
        };
        assert_eq!(got, size);
        assert_eq!(r.ppid, info.pbi_ppid);
        assert_eq!(r.tdev, info.e_tdev);
        assert_eq!(r.start_secs, info.pbi_start_tvsec as i64);
        // The record's short name has room for one more letter.
        assert!(r.comm.starts_with(&c_text(&info.pbi_comm)));
    }

    #[test]
    fn odd_record_buffers_give_nothing() {
        assert!(parse_records(&[]).is_empty());
        assert!(parse_records(&[0; kinfo::SIZE + 1]).is_empty());
        assert_eq!(parse_records(&[0; kinfo::SIZE * 2]).len(), 2);
    }

    /// Compares this reading with `ps` field by field on the real machine.
    /// Run by hand: cargo test --lib matches_ps -- --ignored --nocapture
    #[test]
    #[ignore]
    fn matches_ps() {
        use std::collections::HashMap;
        use std::time::Instant;
        let runs = 20;
        let t = Instant::now();
        for _ in 0..runs {
            std::hint::black_box(super::super::read_with_ps());
        }
        let with_ps = t.elapsed() / runs;
        let t = Instant::now();
        for _ in 0..runs {
            std::hint::black_box(read());
        }
        let direct = t.elapsed() / runs;
        println!("time per listing: ps {with_ps:?}, direct {direct:?}");
        let ps: HashMap<u32, Proc> = super::super::read_with_ps()
            .into_iter()
            .map(|p| (p.pid, p))
            .collect();
        let ours: HashMap<u32, Proc> = read().into_iter().map(|p| (p.pid, p)).collect();
        println!("ps: {} processes, direct: {}", ps.len(), ours.len());
        let mut bad = 0;
        for (pid, a) in &ps {
            let Some(b) = ours.get(pid) else {
                println!("only in ps: {pid} {}", a.args);
                continue;
            };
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
            if a.args != b.args {
                diffs.push(format!("args {:?} vs {:?}", a.args, b.args));
            }
            if a.elapsed.abs_diff(b.elapsed) > 2 {
                diffs.push(format!("elapsed {} vs {}", a.elapsed, b.elapsed));
            }
            if !diffs.is_empty() {
                bad += 1;
                println!("{pid}: {}", diffs.join("; "));
            }
        }
        for pid in ours.keys().filter(|p| !ps.contains_key(p)) {
            println!("only direct: {pid} {}", ours[pid].args);
        }
        println!("{bad} processes differ");
    }
}

/// Property tests: proptest makes up hundreds of inputs and checks rules
/// that must hold for all of them. A command line can hold anything, so no
/// buffer the system hands back may crash flockbar.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn any_buffer_is_read_or_refused_without_panicking(data in any::<Vec<u8>>()) {
            let _ = parse_procargs(&data);
            let _ = parse_records(&data);
        }

        /// The words written come back, and the environment after them
        /// never does. (The first word can't be empty: it would look like
        /// the zero bytes after the program's path, for `ps` too.)
        #[test]
        fn command_line_round_trips(
            path in "[^\u{0}]{1,40}",
            first in "[^\u{0}]{1,20}",
            more in prop::collection::vec("[^\u{0}]{0,20}", 0..5),
            env in prop::collection::vec("[A-Z]{1,5}=[^\u{0}]{0,10}", 0..4),
        ) {
            let words: Vec<String> = std::iter::once(first).chain(more).collect();
            let mut b = (words.len() as i32).to_ne_bytes().to_vec();
            b.extend_from_slice(path.as_bytes());
            b.extend_from_slice(&[0, 0]);
            for w in words.iter().chain(&env) {
                b.extend_from_slice(w.as_bytes());
                b.push(0);
            }
            prop_assert_eq!(parse_procargs(&b).unwrap(), words);
        }
    }
}
