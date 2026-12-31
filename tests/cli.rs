//! End-to-end tests of the `flockbar` command line.
//!
//! Each test runs the real program (built by `cargo test`) against a
//! throwaway Claude config folder and harmless stand-in programs named
//! like AI tools, then checks what it prints. See tests/common/mod.rs for
//! how the stand-ins, folders and polling work, and how everything is
//! cleaned up afterwards.
//!
//! The machine running the tests may have real AI sessions open, so the
//! tests pick out their own stand-ins by process id instead of expecting
//! an exact list. Where a test needs exact counts, it uses a tool nobody
//! is likely to be running (Crush) that no other test here uses.
//!
//! Run just these with: cargo test --test cli

mod common;

use common::*;
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Options and messages (no stand-ins needed)
// ---------------------------------------------------------------------------

#[test]
fn help_lists_commands_and_columns() {
    let r = run(&["--help"], &[]);
    assert!(r.ok(), "{r:?}");
    for want in [
        "Usage:",
        "--watch",
        "--json",
        "--agent",
        "--by-project",
        "focus",
        "today",
        "uninstall",
        "Columns:",
        "STATUS",
    ] {
        assert!(
            r.stdout.contains(want),
            "--help lacks {want:?}:\n{}",
            r.stdout
        );
    }
}

#[test]
fn help_describes_newer_options_and_states() {
    // The top-level help: the waiting status, the --folder option, and
    // what the footer counts.
    let r = run(&["--help"], &[]);
    assert!(r.ok(), "{r:?}");
    for want in [
        "waiting = Claude is stuck until you answer",
        "idle = Claude has finished its turn",
        "--folder",
        "at least 0.5",
        "Not with --watch or --by-project",
        "only shown when more than one kind of tool",
    ] {
        assert!(
            r.stdout.contains(want),
            "--help lacks {want:?}:\n{}",
            r.stdout
        );
    }
    // Each subcommand's own help says what it really does.
    for (args, want) in [
        (["today", "--help"], "Keep a timeline of agent activity"),
        (["today", "--help"], "stuck at a prompt"),
        (["focus", "--help"], "jumps to the session that started it"),
        (["focus", "--help"], "tmux"),
        (["uninstall", "--help"], "tray app"),
    ] {
        let r = run(&args, &[]);
        assert!(r.ok(), "{r:?}");
        assert!(
            r.stdout.contains(want),
            "{args:?} lacks {want:?}:\n{}",
            r.stdout
        );
    }
}

