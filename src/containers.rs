//! AI coding sessions running inside Docker containers (for example a
//! "agent-box" container used to keep an agent away from the rest of the
//! computer).
//!
//! WHY THIS IS SEPARATE
//!   On macOS and Windows, Docker runs containers inside a small Linux
//!   virtual machine. Programs in there don't appear in this computer's own
//!   process list, so the normal search (procs.rs) can't see them. Instead
//!   we ask Docker itself: which containers are running (`docker ps`), and
//!   which programs are running in each one (`docker top`).
//!
//! IT NEVER STARTS ANYTHING, AND NEVER WAITS LONG
//!   Nothing happens unless the `docker` command is installed. If Docker
//!   isn't running, `docker ps` fails straight away and we show nothing
//!   extra. All the Docker calls together get 1.5 seconds; if Docker is
//!   stuck and doesn't answer in time, we stop waiting, show no container
//!   sessions, and leave Docker alone for a minute so a stuck Docker can't
//!   slow every refresh.
//!
//! WHAT WE CAN'T KNOW
//!   Claude Code's status files live inside the container, so busy/idle is
//!   "?". CPU and memory aren't shown either: `docker stats` takes seconds
//!   to answer, too slow for a menu that refreshes every few seconds. The
//!   process ids are the virtual machine's, not this computer's, so they
//!   can't be used with `kill`, and the session can't be brought to the
//!   front (focus.rs explains how to open it instead).

use crate::agents;
use crate::host::Host;
use crate::procs::{parse_etime, Proc};
use crate::Session;
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The most time all Docker calls together may take on one refresh.
const BUDGET: Duration = Duration::from_millis(1500);

/// How long to leave Docker alone after it didn't answer in time.
const BACK_OFF: Duration = Duration::from_secs(60);

/// When Docker last failed to answer in time (None = it's been fine).
static STUCK_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// One running container, from `docker ps`.
#[derive(Debug, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    /// Its name, e.g. "agent-box".
    pub name: String,
}

/// Every AI coding session found inside running Docker containers.
/// `only` limits it to one tool, as in `crate::snapshot`.
///
/// Returns an empty list (quickly) when Docker isn't installed, isn't
/// running, or is too slow to answer.
pub fn sessions(only: Option<&str>) -> Vec<Session> {
    let Some(docker) = docker_path() else {
        return Vec::new();
    };
    if STUCK_UNTIL
        .lock()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|t| Instant::now() < t)
    {
        crate::debug::log!("docker: skipped, it didn't answer in time a moment ago");
        return Vec::new();
    }
    let deadline = Instant::now() + BUDGET;
    match find(&docker, only, deadline) {
        Ok(found) => found,
        Err(TimedOut) => {
            if let Ok(mut g) = STUCK_UNTIL.lock() {
                *g = Some(Instant::now() + BACK_OFF);
            }
            crate::debug::log!(
                "docker: too slow (limit {} ms for all calls), leaving it alone for {} s",
                BUDGET.as_millis(),
                BACK_OFF.as_secs()
            );
            Vec::new()
        }
    }
}

/// Docker didn't answer before the deadline.
struct TimedOut;

fn find(docker: &str, only: Option<&str>, deadline: Instant) -> Result<Vec<Session>, TimedOut> {
    let list = run_until(
        docker,
        &["ps", "--no-trunc", "--format", "{{json .}}"],
        deadline,
    )?;
    let containers = parse_ps(&list);

    let mut out = Vec::new();
    for c in &containers {
        // Ask for each program's elapsed time too. If this Docker's `ps`
        // doesn't understand those options, fall back to the default list
        // (no running time, so uptime shows as 0).
        let mut top = run_until(
            docker,
            &["top", &c.id, "-eo", "pid,ppid,etime,args"],
            deadline,
        )?;
        if parse_top(&top).is_empty() {
            top = run_until(docker, &["top", &c.id], deadline)?;
        }
        for p in agents_in(&parse_top(&top)) {
            let Some(agent) = agents::identify(&p) else {
                continue;
            };
            if only.is_some_and(|o| !o.eq_ignore_ascii_case(agent.id)) {
                continue;
            }
            out.push(to_session(c, &p, agent));
        }
    }

    // The folder each session's container starts in, one call for them all.
    if !out.is_empty() {
        let mut args = vec!["inspect", "--format", "{{.Id}} {{.Config.WorkingDir}}"];
        for c in &containers {
            if out
                .iter()
                .any(|s| s.host.container_id.as_deref() == Some(&c.id))
            {
                args.push(&c.id);
            }
        }
        let dirs = parse_inspect(&run_until(docker, &args, deadline)?);
        for s in &mut out {
            let id = s.host.container_id.as_deref().unwrap_or("");
            if let Some((_, dir)) = dirs.iter().find(|(i, _)| i == id) {
                s.cwd = dir.clone();
            }
        }
    }
    Ok(out)
}

