//! Drive the real server over stdio, like an editor: open the decoys fixture, check that
//! rust-analyzer settles every `// expect:` line, then time keystrokes until their
//! diagnostics arrive. `cargo test -p cargo-squint-lsp --release -- --nocapture` prints
//! the latencies.

use cargo_squint::resolve::{Owner, Query, Resolution};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

struct Client {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
}

impl Client {
    fn start(root: &Path, typed: bool) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cargo-squint-lsp"))
            .env("CARGO_SQUINT_TYPED", if typed { "1" } else { "0" })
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

    fn send(&mut self, msg: Value) {
        let body = msg.to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn wait(&self, timeout: Duration, pred: impl Fn(&Value) -> bool) -> Value {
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
    fn diagnostics(&self, version: i64) -> Vec<Value> {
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

fn url(path: &Path) -> String {
    format!("file://{}", path.display())
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../cargo-squint-ra/tests/fixtures/decoys").canonicalize().unwrap()
}

/// (0-based line, rule id) of the diagnostics from rules a resolver settles: built-in
/// method rules with an owner, and the fixture's project rules.
fn owner_hits(diagnostics: &[Value]) -> BTreeSet<(u64, String)> {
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

fn expected(text: &str) -> BTreeSet<(u64, String)> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| l.split_once("// expect: ").map(|(_, w)| (i as u64, w.trim().to_owned())))
        .filter(|(_, w)| w != "none")
        .collect()
}

fn percentiles(mut times: Vec<Duration>) -> String {
    times.sort();
    let at = |p: f64| times[((times.len() - 1) as f64 * p).round() as usize];
    format!("median {:?} · p90 {:?} · max {:?} (n={})", at(0.5), at(0.9), times[times.len() - 1], times.len())
}

/// Flip `Codegen.gen()` to `rng.gen()` and back, timing each edit's diagnostics, and
/// check the flipped line each time. Then add new items, which changes name resolution.
fn keystrokes(client: &mut Client, uri: &str, text: &str, version: &mut i64, typed: bool) {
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

#[test]
fn typed_diagnostics_track_edits() {
    let root = fixture();
    let file = root.join("src/main.rs");
    let text = std::fs::read_to_string(&file).unwrap();
    let uri = url(&file);

    let started = Instant::now();
    let mut client = Client::start(&root, true);
    client.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}}));
    client.wait(Duration::from_secs(300), |m| {
        m["method"] == "window/logMessage" && m["params"]["message"].as_str().is_some_and(|s| s.contains("rust-analyzer ready"))
    });
    println!("open → rust-analyzer ready: {:?}", started.elapsed());
    // The republish after loading settles every line.
    let diagnostics = client.diagnostics(1);
    assert_eq!(owner_hits(&diagnostics), expected(&text));

    // An unsaved edit makes the decoy a real call in the editor...
    let decoy = "Codegen.gen(); // expect: none";
    let line = text.lines().position(|l| l.contains(decoy)).unwrap();
    let column = text.lines().nth(line).unwrap().find("gen()").unwrap() + 1;
    let edited = text.replace(decoy, "rng.gen(); // expect: none");
    let flagged = |client: &mut Client, version: i64| {
        client.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": edited}]}));
        owner_hits(&client.diagnostics(version)).contains(&(line as u64, "rand/gen".to_owned()))
    };
    assert!(flagged(&mut client, 2));
    // ...but another process sharing this rust-analyzer gets the saved file,
    let ws_root = cargo_squint::project::load(Some(&root.join("Cargo.toml"))).unwrap().root;
    let t = Instant::now();
    let answers = cargo_squint_ra::shared::query(&ws_root, &[Query { file: file.clone(), line: line + 1, column }]).unwrap();
    println!("shared query from another process: {:?}", t.elapsed());
    let codegen = Owner { krate: "decoys".into(), name: "Codegen".into(), path: Some("decoys::Codegen".into()) };
    assert_eq!(answers, vec![Resolution::Function { path: None, owners: vec![codegen] }]);
    // ...and the editor's buffer is back for the next keystroke.
    assert!(flagged(&mut client, 3));

    let mut version = 3;
    keystrokes(&mut client, &uri, &text, &mut version, true);
    drop(client);

