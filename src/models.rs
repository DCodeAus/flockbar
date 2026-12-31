//! Local model servers: LM Studio, Ollama and llama.cpp.
//!
//! WHAT IT DOES
//!   Finds these servers in the process list, adds up the CPU and memory
//!   they (and their helper processes) use, and asks each one which models
//!   it has loaded, e.g. "LM Studio · qwen3-32b (19.1 GB)".
//!
//! IT NEVER STARTS ANYTHING
//!   A server is only asked about its models if its process is already
//!   running, and only over this computer's own network address
//!   (127.0.0.1), with a short timeout. Nothing is ever sent anywhere else.
//!
//! HOW EACH IS ASKED (from each project's API docs)
//!   Ollama: GET /api/ps on port 11434, the models in memory with sizes.
//!
//!   LM Studio: GET /api/v1/models on port 1234; a model is loaded if its
//!   `loaded_instances` list isn't empty (older versions: GET
//!   /api/v0/models, `state` = "loaded"). LM Studio only answers when its
//!   server is switched on (Developer tab > Start server, or
//!   `lms server start`); otherwise we show "server off".
//!
//!   llama.cpp: GET /v1/models on the port it was started with (--port),
//!   or its defaults (9931 in current versions, 8080 in older ones).
//!
//! WHO IS ON THE OTHER END?
//!   Any program on this computer could open one of those ports first and
//!   answer with made-up models. So before asking, we check which process
//!   is listening on the port, and only ask if every listener is the
//!   server we found in the process list (or one of its helpers). If
//!   another program holds the port, or we can't tell, the server is
//!   still listed but its models show as unknown, with the reason.
//!     macOS: `lsof` lists the processes listening on the port.
//!     Linux: /proc/net/tcp lists listening sockets, and /proc/<pid>/fd
//!       shows which of them the server's processes have open.
//!     Windows: `netstat -ano` lists listening ports with their process.

use crate::procs::Proc;
use crate::usage::{Sampler, Usage};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// One running model server.
#[derive(Serialize, Clone, Debug)]
pub struct ModelServer {
    /// "lmstudio", "ollama" or "llamacpp".
    pub kind: String,
    /// "LM Studio", "Ollama" or "llama.cpp".
    pub name: String,
    pub pid: u32,
    /// CPU and memory of the server and its helper processes.
    #[serde(flatten)]
    pub usage: Usage,
    /// The models it has loaded. None means we couldn't ask (see `note`).
    pub models: Option<Vec<LoadedModel>>,
    /// Why the models are unknown, e.g. "server off".
    pub note: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct LoadedModel {
    pub name: String,
    /// The model's size in bytes, as the server reports it.
    pub size_bytes: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    LmStudio,
    Ollama,
    LlamaCpp,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Kind::LmStudio => "lmstudio",
            Kind::Ollama => "ollama",
            Kind::LlamaCpp => "llamacpp",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Kind::LmStudio => "LM Studio",
            Kind::Ollama => "Ollama",
            Kind::LlamaCpp => "llama.cpp",
        }
    }
}

/// Which kind of model server is this process, if any? Only the top
/// process of each server counts; its helpers are part of its total.
fn classify(p: &Proc) -> Option<Kind> {
    // LM Studio's main app ("LM Studio" on macOS and Windows, "lm-studio"
    // on Linux). Its helpers have other names ("LM Studio Helper"), so only
    // the main one matches.
    if p.name == "LM Studio" || p.name == "lm-studio" {
        return Some(Kind::LmStudio);
    }
    // llmster: LM Studio's background server, which runs without the app
    // (started by `lms daemon up` or `lms server start`, or at login).
    // LM Studio's own `lms` tool calls this process "llmster". `lms`
    // itself is only the command-line client, so it doesn't count.
    if p.name == "llmster" {
        return Some(Kind::LmStudio);
    }
    // `ollama serve`: the server itself (started by the Ollama app or by
    // hand). Not `ollama run` / `ollama ps` (the command-line client) and
    // not `ollama runner` (a worker the server starts per model).
    if p.name == "ollama" {
        // Split the way agents.rs does, so a quoted Windows path with
        // spaces ("C:\Users\Sam Lee\...\ollama.exe" serve) is one word.
        let words = crate::agents::words(&p.args);
        if words.get(1).map(String::as_str) == Some("serve") {
            return Some(Kind::Ollama);
        }
    }
    if p.name == "llama-server" {
        return Some(Kind::LlamaCpp);
    }
    None
}

/// Find every running model server, with its usage and loaded models.
/// The servers are asked at the same time, each on its own short-lived
/// thread, so the slowest one (not the total) decides how long this takes.
pub fn find(
    procs: &[Proc],
    by_pid: &HashMap<u32, &Proc>,
    children: &HashMap<u32, Vec<u32>>,
    sampler: &Sampler,
) -> Vec<ModelServer> {
    let found = servers(procs, by_pid, children);
    let answers = ask_all(&found).into_iter().map(Some).collect();
    rows(&found, answers, children, sampler)
}

/// A model server found in the process list, with what's needed to ask it
/// which models it has loaded. Everything is owned, so the asking can
/// happen on another thread (see lib.rs's `Refresher`).
#[derive(Clone, Debug)]
pub(crate) struct Found {
    kind: Kind,
    proc: Proc,
    /// The server and every process it started: the only processes
    /// allowed to be listening on the port we ask.
    tree: HashSet<u32>,
}

/// What asking a server gives: its loaded models, or why they're unknown.
pub(crate) type Answer = Result<Vec<LoadedModel>, String>;

