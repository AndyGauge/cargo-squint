use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn run_json(manifest: &Path, extra: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-squint"))
        .arg("squint")
        .arg("--manifest-path")
        .arg(manifest)
        .args(["--format", "json"])
        .args(extra)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn rule_ids(v: &Value) -> Vec<String> {
    v["packages"][0]["findings"].as_array().unwrap().iter().map(|f| f["rule"].as_str().unwrap().to_owned()).collect()
}

#[test]
fn legacy_crate_gets_upgrade_plans_and_std_replacements() {
    let ids = rule_ids(&run_json(&fixture("legacy/Cargo.toml"), &[]));
    for expected in [
        "rand/upgrade",
        "rand/thread_rng",
        "rand/gen",
        "rand/gen_range",
        "rand/distributions",
        "rand/standard",
        "rand/rng-trait",
        "ring/upgrade",
        "ring/ecdsa-rng-arg",
        "std/lazy_static",
        "std/lazy_static-dep",
        "std/num_cpus",
        "std/num_cpus-dep",
        "std/crossbeam-scope",
        "std/byteorder",
        "std/legacy-numeric-consts",
        "deprecated/error-chain",
        "deprecated/error-chain-macro",
        "deprecated/tempdir",
        "edition/extern-crate",
        "edition/macro-use",
        "edition/2024",
    ] {
        assert!(ids.iter().any(|i| i == expected), "missing {expected}; got {ids:?}");
    }
}

#[test]
fn msrv_too_low_is_noted() {
    let v = run_json(&fixture("legacy/Cargo.toml"), &["--only", "lazy_static"]);
    let f = &v["packages"][0]["findings"][0];
    assert!(f["note"].as_str().unwrap().contains("1.80"), "{f}");
}

#[test]
fn modern_crate_is_clean() {
    let v = run_json(&fixture("modern/Cargo.toml"), &[]);
    assert_eq!(rule_ids(&v), Vec::<String>::new(), "{v:#}");
}

#[test]
fn modernize_file_disables_rules_for_a_folder() {
    let dir = copy_fixture("legacy");
    std::fs::write(dir.join(".squint"), "[rules]\n\"rand/*\" = \"off\"\n\"Edition 2024\" = \"off\"\n").unwrap();
    let ids = rule_ids(&run_json(&dir.join("Cargo.toml"), &[]));
    assert!(!ids.iter().any(|i| i.starts_with("rand/") || i == "edition/2024"), "{ids:?}");
    assert!(ids.iter().any(|i| i == "std/num_cpus"));
}

/// (rule, file, level) for every finding.
fn findings(v: &Value) -> Vec<(String, String, String)> {
    v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["rule"].as_str().unwrap().into(), f["file"].as_str().unwrap().into(), f["level"].as_str().unwrap().into()))
        .collect()
}

#[test]
fn rusty_2019_gets_every_opinion() {
    let v = run_json(&fixture("rusty-2019/Cargo.toml"), &["--fail-on", "off"]);
    let found = findings(&v);
    for rule in [
        "rusty/inline-format-args",
        "rusty/let-else",
        "rusty/let-chains",
        "rusty/is-some-and",
        "rusty/is-none-or",
        "rusty/as-deref",
        "rusty/bool-ok-or",
        "rusty/bool-toggle",
        "rusty/matches-macro",
        "rusty/mem-take",
        "rusty/io-error-other",
        "rusty/split-once",
        "rusty/trim-prefix",
        "rusty/lossy-owned",
        "rusty/vec-from-fn",
        "rusty/local-key-update",
        "rusty/derive-default-enum",
        "rusty/trait-upcasting",
        "rusty/max-value-fn",
        "rusty/stable-feature-gate",
        "rusty/expect-lint",
        "acme/no-max-value-in-generated",
    ] {
        assert!(found.iter().any(|(r, f, _)| r == rule && f == "src/main.rs"), "missing {rule} in src/main.rs: {found:#?}");
    }
    // Opinions default to `suggest`; beta-only APIs are capped there too.
    let level = |rule: &str| found.iter().find(|(r, _, _)| r == rule).unwrap().2.clone();
    assert_eq!(level("rusty/let-else"), "suggest");
    assert_eq!(level("rusty/trim-prefix"), "suggest");
    assert_eq!(level("rusty/max-value-fn"), "warn");
}

#[test]
fn folder_configs_cascade() {
    let found = findings(&run_json(&fixture("rusty-2019/Cargo.toml"), &["--fail-on", "off"]));
    let in_dir = |d: &str| found.iter().filter(|(_, f, _)| f.starts_with(d)).cloned().collect::<Vec<_>>();
    // legacy_api/.squint: "rusty/*" = "off", but one rule promoted to deny.
    assert_eq!(in_dir("src/legacy_api"), [("rusty/non-exhaustive".to_owned(), "src/legacy_api/mod.rs".to_owned(), "deny".to_owned())]);
    // generated/.squint: root = true, "*" = "off" also silences the project rule from the root.
    assert!(in_dir("src/generated").is_empty(), "{found:#?}");
}

