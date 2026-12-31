//! Fuzz testing entry points: one per parser of text that other programs
//! control (Claude Code's status files, local model servers' replies,
//! `docker` and `ps` output, `.git` files, macOS tools' output, the
//! process lists macOS and Linux hand over, timeline files and
//! `flockbar:` links), plus the cleaner that makes such text safe to show.
//!
//! Each function takes any bytes, runs them through the parsers and checks
//! a few rules that must always hold (above all: no crash). They're used
//! two ways:
//!   * the fuzz targets in fuzz/ (cargo-fuzz, needs nightly Rust), which
//!     call them with millions of generated inputs, guided by which code
//!     each input reaches. This module is built for them only with the
//!     `fuzzing` feature, so it isn't part of the library's normal API;
//!   * the property tests at the bottom of this file, which feed them
//!     random bytes in an ordinary `cargo test`, so every pull request
//!     checks the same rules on stable Rust.
//!
//! The text is read the way flockbar reads it for real: command output and
//! server replies with any invalid UTF-8 replaced (from_utf8_lossy).

use crate::text::{is_unsafe, safe_text};
use crate::{agents, containers, models, procs, project, session_link, sessions, timeline, usage};
use std::borrow::Cow;

fn text(data: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(data)
}

/// Does this text contain nothing a terminal would act on?
fn is_clean(s: &str) -> bool {
    !s.chars().any(is_unsafe)
}

/// A Claude Code status file (`~/.claude/sessions/<pid>.json`).
pub fn status_file(data: &[u8]) {
    let t = text(data);
    if let Some(f) = sessions::parse(&t) {
        // Absurd times must not trip the "does this file belong to this
        // process?" arithmetic.
        for (now, elapsed) in [(0, 0), (u64::MAX, 0), (0, u64::MAX), (u64::MAX, u64::MAX)] {
            let _ = sessions::belongs_to(&f, now, elapsed);
        }
        for s in [&f.name, &f.cwd, &f.status, &f.version]
            .into_iter()
            .flatten()
        {
            assert!(is_clean(&safe_text(s)));
        }
    }
}

/// A local model server's reply (Ollama, LM Studio v1 and v0, llama.cpp),
/// and a server's command line (where its `--port` is read from).
pub fn model_replies(data: &[u8]) {
    let t = text(data);
    let parsed = [
        models::parse_ollama(&t),
        models::parse_lmstudio_v1(&t),
        models::parse_lmstudio_v0(&t),
        models::parse_llamacpp(&t),
    ];
    if let Some(llama) = &parsed[3] {
        // llama.cpp names are shown without their folder.
        for m in llama {
            assert!(!m.name.contains(['/', '\\']), "{:?}", m.name);
        }
    }
    for list in parsed.into_iter().flatten() {
        let server = models::ModelServer {
            kind: "ollama".into(),
            name: "Ollama".into(),
            pid: 1,
            usage: Default::default(),
            models: Some(list),
            note: None,
        };
        // The line shown under the table must be safe to print.
        let line = models::describe(&server);
        assert!(is_clean(&line), "{line:?}");
    }
    if let Some(port) = models::flag_value(&t, "--port") {
        assert!(!port.contains(char::is_whitespace), "{port:?}");
    }
}

/// `docker ps`, `docker top` and `docker inspect` output.
pub fn docker_output(data: &[u8]) {
    let t = text(data);
    for c in containers::parse_ps(&t) {
        // Only the first of several names is kept.
        assert!(!c.name.contains(','), "{:?}", c.name);
    }
    for p in containers::parse_top(&t) {
        assert!(
            !p.args.is_empty() && p.args.trim() == p.args,
            "{:?}",
            p.args
        );
        assert!(!p.name.contains('/'), "{:?}", p.name);
        let _ = agents::identify(&p);
    }
    for (id, dir) in containers::parse_inspect(&t) {
        assert!(!id.is_empty() && !id.contains(['\n', ' ']), "{id:?}");
        assert_eq!(dir.trim(), dir);
    }
}

