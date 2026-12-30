//! Local model servers, tested through the library with a fake server.
//!
//! flockbar asks a running llama.cpp server which models it has loaded,
//! on the port the server was started with (`--port`). Here the "server
//! process" is a made-up entry in a process list (no real program runs),
//! and a tiny fake server on a free port of 127.0.0.1 answers. That works
//! the same on macOS, Linux and Windows.
//!
//! flockbar only asks a port that the server's own processes are
//! listening on. Here the listener is this test program, so the tests
//! that expect an answer list it as a helper process of the made-up
//! server (see `find`), and one test leaves that out to check that a port
//! held by some other program isn't asked at all.
//!
//! Ollama and LM Studio are always asked on fixed ports (11434 and 1234),
//! which a real copy might be using on the machine running the tests, so
//! their replies are tested by the parser tests in src/models.rs instead.
//!
//! Run just these with: cargo test --test models

mod common;

use common::{free_port, FakeServer, BOGUS_PID};
use flockbar::models::{self, ModelServer};
use flockbar::procs::Proc;
use flockbar::usage::Sampler;
use std::collections::HashMap;

/// A process-list entry, as procs.rs would make it. The pids are far
/// above any real process id, so CPU and memory read as zero.
fn proc(pid: u32, ppid: u32, name: &str, args: &str) -> Proc {
    Proc {
        pid,
        ppid,
        tty: None,
        elapsed: 60,
        name: name.into(),
        exe: format!("/usr/local/bin/{name}"),
        args: args.into(),
    }
}

/// Run models::find over these processes, as lib.rs does, with this test
/// program (which runs the fake servers) listed as a helper process of
/// the first one, so the fake server's port counts as the server's own.
fn find(procs: &[Proc]) -> Vec<ModelServer> {
    find_with(procs, true)
}

/// As `find`, but `adopt` = false leaves this test program out of the
/// server's processes, as if some other program held the port.
fn find_with(procs: &[Proc], adopt: bool) -> Vec<ModelServer> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs {
        children.entry(p.ppid).or_default().push(p.pid);
    }
    if let (true, Some(first)) = (adopt, procs.first()) {
        children
            .entry(first.pid)
            .or_default()
            .push(std::process::id());
    }
    models::find(procs, &by_pid, &children, &Sampler::new())
}

fn two_models(path: &str) -> String {
    if path != "/v1/models" {
        return "HTTP/1.0 404 Not Found\r\n\r\n".into();
    }
    "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n\
     {\"object\":\"list\",\"data\":[\
       {\"id\":\"../models/Qwen3-8B-Q4_K_M.gguf\",\"meta\":{\"size\":5368709120}},\
       {\"id\":\"C:\\\\models\\\\tiny.gguf\"}]}"
        .into()
}

#[test]
fn llama_server_is_asked_on_its_own_port() {
    let server = FakeServer::start(two_models);
    // Both ways of giving the port: "--port N" and "--port=N".
    for args in [
        format!("llama-server -m x.gguf --port {}", server.port),
        format!("llama-server --port={} -m x.gguf", server.port),
    ] {
        let found = find(&[proc(BOGUS_PID, 1, "llama-server", &args)]);
        assert_eq!(found.len(), 1, "{args}: {found:?}");
        let s = &found[0];
        assert_eq!(
            (s.kind.as_str(), s.name.as_str()),
            ("llamacpp", "llama.cpp")
        );
        assert_eq!(s.pid, BOGUS_PID);
        assert_eq!(s.note, None);
        let models = s.models.as_ref().expect("models listed");
        // Shown by file name, without folders or ".gguf", whichever kind of
        // slash the path used.
        let names: Vec<&str> = models.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Qwen3-8B-Q4_K_M", "tiny"]);
        assert_eq!(models[0].size_bytes, Some(5_368_709_120));
        assert_eq!(models[1].size_bytes, None);
        // (CPU and memory are this test program's, as the server's helper.)
        assert!(
            models::describe(s).starts_with("llama.cpp · Qwen3-8B-Q4_K_M (5.0 GB), tiny · CPU "),
            "{}",
            models::describe(s)
        );
    }
    assert!(server
        .paths
        .lock()
        .unwrap()
        .iter()
        .all(|p| p == "/v1/models"));
}

