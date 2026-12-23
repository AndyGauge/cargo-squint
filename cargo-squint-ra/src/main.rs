//! `cargo-squint-ra [DIR] [--no-shared] [--no-build-scripts] [--no-proc-macros] [--threads N]`
//! `cargo-squint-ra --stdio DIR`: answer `cargo_squint::remote` requests on stdin
//! (what `cargo squint --typed` starts when no language server is running).
//! `cargo-squint-ra --daemon [DIR]`: the user's daemon: one rust-analyzer database for
//! every workspace asked about, answering on the daemon socket until stopped (what
//! `cargo squint daemon` runs).
//!
//! Scan like `cargo squint` in typed mode, then confirm or drop method findings with
//! rust-analyzer, printing each verdict and how long each step took. A running
//! `cargo-squint-lsp` for the workspace answers if it can (`--no-shared` skips it);
//! otherwise rust-analyzer is loaded here.

use anyhow::{Context as _, Result};
use cargo_squint::{config, ecosystem, project, resolve, rules, scan};
use cargo_squint::resolve::Resolver as _;
use cargo_squint_ra::{Options, RaResolver, shared};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<()> {
    let mut dir = PathBuf::from(".");
    let mut dir_given = false;
    let mut options = Options::default();
    let mut use_shared = true;
    let mut stdio = false;
    let mut daemon = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-shared" => use_shared = false,
            "--stdio" => stdio = true,
            "--daemon" => daemon = true,
            "--no-build-scripts" => options.build_scripts = false,
            "--no-proc-macros" => options.proc_macros = false,
            "--threads" => options.threads = args.next().context("--threads N")?.parse()?,
            _ => {
                dir = PathBuf::from(arg);
                dir_given = true;
            }
        }
    }

    if stdio {
        return serve_stdio(&dir, &options);
    }
    if daemon {
        return serve_daemon(dir_given.then_some(dir.as_path()), &options);
    }

    let t = Instant::now();
    let ws = project::load(Some(&dir.join("Cargo.toml")))?;
    let mut rules = rules::builtin()?;
    let (config, scoped) = config::Config::discover(&ws.root)?;
    rules.extend(scoped);
    let rustc = project::rustc_version();
    let eco = ecosystem::load(None)?;
    let cx = scan::Context {
        ws_root: &ws.root,
        rules: &rules,
        config: &config,
        rustc: rustc.as_ref(),
        ecosystem: &eco,
        lock: &ws.lock,
        typed: true,
    };
    let mut reports = ws.packages.iter().map(|p| scan::analyze(p, &cx)).collect::<Result<Vec<_>>>()?;
    let scanned = t.elapsed();

    let queries = resolve::queries(&reports, &ws.root);
    let labels: Vec<(String, usize)> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| resolve::needs_resolver(f))
        .map(|f| {
            let label = format!(
                "{}:{}:{} {}{}",
                f.file.display(),
                f.line,
                f.column,
                f.rule.id,
                if f.unconfirmed { " (no import)" } else { "" }
            );
            (label, f.resolve_at.len())
        })
        .collect();
    if queries.is_empty() {
        eprintln!("nothing to resolve; rust-analyzer not loaded\nscan {scanned:?}");
        return Ok(());
    }

    let t = Instant::now();
    let shared = if use_shared { shared::query(&ws.root, &queries) } else { Err("--no-shared".into()) };
    let (answers, timing) = match shared {
        Ok(answers) => (answers, format!("answered by the running language server in {:?}", t.elapsed())),
        Err(why) => {
            eprintln!("loading rust-analyzer: {why}");
            let ra = RaResolver::load(&dir, &options)?;
            let loaded = t.elapsed();

            let t = Instant::now();
            ra.prepare(&queries);
            let prepared = t.elapsed();

            let t = Instant::now();
            let answers = ra.resolve(&queries);
            let resolved = t.elapsed();

            // A long-lived process (the LSP) pays the first-query cost once; time a warm pass.
            let t = Instant::now();
            ra.resolve(&queries);
            let warm = t.elapsed();
            let timing = format!(
                "load {loaded:?} · prepare {prepared:?} · resolve {resolved:?} · warm {warm:?} ({} threads)",
                options.threads
            );
            (answers, timing)
        }
    };

    let mut rest = answers.as_slice();
    for (label, n) in &labels {
        let (mine, more) = rest.split_at((*n).min(rest.len()));
        println!("{label}: {mine:?}");
        rest = more;
    }
    let stats = resolve::apply(&mut reports, answers);
    eprintln!(
        "{} quer(ies): {} confirmed, {} dropped, {} unresolved (kept)\nscan {scanned:?} · {timing}",
        queries.len(),
        stats.confirmed,
        stats.dropped,
        stats.unresolved,
    );
    Ok(())
}

