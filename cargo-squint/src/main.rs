mod agent;
mod config;
mod ecosystem;
mod fix;
mod github;
mod legacy;
mod project;
mod remote;
mod repair;
mod resolve;
mod report;
mod rewrite;
mod rules;
mod scan;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use rules::{Category, Level};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum Cargo {
    Squint(Cli),
}

/// Find code that the ecosystem has moved past, report it like rustc, and rewrite it
/// like rustfmt: crate upgrade plans (e.g. rand → 0.10), crates now covered by std
/// (lazy_static, num_cpus, …), unmaintained dependencies, edition migrations, and
/// newer ways to be Rusty. Configure per folder with `.squint` files.
///
/// `--fix` applies behavior-preserving rewrites. `--dangerous` modernizes everything
/// it can (version bumps, std replacements, API migrations); it then runs `cargo check`
/// and reverts files that no longer compile.
#[derive(clap::Args)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    args: Args,
}

#[derive(Subcommand)]
enum Command {
    /// The report as JSON, for agents and tools: every finding with its fix, each fix edit
    /// with exact positions, and which resolver checked types. Types are checked
    /// automatically when a `cargo squint daemon` or cargo-squint-lsp is already warm
    /// (`--typed` starts one if not; `--no-typed` skips them).
    Json(Args),
    /// Keep rust-analyzer warm for this workspace and serve typed checks to every
    /// `cargo squint` run, editor or not. Runs in the foreground (starts cargo-squint-ra).
    Daemon(DaemonArgs),
    /// A PostToolUse hook for agents: after an edit to a Rust file, print that file's
    /// findings as context for the agent (nothing if it's clean). Reads the hook event on
    /// stdin. Always exits 0, so it never blocks the agent.
    Hook(HookArgs),
}

#[derive(clap::Args)]
struct DaemonArgs {
    /// Path to Cargo.toml
    #[arg(long, value_name = "PATH")]
    manifest_path: Option<PathBuf>,
    /// Say whether a daemon or cargo-squint-lsp is serving this workspace, and exit
    /// (status 0 if one is, 1 if not)
    #[arg(long)]
    status: bool,
}

#[derive(clap::Args)]
struct HookArgs {
    /// The hook's input and output format: Symposium's (for any agent it drives) or
    /// Claude Code's own
    #[arg(long, value_enum, default_value_t = HookFormat::Symposium)]
    format: HookFormat,
    /// Report findings at or above this level
    #[arg(long, value_enum, default_value_t = Level::Warn, value_name = "LEVEL")]
    min_level: Level,
}

#[derive(Clone, Copy, ValueEnum)]
enum HookFormat {
    Symposium,
    Claude,
}

#[derive(clap::Args)]
struct Args {
    /// Path to Cargo.toml
    #[arg(long, value_name = "PATH")]
    manifest_path: Option<PathBuf>,
    /// Only analyze these workspace packages
    #[arg(short, long, value_name = "SPEC")]
    package: Vec<String>,
    #[arg(long, value_enum, default_value_t = Format::Human)]
    format: Format,
    /// Rewrite files with the safe (behavior-preserving) fixes
    #[arg(long)]
    fix: bool,
    /// Rewrite everything that can be modernized, including fixes that may change
    /// behavior or break the build (implies --fix)
    #[arg(long)]
    dangerous: bool,
    /// Show the rewrites as a diff instead of writing them (exit 1 if there are any).
    /// Previews one pass; a real run repeats until nothing more applies
    #[arg(long)]
    diff: bool,
    /// Rewrite even with uncommitted changes
    #[arg(long)]
    allow_dirty: bool,
    /// Rewrite outside a git repository
    #[arg(long)]
    allow_no_vcs: bool,
    /// Don't `cargo check` after rewriting (and don't revert broken files)
    #[arg(long)]
    no_verify: bool,
    /// Don't run rustfmt on rewritten files
    #[arg(long)]
    no_format: bool,
    /// Ecosystem data file from `modernize-ecosystem` (default: the built-in snapshot)
    #[arg(long, value_name = "FILE", env = "CARGO_SQUINT_ECOSYSTEM")]
    ecosystem: Option<PathBuf>,
    /// Extra rule pack files ([[rule]] tables)
    #[arg(long = "rules", value_name = "FILE")]
    extra_rules: Vec<PathBuf>,
    /// Don't load the built-in rule packs
    #[arg(long)]
    no_builtin_rules: bool,
    /// Only report these categories
    #[arg(long, value_enum)]
    category: Vec<Category>,
    /// Only report plans/rules whose name or id contains TEXT (e.g. "rand")
    #[arg(long, value_name = "TEXT")]
    only: Option<String>,
    /// Hide findings below this level (`warn` hides opinions)
    #[arg(long, value_enum, default_value_t = Level::Suggest, value_name = "LEVEL")]
    min_level: Level,
    /// Only report findings on lines changed since the merge base with REF (a branch,
    /// tag or commit), uncommitted changes included. Narrows `--fail-on` and fixes too
    #[arg(long, value_name = "REF")]
    changed_since: Option<String>,
    /// Exit with status 2 if any finding is at or above this level (CI: `--fail-on warn`)
    #[arg(long, value_enum, default_value_t = Level::Deny, value_name = "LEVEL")]
    fail_on: Level,
    /// Check method and symbol rules against real types: asks a running `cargo squint
    /// daemon` or cargo-squint-lsp for this workspace, else starts cargo-squint-ra
    /// (`cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint-ra`, which needs Rust 1.98)
    #[arg(long)]
    typed: bool,
    /// Never check types, even when a daemon or language server is warm (`json` uses one
    /// automatically)
    #[arg(long, conflicts_with = "typed")]
    no_typed: bool,
    /// Print the rule database and exit
    #[arg(long)]
    list_rules: bool,
    /// Explain a rule, with real-world before/after examples
    #[arg(long, value_name = "RULE")]
    explain: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    /// rustc-style diagnostics
    Human,
    /// Grouped by upgrade plan and category
    Plans,
    Json,
    /// GitHub Actions annotations (workflow commands)
    Github,
    /// A pull request review with suggestion blocks, for
    /// `gh api repos/OWNER/REPO/pulls/N/reviews --input -` (needs --changed-since)
    GithubReview,
}

