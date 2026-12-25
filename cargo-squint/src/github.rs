//! CI output for GitHub: `--changed-since` (only lines a branch changed), workflow-command
//! annotations (`--format github`) and a pull request review with suggestion blocks
//! (`--format github-review`, for `gh api …/pulls/N/reviews --input -`).

use crate::fix::hunk;
use crate::rules::Level;
use crate::scan::{Finding, PackageReport};
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Lines changed since the merge base with a git ref, by absolute path.
pub struct Changes {
    /// The repository root: GitHub wants paths relative to it.
    pub repo: PathBuf,
    files: HashMap<PathBuf, FileChanges>,
}

#[derive(Default)]
struct FileChanges {
    /// Added or modified lines (new side).
    changed: BTreeSet<usize>,
    /// Hunks with their context lines: where GitHub accepts review comments.
    hunks: Vec<RangeInclusive<usize>>,
}

impl Changes {
    /// `git diff --merge-base REV`: what the branch (and the working tree) changed since it
    /// left REV, with the 3 lines of context GitHub shows.
    pub fn since(ws_root: &Path, rev: &str) -> Result<Changes> {
        let git = |args: &[&str]| -> Result<String> {
            let out = Command::new("git").arg("-C").arg(ws_root).args(args).output().context("running git")?;
            if !out.status.success() {
                bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
            }
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let repo = repo_root(ws_root).context("--changed-since needs a git repository")?;
        let diff = git(&["-c", "core.quotePath=false", "diff", "--merge-base", rev, "--no-color", "--no-ext-diff", "-U3", "--"])
            .with_context(|| format!("--changed-since {rev}: is the ref fetched? (actions/checkout needs `fetch-depth: 0`)"))?;
        Ok(Changes { files: parse_diff(&repo, &diff), repo })
    }

    fn file(&self, ws_root: &Path, f: &Finding) -> Option<&FileChanges> {
        let path = ws_root.join(&f.file);
        self.files.get(&path).or_else(|| self.files.get(&path.canonicalize().ok()?))
    }

    /// Does the finding's span touch a changed line?
    pub fn touches(&self, ws_root: &Path, f: &Finding) -> bool {
        self.file(ws_root, f).is_some_and(|c| c.changed.range(f.line..=f.end_line.max(f.line)).next().is_some())
    }

    /// The finding's path relative to the repository root.
    fn rel(&self, ws_root: &Path, f: &Finding) -> String {
        let path = ws_root.join(&f.file);
        let path = path.canonicalize().unwrap_or(path);
        path.strip_prefix(&self.repo).unwrap_or(&path).display().to_string()
    }
}

/// The git repository around `dir`, if any.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let out = Command::new("git").arg("-C").arg(dir).args(["rev-parse", "--show-toplevel"]).output().ok()?;
    out.status.success().then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

fn parse_diff(repo: &Path, diff: &str) -> HashMap<PathBuf, FileChanges> {
    let mut files: HashMap<PathBuf, FileChanges> = HashMap::new();
    let mut current: Option<PathBuf> = None;
    let mut line = 0;
    for l in diff.lines() {
        if let Some(path) = l.strip_prefix("+++ ") {
            current = path.strip_prefix("b/").map(|p| repo.join(p));
        } else if l.starts_with("--- ") || l.starts_with("diff ") || l.starts_with("index ") {
            continue;
        } else if let Some(header) = l.strip_prefix("@@ ") {
            // `@@ -a,b +c,d @@`: the new side starts at c and runs d lines (1 if omitted).
            let new = header.split(' ').find_map(|s| s.strip_prefix('+')).unwrap_or("0");
            let (start, len) = new.split_once(',').unwrap_or((new, "1"));
            let (start, len) = (start.parse().unwrap_or(0), len.parse::<usize>().unwrap_or(0));
            line = start;
            if let Some(path) = &current
                && len > 0
            {
                files.entry(path.clone()).or_default().hunks.push(start..=start + len - 1);
            }
        } else if let Some(path) = &current {
            match l.as_bytes().first() {
                Some(b'+') => {
                    files.entry(path.clone()).or_default().changed.insert(line);
                    line += 1;
                }
                Some(b' ') => line += 1,
                _ => {}
            }
        }
    }
    files
}

/// Workflow commands (`::warning file=…,line=…::message`): annotations on the pull
/// request's changed files and the run's summary. Needs no token, so it works for forks.
pub fn annotations(reports: &[PackageReport], ws_root: &Path) {
    let repo = repo_root(ws_root).unwrap_or_else(|| ws_root.to_path_buf());
    let repo = repo.canonicalize().unwrap_or(repo);
    for f in reports.iter().flat_map(|r| &r.findings) {
        let path = ws_root.join(&f.file);
        let path = path.canonicalize().unwrap_or(path);
        let file = path.strip_prefix(&repo).unwrap_or(&path).display().to_string();
        let command = match f.level {
            Level::Deny => "error",
            Level::Warn => "warning",
            Level::Suggest | Level::Off => "notice",
        };
        let mut text = f.rule.message.clone();
        for x in [&f.detail, &f.note].into_iter().flatten() {
            text.push_str(&format!("\n{x}"));
        }
        match &f.fix {
            Some(fix) if fix.dangerous => text.push_str("\nrewrite: `cargo squint --dangerous` (may change behavior or not compile)"),
            Some(_) => text.push_str("\nrewrite: `cargo squint --fix`"),
            None => {
                if let Some(s) = &f.rule.suggestion {
                    text.push_str(&format!("\nhelp: {s}"));
                }
            }
        }
        let mut props = vec![format!("file={}", property(&file)), format!("line={}", f.line)];
        if f.end_line > f.line {
            props.push(format!("endLine={}", f.end_line));
        } else {
            // Columns only mean something on one line.
            props.push(format!("col={}", f.column));
            if f.end_column > f.column {
                props.push(format!("endColumn={}", f.end_column));
            }
        }
        props.push(format!("title={}", property(&format!("cargo squint: {}", f.rule.id))));
        println!("::{command} {}::{}", props.join(","), data(&text));
    }
}

fn data(s: &str) -> String {
    s.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A")
}

fn property(s: &str) -> String {
    data(s).replace(':', "%3A").replace(',', "%2C")
}

/// A pull request review (`POST /repos/{owner}/{repo}/pulls/{n}/reviews`): one comment per
/// finding, with a ```suggestion block when its rewrite fits inside the diff's hunks.
pub fn review(reports: &[PackageReport], ws_root: &Path, changes: &Changes) {
    let mut texts: HashMap<PathBuf, String> = HashMap::new();
    let mut comments = Vec::new();
    let mut suggested = 0;
    for f in reports.iter().flat_map(|r| &r.findings) {
        let Some(file) = changes.file(ws_root, f) else { continue };
        let path = changes.rel(ws_root, f);
        let commentable = |l: usize| file.hunks.iter().any(|h| h.contains(&l));
        let mut body = heading(f);
        // A single-file fix whose lines are all in the diff becomes a suggestion; anything
        // else is shown as a diff under a comment on the finding.
        let rewrite = f.fix.as_ref().map(|fix| {
            let edits: Vec<_> = fix.edits.iter().collect();
            let text = texts.entry(edits[0].path.clone()).or_insert_with(|| std::fs::read_to_string(&edits[0].path).unwrap_or_default());
            let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok().is_some_and(|a| b.canonicalize().is_ok_and(|b| a == b));
            let one_file = edits.iter().all(|e| e.path == edits[0].path) && same(&edits[0].path, &ws_root.join(&f.file));
            (fix.dangerous, one_file, hunk(text, &edits))
        });
        if let Some((dangerous, one_file, (first, old, new))) = rewrite {
            let last = first + old.len().max(1) - 1;
            if dangerous {
                body.push_str("\n\n_Dangerous rewrite: it may change behavior or not compile. Check it before committing._");
            }
            if one_file && (first..=last).all(commentable) {
                suggested += 1;
                let new = new.join("\n");
                let fence = fence(&new, "```");
                body.push_str(&format!("\n\n{fence}suggestion\n{new}\n{fence}"));
                let mut c = json!({ "path": path, "line": last, "side": "RIGHT", "body": body });
                if last > first {
                    c["start_line"] = json!(first);
                    c["start_side"] = json!("RIGHT");
                }
                comments.push(c);
                continue;
            }
            let mut diff: Vec<String> = old.iter().map(|l| format!("-{l}")).collect();
            diff.extend(new.iter().map(|l| format!("+{l}")));
            let diff = diff.join("\n");
            let fence = fence(&diff, "```");
            let how = if dangerous { "--dangerous" } else { "--fix" };
            body.push_str(&format!("\n\n`cargo squint {how}` rewrites it:\n\n{fence}diff\n{diff}\n{fence}"));
        }
        // On the last changed line of the finding: `touches` guarantees there is one.
        let span = f.line..=f.end_line.max(f.line);
        let Some(&line) = file.changed.range(span).next_back() else { continue };
        comments.push(json!({ "path": path, "line": line, "side": "RIGHT", "body": body }));
    }
    let summary = match comments.len() {
        0 => "cargo squint: nothing to modernize in the changed lines.".to_owned(),
        n => format!(
            "cargo squint: {n} finding{} in the changed lines{}.",
            if n == 1 { "" } else { "s" },
            if suggested > 0 { format!(", {suggested} with a suggested rewrite") } else { String::new() }
        ),
    };
    let review = json!({ "event": "COMMENT", "body": summary, "comments": comments });
    println!("{}", serde_json::to_string_pretty(&review).unwrap());
}

fn heading(f: &Finding) -> String {
    let level = match f.level {
        Level::Deny => "error",
        Level::Warn => "warning",
        Level::Suggest | Level::Off => "suggestion",
    };
    let rule = match &f.rule.docs {
        Some(d) => format!("[`{}`]({d})", f.rule.id),
        None => format!("`{}`", f.rule.id),
    };
    let mut s = format!("**cargo squint** {level} {rule}: {}", f.rule.message);
    for x in [&f.detail, &f.note].into_iter().flatten() {
        s.push_str(&format!("\n\n{x}"));
    }
    if f.fix.is_none()
        && let Some(help) = &f.rule.suggestion
    {
        s.push_str(&format!("\n\nhelp: {help}"));
    }
    s
}

/// A code fence longer than any run of backticks in `text`.
fn fence(text: &str, min: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(longest.max(min.len() - 1) + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diffs_give_changed_lines_and_hunks() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,5 @@\n fn a() {\n-    old();\n+    new();\n+    more();\n }\n \n@@ -20 +21,0 @@\n-gone\n";
        let files = parse_diff(Path::new("/r"), diff);
        let a = &files[Path::new("/r/src/a.rs")];
        assert_eq!(a.changed.iter().copied().collect::<Vec<_>>(), [2, 3]);
        assert_eq!(a.hunks, vec![1..=5]);
    }

    #[test]
    fn fences_outgrow_backticks_inside() {
        assert_eq!(fence("let x = 1;", "```"), "```");
        assert_eq!(fence("/// ```\n/// x\n/// ```", "```"), "````");
    }

    #[test]
    fn workflow_command_values_are_escaped() {
        assert_eq!(data("50%\nnext"), "50%25%0Anext");
        assert_eq!(property("a:b,c"), "a%3Ab%2Cc");
    }
}
