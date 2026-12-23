//! Commands for agents: `cargo squint daemon` (keep rust-analyzer warm without an editor)
//! and `cargo squint hook` (report an edited file's findings back to the agent).

use crate::{config, ecosystem, project, remote, resolve, rules, scan};
use anyhow::{Context as _, Result};
use rules::Level;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// `cargo squint daemon`: the user's one daemon, serving every workspace it's asked about
/// from one rust-analyzer database. Starts it in the foreground (`cargo-squint-ra
/// --daemon`) unless it's running; either way, the current workspace (if any) is loaded.
/// With `status`, only report what it serves.
pub fn daemon(manifest_path: Option<&Path>, status: bool) -> Result<ExitCode> {
    // Outside a Cargo project the daemon still starts; it loads workspaces as asked.
    let root = project::load(manifest_path).ok().map(|ws| ws.root);
    let socket = remote::daemon_socket_path().map(|p| p.display().to_string()).unwrap_or_default();
    let running = remote::daemon_workspaces();
    if status {
        return Ok(match running {
            Ok(roots) => {
                println!("daemon at {socket}, {} workspace(s) loaded:", roots.len());
                for r in roots {
                    println!("  {}", r.display());
                }
                ExitCode::SUCCESS
            }
            Err(why) => {
                println!("no daemon running: {why}");
                ExitCode::from(1)
            }
        });
    }
    if let Ok(roots) = running {
        match root {
            Some(root) if !roots.contains(&root) => {
                // A probe makes the daemon start loading it.
                remote::probe(&root);
                println!("daemon already running at {socket}; loading {}", root.display());
            }
            _ => println!("daemon already running at {socket} ({} workspace(s) loaded)", roots.len()),
        }
        return Ok(ExitCode::SUCCESS);
    }
    let helper = remote::find_helper().context(
        "the daemon runs cargo-squint-ra: `cargo install --locked --git \
         https://github.com/AndyGauge/cargo-squint cargo-squint-ra` (needs Rust 1.98), or set CARGO_SQUINT_RA",
    )?;
    let mut cmd = std::process::Command::new(&helper);
    cmd.arg("--daemon");
    if let Some(root) = &root {
        cmd.arg(root);
    }
    let status = cmd.status().with_context(|| format!("running {}", helper.display()))?;
    Ok(if status.success() { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

/// `cargo squint hook`: read a PostToolUse event on stdin and, if the tool edited a Rust
/// file, print that file's findings in the hook's output format. Prints nothing for other
/// tools, other files, clean files, or any error (reported on stderr); always exits 0.
pub fn hook(claude: bool, min_level: Level) -> ExitCode {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return ExitCode::SUCCESS;
    }
    match hook_context(&input, claude, min_level) {
        Ok(Some(context)) => {
            let out = if claude {
                json!({ "hookSpecificOutput": { "hookEventName": "PostToolUse", "additionalContext": context } })
            } else {
                json!({ "PostToolUse": { "additionalContext": context } })
            };
            println!("{out}");
        }
        Ok(None) => {}
        Err(e) => eprintln!("cargo squint hook: {e:#}"),
    }
    ExitCode::SUCCESS
}

/// The edited file in a PostToolUse event: Symposium wraps it as `{"PostToolUse": {…}}`;
/// Claude Code sends it bare. Agents name the path differently in `tool_input`.
pub(crate) fn edited_file(event: &Value, claude: bool) -> Option<PathBuf> {
    let event = if claude { event } else { event.get("PostToolUse")? };
    let input = event.get("tool_input")?;
    let path = ["file_path", "filePath", "path"].iter().find_map(|k| input.get(*k)?.as_str())?;
    let path = PathBuf::from(path);
    Some(match event.get("cwd").and_then(Value::as_str) {
        Some(cwd) if path.is_relative() => Path::new(cwd).join(path),
        _ => path,
    })
}

fn hook_context(input: &str, claude: bool, min_level: Level) -> Result<Option<String>> {
    let event: Value = serde_json::from_str(input).context("reading the hook event")?;
    let Some(file) = edited_file(&event, claude) else { return Ok(None) };
    if file.extension().is_none_or(|e| e != "rs") || !file.is_file() {
        return Ok(None);
    }
    let Some(manifest) = file.ancestors().skip(1).map(|d| d.join("Cargo.toml")).find(|m| m.is_file()) else {
        return Ok(None);
    };
    let ws = project::load(Some(&manifest))?;
    let Some(pkg) = ws.packages.iter().filter(|p| file.starts_with(&p.root)).max_by_key(|p| p.root.as_os_str().len()) else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&file)?;
    let mut rules = rules::builtin()?;
    let (config, scoped) = config::Config::discover(&ws.root)?;
    rules.extend(scoped);
    let eco = ecosystem::load(None)?;
    let rustc = project::rustc_version();
    // Types only from an instance that's already warm: a hook has seconds, not a cold start.
    let typed = remote::probe(&ws.root);
    let cx = scan::Context {
        ws_root: &ws.root,
        rules: &rules,
        config: &config,
        rustc: rustc.as_ref(),
        ecosystem: &eco,
        lock: &ws.lock,
        typed,
    };
    let Ok(mut findings) = scan::analyze_source(pkg, &cx, &file, &text) else { return Ok(None) };
    findings.retain(|f| f.level >= min_level);
    if typed {
        let queries = resolve::file_queries(&findings, &ws.root);
        if !queries.is_empty() {
            let resolver = remote::Remote::new(&ws.root, None).with_timeout(std::time::Duration::from_secs(3));
            let answers = resolve::Resolver::resolve(&resolver, &queries);
            resolve::apply_to(&mut findings, answers);
        }
    }
    findings.retain(|f| !f.unconfirmed);
    if findings.is_empty() {
        return Ok(None);
    }
    Ok(Some(summary(&findings, typed)))
}

/// A short, actionable list for the agent's context.
pub(crate) fn summary(findings: &[scan::Finding], typed: bool) -> String {
    const SHOWN: usize = 15;
    let file = findings[0].file.display();
    let mut out = format!(
        "cargo squint: {} finding(s) in {file} after this edit{}:\n",
        findings.len(),
        if typed { " (types checked)" } else { "" }
    );
    for f in findings.iter().take(SHOWN) {
        let level = serde_json::to_value(f.level).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        out += &format!("- {}:{} {level} {}: {}", f.line, f.column, f.rule.id, f.rule.message);
        if let Some(edit) = f.fix.as_ref().and_then(|fix| fix.edits.first()) {
            out += &format!(" Fix: `{}` → `{}`.", edit.old, edit.new);
        }
        out.push('\n');
    }
    if findings.len() > SHOWN {
        out += &format!("- … and {} more\n", findings.len() - SHOWN);
    }
    out += "Mechanical fixes: `cargo squint --fix` (safe) or `--dangerous` (checked with cargo check). Details: `cargo squint json`.";
    out
}
