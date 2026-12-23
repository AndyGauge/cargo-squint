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
        return cargo_squint_ra::daemon::run(dir_given.then_some(dir.as_path()), &options, cargo_squint_ra::daemon::idle_timeout());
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
