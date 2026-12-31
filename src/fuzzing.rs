//! Fuzz testing entry points: one per parser of text that other programs
//! control (Claude Code's status files, local model servers' replies,
//! `docker` and `ps` output, `.git` files, macOS tools' output), plus the
//! cleaner that makes such text safe to show.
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
use crate::{agents, containers, models, procs, project, sessions, usage};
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
    }

    /// Every seed input in fuzz/corpus passes too, so a seed that breaks
    /// a rule is caught here before the weekly fuzz run.
    #[test]
    fn seed_corpus_passes() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/corpus");
        type Check = fn(&[u8]);
        let targets: [(&str, Check); 7] = [
            ("status_file", status_file),
            ("model_replies", model_replies),
            ("docker_output", docker_output),
            ("ps_output", ps_output),
            ("text_sanitiser", text_sanitiser),
            ("git_file", git_file),
            ("system_tools", system_tools),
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
