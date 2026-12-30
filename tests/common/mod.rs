//! Shared helpers for the integration tests in tests/.
//!
//! WHAT THESE TESTS DO
//!   They run the real `flockbar` program, built by `cargo test`, against
//!   things we control:
//!     * a throwaway Claude config folder (CLAUDE_CONFIG_DIR) holding fake
//!       session status files, so the person's real ~/.claude is never read;
//!     * harmless stand-in programs named like AI tools ("claude",
//!       "codex", ...) that just wait, so flockbar finds them in the
//!       process list;
//!     * a tiny fake model server on a free port of 127.0.0.1.
//!
//! WHY THE CARE ABOUT CLEANING UP
//!   Every stand-in process and temporary folder is held by a guard that
//!   stops or deletes it when the test ends, even if an assertion fails
//!   half way through (Rust runs `Drop` while unwinding from a panic). The
//!   stand-ins also give up by themselves after two minutes, so even a
//!   test run that's killed outright can't leave them running for long.
//!
//! WHY "POLL", NOT "SLEEP"
//!   Instead of sleeping a fixed time and hoping a stand-in has started,
//!   the tests run flockbar repeatedly until what they expect shows up (or
//!   a generous time limit passes). That keeps them quick on a fast
//!   machine and reliable on a slow CI runner.
//!
//! The person running these may have real AI sessions open (the test
//! might even be running inside one), so the tests never assume they're
//! the only sessions: they look for their own stand-ins by process id.

// Each file in tests/ is its own program and uses a different subset of
// these helpers; without this, the unused ones would be warnings.
#![allow(dead_code)]

use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The flockbar program that `cargo test` just built.
pub const BIN: &str = env!("CARGO_BIN_EXE_flockbar");

/// How long to keep polling before deciding something isn't going to
/// happen. Generous, because CI machines can be slow; a passing test
/// normally finishes in a second or two.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// A process id that can't belong to a running program: real ones are far
/// smaller (Linux tops out around 4 million, macOS at 99999).
pub const BOGUS_PID: u32 = 4_000_000_000;

/// The text of `.exe` on Windows, nothing elsewhere.
pub const EXE: &str = std::env::consts::EXE_SUFFIX;

// ---------------------------------------------------------------------------
// Temporary folders
// ---------------------------------------------------------------------------