#[test]
fn version_matches_the_build() {
    // Release builds are stamped with FLOCKBAR_VERSION; otherwise it's the
    // version in Cargo.toml (the same rule as main.rs).
    let want = option_env!("FLOCKBAR_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    let r = run(&["--version"], &[]);
    assert!(r.ok(), "{r:?}");
    assert_eq!(r.stdout.trim(), format!("flockbar {want}"));
}

#[test]
fn unknown_tool_name_is_explained() {
    // A typo in --agent gets the list of real names, not an empty table.
    let r = run(&["--agent", "nope"], &[]);
    assert_eq!(r.code(), Some(2), "{r:?}");
    assert!(r.stderr.contains("unknown tool 'nope'"), "{}", r.stderr);
    assert!(r.stderr.contains("claude, codex"), "{}", r.stderr);
}

#[test]
fn missing_folder_is_explained() {
    // A typo in --folder gets a message, not an empty table.
    let missing = TempDir::new("no-folder").path().join("not-here");
    let r = run(&["--folder", &missing.to_string_lossy()], &[]);
    assert_eq!(r.code(), Some(2), "{r:?}");
    assert!(r.stderr.contains("can't use folder"), "{}", r.stderr);
}

#[test]
fn options_that_cant_go_together_are_refused() {
    // --json with --watch (or --by-project) makes no sense; clap refuses
    // it with exit code 2 rather than, say, watching forever.
    for args in [["--json", "--watch"], ["--json", "--by-project"]] {
        let r = run(&args, &[]);
        assert_eq!(r.code(), Some(2), "{args:?}: {r:?}");
    }
}

#[test]
fn focus_on_a_pid_that_isnt_a_session_fails_politely() {
    let pid = BOGUS_PID.to_string();
    let r = run(&["focus", &pid], &[]);
    assert_eq!(r.code(), Some(1), "{r:?}");
    assert!(
        r.stderr
            .contains(&format!("No AI coding session with PID {pid} is running")),
        "{}",
        r.stderr
    );
    assert!(r.stdout.is_empty(), "nothing on stdout: {}", r.stdout);

    // Not a number at all: clap's usage error.
    let r = run(&["focus", "abc"], &[]);
    assert_eq!(r.code(), Some(2), "{r:?}");
}

#[test]
fn no_sessions_still_shows_the_machine_line() {
    // Amp is only recognised by its npm package, so nothing on a test
    // machine matches it: the "nothing running" message, then the line
    // about the whole computer.
    let r = run(&["--agent", "amp"], &[]);
    assert!(r.ok(), "{r:?}");
    let lines: Vec<&str> = r.stdout.lines().collect();
    assert_eq!(lines.first(), Some(&"No AI coding sessions running."));
    assert!(
        lines.get(1).is_some_and(|l| l.starts_with("CPU ")),
        "no machine line:\n{}",
        r.stdout
    );
    assert!(!r.stdout.contains('\x1b'), "colour codes in piped output");
}

#[test]
fn json_with_nothing_running_is_an_empty_list() {
    let r = run(&["--json", "--agent", "amp"], &[]);
    assert!(r.ok(), "{r:?}");
    assert_eq!(serde_json::from_str::<Value>(&r.stdout).unwrap(), json!([]));
}

// ---------------------------------------------------------------------------
// Finding sessions
// ---------------------------------------------------------------------------

#[test]
fn claude_session_with_status_file_in_json_and_table() {
    let mut scene = Scene::new("claude");
    let repo = scene.repo("flockbar-it-project");
    let Some((pid, started)) = scene.start("claude", &repo, &[]) else {
        return; // this machine can't run stand-ins (message printed)
    };
    let cwd = repo.join("src");
    let cwd = cwd.to_string_lossy().into_owned();
    scene.status_file(
        pid,
        &json!({
            "pid": pid,
            "sessionId": "it-session-1",
            "cwd": cwd,
            "startedAt": started,
            "version": "9.9.9-test",
            "kind": "interactive",
            "entrypoint": "cli",
            "name": "flockbar-it busy session",
            "status": "busy",
            "aFieldFromTheFuture": [1, 2, 3]
        }),
    );

    // --json: every detail from the status file comes through.
    let sessions = scene.json_until(&[], |s| by_pid(s, pid).is_some());
    let s = by_pid(&sessions, pid).unwrap();
    assert_eq!(s["agent"], "claude");
    assert_eq!(s["agent_name"], "Claude Code");
    assert_eq!(s["status"], "busy");
    assert_eq!(s["name"], "flockbar-it busy session");
    assert_eq!(s["version"], "9.9.9-test");
    assert_eq!(s["kind"], "interactive");
    assert_eq!(s["entrypoint"], "cli");
    assert_eq!(s["session_id"], "it-session-1");
    assert_eq!(s["cwd"], cwd.as_str());
    // The folder is inside a git repository, so that's the project.
    assert_eq!(s["project"], "flockbar-it-project");
    assert!(s["uptime_secs"].as_u64().unwrap() < 600);

    // The table: header, the stand-in's row, footer, machine line.
    let out = scene.table_until(&[], |o| o.contains("flockbar-it busy session"));
    assert!(
        !out.contains('\x1b'),
        "colour codes in piped output:\n{out}"
    );
    let t = parse_table(&out);
    for col in [
        "PID", "APP", "TTY", "STATUS", "CPU", "MEM", "UPTIME", "VERSION", "FOLDER", "NAME",
    ] {
        assert!(t.header.contains(col), "no {col} column: {}", t.header);
    }
    let row = t
        .rows
        .iter()
        .find(|r| r.starts_with(&format!("{pid} ")))
        .unwrap_or_else(|| panic!("no row for pid {pid}:\n{out}"));
    assert_eq!(column(t.header, row, "STATUS"), "busy");
    assert_eq!(column(t.header, row, "VERSION"), "9.9.9-test");
    assert!(row.ends_with("flockbar-it busy session"), "row: {row}");

    // The footer agrees with the rows printed above it. Busy and idle
    // count top-level sessions only, as in the menu.
    let (n, busy, idle) = footer_counts(&t);
    assert_eq!(n, t.rows.len(), "footer: {}", t.footer);
    let count = |want: &str| {
        t.rows
            .iter()
            .filter(|r| !drawn_as_helper(&t, r) && column(t.header, r, "STATUS") == want)
            .count()
    };
    assert_eq!(busy, count("busy"), "footer: {}", t.footer);
    assert_eq!(idle, count("idle"), "footer: {}", t.footer);
    // Our busy stand-in counts, unless it was started from inside a real
    // Claude Code session and so is drawn as that session's helper.
    if !drawn_as_helper(&t, row) {
        assert!(busy >= 1, "footer: {}", t.footer);
    }
    assert!(
        t.machine.is_some_and(|m| m.starts_with("CPU ")),
        "no machine line:\n{out}"
    );
}

#[test]
fn status_files_that_dont_belong_are_ignored() {
    let mut scene = Scene::new("stale");
    let here = scene.folder("work");
    let Some((reused, _)) = scene.start("claude", &here, &[]) else {
        return;
    };
    let Some((garbled, _)) = scene.start("claude", &here, &[]) else {
        return;
    };
    let Some((huge, started)) = scene.start("claude", &here, &[]) else {
        return;
    };

    // 1. A leftover file for a process that isn't running at all.
    scene.status_file(
        BOGUS_PID,
        &json!({"pid": BOGUS_PID, "name": "MUST-NOT-SHOW stale file", "status": "busy", "startedAt": 1}),
    );
    // 2. A file for a running process whose start time is 30 days ago: the
    //    process id has been reused by an unrelated program since.
    let month_ago = now_ms() - 30 * 86_400_000;
    scene.status_file(
        reused,
        &json!({"pid": reused, "name": "MUST-NOT-SHOW reused pid", "status": "busy", "startedAt": month_ago}),
    );
    // 3. A file that isn't JSON, as if caught half written.
    scene.raw_file(
        &format!("{garbled}.json"),
        b"{\"name\": \"MUST-NOT-SHOW half",
    );
    // 4. A file far bigger than any real one (over 1 MB) is skipped
    //    without being read.
    let mut big = serde_json::to_vec(&json!({
        "pid": huge, "name": "MUST-NOT-SHOW huge file", "status": "busy", "startedAt": started
    }))
    .unwrap();
    big.resize(1024 * 1024 + 10, b' ');
    scene.raw_file(&format!("{huge}.json"), &big);
    // 5. Private .key files beside them are never opened; a junk one must
    //    make no difference.
    scene.raw_file(&format!("{reused}.key"), b"not for us");
    scene.raw_file("notes.json", b"{\"name\": \"MUST-NOT-SHOW not a pid\"}");

    let sessions = scene.json_until(&[], |s| {
        [reused, garbled, huge]
            .iter()
            .all(|p| by_pid(s, *p).is_some())
    });
    // Each stand-in is still listed (it's a running "claude"), but with
    // nothing taken from the file: status "?" and no name.
    for pid in [reused, garbled, huge] {
        let s = by_pid(&sessions, pid).unwrap();
        assert_eq!(s["status"], "?", "pid {pid}: {s}");
        assert_eq!(s["name"], "", "pid {pid}: {s}");
    }
    let text = serde_json::to_string(&sessions).unwrap();
    assert!(
        !text.contains("MUST-NOT-SHOW"),
        "a status file that doesn't belong was used:\n{text}"
    );
    assert!(by_pid(&sessions, BOGUS_PID).is_none());
}

#[test]
fn agent_filter_picks_one_tool() {
    let mut scene = Scene::new("filter");
    let here = scene.folder("work");
    let Some((claude, _)) = scene.start("claude", &here, &[]) else {
        return;
    };
    let Some((codex, _)) = scene.start("codex", &here, &[]) else {
        return;
    };

    // Unfiltered: both, each named for its tool. Tools other than Claude
    // Code don't report busy/idle, so codex shows "?".
    let all = scene.json_until(&[], |s| {
        by_pid(s, claude).is_some() && by_pid(s, codex).is_some()
    });
    assert_eq!(by_pid(&all, codex).unwrap()["agent_name"], "Codex CLI");
    assert_eq!(by_pid(&all, codex).unwrap()["status"], "?");
    assert_eq!(by_pid(&all, claude).unwrap()["agent_name"], "Claude Code");

    // --agent codex (any capitalisation): only codex sessions.
    for name in ["codex", "CODEX"] {
        let only = scene.json_until(&["--agent", name], |s| by_pid(s, codex).is_some());
        assert!(
            by_pid(&only, claude).is_none(),
            "claude listed with --agent {name}"
        );
        assert!(
            only.iter().all(|s| s["agent"] == "codex"),
            "--agent {name} let another tool through: {only:?}"
        );
    }
    // And the other way round.
    let only = scene.json_until(&["--agent", "claude"], |s| by_pid(s, claude).is_some());
    assert!(by_pid(&only, codex).is_none());
    assert!(only.iter().all(|s| s["agent"] == "claude"));

    // With a mix of tools on screen, the table grows an AGENT column and
    // the footer counts each tool.
    let out = scene.table_until(&[], |o| o.contains("Codex CLI"));
    let t = parse_table(&out);
    assert!(t.header.contains("AGENT"), "{}", t.header);
    assert!(t.footer.contains("Codex CLI "), "{}", t.footer);
}

#[test]
fn by_project_groups_sessions_under_their_repository() {
    // Only this scene's folder is listed (--folder), so the counts below
    // are exact even with other test runs going at the same time.
    let mut scene = Scene::new("projects");
    let root = scene.root();
    let repo = scene.repo("flockbar-it-repo-a");
    let deeper = scene.folder("flockbar-it-repo-a/src/parts");
    let plain = scene.folder("flockbar-it-plain-b");
    let Some((a1, _)) = scene.start("crush", &repo, &[]) else {
        return;
    };
    let Some((a2, _)) = scene.start("crush", &deeper, &[]) else {
        return;
    };
    let Some((b, _)) = scene.start("crush", &plain, &[]) else {
        return;
    };

    // Each stand-in's folder is read from the system (no status file), so
    // wait until flockbar sees all three in their folders.
    let sessions = scene.json_until(&["--agent", "crush", "--folder", &root], |s| {
        [a1, a2, b]
            .iter()
            .all(|p| by_pid(s, *p).is_some_and(|x| !x["cwd"].as_str().unwrap_or("").is_empty()))
    });
    for pid in [a1, a2] {
        assert_eq!(
            by_pid(&sessions, pid).unwrap()["project"],
            "flockbar-it-repo-a"
        );
    }
    let outside_any_repo = !plain.ancestors().skip(1).any(|d| d.join(".git").exists());
    if outside_any_repo {
        assert_eq!(
            by_pid(&sessions, b).unwrap()["project"],
            "flockbar-it-plain-b"
        );
    }

    // Poll again: reading a fresh process's folder can miss once in a while,
    // which would put it under "unknown folder" for that one run.
    let out = scene.table_until(
        &["--by-project", "--agent", "crush", "--folder", &root],
        |o| {
            o.lines().any(|l| {
                l.starts_with("flockbar-it-repo-a · ") && l.ends_with("· 2 sessions · 0 busy")
            })
        },
    );
    let lines: Vec<&str> = out.lines().collect();
    let heading = |name: &str| {
        lines
            .iter()
            .position(|l| l.starts_with(&format!("{name} · ")))
            .unwrap_or_else(|| panic!("no heading for {name}:\n{out}"))
    };
    let a = heading("flockbar-it-repo-a");
    assert!(
        lines[a].ends_with("· 2 sessions · 0 busy"),
        "heading: {}",
        lines[a]
    );
    // The two sessions in the repository come right under its heading.
    let mut under: Vec<String> = lines[a + 1..a + 3]
        .iter()
        .map(|l| l.split_whitespace().next().unwrap_or("").to_string())
        .collect();
    under.sort();
    let mut want = vec![a1.to_string(), a2.to_string()];
    want.sort();
    assert_eq!(under, want, "rows under the heading:\n{out}");
    if outside_any_repo {
        let bh = heading("flockbar-it-plain-b");
        assert!(lines[bh].ends_with("· 1 session · 0 busy"), "{}", lines[bh]);
        assert!(lines[bh + 1].starts_with(&format!("{b} ")), "{out}");
    }
    // Same header and footer as the plain table.
    assert!(lines[0].starts_with("PID"), "{out}");
    assert!(
        out.contains("\n3 sessions · 0 busy · 0 idle · "),
        "footer:\n{out}"
    );
}

#[test]
fn footer_counts_are_exact_for_a_known_set() {
    // The plain table's exact numbers for a known set of stand-ins.
    // --folder limits it to this scene's "work" folder, so a third
    // stand-in next door, other tests and other test runs on the same
    // computer (which start opencode too) can't add to the count.
    let mut scene = Scene::new("counts");
    let here = scene.folder("work");
    let next_door = scene.folder("workshop");
    let Some((one, _)) = scene.start("opencode", &here, &[]) else {
        return;
    };
    let Some((two, _)) = scene.start("opencode", &here, &[]) else {
        return;
    };
    let Some((other, _)) = scene.start("opencode", &next_door, &[]) else {
        return;
    };
    let work = here.to_string_lossy().into_owned();
    // Wait until all three are seen in their folders, so leaving out the
    // one next door below is the filter at work, not a slow read.
    let root = scene.root();
    scene.json_until(&["--agent", "opencode", "--folder", &root], |s| {
        [one, two, other]
            .iter()
            .all(|p| by_pid(s, *p).is_some_and(|x| !x["cwd"].as_str().unwrap_or("").is_empty()))
    });
    let sessions = scene.json_until(&["--agent", "opencode", "--folder", &work], |s| {
        by_pid(s, one).is_some() && by_pid(s, two).is_some()
    });
    assert_eq!(sessions.len(), 2, "{sessions:?}");
    assert!(by_pid(&sessions, other).is_none(), "{sessions:?}");
    let out = scene.table_until(&["--agent", "opencode", "--folder", &work], |o| {
        o.contains(&format!("\n{one} ")) && o.contains(&format!("\n{two} "))
    });
    let t = parse_table(&out);
    assert_eq!(t.rows.len(), 2, "{out}");
    assert!(
        t.footer.starts_with("2 sessions · 0 busy · 0 idle · "),
        "{}",
        t.footer
    );
    // Only one kind of tool: no AGENT column.
    assert!(!t.header.contains("AGENT"), "{}", t.header);
    for r in &t.rows {
        assert_eq!(column(t.header, r, "STATUS"), "?");
    }
}

// ---------------------------------------------------------------------------
// Local model servers, end to end
// ---------------------------------------------------------------------------

/// A llama.cpp server's reply listing one model, 1 MB in size.
fn llama_reply(path: &str) -> String {
    if path == "/v1/models" {
        "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n\
         {\"object\":\"list\",\"data\":[{\"id\":\"/models/flockbar-it-model.gguf\",\"meta\":{\"size\":1048576}}]}"
            .into()
    } else {
        "HTTP/1.0 404 Not Found\r\n\r\n".into()
    }
}

#[test]
fn a_fake_model_server_on_someone_elses_port_is_not_believed() {
    // A stand-in called llama-server started with --port pointing at a
    // fake server. The fake server answers with a model, but it runs in
    // this test program, not in the llama-server process, which is exactly
    // what a program pretending to be a model server would look like. So
    // flockbar lists the server without asking it anything. (Answers from
    // the real server's own port are checked in tests/models.rs.) Only
    // the compiled stand-in ignores the extra arguments (ping and sleep
    // would refuse them), so elsewhere this is skipped.
    if !stand_ins_take_any_arguments() {
        eprintln!("skipping: stand-ins here can't take --port");
        return;
    }
    let server = FakeServer::start(llama_reply);
    let mut scene = Scene::new("llama");
    let here = scene.folder("work");
    let port = server.port.to_string();
    if scene
        .start("llama-server", &here, &["--port", &port])
        .is_none()
    {
        return;
    }
    let out = scene.table_until(&["--agent", "amp"], |o| {
        o.contains("llama.cpp · models unknown (port held by another program)")
    });
    assert!(out.contains("\nLocal models\n"), "{out}");
    assert!(!out.contains("flockbar-it-model"), "{out}");
    // (Whether the fake server was asked isn't checked here: an older
    // Flockbar app running on the same computer sees the stand-in too, and
    // may ask. tests/models.rs checks that with a made-up process instead.)
}

// ---------------------------------------------------------------------------
// Colour
// ---------------------------------------------------------------------------

/// Run flockbar inside a pretend terminal using the `script` tool, so it
/// believes it's printing to a person and turns colour on. Returns None
/// when `script` isn't available or doesn't behave as expected.
#[cfg(unix)]
fn in_a_terminal(args: &[&str], no_color_env: bool) -> Option<String> {
    use std::process::{Command, Stdio};
    let script = ["/usr/bin/script", "/bin/script"]
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file())?;
    let mut cmd = Command::new(script);
    if cfg!(target_os = "linux") {
        // util-linux: script -q -e -c "<command line>" /dev/null
        let line = std::iter::once(BIN)
            .chain(args.iter().copied())
            .map(|a| format!("'{a}'"))
            .collect::<Vec<_>>()
            .join(" ");
        cmd.args(["-q", "-e", "-c", &line, "/dev/null"]);
    } else {
        // BSD / macOS: script -q /dev/null <program> <args...>
        cmd.args(["-q", "/dev/null", BIN]).args(args);
    }
    cmd.env_remove("NO_COLOR")
        .env("CLAUDE_CONFIG_DIR", empty_config())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if no_color_env {
        cmd.env("NO_COLOR", "1");
    }
    let mut child = cmd.spawn().ok()?;
    let r = finish(&mut child, std::time::Duration::from_secs(60));
    // It worked if flockbar's message came through.
    r.stdout
        .contains("No AI coding sessions")
        .then_some(r.stdout)
}