fn to_session(c: &Container, p: &Proc, agent: &agents::Agent) -> Session {
    let label = format!("Docker: {}", c.name);
    Session {
        pid: p.pid,
        parent_pid: None,
        agent: agent.id.into(),
        agent_name: agent.name.into(),
        app: label.clone(),
        tty: None,
        status: "?".into(),
        name: String::new(),
        cwd: String::new(),
        uptime_secs: p.elapsed,
        version: String::new(),
        kind: String::new(),
        entrypoint: String::new(),
        session_id: String::new(),
        usage: Default::default(),
        // Its folder is inside the container, not on this computer, so the
        // container itself is the project.
        project: c.name.clone(),
        project_dir: format!("docker:{}", c.name),
        host: Host {
            label,
            container: Some(c.name.clone()),
            container_id: Some(c.id.clone()),
            ..Default::default()
        },
    }
}

/// The processes in one container that are AI tools, leaving out ones
/// started by the same tool (npm launchers start the real program as a
/// child, and Claude Code runs helpers of its own). The normal search
/// uses the same rule.
fn agents_in(procs: &[Proc]) -> Vec<Proc> {
    procs
        .iter()
        .filter(|p| {
            let Some(a) = agents::identify(p) else {
                return false;
            };
            let parent_same = procs
                .iter()
                .find(|q| q.pid == p.ppid)
                .and_then(agents::identify)
                .is_some_and(|pa| pa.id == a.id);
            !parent_same
        })
        .cloned()
        .collect()
}

/// Read `docker ps --format '{{json .}}'`: one JSON object per line.
/// Only running containers are listed by `docker ps`, but check anyway.
pub fn parse_ps(text: &str) -> Vec<Container> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .filter(|v| v["State"].as_str().is_none_or(|s| s == "running"))
        .filter_map(|v| {
            let id = v["ID"].as_str()?.to_string();
            if !plain_id(&id) {
                return None;
            }
            // A container can have more than one name ("a,b"): use the first.
            let name = v["Names"].as_str().unwrap_or("").split(',').next()?;
            // No name: the short id, as `docker ps` shows it. Counted in
            // characters, not bytes, so an odd id can't be cut mid-letter.
            let name = if name.is_empty() {
                id.chars().take(12).collect()
            } else {
                name.to_string()
            };
            Some(Container { name, id })
        })
        .collect()
}

/// Is this a container id we can use? A real one is one plain word
/// (Docker's are hex). Anything else is skipped: it would be shown as the
/// name when the container has none, and it's passed to `docker top`,
/// which would take one starting with "-" as an option.
fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && !id.contains(|c: char| c == ',' || c.is_whitespace() || c.is_control())
}

/// Read `docker top` output into processes. The first line names the
/// columns (they differ with the options used), and the command is always
/// last and may contain spaces, so it's everything after the other columns.
///   default:          UID PID PPID C STIME TTY TIME CMD
///   with -eo options: PID PPID ELAPSED COMMAND
pub fn parse_top(text: &str) -> Vec<Proc> {
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Vec::new();
    };
    let cols: Vec<&str> = header.split_whitespace().collect();
    let find = |names: &[&str]| cols.iter().position(|c| names.contains(c));
    let (Some(pid_col), Some(cmd_col)) = (find(&["PID"]), find(&["CMD", "COMMAND", "ARGS"])) else {
        return Vec::new();
    };
    if cmd_col != cols.len() - 1 {
        return Vec::new();
    }
    let ppid_col = find(&["PPID"]);
    let time_col = find(&["ELAPSED"]);

    lines
        .filter_map(|line| {
            let mut rest = line.trim_start();
            let mut fields = Vec::new();
            for _ in 0..cmd_col {
                let (f, r) = rest.split_once(char::is_whitespace)?;
                fields.push(f);
                rest = r.trim_start();
            }
            let args = rest.trim();
            if args.is_empty() {
                return None;
            }
            let first = args.split_whitespace().next().unwrap_or(args);
            Some(Proc {
                pid: fields[pid_col].parse().ok()?,
                ppid: ppid_col.and_then(|i| fields[i].parse().ok()).unwrap_or(0),
                tty: None,
                elapsed: time_col.and_then(|i| parse_etime(fields[i])).unwrap_or(0),
                name: first.rsplit('/').next().unwrap_or(first).to_string(),
                exe: first.to_string(),
                args: args.to_string(),
            })
        })
        .collect()
}