/// A fresh, empty folder in the system's temp folder, deleted (with
/// everything in it) when the guard is dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> TempDir {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "flockbar-it-{label}-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp folder");
        TempDir(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Windows keeps a program's file locked for a moment after the
        // program is stopped, so try a few times before giving up.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

// ---------------------------------------------------------------------------
// Stand-in AI tool processes
// ---------------------------------------------------------------------------

/// A running stand-in program, stopped when the guard is dropped.
pub struct StandIn {
    child: Child,
    /// When it was started, in milliseconds since 1970: what Claude Code
    /// would write as `startedAt` in its status file.
    pub started_ms: u64,
}

impl StandIn {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Where the program the stand-ins are copied from lives, and the
/// arguments that make it wait. None when this machine can't make one;
/// tests then skip themselves (with a note) rather than fail.
struct Template {
    path: PathBuf,
    args: Vec<String>,
}

/// The program every stand-in is a renamed copy of, made once per test
/// program.
///   * macOS / Linux: a three-line C program compiled with `cc`, which
///     waits two minutes and ignores any arguments. It has to be a real
///     program, not a script: flockbar recognises tools by the program's
///     name, and a script shows up as "sh". (A renamed copy of
///     /bin/sleep would do on Linux, but macOS stops copied system
///     programs at once, so the C program is tried first.)
///   * Windows: Windows' own ping, which waits while it pings itself.
fn template() -> Option<&'static Template> {
    static T: OnceLock<Option<Template>> = OnceLock::new();
    T.get_or_init(make_template).as_ref()
}

#[cfg(windows)]
fn make_template() -> Option<Template> {
    let root = std::env::var_os("SystemRoot")?;
    let ping = PathBuf::from(root).join("System32").join("PING.EXE");
    ping.is_file().then(|| Template {
        path: ping,
        // 120 pings, one a second: about two minutes.
        args: ["-n", "120", "127.0.0.1"].map(String::from).to_vec(),
    })
}

#[cfg(unix)]
fn make_template() -> Option<Template> {
    // CARGO_TARGET_TMPDIR is a scratch folder inside target/ that cargo
    // sets aside for integration tests, so the compiled program can stay
    // there between runs without cluttering the system temp folder.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let source = dir.join(format!("standin-{}.c", std::process::id()));
    let built = dir.join(format!("standin-{}", std::process::id()));
    let fixed = dir.join("standin");
    let compiled = std::fs::write(
        &source,
        "#include <unistd.h>\nint main(void){sleep(120);return 0;}\n",
    )
    .is_ok()
        && Command::new("cc")
            .arg("-o")
            .arg(&built)
            .arg(&source)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(&source);
    if compiled && std::fs::rename(&built, &fixed).is_ok() {
        return Some(Template {
            path: fixed,
            args: Vec::new(),
        });
    }
    // No C compiler: fall back to the system's sleep (works on Linux).
    ["/bin/sleep", "/usr/bin/sleep"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .map(|path| Template {
            path,
            args: vec!["120".into()],
        })
}

/// Start a stand-in called `name` (e.g. "claude"; ".exe" is added on
/// Windows), copied into `dir`, working in folder `cwd`. Extra arguments
/// are added after the ones that make it wait (the compiled stand-in
/// ignores them, which lets a test give it e.g. `--port 1234`).
///
/// Returns None, after printing why, if this machine can't run one; the
/// caller should then skip its test.
pub fn stand_in(dir: &Path, name: &str, cwd: &Path, extra: &[&str]) -> Option<StandIn> {
    let Some(t) = template() else {
        eprintln!("skipping: no way to make a stand-in program here (no `cc`, no sleep/ping)");
        return None;
    };
    let exe = dir.join(format!("{name}{EXE}"));
    if !exe.exists() {
        std::fs::copy(&t.path, &exe).expect("copy stand-in");
    }
    let started_ms = now_ms();
    // On Linux, starting a program that was only just copied can fail with
    // "Text file busy" when another test starts a process at the same moment
    // (the new process briefly holds the copy open). It clears within
    // milliseconds, so try again a few times before giving up.
    let mut tries = 0;
    let child = loop {
        let started = Command::new(&exe)
            .args(&t.args)
            .args(extra)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            other => break other.expect("start stand-in"),
        }
    };
    let mut s = StandIn { child, started_ms };
    // Make sure it really is waiting. (Some systems refuse to run a renamed
    // copy of a system program and stop it straight away.)
    std::thread::sleep(Duration::from_millis(100));
    if !matches!(s.child.try_wait(), Ok(None)) {
        eprintln!("skipping: the stand-in program exited at once on this machine");
        return None;
    }
    Some(s)
}

/// A compiled program for the helper test, made once per test program
/// (macOS and Linux with `cc` only). Given a program's path as its first
/// argument, it starts that program as its own child, the way a session
/// starts a helper; with no argument it just waits. Either way it waits
/// for at most two minutes, and stops as soon as its own parent has gone,
/// so a child left behind when the test stops its parent never lingers.
#[cfg(unix)]
fn launcher() -> Option<&'static Path> {
    static L: OnceLock<Option<PathBuf>> = OnceLock::new();
    L.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        let source = dir.join(format!("launcher-{}.c", std::process::id()));
        let built = dir.join(format!("launcher-{}", std::process::id()));
        let fixed = dir.join("launcher");
        let code = "#include <unistd.h>\n\
            int main(int argc, char **argv){\n\
              pid_t parent = getppid();\n\
              if (argc > 1 && fork() == 0) {\n\
                for (int t = 0; t < 50; t++) { execv(argv[1], argv + 1); usleep(20000); }\n\
                _exit(1);\n\
              }\n\
              for (int i = 0; i < 120 && getppid() == parent; i++) sleep(1);\n\
              return 0;\n\
            }\n";
        let ok = std::fs::write(&source, code).is_ok()
            && Command::new("cc")
                .arg("-o")
                .arg(&built)
                .arg(&source)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        let _ = std::fs::remove_file(&source);
        (ok && std::fs::rename(&built, &fixed).is_ok()).then_some(fixed)
    })
    .as_deref()
}