/// Which server a `Found` is, for keeping its answer between refreshes:
/// its process id and kind.
pub(crate) type Key = (u32, &'static str);

impl Found {
    pub(crate) fn key(&self) -> Key {
        (self.proc.pid, self.kind.id())
    }
}

/// Why the models are unknown while a new server is still being asked
/// (menu bar app and `--watch` only; a one-off run waits for the answer).
pub(crate) const CHECKING: &str = "checking";

/// Every running model server in the process list. Quick: nothing is asked.
pub(crate) fn servers(
    procs: &[Proc],
    by_pid: &HashMap<u32, &Proc>,
    children: &HashMap<u32, Vec<u32>>,
) -> Vec<Found> {
    let mut out = Vec::new();
    for p in procs {
        let Some(kind) = classify(p) else { continue };
        // A llama-server started by Ollama or LM Studio is part of that
        // server, not a separate one; so is an llmster started by the LM
        // Studio app.
        if (kind == Kind::LlamaCpp || p.name == "llmster") && has_server_ancestor(p, by_pid) {
            continue;
        }
        // LM Studio's app and its background server (llmster) share port
        // 1234, and either may be the one holding it, so for LM Studio all
        // of its processes count.
        let mut tree: HashSet<u32> = HashSet::new();
        for q in procs {
            if q.pid == p.pid || (kind == Kind::LmStudio && classify(q) == Some(Kind::LmStudio)) {
                tree.extend(crate::usage::tree_pids(q.pid, children, &HashSet::new()));
            }
        }
        out.push(Found {
            kind,
            proc: p.clone(),
            tree,
        });
    }
    out
}

/// Ask each server which models it has loaded, all at once (one thread
/// per server). Each ask is bounded by its own time limits (`get` and
/// TOOL_LIMIT), so this takes as long as the slowest server, at most a
/// few seconds. The answers are in the same order as `found`.
pub(crate) fn ask_all(found: &[Found]) -> Vec<Answer> {
    // Who listens on which port, looked up at most once for all of them.
    let ports = Ports::default();
    if found.len() <= 1 {
        return found
            .iter()
            .map(|f| ask(f.kind, &f.proc, &f.tree, &ports))
            .collect();
    }
    std::thread::scope(|scope| {
        let asks: Vec<_> = found
            .iter()
            .map(|f| {
                let ports = &ports;
                scope.spawn(move || ask(f.kind, &f.proc, &f.tree, ports))
            })
            .collect();
        asks.into_iter()
            .map(|a| a.join().unwrap_or_else(|_| Err("couldn't ask".into())))
            .collect()
    })
}

/// The rows to show: each server's usage, fresh from `sampler`, and its
/// answer (None: not asked yet, shown as "checking"). `answers` is in the
/// same order as `found`.
pub(crate) fn rows(
    found: &[Found],
    answers: Vec<Option<Answer>>,
    children: &HashMap<u32, Vec<u32>>,
    sampler: &Sampler,
) -> Vec<ModelServer> {
    let mut out: Vec<ModelServer> = found
        .iter()
        .zip(answers)
        .map(|(f, answer)| {
            let (models, note) = match answer {
                Some(Ok(m)) => (Some(m), None),
                Some(Err(why)) => (None, Some(why)),
                None => (None, Some(CHECKING.into())),
            };
            ModelServer {
                kind: f.kind.id().into(),
                name: f.kind.name().into(),
                pid: f.proc.pid,
                usage: sampler.tree(f.proc.pid, children),
                models,
                note,
            }
        })
        .collect();
    out.sort_by_key(|s| (s.name.clone(), s.pid));
    out
}

fn has_server_ancestor(p: &Proc, by_pid: &HashMap<u32, &Proc>) -> bool {
    let mut cur = by_pid.get(&p.ppid).copied();
    let mut hops = 0;
    while let Some(q) = cur {
        hops += 1;
        if hops > 32 || q.pid <= 1 {
            break;
        }
        if matches!(classify(q), Some(Kind::Ollama | Kind::LmStudio)) {
            return true;
        }
        cur = by_pid.get(&q.ppid).copied();
    }
    false
}

/// Why the models are unknown when another program holds the port.
const HELD: &str = "port held by another program";
/// Why the models are unknown when we couldn't see who holds the port.
const UNCHECKED: &str = "couldn't check who owns the port";

/// Ask a running server which models it has loaded. `tree` is the server
/// and its helper processes; a port is only asked if they own it.
///
/// There's a short gap between checking who owns the port and connecting
/// to it (milliseconds; for LM Studio, one check covers both of its
/// requests). If the server quit in exactly that gap and another program
/// grabbed the port, that program would be asked instead. The worst it
/// could do is show made-up model names (every reply is cleaned before
/// it's shown, and nothing is sent but a plain GET), and the next ask
/// checks again (the next one-off run, or within 15 seconds in the menu
/// bar app and `--watch`; see schedule.rs). Closing the gap completely would mean asking the
/// operating system who owns the very connection we opened, which needs a
/// different tool on each system, so it's left as is.
fn ask(
    kind: Kind,
    p: &Proc,
    tree: &HashSet<u32>,
    ports: &Ports,
) -> Result<Vec<LoadedModel>, String> {
    match kind {
        Kind::Ollama => {
            ports.owned_by_server(11434, tree, "not answering")?;
            let body = get(11434, "/api/ps").map_err(|_| "not answering".to_string())?;
            parse_ollama(&body).ok_or_else(|| "unexpected reply".into())
        }
        Kind::LmStudio => {
            // Checked once for both requests below.
            ports.owned_by_server(1234, tree, "server off")?;
            lmstudio_models(get(1234, "/api/v1/models"), || get(1234, "/api/v0/models"))
        }
        Kind::LlamaCpp => {
            let candidates = match flag_value(&p.args, "--port").and_then(|v| v.parse().ok()) {
                Some(port) => vec![port],
                None => vec![9931, 8080],
            };
            // If no port answers, say the most useful reason: another
            // program on a port matters more than not being able to check,
            // which matters more than nothing listening.
            let mut why = "not answering";
            for port in candidates {
                match ports.check(port, tree) {
                    PortCheck::Server => {
                        if let Ok(body) = get(port, "/v1/models") {
                            if let Some(m) = parse_llamacpp(&body) {
                                return Ok(m);
                            }
                        }
                    }
                    PortCheck::Nobody => {}
                    PortCheck::Other => why = HELD,
                    PortCheck::Unknown if why != HELD => why = UNCHECKED,
                    PortCheck::Unknown => {}
                }
            }
            Err(why.into())
        }
    }
}

/// LM Studio's answer, from its reply to /api/v1/models and (only asked if
/// that one doesn't list models) /api/v0/models. A server set to require
/// an API token answers both with 401 Unauthorized (or 403), and
/// that's worth saying: "server off" would send people looking in the wrong
/// place. So a refusal from either request wins over the other request
/// simply failing.
fn lmstudio_models(
    v1: Result<String, GetError>,
    v0: impl FnOnce() -> Result<String, GetError>,
) -> Result<Vec<LoadedModel>, String> {
    let refused = |r: &Result<String, GetError>| matches!(r, Err(GetError::Status(401 | 403)));
    if let Ok(body) = &v1 {
        if let Some(m) = parse_lmstudio_v1(body) {
            return Ok(m);
        }
    }
    let v0 = v0();
    if let Ok(body) = &v0 {
        if let Some(m) = parse_lmstudio_v0(body) {
            return Ok(m);
        }
    }
    // Some versions might answer 200 with an error object instead; one
    // whose `error` talks about a token or authorisation means the same.
    // Only the `error` field is looked at, so a model list that mentions
    // tokens (`max_tokens`, a "tokenizer" model) can't be mistaken for it.
    let says_token = |r: &Result<String, GetError>| {
        r.as_ref().is_ok_and(|body| {
            serde_json::from_str::<Value>(body).is_ok_and(|v| {
                let e = v.get("error").map(Value::to_string).unwrap_or_default();
                let e = e.to_ascii_lowercase();
                e.contains("token") || e.contains("unauthori")
            })
        })
    };
    if refused(&v1) || refused(&v0) || says_token(&v1) || says_token(&v0) {
        Err("needs an API token".into())
    } else if v0.is_ok() {
        // It answered, but not with a model list we recognise.
        Err("unexpected reply".into())
    } else {
        Err("server off".into())
    }
}

/// The longest a port check's tool (lsof or netstat) may take. If it's
/// stuck, the models show as unknown rather than holding up the refresh.
#[cfg_attr(target_os = "linux", allow(dead_code))]
const TOOL_LIMIT: Duration = Duration::from_secs(2);

/// Looks up who is listening on local ports. Made once per round of asks
/// and shared by the servers' threads (hence the OnceLock):
/// Windows' netstat lists every port in one go, and Linux's socket tables
/// are read once, so several ports cost the same as one. (macOS asks
/// lsof about each port, which is quick.)
#[derive(Default)]
struct Ports {
    /// netstat's output (Windows) or the socket tables (Linux), once
    /// read. None inside means they couldn't be read.
    #[cfg(any(windows, target_os = "linux"))]
    table: std::sync::OnceLock<Option<String>>,
}

impl Ports {
    /// Ok if the server (or one of its helpers) is what's listening on
    /// `port`; otherwise the reason to show instead of its models.
    /// `nobody` is the reason when nothing is listening at all.
    fn owned_by_server(&self, port: u16, tree: &HashSet<u32>, nobody: &str) -> Result<(), String> {
        match self.check(port, tree) {
            PortCheck::Server => Ok(()),
            PortCheck::Nobody => Err(nobody.into()),
            PortCheck::Other => Err(HELD.into()),
            PortCheck::Unknown => Err(UNCHECKED.into()),
        }
    }
}

/// Who is listening on a port, compared with the server we found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PortCheck {
    /// Every listener is the server or one of its helpers: safe to ask.
    Server,
    /// Nothing is listening.
    Nobody,
    /// Some other program is listening (perhaps alongside the server).
    Other,
    /// We couldn't find out.
    Unknown,
}

