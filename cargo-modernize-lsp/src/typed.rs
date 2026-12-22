//! rust-analyzer on a thread of its own.
//!
//! The database isn't `Sync` and edits need `&mut`, so one thread owns it. Messages are
//! taken in bursts: every pending edit is applied, then only the newest resolve request
//! per document is answered, so typing fast never queues stale work.
//!
//! Once warm, the same database answers other processes (`cargo-modernize-ra`) over a
//! socket ([`shared`]). Those answers are for the files on disk: open buffers are swapped
//! for their saved text while answering, then put back.

use cargo_modernize::resolve::{Query, Resolution, Resolver};
use cargo_modernize_ra::{Options, RaResolver, shared};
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
                on_ready(Ok(format!("rust-analyzer ready in {:?}; {sharing}", t.elapsed())));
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
