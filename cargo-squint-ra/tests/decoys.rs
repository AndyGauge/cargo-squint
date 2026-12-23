//! Refine `tests/fixtures/decoys` with rust-analyzer and check every `// expect:` comment:
//! a rule id must survive on its line, `none` must have been a candidate and be dropped.
//! The fixture's `.squint` adds project rules (a trait method, an argument variant).

use cargo_squint::resolve::Resolver;
use cargo_squint::{config, ecosystem, project, remote, resolve, rules, scan};
use cargo_squint_ra::{Options, RaResolver};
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

/// What `cargo squint --typed` does without a language server: start
/// `cargo-squint-ra --stdio` and ask it.
#[test]
fn the_cli_helper_gives_the_same_answers() {
    let root = project::load(Some(&fixture().join("Cargo.toml"))).unwrap().root;
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_cargo-squint-ra"));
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
    let q = cargo_squint::resolve::Query { file: fixture().join("src/new_file.rs"), line: 1, column: 1 };
    assert_eq!(ra.resolve(&[q]), vec![cargo_squint::resolve::Resolution::Unknown]);
}

/// Two workspaces in one resolver share the sysroot (and any identical crates) instead of
/// loading their own, and queries in each still resolve.
#[test]
fn workspaces_share_one_database() {
    use cargo_squint::resolve::{Query, Resolution};
    let other = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cargo-squint/tests/fixtures/project-rules");
    let other = other.canonicalize().unwrap();

    let alone = RaResolver::load(&other, &Options::default()).unwrap();
    let (other_crates, _) = alone.crate_counts("core");
    drop(alone);

    let t = std::time::Instant::now();
    let mut ra = RaResolver::load(&fixture(), &Options::default()).unwrap();
    let first = t.elapsed();
    let (decoy_crates, cores) = ra.crate_counts("core");
    assert_eq!(cores, 1);
    let t = std::time::Instant::now();
    ra.add_workspace(&other).unwrap();
    let second = t.elapsed();
    let (shared, cores) = ra.crate_counts("core");
    println!(
        "decoys alone: {decoy_crates} crates; project-rules alone: {other_crates}; together: {shared} \
         (load {first:?}, add {second:?})"
    );
    assert_eq!(cores, 1, "one `core` for both workspaces");
    assert!(shared < decoy_crates + other_crates, "shared crates are merged, not duplicated");
    assert_eq!(ra.workspaces().count(), 2);

    // A query in each workspace: rand's `gen` in the decoys, `AtomicBool::store` in the other.
    let decoys = std::fs::read_to_string(fixture().join("src/main.rs")).unwrap();
    let line = decoys.lines().position(|l| l.contains("let a: u32 = rng.gen();")).unwrap();
    let col = decoys.lines().nth(line).unwrap().find("gen()").unwrap() + 1;
    let lib = std::fs::read_to_string(other.join("src/lib.rs")).unwrap();
    let store = lib.lines().position(|l| l.contains("READY.store(true, Ordering::Relaxed)")).unwrap();
    let store_col = lib.lines().nth(store).unwrap().find("store").unwrap() + 1;
    let answers = cargo_squint::resolve::Resolver::resolve(
        &ra,
        &[
            Query { file: fixture().canonicalize().unwrap().join("src/main.rs"), line: line + 1, column: col },
            Query { file: other.join("src/lib.rs"), line: store + 1, column: store_col },
        ],
    );
    let owner_paths = |r: &Resolution| match r {
        Resolution::Function { owners, .. } => owners.iter().filter_map(|o| o.path.clone()).collect::<Vec<_>>(),
        _ => vec![],
    };
    assert!(owner_paths(&answers[0]).iter().any(|p| p.ends_with("Rng")), "{:?}", answers[0]);
    assert!(owner_paths(&answers[1]).iter().any(|p| p == "core::sync::atomic::AtomicBool"), "{:?}", answers[1]);
}