#[cfg(unix)]
impl Scene {
    /// Start a stand-in called `parent` that starts a stand-in called
    /// `child` as its own child process. Returns the parent's pid and
    /// start time. None (after saying why) if there's no `cc` here; the
    /// caller should skip its test. The child stops by itself when the
    /// parent is stopped at the end of the scene.
    pub fn start_pair(&mut self, parent: &str, child: &str, cwd: &Path) -> Option<(u32, u64)> {
        let Some(l) = launcher() else {
            eprintln!("skipping: no `cc` to build the helper stand-in");
            return None;
        };
        let bin = self.dir.path().join("bin");
        let (p, c) = (bin.join(parent), bin.join(child));
        for exe in [&p, &c] {
            if !exe.exists() {
                std::fs::copy(l, exe).expect("copy launcher");
            }
        }
        let started_ms = now_ms();
        // Retried briefly for Linux's "Text file busy", as in stand_in.
        // (The launcher retries starting its child the same way.)
        let mut tries = 0;
        let spawned = loop {
            let started = Command::new(&p)
                .arg(&c)
                .current_dir(cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            match started {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
                other => break other.expect("start launcher"),
            }
        };
        let s = StandIn {
            child: spawned,
            started_ms,
        };
        let out = (s.pid(), started_ms);
        self.stand_ins.push(s);
        Some(out)
    }
}

/// Can stand-ins take extra arguments (like `--port 1234`)? Only the
/// compiled one ignores them; sleep and ping would stop with an error.
pub fn stand_ins_take_any_arguments() -> bool {
    template().is_some_and(|t| t.args.is_empty())
}

/// Milliseconds since 1970, as Claude Code writes `startedAt`.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// The fake Claude config folder
// ---------------------------------------------------------------------------

/// A throwaway CLAUDE_CONFIG_DIR with a `sessions` folder inside, plus room
/// for stand-in programs and project folders.
pub struct Scene {
    // Fields are dropped in order: stop the stand-ins before deleting the
    // folder their programs live in.
    pub stand_ins: Vec<StandIn>,
    pub dir: TempDir,
}

impl Scene {
    pub fn new(label: &str) -> Scene {
        let dir = TempDir::new(label);
        std::fs::create_dir_all(dir.path().join("config").join("sessions")).unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        Scene {
            stand_ins: Vec::new(),
            dir,
        }
    }

    /// The scene's own folder, as text for `--folder`. Every folder from
    /// `folder` and `repo` is inside it, so `--folder <this>` lists this
    /// scene's stand-ins and nothing else: not real sessions, and not the
    /// stand-ins of another test run on the same computer at the same time.
    pub fn root(&self) -> String {
        self.dir.path().to_string_lossy().into_owned()
    }

    /// The folder to pass as CLAUDE_CONFIG_DIR.
    pub fn config(&self) -> PathBuf {
        self.dir.path().join("config")
    }

    /// A new folder inside the scene (created if needed).
    pub fn folder(&self, rel: &str) -> PathBuf {
        let p = self.dir.path().join(rel);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// A folder that looks like a git repository (it has a `.git` folder).
    pub fn repo(&self, rel: &str) -> PathBuf {
        let p = self.folder(rel);
        std::fs::create_dir_all(p.join(".git")).unwrap();
        p
    }

    /// Start a stand-in, keep it until the scene ends, and return its pid.
    /// None if this machine can't run stand-ins (skip the test).
    pub fn start(&mut self, name: &str, cwd: &Path, extra: &[&str]) -> Option<(u32, u64)> {
        let s = stand_in(&self.dir.path().join("bin"), name, cwd, extra)?;
        let out = (s.pid(), s.started_ms);
        self.stand_ins.push(s);
        Some(out)
    }

    /// Write a status file the way Claude Code does, for process `pid`.
    pub fn status_file(&self, pid: u32, json: &Value) {
        std::fs::write(
            self.config().join("sessions").join(format!("{pid}.json")),
            serde_json::to_string(json).unwrap(),
        )
        .unwrap();
    }

    /// Write any file into the sessions folder.
    pub fn raw_file(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.config().join("sessions").join(name), bytes).unwrap();
    }

    /// Run flockbar with this scene's config folder.
    pub fn run(&self, args: &[&str]) -> Run {
        run(args, &[("CLAUDE_CONFIG_DIR", self.config().as_os_str())])
    }

    /// Run `flockbar --json <args>` until `ok` accepts the sessions it
    /// prints (or PATIENCE runs out, which fails the test), and return
    /// those sessions.
    pub fn json_until(&self, args: &[&str], ok: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let mut last = String::new();
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            let r = self.run(&all);
            assert!(r.ok(), "flockbar --json failed: {r:?}");
            let v: Value = serde_json::from_str(&r.stdout)
                .unwrap_or_else(|e| panic!("--json printed invalid JSON ({e}):\n{}", r.stdout));
            let sessions = v.as_array().expect("--json prints an array").clone();
            if ok(&sessions) {
                return sessions;
            }
            last = r.stdout;
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!("gave up waiting; the last --json output was:\n{last}");
    }