/// The rule, given the ids of the processes listening on a port (None if
/// we couldn't find out) and the server's own processes. Every listener
/// has to be the server's, not just one of them: on macOS another program
/// can listen on 127.0.0.1 alongside a server listening on all addresses,
/// and then it's the one that gets our connection. (Linux has its own
/// version of the rule, `decide_linux`.)
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn decide(owners: Option<&[u32]>, tree: &HashSet<u32>) -> PortCheck {
    match owners {
        None => PortCheck::Unknown,
        Some([]) => PortCheck::Nobody,
        Some(o) if o.iter().all(|pid| tree.contains(pid)) => PortCheck::Server,
        Some(_) => PortCheck::Other,
    }
}

/// macOS (and other Unix systems with `lsof`): ask `lsof` which processes
/// listen on the port.
#[cfg(all(unix, not(target_os = "linux")))]
impl Ports {
    fn check(&self, port: u16, tree: &HashSet<u32>) -> PortCheck {
        decide(port_owner_pids(port).as_deref(), tree)
    }
}

/// The ids of the processes listening on TCP `port`, from
/// `lsof -nP -iTCP:<port> -sTCP:LISTEN -t` (-n and -P skip slow name
/// lookups; -t prints just the ids). None if lsof isn't there or takes
/// longer than TOOL_LIMIT. lsof prints nothing both when nothing listens
/// and on errors; either way the server isn't asked, so that's safe.
#[cfg(all(unix, not(target_os = "linux")))]
fn port_owner_pids(port: u16) -> Option<Vec<u32>> {
    // Only trust an empty answer from the real lsof in a system folder.
    if !std::path::Path::new(&crate::procs::system_tool("lsof")).is_absolute() {
        return None;
    }
    let filter = format!("-iTCP:{port}");
    let out = crate::procs::run_for("lsof", &["-nP", &filter, "-sTCP:LISTEN", "-t"], TOOL_LIMIT)?;
    Some(parse_lsof(&out))
}

/// `lsof -t` output: one process id per line. Anything else is skipped.
#[cfg_attr(any(not(unix), target_os = "linux"), allow(dead_code))]
fn parse_lsof(out: &str) -> Vec<u32> {
    let mut pids: Vec<u32> = out.lines().filter_map(|l| l.trim().parse().ok()).collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// Windows: ask `netstat -ano` (once per refresh) which processes listen
/// on the port.
#[cfg(windows)]
impl Ports {
    fn check(&self, port: u16, tree: &HashSet<u32>) -> PortCheck {
        let out = self.table.get_or_init(|| {
            // Only the real netstat in Windows' own folder: without
            // SystemRoot we couldn't be sure which program would run.
            let netstat = crate::procs::system_tool("netstat.exe");
            if !std::path::Path::new(&netstat).is_absolute() {
                return None;
            }
            crate::procs::run_for("netstat.exe", &["-ano"], TOOL_LIMIT)
        });
        match out {
            Some(text) => decide(parse_netstat(text, port).as_deref(), tree),
            None => PortCheck::Unknown,
        }
    }
}

/// `netstat -ano` output: the ids of the processes listening on TCP
/// `port`, over IPv4 or IPv6. A row looks like
/// "  TCP    127.0.0.1:11434    0.0.0.0:0    LISTENING    4242".
/// The state word is translated on non-English Windows, so a listening
/// row is spotted by its remote address instead, which is always
/// "0.0.0.0:0" or "[::]:0". None if no TCP rows were found at all (netstat
/// didn't run, or printed something we don't understand).
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_netstat(out: &str, port: u16) -> Option<Vec<u32>> {
    let mut saw_tcp = false;
    let mut pids = Vec::new();
    for line in out.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 || !matches!(cols[0], "TCP" | "TCPv6") {
            continue;
        }
        saw_tcp = true;
        let local_port = cols[1]
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse::<u16>().ok());
        let listening = matches!(cols[2], "0.0.0.0:0" | "[::]:0");
        let pid = cols[cols.len() - 1].parse::<u32>().ok();
        if let (true, Some(lp), Some(pid)) = (listening, local_port, pid) {
            if lp == port {
                pids.push(pid);
            }
        }
    }
    pids.sort_unstable();
    pids.dedup();
    saw_tcp.then_some(pids)
}

/// Linux: no tool needed. /proc/net/tcp and tcp6 list every listening
/// socket with its owner's user id and an "inode" number, and
/// /proc/<pid>/fd shows which sockets a process has open (as links named
/// "socket:[inode]"). Only the server's own processes are looked at.
#[cfg(target_os = "linux")]
impl Ports {
    fn check(&self, port: u16, tree: &HashSet<u32>) -> PortCheck {
        use std::os::unix::fs::MetadataExt;
        // Both socket tables, read once per refresh. (Each starts with a
        // heading line, which the parser skips.)
        let tables = self.table.get_or_init(|| {
            let mut text = String::new();
            let mut read_any = false;
            for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
                if let Ok(t) = std::fs::read_to_string(table) {
                    read_any = true;
                    text.push_str(&t);
                    text.push('\n');
                }
            }
            read_any.then_some(text)
        });
        let Some(tables) = tables else {
            return PortCheck::Unknown;
        };
        let listeners = parse_proc_net_tcp(tables, port);
        if listeners.is_empty() {
            return PortCheck::Nobody;
        }
        let me = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
        let mut seen = SocketsSeen::default();
        for pid in tree {
            match std::fs::read_dir(format!("/proc/{pid}/fd")) {
                Ok(fds) => {
                    for fd in fds.flatten() {
                        if let Ok(target) = std::fs::read_link(fd.path()) {
                            if let Some(inode) = socket_inode(&target.to_string_lossy()) {
                                seen.inodes.insert(inode);
                            }
                        }
                    }
                }
                // A server running as another user (Ollama's Linux
                // installer sets one up) doesn't let us see its open
                // files. Note whose it is instead. A process that has just
                // ended has nothing open, so it's simply skipped.
                Err(_) => match std::fs::metadata(format!("/proc/{pid}")) {
                    Ok(m) if Some(m.uid()) != me => {
                        seen.other_users.insert(m.uid());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    _ => seen.unreadable = true,
                },
            }
        }
        decide_linux(&listeners, &seen, me)
    }
}

