//! rust-analyzer on a thread of its own.
//!
//! The database isn't `Sync` and edits need `&mut`, so one thread owns it. Messages are
//! taken in bursts: every pending edit is applied, then only the newest resolve request
//! per document is answered, so typing fast never queues stale work.

use cargo_modernize::resolve::{Query, Resolution, Resolver};
use cargo_modernize_ra::{Options, RaResolver};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tower_lsp::lsp_types::Url;

enum Msg {
    Change(PathBuf, String),
    /// Back to the text on disk.
    Close(PathBuf),
    Resolve { doc: Url, queries: Vec<Query>, reply: oneshot::Sender<Vec<Resolution>> },
}

pub struct Typed {
    tx: mpsc::Sender<Msg>,
    ready: Arc<AtomicBool>,
}

impl Typed {
    /// Start loading the workspace at `root`; `on_ready` gets how long that took.
    pub fn spawn(root: PathBuf, on_ready: impl FnOnce(Result<Duration, String>) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let ready = Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        std::thread::Builder::new()
            .name("rust-analyzer".into())
            .spawn(move || {
                let t = Instant::now();
                let ra = match RaResolver::load(&root, &Options::default()) {
                    Ok(ra) => ra,
                    Err(e) => return on_ready(Err(format!("{e:#}"))),
                };
                run(ra, rx, flag, t, on_ready);
            })
            .expect("spawn rust-analyzer thread");
        Self { tx, ready }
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

fn run(
    mut ra: RaResolver,
    rx: mpsc::Receiver<Msg>,
    ready: Arc<AtomicBool>,
    started: Instant,
    on_ready: impl FnOnce(Result<Duration, String>),
) {
    // Warm the caches every query needs before taking requests.
    ra.prepare_workspace();
    ready.store(true, Ordering::Release);
    on_ready(Ok(started.elapsed()));
    while let Ok(first) = rx.recv() {
        let mut latest: HashMap<Url, (Vec<Query>, oneshot::Sender<Vec<Resolution>>)> = HashMap::new();
        let mut order = Vec::new();
        for msg in std::iter::once(first).chain(rx.try_iter()) {
            match msg {
                Msg::Change(path, text) => {
                    ra.set_file_text(&path, &text);
                }
                Msg::Close(path) => {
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
            }
        }
        for doc in order {
            if let Some((queries, reply)) = latest.remove(&doc) {
                let _ = reply.send(ra.resolve(&queries));
            }
        }
    }
}