#[test]
#[cfg(unix)]
fn colour_only_in_a_terminal_and_never_when_asked_not_to() {
    let Some(coloured) = in_a_terminal(&["--agent", "amp"], false) else {
        eprintln!("skipping: no usable `script` tool to fake a terminal");
        return;
    };
    // The machine line is dimmed (ESC [2m) in a terminal...
    assert!(coloured.contains("\x1b[2m"), "no colour: {coloured:?}");
    // ...but not with NO_COLOR set, nor with --no-color.
    let plain = in_a_terminal(&["--agent", "amp"], true).expect("ran once already");
    assert!(!plain.contains('\x1b'), "NO_COLOR ignored: {plain:?}");
    let plain = in_a_terminal(&["--agent", "amp", "--no-color"], false).expect("ran once already");
    assert!(!plain.contains('\x1b'), "--no-color ignored: {plain:?}");
}

#[test]
fn piped_output_has_no_colour_even_with_a_busy_session() {
    // Busy rows would be yellow in a terminal; through a pipe there must be
    // no colour codes at all, so `grep` and files get plain text.
    let mut scene = Scene::new("pipe");
    let here = scene.folder("work");
    let Some((pid, started)) = scene.start("claude", &here, &[]) else {
        return;
    };
    scene.status_file(
        pid,
        &json!({"pid": pid, "status": "busy", "name": "flockbar-it pipe", "startedAt": started}),
    );
    let out = scene.table_until(&["--agent", "claude"], |o| o.contains("flockbar-it pipe"));
    assert!(!out.contains('\x1b'), "{out:?}");
    let by_project = scene.run(&["--agent", "claude", "--by-project"]);
    assert!(!by_project.stdout.contains('\x1b'), "{by_project:?}");
}