/// A listening socket from /proc/net/tcp: its inode number and the user
/// id of whoever opened it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Listener {
    inode: u64,
    uid: u32,
}

/// What we could see of the server's processes on Linux.
#[derive(Default, Debug)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct SocketsSeen {
    /// The sockets the server's processes have open.
    inodes: HashSet<u64>,
    /// The user ids of server processes run by another user, whose open
    /// files we aren't allowed to see.
    other_users: HashSet<u32>,
    /// A server process we couldn't look at at all.
    unreadable: bool,
}

/// The Linux rule: every listener must be one of the server's open
/// sockets. When the server runs as another user and we can't see its
/// sockets, a listener opened by that same user counts too: a program
/// running as you couldn't have opened a socket as someone else.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn decide_linux(listeners: &[Listener], seen: &SocketsSeen, me: Option<u32>) -> PortCheck {
    if listeners.is_empty() {
        return PortCheck::Nobody;
    }
    let mut unmatched = false;
    for l in listeners {
        if seen.inodes.contains(&l.inode) {
            continue;
        }
        // The other-user allowance needs to know who we are: without our
        // own user id, any listener could be ours, so we can't tell.
        let Some(me) = me else {
            return PortCheck::Unknown;
        };
        if !(l.uid != me && seen.other_users.contains(&l.uid)) {
            unmatched = true;
        }
    }
    match (unmatched, seen.unreadable) {
        (false, _) => PortCheck::Server,
        // The listener might belong to a server process we couldn't see.
        (true, true) => PortCheck::Unknown,
        (true, false) => PortCheck::Other,
    }
}

/// The listening sockets on `port` in /proc/net/tcp or /proc/net/tcp6.
/// A line looks like
/// "0: 0100007F:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000  0 81234 ..."
/// (the local address and port in hex, state 0A = listening, then the
/// owner's user id in column 8 and the socket's inode in column 10).
/// Every listening address counts, not just 127.0.0.1, which only makes
/// the check stricter.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_net_tcp(text: &str, port: u16) -> Vec<Listener> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 10 || cols[3] != "0A" {
            continue;
        }
        let local_port = cols[1]
            .rsplit_once(':')
            .and_then(|(_, p)| u16::from_str_radix(p, 16).ok());
        if local_port != Some(port) {
            continue;
        }
        if let (Ok(uid), Ok(inode)) = (cols[7].parse(), cols[9].parse()) {
            out.push(Listener { inode, uid });
        }
    }
    out
}

/// "socket:[81234]" (where a /proc/<pid>/fd link points) -> 81234.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn socket_inode(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// Anything else (no /proc, lsof or netstat): we can't tell, so don't ask.
#[cfg(not(any(unix, windows)))]
impl Ports {
    fn check(&self, _port: u16, _tree: &HashSet<u32>) -> PortCheck {
        PortCheck::Unknown
    }
}

/// The value after `--flag` (or `--flag=value`) in a command line.
pub(crate) fn flag_value(args: &str, flag: &str) -> Option<String> {
    let mut it = args.split_whitespace();
    while let Some(a) = it.next() {
        if a == flag {
            return it.next().map(str::to_string);
        }
        if let Some(v) = a.strip_prefix(&format!("{flag}=")) {
            return Some(v.to_string());
        }
    }
    None
}

/// Why `get` didn't return a reply body.
#[derive(Clone, Debug, PartialEq, Eq)]
enum GetError {
    /// No connection, too slow, too big, or not an HTTP reply.
    Failed,
    /// The server answered with this status instead of 200 OK.
    Status(u16),
}

/// A tiny HTTP GET to this computer only (127.0.0.1), with short timeouts
/// so a stuck server can never slow the menu down. HTTP/1.0 keeps replies
/// simple (no chunked encoding). Returns the body of a 200 reply; any
/// other status comes back as `GetError::Status`, so a caller can tell
/// "refused" (401) from "not there".
fn get(port: u16, path: &str) -> Result<String, GetError> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(300))
        .map_err(|_| GetError::Failed)?;
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    // Send the request in one piece. (Writing it bit by bit can leave part
    // of it unread when a small server replies and closes, which Windows
    // treats as a reset, losing the reply.)
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|_| GetError::Failed)?;
    // Read the reply, with two limits so a misbehaving (or hostile) local
    // program can't hold us up or fill memory: at most 8 MB (a model list
    // is a few KB) and at most 2 seconds in total, however slowly it
    // trickles in.
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(GetError::Failed); // too slow: give up rather than wait
        }
        let _ = stream.set_read_timeout(Some(left));
        match stream.read(&mut buf) {
            Ok(0) => break, // the server finished its reply
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_BYTES {
                    return Err(GetError::Failed);
                }
            }
            Err(_) => return Err(GetError::Failed),
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").ok_or(GetError::Failed)?;
    // The status is the second word of the first line: "HTTP/1.0 200 OK".
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok());
    match status {
        Some(200) => Ok(body.to_string()),
        Some(code) => Err(GetError::Status(code)),
        None => Err(GetError::Failed),
    }
}

/// Ollama: {"models":[{"name":"mistral:latest","size":5137025024,...}]}
pub(crate) fn parse_ollama(body: &str) -> Option<Vec<LoadedModel>> {
    let v: Value = serde_json::from_str(body).ok()?;
    Some(
        v.get("models")?
            .as_array()?
            .iter()
            .filter_map(|m| {
                Some(LoadedModel {
                    name: m.get("name")?.as_str()?.to_string(),
                    size_bytes: m.get("size").and_then(Value::as_u64),
                })
            })
            .collect(),
    )
}

/// LM Studio v1: {"models":[{"key":..,"display_name":..,"size_bytes":..,
/// "loaded_instances":[...]}]}. A model counts as loaded when
/// loaded_instances isn't empty.
pub(crate) fn parse_lmstudio_v1(body: &str) -> Option<Vec<LoadedModel>> {
    let v: Value = serde_json::from_str(body).ok()?;
    Some(
        v.get("models")?
            .as_array()?
            .iter()
            .filter(|m| {
                m.get("loaded_instances")
                    .and_then(Value::as_array)
                    .is_some_and(|l| !l.is_empty())
            })
            .filter_map(|m| {
                let name = m
                    .get("key")
                    .or_else(|| m.get("display_name"))?
                    .as_str()?
                    .to_string();
                Some(LoadedModel {
                    name,
                    size_bytes: m.get("size_bytes").and_then(Value::as_u64),
                })
            })
            .collect(),
    )
}

