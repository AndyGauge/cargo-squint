//! rust-analyzer on a thread of its own.
//!
//! The database isn't `Sync` and edits need `&mut`, so one thread owns it. Messages are
//! taken in bursts: every pending edit is applied, then only the newest resolve request
//! per document is answered, so typing fast never queues stale work.
//!
//! By default the database is the user's shared daemon (`cargo-squint-lsp --daemon`,
//! started detached if none is running), so every editor window and CLI run uses one
//! rust-analyzer: requests carry the open buffers, which the daemon applies over the disk.
//! With `CARGO_SQUINT_DAEMON=0`, or if no daemon can be started, this server loads its own
//! and answers other processes on its workspace's socket ([`shared`]); those answers are
//! for the files on disk: open buffers are swapped for their saved text, then put back.

use cargo_squint::remote;
use cargo_squint::resolve::{Query, Resolution, Resolver};
use cargo_squint_ra::{Options, RaResolver, shared};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Instant, SystemTime};
use tokio::sync::oneshot;
use tower_lsp::lsp_types::Url;

enum Msg {
    Change(PathBuf, String),
    /// Back to the text on disk.
    Close(PathBuf),
    Resolve { doc: Url, queries: Vec<Query>, reply: oneshot::Sender<Vec<Resolution>> },
    /// From another process, about the files on disk.
    Shared { queries: Vec<Query>, reply: mpsc::Sender<Result<Vec<Resolution>, String>> },
}

pub struct Typed {
    tx: mpsc::Sender<Msg>,
    ready: Arc<AtomicBool>,
    /// The socket, once this server owns one.
    socket: Arc<OnceLock<PathBuf>>,
}

impl Typed {
    /// Start loading the workspace at `root`; `on_ready` gets a status line.
    pub fn spawn(root: PathBuf, on_ready: impl FnOnce(Result<String, String>) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let ready = Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        let share = tx.clone();
        let socket = Arc::new(OnceLock::new());
        let owned = socket.clone();
        std::thread::Builder::new()
            .name("rust-analyzer".into())
            .spawn(move || {
                let t = Instant::now();
                let mut fallback = String::new();
                if daemon_wanted() {
                    match connect_daemon(&root) {
                        Ok(status) => {
                            flag.store(true, Ordering::Release);
                            on_ready(Ok(format!("rust-analyzer ready in {:?} via the shared daemon ({status})", t.elapsed())));
                            run_remote(rx, &root);
                            return;
                        }
                        Err(why) => fallback = format!(" (no shared daemon: {why})"),
                    }
                }
                let lock = lock_mtime(&root);
                let ra = match RaResolver::load(&root, &Options::default()) {
                    Ok(ra) => ra,
                    Err(e) => return on_ready(Err(format!("{e:#}"))),
                };
                // Warm the caches every query needs before taking requests.
                ra.prepare_workspace();
                flag.store(true, Ordering::Release);
                let server = shared::serve(&root, move |queries| {
                    let (reply, answer) = mpsc::channel();
                    share.send(Msg::Shared { queries, reply }).map_err(|_| "language server stopped")?;
                    answer.recv().map_err(|_| "language server stopped")?
                });
                let sharing = match &server {
                    Ok(s) => {
                        let _ = owned.set(s.path().to_path_buf());
                        format!("shared at {}", s.path().display())
                    }
                    Err(e) => format!("not shared: {e}"),
                };
                on_ready(Ok(format!("rust-analyzer ready in {:?}; {sharing}{fallback}", t.elapsed())));
                run(ra, rx, &root, lock);
                drop(server);
            })
            .expect("spawn rust-analyzer thread");
        Self { tx, ready, socket }
    }

