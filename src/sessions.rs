//! Claude Code's own status files.
//!
//! Each running Claude Code session keeps a small JSON file at
//! `~/.claude/sessions/<pid>.json` with its name, busy/idle status, folder
//! and version. This is Claude Code's internal format, not a public API, so
//! every field is optional: if it changes we show blanks instead of failing.

use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;

/// Every field is read on its own and leniently: one with an unexpected
/// type (say `"status": 1`) is treated as missing, rather than making the
/// whole file unreadable and the session lose its name and status.
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SessionFile {
    #[serde(default, deserialize_with = "text")]
    pub session_id: Option<String>,
    #[serde(default, deserialize_with = "text")]
    pub cwd: Option<String>,
    /// When the session started, in milliseconds since 1970.
    #[serde(default, deserialize_with = "whole_number")]
    pub started_at: Option<u64>,
    #[serde(default, deserialize_with = "text")]
    pub version: Option<String>,
    #[serde(default, deserialize_with = "text")]
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "text")]
    pub entrypoint: Option<String>,
    #[serde(default, deserialize_with = "text")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "text")]
    pub status: Option<String>,
}

/// A text field: its text if it is text, otherwise (a number, a list,
/// null...) as if it weren't there.
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Some(s),
        _ => None,
    })
}

/// A whole-number field (a time in milliseconds): its value if it is a
/// whole number from 0 up, otherwise as if it weren't there.
fn whole_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_u64())
}

/// The largest status file we'll open. Real ones are under 1 KB; anything
/// bigger is skipped, so a huge file dropped in this folder can't make us
/// use lots of memory. (`flockbar doctor` uses the same limit.)
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Read every `<pid>.json` in the sessions folder.
///
/// Only the .json files are opened. The `.key` files beside them are private
/// to Claude Code and are deliberately left alone.
pub fn read_all() -> HashMap<u32, SessionFile> {
    let mut map = HashMap::new();
    let Some(dir) = sessions_dir() else {
        return map;
    };
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) => {
            // No folder just means no Claude Code sessions yet.
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::debug::log!("status files: couldn't list {} ({e})", dir.display());
            }
            return map;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(pid) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(pid_from_stem)
        else {
            continue;
        };
        // The debug log (see debug.rs) names the file, never what's in it,
        // and mentions each skip once, not on every refresh.
        let name = || path.file_name().unwrap_or_default().to_string_lossy();
        let first = |reason| crate::debug::enabled() && crate::debug::first_time(pid, reason);
        // Skip anything too big (see MAX_FILE_BYTES).
        match entry.metadata() {
            Ok(m) if m.len() > MAX_FILE_BYTES => {
                if first("too big") {
                    crate::debug::log!(
                        "status files: skipped {}: too big ({} bytes, limit {MAX_FILE_BYTES})",
                        name(),
                        m.len()
                    );
                }
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                if first("metadata") {
                    crate::debug::log!("status files: skipped {}: can't look at it ({e})", name());
                }
                continue;
            }
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => match parse(&text) {
                Some(file) => {
                    map.insert(pid, file);
                }
                None => {
                    if first("not an object") {
                        crate::debug::log!(
                            "status files: skipped {}: not a JSON object (half-written?)",
                            name()
                        );
                    }
                }
            },
            Err(e) => {
                if first("unreadable") {
                    crate::debug::log!("status files: skipped {}: unreadable ({e})", name());
                }
            }
        }
    }
    map
}

/// The process id in a status file's name ("12345" for 12345.json), or
/// None if the name isn't one. Claude Code writes the id in plain digits,
/// so only that is accepted: "+42", "0042" or " 42" would otherwise read
/// as 42 and pin a stray file on whatever process has that id.
pub fn pid_from_stem(stem: &str) -> Option<u32> {
    let canonical = !stem.is_empty()
        && stem.bytes().all(|b| b.is_ascii_digit())
        && (stem == "0" || !stem.starts_with('0'));
    canonical.then(|| stem.parse().ok()).flatten()
}