fn main() -> ExitCode {
    let Cargo::Squint(cli) = Cargo::parse();
    let result = match cli.command {
        None => run(cli.args, false),
        Some(Command::Json(mut args)) => {
            args.format = Format::Json;
            run(args, true)
        }
        Some(Command::Daemon(d)) => agent::daemon(d.manifest_path.as_deref(), d.status),
        Some(Command::Hook(h)) => Ok(agent::hook(matches!(h.format, HookFormat::Claude), h.min_level)),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(101)
        }
    }
}

/// The report (and fixes). With `auto_typed`, a warm daemon or language server checks
/// types without being asked (what `cargo squint json` does).
fn run(args: Args, auto_typed: bool) -> Result<ExitCode> {
    let mut rules = if args.no_builtin_rules { Vec::new() } else { rules::builtin()? };
    for path in &args.extra_rules {
        rules::merge(&mut rules, rules::load_file(path)?);
    }
    if let Some(id) = &args.explain {
        return Ok(match rules.iter().find(|r| r.id == *id) {
            Some(r) => {
                report::explain(r);
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("error: no rule `{id}` (see --list-rules)");
                ExitCode::from(101)
            }
        });
    }
    if args.list_rules && args.manifest_path.is_none() {
        report::list_rules(&rules);
        return Ok(ExitCode::SUCCESS);
    }

    let ws = project::load(args.manifest_path.as_deref())?;
    let unanalyzed: Vec<String> =
        scan::unanalyzed_crates(&ws.packages, &ws.excluded).iter().map(|p| p.strip_prefix(&ws.root).unwrap_or(p).display().to_string()).collect();
    if !unanalyzed.is_empty() {
        let shown: Vec<_> = unanalyzed.iter().take(5).cloned().collect();
        eprintln!(
            "warning: {} nested crate(s) are not workspace members and were not analyzed: {}{}\n  add them to `[workspace] members`, or run `cargo squint --manifest-path <crate>/Cargo.toml` on each",
            unanalyzed.len(),
            shown.join(", "),
            if unanalyzed.len() > shown.len() { ", …" } else { "" }
        );
    }
    let (config, scoped) = config::Config::discover(&ws.root)?;
    rules.extend(scoped);
    if args.list_rules {
        report::list_rules(&rules);
        return Ok(ExitCode::SUCCESS);
    }
    rules.retain(|r| args.category.is_empty() || args.category.contains(&r.category));
    if let Some(text) = &args.only {
        rules.retain(|r| r.id.contains(text.as_str()) || r.plan.as_deref().is_some_and(|p| p.contains(text.as_str())));
    }

    let changes = match &args.changed_since {
        Some(rev) => Some(github::Changes::since(&ws.root, rev)?),
        None if matches!(args.format, Format::GithubReview) => {
            anyhow::bail!("--format github-review needs --changed-since REF: GitHub only takes review comments on lines in the diff")
        }
        None => None,
    };
    let rustc = project::rustc_version();
    let eco = ecosystem::load(args.ecosystem.as_deref())?;
    let typed = if args.typed {
        Some(remote::Remote::new(&ws.root, remote::find_helper()))
    } else if auto_typed && !args.no_typed && remote::probe(&ws.root) {
        // Only borrow an instance that's already warm: never wait for a cold one.
        Some(remote::Remote::new(&ws.root, None))
    } else {
        None
    };
    if typed.as_ref().is_some_and(|r| !r.available()) {
        anyhow::bail!(
            "--typed needs a running cargo-squint-lsp for this workspace, or cargo-squint-ra \
             (`cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint-ra`; \
             needs Rust 1.98, or set CARGO_SQUINT_RA)"
        );
    }
    let analyze = |ws: &project::Workspace| -> Result<Vec<scan::PackageReport>> {
        let cx = scan::Context {
            ws_root: &ws.root,
            rules: &rules,
            config: &config,
            rustc: rustc.as_ref(),
            ecosystem: &eco,
            lock: &ws.lock,
            typed: typed.is_some(),
        };
        let mut reports = ws
            .packages
            .iter()
            .filter(|p| args.package.is_empty() || args.package.contains(&p.name))
            .map(|p| scan::analyze(p, &cx))
            .collect::<Result<Vec<_>>>()?;
        for r in &mut reports {
            r.findings.retain(|f| f.level >= args.min_level && changes.as_ref().is_none_or(|c| c.touches(&ws.root, f)));
        }
        if let Some(resolver) = &typed {
            resolve::refine(&mut reports, &ws.root, resolver);
        }
        for r in &mut reports {
            // Unconfirmed findings only exist for a type-aware resolver to confirm.
            r.findings.retain(|f| !f.unconfirmed);
        }
        Ok(reports)
    };

    // Versions may be bumped by fixes, so each pass reloads the workspace.
    let fresh = || -> Result<Vec<scan::PackageReport>> { analyze(&project::load(args.manifest_path.as_deref())?) };

    if args.fix || args.dangerous || args.diff {
        let opts = fix::Options {
            dangerous: args.dangerous,
            diff: args.diff,
            verify: !args.no_verify,
            format: !args.no_format,
            allow_dirty: args.allow_dirty,
            allow_no_vcs: args.allow_no_vcs,
            manifest_path: args.manifest_path.clone(),
            ws_root: ws.root.clone(),
            editions: ws.packages.iter().map(|p| (p.root.clone(), p.edition)).collect(),
        };
        let outcome = fix::run(&opts, fresh)?;
        if args.diff {
            return Ok(if outcome.applied > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS });
        }
        summarize(&outcome, &ws.root);
    }

    let reports = fresh()?;
    if let Some(resolver) = &typed {
        match resolver.via.get() {
            remote::Via::LanguageServer => eprintln!("types checked by a running cargo squint daemon or cargo-squint-lsp"),
            remote::Via::Helper => eprintln!("types checked by cargo-squint-ra"),
            remote::Via::Nothing => {}
        }
    }
    match args.format {
        Format::Plans => report::plans(&reports, rustc.as_ref(), &unanalyzed),
        Format::Human => {
            report::rustc(&reports, &unanalyzed);
            if reports.iter().flat_map(|r| &r.findings).any(|f| f.rule.kind == rules::Kind::Ecosystem) {
                println!("ecosystem data from {}; refresh with `cargo run -p modernize-ecosystem` or pass --ecosystem FILE", eco.generated);
            }
        }
        Format::Json => {
            let typed = match typed.as_ref().map(|r| r.via.get()) {
                Some(remote::Via::LanguageServer) => "shared",
                Some(remote::Via::Helper) => "helper",
                _ => "off",
            };
            report::json(&reports, &unanalyzed, typed)
        }
        Format::Github => github::annotations(&reports, &ws.root),
        Format::GithubReview => github::review(&reports, &ws.root, changes.as_ref().expect("checked above")),
    }
    let failed = reports.iter().flat_map(|r| &r.findings).any(|f| args.fail_on != Level::Off && f.level >= args.fail_on);
    Ok(if failed { ExitCode::from(2) } else { ExitCode::SUCCESS })
}

fn summarize(o: &fix::Outcome, root: &std::path::Path) {
    let rel = |p: &std::path::Path| p.strip_prefix(root).unwrap_or(p).display().to_string();
    eprintln!(
        "  Modernized {} edit(s) across {} file(s){}",
        o.applied,
        o.changed.len() + o.reverted.len(),
        if o.formatted > 0 { format!("; rustfmt'd {}", o.formatted) } else { String::new() }
    );
    if !o.reverted.is_empty() {
        eprintln!("  Reverted {} file(s) whose rewrites didn't compile: {}", o.reverted.len(), o.reverted.iter().map(|p| rel(p)).collect::<Vec<_>>().join(", "));
    }
    match o.verified {
        Some(true) => eprintln!("  Verified: `cargo check` passes"),
        Some(false) => eprintln!("  warning: `cargo check` still fails after reverting"),
        None => {}
    }
    eprintln!();
}