/// LM Studio v0: {"data":[{"id":..,"state":"loaded"|"not-loaded",...}]}
pub(crate) fn parse_lmstudio_v0(body: &str) -> Option<Vec<LoadedModel>> {
    let v: Value = serde_json::from_str(body).ok()?;
    Some(
        v.get("data")?
            .as_array()?
            .iter()
            .filter(|m| m.get("state").and_then(Value::as_str) == Some("loaded"))
            .filter_map(|m| {
                Some(LoadedModel {
                    name: m.get("id")?.as_str()?.to_string(),
                    size_bytes: None,
                })
            })
            .collect(),
    )
}

/// llama.cpp: {"data":[{"id":"../models/x.gguf","meta":{"size":4912898304}}]}
/// The id is usually the model's file path; show just the file name.
pub(crate) fn parse_llamacpp(body: &str) -> Option<Vec<LoadedModel>> {
    let v: Value = serde_json::from_str(body).ok()?;
    Some(
        v.get("data")?
            .as_array()?
            .iter()
            .filter_map(|m| {
                let id = m.get("id")?.as_str()?;
                let name = id.rsplit(['/', '\\']).next().unwrap_or(id);
                let name = name.strip_suffix(".gguf").unwrap_or(name).to_string();
                Some(LoadedModel {
                    name,
                    size_bytes: m
                        .get("meta")
                        .and_then(|x| x.get("size"))
                        .and_then(Value::as_u64),
                })
            })
            .collect(),
    )
}