    // The same edits without rust-analyzer, for comparison.
    let mut client = Client::start(&root, false);
    client.wait(Duration::from_secs(60), |m| {
        m["method"] == "window/logMessage" && m["params"]["message"].as_str().is_some_and(|s| s.contains("workspace loaded"))
    });
    client.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}}));
    client.diagnostics(1);
    let mut version = 1;
    keystrokes(&mut client, &uri, &text, &mut version, false);
}

/// `SQUINT_LSP_BENCH_FILE=/abs/src/x.rs SQUINT_LSP_BENCH_LINE=N cargo test --release
/// -p cargo-squint-lsp --test typed bench -- --ignored --nocapture`:
/// insert a statement at line N (inside a function) on each keystroke of a real crate.
#[test]
#[ignore]
fn bench() {
    let file = PathBuf::from(std::env::var("SQUINT_LSP_BENCH_FILE").expect("SQUINT_LSP_BENCH_FILE"));
    let line: usize = std::env::var("SQUINT_LSP_BENCH_LINE").expect("SQUINT_LSP_BENCH_LINE").parse().unwrap();
    let root = file.ancestors().find(|d| d.join("Cargo.toml").exists()).unwrap().to_path_buf();
    let text = std::fs::read_to_string(&file).unwrap();
    let uri = url(&file);

    let started = Instant::now();
    let mut client = Client::start(&root, true);
    client.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}}));
    client.wait(Duration::from_secs(600), |m| {
        m["method"] == "window/logMessage" && m["params"]["message"].as_str().is_some_and(|s| s.contains("rust-analyzer ready"))
    });
    println!("open → rust-analyzer ready: {:?}", started.elapsed());
    let before = client.diagnostics(1);
    println!("{} diagnostic(s), {} settled by types", before.len(), owner_hits(&before).len());

    let mut times = Vec::new();
    for i in 0..30 {
        let edited: String = text
            .lines()
            .enumerate()
            .map(|(n, l)| if n + 1 == line { format!("let _k{i} = {i}; {l}\n") } else { format!("{l}\n") })
            .collect();
        let version = i + 2;
        let t = Instant::now();
        client.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": edited}]}));
        let diagnostics = client.diagnostics(version);
        times.push(t.elapsed());
        assert_eq!(owner_hits(&diagnostics).len(), owner_hits(&before).len(), "keystroke {i}");
    }
    println!("keystroke → typed diagnostics: {}", percentiles(times));
}

/// A quick fix edits the text the fix is about, wherever the cursor is.
#[test]
fn quick_fix_replaces_the_flagged_text() {
    let root = fixture();
    let file = root.join("src/main.rs");
    let text = std::fs::read_to_string(&file).unwrap();
    let uri = url(&file);
    let mut client = Client::start(&root, false);
    client.wait(Duration::from_secs(60), |m| {
        m["method"] == "window/logMessage" && m["params"]["message"].as_str().is_some_and(|s| s.contains("workspace loaded"))
    });
    client.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}}));
    let diagnostics = client.diagnostics(1);
    let trim = diagnostics.iter().find(|d| d["code"] == "rusty/trim_left").expect("a rusty/trim_left diagnostic").clone();
    let line = trim["range"]["start"]["line"].clone();
    // The cursor sits at the start of the line, not on `trim_left`.
    let cursor = json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 0}});
    client.send(json!({"jsonrpc": "2.0", "id": 7, "method": "textDocument/codeAction",
        "params": {"textDocument": {"uri": uri}, "range": cursor, "context": {"diagnostics": [trim]}}}));
    let reply = client.wait(Duration::from_secs(30), |m| m["id"] == 7);
    let edits = &reply["result"][0]["edit"]["changes"][&uri];
    assert_eq!(edits.as_array().map(Vec::len), Some(1), "{reply:#}");
    assert_eq!(edits[0]["newText"], "trim_start");
    assert_eq!(edits[0]["range"], trim["range"], "the edit replaces `trim_left` itself");
    let line_text = text.lines().nth(line.as_u64().unwrap() as usize).unwrap();
    let start = edits[0]["range"]["start"]["character"].as_u64().unwrap() as usize;
    assert_eq!(&line_text[start..start + "trim_left".len()], "trim_left");
}
