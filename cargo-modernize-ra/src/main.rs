//! `cargo-modernize-ra [MANIFEST_DIR]`: scan like `cargo modernize`, then confirm or drop
//! method findings with rust-analyzer, printing what changed and how long each step took.

use anyhow::Result;
use cargo_modernize::{config, ecosystem, project, resolve, rules, scan};
use cargo_modernize_ra::RaResolver;
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<()> {
    let dir = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let manifest = dir.join("Cargo.toml");

    let t = Instant::now();
    let ws = project::load(Some(&manifest))?;
    let mut rules = rules::builtin()?;
    let (config, scoped) = config::Config::discover(&ws.root)?;
    rules.extend(scoped);
    let rustc = project::rustc_version();
    let eco = ecosystem::load(None)?;
    let cx = scan::Context { ws_root: &ws.root, rules: &rules, config: &config, rustc: rustc.as_ref(), ecosystem: &eco, lock: &ws.lock };
    let mut reports = ws.packages.iter().map(|p| scan::analyze(p, &cx)).collect::<Result<Vec<_>>>()?;
    let scanned = t.elapsed();

    let candidates: Vec<String> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.rule.kind == rules::Kind::Method && !f.rule.owner.is_empty())
        .map(|f| format!("{}:{}:{} {}", f.file.display(), f.line, f.column, f.rule.id))
        .collect();

    let t = Instant::now();
    let ra = RaResolver::load(&dir)?;
    let loaded = t.elapsed();

    let t = Instant::now();
    let stats = resolve::refine(&mut reports, &ws.root, &ra);
    let refined = t.elapsed();

    // A long-lived process (the LSP) pays the first-query cost once; time a warm pass.
    let t = Instant::now();
    resolve::refine(&mut reports, &ws.root, &ra);
    let warm = t.elapsed();

    let kept: std::collections::HashSet<String> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.rule.kind == rules::Kind::Method && !f.rule.owner.is_empty())
        .map(|f| {
            println!("confirmed {}:{}:{} {} {}", f.file.display(), f.line, f.column, f.rule.id, f.detail.as_deref().unwrap_or("(unresolved)"));
            format!("{}:{}:{} {}", f.file.display(), f.line, f.column, f.rule.id)
        })
        .collect();
    for c in candidates.iter().filter(|c| !kept.contains(*c)) {
        println!("dropped   {c}");
    }
    eprintln!(
        "{} candidate(s): {} confirmed, {} dropped, {} unresolved\nscan {:?} · rust-analyzer load {:?} · refine {:?} · warm refine {:?}",
        candidates.len(),
        stats.confirmed,
        stats.dropped,
        stats.unresolved,
        scanned,
        loaded,
        refined,
        warm
    );
    Ok(())
}
