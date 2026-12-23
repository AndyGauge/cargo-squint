//! Per-folder `.squint` files, cascading like `.editorconfig`/ESLint:
//! every `.squint` from the workspace root down to a file's folder applies,
//! deeper files win, and `root = true` stops inheritance from above.
//!
//! `msrv = "1.75"` sets the Rust version rules are judged against for the folder and
//! below, overriding Clippy's `msrv` (clippy.toml) and Cargo.toml's `rust-version`.
//!
//! Project rules (`[[rule]]`) cascade the same way: a rule applies in its folder and
//! below, a deeper `.squint` that defines the same id replaces it there (built-in
//! rules included), and `root = true` hides the rules of folders above.
//!
//! ```toml
//! root = false
//!
//! [rules]                      # id, plan name, glob ("rusty/*"), or "*"
//! "rusty/*" = "off"
//! "std/num_cpus" = "deny"
//! "Edition 2024" = "suggest"
//!
//! [[rule]]                     # project rules; they only apply in this folder and below
//! id = "acme/old-client"
//! ...
//! ```

use crate::rules::{self, Level, Rule};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = ".squint";

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    root: bool,
    #[serde(default)]
    rules: BTreeMap<String, Level>,
    #[serde(default, rename = "rule")]
    defs: Vec<toml::Value>,
    /// The MSRV for this folder and below, overriding Clippy's `msrv` and `rust-version`.
    #[serde(default)]
    msrv: Option<String>,
}

struct DirConfig {
    root: bool,
    levels: Vec<(String, Level)>,
    msrv: Option<semver::Version>,
}

#[derive(Default)]
pub struct Config {
    root: PathBuf,
    dirs: HashMap<PathBuf, DirConfig>,
}

impl Config {
    /// Finds every `.squint` under the workspace. Rules they define are returned
    /// scoped to their folder.
    pub fn discover(ws_root: &Path) -> Result<(Config, Vec<Rule>)> {
        let mut cfg = Config { root: ws_root.to_path_buf(), dirs: HashMap::new() };
        let mut defs = Vec::new();
        let walk = walkdir::WalkDir::new(ws_root).into_iter().filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            e.depth() == 0 || !(e.file_type().is_dir() && (name == "target" || name == ".git"))
        });
        for entry in walk.filter_map(|e| e.ok()) {
            if entry.file_name() != FILE_NAME || !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let dir = path.parent().unwrap().to_path_buf();
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            let raw: Raw = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
            if !raw.defs.is_empty() {
                let as_pack = toml::to_string(&toml::Table::from_iter([("rule".to_owned(), toml::Value::Array(raw.defs))]))?;
                for mut r in rules::parse(&path.display().to_string(), &as_pack)? {
                    r.scope = Some(dir.clone());
                    defs.push(r);
                }
            }
            let msrv = match &raw.msrv {
                Some(v) => Some(
                    crate::project::parse_loose_version(v)
                        .with_context(|| format!("{}: `msrv = {v:?}` isn't a Rust version like \"1.75\"", path.display()))?,
                ),
                None => None,
            };
            cfg.dirs.insert(dir, DirConfig { root: raw.root, levels: raw.rules.into_iter().collect(), msrv });
        }
        Ok((cfg, defs))
    }

    /// The effective level of `rule` for `file`.
    pub fn level(&self, rule: &Rule, file: &Path) -> Level {
        let mut chain: Vec<&DirConfig> = file
            .ancestors()
            .skip(1)
            .take_while(|d| d.starts_with(&self.root))
            .filter_map(|d| self.dirs.get(d))
            .collect();
        // Deepest first: cut at the first `root = true`, then apply shallow → deep.
        if let Some(i) = chain.iter().position(|c| c.root) {
            chain.truncate(i + 1);
        }
        chain.iter().rev().fold(rule.default_level(), |level, c| c.lookup(rule).unwrap_or(level))
    }
}

impl Config {
    /// The `msrv` set for `file` by the deepest `.squint` above it (not past `root = true`),
    /// with that `.squint`'s folder.
    pub fn msrv(&self, file: &Path) -> Option<(semver::Version, PathBuf)> {
        for dir in file.ancestors().skip(1).take_while(|d| d.starts_with(&self.root)) {
            if let Some(c) = self.dirs.get(dir) {
                if let Some(v) = &c.msrv {
                    return Some((v.clone(), dir.to_path_buf()));
                }
                if c.root {
                    return None;
                }
            }
        }
        None
    }

    /// Does `rule` (one of `rules`) apply to `file`? See the module docs.
    pub fn visible(&self, rule: &Rule, file: &Path, rules: &[Rule]) -> bool {
        let Some(depth) = self.reach(rule, file) else { return false };
        !rules
            .iter()
            .any(|r| r.id == rule.id && !std::ptr::eq(r, rule) && self.reach(r, file).is_some_and(|d| d > depth))
    }

    /// How deep `rule` is defined, if it reaches `file`: 0 for built-in and `--rules`
    /// rules, else the depth of its `.squint` folder.
    fn reach(&self, rule: &Rule, file: &Path) -> Option<usize> {
        let Some(scope) = &rule.scope else { return Some(0) };
        if !file.starts_with(scope) {
            return None;
        }
        // A `root = true` folder between the rule's folder and the file hides it.
        let hidden = file
            .ancestors()
            .skip(1)
            .take_while(|d| *d != scope.as_path() && d.starts_with(scope))
            .any(|d| self.dirs.get(d).is_some_and(|c| c.root));
        (!hidden).then(|| scope.components().count())
    }
}

impl DirConfig {
    /// The most specific entry in this file: exact id > plan name > longest glob.
    fn lookup(&self, rule: &Rule) -> Option<Level> {
        self.levels
            .iter()
            .filter_map(|(key, level)| {
                let score = if *key == rule.id {
                    usize::MAX
                } else if rule.plan.as_deref() == Some(key.as_str()) {
                    usize::MAX - 1
                } else {
                    let prefix = key.strip_suffix('*')?;
                    rule.id.starts_with(prefix).then_some(prefix.len())?
                };
                Some((score, *level))
            })
            .max_by_key(|(score, _)| *score)
            .map(|(_, level)| level)
    }
}
