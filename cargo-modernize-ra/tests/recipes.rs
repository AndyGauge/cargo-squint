//! Every recipe on the documentation site is a test: its files are written to a fresh
//! crate, scanned, and the findings must be exactly what its `# findings` block says.
//!
//! Recipe conventions (`site/content/recipes/*.md`):
//!
//! - a fenced block whose first line names a file creates it, label line included (it's
//!   a comment, so line numbers match what readers see): `# .modernize`,
//!   `# src/legacy/.modernize`, `# team-rules.toml`, `# Cargo.toml` (else a default
//!   manifest for package `shop`, edition 2024), `// src/lib.rs`;
//! - `# .modernize (rejected)` must fail to load, with the next `# error` block's text
//!   in the message;
//! - a ```text block starting `# findings` runs the scan, with optional flags after
//!   `with`: `--typed`, `--rules FILE`, `--min-level LEVEL`. Each line is
//!   `FILE:LINE LEVEL RULE`, optionally followed by `  OLD → NEW` (the first edit of the
//!   fix); `(none)` means no findings. Blocks without a first-line marker are prose.

use cargo_modernize::resolve::Resolver as _;
use cargo_modernize::{config, ecosystem, project, resolve, rules, scan};
use cargo_modernize_ra::{Options, RaResolver};
use std::path::{Path, PathBuf};

const MANIFEST: &str = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[workspace]\n";

struct Block {
    lang: String,
    lines: Vec<String>,
}

fn blocks(markdown: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut current: Option<Block> = None;
    for line in markdown.lines() {
        match (&mut current, line.trim_start().strip_prefix("```")) {
            (None, Some(lang)) => current = Some(Block { lang: lang.trim().to_owned(), lines: Vec::new() }),
            (Some(_), Some(_)) => out.push(current.take().unwrap()),
            (Some(b), None) => b.lines.push(line.to_owned()),
            (None, None) => {}
        }
    }
    out
}

/// The file a block creates, from its first line.
fn file_of(block: &Block) -> Option<String> {
    let first = block.lines.first()?.trim();
    let name = first.strip_prefix("# ").or_else(|| first.strip_prefix("// "))?;
    let name = name.trim_end_matches(" (rejected)");
    let is_file = name.ends_with(".modernize") || name.ends_with(".toml") || name.ends_with(".rs");
    (is_file && !name.contains(' ')).then(|| name.to_owned())
}

struct Run {
    typed: bool,
    rules: Vec<String>,
    min_level: rules::Level,
}

fn parse_flags(header: &str) -> Run {
    let mut run = Run { typed: false, rules: Vec::new(), min_level: rules::Level::Suggest };
    let mut words = header.split_whitespace().skip_while(|w| *w != "with").skip(1);
    while let Some(w) = words.next() {
        match w {
            "--typed" => run.typed = true,
            "--rules" => run.rules.push(words.next().expect("--rules FILE").to_owned()),
            "--min-level" => {
                run.min_level = serde_json::from_value(serde_json::json!(words.next().expect("--min-level LEVEL"))).unwrap()
            }
            other => panic!("unknown flag {other} in `{header}`"),
        }
    }
    run
}

fn level_name(level: rules::Level) -> String {
    serde_json::to_value(level).unwrap().as_str().unwrap().to_owned()
}

/// Scan the crate at `dir` as `cargo modernize` would, one line per finding.
fn scan(dir: &Path, run: &Run, typed: &mut Option<RaResolver>) -> anyhow::Result<Vec<String>> {
    let ws = project::load(Some(&dir.join("Cargo.toml")))?;
    let mut rules = rules::builtin()?;
    for file in &run.rules {
        rules::merge(&mut rules, rules::load_file(&dir.join(file))?);
    }
    let (config, scoped) = config::Config::discover(&ws.root)?;
    rules.extend(scoped);
    let eco = ecosystem::load(None)?;
    let rustc = project::rustc_version();
    let cx = scan::Context {
        ws_root: &ws.root,
        rules: &rules,
        config: &config,
        rustc: rustc.as_ref(),
        ecosystem: &eco,
        lock: &ws.lock,
        typed: run.typed,
    };
    let mut reports = ws.packages.iter().map(|p| scan::analyze(p, &cx)).collect::<anyhow::Result<Vec<_>>>()?;
    for r in &mut reports {
        r.findings.retain(|f| f.level >= run.min_level);
    }
    if run.typed {
        if typed.is_none() {
            *typed = Some(RaResolver::load(dir, &Options::default())?);
        }
        let queries = resolve::queries(&reports, &ws.root);
        let answers = typed.as_ref().unwrap().resolve(&queries);
        resolve::apply(&mut reports, answers);
    }
    let mut lines: Vec<String> = reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| !f.unconfirmed)
        .map(|f| {
            let mut line = format!("{}:{} {} {}", f.file.display(), f.line, level_name(f.level), f.rule.id);
            if let Some(edit) = f.fix.as_ref().and_then(|fix| fix.edits.first()) {
                line += &format!("  {} → {}", edit.old, edit.new);
            }
            line
        })
        .collect();
    lines.sort();
    Ok(lines)
}

