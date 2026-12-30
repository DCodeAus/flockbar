//! The shape of `flockbar --json`, pinned.
//!
//! WHY THIS EXISTS
//!   People write scripts and tools on top of `flockbar --json` (a status
//!   bar widget, a "kill stuck sessions" script, a dashboard). Renaming or
//!   removing a field, or changing its type, silently breaks those scripts.
//!   This test lists every field each session has, and its type. If you
//!   change the output on purpose, this test fails until you update the
//!   list here too, which is your reminder to:
//!     * prefer adding a field over renaming or removing one;
//!     * mention the change in the release notes / README, since it can
//!       break someone's script.
//!   Adding a field still fails here (so the list stays complete), but it's
//!   the safe kind of change: just add it below.
//!
//! Run just these with: cargo test --test json_contract

mod common;

use common::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Every top-level field of a session in `--json`, and the JSON type(s) it
/// may have. `cpu_percent` and `memory_bytes` come from `usage` (flattened
/// into the session); `host` is deliberately left out of the output.
const FIELDS: &[(&str, &[&str])] = &[
    ("pid", &["number"]),
    // Added with helper agents: the session that started this one, or null.
    ("parent_pid", &["number", "null"]),
    ("agent", &["string"]),
    ("agent_name", &["string"]),
    ("app", &["string"]),
    ("tty", &["string", "null"]),
    ("status", &["string"]),
    ("name", &["string"]),
    ("cwd", &["string"]),
    ("project", &["string"]),
    ("project_dir", &["string"]),
    ("uptime_secs", &["number"]),
    ("version", &["string"]),
    ("kind", &["string"]),
    ("entrypoint", &["string"]),
    ("session_id", &["string"]),
    ("cpu_percent", &["number"]),
    ("memory_bytes", &["number"]),
];

fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Check one session object against FIELDS: exactly those keys, each of an
/// allowed type.
fn check(session: &Value) {
    let obj = session
        .as_object()
        .unwrap_or_else(|| panic!("a session should be a JSON object: {session}"));
    let got: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
    let want: BTreeSet<&str> = FIELDS.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        got, want,
        "the fields of a --json session changed; see the note at the top of tests/json_contract.rs"
    );
    for (key, types) in FIELDS {
        let t = type_of(&obj[*key]);
        assert!(
            types.contains(&t),
            "--json field {key:?} is now a {t}, was {types:?}; see the note at the top of this file"
        );
    }
    // Numbers that are counts or ids are whole and never negative.
    for key in ["pid", "uptime_secs", "memory_bytes"] {
        assert!(
            obj[key].is_u64(),
            "{key} should be a whole number: {}",
            obj[key]
        );
    }
}

/// The library's Session, serialised the way main.rs does for --json.
/// Runs everywhere, with no processes involved.
#[test]
fn session_fields_are_pinned() {
    let s = flockbar::Session {
        pid: 42,
        parent_pid: None,
        agent: "claude".into(),
        agent_name: "Claude Code".into(),
        app: "Ghostty".into(),
        tty: Some("ttys004".into()),
        status: "busy".into(),
        name: "Add login page".into(),
        cwd: "/Users/sam/code/app".into(),
        project: "app".into(),
        project_dir: "/Users/sam/code/app".into(),
        uptime_secs: 75,
        version: "2.1.0".into(),
        kind: "interactive".into(),
        entrypoint: "cli".into(),
        session_id: "abc".into(),
        usage: flockbar::usage::Usage {
            cpu_percent: 12.5,
            memory_bytes: 1024,
        },
        host: flockbar::host::Host {
            label: "Ghostty".into(),
            app_pid: Some(1),
            ..Default::default()
        },
    };
    let v = serde_json::to_value(vec![s.clone()]).unwrap();
    check(&v[0]);
    // A session with no terminal has `"tty": null`, not a missing field.
    let no_tty = flockbar::Session { tty: None, ..s };
    let v = serde_json::to_value(&no_tty).unwrap();
    check(&v);
    assert_eq!(v["tty"], Value::Null);
    // A session nobody started has `"parent_pid": null`; a helper agent
    // names the session that started it.
    assert_eq!(v["parent_pid"], Value::Null);
    let helper = flockbar::Session {
        pid: 43,
        parent_pid: Some(42),
        ..no_tty
    };
    let v = serde_json::to_value(&helper).unwrap();
    check(&v);
    assert_eq!(v["parent_pid"], 42);
}

/// The real program's output, with a stand-in Claude Code session.
#[test]
fn real_output_matches_the_pinned_fields() {
    let mut scene = Scene::new("contract");
    let here = scene.folder("work");
    let Some((pid, started)) = scene.start("claude", &here, &[]) else {
        return;
    };
    scene.status_file(
        pid,
        &json!({"pid": pid, "status": "idle", "name": "contract", "startedAt": started}),
    );
    let sessions = scene.json_until(&[], |s| by_pid(s, pid).is_some());
    // Every session printed (the stand-in and any real ones) has the same
    // shape.
    for s in &sessions {
        check(s);
    }
    let mine = by_pid(&sessions, pid).unwrap();
    assert_eq!(mine["status"], "idle");
}

/// A status Claude Code added later ("waiting": blocked on you, at a
/// permission prompt, say) comes through as the same raw string, so the
/// contract doesn't change, and the table shows it. (Its count in the
/// footer is checked in table.rs: here the stand-in may be drawn as a
/// helper of a real session, and helpers aren't counted.)
#[test]
fn a_waiting_status_is_passed_through_as_it_is() {
    let mut scene = Scene::new("contract-waiting");
    let here = scene.folder("work");
    let Some((pid, started)) = scene.start("claude", &here, &[]) else {
        return;
    };
    scene.status_file(
        pid,
        &json!({"pid": pid, "status": "waiting", "name": "needs a yes", "startedAt": started}),
    );
    let sessions = scene.json_until(&[], |s| by_pid(s, pid).is_some());
    let mine = by_pid(&sessions, pid).unwrap();
    check(mine);
    assert_eq!(mine["status"], "waiting");
    let table = scene.table_until(&[], |t| t.contains("needs a yes"));
    assert!(table.contains("waiting"), "{table}");
}