/// One line about a server, e.g.
/// "LM Studio · qwen3-32b (19.1 GB) · CPU 4% · 21.3 GB".
pub fn describe(s: &ModelServer) -> String {
    // Model names come from the server's reply, so they're cleaned of
    // control characters before being shown (see text.rs).
    use crate::text::safe_text;
    let models = match (&s.models, &s.note) {
        (Some(m), _) if m.is_empty() => "no model loaded".to_string(),
        (Some(m), _) => m
            .iter()
            .map(|x| match x.size_bytes {
                Some(b) => format!("{} ({})", safe_text(&x.name), crate::usage::human_bytes(b)),
                None => safe_text(&x.name).into_owned(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        (None, Some(why)) if why == CHECKING => "checking models".to_string(),
        (None, Some(why)) => format!("models unknown ({})", safe_text(why)),
        (None, None) => "models unknown".to_string(),
    };
    format!(
        "{} · {} · CPU {:.0}% · {}",
        safe_text(&s.name),
        models,
        s.usage.cpu_percent,
        crate::usage::human_bytes(s.usage.memory_bytes)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::fake;

    #[test]
    fn which_processes_are_servers() {
        let lm = fake(
            1,
            0,
            "/Applications/LM Studio.app/Contents/MacOS/LM Studio",
            "",
        );
        assert_eq!(classify(&lm), Some(Kind::LmStudio));
        let helper = fake(2, 1, "/Applications/LM Studio.app/Contents/Frameworks/LM Studio Helper.app/Contents/MacOS/LM Studio Helper", "");
        assert_eq!(classify(&helper), None);
        assert_eq!(
            classify(&fake(3, 1, "/usr/local/bin/ollama", "ollama serve")),
            Some(Kind::Ollama)
        );
        assert_eq!(
            classify(&fake(4, 1, "/usr/local/bin/ollama", "ollama run llama3")),
            None
        );
        // Windows, installed under a user folder with a space in its name.
        let windows = |args: &str| {
            let mut p = fake(
                6,
                1,
                r"C:\Users\Sam Lee\AppData\Local\Programs\Ollama\ollama.exe",
                args,
            );
            p.name = "ollama".into();
            classify(&p)
        };
        assert_eq!(
            windows(r#""C:\Users\Sam Lee\AppData\Local\Programs\Ollama\ollama.exe" serve"#),
            Some(Kind::Ollama)
        );
        assert_eq!(
            windows(r#""C:\Users\Sam Lee\AppData\Local\Programs\Ollama\ollama.exe" run llama3"#),
            None
        );
        assert_eq!(
            classify(&fake(
                5,
                3,
                "/usr/local/bin/ollama",
                "ollama runner --model x"
            )),
            None
        );
        assert_eq!(
            classify(&fake(6, 1, "llama-server", "llama-server -m m.gguf")),
            Some(Kind::LlamaCpp)
        );
        assert_eq!(classify(&fake(7, 1, "node", "node server.js")), None);
        // LM Studio's background server counts; its command-line tool
        // doesn't.
        assert_eq!(
            classify(&fake(8, 1, "/Users/x/.lmstudio/llmster/llmster", "llmster")),
            Some(Kind::LmStudio)
        );
        assert_eq!(
            classify(&fake(
                9,
                1,
                "/Users/x/.lmstudio/bin/lms",
                "lms server start"
            )),
            None
        );
    }

    #[test]
    fn llama_server_inside_ollama_is_not_separate() {
        let procs = [
            fake(10, 1, "/usr/local/bin/ollama", "ollama serve"),
            fake(11, 10, "llama-server", "llama-server --port 50000"),
        ];
        let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        assert!(has_server_ancestor(&procs[1], &by_pid));
        assert!(!has_server_ancestor(&procs[0], &by_pid));
    }

    #[test]
    fn llmster_inside_the_lm_studio_app_is_not_separate() {
        let procs = [
            fake(
                20,
                1,
                "/Applications/LM Studio.app/Contents/MacOS/LM Studio",
                "",
            ),
            fake(21, 20, "/Users/x/.lmstudio/llmster/llmster", "llmster"),
            fake(30, 1, "/Users/x/.lmstudio/llmster/llmster", "llmster"),
        ];
        let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        assert!(has_server_ancestor(&procs[1], &by_pid));
        // Running on its own (no app open), it's the LM Studio server.
        assert!(!has_server_ancestor(&procs[2], &by_pid));
    }

    #[test]
    fn flags() {
        assert_eq!(
            flag_value("llama-server -m x.gguf --port 8081", "--port").as_deref(),
            Some("8081")
        );
        assert_eq!(
            flag_value("llama-server --port=9000", "--port").as_deref(),
            Some("9000")
        );
        assert_eq!(flag_value("llama-server -m x.gguf", "--port"), None);
    }

    #[test]
    fn replies() {
        let ollama = r#"{"models":[{"name":"mistral:latest","model":"mistral:latest","size":5137025024,"size_vram":5137025024}]}"#;
        assert_eq!(
            parse_ollama(ollama),
            Some(vec![LoadedModel {
                name: "mistral:latest".into(),
                size_bytes: Some(5137025024)
            }])
        );
        assert_eq!(parse_ollama(r#"{"models":[]}"#), Some(vec![]));

        let v1 = r#"{"models":[
            {"key":"qwen3-32b","display_name":"Qwen3 32B","size_bytes":19500000000,"loaded_instances":[{"id":"qwen3-32b"}]},
            {"key":"deepseek-r1","size_bytes":40492610355,"loaded_instances":[]}]}"#;
        assert_eq!(
            parse_lmstudio_v1(v1),
            Some(vec![LoadedModel {
                name: "qwen3-32b".into(),
                size_bytes: Some(19500000000)
            }])
        );
        let v0 = r#"{"object":"list","data":[{"id":"a","state":"loaded"},{"id":"b","state":"not-loaded"}]}"#;
        assert_eq!(
            parse_lmstudio_v0(v0),
            Some(vec![LoadedModel {
                name: "a".into(),
                size_bytes: None
            }])
        );

        let llama = r#"{"object":"list","data":[{"id":"../models/Meta-Llama-3.1-8B-Instruct-Q4_K_M.gguf","meta":{"size":4912898304}}]}"#;
        assert_eq!(
            parse_llamacpp(llama),
            Some(vec![LoadedModel {
                name: "Meta-Llama-3.1-8B-Instruct-Q4_K_M".into(),
                size_bytes: Some(4912898304)
            }])
        );
        assert_eq!(parse_ollama("not json"), None);
    }

    #[test]
    fn lmstudio_reasons() {
        let v1 = r#"{"models":[{"key":"qwen3-32b","loaded_instances":[{"id":"x"}]}]}"#;
        let v0 = r#"{"data":[{"id":"a","state":"loaded"}]}"#;
        let off = || Err(GetError::Failed);
        let names = |r: Result<Vec<LoadedModel>, String>| {
            r.map(|m| m.into_iter().map(|x| x.name).collect::<Vec<_>>())
        };
        // v1 answers: v0 isn't asked at all.
        assert_eq!(
            names(lmstudio_models(Ok(v1.into()), || panic!("v0 asked"))),
            Ok(vec!["qwen3-32b".to_string()])
        );
        // Older LM Studio: v1 missing (404), v0 answers.
        assert_eq!(
            names(lmstudio_models(
                Err(GetError::Status(404)),
                || Ok(v0.into())
            )),
            Ok(vec!["a".to_string()])
        );
        // Token required: v1 refused, then v0 refused or failing. Before,
        // this came out as "server off".
        for v0_reply in [Err(GetError::Status(401)), Err(GetError::Failed)] {
            assert_eq!(
                lmstudio_models(Err(GetError::Status(401)), || v0_reply),
                Err("needs an API token".into())
            );
        }
        assert_eq!(
            lmstudio_models(Err(GetError::Status(404)), || Err(GetError::Status(403))),
            Err("needs an API token".into())
        );
        // A 200 reply that's an error about the token says so too.
        assert_eq!(
            lmstudio_models(Ok(r#"{"error":"Missing API token"}"#.into()), || Ok(
                r#"{"error":"Unauthorized"}"#.into()
            )),
            Err("needs an API token".into())
        );
        // Answers, but not a model list we know, even if it mentions tokens.
        for body in [
            "<html>",
            r#"{"models_v2":[{"key":"tokenizer","max_tokens":1}]}"#,
        ] {
            assert_eq!(
                lmstudio_models(Err(GetError::Status(404)), || Ok(body.into())),
                Err("unexpected reply".into()),
                "{body}"
            );
        }
        // Nothing answers at all.
        assert_eq!(lmstudio_models(off(), off), Err("server off".into()));
    }

    #[test]
    fn descriptions() {
        let mut s = ModelServer {
            kind: "lmstudio".into(),
            name: "LM Studio".into(),
            pid: 1,
            usage: Usage {
                cpu_percent: 4.2,
                memory_bytes: 22_870_000_000,
            },
            models: Some(vec![LoadedModel {
                name: "qwen3-32b".into(),
                size_bytes: Some(20_500_000_000),
            }]),
            note: None,
        };
        assert_eq!(
            describe(&s),
            "LM Studio · qwen3-32b (19.1 GB) · CPU 4% · 21.3 GB"
        );
        s.models = None;
        s.note = Some("server off".into());
        assert_eq!(
            describe(&s),
            "LM Studio · models unknown (server off) · CPU 4% · 21.3 GB"
        );
        s.note = Some(CHECKING.into());
        assert_eq!(
            describe(&s),
            "LM Studio · checking models · CPU 4% · 21.3 GB"
        );
        s.models = Some(vec![]);
        assert!(describe(&s).contains("no model loaded"));
    }

    #[test]
    fn port_owner_rule() {
        let tree: HashSet<u32> = [100, 101, 102].into();
        assert_eq!(decide(None, &tree), PortCheck::Unknown);
        assert_eq!(decide(Some(&[]), &tree), PortCheck::Nobody);
        assert_eq!(decide(Some(&[100]), &tree), PortCheck::Server);
        // A helper the server started counts as the server.
        assert_eq!(decide(Some(&[102]), &tree), PortCheck::Server);
        assert_eq!(decide(Some(&[100, 101]), &tree), PortCheck::Server);
        assert_eq!(decide(Some(&[555]), &tree), PortCheck::Other);
        // Another program listening alongside the server still counts as
        // another program: it might be the one that gets the connection.
        assert_eq!(decide(Some(&[100, 555]), &tree), PortCheck::Other);
    }

    #[test]
    fn lsof_output() {
        assert_eq!(parse_lsof("4242\n"), vec![4242]);
        assert_eq!(parse_lsof("4242\n17\n4242\n"), vec![17, 4242]);
        assert_eq!(parse_lsof(""), Vec::<u32>::new());
        assert_eq!(parse_lsof("lsof: WARNING: can't stat()\n99\n"), vec![99]);
    }

    #[test]
    fn proc_net_tcp_lines() {
        // Real layout of /proc/net/tcp: 11434 is 2CAA in hex, and
        // 127.0.0.1 is written backwards as 0100007F.
        let v4 = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000   997        0 81234 1 0000000000000000 100 0 0 10 0
   1: 00000000:04D2 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 81235 1 0000000000000000 100 0 0 10 0
   2: 0100007F:2CAA 0100007F:D431 01 00000000:00000000 00:00000000 00000000   997        0 81236 1 0000000000000000 20 4 30 10 -1
   3: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 81237 1 0000000000000000 100 0 0 10 0
";
        // Only the listening (0A) line on port 11434; the connected (01)
        // line on the same port and the other ports are skipped.
        assert_eq!(
            parse_proc_net_tcp(v4, 11434),
            vec![Listener {
                inode: 81234,
                uid: 997
            }]
        );
        assert_eq!(
            parse_proc_net_tcp(v4, 1234),
            vec![Listener {
                inode: 81235,
                uid: 1000
            }]
        );
        assert!(parse_proc_net_tcp(v4, 9931).is_empty());
        // /proc/net/tcp6: ::1 and :: (all addresses), port 1234 = 04D2.
        let v6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:04D2 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 90001 1 0000000000000000 100 0 0 10 0
   1: 00000000000000000000000000000000:04D2 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1001        0 90002 1 0000000000000000 100 0 0 10 0
   2: 00000000000000000000000001000000:04D2 00000000000000000000000001000000:E1F0 01 00000000:00000000 00:00000000 00000000  1000        0 90003 1 0000000000000000 20 4 30 10 -1
";
        assert_eq!(
            parse_proc_net_tcp(v6, 1234),
            vec![
                Listener {
                    inode: 90001,
                    uid: 1000
                },
                Listener {
                    inode: 90002,
                    uid: 1001
                }
            ]
        );
        assert!(parse_proc_net_tcp("", 1234).is_empty());
        assert_eq!(socket_inode("socket:[81234]"), Some(81234));
        assert_eq!(socket_inode("pipe:[81234]"), None);
        assert_eq!(socket_inode("/dev/null"), None);
    }

    #[test]
    fn linux_port_owner_rule() {
        let l = |inode, uid| Listener { inode, uid };
        let me = Some(1000);
        let seen = SocketsSeen {
            inodes: [81234, 5].into(),
            ..Default::default()
        };
        assert_eq!(decide_linux(&[], &seen, me), PortCheck::Nobody);
        assert_eq!(
            decide_linux(&[l(81234, 1000)], &seen, me),
            PortCheck::Server
        );
        assert_eq!(decide_linux(&[l(777, 1000)], &seen, me), PortCheck::Other);
        assert_eq!(
            decide_linux(&[l(81234, 1000), l(777, 1000)], &seen, me),
            PortCheck::Other
        );
        // The server runs as another user (997) whose sockets we can't
        // see: a listener opened by that user counts as the server's, but
        // one opened by us (or a third user) doesn't.
        let ollama_user = SocketsSeen {
            other_users: [997].into(),
            ..Default::default()
        };
        assert_eq!(
            decide_linux(&[l(1, 997)], &ollama_user, me),
            PortCheck::Server
        );
        assert_eq!(
            decide_linux(&[l(1, 1000)], &ollama_user, me),
            PortCheck::Other
        );
        assert_eq!(
            decide_linux(&[l(1, 1001)], &ollama_user, me),
            PortCheck::Other
        );
        // Our own uid never counts through the other-user rule.
        let same = SocketsSeen {
            other_users: [1000].into(),
            ..Default::default()
        };
        assert_eq!(decide_linux(&[l(1, 1000)], &same, me), PortCheck::Other);
        // A server process we couldn't look at at all: we can't tell.
        let hidden = SocketsSeen {
            unreadable: true,
            ..Default::default()
        };
        assert_eq!(decide_linux(&[l(1, 1000)], &hidden, me), PortCheck::Unknown);
        // Our own user id unknown: the other-user allowance can't be used,
        // though a socket seen in the server's own files still counts.
        assert_eq!(
            decide_linux(&[l(1, 997)], &ollama_user, None),
            PortCheck::Unknown
        );
        assert_eq!(
            decide_linux(&[l(81234, 1000)], &seen, None),
            PortCheck::Server
        );
    }

    #[test]
    fn netstat_output() {
        let out = "
Active Connections

  Proto  Local Address          Foreign Address        State           PID
  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       1060
  TCP    127.0.0.1:11434        0.0.0.0:0              LISTENING       4242
  TCP    127.0.0.1:11434        127.0.0.1:50123        ESTABLISHED     4242
  TCP    127.0.0.1:50123        127.0.0.1:11434        ESTABLISHED     9999
  TCP    192.168.1.5:1234       0.0.0.0:0              LISTENING       3000
  TCP    [::]:11434             [::]:0                 LISTENING       4243
  TCP    [::1]:1234             [::]:0                 LISTENING       3001
  TCP    [::1]:8080             [::1]:50200            ESTABLISHED     3002
  UDP    0.0.0.0:11434          *:*                                    5000
";
        assert_eq!(parse_netstat(out, 11434), Some(vec![4242, 4243]));
        assert_eq!(parse_netstat(out, 1234), Some(vec![3000, 3001]));
        // Port 8080 only has a connected row, port 9931 nothing.
        assert_eq!(parse_netstat(out, 8080), Some(vec![]));
        assert_eq!(parse_netstat(out, 9931), Some(vec![]));
        // German Windows: different words, same columns.
        let de = "
Aktive Verbindungen

  Proto  Lokale Adresse         Remoteadresse          Status           PID
  TCP    127.0.0.1:11434        0.0.0.0:0              ABH\u{d6}REN          4242
";
        assert_eq!(parse_netstat(de, 11434), Some(vec![4242]));
        // Nothing recognisable (netstat didn't run): we can't tell.
        assert_eq!(parse_netstat("", 11434), None);
        assert_eq!(parse_netstat("Das System kann ...", 11434), None);
    }

    /// Talk to a real local HTTP server (a stand-in, on a random port) to
    /// check the tiny HTTP client end to end.
    #[test]
    fn http_get_against_a_local_server() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for reply in [
                "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"models\":[{\"name\":\"tiny\",\"size\":1}]}",
                "HTTP/1.0 401 Unauthorized\r\n\r\n{}",
            ] {
                let (mut conn, _) = listener.accept().unwrap();
                // Read the whole request (up to the blank line) before
                // replying, as a real server does; closing with unread
                // data makes Windows reset the connection.
                let mut got = Vec::new();
                let mut buf = [0u8; 256];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match conn.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                conn.write_all(reply.as_bytes()).unwrap();
                let _ = conn.shutdown(std::net::Shutdown::Write);
            }
        });
        let body = get(port, "/api/ps").unwrap();
        assert_eq!(parse_ollama(&body).unwrap()[0].name, "tiny");
        let refused = get(port, "/api/ps");
        assert_eq!(
            refused,
            Err(GetError::Status(401)),
            "a non-200 reply is an error"
        );
        // ... and that is how LM Studio answers when it requires an API token.
        assert_eq!(
            lmstudio_models(refused.clone(), || refused.clone()),
            Err("needs an API token".into())
        );
        server.join().unwrap();
        // A server that drips its reply a byte at a time is cut off after
        // about 2 seconds instead of stalling the refresh.
        let slow = TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_port = slow.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut conn, _)) = slow.accept() {
                let mut buf = [0u8; 256];
                let _ = conn.read(&mut buf);
                for b in b"HTTP/1.0 200 OK\r\n\r\n{\"models\":[]}"
                    .iter()
                    .cycle()
                    .take(60)
                {
                    if conn.write_all(&[*b]).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        });
        let started = std::time::Instant::now();
        assert!(
            get(slow_port, "/api/ps").is_err(),
            "a dripping server is given up on"
        );
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "took {:?}",
            started.elapsed()
        );

        // Nothing listening: fails fast instead of hanging.
        let free = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(get(free, "/").is_err());
    }
}