/// Load rust-analyzer for the workspace at `dir` and answer one request per stdin line,
/// for the files as they are on disk (synced before each answer: the caller may have
/// just rewritten them). Declines once Cargo.lock changes; the caller restarts it.
fn serve_stdio(dir: &std::path::Path, options: &Options) -> Result<()> {
    use std::io::{BufRead, Write};
    let root = project::load(Some(&dir.join("Cargo.toml")))?.root;
    let lock_mtime = || std::fs::metadata(root.join("Cargo.lock")).and_then(|m| m.modified()).ok();
    let lock = lock_mtime();
    eprintln!("cargo-squint-ra: loading rust-analyzer for {}", root.display());
    let ra = std::cell::RefCell::new(RaResolver::load(&root, options)?);
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let reply = shared::answer(&line?, &root, &|queries| {
            if lock_mtime() != lock {
                return Err("Cargo.lock changed since cargo-squint-ra loaded".into());
            }
            let mut ra = ra.borrow_mut();
            ra.sync_from_disk(&root);
            Ok(ra.resolve(&queries))
        });
        out.write_all(reply.as_bytes())?;
        out.flush()?;
    }
    Ok(())
}

/// The user's daemon: one rust-analyzer database for every workspace it's asked about,
/// sharing crates they have in common, answering on the daemon socket until killed, for
/// the files as they are on disk. `dir` (optional) is loaded up front. A workspace is
/// loaded the first time it's asked about; an empty query (a probe) for one that isn't
/// loaded is declined and starts the load, so callers that can't wait don't. A
/// workspace whose Cargo.lock changes is reloaded. Exits quietly if a daemon is running.
fn serve_daemon(dir: Option<&std::path::Path>, options: &Options) -> Result<()> {
    use cargo_squint::remote::{Request, Response};
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::mpsc;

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
    let mut ra = RaResolver::empty(options);
    let mut locks: HashMap<PathBuf, Option<std::time::SystemTime>> = HashMap::new();
    let lock_mtime = |root: &std::path::Path| std::fs::metadata(root.join("Cargo.lock")).and_then(|m| m.modified()).ok();
    let add = |ra: &mut RaResolver, locks: &mut HashMap<PathBuf, Option<std::time::SystemTime>>, root: &std::path::Path| -> Result<()> {
        let t = Instant::now();
        let before = ra.crate_counts("").0;
        ra.add_workspace(root)?;
        ra.prepare_workspace();
        locks.insert(root.to_path_buf(), lock_mtime(root));
        let after = ra.crate_counts("").0;
        eprintln!(
            "cargo squint daemon: loaded {} in {:?} (+{} crates, {} shared in total; {} workspace(s))",
            root.display(),
            t.elapsed(),
            after.saturating_sub(before),
            after,
            ra.workspaces().count()
        );
        Ok(())
    };
    eprintln!("cargo squint daemon: serving at {} (Ctrl-C to stop)", server.path().display());
    if let Some(dir) = dir {
        let root = project::load(Some(&dir.join("Cargo.toml")))?.root;
        add(&mut ra, &mut locks, &root)?;
    }

    while let Ok((req, reply)) = rx.recv() {
        if req.list {
            let _ = reply.send(Response::Workspaces(ra.workspaces().map(PathBuf::from).collect()));
            continue;
        }
        let root = req.root;
        let loaded = ra.has_workspace(&root);
        if !loaded && req.queries.is_empty() {
            // A probe: don't make it wait; load now so the next run is warm.
            let _ = reply.send(Response::Declined(format!("loading {}", root.display())));
            if let Err(e) = add(&mut ra, &mut locks, &root) {
                eprintln!("cargo squint daemon: can't load {}: {e:#}", root.display());
            }
            continue;
        }
        let stale = loaded && locks.get(&root).copied().flatten() != lock_mtime(&root);
        if !loaded || stale {
            if stale {
                eprintln!("cargo squint daemon: {}/Cargo.lock changed; reloading", root.display());
            }
            if let Err(e) = add(&mut ra, &mut locks, &root) {
                let _ = reply.send(Response::Declined(format!("can't load {}: {e:#}", root.display())));
                continue;
            }
        }
        ra.sync_from_disk(&root);
        let _ = reply.send(Response::Answers(ra.resolve(&req.queries)));
    }
    drop(server);
    Ok(())
}