/// `ps` output: the short columns, the full command lines, and the
/// elapsed-time format on its own.
pub fn ps_output(data: &[u8]) {
    let t = text(data);
    let args = procs::parse_ps_args(&t);
    for line in t.lines() {
        if let Some(p) = procs::parse_ps_line(line, &args) {
            assert!(!p.name.contains('/'), "{:?}", p.name);
            assert!(!matches!(p.tty.as_deref(), Some("??" | "?" | "-")));
            let _ = agents::identify(&p);
        }
    }
    for word in t.split_whitespace() {
        let _ = procs::parse_etime(word);
    }
}

/// `safe_text`, the cleaner every piece of outside text goes through
/// before it's shown.
pub fn text_sanitiser(data: &[u8]) {
    let t = text(data);
    let out = safe_text(&t);
    assert!(is_clean(&out), "{out:?}");
    // One "?" per character replaced: nothing added or dropped.
    assert_eq!(out.chars().count(), t.chars().count());
    // Clean text comes back as it was, without copying.
    assert_eq!(matches!(out, Cow::Borrowed(_)), is_clean(&t));
    // Cleaning twice changes nothing more.
    assert_eq!(safe_text(&out), out);
}

/// A `.git` file in a project folder (a worktree's pointer to its main
/// repository).
pub fn git_file(data: &[u8]) {
    let t = text(data);
    if let Some(main) = project::main_repo_from_git_file(&t) {
        assert!(!main.contains(['\n', '\r']), "{main:?}");
        let _ = project::name(&main);
    }
}

/// macOS tools' output: `ioreg` (GPU use), `pmset -g batt` and
/// `pmset -g therm`.
pub fn system_tools(data: &[u8]) {
    let t = text(data);
    if let Some(g) = usage::parse_ioreg_gpu(&t) {
        assert!((0.0..=100.0).contains(&g), "{g}");
    }
    if let Some(b) = usage::parse_pmset_batt(&t) {
        assert!(b.percent <= 100, "{}", b.percent);
        let _ = usage::battery_text(&b);
    }
    // None (heat unknown) is fine for garbage; a value must be one of the
    // two shapes, with only digits for the level.
    if let Some(therm) = usage::parse_pmset_therm(&t) {
        let level = therm
            .strip_prefix("warning (")
            .and_then(|r| r.strip_suffix(')'));
        assert!(
            therm == "normal"
                || level.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "{therm:?}"
        );
    }
}

