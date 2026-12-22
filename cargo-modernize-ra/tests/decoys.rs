//! Refine `tests/fixtures/decoys` with rust-analyzer and check every `// expect:` comment:
//! a rule id must survive on its line, `none` must have been a candidate and be dropped.
//! The fixture's `.modernize` adds project rules (a trait method, an argument variant).

use cargo_modernize::resolve::Resolver;
use cargo_modernize::{config, ecosystem, project, remote, resolve, rules, scan};
use cargo_modernize_ra::{Options, RaResolver};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/decoys")
}

/// Scan the fixture in typed mode, refine with `resolver`, and check the expect lines.
fn check(resolver: &dyn Resolver) {
    let dir = fixture();
    let ws = project::load(Some(&dir.join("Cargo.toml"))).unwrap();
    let mut rules = rules::builtin().unwrap();
    let (config, scoped) = config::Config::discover(&ws.root).unwrap();
    rules.extend(scoped);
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

    let candidates: BTreeSet<(String, usize)> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| resolve::needs_resolver(f))
        .map(|f| (f.file.display().to_string(), f.line))
        .collect();
    let stats = resolve::refine(&mut reports, &ws.root, resolver);
    assert_eq!(stats.unresolved, 0, "{stats:?}");

    let actual: BTreeSet<(String, usize, String)> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| !f.resolve_at.is_empty())
        .map(|f| (f.file.display().to_string(), f.line, f.rule.id.clone()))
        .collect();

    let mut expected = BTreeSet::new();
    for file in ["src/main.rs", "src/no_import.rs", "src/store.rs"] {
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

#[test]
fn decoys_are_dropped_and_real_calls_confirmed() {
    check(&RaResolver::load(&fixture(), &Options::default()).unwrap());
}

/// What `cargo modernize --typed` does without a language server: start
/// `cargo-modernize-ra --stdio` and ask it.
#[test]
fn the_cli_helper_gives_the_same_answers() {
    let root = project::load(Some(&fixture().join("Cargo.toml"))).unwrap().root;
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_cargo-modernize-ra"));
    let resolver = remote::Remote::new(&root, Some(helper));
    check(&resolver);
    // A language server for the fixture may be running in another test; either is fine.
    assert_ne!(resolver.via.get(), remote::Via::Nothing);
}

/// Files rust-analyzer doesn't know (created since it loaded) and empty batches are
/// answered `Unknown`, not a panic that would take the language server's thread down.
#[test]
fn unknown_files_and_empty_batches_are_unknown() {
    let ra = RaResolver::load(&fixture(), &Options::default()).unwrap();
    assert!(ra.resolve(&[]).is_empty());
    let q = cargo_modernize::resolve::Query { file: fixture().join("src/new_file.rs"), line: 1, column: 1 };
    assert_eq!(ra.resolve(&[q]), vec![cargo_modernize::resolve::Resolution::Unknown]);
}