fn check_recipe(path: &Path) -> Result<usize, String> {
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    let markdown = std::fs::read_to_string(path).unwrap();
    let blocks = blocks(&markdown);
    let dir = std::env::temp_dir().join(format!("modernize-recipe-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Cargo.toml"), MANIFEST).unwrap();
    let mut rejected = false;
    for b in &blocks {
        if let Some(file) = file_of(b) {
            let target = dir.join(&file);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            // The label line stays in the file (it's a comment), so line numbers match what
            // readers see.
            std::fs::write(&target, b.lines.join("\n") + "\n").unwrap();
            rejected |= b.lines[0].ends_with("(rejected)");
        }
    }
    // Every crate needs a root.
    if !dir.join("src/lib.rs").exists() && !dir.join("src/main.rs").exists() {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "").unwrap();
    }

    let mut typed = None;
    let mut checked = 0;
    let mut errors = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        let header = b.lines.first().map(|l| l.trim().to_owned()).unwrap_or_default();
        if b.lang == "text" && header == "# error" {
            let want = b.lines[1..].join("\n");
            let run = Run { typed: false, rules: Vec::new(), min_level: rules::Level::Suggest };
            match scan(&dir, &run, &mut typed) {
                Ok(_) => errors.push(format!("block {i}: expected an error containing {want:?}, but it loaded")),
                Err(e) if format!("{e:#}").contains(want.trim()) => checked += 1,
                Err(e) => errors.push(format!("block {i}: expected an error containing {want:?}, got: {e:#}")),
            }
        } else if b.lang == "text" && header.starts_with("# findings") {
            assert!(!rejected, "{name}: a recipe with a rejected file can't have findings");
            let run = parse_flags(&header);
            let mut want: Vec<String> = b.lines[1..]
                .iter()
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty() && l != "(none)")
                .map(|l| {
                    // Normalize spacing: `FILE:LINE LEVEL RULE  OLD → NEW`.
                    let (head, fix) = l.split_once("  ").map_or((l.as_str(), None), |(h, f)| (h, Some(f.trim())));
                    let head = head.split_whitespace().collect::<Vec<_>>().join(" ");
                    match fix {
                        Some(fix) => format!("{head}  {fix}"),
                        None => head,
                    }
                })
                .collect();
            want.sort();
            match scan(&dir, &run, &mut typed) {
                Ok(got) if got == want => checked += 1,
                Ok(got) => errors.push(format!(
                    "block {i} (`{header}`):\n    expected:\n      {}\n    got:\n      {}",
                    want.join("\n      "),
                    got.join("\n      ")
                )),
                Err(e) => errors.push(format!("block {i} (`{header}`): {e:#}")),
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    if errors.is_empty() { Ok(checked) } else { Err(format!("{name}:\n  {}", errors.join("\n  "))) }
}

fn recipes() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../site/content/recipes");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "md") && p.file_name().is_some_and(|n| n != "_index.md"))
        .collect();
    files.sort();
    files
}

#[test]
fn every_recipe_does_what_it_says() {
    let files = recipes();
    assert!(!files.is_empty(), "no recipes found");
    let mut failures = Vec::new();
    let mut untested = Vec::new();
    for file in &files {
        match check_recipe(file) {
            Ok(0) => untested.push(file.file_name().unwrap().to_string_lossy().into_owned()),
            Ok(_) => {}
            Err(e) => failures.push(e),
        }
    }
    assert!(failures.is_empty(), "{} recipe(s) failed:\n\n{}", failures.len(), failures.join("\n\n"));
    // Recipes about CI setup or flags can be prose and YAML only; list them so a recipe
    // that silently lost its findings block shows up.
    println!("recipes without a checked block: {untested:?}");
}