#[test]
fn control_codes_in_a_session_name_never_reach_the_terminal() {
    // A status file is written by another program. A name holding an
    // escape code (here one that would set the window title) must be shown
    // harmlessly, not passed on to the terminal; --json keeps it as it is.
    let mut scene = Scene::new("escape");
    let here = scene.folder("work");
    let Some((pid, started)) = scene.start("claude", &here, &[]) else {
        return;
    };
    scene.status_file(
        pid,
        &json!({"pid": pid, "status": "idle", "name": "flockbar-it \u{1b}]0;pwned\u{7}", "startedAt": started}),
    );
    let out = scene.table_until(&["--agent", "claude"], |o| o.contains("flockbar-it "));
    assert!(!out.contains(['\x1b', '\x07']), "{out:?}");
    assert!(out.contains("flockbar-it ?]0;pwned?"), "{out}");
    let by_project = scene.run(&["--agent", "claude", "--by-project"]);
    assert!(!by_project.stdout.contains('\x1b'), "{by_project:?}");

    let sessions = scene.json_until(&["--agent", "claude"], |s| by_pid(s, pid).is_some());
    assert_eq!(
        by_pid(&sessions, pid).unwrap()["name"],
        "flockbar-it \u{1b}]0;pwned\u{7}"
    );
}

