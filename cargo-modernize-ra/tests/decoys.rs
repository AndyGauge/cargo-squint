//! Refine `tests/fixtures/decoys` with rust-analyzer and check every `// expect:` comment:
//! a rule id must survive on its line, `none` must have been a candidate and be dropped.

use cargo_modernize::{config, ecosystem, project, resolve, rules, scan};
use cargo_modernize_ra::{Options, RaResolver};
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn decoys_are_dropped_and_real_calls_confirmed() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/decoys");
    let ws = project::load(Some(&dir.join("Cargo.toml"))).unwrap();
    let rules = rules::builtin().unwrap();
    let (config, _) = config::Config::discover(&ws.root).unwrap();
    let eco = ecosystem::load(None).unwrap();
    let rustc = project::rustc_version();
    let cx = scan::Context {
        ws_root: &ws.root,
        rules: &rules,
        config: &config,
        rustc: rustc.as_ref(),
        ecosystem: &eco,
        lock: &ws.lock,
        typed: true,
    };
    let mut reports = ws.packages.iter().map(|p| scan::analyze(p, &cx)).collect::<anyhow::Result<Vec<_>>>().unwrap();

    let queries = resolve::queries(&reports, &ws.root);
    let candidates: BTreeSet<(String, usize)> = queries
        .iter()
        .map(|q| (q.file.strip_prefix(&ws.root).unwrap().display().to_string(), q.line))
        .collect();
    let ra = RaResolver::load(&dir, &Options::default()).unwrap();
    let stats = resolve::refine(&mut reports, &ws.root, &ra);
    assert_eq!(stats.unresolved, 0, "{stats:?}");

    let actual: BTreeSet<(String, usize, String)> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| resolve::needs_resolver(f))
        .map(|f| (f.file.display().to_string(), f.line, f.rule.id.clone()))
        .collect();

    let mut expected = BTreeSet::new();
    for file in ["src/main.rs", "src/no_import.rs"] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        for (i, line) in text.lines().enumerate() {
            let Some((_, want)) = line.split_once("// expect: ") else { continue };
            let key = (file.to_owned(), i + 1);
            if want.trim() == "none" {
                assert!(candidates.contains(&key), "{file}:{} was never a candidate, so it tests nothing", i + 1);
            } else {
                expected.insert((key.0, key.1, want.trim().to_owned()));
            }
        }
    }
    assert_eq!(actual, expected);
}