/// Property tests: proptest makes up hundreds of inputs and checks rules
/// that must hold for all of them. A model server's reply comes from
/// another program, so a broken or unexpected reply (not JSON, the wrong
/// shape, odd values) must never crash flockbar; and well-formed replies
/// must come back as the models they list.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    /// Any JSON value, biased towards the field names the parsers look
    /// for, so the made-up replies often have nearly the right shape.
    fn any_json() -> impl Strategy<Value = Value> {
        let key = prop_oneof![
            Just("models".to_string()),
            Just("data".to_string()),
            Just("name".to_string()),
            Just("size".to_string()),
            Just("key".to_string()),
            Just("display_name".to_string()),
            Just("size_bytes".to_string()),
            Just("loaded_instances".to_string()),
            Just("state".to_string()),
            Just("id".to_string()),
            Just("meta".to_string()),
            any::<String>(),
        ];
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<u64>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            any::<f64>().prop_map(Value::from),
            Just(json!("loaded")),
            any::<String>().prop_map(Value::from),
        ];
        leaf.prop_recursive(4, 48, 6, move |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..6).prop_map(Value::from),
                prop::collection::btree_map(key.clone(), inner, 0..6)
                    .prop_map(|m| Value::Object(m.into_iter().collect())),
            ]
        })
    }

    /// A model name and maybe a size.
    fn any_models() -> impl Strategy<Value = Vec<(String, Option<u64>)>> {
        prop::collection::vec((any::<String>(), proptest::option::of(any::<u64>())), 0..5)
    }

    fn all_parsers(body: &str) {
        let _ = parse_ollama(body);
        let _ = parse_lmstudio_v1(body);
        let _ = parse_lmstudio_v0(body);
        if let Some(models) = parse_llamacpp(body) {
            // llama.cpp names are shown without their folder.
            for m in models {
                assert!(!m.name.contains(['/', '\\']), "{}", m.name);
            }
        }
    }

    proptest! {
        #[test]
        fn replies_that_arent_json_never_panic(body in any::<String>()) {
            all_parsers(&body);
        }

        #[test]
        fn replies_of_any_shape_never_panic(v in any_json()) {
            all_parsers(&v.to_string());
        }

        #[test]
        fn ollama_round_trips(models in any_models()) {
            let body = json!({"models": models.iter().map(|(n, s)| {
                let mut m = json!({"name": n, "model": n});
                if let Some(s) = s { m["size"] = (*s).into(); }
                m
            }).collect::<Vec<_>>()});
            let got = parse_ollama(&body.to_string()).unwrap();
            let want: Vec<LoadedModel> = models
                .into_iter()
                .map(|(name, size_bytes)| LoadedModel { name, size_bytes })
                .collect();
            prop_assert_eq!(got, want);
        }

        /// LM Studio (v1): only models with a loaded instance are listed.
        #[test]
        fn lmstudio_v1_lists_only_loaded_models(models in prop::collection::vec((any::<String>(), any::<u64>(), any::<bool>()), 0..5)) {
            let body = json!({"models": models.iter().map(|(k, size, loaded)| json!({
                "key": k,
                "display_name": "shown",
                "size_bytes": size,
                "loaded_instances": if *loaded { json!([{"id": k}]) } else { json!([]) },
            })).collect::<Vec<_>>()});
            let got = parse_lmstudio_v1(&body.to_string()).unwrap();
            let want: Vec<LoadedModel> = models
                .into_iter()
                .filter(|(_, _, loaded)| *loaded)
                .map(|(name, size, _)| LoadedModel { name, size_bytes: Some(size) })
                .collect();
            prop_assert_eq!(got, want);
        }

        /// LM Studio (v0): only models whose state is "loaded" are listed.
        #[test]
        fn lmstudio_v0_lists_only_loaded_models(models in prop::collection::vec((any::<String>(), prop_oneof![Just("loaded"), Just("not-loaded"), Just("")]), 0..5)) {
            let body = json!({"object": "list", "data": models.iter().map(|(id, state)| json!({"id": id, "state": state})).collect::<Vec<_>>()});
            let got = parse_lmstudio_v0(&body.to_string()).unwrap();
            let want: Vec<LoadedModel> = models
                .into_iter()
                .filter(|(_, state)| *state == "loaded")
                .map(|(name, _)| LoadedModel { name, size_bytes: None })
                .collect();
            prop_assert_eq!(got, want);
        }

        /// llama.cpp: a model file's path comes back as just its name,
        /// without folders or ".gguf".
        #[test]
        fn llamacpp_shows_the_file_name(
            folders in prop::collection::vec("[A-Za-z0-9 ._-]{1,8}", 0..3),
            windows in any::<bool>(),
            name in "[A-Za-z0-9 ._-]{1,20}",
            size in proptest::option::of(any::<u64>()),
        ) {
            let sep = if windows { "\\" } else { "/" };
            let mut path: Vec<&str> = folders.iter().map(String::as_str).collect();
            let file = format!("{name}.gguf");
            path.push(&file);
            let mut m = json!({"id": path.join(sep)});
            if let Some(s) = size { m["meta"] = json!({"size": s}); }
            let got = parse_llamacpp(&json!({"data": [m]}).to_string()).unwrap();
            prop_assert_eq!(got, vec![LoadedModel { name, size_bytes: size }]);
        }

        /// Command output and /proc files about ports come from outside;
        /// odd text must never crash flockbar.
        #[test]
        fn port_owner_parsers_never_panic(text in any::<String>(), port: u16) {
            let _ = parse_lsof(&text);
            let _ = parse_netstat(&text, port);
            let _ = parse_proc_net_tcp(&text, port);
            let _ = socket_inode(&text);
        }

        /// A listening row for the port is always found, whatever the
        /// state word says and whichever way the address is written.
        #[test]
        fn netstat_finds_the_listener(
            port: u16,
            pid: u32,
            state in "[A-Za-z\u{c0}-\u{ff}]{1,12}",
            v6: bool,
        ) {
            // (Windows labels IPv6 rows "TCP" too.)
            let (local, remote) = if v6 {
                (format!("[::]:{port}"), "[::]:0")
            } else {
                (format!("127.0.0.1:{port}"), "0.0.0.0:0")
            };
            let out = format!("  TCP    {local}    {remote}    {state}    {pid}\n");
            prop_assert_eq!(parse_netstat(&out, port), Some(vec![pid]));
        }

        /// A /proc/net/tcp listening line comes back as its inode and uid.
        #[test]
        fn proc_net_tcp_round_trips(port: u16, uid: u32, inode: u64) {
            let line = format!(
                "   0: 0100007F:{port:04X} 00000000:0000 0A 00000000:00000000 00:00000000 00000000 {uid} 0 {inode} 1 0 100 0 0 10 0\n"
            );
            prop_assert_eq!(parse_proc_net_tcp(&line, port), vec![Listener { inode, uid }]);
        }

        #[test]
        fn flag_value_never_panics(args in any::<String>(), flag in any::<String>()) {
            let _ = flag_value(&args, &flag);
        }

        /// The port is found in either form, anywhere on the line.
        #[test]
        fn flag_value_finds_the_port(
            port: u16,
            before in prop::collection::vec("[a-z0-9.]{1,8}", 0..4),
            after in prop::collection::vec("[a-z0-9.]{1,8}", 0..4),
            equals_form: bool,
        ) {
            let flag = if equals_form { format!("--port={port}") } else { format!("--port {port}") };
            let line = format!("llama-server {} {flag} {}", before.join(" "), after.join(" "));
            prop_assert_eq!(flag_value(&line, "--port"), Some(port.to_string()));
        }

        /// The line under the table never panics, whatever the server said.
        #[test]
        fn describe_never_panics(
            models in proptest::option::of(any_models()),
            note in proptest::option::of(any::<String>()),
            cpu: f32,
            mem: u64,
        ) {
            let s = ModelServer {
                kind: "llamacpp".into(),
                name: "llama.cpp".into(),
                pid: 1,
                usage: Usage { cpu_percent: cpu, memory_bytes: mem },
                models: models.map(|m| m.into_iter().map(|(name, size_bytes)| LoadedModel { name, size_bytes }).collect()),
                note,
            };
            prop_assert!(describe(&s).starts_with("llama.cpp · "));
        }
    }
}