// ---------------------------------------------------------------------------
// Uninstall (always on a throwaway copy, never on the build itself)
// ---------------------------------------------------------------------------

/// Copy the built program to `<temp>/<rel>/flockbar` and return its path.
fn copy_of_flockbar(dir: &TempDir, rel: &str) -> std::path::PathBuf {
    let folder = dir.path().join(rel);
    std::fs::create_dir_all(&folder).unwrap();
    let copy = folder.join(format!("flockbar{EXE}"));
    std::fs::copy(BIN, &copy).unwrap();
    copy
}

#[test]
fn uninstall_asks_first_then_removes_the_copy() {
    let dir = TempDir::new("uninstall");
    let copy = copy_of_flockbar(&dir, "bin");

    // No one at the keyboard to say yes: refuse, and keep the file.
    let data = TempDir::new("uninstall-data");
    let env = data_env(&data);
    let r = run_program(&copy, &["uninstall"], &env_refs(&env));
    assert_eq!(r.code(), Some(1), "{r:?}");
    assert!(r.stderr.contains("--yes"), "{}", r.stderr);
    assert!(r.stdout.contains("Nothing removed."), "{}", r.stdout);
    assert!(copy.exists(), "removed without confirmation");

    // With --yes it goes. (On Windows a helper removes it just after the
    // program exits, so give it a moment.)
    let r = run_program(&copy, &["uninstall", "--yes"], &env_refs(&env));
    assert_eq!(r.code(), Some(0), "{r:?}");
    let deadline = std::time::Instant::now() + PATIENCE;
    while copy.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert!(
        !copy.exists(),
        "uninstall --yes left {} behind",
        copy.display()
    );
}

