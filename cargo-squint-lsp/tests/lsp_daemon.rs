//! Language servers on the shared daemon: two editor sessions on two workspaces, one
//! daemon (started by the first server), typed diagnostics that follow unsaved buffers,
//! and other processes seeing the disk. Runs on a private socket directory (its own test
//! binary, so setting XDG_RUNTIME_DIR can't affect other tests), with a short idle
//! timeout so the daemon exits soon after.

mod common;

use cargo_squint::remote;
use cargo_squint::resolve::{Query, Resolution};
use common::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[test]
fn editors_share_one_daemon() {
    let sockets = std::env::temp_dir().join(format!("squint-lsp-daemon-{}", std::process::id()));
    std::fs::create_dir_all(&sockets).unwrap();
    // SAFETY: this test binary has one test, and no other thread reads the environment yet.
    unsafe { std::env::set_var("XDG_RUNTIME_DIR", &sockets) };
    let env = [
        ("XDG_RUNTIME_DIR", sockets.to_str().unwrap()),
        ("CARGO_SQUINT_DAEMON_IDLE_SECS", "10"),
    ];
    assert!(remote::daemon_workspaces().is_err(), "no daemon yet");

    // First editor: the decoys. Its server starts the daemon and loads the workspace there.
    let root = fixture();
    let file = root.join("src/main.rs");
    let text = std::fs::read_to_string(&file).unwrap();
    let uri = url(&file);
    let started = Instant::now();
    let mut client = Client::start_with(&root, true, &env);
    client.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}}));
    let ready = client.wait(Duration::from_secs(300), |m| {
        m["method"] == "window/logMessage" && m["params"]["message"].as_str().is_some_and(|s| s.contains("rust-analyzer ready"))
    });
    let ready = ready["params"]["message"].as_str().unwrap().to_owned();
    assert!(ready.contains("via the shared daemon"), "{ready}");
    println!("open → ready via the daemon: {:?}", started.elapsed());
    assert_eq!(owner_hits(&client.diagnostics(1)), expected(&text));

    // An unsaved edit is typed in the editor; another process asking the daemon sees the disk.
    let decoy = "Codegen.gen(); // expect: none";
    let line = text.lines().position(|l| l.contains(decoy)).unwrap();
    let column = text.lines().nth(line).unwrap().find("gen()").unwrap() + 1;
    let edited = text.replace(decoy, "rng.gen(); // expect: none");
    let flagged = |client: &mut Client, version: i64| {
        client.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": edited}]}));
        owner_hits(&client.diagnostics(version)).contains(&(line as u64, "rand/gen".to_owned()))
    };
    assert!(flagged(&mut client, 2), "the daemon sees the editor's buffer");
    let ws_root = cargo_squint::project::load(Some(&root.join("Cargo.toml"))).unwrap().root;
    let answers = remote::query_socket(&ws_root, &[Query { file: file.clone(), line: line + 1, column }]).unwrap();
    assert!(
        matches!(&answers[0], Resolution::Function { owners, .. } if owners.iter().any(|o| o.name == "Codegen")),
        "another process sees the disk: {answers:?}"
    );
    assert!(flagged(&mut client, 3), "and the buffer is back for the next keystroke");
    let mut version = 3;
    keystrokes(&mut client, &uri, &text, &mut version, true);

    // Second editor, another workspace: same daemon, no second rust-analyzer.
    let other: PathBuf =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../cargo-squint/tests/fixtures/project-rules").canonicalize().unwrap();
    let mut second = Client::start_with(&other, true, &env);
    let lib = other.join("src/lib.rs");
    second.notify("textDocument/didOpen", json!({"textDocument": {"uri": url(&lib), "languageId": "rust", "version": 1,
        "text": std::fs::read_to_string(&lib).unwrap()}}));
    second.wait(Duration::from_secs(300), |m| {
        m["method"] == "window/logMessage"
            && m["params"]["message"].as_str().is_some_and(|s| s.contains("rust-analyzer ready") && s.contains("via the shared daemon"))
    });
    let mut loaded = remote::daemon_workspaces().unwrap();
    loaded.sort();
    let mut want = vec![ws_root, other];
    want.sort();
    assert_eq!(loaded, want, "one daemon holds both workspaces");

    drop(second);
    drop(client);
    let _ = std::fs::remove_dir_all(&sockets);
}