/// Read `docker inspect --format '{{.Id}} {{.Config.WorkingDir}}'`:
/// "<id> <folder>" per line (the folder may be empty).
pub(crate) fn parse_inspect(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (id, dir) = l.split_once(' ').unwrap_or((l, ""));
            (!id.is_empty()).then(|| (id.to_string(), dir.trim().to_string()))
        })
        .collect()
}

/// Where the `docker` command is, if installed. Docker Desktop doesn't
/// always add it to the system folders (newer versions can install it
/// only in ~/.docker/bin), and the menu app, opened from Finder, doesn't
/// get the PATH your terminal has, so we look in each known place. Only
/// full paths are used, never a bare "docker" looked up on PATH.
fn docker_path() -> Option<String> {
    #[cfg(unix)]
    {
        let mut places: Vec<String> = crate::procs::find_tool("docker").into_iter().collect();
        if let Some(home) = std::env::var_os("HOME") {
            places.push(format!("{}/.docker/bin/docker", home.to_string_lossy()));
        }
        places.push("/Applications/Docker.app/Contents/Resources/bin/docker".into());
        places
            .into_iter()
            .find(|p| p.starts_with('/') && std::path::Path::new(p).is_file())
    }
    #[cfg(windows)]
    {
        let root = std::env::var_os("ProgramFiles")?;
        let p = format!(
            "{}\\Docker\\Docker\\resources\\bin\\docker.exe",
            root.to_string_lossy()
        );
        std::path::Path::new(&p).is_file().then_some(p)
    }
}

/// What `flockbar doctor` reports about Docker.
#[derive(Debug, PartialEq, Eq)]
pub enum DockerStatus {
    /// The `docker` command isn't in any of the usual places.
    NotInstalled,
    /// The command is there, but Docker itself isn't running (or refused).
    NotAnswering,
    /// Docker didn't answer within the time limit (now, or on the last
    /// refresh).
    TimedOut,
    /// Docker answered; this many containers are running.
    Running(usize),
}

/// Is Docker installed and answering? Asks `docker ps` (the same question
/// the normal search asks, within the same 1.5-second limit) and never
/// starts Docker. If Docker already failed to answer in time a moment ago,
/// that's reported without asking again.
pub fn probe() -> DockerStatus {
    let Some(docker) = docker_path() else {
        return DockerStatus::NotInstalled;
    };
    if STUCK_UNTIL
        .lock()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|t| Instant::now() < t)
    {
        return DockerStatus::TimedOut;
    }
    let deadline = Instant::now() + BUDGET;
    match run_checked(
        &docker,
        &["ps", "--no-trunc", "--format", "{{json .}}"],
        deadline,
    ) {
        Ok(Some(list)) => DockerStatus::Running(parse_ps(&list).len()),
        Ok(None) => DockerStatus::NotAnswering,
        Err(TimedOut) => DockerStatus::TimedOut,
    }
}

/// Run docker with these arguments (passed directly, no shell) and return
/// what it printed, or "" if it failed. If it's still going at `deadline`
/// it is stopped and we report TimedOut.
fn run_until(docker: &str, args: &[&str], deadline: Instant) -> Result<String, TimedOut> {
    run_checked(docker, args, deadline).map(Option::unwrap_or_default)
}