#[test]
fn uninstall_leaves_copies_owned_by_other_tools_alone() {
    // Copies in a cargo, Homebrew or build folder belong to those tools:
    // even with --yes, flockbar says which command to use and keeps the
    // file. The folders here only look like those places.
    let dir = TempDir::new("managed");
    let env = data_env(&dir);
    for (rel, advice) in [
        ("proj/target/release", "cargo clean"),
        ("home/.cargo/bin", "cargo uninstall flockbar"),
        ("opt/homebrew/bin", "brew uninstall flockbar"),
    ] {
        let copy = copy_of_flockbar(&dir, rel);
        let r = run_program(&copy, &["uninstall", "--yes"], &env_refs(&env));
        assert_eq!(r.code(), Some(1), "{rel}: {r:?}");
        assert!(r.stderr.contains(advice), "{rel}: {}", r.stderr);
        assert!(copy.exists(), "{rel}: the copy was removed");
    }
}

/// Home and data folders inside `dir`, so a test never reads or deletes
/// a real timeline (see src/timeline.rs).
fn data_env(dir: &TempDir) -> Vec<(&'static str, std::ffi::OsString)> {
    let p = |sub: &str| {
        let d = dir.path().join(sub);
        std::fs::create_dir_all(&d).unwrap();
        d.into_os_string()
    };
    vec![
        ("HOME", p("home")),
        ("XDG_DATA_HOME", p("data")),
        ("XDG_CONFIG_HOME", p("config")),
        ("LOCALAPPDATA", p("localappdata")),
        ("APPDATA", p("appdata")),
    ]
}