#[test]
fn deny_level_fails_the_run() {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-squint"))
        .args(["squint", "--manifest-path"])
        .arg(fixture("rusty-2019/Cargo.toml"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn rusty_2026_is_clean() {
    let v = run_json(&fixture("rusty-2026/Cargo.toml"), &[]);
    assert_eq!(findings(&v), vec![], "{v:#}");
}

#[test]
fn explain_shows_real_examples() {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-squint")).args(["squint", "--explain", "std/lazy_static"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("rust-cookbook #865") && text.contains("LazyLock::new"), "{text}");
}

fn modernize(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-squint"))
        .arg("squint")
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .args(args)
        .output()
        .unwrap()
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap()
}

#[test]
fn dangerous_applies_renames_bumps_and_std_replacements() {
    let dir = copy_fixture("legacy");
    let out = modernize(&dir, &["--dangerous", "--allow-no-vcs", "--no-verify", "--format", "json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let src = read(&dir, "src/main.rs");
    let manifest = read(&dir, "Cargo.toml");
    // rand 0.8 → 0.10
    assert!(src.contains("use rand::distr::{Distribution, StandardUniform, Uniform};"), "{src}");
    assert!(src.contains("rand::rng()") && src.contains("rng.random()") && src.contains("rng.random_range(0..10)"));
    assert!(src.contains("use rand::RngExt;"));
    assert!(manifest.contains("rand = \"0.10\"") && manifest.contains("version = \"0.17\""), "{manifest}");
    // The cookbook migrations.
    assert!(src.contains("static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r\"\\w+\").unwrap());"), "{src}");
    assert!(src.contains("use std::sync::LazyLock;"));
    assert!(src.contains("std::thread::available_parallelism().map_or(1, |n| n.get())"));
    assert!(src.contains("std::thread::scope(|s| {") && src.contains("s.spawn(|| println!(\"{arr:?}\"));"), "{src}");
    assert!(!src.contains(".unwrap();\n    let mut rdr"), "crossbeam's unwrap is gone: {src}");
    // Nothing fixable is left, and the rand plan is gone after the bump.
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let left = rule_ids(&v);
    assert!(!left.iter().any(|i| i.starts_with("rand/")), "{left:?}");
    assert!(v["packages"][0]["findings"].as_array().unwrap().iter().all(|f| f["fix"].is_null()), "{v:#}");
}

#[test]
fn fix_applies_only_safe_rewrites() {
    let dir = copy_fixture("rusty-2019");
    let out = modernize(&dir, &["--fix", "--allow-no-vcs", "--no-verify", "--no-format", "--fail-on", "off"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let src = read(&dir, "src/main.rs");
    for modern in [
        "matches!(c, 'a'..='z' | 'A'..='Z' | '_')",
        "let Some(x) = v.first() else { return 0 };",
        "name.as_deref()",
        "usize::MAX",
        "io::Error::other(\"empty line\")",
        "mem::take(&mut s.stats)",
        "\"Unable to create log file: {e}\"",
        "#[derive(Debug, Default)]",
        "#[default]",
    ] {
        assert!(src.contains(modern), "missing {modern:?} in\n{src}");
    }
    assert!(!src.contains("impl Default for ClickState"));
    // `None => return None` is `?`, not `let … else`.
    assert!(src.contains("let x = v.get(1)?;"), "{src}");
    // Dangerous rewrites are left for --dangerous.
    assert!(src.contains("binary.map_or(false, |b| b)"), "{src}");
    assert!(src.contains("COUNT.with(|c| c.set(c.get() + 1))"));
    assert!(read(&dir, "src/legacy_api/mod.rs").contains("__Nonexhaustive"));
}

#[test]
fn dangerous_reverts_files_that_stop_compiling() {
    let dir = copy_fixture("modernize-me");
    let out = modernize(&dir, &["--dangerous", "--allow-no-vcs", "--fail-on", "off"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("Reverted 1 file(s) whose rewrites didn't compile: src/broken.rs"), "{stderr}");
    assert!(stderr.contains("Verified: `cargo check` passes"), "{stderr}");
    let main = read(&dir, "src/main.rs");
    assert!(main.contains("HITS.update(|c| c + 1)") && main.contains("is_some_and(|n| n.len() > 3)") && main.contains("(len < 10).ok_or_else("), "{main}");
    assert!(!main.contains("use std::convert::TryFrom;"));
    assert!(read(&dir, "src/broken.rs").contains("r.map_or(false, |x| x > 0)"));
}

#[test]
fn refuses_to_rewrite_without_vcs() {
    let dir = copy_fixture("modernize-me");
    let before = read(&dir, "src/main.rs");
    let out = modernize(&dir, &["--fix"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--allow-no-vcs"));
    assert_eq!(read(&dir, "src/main.rs"), before);
}

#[test]
fn diff_writes_nothing() {
    let dir = copy_fixture("modernize-me");
    let before = read(&dir, "src/main.rs");
    let out = modernize(&dir, &["--diff"]);
    assert_eq!(out.status.code(), Some(1), "changes pending → exit 1, like `cargo fmt --check`");
    let diff = String::from_utf8_lossy(&out.stdout);
    assert!(diff.contains("--- a/src/main.rs") && diff.contains("+    matches!(c, '0'..='9')"), "{diff}");
    assert!(!diff.contains("is_some_and"), "--diff alone previews safe rewrites only: {diff}");
    assert_eq!(read(&dir, "src/main.rs"), before);
}

#[test]
fn human_output_looks_like_rustc() {
    let out = modernize(&fixture("modernize-me"), &["--fail-on", "off"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("note[rusty/matches-macro]: A `match` that only returns"), "{text}");
    assert!(text.contains("  --> src/main.rs:31:5"), "{text}");
    assert!(text.contains("help: rewrite, applied by `cargo squint --fix`"), "{text}");
    assert!(text.contains("31 -     match c {") && text.contains("31 +     matches!(c, '0'..='9')"), "{text}");
    assert!(text.contains("generated") && text.contains("run `cargo squint --fix` to apply"), "{text}");
}

#[test]
fn ecosystem_data_drives_dependency_findings() {
    let dir = fixture("eco-app");
    let v = run_json(&dir.join("Cargo.toml"), &["--ecosystem", dir.join("ecosystem.toml").to_str().unwrap(), "--fail-on", "off"]);
    let fs = v["packages"][0]["findings"].as_array().unwrap();
    let get = |rule: &str| fs.iter().filter(|f| f["rule"] == rule).collect::<Vec<_>>();

    let unmaintained = get("ecosystem/unmaintained");
    assert_eq!(unmaintained.len(), 1, "{fs:#?}");
    assert_eq!(unmaintained[0]["snippet"], "oldlib = \"0.4\"");
    assert!(unmaintained[0]["detail"].as_str().unwrap().contains("Recommended: `oldlib2`"));

    let outdated = get("ecosystem/outdated");
    assert_eq!(outdated.len(), 1, "only freshlib is a major behind (midlib 2.4 is semver-compatible): {fs:#?}");
    assert!(outdated[0]["detail"].as_str().unwrap().contains("On 1.2.3; the latest release is 3.0.0"));

    let transitive = get("ecosystem/transitive");
    assert_eq!(transitive.len(), 1, "{fs:#?}");
    assert_eq!(transitive[0]["file"], "Cargo.lock");
    assert!(transitive[0]["detail"].as_str().unwrap().contains("via midlib 2.0.1 → deadlib 0.1.0"));

    // lazy_static has a hand-written rule, so the ecosystem `archived` finding is skipped.
    assert!(get("ecosystem/archived").is_empty(), "{fs:#?}");
    assert!(!get("std/lazy_static-dep").is_empty());
}

fn copy_fixture(name: &str) -> PathBuf {
    let dst = std::env::temp_dir().join(format!("cargo-squint-{name}-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dst);
    copy_dir(&fixture(name), &dst);
    dst
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            if e.file_name() != "target" {
                copy_dir(&e.path(), &to);
            }
        } else {
            std::fs::copy(e.path(), &to).unwrap();
        }
    }
}

#[test]
fn walk_rules_step_forward_by_release_band() {
    let v = run_json(&fixture("walk/Cargo.toml"), &["--fail-on", "off"]);
    let found = findings(&v);
    for rule in [
        "walk/compare-and-swap",
        "walk/os-raw-ffi",
        "walk/default-hasher",
        "walk/random-state",
        "walk/future-prelude",
    ] {
        assert!(found.iter().any(|(r, f, _)| r == rule && f == "src/main.rs"), "missing {rule}: {found:#?}");
    }
    // `--only` selects one band at a time.
    let band = findings(&run_json(&fixture("walk/Cargo.toml"), &["--fail-on", "off", "--only", "1.6"]));
    assert!(!band.is_empty() && band.iter().all(|(r, _, _)| r == "walk/os-raw-ffi"), "{band:#?}");
}

#[test]
fn crates_std_replaced_in_1_81_to_1_98_are_found_where_the_fixture_expects() {
    let v = run_json(&fixture("std-recent/Cargo.toml"), &["--fail-on", "off"]);
    let mut found: Vec<(usize, String)> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["file"] == "src/main.rs" && f["snippet"].as_str().is_some_and(|s| !s.trim_start().starts_with("use ")))
        .map(|f| (f["line"].as_u64().unwrap() as usize, f["rule"].as_str().unwrap().to_owned()))
        .collect();
    found.sort();
    let src = std::fs::read_to_string(fixture("std-recent/src/main.rs")).unwrap();
    let expected: Vec<(usize, String)> = src
        .lines()
        .enumerate()
        .filter_map(|(i, l)| Some((i + 1, l.split_once("// expect: ")?.1.trim().to_owned())))
        .filter(|(_, rule)| rule != "none")
        .collect();
    assert_eq!(found, expected);
    let mut manifest: Vec<&str> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["file"] == "Cargo.toml")
        .map(|f| f["rule"].as_str().unwrap())
        .collect();
    manifest.sort();
    assert_eq!(manifest, ["std/assert_matches-dep", "std/cfg-if-dep", "std/cstr-dep", "std/fs2-dep", "std/itoa-dep"]);
}

#[test]
fn assert_matches_rewrites_import_the_macro_and_compile() {
    let dir = copy_fixture("assert-matches");
    let out = modernize(&dir, &["--dangerous", "--allow-no-vcs", "--only", "assert-matches"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("Reverted"), "{stderr}");
    let src = read(&dir, "src/main.rs");
    for want in [
        "use std::assert_matches;",
        "use std::debug_assert_matches;",
        "assert_matches!(t, Tok::Num(1..=3));",
        "assert_matches!(t, Tok::Num(_), \"not a number\");",
        "debug_assert_matches!(t, Tok::Num(n) if n > 0, \"bad {:?}\", t);",
        "assert!(name.is_empty());",
    ] {
        assert!(src.contains(want), "missing `{want}` in:\n{src}");
    }
}

/// `(line, rule)` for each `// expect: RULE` comment in a fixture file (`// expect-next: RULE`
/// for the line below); `none` marks a decoy and is left out.
fn expected_findings(path: &Path) -> Vec<(usize, String)> {
    let src = std::fs::read_to_string(path).unwrap();
    let mut out: Vec<(usize, String)> = src
        .lines()
        .enumerate()
        .filter_map(|(i, l)| {
            let (_, rest) = l.split_once("// expect")?;
            match rest.split_once(": ")? {
                ("", rule) => Some((i + 1, rule.trim().to_owned())),
                ("-next", rule) => Some((i + 2, rule.trim().to_owned())),
                _ => None,
            }
        })
        .filter(|(_, rule)| rule != "none")
        .collect();
    out.sort();
    out
}

#[test]
fn cell_local_key_map_or_strip_and_fill_detectors_fire_and_their_fixes_compile() {
    let rules = [
        "rusty/cell-update", "rusty/local-key-update", "rusty/local-key-accessor", "rusty/map-or-default",
        "rusty/is-some-and", "walk/manual-strip", "walk/slice-fill",
    ];
    let v = run_json(&fixture("cells-and-slices/Cargo.toml"), &["--fail-on", "off"]);
    let mut found: Vec<(usize, String)> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| rules.contains(&f["rule"].as_str().unwrap()))
        .map(|f| (f["line"].as_u64().unwrap() as usize, f["rule"].as_str().unwrap().to_owned()))
        .collect();
    found.sort();
    assert_eq!(found, expected_findings(&fixture("cells-and-slices/src/main.rs")));

    let dir = copy_fixture("cells-and-slices");
    let out = modernize(&dir, &["--dangerous", "--allow-no-vcs"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("Reverted"), "{stderr}");
    let src = read(&dir, "src/main.rs");
    for want in [
        "stats.hits.update(|v| v + 1);",
        "stats.misses.update(|n| n * v);",
        "stats.hits.set(stats.misses.get());",
        "knob.set(k + 1);",
        "COUNT.update(|c| c + 1);",
        "COUNT.set(7);",
        "let old = COUNT.replace(3);",
        "NAME.set(String::from(\"x\"));",
        "NAME.with(|n| n.borrow().len())",
        "COUNT.get() + old",
        "name.map_or_default(|n| n.to_uppercase())",
        "r.map_or_default(|b| vec![b])",
        "name.map_or_default(str::len)",
        "table.fill(None);",
        "counts.fill(-1);",
        "*c = 0; // reset",
    ] {
        assert!(src.contains(want), "missing `{want}` in:\n{src}");
    }
}

#[test]
fn question_mark_fs_ip_keys_and_c_str_detectors_fire_and_their_fixes_compile() {
    let rules = [
        "walk/question-mark", "walk/fs-read-write", "walk/io-read-to-string", "walk/ip-constants",
        "walk/map-into-keys", "walk/c-str-literal",
    ];
    let v = run_json(&fixture("try-fs-net/Cargo.toml"), &["--fail-on", "off"]);
    let mut found: Vec<(usize, String)> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| rules.contains(&f["rule"].as_str().unwrap()))
        .map(|f| (f["line"].as_u64().unwrap() as usize, f["rule"].as_str().unwrap().to_owned()))
        .collect();
    found.sort();
    assert_eq!(found, expected_findings(&fixture("try-fs-net/src/main.rs")));

    let dir = copy_fixture("try-fs-net");
    let out = modernize(&dir, &["--dangerous", "--allow-no-vcs"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("Reverted"), "{stderr}");
    let src = read(&dir, "src/main.rs");
    for want in [
        "let x = v.first()?;",
        "let y = v.get(1)?;",
        "let z = v.last()?;",
        "None => return None,", // the commented `match` and `match &opt` keep theirs
        "let f = File::open(path)?;",
        "let meta = f.metadata()?;",
        "Err(e) => return Err(e),", // in a closure, `?` would leave the error type to inference
        "Ok(std::fs::read_to_string(path)?)",
        "std::fs::read(path).unwrap()",
        "let mut s = std::fs::read_to_string(path)?;", // pushed to after: keeps `mut`
        "let data = std::fs::read_to_string(path).unwrap();",
        "std::fs::write(path, bytes)?;",
        "w.write_all(bytes)?;",
        "IpAddr::V4(Ipv4Addr::LOCALHOST)",
        "IpAddr::V4(Ipv4Addr::UNSPECIFIED)",
        "IpAddr::V4(std::net::Ipv4Addr::BROADCAST)",
        "IpAddr::V6(Ipv6Addr::LOCALHOST)",
        "Ipv4Addr::new(10, 0, 0, 1)",
        "by_name.into_keys().collect()",
        "by_id.into_values().collect()",
        "let a = c\"utimensat\";",
        "let b = c\"\\xffname\";",
        "let c = c\"lib.so\";",
        "CStr::from_bytes_with_nul(b\"ok\\0\")?",
    ] {
        assert!(src.contains(want), "missing `{want}` in:\n{src}");
    }
}

#[test]
fn small_one_call_replacements_fire_where_expected_and_their_fixes_compile() {
    let v = run_json(&fixture("small-steps/Cargo.toml"), &["--fail-on", "off", "--only", "walk/"]);
    let mut found: Vec<(usize, String)> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| !f["rule"].as_str().unwrap().starts_with("walk/edition"))
        .map(|f| (f["line"].as_u64().unwrap() as usize, f["rule"].as_str().unwrap().to_owned()))
        .collect();
    found.sort();
    assert_eq!(found, expected_findings(&fixture("small-steps/src/main.rs")));

    let dir = copy_fixture("small-steps");
    let out = modernize(&dir, &["--dangerous", "--allow-no-vcs"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("Reverted"), "{stderr}");
    let src = read(&dir, "src/main.rs");
    for want in [
        "const WORD: usize = usize::BITS as usize;",
        "let wide = (u64::BITS as usize) < bits;",
        "8 * mem::size_of::<Angle>()",
        "#[cfg(false)]",
        "#[cfg_attr(true, derive(Debug))]",
        "#[cfg_attr(any(unix, windows), derive(Clone))]",
        "if cfg!(true) {",
        ".find_map(|w| w.parse().ok());",
        "groups.into_iter().flatten()",
        "eprintln!(\"error: {e}\");",
        "print!(\"done\\n\");",
        "let _ = writeln!(io::stderr(), \"ignored\");",
        "b'0'..=b'9' => \"digit\"",
        "let full = TAU;",
        "use std::f64::consts::TAU;",
        "let narrow = std::f32::consts::TAU;",
        "let pos = c.stream_position()?;",
        "c.seek(SeekFrom::End(0))?",
        "self.0.seek(SeekFrom::Current(0))",
        "self.0.into_iter().flat_map(|v| v)",
        "if a > b { a - b } else { b - a }",
        "let pages = len.div_ceil(PAGE);",
        "let bytes = len.div_ceil(8);",
        "(len + 1) / 3",
        "63 - n.leading_zeros()",
        "let f = File::create_new(path)?;",
        "OpenOptions::new().append(true).create_new(true).open(path)",
        "cache.get_or_insert_default().push(1);",
        "cache.get_or_insert_with(|| vec![0])",
    ] {
        assert!(src.contains(want), "missing `{want}` in:\n{src}");
    }
}

#[test]
fn what_rust_1_101_replaces_is_found_where_the_fixture_expects() {
    // Only where: the fixes need a 1.101 toolchain, and the level depends on the one running.
    let v = run_json(&fixture("rust-1-101/Cargo.toml"), &["--fail-on", "off"]);
    let all = v["packages"][0]["findings"].as_array().unwrap();
    let mut found: Vec<(usize, String)> = all
        .iter()
        .filter(|f| f["file"] == "src/main.rs")
        .map(|f| (f["line"].as_u64().unwrap() as usize, f["rule"].as_str().unwrap().to_owned()))
        .collect();
    found.sort();
    assert_eq!(found, expected_findings(&fixture("rust-1-101/src/main.rs")));
    let manifest: Vec<&str> =
        all.iter().filter(|f| f["file"] == "Cargo.toml").map(|f| f["rule"].as_str().unwrap()).collect();
    assert_eq!(manifest, ["std/unwrap-infallible-dep"]);
}

#[test]
fn walk_old_idioms_are_found_and_rewritten_to_code_that_compiles() {
    let v = run_json(&fixture("walk-old/Cargo.toml"), &["--fail-on", "off", "--only", "Walk"]);
    let found = findings(&v);
    for rule in [
        "walk/len-zero", "walk/none-compare", "walk/redundant-pattern", "walk/needless-return",
        "walk/filter-next", "walk/map-flatten", "walk/while-let-loop", "walk/option-map-match",
        "walk/match-unwrap-or", "walk/cloned", "walk/copied", "walk/unwrap-or-default",
        "walk/field-shorthand", "walk/static-lifetime", "walk/bare-trait-object", "walk/or-default",
        "walk/filter-map-identity", "walk/and-then-some", "walk/impl-lifetime-elision",
        "walk/rem-euclid", "walk/clamp", "walk/bool-then", "walk/duration-zero", "walk/repeat-n",
        "walk/total-cmp", "walk/error-description-impl", "walk/error-cause-impl",
        "walk/range-contains", "walk/io-read-to-string", "walk/first-chunk", "walk/fs-read-write",
    ] {
        assert!(found.iter().any(|(r, _, _)| r == rule), "missing {rule}: {found:#?}");
    }

    // `--dangerous` rewrites everything it can, `cargo check` verifies, and nothing is reverted.
    let dir = copy_fixture("walk-old");
    let out = modernize(&dir, &["--dangerous", "--allow-no-vcs", "--only", "Walk"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("Reverted"), "{stderr}");
    let src = read(&dir, "src/main.rs");
    for want in [
        "v.is_empty()", "o.is_none()", "m.get(\"k\").is_some()", ".find(|x| **x > 1)", ".flat_map(", ".flatten()",
        ".cloned()", ".copied()", "unwrap_or_default()", "Config { name, port }", "&[&str]", "dyn fmt::Display + Send",
        ".or_default()", "o.map(|x| x + 1)", "o.unwrap_or(0)", "while let Some(x) = stack.pop()", "idx.rem_euclid(len)",
        ".then(|| idx)", "Duration::ZERO", "repeat_n(0u8, 3)", "idx.clamp(0, 10)", "Token<'_>",
        "(b'0'..=b'9').contains(&c)", "(1..LIMIT).contains(&n)", "!(-5..=5).contains(&x)", "(0..10).contains(&n)",
        "Ok(std::io::read_to_string(&mut self.file)?)",
        "std::fs::read_to_string(path).expect(\"readable\")",
    ] {
        assert!(src.contains(want), "missing `{want}` in:\n{src}");
    }
    assert!(!src.contains("return x * 2") && !src.contains("fn description"), "{src}");
    assert!(src.contains("fn cause"), "cause needs a hand edit: {src}");
    let check = Command::new("cargo").arg("check").arg("--manifest-path").arg(dir.join("Cargo.toml")).output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stderr));
    // What is left needs judgment: the rewrite is a suggestion only.
    let left = findings(&run_json(&dir.join("Cargo.toml"), &["--fail-on", "off", "--only", "Walk"]));
    // (The edition step is a manifest nudge, not a rewrite.)
    let left: Vec<_> = left.iter().map(|(r, _, _)| r.as_str()).filter(|r| !r.starts_with("walk/edition")).collect();
    assert_eq!(left, ["walk/error-cause-impl", "walk/first-chunk", "walk/total-cmp"], "{left:#?}");
}

#[test]
fn warns_about_nested_crates_that_are_not_workspace_members() {
    let dir = std::env::temp_dir().join(format!("cargo-squint-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("inner/src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"outer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n").unwrap();
    std::fs::write(dir.join("src/lib.rs"), "").unwrap();
    std::fs::write(dir.join("inner/Cargo.toml"), "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    std::fs::write(dir.join("inner/src/lib.rs"), "pub fn f(v: &[u8]) -> bool { v.len() == 0 }\n").unwrap();
    let out = modernize(&dir, &["--format", "json", "--fail-on", "off"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("1 nested crate(s) are not workspace members") && stderr.contains("inner"), "{stderr}");
}

#[test]
fn excluded_nested_crates_are_not_reported() {
    let dir = std::env::temp_dir().join(format!("cargo-squint-excluded-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("fixtures/inner/src")).unwrap();
    let manifest = "[package]\nname = \"outer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\nexclude = [\"fixtures\"]\n";
    std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "").unwrap();
    std::fs::write(dir.join("fixtures/inner/Cargo.toml"), "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    std::fs::write(dir.join("fixtures/inner/src/lib.rs"), "").unwrap();
    let out = modernize(&dir, &["--format", "json", "--fail-on", "off"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("not workspace members"), "{stderr}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["coverage"]["unanalyzed_crates"], serde_json::json!([]), "{:#}", v["coverage"]);
}

#[test]
fn async_trait_is_flagged_on_traits_not_impls() {
    let dir = std::env::temp_dir().join(format!("cargo-squint-async-trait-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"at\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n").unwrap();
    // The impls must keep the attribute: their traits are declared with it.
    let lib = "#[async_trait::async_trait]\npub trait Store {\n    async fn get(&self) -> u8;\n}\n\npub struct S;\n\n\
               #[async_trait::async_trait]\nimpl Store for S {\n    async fn get(&self) -> u8 { 1 }\n}\n\n\
               #[tower_lsp::async_trait]\nimpl tower_lsp::LanguageServer for S {}\n";
    std::fs::write(dir.join("src/lib.rs"), lib).unwrap();
    let v = run_json(&dir.join("Cargo.toml"), &["--fail-on", "off"]);
    let lines: Vec<u64> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["rule"] == "std/async-trait")
        .map(|f| f["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [1], "{v:#}");
}

#[test]
fn reports_how_much_source_was_not_scanned() {
    let dir = std::env::temp_dir().join(format!("cargo-squint-coverage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("inner/src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"outer\"\nversion = \"0.1.0\"\nedition = \"2018\"\n\n[workspace]\n").unwrap();
    std::fs::write(dir.join("src/lib.rs"), "pub mod old;\npub fn ok() {}\n").unwrap();
    // Brackets that do not balance are in the source itself: nothing to repair, so this file is skipped.
    std::fs::write(dir.join("src/old.rs"), "#[cfg(any(unix, windows)]\nfn f() {}\n\n").unwrap();
    std::fs::write(dir.join("inner/Cargo.toml"), "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2018\"\n").unwrap();
    std::fs::write(dir.join("inner/src/lib.rs"), "").unwrap();

    let v = run_json(&dir.join("Cargo.toml"), &["--fail-on", "off"]);
    let c = &v["coverage"];
    assert_eq!(c["files_scanned"], 1, "{c:#}");
    assert_eq!(c["files_skipped"], 1, "{c:#}");
    assert_eq!(c["lines_skipped"], 3, "{c:#}");
    assert_eq!(c["skipped"][0]["file"], "src/old.rs", "{c:#}");
    assert_eq!(c["unanalyzed_crates"][0], "inner", "{c:#}");
    assert_eq!(v["packages"][0]["coverage"]["files_skipped"], 1);

    // The human and plans views say it too.
    for format in ["plans", "human"] {
        let out = modernize(&dir, &["--format", format, "--fail-on", "off"]);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("NOT scanned: 1 file(s)") && text.contains("NOT analyzed: 1 nested crate(s)"), "{format}: {text}");
    }
}

#[test]
fn clean_scan_still_says_what_was_scanned() {
    let v = run_json(&fixture("modern/Cargo.toml"), &[]);
    assert!(v["coverage"]["files_scanned"].as_u64().unwrap() > 0, "{v:#}");
    assert_eq!(v["coverage"]["files_skipped"], 0);
}

#[test]
fn edition_2018_step_previews_the_cleanup_and_hands_over_after_the_bump() {
    // On edition 2015: the step, plus a preview of what it will let you delete (no fix yet).
    let v = run_json(&fixture("walk-2015/Cargo.toml"), &["--fail-on", "off"]);
    let f = findings(&v);
    let rules: Vec<_> = f.iter().map(|(r, _, _)| r.as_str()).collect();
    assert!(rules.contains(&"walk/edition-2018"), "{rules:?}");
    assert_eq!(rules.iter().filter(|r| **r == "walk/extern-crate-2015").count(), 2, "log and libc, not core: {rules:?}");
    assert_eq!(rules.iter().filter(|r| **r == "walk/macro-use-2015").count(), 1, "{rules:?}");
    assert!(!rules.iter().any(|r| *r == "edition/extern-crate" || *r == "edition/macro-use"), "{rules:?}");
    let preview: Vec<_> = v["packages"][0]["findings"].as_array().unwrap().iter().filter(|x| x["rule"].as_str().unwrap().ends_with("-2015")).collect();
    assert!(preview.iter().all(|x| x["fix"].is_null() && x["level"] == "suggest"), "{preview:#?}");

    // After the bump the real rules (with fixes) take over and the preview goes away.
    let dir = copy_fixture("walk-2015");
    let manifest = read(&dir, "Cargo.toml").replace("authors", "edition = \"2018\"\nauthors");
    std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
    let rules: Vec<String> = findings(&run_json(&dir.join("Cargo.toml"), &["--fail-on", "off"])).into_iter().map(|(r, _, _)| r).collect();
    assert!(rules.iter().any(|r| r == "edition/extern-crate") && rules.iter().any(|r| r == "edition/macro-use"), "{rules:?}");
    assert!(!rules.iter().any(|r| r.ends_with("-2015") || r == "walk/edition-2018"), "{rules:?}");
}

#[test]
fn project_rules_name_symbols_arguments_and_attribute_values_and_cascade() {
    let v = run_json(&fixture("project-rules/Cargo.toml"), &[]);
    let found: Vec<(String, String, u64, String)> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["rule"] != "edition/2024")
        .map(|f| {
            let s = |k: &str| f[k].as_str().unwrap().to_owned();
            (s("rule"), s("file"), f["line"].as_u64().unwrap(), s("message"))
        })
        .collect();
    let want = |rule: &str, file: &str, line: u64, message: &str| (rule.into(), file.into(), line, message.into());
    assert_eq!(
        found,
        [
            // legacy/.squint redefines the id below it; vendored/ is `root = true`.
            want("shop/fetch", "src/legacy/mod.rs", 4, "Legacy code: migrate off `Backend::fetch` by Q3."),
            // Only the `Relaxed` store: not `SeqCst`, not a variable that can't be judged by name.
            want("shop/seqcst", "src/lib.rs", 11, "`READY` is read across threads: store it with `SeqCst`."),
            // Not `Cache::fetch` in cache.rs, which never names the trait.
            want("shop/fetch", "src/lib.rs", 15, "`Backend::fetch` blocks; use `fetch_async`."),
            want("shop/camel", "src/lib.rs", 18, "API types are camelCase."),
            // The crate's .squint replaces the built-in rule of the same id.
            want("rusty/trim_left", "src/lib.rs", 25, "Shop style: `trim_start`."),
        ]
    );
    let fixes: Vec<(String, String)> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["fix"]["edits"].get(0).map(|e| (e["old"].as_str().unwrap().to_owned(), e["new"].as_str().unwrap().to_owned())))
        .collect();
    for edit in [("Relaxed", "SeqCst"), ("fetch", "fetch_async"), ("\"snake_case\"", "\"camelCase\"")] {
        assert!(fixes.contains(&(edit.0.into(), edit.1.into())), "missing fix {edit:?} in {fixes:?}");
    }
}

#[test]
fn bad_project_rules_are_rejected_with_a_reason() {
    for (rule, reason) in [
        ("kind = \"symbol\"", "symbol rules need `symbol`"),
        ("kind = \"symbol\"\nsymbol = \"fetch\"", "needs a crate and an item"),
        ("kind = \"symbol\"\nsymbol = \"a::b\"\nargument = 1", "`argument` needs `values` or `prefer`"),
        ("kind = \"method\"\nnames = [\"x\"]\nargument = 1\nprefer = \"a::B\"", "needs kind = \"symbol\""),
        ("kind = \"attribute\"\nargument = \"k\"\nprefer = \"v\"", "with `names` or `paths`"),
    ] {
        let text = format!("[[rule]]\nid = \"t/x\"\ncategory = \"idiom\"\nmessage = \"m\"\n{rule}\n");
        let err = cargo_squint::rules::parse("test.toml", &text).unwrap_err();
        assert!(format!("{err:#}").contains(reason), "{rule}: {err:#}");
    }
}

#[test]
fn old_syntax_is_patched_so_the_file_is_still_scanned() {
    let v = run_json(&fixture("old-syntax/Cargo.toml"), &["--fail-on", "off"]);
    let c = &v["coverage"];
    assert_eq!(c["files_skipped"], 0, "{c:#}");
    assert_eq!(c["files_repaired"], 2, "{c:#}");
    assert!(c["repaired"].as_array().unwrap().iter().any(|f| f == "src/lib.rs") && c["repaired"].as_array().unwrap().iter().any(|f| f == "src/ancient.rs"), "{c:#}");
    // Rules still fire in the patched file, at the original positions, with no autofix.
    let found: Vec<_> = v["packages"][0]["findings"].as_array().unwrap().iter().filter(|f| f["file"] == "src/lib.rs").collect();
    let rule = |name: &str| found.iter().find(|f| f["rule"] == name).unwrap_or_else(|| panic!("missing {name}: {found:#?}"));
    let src = read(&fixture("old-syntax"), "src/lib.rs");
    let line_of = |needle: &str| src.lines().position(|l| l.contains(needle)).unwrap() as u64 + 1;
    let len_zero = rule("walk/len-zero");
    assert_eq!((len_zero["line"].as_u64(), len_zero["column"].as_u64()), (Some(line_of("v.len() == 0")), Some(7)), "{len_zero:#}");
    assert_eq!(len_zero["snippet"], "v.len() == 0");
    assert_eq!(rule("std/try-macro")["line"].as_u64(), Some(line_of("try!(Some(x))")));
    let ancient = read(&fixture("old-syntax"), "src/ancient.rs");
    let want = ancient.lines().position(|l| l.contains("v.len() == 0")).unwrap() as u64 + 1;
    let hit = v["packages"][0]["findings"].as_array().unwrap().iter().find(|f| f["file"] == "src/ancient.rs" && f["rule"] == "walk/len-zero");
    assert_eq!(hit.map(|f| f["line"].as_u64()), Some(Some(want)), "pre-1.0 file is scanned too");
    assert!(found.iter().all(|f| f["fix"].is_null()), "repaired files get no autofix: {found:#?}");
    // The human view says so too.
    let out = modernize(&fixture("old-syntax"), &["--format", "plans", "--fail-on", "off"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("2 of them only after patching old syntax"), "{text}");
    // And --dangerous leaves the file alone.
    let dir = copy_fixture("old-syntax");
    let before = read(&dir, "src/lib.rs");
    modernize(&dir, &["--dangerous", "--allow-no-vcs", "--no-verify"]);
    assert_eq!(read(&dir, "src/lib.rs"), before);
}

#[test]
fn json_command_has_exact_edit_positions_and_says_how_types_were_checked() {
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-squint"))
        .args(["squint", "json", "--no-typed", "--manifest-path"])
        .arg(fixture("project-rules/Cargo.toml"))
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["typed"], "off");
    let seqcst = v["packages"][0]["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "shop/seqcst").unwrap();
    let edit = &seqcst["fix"]["edits"][0];
    assert_eq!((edit["old"].as_str(), edit["new"].as_str()), (Some("Relaxed"), Some("SeqCst")));
    let text = read(&fixture("project-rules"), "src/lib.rs");
    let (start, end) = (edit["start_byte"].as_u64().unwrap() as usize, edit["end_byte"].as_u64().unwrap() as usize);
    assert_eq!(&text[start..end], "Relaxed", "byte offsets point at the old text");
    assert_eq!(edit["start"]["line"], seqcst["line"]);
    let line = text.lines().nth(edit["start"]["line"].as_u64().unwrap() as usize - 1).unwrap();
    let col = edit["start"]["column"].as_u64().unwrap() as usize - 1;
    assert!(line.chars().skip(col).collect::<String>().starts_with("Relaxed"), "line/column point at the old text");
}

#[test]
fn hook_reports_an_edited_files_findings_and_nothing_else() {
    let hook = |format: &str, event: String| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cargo-squint"))
            .args(["squint", "hook", "--format", format])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(event.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "a hook never fails the agent");
        String::from_utf8(out.stdout).unwrap()
    };
    let lib = fixture("project-rules/src/lib.rs");
    let symposium = |file: &Path| format!(r#"{{"PostToolUse":{{"tool_name":"Edit","tool_input":{{"file_path":{:?}}},"cwd":"/"}}}}"#, file);

    let out: Value = serde_json::from_str(&hook("symposium", symposium(&lib))).unwrap();
    let context = out["PostToolUse"]["additionalContext"].as_str().unwrap();
    assert!(context.contains("shop/seqcst") && context.contains("`Relaxed` → `SeqCst`"), "{context}");

    let claude = format!(r#"{{"hook_event_name":"PostToolUse","tool_name":"Write","tool_input":{{"file_path":{:?}}}}}"#, lib);
    let out: Value = serde_json::from_str(&hook("claude", claude)).unwrap();
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PostToolUse");
    assert!(out["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("shop/fetch"));

    // Not Rust, or a clean file: say nothing.
    assert_eq!(hook("symposium", symposium(&fixture("project-rules/Cargo.toml"))), "");
    assert_eq!(hook("symposium", symposium(&fixture("project-rules/src/store.rs"))), "");
    // Garbage in: still nothing, still exit 0.
    assert_eq!(hook("symposium", "not json".into()), "");
}

#[test]
fn msrv_comes_from_squint_then_clippy_then_cargo_toml() {
    let v = run_json(&fixture("msrv-sources/Cargo.toml"), &[]);
    let pkg = &v["packages"][0];
    // clippy.toml's msrv (1.70) wins over Cargo.toml's rust-version (1.80), as for Clippy.
    assert_eq!(pkg["msrv"], "1.70, from clippy.toml");
    let finding = |file: &str| {
        pkg["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "rusty/io-error-other" && f["file"] == file).unwrap().clone()
    };
    let old = finding("src/lib.rs");
    let note = old["note"].as_str().unwrap();
    assert!(note.contains("1.74") && note.contains("1.70, from clippy.toml"), "{note}");
    assert_eq!(old["fix"]["dangerous"], true, "a fix needing a newer Rust than the MSRV is dangerous");
    // src/fresh/.squint sets msrv = "1.80": that folder can take the fix as is.
    let fresh = finding("src/fresh/mod.rs");
    assert!(fresh["note"].is_null(), "{fresh}");
    assert_eq!(fresh["fix"]["dangerous"], false);
}

#[test]
fn a_bad_msrv_in_squint_is_an_error() {
    let dir = copy_fixture("msrv-sources");
    std::fs::write(dir.join("src/fresh/.squint"), "msrv = \"soon\"\n").unwrap();
    let out = modernize(&dir, &["--format", "json"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(".squint") && err.contains("isn't a Rust version"), "{err}");
}

#[test]
fn changed_since_keeps_new_lines_and_github_formats_point_at_them() {
    let repo = std::env::temp_dir().join(format!("cargo-squint-changed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&repo);
    let krate = repo.join("crates/demo");
    std::fs::create_dir_all(krate.join("src")).unwrap();
    std::fs::write(krate.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    let old = "pub fn old(s: &str) -> &str {\n    s.trim_left()\n}\n";
    std::fs::write(krate.join("src/lib.rs"), old).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(&repo).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "base"]);
    git(&["checkout", "-qb", "feature"]);
    let new = "\npub fn new(v: Option<u32>) -> u32 {\n    match v {\n        Some(x) => x,\n        None => 0,\n    }\n}\n\npub fn trimmed(s: &str) -> &str {\n    s.trim_left()\n}\n";
    std::fs::write(krate.join("src/lib.rs"), format!("{old}{new}")).unwrap();
    let squint = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cargo-squint"))
            .arg("squint")
            .arg("--manifest-path")
            .arg(krate.join("Cargo.toml"))
            .args(["--no-typed", "--changed-since", "main"])
            .args(extra)
            .output()
            .unwrap()
    };

    // The deprecated call on line 2 predates the branch: only the new lines are reported,
    // and they decide `--fail-on`.
    let v: Value = serde_json::from_slice(&squint(&["--format", "json"]).stdout).unwrap();
    let lines: Vec<(String, u64)> = v["packages"][0]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["rule"].as_str().unwrap().to_owned(), f["line"].as_u64().unwrap()))
        .collect();
    assert_eq!(lines, [("walk/match-unwrap-or".to_owned(), 6), ("rusty/trim_left".to_owned(), 13)]);
    assert_eq!(squint(&["--fail-on", "warn"]).status.code(), Some(2));

    // Review comments: paths from the repository root, suggestions over whole lines.
    let out = squint(&["--format", "github-review"]);
    let review: Value = serde_json::from_slice(&out.stdout).unwrap();
    let comments = review["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 2, "{review:#}");
    assert!(comments.iter().all(|c| c["path"] == "crates/demo/src/lib.rs"));
    assert_eq!((comments[0]["start_line"].as_u64(), comments[0]["line"].as_u64()), (Some(6), Some(9)));
    assert!(comments[0]["body"].as_str().unwrap().ends_with("```suggestion\n    v.unwrap_or(0)\n```"), "{review:#}");
    assert_eq!(comments[1]["line"], 13);
    assert!(comments[1]["body"].as_str().unwrap().contains("s.trim_start()"));

    let out = squint(&["--format", "github"]);
    let annotations = String::from_utf8(out.stdout).unwrap();
    assert!(annotations.lines().any(|l| l.starts_with("::warning file=crates/demo/src/lib.rs,line=13,")), "{annotations}");
    assert_eq!(annotations.lines().count(), 2, "{annotations}");

    // Review comments only land on diff lines, so the review needs a ref.
    let out = Command::new(env!("CARGO_BIN_EXE_cargo-squint"))
        .args(["squint", "--no-typed", "--format", "github-review", "--manifest-path"])
        .arg(krate.join("Cargo.toml"))
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("--changed-since"));
    let _ = std::fs::remove_dir_all(&repo);
}
