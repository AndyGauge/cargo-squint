//! Bridge between `cargo-squint` findings and LSP diagnostics.

use serde::{Deserialize, Serialize};
use std::path::Path;
use tower_lsp::lsp_types::{Position, Range, TextEdit};

use cargo_squint::config::Config;
use cargo_squint::ecosystem::{self, Ecosystem};
use cargo_squint::project::{self, Workspace};
use cargo_squint::resolve::{self, Query};
use cargo_squint::rules::{Level, Rule};
use cargo_squint::scan;

/// A finding as sent in a diagnostic's `data`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub message: String,
    pub level: Level,
    pub range: Range,
    pub suggestion: Option<String>, // "new school" replacement text
    /// The fix's edits in this file, at their own ranges (an argument fix replaces only the
    /// variant's name, not the whole argument the diagnostic covers).
    #[serde(default)]
    pub edits: Vec<TextEdit>,
}

/// Wrapper around `cargo-squint`'s scanner, with the workspace when one was found so
/// crate rules see the real dependency versions.
pub struct DiagnosticEngine {
    rules: Vec<Rule>,
    config: Config,
    ecosystem: Ecosystem,
    rustc: Option<semver::Version>,
    workspace: Option<Workspace>,
}

impl Default for DiagnosticEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DiagnosticEngine {
    /// No workspace: only rules that don't depend on a crate apply.
    pub fn new() -> Self {
        Self {
            rules: cargo_squint::rules::builtin().unwrap_or_default(),
            config: Config::default(),
            ecosystem: Ecosystem::default(),
            rustc: None,
            workspace: None,
        }
    }

    /// Load the Cargo workspace at `root` and its `.squint` files.
    pub fn load(root: &Path) -> anyhow::Result<Self> {
        let workspace = project::load(Some(&root.join("Cargo.toml")))?;
        let (config, scoped) = Config::discover(&workspace.root)?;
        let mut rules = cargo_squint::rules::builtin()?;
        rules.extend(scoped);
        Ok(Self {
            rules,
            config,
            ecosystem: ecosystem::load(None)?,
            rustc: project::rustc_version(),
            workspace: Some(workspace),
        })
    }

    pub fn workspace_root(&self) -> Option<&Path> {
        self.workspace.as_ref().map(|ws| ws.root.as_path())
    }

    /// Scan a file's text. With `typed`, method rules also match past the import check, as
    /// unconfirmed findings that only a resolver can keep (see [`Self::queries`]).
    pub fn scan(&self, path: &Path, source: &str, typed: bool) -> Vec<scan::Finding> {
        let Some(ws) = &self.workspace else {
            return scan::scan_source(path, source, &self.rules, &self.config, self.rustc.as_ref());
        };
        // The innermost package containing the file.
        let Some(pkg) = ws.packages.iter().filter(|p| path.starts_with(&p.root)).max_by_key(|p| p.root.as_os_str().len())
        else {
            return scan::scan_source(path, source, &self.rules, &self.config, self.rustc.as_ref());
        };
        let cx = scan::Context {
            ws_root: &ws.root,
            rules: &self.rules,
            config: &self.config,
            rustc: self.rustc.as_ref(),
            ecosystem: &self.ecosystem,
            lock: &ws.lock,
            typed,
        };
        scan::analyze_source(pkg, &cx, path, source).unwrap_or_default()
    }

    /// The resolver queries for one file's `findings` (from [`Self::scan`]), in order.
    pub fn queries(&self, findings: &[scan::Finding]) -> Vec<Query> {
        // Findings are relative to the workspace root, or absolute without one.
        resolve::file_queries(findings, self.workspace_root().unwrap_or(Path::new("")))
    }

    pub fn convert(f: &scan::Finding, path: &Path, source: &str) -> Finding {
        let message = match &f.detail {
            Some(detail) => format!("{} ({detail})", f.rule.message),
            None => f.rule.message.clone(),
        };
        let suggestion = f.fix.as_ref().and_then(|fix| fix.edits.first().map(|e| e.new.clone()));
        let edits = f
            .fix
            .iter()
            .flat_map(|fix| &fix.edits)
            .filter(|e| e.path == path)
            .map(|e| TextEdit {
                range: Range { start: byte_position(source, e.start), end: byte_position(source, e.end) },
                new_text: e.new.clone(),
            })
            .collect();
        Finding {
            rule_id: f.rule.id.clone(),
            message,
            level: f.level,
            range: Range {
                start: position(source, f.line, f.column),
                end: position(source, f.end_line, f.end_column),
            },
            suggestion,
            edits,
        }
    }
}

/// LSP position (0-based line, UTF-16 column) of a byte offset.
pub fn byte_position(source: &str, byte: usize) -> Position {
    let byte = byte.min(source.len());
    let before = &source[..byte];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let character: usize = before[line_start..].chars().map(char::len_utf16).sum();
    Position { line: before.matches('\n').count() as u32, character: character as u32 }
}

/// LSP position (0-based line, UTF-16 column) of a 1-based line and char column.
pub fn position(source: &str, line: usize, column: usize) -> Position {
    let text = source.lines().nth(line.saturating_sub(1)).unwrap_or("");
    let character: usize = text.chars().take(column.saturating_sub(1)).map(char::len_utf16).sum();
    Position { line: line.saturating_sub(1) as u32, character: character as u32 }
}

#[cfg(test)]
mod tests {
    use super::position;

    #[test]
    fn byte_offsets_become_utf16_positions() {
        let src = "fn a() {}\nlet é𝔁 = x.gen();\n";
        let at = src.find("gen").unwrap();
        assert_eq!(super::byte_position(src, at), super::Position { line: 1, character: 12 }); // `𝔁` is two UTF-16 units
    }

    #[test]
    fn columns_are_utf16() {
        // `é` is one char and one UTF-16 unit; `𝔁` is one char and two units.
        let src = "fn a() {}\nlet é𝔁 = x.gen();\n";
        assert_eq!(position(src, 2, 11).character, 11);
        assert_eq!(position(src, 1, 1).line, 0);
    }
}