fn refuses(_path: &str) -> String {
    "HTTP/1.0 500 Internal Server Error\r\n\r\n{\"data\":[]}".into()
}

fn not_json(_path: &str) -> String {
    "HTTP/1.0 200 OK\r\n\r\n<html>hello</html>".into()
}

#[test]
fn a_server_that_wont_say_is_listed_with_a_reason() {
    // An error reply, a reply that isn't a model list, and nothing
    // listening at all: the server is still listed, models unknown.
    let errors = FakeServer::start(refuses);
    let garbage = FakeServer::start(not_json);
    for port in [errors.port, garbage.port, free_port()] {
        let args = format!("llama-server --port {port}");
        let found = find(&[proc(BOGUS_PID, 1, "llama-server", &args)]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].models, None);
        assert_eq!(found[0].note.as_deref(), Some("not answering"));
        assert!(models::describe(&found[0]).contains("models unknown (not answering)"));
    }
}

#[test]
fn a_port_held_by_another_program_is_not_asked() {
    // The fake server answers with models, but it's this test program
    // listening, not the llama-server process (or anything it started).
    // flockbar must not believe it: the models stay unknown and no
    // request is sent at all.
    let server = FakeServer::start(two_models);
    let args = format!("llama-server --port {}", server.port);
    let found = find_with(&[proc(BOGUS_PID, 1, "llama-server", &args)], false);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].models, None);
    assert_eq!(
        found[0].note.as_deref(),
        Some("port held by another program")
    );
    assert!(server.paths.lock().unwrap().is_empty(), "nothing was asked");
}

#[test]
fn llama_server_started_by_ollama_is_part_of_ollama() {
    // Ollama runs llama-server-style workers under `ollama serve`; those
    // aren't separate servers. Only the parent counts, and that would be
    // asked on Ollama's fixed port, so here it's left out of the list
    // given to find() and only the child is checked.
    let ollama = proc(BOGUS_PID, 1, "ollama", "ollama serve");
    let child = proc(
        BOGUS_PID + 1,
        BOGUS_PID,
        "llama-server",
        "llama-server --port 1",
    );
    let by_pid: HashMap<u32, &Proc> = [(ollama.pid, &ollama), (child.pid, &child)].into();
    let found = models::find(
        std::slice::from_ref(&child),
        &by_pid,
        &HashMap::new(),
        &Sampler::new(),
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn ordinary_programs_are_not_model_servers() {
    // No network calls are made for these: none is a server.
    let found = find(&[
        proc(BOGUS_PID, 1, "node", "node server.js --port 11434"),
        proc(BOGUS_PID + 1, 1, "ollama", "ollama run llama3"),
        proc(BOGUS_PID + 2, 1, "LM Studio Helper", ""),
        proc(BOGUS_PID + 3, 1, "llama-cli", "llama-cli --port 1"),
    ]);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn model_lines_under_the_table() {
    let server = FakeServer::start(two_models);
    let args = format!("llama-server --port {}", server.port);
    let found = find(&[proc(BOGUS_PID, 1, "llama-server", &args)]);
    let lines = flockbar::table::model_lines(&found, false);
    assert_eq!(lines[0], "");
    assert_eq!(lines[1], "Local models");
    assert!(lines[2].starts_with("  llama.cpp · Qwen3-8B-Q4_K_M"));
    // With colour, only the title is bold.
    let coloured = flockbar::table::model_lines(&found, true);
    assert_eq!(coloured[1], "\x1b[1mLocal models\x1b[0m");
    assert!(flockbar::table::model_lines(&[], false).is_empty());
}