fn env_refs<'a>(
    env: &'a [(&'static str, std::ffi::OsString)],
) -> Vec<(&'static str, &'a std::ffi::OsStr)> {
    env.iter().map(|(k, v)| (*k, v.as_os_str())).collect()
}

/// Where the timeline would be with `data_env`'s folders.
fn timeline_dir(env: &[(&'static str, std::ffi::OsString)]) -> std::path::PathBuf {
    let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
    let env = flockbar::paths::Env {
        home: get("HOME"),
        app_data: get("APPDATA"),
        local_app_data: get("LOCALAPPDATA"),
        xdg_config_home: get("XDG_CONFIG_HOME"),
        xdg_data_home: get("XDG_DATA_HOME"),
    };
    flockbar::paths::timeline_dir_for(std::env::consts::OS, &env).unwrap()
}

/// Write today's timeline file with one session: busy 10 minutes, then
/// waiting 5, then busy again for 2 and ended.
fn plant_timeline(env: &[(&'static str, std::ffi::OsString)]) -> std::path::PathBuf {
    let dir = timeline_dir(env);
    std::fs::create_dir_all(&dir).unwrap();
    // Just over 18 minutes ago, so the session has ended by now.
    let now = flockbar::timeline::now();
    let t0 = now - 1100;
    let day = flockbar::timeline::local_day(now);
    let lines = [
        format!(r#"{{"t":{t0},"ev":"app_start"}}"#),
        format!(
            r#"{{"t":{t0},"ev":"busy","key":"s1","agent":"Claude Code","name":"Add login page","project":"my-app"}}"#
        ),
        format!(r#"{{"t":{},"ev":"idle","key":"s1"}}"#, t0 + 600),
        "this line is broken".to_string(),
        format!(r#"{{"t":{},"ev":"busy","key":"s1"}}"#, t0 + 900),
        format!(r#"{{"t":{},"ev":"ended","key":"s1"}}"#, t0 + 1020),
    ];
    let file = dir.join(day.file_name());
    std::fs::write(&file, lines.join("\n") + "\n").unwrap();
    file
}

#[test]
fn today_without_a_timeline_says_how_to_turn_it_on() {
    let dir = TempDir::new("today-off");
    let env = data_env(&dir);
    let r = run(&["today"], &env_refs(&env));
    assert!(r.ok(), "{r:?}");
    assert!(r.stdout.contains("timeline is off"), "{}", r.stdout);
    assert!(
        r.stdout.contains("Keep a timeline of agent activity"),
        "{}",
        r.stdout
    );
    let r = run(&["today", "--json"], &env_refs(&env));
    assert_eq!(r.stdout.trim(), "[]");
    // Only reads: nothing was created.
    assert!(!timeline_dir(&env).exists());
}

#[test]
fn today_sums_up_the_timeline_file() {
    let dir = TempDir::new("today");
    let env = data_env(&dir);
    // Skip just after midnight, when the planted events would be yesterday's.
    let now = flockbar::timeline::now();
    if flockbar::timeline::local_day(now - 1100) != flockbar::timeline::local_day(now) {
        return;
    }
    plant_timeline(&env);
    let r = run(&["today"], &env_refs(&env));
    assert!(r.ok(), "{r:?}");
    assert!(r.stdout.contains("Add login page"), "{}", r.stdout);
    assert!(r.stdout.contains("12m"), "{}", r.stdout);
    assert!(r.stdout.contains("5m"), "{}", r.stdout);
    let r = run(&["today", "--json"], &env_refs(&env));
    let v: Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(v[0]["busy_secs"], 720);
    assert_eq!(v[0]["waiting_secs"], 300);
    assert_eq!(v[0]["turns"], 2);
    assert_eq!(v[0]["project"], "my-app");
}

/// The timeline belongs to the tray app: uninstalling with the tray app
/// beside flockbar (Linux) deletes it; on macOS, where the menu bar app is
/// a separate app, it's kept and its folder named.
#[cfg(unix)]
#[test]
fn uninstall_and_the_timeline() {
    let dir = TempDir::new("uninstall-timeline");
    let env = data_env(&dir);
    let copy = copy_of_flockbar(&dir, "bin");
    std::fs::write(dir.path().join("bin/flockbar-menu"), "stand-in").unwrap();
    let file = plant_timeline(&env);
    std::fs::write(timeline_dir(&env).join("mine.txt"), "not a day file").unwrap();
    let r = run_program(&copy, &["uninstall", "--yes"], &env_refs(&env));
    assert_eq!(r.code(), Some(0), "{r:?}");
    if cfg!(target_os = "linux") {
        assert!(!file.exists(), "timeline left behind");
        // Only day files go.
        assert!(timeline_dir(&env).join("mine.txt").exists());
    } else {
        assert!(file.exists(), "a separate app's timeline was deleted");
        assert!(r.stdout.contains("timeline is still in"), "{}", r.stdout);
    }
}

// ---------------------------------------------------------------------------
// Helper agents
// ---------------------------------------------------------------------------

/// A stand-in Claude Code session that starts a stand-in Codex as its own
/// child: the Codex run is listed as its helper, straight under it, with
/// `parent_pid` pointing at it. This runs the real process tree through
/// flockbar's helper detection. (macOS and Linux only: Windows' stand-in
/// can't start another program.)
#[cfg(unix)]
#[test]
fn a_session_started_by_another_is_listed_under_it() {
    let mut scene = Scene::new("helpers");
    let here = scene.folder("work");
    let Some((parent, started)) = scene.start_pair("claude", "codex", &here) else {
        return;
    };
    scene.status_file(
        parent,
        &json!({"pid": parent, "status": "busy", "name": "flockbar-it parent", "startedAt": started}),
    );
    let sessions = scene.json_until(&[], |s| {
        s.iter()
            .any(|x| x["parent_pid"] == parent && x["agent"] == "codex")
    });
    let helper = sessions.iter().find(|x| x["parent_pid"] == parent).unwrap();
    let helper_pid = helper["pid"].as_u64().unwrap();

    let out = scene.table_until(&[], |o| o.contains(&format!("\n{helper_pid} ")));
    let t = parse_table(&out);
    let at = |pid: u64| {
        t.rows
            .iter()
            .position(|r| r.starts_with(&format!("{pid} ")))
            .unwrap_or_else(|| panic!("no row for {pid}:\n{out}"))
    };
    let (p, h) = (at(parent as u64), at(helper_pid));
    assert_eq!(
        h,
        p + 1,
        "the helper isn't straight under its parent:\n{out}"
    );
    assert!(t.rows[p].ends_with("flockbar-it parent"), "{out}");
    assert!(t.rows[h].ends_with("└ Codex CLI"), "{out}");
    // The footer counts it as a helper (footer_counts checks the number
    // against the rows drawn as helpers).
    let (n, _, _) = footer_counts(&t);
    assert_eq!(n, t.rows.len());
    assert!(t.footer.contains(" helper"), "{}", t.footer);
}
