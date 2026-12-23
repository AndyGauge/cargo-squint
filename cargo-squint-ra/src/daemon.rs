//! The user's daemon: one rust-analyzer database for every workspace it's asked about,
//! sharing the crates they have in common, answering on the daemon socket
//! ([`shared::serve_daemon`]). `cargo-squint-ra --daemon` and `cargo-squint-lsp --daemon`
//! both run it; `cargo squint daemon` and the language server start it.

use crate::{Options, RaResolver, shared};
use anyhow::Result;
use cargo_squint::remote::{Request, Response};
use cargo_squint::resolve::Resolver as _;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

/// How long a daemon waits without a request before exiting, from
/// `$CARGO_SQUINT_DAEMON_IDLE_SECS` (default 30 minutes; 0 means never).
pub fn idle_timeout() -> Option<Duration> {
    let secs = std::env::var("CARGO_SQUINT_DAEMON_IDLE_SECS").ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(30 * 60);
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Serve until killed or idle for `idle`. `dir` (optional) is loaded up front.
///
/// - A workspace is loaded the first time it's asked about. An empty query (a probe) for
///   one that isn't loaded is declined and starts the load, so callers that can't wait
///   don't; a real query waits for it.
/// - A request's `overlays` (editor buffers) are used instead of the disk while answering;
///   buffers a previous request sent but this one doesn't go back to their disk text.
/// - Files changed on disk are picked up before each answer (by modification time).
/// - A workspace whose Cargo.lock changes is reloaded.
///
/// Returns quietly if a daemon is already running.
pub fn run(dir: Option<&Path>, options: &Options, idle: Option<Duration>) -> Result<()> {
    // The database isn't `Sync`: this thread owns it, socket threads hand requests over.
    let (tx, rx) = mpsc::channel::<(Request, mpsc::Sender<Response>)>();
    let server = match shared::serve_daemon(move |req| {
        let (reply, answer) = mpsc::channel();
        if tx.send((req, reply)).is_err() {
            return Response::Declined("daemon stopped".into());
        }
        answer.recv().unwrap_or_else(|_| Response::Declined("daemon stopped".into()))
    }) {
        Ok(server) => server,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            eprintln!("cargo squint daemon: already running");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    let mut state = State { ra: RaResolver::empty(options), locks: HashMap::new(), overlaid: HashMap::new() };
    eprintln!("cargo squint daemon: serving at {} (Ctrl-C to stop)", server.path().display());
    if let Some(dir) = dir {
        let root = cargo_squint::project::load(Some(&dir.join("Cargo.toml")))?.root;
        state.add(&root)?;
    }
    loop {
        let next = match idle {
            Some(idle) => rx.recv_timeout(idle).map_err(|e| matches!(e, mpsc::RecvTimeoutError::Timeout)),
            None => rx.recv().map_err(|_| false),
        };
        let (req, reply) = match next {
            Ok(next) => next,
            Err(timed_out) => {
                if timed_out {
                    eprintln!("cargo squint daemon: idle; exiting");
                }
                break;
            }
        };
        let _ = reply.send(state.answer(req));
    }
    drop(server);
    Ok(())
}

struct State {
    ra: RaResolver,
    /// Cargo.lock modification time of each loaded workspace, when it was loaded.
    locks: HashMap<PathBuf, Option<SystemTime>>,
    /// Editor buffers currently applied over the disk.
    overlaid: HashMap<PathBuf, String>,
}

fn lock_mtime(root: &Path) -> Option<SystemTime> {
    std::fs::metadata(root.join("Cargo.lock")).and_then(|m| m.modified()).ok()
}

impl State {
    fn add(&mut self, root: &Path) -> Result<()> {
        let t = Instant::now();
        let before = self.ra.crate_counts("").0;
        self.ra.add_workspace(root)?;
        self.ra.prepare_workspace();
        self.locks.insert(root.to_path_buf(), lock_mtime(root));
        let after = self.ra.crate_counts("").0;
        eprintln!(
            "cargo squint daemon: loaded {} in {:?} (+{} crates, {} shared in total; {} workspace(s))",
            root.display(),
            t.elapsed(),
            after.saturating_sub(before),
            after,
            self.ra.workspaces().count()
        );
        Ok(())
    }

    fn answer(&mut self, req: Request) -> Response {
        if req.list {
            return Response::Workspaces(self.ra.workspaces().map(PathBuf::from).collect());
        }
        let root = req.root;
        let loaded = self.ra.has_workspace(&root);
        if !loaded && req.queries.is_empty() {
            // A probe: don't make it wait; load now so the next run is warm.
            let declined = Response::Declined(format!("loading {}", root.display()));
            if let Err(e) = self.add(&root) {
                eprintln!("cargo squint daemon: can't load {}: {e:#}", root.display());
            }
            return declined;
        }
        let stale = loaded && self.locks.get(&root).copied().flatten() != lock_mtime(&root);
        if !loaded || stale {
            if stale {
                eprintln!("cargo squint daemon: {}/Cargo.lock changed; reloading", root.display());
            }
            if let Err(e) = self.add(&root) {
                return Response::Declined(format!("can't load {}: {e:#}", root.display()));
            }
        }
        self.apply_overlays(req.overlays.into_iter().map(|o| (o.file, o.text)).collect());
        let keep: HashSet<PathBuf> = self.overlaid.keys().cloned().collect();
        self.ra.sync_from_disk_except(&root, &keep);
        Response::Answers(self.ra.resolve(&req.queries))
    }

    /// Make exactly `wanted` the buffers applied over the disk.
    fn apply_overlays(&mut self, wanted: HashMap<PathBuf, String>) {
        for file in self.overlaid.keys().filter(|f| !wanted.contains_key(*f)).cloned().collect::<Vec<_>>() {
            self.ra.restore_from_disk(&file);
            self.overlaid.remove(&file);
        }
        for (file, text) in wanted {
            if self.overlaid.get(&file) != Some(&text) && self.ra.set_file_text(&file, &text) {
                self.overlaid.insert(file, text);
            }
        }
    }
}