/// macOS's list of every process (`KERN_PROC_ALL`): fixed-size records,
/// read byte by byte. Only built on macOS (the code that reads them uses
/// macOS's own system calls); elsewhere this does nothing.
pub fn mac_records(data: &[u8]) {
    #[cfg(target_os = "macos")]
    {
        use procs::macos::{kinfo, parse_records};
        let records = parse_records(data);
        // A whole number of records, or none at all (then `ps` is used).
        let whole = !data.is_empty() && data.len().is_multiple_of(kinfo::SIZE);
        let expected = if whole { data.len() / kinfo::SIZE } else { 0 };
        assert_eq!(records.len(), expected);
        for r in &records {
            // The name comes from its own 17-byte field and stops at the
            // first zero byte.
            assert!(!r.comm.contains('\0'), "{:?}", r.comm);
            assert!(r.comm.chars().count() <= kinfo::COMM_LEN, "{:?}", r.comm);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = data;
}

/// A process's command line on macOS (`KERN_PROCARGS2`): the number of
/// words, the program's path, the words, then its environment variables,
/// which must never be read. Only built on macOS; elsewhere this does
/// nothing.
pub fn mac_procargs(data: &[u8]) {
    #[cfg(target_os = "macos")]
    {
        use procs::macos::parse_procargs;
        if let Some(words) = parse_procargs(data) {
            // Exactly as many words as the count at the start says: never
            // a string from the environment after them.
            let argc = i32::from_ne_bytes(data[..4].try_into().unwrap());
            assert_eq!(Ok(words.len()), usize::try_from(argc));
            // The same words, found the simplest possible way: after the
            // path and its zero bytes, the first `argc` zero-ended strings.
            // Each must end inside the buffer.
            let rest = &data[4..];
            let path_end = rest.iter().position(|&b| b == 0).unwrap();
            let start = path_end + rest[path_end..].iter().take_while(|&&b| b == 0).count();
            let mut at = start;
            for w in &words {
                let end = at + rest[at..].iter().position(|&b| b == 0).unwrap();
                assert_eq!(*w, String::from_utf8_lossy(&rest[at..end]));
                at = end + 1;
            }
            assert!(at <= rest.len());
        }
        // A buffer built from the input, with words and an environment
        // known in advance: the words come back exactly, and the
        // environment never does. (Words can't be empty, as for `ps`: an
        // empty first word looks like the zero bytes after the path.)
        let mut parts = data.split(|&b| b == 0).filter(|p| !p.is_empty());
        let count = data.first().map_or(0, |b| usize::from(b % 6));
        let words: Vec<&[u8]> = parts.by_ref().take(count).collect();
        let env: Vec<&[u8]> = parts.collect();
        if !words.is_empty() {
            let mut b = i32::try_from(words.len()).unwrap().to_ne_bytes().to_vec();
            b.extend_from_slice(b"/bin/program\0\0");
            for w in words.iter().chain(&env) {
                b.extend_from_slice(w);
                b.push(0);
            }
            let want: Vec<String> = words
                .iter()
                .map(|w| String::from_utf8_lossy(w).into_owned())
                .collect();
            assert_eq!(parse_procargs(&b), Some(want));
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = data;
}

/// Linux's /proc files: a process's `stat` line (and the terminal number
/// in it), `uptime` and `cmdline`.
pub fn linux_proc(data: &[u8]) {
    use procs::linux;
    let t = text(data);
    let stat = linux::parse_stat_bytes(data);
    assert_eq!(stat, linux::parse_stat(&t));
    if let Some(s) = &stat {
        assert!(!s.state.is_whitespace());
        check_tty(s.tty_nr);
        for uptime in [0.0, 1.5, 1e300, f64::MAX, f64::NAN] {
            for hz in [0, 1, 100, u64::MAX] {
                let _ = linux::elapsed(uptime, s.start_ticks, hz);
            }
        }
    }
    // Any number can turn up as a terminal's device number.
    if let Some(first) = data.get(..4) {
        check_tty(u32::from_ne_bytes(first.try_into().unwrap()));
    }
    if let Some(up) = linux::parse_uptime(&t) {
        assert!(up.is_finite() && up >= 0.0, "{up}");
        let _ = linux::elapsed(up, u64::MAX, 1);
    }
    // A command line is never shown empty (kernel threads get "[name]").
    let args = linux::join_cmdline(data, "kthreadd");
    assert!(!args.is_empty() && args.trim() == args, "{args:?}");
}

/// A Linux terminal's name from its device number: none for 0, and only
/// the shapes `ps` shows.
fn check_tty(tty_nr: u32) {
    match procs::linux::tty_name(tty_nr) {
        None => {}
        Some(name) => {
            assert_ne!(tty_nr, 0);
            assert!(
                ["pts/", "tty"].iter().any(|p| name.starts_with(p)),
                "{name:?}"
            );
        }
    }
}

/// A day's timeline file (one JSON event per line). It's written by
/// Flockbar, but may be cut short by a crash, edited by hand, or written
/// by a newer version with kinds of event this one doesn't know.
pub fn timeline_file(data: &[u8]) {
    let t = text(data);
    let (events, skipped) = timeline::parse_counting(&t);
    // Every line that isn't blank is either read or counted as skipped:
    // a bad line is never fatal to the rest.
    let lines = t.lines().map(str::trim).filter(|l| !l.is_empty()).count();
    assert_eq!(events.len() + skipped.total(), lines);
    assert_eq!(timeline::parse(&t), events);
    // An event written back out reads back the same.
    for e in events.iter().take(16) {
        let line = serde_json::to_string(e).unwrap();
        assert_eq!(timeline::parse(&line), std::slice::from_ref(e));
    }
    // Any kind of event: one this version knows is read, any other is
    // counted as "from a newer version", never as unreadable.
    for kind in t.lines().take(8) {
        let line = serde_json::json!({"t": 1, "ev": kind, "key": "a"}).to_string();
        let (read, skipped) = timeline::parse_counting(&line);
        assert_eq!(read.len() + skipped.newer, 1, "{line}");
        assert_eq!(skipped.unreadable, 0, "{line}");
    }
    // Totals for the day, with any times in the file, don't crash.
    for until in [None, Some(0), Some(i64::MIN), Some(i64::MAX)] {
        for s in timeline::summarise(&events, until) {
            let _ = timeline::summary_text(&s);
        }
    }
}

/// A `flockbar:session/<pid>` link, as Windows hands it to the tray app
/// when a notification is clicked, and the registry's record of which
/// program opens such links.
pub fn session_link(data: &[u8]) {
    let t = text(data);
    for s in std::iter::once(&*t).chain(t.split_whitespace()) {
        if let Some(pid) = session_link::parse(s) {
            // Only the shape `link` makes is accepted: any capitals, maybe
            // a "/" on the end, and (harmlessly) zeros before the number.
            assert_ne!(pid, 0);
            let digits = s.split_once("session/").unwrap().1;
            let digits = digits.strip_suffix('/').unwrap_or(digits);
            let canonical = format!("{}:session/{}", &s[..8], digits.trim_start_matches('0'));
            let link = session_link::link(pid);
            assert!(canonical.eq_ignore_ascii_case(&link), "{s:?}");
        }
    }
    let words: Vec<String> = t.split_whitespace().map(String::from).collect();
    let _ = session_link::from_args(&words);
    let flagged = [session_link::OPEN_FLAG.to_string(), t.to_string()];
    assert_eq!(
        session_link::from_args(&flagged),
        Some(session_link::parse(&t))
    );
    if let Some(v) = session_link::reg_default_value(&t) {
        assert!(!v.is_empty() && v.trim() == v, "{v:?}");
    }
    let (command, exe) = t.split_once('|').unwrap_or((&t, ""));
    let _ = session_link::opens_this_copy(command, exe);
    // The command install.ps1 writes for a program always matches it.
    if !exe.trim().is_empty() && !exe.contains('"') {
        let written = format!("\"{exe}\" {} \"%1\"", session_link::OPEN_FLAG);
        assert!(session_link::opens_this_copy(&written, exe), "{written:?}");
    }
}

/// The same checks on random input in an ordinary `cargo test`: random
/// bytes, and random text (which reaches the parsers' later steps more
/// often than random bytes do).
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    fn bytes() -> impl Strategy<Value = Vec<u8>> {
        prop::collection::vec(any::<u8>(), 0..512)
    }

    proptest! {
        #[test]
        fn status_file_with_any_input(b in bytes(), s in any::<String>()) {
            status_file(&b);
            status_file(s.as_bytes());
        }

        #[test]
        fn model_replies_with_any_input(b in bytes(), s in any::<String>()) {
            model_replies(&b);
            model_replies(s.as_bytes());
        }

        #[test]
        fn docker_output_with_any_input(b in bytes(), s in any::<String>()) {
            docker_output(&b);
            docker_output(s.as_bytes());
        }

        #[test]
        fn ps_output_with_any_input(b in bytes(), s in any::<String>()) {
            ps_output(&b);
            ps_output(s.as_bytes());
        }

        #[test]
        fn text_sanitiser_with_any_input(b in bytes(), s in any::<String>()) {
            text_sanitiser(&b);
            text_sanitiser(s.as_bytes());
        }

        #[test]
        fn git_file_with_any_input(b in bytes(), s in any::<String>()) {
            git_file(&b);
            git_file(s.as_bytes());
        }

        #[test]
        fn system_tools_with_any_input(b in bytes(), s in any::<String>()) {
            system_tools(&b);
            system_tools(s.as_bytes());
        }

        #[test]
        fn mac_records_with_any_input(b in bytes(), n in 0usize..3) {
            mac_records(&b);
            // Whole records, which random bytes almost never are.
            let mut whole = b.repeat(648 * n / b.len().max(1) + 1);
            whole.resize(648 * n, 0);
            mac_records(&whole);
        }

        #[test]
        fn mac_procargs_with_any_input(b in bytes(), s in any::<String>()) {
            mac_procargs(&b);
            mac_procargs(s.as_bytes());
        }

        #[test]
        fn linux_proc_with_any_input(b in bytes(), s in any::<String>()) {
            linux_proc(&b);
            linux_proc(s.as_bytes());
        }

        #[test]
        fn timeline_file_with_any_input(b in bytes(), s in any::<String>()) {
            timeline_file(&b);
            timeline_file(s.as_bytes());
        }

        /// Lines shaped like events, with any time and mostly kinds this
        /// version knows.
        #[test]
        fn timeline_file_with_any_event(
            lines in prop::collection::vec(
                (
                    any::<i64>(),
                    prop_oneof![
                        4 => "(app_start|started|busy|idle|waiting|ended|full)",
                        1 => "[a-z_]{0,10}",
                    ],
                    "[a-c]{0,1}",
                ),
                0..8,
            ),
        ) {
            let text: String = lines
                .iter()
                .map(|(t, ev, key)| format!("{{\"t\":{t},\"ev\":\"{ev}\",\"key\":\"{key}\"}}\n"))
                .collect();
            timeline_file(text.as_bytes());
        }

        #[test]
        fn session_link_with_any_input(b in bytes(), s in any::<String>()) {
            session_link(&b);
            session_link(s.as_bytes());
        }
    }

    /// Found by the timeline check: times far apart in a hand-edited file
    /// overflowed the busy and waiting totals.
    #[test]
    fn timeline_with_extreme_times() {
        let text = "{\"t\":-9223372036854775808,\"ev\":\"busy\",\"key\":\"a\"}\n\
                    {\"t\":9223372036854775807,\"ev\":\"idle\",\"key\":\"a\"}\n";
        timeline_file(text.as_bytes());
        let s = &timeline::summarise(&timeline::parse(text), None)[0];
        assert_eq!(s.busy_secs, i64::MAX as u64);
    }

    /// Found by the session_link fuzz target: zeros before the number
    /// are accepted (the same session), which the check now allows.
    #[test]
    fn session_link_with_leading_zeros() {
        session_link(b"FLOCKBAR:session/01/");
        assert_eq!(crate::session_link::parse("FLOCKBAR:session/01/"), Some(1));
    }

    /// Every seed input in fuzz/corpus passes too, so a seed that breaks
    /// a rule is caught here before the weekly fuzz run.
    #[test]
    fn seed_corpus_passes() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/corpus");
        type Check = fn(&[u8]);
        let targets: [(&str, Check); 12] = [
            ("status_file", status_file),
            ("model_replies", model_replies),
            ("docker_output", docker_output),
            ("ps_output", ps_output),
            ("text_sanitiser", text_sanitiser),
            ("git_file", git_file),
            ("system_tools", system_tools),
            ("mac_records", mac_records),
            ("mac_procargs", mac_procargs),
            ("linux_proc", linux_proc),
            ("timeline_file", timeline_file),
            ("session_link", session_link),
        ];
        for (name, check) in targets {
            let dir = root.join(name);
            let seeds: Vec<_> = std::fs::read_dir(&dir)
                .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("seed-"))
                })
                .collect();
            assert!(!seeds.is_empty(), "no seeds for {name}");
            for seed in seeds {
                check(&std::fs::read(&seed).unwrap());
            }
        }
    }
}
