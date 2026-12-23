//! Shared by the language-server tests: drive the real server over stdio like an editor.
#![allow(dead_code)] // each test binary uses a different part

use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub struct Client {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
}

impl Client {
    /// A server with its own rust-analyzer (no shared daemon), like `CARGO_SQUINT_DAEMON=0`.
    pub fn start(root: &Path, typed: bool) -> Self {
        Self::start_with(root, typed, &[("CARGO_SQUINT_DAEMON", "0")])
    }

    pub fn start_with(root: &Path, typed: bool, env: &[(&str, &str)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cargo-squint-lsp"))
            .env("CARGO_SQUINT_TYPED", if typed { "1" } else { "0" })
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            loop {
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    if out.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(n) = line.strip_prefix("Content-Length: ") {
                        len = n.parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                out.read_exact(&mut body).unwrap();
                if tx.send(serde_json::from_slice(&body).unwrap()).is_err() {
                    return;
                }
            }
        });
        let mut client = Client { child, stdin, rx };
        let root = url(root);
        client.send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"processId": null, "rootUri": root, "capabilities": {}}}));
        client.wait(Duration::from_secs(30), |m| m["id"] == 1);
        client.notify("initialized", json!({}));
        client
    }

    pub fn send(&mut self, msg: Value) {
        let body = msg.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn wait(&self, timeout: Duration, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(Instant::now()).expect("timed out waiting for the server");
            let msg = self.rx.recv_timeout(left).expect("timed out waiting for the server");
            if pred(&msg) {
                return msg;
            }
        }
    }

    /// The diagnostics published for `version`.
    pub fn diagnostics(&self, version: i64) -> Vec<Value> {
        let msg = self.wait(Duration::from_secs(60), |m| {
            m["method"] == "textDocument/publishDiagnostics" && m["params"]["version"] == version
        });
        msg["params"]["diagnostics"].as_array().unwrap().clone()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

pub fn url(path: &Path) -> String {
    format!("file://{}", path.display())
}

pub fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../cargo-squint-ra/tests/fixtures/decoys").canonicalize().unwrap()
}

/// (0-based line, rule id) of the diagnostics from rules a resolver settles: built-in
/// method rules with an owner, and the fixture's project rules.
pub fn owner_hits(diagnostics: &[Value]) -> BTreeSet<(u64, String)> {
    let owned: BTreeSet<String> = cargo_squint::rules::builtin()
        .unwrap()
        .into_iter()
        .filter(|r| !r.owner.is_empty())
        .map(|r| r.id)
        .chain(["decoys/fetch".to_owned(), "decoys/seqcst".to_owned()])
        .collect();
    diagnostics
        .iter()
        .map(|d| (d["range"]["start"]["line"].as_u64().unwrap(), d["code"].as_str().unwrap().to_owned()))
        .filter(|(_, code)| owned.contains(code))
        .collect()
}

pub fn expected(text: &str) -> BTreeSet<(u64, String)> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| l.split_once("// expect: ").map(|(_, w)| (i as u64, w.trim().to_owned())))
        .filter(|(_, w)| w != "none")
        .collect()
}

pub fn percentiles(mut times: Vec<Duration>) -> String {
    times.sort();
    let at = |p: f64| times[((times.len() - 1) as f64 * p).round() as usize];
    format!("median {:?} · p90 {:?} · max {:?} (n={})", at(0.5), at(0.9), times[times.len() - 1], times.len())
}

/// Flip `Codegen.gen()` to `rng.gen()` and back, timing each edit's diagnostics, and
/// check the flipped line each time. Then add new items, which changes name resolution.
pub fn keystrokes(client: &mut Client, uri: &str, text: &str, version: &mut i64, typed: bool) {
    let decoy = "let c = Codegen.gen(); // expect: none";
    let line = text.lines().position(|l| l.trim() == decoy).unwrap() as u64;
    let mut body_edits = Vec::new();
    for i in 0..20 {
        let real = i % 2 == 0;
        let edited = if real { text.replace("Codegen.gen(); // expect: none", "rng.gen(); // expect: none") } else { text.to_owned() };
        *version += 1;
        let t = Instant::now();
        client.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": *version},
            "contentChanges": [{"text": edited}]}));
        let diagnostics = client.diagnostics(*version);
        body_edits.push(t.elapsed());
        let flagged = owner_hits(&diagnostics).contains(&(line, "rand/gen".to_owned()));
        // Without types, a `.gen()` in a file importing rand is always flagged.
        assert_eq!(flagged, real || !typed, "edit {i}: line {line}");
    }
    let mut item_edits = Vec::new();
    for i in 0..10 {
        let edited = format!("{text}\nfn added_{i}() -> u32 {{ Codegen.gen() }}\n");
        *version += 1;
        let t = Instant::now();
        client.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": *version},
            "contentChanges": [{"text": edited}]}));
        client.diagnostics(*version);
        item_edits.push(t.elapsed());
    }
    let mode = if typed { "typed" } else { "syntactic" };
    println!("{mode} body edit → diagnostics: {}", percentiles(body_edits));
    println!("{mode} new item → diagnostics: {}", percentiles(item_edits));
}