/// Read one status file's text. None if it isn't a JSON object (a
/// half-written file, say). Inside the object each field is read on its
/// own (see SessionFile), so an odd field only blanks that field.
/// `flockbar doctor` uses this too, so both agree on which files are
/// readable.
pub fn parse(text: &str) -> Option<SessionFile> {
    // Some Windows tools put an invisible "BOM" marker at the start of a
    // file; JSON readers reject it, so skip past it (one shared helper).
    let value: serde_json::Value = serde_json::from_str(crate::text::strip_bom(text)).ok()?;
    // Only an object is a status file. (Without this check, a list such
    // as `[]` would be read as a file with every field missing.)
    if !value.is_object() {
        return None;
    }
    SessionFile::deserialize(value).ok()
}

/// Where Claude Code keeps its config. Honours CLAUDE_CONFIG_DIR, which
/// Claude Code itself uses, so a custom location still works.
pub fn sessions_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        return Some(PathBuf::from(d).join("sessions"));
    }
    home_dir().map(|h| PathBuf::from(h).join(".claude").join("sessions"))
}

/// The user's home folder: $HOME on macOS/Linux, %USERPROFILE% on Windows
/// (e.g. C:\Users\you), which is where Claude Code puts .claude there.
pub fn home_dir() -> Option<String> {
    ["HOME", "USERPROFILE"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|h| !h.is_empty())
}