    /// Run flockbar (table mode) until `ok` accepts its output, and return
    /// that output.
    pub fn table_until(&self, args: &[&str], ok: impl Fn(&str) -> bool) -> String {
        let mut last = String::new();
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            let r = self.run(args);
            assert!(r.ok(), "flockbar {args:?} failed: {r:?}");
            if ok(&r.stdout) {
                return r.stdout;
            }
            last = r.stdout;
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!("gave up waiting; the last output was:\n{last}");
    }
}

/// The session with process id `pid` in --json output, if listed.
pub fn by_pid(sessions: &[Value], pid: u32) -> Option<&Value> {
    sessions
        .iter()
        .find(|s| s["pid"].as_u64() == Some(pid as u64))
}

// ---------------------------------------------------------------------------
// Running flockbar
// ---------------------------------------------------------------------------

/// What one run of flockbar did.
#[derive(Debug)]
pub struct Run {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn ok(&self) -> bool {
        self.status.success()
    }
    pub fn code(&self) -> Option<i32> {
        self.status.code()
    }
}

/// Run the flockbar program built by cargo with these arguments and extra
/// environment variables. Its input is empty (not a terminal) and its
/// output is captured (not a terminal either, so no colour). NO_COLOR is
/// removed so a person's own setting can't change the results, and
/// CLAUDE_CONFIG_DIR points at an empty folder unless the caller gives
/// one, so the real ~/.claude is never read.
pub fn run(args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Run {
    run_program(Path::new(BIN), args, env)
}

/// Like `run`, for any copy of the program (e.g. one made for the
/// uninstall test).
pub fn run_program(program: &Path, args: &[&str], env: &[(&str, &std::ffi::OsStr)]) -> Run {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_remove("NO_COLOR")
        .env("CLAUDE_CONFIG_DIR", empty_config())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("start flockbar");
    finish(&mut child, Duration::from_secs(60))
}

/// An empty Claude config folder, for runs that don't bring their own, so
/// the real ~/.claude is never read. It lives in cargo's scratch folder for
/// integration tests (inside target/), so there's nothing to clean up.
pub fn empty_config() -> &'static Path {
    static EMPTY: OnceLock<PathBuf> = OnceLock::new();
    EMPTY.get_or_init(|| {
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("empty-claude-config");
        let _ = std::fs::create_dir_all(p.join("sessions"));
        p
    })
}

/// Collect a child's output and exit status, stopping it if it runs
/// longer than `limit` (so a hang fails the test instead of freezing it).
pub fn finish(child: &mut Child, limit: Duration) -> Run {
    // Read both outputs on their own threads: a program that fills one
    // pipe while we wait on the other would otherwise stall.
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let read_out = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_string(&mut s);
        }
        s
    });
    let read_err = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(st) = child.try_wait().expect("wait for flockbar") {
            break st;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("flockbar took longer than {limit:?} and was stopped");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Run {
        status,
        stdout: read_out.join().unwrap_or_default(),
        stderr: read_err.join().unwrap_or_default(),
    }
}

// ---------------------------------------------------------------------------
// Reading the table
// ---------------------------------------------------------------------------

/// The parts of a printed (plain, not grouped) table.
pub struct Table<'a> {
    pub header: &'a str,
    pub rows: Vec<&'a str>,
    pub footer: &'a str,
    /// The line about the whole machine ("CPU 12% · ..."), if printed.
    pub machine: Option<&'a str>,
}

/// Split the table flockbar prints into header, rows, footer and machine
/// line. Panics (failing the test) if it isn't shaped like a table.
pub fn parse_table(out: &str) -> Table<'_> {
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines.first().is_some_and(|l| l.starts_with("PID")),
        "no header line in:\n{out}"
    );
    let blank = lines
        .iter()
        .position(|l| l.is_empty())
        .unwrap_or_else(|| panic!("no blank line before the footer in:\n{out}"));
    Table {
        header: lines[0],
        rows: lines[1..blank].to_vec(),
        footer: lines
            .get(blank + 1)
            .unwrap_or_else(|| panic!("no footer in:\n{out}")),
        machine: lines.get(blank + 2).copied().filter(|l| !l.is_empty()),
    }
}

