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

use crate::procs::Proc;
use crate::usage::{Sampler, Usage};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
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
    // `ollama serve`: the server itself (started by the Ollama app or by
    // hand). Not `ollama run` / `ollama ps` (the command-line client) and
    // not `ollama runner` (a worker the server starts per model).
    if p.name == "ollama" {
        let first = p.args.split_whitespace().nth(1).unwrap_or("");
        if first == "serve" {
            return Some(Kind::Ollama);
        }
    }
    if p.name == "llama-server" {
        return Some(Kind::LlamaCpp);
    }
    None
}

/// Find every running model server, with its usage and loaded models.
pub fn find(
    procs: &[Proc],
    by_pid: &HashMap<u32, &Proc>,
    children: &HashMap<u32, Vec<u32>>,
    sampler: &Sampler,
) -> Vec<ModelServer> {
    let mut out = Vec::new();
    for p in procs {
        let Some(kind) = classify(p) else { continue };
        // A llama-server started by Ollama or LM Studio is part of that
        // server, not a separate one.
        if kind == Kind::LlamaCpp && has_server_ancestor(p, by_pid) {
            continue;
        }
        let (models, note) = match ask(kind, p) {
            Ok(m) => (Some(m), None),
            Err(why) => (None, Some(why)),
        };
        out.push(ModelServer {
            kind: kind.id().into(),
            name: kind.name().into(),
            pid: p.pid,
            usage: sampler.tree(p.pid, children),
            models,
            note,
        });
    }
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

/// Ask a running server which models it has loaded.
fn ask(kind: Kind, p: &Proc) -> Result<Vec<LoadedModel>, String> {
    match kind {
        Kind::Ollama => {
            let body = get(11434, "/api/ps").map_err(|_| "not answering".to_string())?;
            parse_ollama(&body).ok_or_else(|| "unexpected reply".into())
        }
        Kind::LmStudio => {
            if let Ok(body) = get(1234, "/api/v1/models") {
                if let Some(m) = parse_lmstudio_v1(&body) {
                    return Ok(m);
                }
            }
            match get(1234, "/api/v0/models") {
                Ok(body) => parse_lmstudio_v0(&body).ok_or_else(|| "needs an API token".into()),
                Err(_) => Err("server off".into()),
            }
        }
        Kind::LlamaCpp => {
            let ports = match flag_value(&p.args, "--port").and_then(|v| v.parse().ok()) {
                Some(port) => vec![port],
                None => vec![9931, 8080],
            };
            for port in ports {
                if let Ok(body) = get(port, "/v1/models") {
                    if let Some(m) = parse_llamacpp(&body) {
                        return Ok(m);
                    }
                }
            }
            Err("not answering".into())
        }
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

/// A tiny HTTP GET to this computer only (127.0.0.1), with short timeouts
/// so a stuck server can never slow the menu down. HTTP/1.0 keeps replies
/// simple (no chunked encoding). Returns the body of a 200 reply.
fn get(port: u16, path: &str) -> Result<String, ()> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream =
        TcpStream::connect_timeout(&addr, Duration::from_millis(300)).map_err(|_| ())?;
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    // Send the request in one piece. (Writing it bit by bit can leave part
    // of it unread when a small server replies and closes, which Windows
    // treats as a reset, losing the reply.)
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).map_err(|_| ())?;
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
            return Err(()); // too slow: give up rather than wait
        }
        let _ = stream.set_read_timeout(Some(left));
        match stream.read(&mut buf) {
            Ok(0) => break, // the server finished its reply
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_BYTES {
                    return Err(());
                }
            }
            Err(_) => return Err(()),
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").ok_or(())?;
    let status_ok = head
        .lines()
        .next()
        .is_some_and(|l| l.split_whitespace().nth(1) == Some("200"));
    if status_ok {
        Ok(body.to_string())
    } else {
        Err(())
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
        s.models = Some(vec![]);
        assert!(describe(&s).contains("no model loaded"));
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
        assert!(get(port, "/api/ps").is_err(), "a non-200 reply is an error");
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