/// Like `run_until`, but says whether docker failed (None) rather than
/// handing back "" for that, so "Docker isn't running" can be told apart
/// from "no containers".
fn run_checked(docker: &str, args: &[&str], deadline: Instant) -> Result<Option<String>, TimedOut> {
    let mut cmd = Command::new(docker);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // No console window flashing up when this runs from the tray app.
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    // For the debug log (see debug.rs): only the docker subcommand
    // ("ps", "top", "inspect") and how many arguments, never the
    // arguments themselves (they hold container ids).
    let started = Instant::now();
    let what = args.first().copied().unwrap_or("");
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            crate::debug::log!("ran docker {what}: couldn't start it ({e})");
            return Ok(None);
        }
    };
    // Read its output on another thread: a long reply could otherwise fill
    // the pipe and leave docker waiting for us while we wait for it.
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(out) = stdout.as_mut() {
            // At most 4 MB: a container list is a few KB.
            let _ = out.take(4 * 1024 * 1024).read_to_end(&mut buf);
        }
        buf
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let buf = reader.join().unwrap_or_default();
                crate::debug::log!(
                    "ran docker {what} ({} arguments): {status} in {} ms, {} bytes of output",
                    args.len(),
                    started.elapsed().as_millis(),
                    buf.len()
                );
                if !status.success() {
                    return Ok(None);
                }
                return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                crate::debug::log!(
                    "ran docker {what}: stopped after {} ms, out of time",
                    started.elapsed().as_millis()
                );
                return Err(TimedOut);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = r#"{"Command":"\"sleep infinity\"","CreatedAt":"2026-12-30 09:12:01 +1100 AEDT","ID":"3f1c9a7b2e4d5f60718293a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4","Image":"agent-box:latest","Labels":"","LocalVolumes":"1","Mounts":"/Users/sam/code/app","Names":"agent-box","Networks":"bridge","Ports":"","RunningFor":"2 hours ago","Size":"0B","State":"running","Status":"Up 2 hours"}
{"Command":"\"docker-entrypoint.s…\"","CreatedAt":"2026-12-29 18:00:00 +1100 AEDT","ID":"9a8b7c6d5e4f","Image":"postgres:16","Labels":"","LocalVolumes":"1","Mounts":"pgdata","Names":"db,db-alias","Networks":"bridge","Ports":"5432/tcp","RunningFor":"17 hours ago","Size":"0B","State":"running","Status":"Up 17 hours"}
not json
"#;

    #[test]
    fn reads_docker_ps() {
        let c = parse_ps(PS);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].name, "agent-box");
        assert!(c[0].id.starts_with("3f1c9a7b2e4d"));
        assert_eq!(c[1].name, "db");
        assert!(parse_ps("").is_empty());
        // Older Docker versions have no "State"; a missing name falls back
        // to the short id.
        let c = parse_ps(r#"{"ID":"0123456789abcdef","Names":""}"#);
        assert_eq!(c[0].name, "0123456789ab");
        let c = parse_ps(r#"{"ID":"x","Names":"gone","State":"exited"}"#);
        assert!(c.is_empty());
        // An id with letters made of several bytes isn't cut mid-letter.
        let c = parse_ps(r#"{"ID":"aA®a𑼒𐄀ééééééé","Names":""}"#);
        assert_eq!(c[0].name, "aA®a𑼒𐄀éééééé");
    }

    /// Found by fuzzing: a line with no name falls back to the short id, so
    /// an "id" with a comma in it came out as a name with a comma. A real
    /// container id is one plain word, so a line whose id isn't is skipped,
    /// as is one that starts with "-" (it's passed to `docker top`, which
    /// would read it as an option).
    #[test]
    fn skips_a_container_whose_id_is_not_one_plain_word() {
        // The fuzzer's input, byte for byte (it isn't all valid UTF-8).
        let crash = String::from_utf8_lossy(b"{\"Command\":\"\\\"sleep infinity\\\"\",\"ID\":\"3f1c9a7brs\"}\n{\"ID\":\"9a8b7c6d5e4f\",\"Image\":\"postgres:16\",\"Names\":\"db,db-alias\",\"State\":\"running\"}\n{\"ID\":\"012345678\"State\":\"running\",\"Status\":\"Up 2 hours\"}\n{\"ID\":\"9a8b7c6d5e4f\",\"Image\":\"postgres:16\",\"Names\":\"db,dba-alias\",\"State\":\"running\"}\n{\"ID\":\"0123456789abcdef\",\"Names\":\"\"}\n{\"ID\":\"xb,dba-alias\",\"State\":\"running\"}\n{\"ID\":\"0123456789abcdef          kspteaa\xb6bc /wor     ELAPSED             COMMAND\n42                  1    dc /wor     ELAPSED             COMMAND\n4");
        let names: Vec<String> = parse_ps(&crash).into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["3f1c9a7brs", "db", "db", "0123456789ab"]);
        assert!(parse_ps(r#"{"ID":"xb,dba-alias","State":"running"}"#).is_empty());
        for id in ["a b", r"a\tb", r"a\u0000b", "--help", ""] {
            let line = format!(r#"{{"ID":"{id}","Names":"box"}}"#);
            assert!(parse_ps(&line).is_empty(), "{id:?}");
        }
        // The rest of the output is still read.
        let c = parse_ps(
            r#"{"ID":"xb,dba-alias","State":"running"}
{"ID":"9a8b7c6d5e4f","Names":"db,db-alias","State":"running"}"#,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].name, "db");
    }

    #[test]
    fn reads_default_docker_top() {
        let top = "\
UID                 PID                 PPID                C                   STIME               TTY                 TIME                CMD
root                2841                2820                0                   22:12               ?                   00:00:00            sleep infinity
1000                3107                3095                0                   22:13               pts/0               00:00:01            node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --dangerously-skip-permissions
1000                3120                3107                0                   22:13               pts/0               00:00:00            node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --helper
1000                3200                3095                0                   22:20               pts/1               00:00:00            /usr/bin/python3 /home/dev/.local/bin/aider --model x
";
        let procs = parse_top(top);
        assert_eq!(procs.len(), 4);
        assert_eq!(procs[1].pid, 3107);
        assert_eq!(procs[1].ppid, 3095);
        assert_eq!(procs[1].name, "node");
        assert_eq!(procs[1].elapsed, 0);
        assert!(procs[1].args.ends_with("--dangerously-skip-permissions"));
        assert_eq!(procs[3].name, "python3");

        // Claude's helper (started by Claude) isn't a second session.
        let found: Vec<(u32, &str)> = agents_in(&procs)
            .iter()
            .map(|p| (p.pid, agents::identify(p).unwrap().id))
            .collect();
        assert_eq!(found, vec![(3107, "claude"), (3200, "aider")]);
    }

    #[test]
    fn reads_docker_top_with_elapsed_time() {
        let top = "\
PID                 PPID                ELAPSED             COMMAND
2841                2820                02:01:07            sleep infinity
3107                3095                01:58:30            claude --dangerously-skip-permissions
3300                3095                00:42               codex
";
        let procs = parse_top(top);
        let found: Vec<(u32, &str, u64)> = agents_in(&procs)
            .iter()
            .map(|p| (p.pid, agents::identify(p).unwrap().id, p.elapsed))
            .collect();
        assert_eq!(
            found,
            vec![(3107, "claude", 3600 + 58 * 60 + 30), (3300, "codex", 42)]
        );
    }

    #[test]
    fn odd_docker_top_output_gives_nothing() {
        assert!(parse_top("").is_empty());
        assert!(parse_top("Error: No such container: abc\n").is_empty());
        // ps options that don't include a PID column.
        assert!(parse_top("COMMAND\nsleep infinity\n").is_empty());
        // The command column must be last, or we can't tell where it ends.
        assert!(parse_top("PID CMD UID\n1 sleep 0\n").is_empty());
    }

    #[test]
    fn makes_a_docker_session() {
        let c = Container {
            id: "abc".into(),
            name: "agent-box".into(),
        };
        let p = &parse_top("PID PPID CMD\n42 1 claude\n")[0];
        let s = to_session(&c, p, agents::identify(p).unwrap());
        assert_eq!(s.app, "Docker: agent-box");
        assert_eq!(s.status, "?");
        assert_eq!(s.tty, None);
        assert_eq!(s.host.container.as_deref(), Some("agent-box"));
    }

    #[test]
    fn reads_docker_inspect() {
        let dirs = parse_inspect("abc /workspace\ndef \nghi\n");
        assert_eq!(
            dirs,
            vec![
                ("abc".to_string(), "/workspace".to_string()),
                ("def".to_string(), String::new()),
                ("ghi".to_string(), String::new()),
            ]
        );
    }
}

/// Property tests: proptest makes up hundreds of inputs (random text, and
/// random but well-formed Docker output) and checks rules that must hold
/// for all of them. Docker's output describes programs inside containers,
/// which may be anything, so odd output must never crash flockbar.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    /// One command-line word: no spaces.
    const WORD: &str = "[A-Za-z0-9._/@-]{1,14}";

    proptest! {
        #[test]
        fn docker_ps_never_panics(text in any::<String>()) {
            let _ = parse_ps(&text);
        }

        /// Well-formed JSON lines with any id, names and state: never a
        /// crash, never a stopped container or one with an unusable id,
        /// and only the first name.
        #[test]
        fn docker_ps_lines_with_any_values(
            rows in prop::collection::vec((any::<String>(), any::<String>(), proptest::option::of(any::<String>())), 0..5)
        ) {
            let text: String = rows
                .iter()
                .map(|(id, names, state)| {
                    let mut v = serde_json::json!({"ID": id, "Names": names});
                    if let Some(s) = state {
                        v["State"] = s.clone().into();
                    }
                    format!("{v}\n")
                })
                .collect();
            let found = parse_ps(&text);
            let running: Vec<_> = rows
                .iter()
                .filter(|(id, _, s)| plain_id(id) && s.as_deref().is_none_or(|s| s == "running"))
                .collect();
            prop_assert_eq!(found.len(), running.len());
            for (c, (id, names, _)) in found.iter().zip(running) {
                let first = names.split(',').next().unwrap();
                let want: String = if first.is_empty() {
                    id.chars().take(12).collect()
                } else {
                    first.to_string()
                };
                prop_assert_eq!(&c.id, id);
                prop_assert_eq!(&c.name, &want);
                prop_assert!(!c.name.contains(','), "{:?}", c.name);
            }
        }

        #[test]
        fn docker_top_never_panics(text in any::<String>()) {
            let procs = parse_top(&text);
            let _ = agents_in(&procs);
        }

        /// Any header line followed by any rows: never a crash.
        #[test]
        fn docker_top_with_any_columns(
            header in prop::collection::vec(prop_oneof![
                Just("PID".to_string()), Just("PPID".to_string()), Just("ELAPSED".to_string()),
                Just("CMD".to_string()), Just("COMMAND".to_string()), Just("UID".to_string()), "[A-Z]{1,5}"
            ], 0..8),
            rows in prop::collection::vec(any::<String>(), 0..5),
        ) {
            let text = format!("{}\n{}", header.join(" "), rows.join("\n"));
            let _ = agents_in(&parse_top(&text));
        }

        /// Well-formed `docker top -eo pid,ppid,etime,args` output comes
        /// back with the same numbers and command lines.
        #[test]
        fn docker_top_round_trips(
            rows in prop::collection::vec(
                (any::<u32>(), any::<u32>(), 0u64..59, 0u64..59, prop::collection::vec(WORD, 1..4)),
                0..6,
            )
        ) {
            let mut text = String::from("PID                 PPID                ELAPSED             COMMAND\n");
            for (pid, ppid, m, s, words) in &rows {
                text.push_str(&format!("{pid}   {ppid}   {m:02}:{s:02}   {}\n", words.join(" ")));
            }
            let procs = parse_top(&text);
            prop_assert_eq!(procs.len(), rows.len());
            for (p, (pid, ppid, m, s, words)) in procs.iter().zip(&rows) {
                prop_assert_eq!(p.pid, *pid);
                prop_assert_eq!(p.ppid, *ppid);
                prop_assert_eq!(p.elapsed, m * 60 + s);
                prop_assert_eq!(&p.args, &words.join(" "));
            }
        }

        #[test]
        fn docker_inspect_never_panics(text in any::<String>()) {
            for (id, dir) in parse_inspect(&text) {
                prop_assert!(!id.is_empty());
                prop_assert_eq!(dir.trim(), dir.as_str());
            }
        }

        #[test]
        fn docker_inspect_round_trips(rows in prop::collection::vec(("[0-9a-f]{12,64}", "(/[A-Za-z0-9._-]{1,10}){0,3}"), 0..5)) {
            let text: String = rows.iter().map(|(id, dir)| format!("{id} {dir}\n")).collect();
            let want: Vec<(String, String)> = rows.clone();
            prop_assert_eq!(parse_inspect(&text), want);
        }
    }
}