/// The value in column `title` of a table row: the text starting under
/// the column's title, up to the next space. Widths are counted in
/// characters, as flockbar pads them.
pub fn column(header: &str, row: &str, title: &str) -> String {
    let at = header
        .find(title)
        .unwrap_or_else(|| panic!("no {title} column in: {header}"));
    row.chars()
        .skip(at)
        .take_while(|c| !c.is_whitespace())
        .collect()
}

/// Is this table row drawn as a helper (its NAME starting with "└ ")?
pub fn drawn_as_helper(t: &Table, row: &str) -> bool {
    t.header.find("NAME").is_some_and(|at| {
        row.chars()
            .skip(at)
            .collect::<String>()
            .trim_start()
            .starts_with("└ ")
    })
}

/// The footer's numbers: (sessions, busy, idle), from
/// "3 sessions · 1 busy · 2 idle · Ghostty 3". A helper count after the
/// sessions ("5 sessions (2 helpers)") must match the rows drawn as
/// helpers (NAME starting with "└ "). Stand-ins started from inside a real
/// Claude Code session count as its helpers, so it can appear in any test.
pub fn footer_counts(t: &Table) -> (usize, usize, usize) {
    let footer = t.footer;
    let drawn_as_helpers = t.rows.iter().filter(|r| drawn_as_helper(t, r)).count();
    let mut parts: Vec<&str> = footer.split(" · ").collect();
    let mut helpers = 0;
    if let Some(first) = parts.first_mut() {
        if let Some((sessions, rest)) = first.split_once(" (") {
            let n = rest
                .strip_suffix(" helper)")
                .or_else(|| rest.strip_suffix(" helpers)"))
                .unwrap_or_else(|| panic!("odd footer part {first:?} in: {footer}"));
            helpers = n
                .parse()
                .unwrap_or_else(|_| panic!("odd helper count {first:?} in: {footer}"));
            *first = sessions;
        }
    }
    assert_eq!(
        helpers, drawn_as_helpers,
        "the footer's helper count doesn't match the rows drawn as helpers: {footer}"
    );
    // "1 waiting" (sessions blocked on you) comes before busy, only when
    // there are some; a real session may be waiting, so it's skipped here.
    if parts.get(1).is_some_and(|p| p.ends_with(" waiting")) {
        parts.remove(1);
    }
    let num = |i: usize, words: &[&str]| -> usize {
        let p = parts
            .get(i)
            .unwrap_or_else(|| panic!("footer too short: {footer}"));
        let (n, word) = p
            .split_once(' ')
            .unwrap_or_else(|| panic!("odd footer part {p:?} in: {footer}"));
        assert!(words.contains(&word), "odd footer part {p:?} in: {footer}");
        n.parse()
            .unwrap_or_else(|_| panic!("odd footer number {p:?} in: {footer}"))
    };
    (
        num(0, &["session", "sessions"]),
        num(1, &["busy"]),
        num(2, &["idle"]),
    )
}

// ---------------------------------------------------------------------------
// A fake local model server
// ---------------------------------------------------------------------------

/// A tiny HTTP server on a free port of 127.0.0.1, answering every
/// request with whatever `reply` returns for its path. Stopped when the
/// guard is dropped. It reads each whole request before answering, as a
/// real server does (closing with unread data makes Windows reset the
/// connection, losing the reply).
pub struct FakeServer {
    pub port: u16,
    stop: Arc<AtomicBool>,
    /// The paths asked for, in order.
    pub paths: Arc<Mutex<Vec<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FakeServer {
    pub fn start(reply: fn(&str) -> String) -> FakeServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a free port");
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let paths = Arc::new(Mutex::new(Vec::new()));
        let (stop2, paths2) = (stop.clone(), paths.clone());
        let thread = std::thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                let Ok((mut conn, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let _ = conn.set_nonblocking(false);
                let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                let mut got = Vec::new();
                let mut buf = [0u8; 1024];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match conn.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&got);
                // "GET /v1/models HTTP/1.0" -> "/v1/models"
                let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
                paths2.lock().unwrap().push(path.clone());
                let _ = conn.write_all(reply(&path).as_bytes());
                let _ = conn.shutdown(std::net::Shutdown::Write);
            }
        });
        FakeServer {
            port,
            stop,
            paths,
            thread: Some(thread),
        }
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A free port on 127.0.0.1 with nothing listening (found by opening one
/// and closing it again).
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