    /// Stop sharing (on shutdown): remove the socket if this server made it.
    pub fn unshare(&self) {
        if let Some(path) = self.socket.get() {
            let _ = std::fs::remove_file(path);
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    /// Send every edit, even while loading: they're applied once the load is done.
    pub fn change(&self, path: PathBuf, text: String) {
        let _ = self.tx.send(Msg::Change(path, text));
    }

    pub fn close(&self, path: PathBuf) {
        let _ = self.tx.send(Msg::Close(path));
    }

    /// `None` if a newer request for the same document replaced this one.
    pub async fn resolve(&self, doc: Url, queries: Vec<Query>) -> Option<Vec<Resolution>> {
        let (reply, rx) = oneshot::channel();
        self.tx.send(Msg::Resolve { doc, queries, reply }).ok()?;
        rx.await.ok()
    }
}

fn run(mut ra: RaResolver, rx: mpsc::Receiver<Msg>, root: &Path, lock: Option<SystemTime>) {
    // Editor buffers that differ from disk: what to restore after a shared request.
    let mut open: HashMap<PathBuf, String> = HashMap::new();
    while let Ok(first) = rx.recv() {
        let mut latest: HashMap<Url, (Vec<Query>, oneshot::Sender<Vec<Resolution>>)> = HashMap::new();
        let mut order = Vec::new();
        let mut shared = Vec::new();
        for msg in std::iter::once(first).chain(rx.try_iter()) {
            match msg {
                Msg::Change(path, text) => {
                    if ra.set_file_text(&path, &text) {
                        open.insert(path, text);
                    }
                }
                Msg::Close(path) => {
                    open.remove(&path);
                    if let Ok(text) = std::fs::read_to_string(&path) {
                        ra.set_file_text(&path, &text);
                    }
                }
                Msg::Resolve { doc, queries, reply } => {
                    if !latest.contains_key(&doc) {
                        order.push(doc.clone());
                    }
                    // Replacing drops the older reply: its caller sees `None`.
                    latest.insert(doc, (queries, reply));
                }
                Msg::Shared { queries, reply } => shared.push((queries, reply)),
            }
        }
        for doc in order {
            if let Some((queries, reply)) = latest.remove(&doc) {
                let _ = reply.send(ra.resolve(&queries));
            }
        }
        for (queries, reply) in shared {
            let _ = reply.send(answer_from_disk(&mut ra, root, lock, &open, &queries));
        }
    }
}

/// Answer for the files as saved: sync the workspace from disk (which also catches
/// changes made outside the editor), resolve, then put the open buffers back.
fn answer_from_disk(
    ra: &mut RaResolver,
    root: &Path,
    lock: Option<SystemTime>,
    open: &HashMap<PathBuf, String>,
    queries: &[Query],
) -> Result<Vec<Resolution>, String> {
    // Dependencies changed: the crate graph is stale until the server restarts.
    if lock_mtime(root) != lock {
        return Err("Cargo.lock changed since the language server loaded".into());
    }
    ra.sync_from_disk(root);
    let answers = ra.resolve(queries);
    for (path, text) in open {
        ra.set_file_text(path, text);
    }
    Ok(answers)
}

fn lock_mtime(root: &Path) -> Option<SystemTime> {
    std::fs::metadata(root.join("Cargo.lock")).and_then(|m| m.modified()).ok()
}

/// Use the shared daemon unless `CARGO_SQUINT_DAEMON=0` (it needs Unix sockets).
fn daemon_wanted() -> bool {
    cfg!(unix) && std::env::var("CARGO_SQUINT_DAEMON").map_or(true, |v| v != "0")
}

/// Reach the user's daemon (starting it if none is running) and wait until it has `root`
/// loaded. Returns a status line.
fn connect_daemon(root: &Path) -> Result<String, String> {
    use std::time::Duration;
    if remote::daemon_workspaces().is_err() {
        start_daemon()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while remote::daemon_workspaces().is_err() {
            if Instant::now() > deadline {
                return Err("the daemon didn't start".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // The first probe starts the load; later ones wait in line behind it.
    let deadline = Instant::now() + Duration::from_secs(600);
    while remote::query_daemon(root, &[], vec![], Duration::from_secs(2)).is_err() {
        if Instant::now() > deadline {
            return Err(format!("the daemon didn't load {}", root.display()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let n = remote::daemon_workspaces().map(|w| w.len()).unwrap_or(0);
    Ok(format!("{n} workspace(s) loaded"))
}

/// Start `cargo-squint-lsp --daemon` detached: its own process group (so the editor
/// stopping this server doesn't stop it), output to `daemon.log` next to its socket. It
/// exits on its own after `$CARGO_SQUINT_DAEMON_IDLE_SECS` without requests.
#[cfg(unix)]
fn start_daemon() -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let socket = remote::daemon_socket_path().ok_or("no private socket directory")?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(socket.with_file_name("daemon.log"))
        .map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .arg("--daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log)
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("starting the daemon: {e}"))
}

#[cfg(not(unix))]
fn start_daemon() -> Result<(), String> {
    Err("the shared daemon needs Unix sockets".into())
}

/// The daemon backend: the same burst handling as [`run`], answered by the daemon with the
/// open buffers as overlays.
fn run_remote(rx: mpsc::Receiver<Msg>, root: &Path) {
    use std::time::Duration;
    let mut open: HashMap<PathBuf, String> = HashMap::new();
    while let Ok(first) = rx.recv() {
        let mut latest: HashMap<Url, (Vec<Query>, oneshot::Sender<Vec<Resolution>>)> = HashMap::new();
        let mut order = Vec::new();
        for msg in std::iter::once(first).chain(rx.try_iter()) {
            match msg {
                Msg::Change(path, text) => {
                    open.insert(path, text);
                }
                Msg::Close(path) => {
                    open.remove(&path);
                }
                Msg::Resolve { doc, queries, reply } => {
                    if !latest.contains_key(&doc) {
                        order.push(doc.clone());
                    }
                    latest.insert(doc, (queries, reply));
                }
                // Not served here: other processes ask the daemon.
                Msg::Shared { reply, .. } => {
                    let _ = reply.send(Err("served by the shared daemon".into()));
                }
            }
        }
        for doc in order {
            let Some((queries, reply)) = latest.remove(&doc) else { continue };
            let overlays = || open.iter().map(|(file, text)| remote::Overlay { file: file.clone(), text: text.clone() }).collect();
            let mut answers = remote::query_daemon(root, &queries, overlays(), Duration::from_secs(30));
            if answers.is_err() && remote::daemon_workspaces().is_err() {
                // The daemon went away (idle timeout, killed): start it again.
                if connect_daemon(root).is_ok() {
                    answers = remote::query_daemon(root, &queries, overlays(), Duration::from_secs(30));
                }
            }
            let _ = reply.send(answers.unwrap_or_else(|_| vec![Resolution::Unknown; queries.len()]));
        }
    }
}
