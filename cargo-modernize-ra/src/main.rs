//! `cargo-modernize-ra [DIR] [--no-build-scripts] [--no-proc-macros] [--threads N]`
//!
//! Scan like `cargo modernize` in typed mode, then confirm or drop method findings with
//! rust-analyzer, printing each verdict and how long each step took.

use anyhow::{Context as _, Result};
use cargo_modernize::{config, ecosystem, project, resolve, rules, scan};
use cargo_modernize::resolve::Resolver as _;
use cargo_modernize_ra::{Options, RaResolver};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<()> {
    let mut dir = PathBuf::from(".");
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-build-scripts" => options.build_scripts = false,
            "--no-proc-macros" => options.proc_macros = false,
            "--threads" => options.threads = args.next().context("--threads N")?.parse()?,
            _ => dir = PathBuf::from(arg),
        }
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
    let labels: Vec<String> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| resolve::needs_resolver(f))
        .map(|f| format!("{}:{}:{} {}{}", f.file.display(), f.line, f.column, f.rule.id, if f.unconfirmed { " (no import)" } else { "" }))
        .collect();
    if queries.is_empty() {
        eprintln!("nothing to resolve; rust-analyzer not loaded\nscan {scanned:?}");
        return Ok(());
    }

    let t = Instant::now();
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

    for (label, answer) in labels.iter().zip(&answers) {
        println!("{label}: {answer:?}");
    }
    let stats = resolve::apply(&mut reports, answers);
    eprintln!(
        "{} quer(ies): {} confirmed, {} dropped, {} unresolved (kept)\nscan {scanned:?} · load {loaded:?} · prepare {prepared:?} · resolve {resolved:?} · warm {warm:?} ({} threads)",
        queries.len(),
        stats.confirmed,
        stats.dropped,
        stats.unresolved,
        options.threads,
    );
    Ok(())
}