/// Does this file really belong to the process with the same id?
///
/// Process ids get reused. A file left behind by a session that crashed
/// could otherwise be pinned on an unrelated new process. So we compare the
/// start time written in the file with the start time worked out from how
/// long the process has been running, allowing two minutes of slack.
pub fn belongs_to(file: &SessionFile, now_secs: u64, elapsed_secs: u64) -> bool {
    match file.started_at {
        Some(ms) => {
            let started = ms / 1000;
            let expected = now_secs.saturating_sub(elapsed_secs);
            started.abs_diff(expected) <= 120
        }
        // Older versions may not record a start time; trust them.
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(started_at: Option<u64>) -> SessionFile {
        SessionFile {
            started_at,
            ..Default::default()
        }
    }

    #[test]
    fn start_time_matching() {
        let now = 1_800_000_000;
        // Running 1 hour, file says it started 1 hour ago (+5s jitter).
        assert!(belongs_to(&file(Some((now - 3600 + 5) * 1000)), now, 3600));
        // Same pid, but the file is from a session 30 days ago: pid reused.
        assert!(!belongs_to(
            &file(Some((now - 30 * 86400) * 1000)),
            now,
            3600
        ));
        // No start time recorded: accept.
        assert!(belongs_to(&file(None), now, 3600));
    }

    #[test]
    fn parses_real_shape_and_ignores_unknown_fields() {
        let json = r#"{"pid":1,"sessionId":"abc","cwd":"/tmp","startedAt":5,
            "version":"2.1.0","kind":"interactive","entrypoint":"cli",
            "name":"Fix tests","status":"busy","somethingNew":[1,2,3]}"#;
        let f: SessionFile = serde_json::from_str(json).unwrap();
        assert_eq!(f.name.as_deref(), Some("Fix tests"));
        assert_eq!(f.status.as_deref(), Some("busy"));
        assert_eq!(f.started_at, Some(5));

        let empty: SessionFile = serde_json::from_str("{}").unwrap();
        assert!(empty.name.is_none());
    }

    #[test]
    fn an_odd_field_only_blanks_that_field() {
        let f = parse(
            r#"{"name":"Fix tests","status":1,"startedAt":"soon","cwd":null,
               "version":["2"],"kind":{"a":1},"sessionId":"abc"}"#,
        )
        .expect("still readable");
        assert_eq!(f.name.as_deref(), Some("Fix tests"));
        assert_eq!(f.session_id.as_deref(), Some("abc"));
        assert_eq!(f.status, None);
        assert_eq!(f.started_at, None);
        assert_eq!(f.cwd, None);
        assert_eq!(f.version, None);
        assert_eq!(f.kind, None);
        // Negative or fractional times aren't times.
        assert_eq!(parse(r#"{"startedAt":-5}"#).unwrap().started_at, None);
        assert_eq!(parse(r#"{"startedAt":1.5}"#).unwrap().started_at, None);
        // Not an object, or not JSON at all: not a status file.
        for bad in ["[]", "[1,2]", "1", "\"x\"", "null", "", "{", "{\"name\":"] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
        assert!(parse("\u{feff}{}").is_some());
    }

    #[test]
    fn file_names_must_be_plain_process_ids() {
        assert_eq!(pid_from_stem("12345"), Some(12345));
        assert_eq!(pid_from_stem("0"), Some(0));
        for bad in [
            "0042",
            "+42",
            "-42",
            " 42",
            "42 ",
            "",
            "4x",
            "abc",
            "99999999999",
            "٤٢",
        ] {
            assert_eq!(pid_from_stem(bad), None, "{bad:?}");
        }
    }
}

/// Property tests: proptest makes up hundreds of inputs and checks rules
/// that must hold for all of them. The status file is Claude Code's
/// internal format and could change, or be caught half written, so no
/// file content may crash flockbar, and no start time may make the
/// "does this file belong to this process?" check panic.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn any_text_is_read_or_refused_without_panicking(text in any::<String>()) {
            let _ = parse(&text);
            let _ = parse(&format!("\u{feff}{text}"));
        }

        /// Every field written comes back as written; unknown fields are
        /// ignored.
        #[test]
        fn status_file_round_trips(
            session_id in proptest::option::of(any::<String>()),
            cwd in proptest::option::of(any::<String>()),
            started_at in proptest::option::of(any::<u64>()),
            version in proptest::option::of(any::<String>()),
            name in proptest::option::of(any::<String>()),
            status in proptest::option::of(any::<String>()),
            extra in any::<String>(),
        ) {
            let mut v = serde_json::json!({"pid": 1, "somethingNew": extra});
            for (k, val) in [("sessionId", &session_id), ("cwd", &cwd), ("version", &version), ("name", &name), ("status", &status)] {
                if let Some(x) = val { v[k] = x.clone().into(); }
            }
            if let Some(t) = started_at { v["startedAt"] = t.into(); }
            let f: SessionFile = serde_json::from_str(&v.to_string()).unwrap();
            prop_assert_eq!(f.session_id, session_id);
            prop_assert_eq!(f.cwd, cwd);
            prop_assert_eq!(f.started_at, started_at);
            prop_assert_eq!(f.version, version);
            prop_assert_eq!(f.name, name);
            prop_assert_eq!(f.status, status);
        }

        /// A field of any JSON type never stops the others being read.
        #[test]
        fn odd_field_types_never_drop_the_file(
            name in any::<String>(),
            odd in prop_oneof![
                Just(serde_json::json!(null)),
                any::<i64>().prop_map(serde_json::Value::from),
                any::<bool>().prop_map(serde_json::Value::from),
                any::<String>().prop_map(serde_json::Value::from),
                Just(serde_json::json!([1, "x"])),
                Just(serde_json::json!({"a": 1})),
            ],
            field in prop_oneof![Just("status"), Just("startedAt"), Just("cwd"), Just("version"), Just("sessionId")],
        ) {
            let mut v = serde_json::json!({"name": name});
            v[field] = odd;
            let f = parse(&v.to_string()).expect("an object is always read");
            prop_assert_eq!(f.name, Some(name));
        }

        /// Never panics, even for absurd times.
        #[test]
        fn belongs_to_never_panics(started: Option<u64>, now: u64, elapsed: u64) {
            let f = SessionFile { started_at: started, ..Default::default() };
            let _ = belongs_to(&f, now, elapsed);
        }

        /// A file whose start time agrees with the process (to within two
        /// minutes) belongs to it; one that's further out doesn't.
        #[test]
        fn belongs_to_allows_two_minutes(
            now in 1_000_000u64..4_000_000_000,
            elapsed in 0u64..1_000_000,
            off in -400i64..400,
        ) {
            let real_start = now - elapsed;
            let written = (real_start as i64 + off) as u64 * 1000;
            let f = SessionFile { started_at: Some(written), ..Default::default() };
            prop_assert_eq!(belongs_to(&f, now, elapsed), off.abs() <= 120);
        }
    }
}
