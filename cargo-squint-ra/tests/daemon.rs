//! The user's daemon, end to end: one process serving several workspaces from one
//! database. Runs a real `cargo-squint-ra --daemon` on a private socket directory (its
//! own test binary, so setting XDG_RUNTIME_DIR can't affect other tests).

use cargo_squint::remote;
use cargo_squint::resolve::{Query, Resolution};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(180);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn one_daemon_serves_several_workspaces() {
    let sockets = std::env::temp_dir().join(format!("squint-daemon-test-{}", std::process::id()));
    std::fs::create_dir_all(&sockets).unwrap();
    // SAFETY: this test binary has one test, and nothing else reads the environment yet.
    unsafe { std::env::set_var("XDG_RUNTIME_DIR", &sockets) };
    let mut daemon = Command::new(env!("CARGO_BIN_EXE_cargo-squint-ra"))
        .arg("--daemon")
        .env("XDG_RUNTIME_DIR", &sockets)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let decoys: PathBuf = here.join("tests/fixtures/decoys").canonicalize().unwrap();
    let rules: PathBuf = here.join("../cargo-squint/tests/fixtures/project-rules").canonicalize().unwrap();

    until("the daemon", || remote::daemon_workspaces().is_ok());
    assert_eq!(remote::daemon_workspaces().unwrap(), Vec::<PathBuf>::new());

    // A probe for a workspace it hasn't loaded is declined (callers don't wait) and starts the load.
    assert!(!remote::probe(&rules));
    until("project-rules to load", || remote::probe(&rules));

    // A real query for a workspace it hasn't loaded waits for the load and answers.
    let text = std::fs::read_to_string(decoys.join("src/main.rs")).unwrap();
    let line = text.lines().position(|l| l.contains("let a: u32 = rng.gen();")).unwrap();
    let column = text.lines().nth(line).unwrap().find("gen()").unwrap() + 1;
    let answers =
        remote::query_socket(&decoys, &[Query { file: decoys.join("src/main.rs"), line: line + 1, column }]).unwrap();
    assert!(
        matches!(&answers[0], Resolution::Function { owners, .. } if owners.iter().any(|o| o.name == "Rng")),
        "{answers:?}"
    );

    let mut loaded = remote::daemon_workspaces().unwrap();
    loaded.sort();
    let mut want = vec![decoys, rules];
    want.sort();
    assert_eq!(loaded, want);

    let _ = daemon.kill();
    let _ = daemon.wait();
    let _ = std::fs::remove_dir_all(&sockets);
}
