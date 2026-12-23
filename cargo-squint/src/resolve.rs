//! Optional type-aware pass over findings.
//!
//! The scan matches method and symbol rules by name, so `.gen()` on any type in a file
//! that imports `rand` is a hit. A [`Resolver`] that knows types (see `cargo-squint-ra`,
//! or [`crate::remote`] to reach one from another process) says what each name really
//! refers to; [`refine`] then confirms or drops the findings. This crate has no
//! dependency on any resolver.
//!
//! The pass only ever removes findings it can disprove: a finding the resolver can't
//! settle stays, unless the scan marked it [`unconfirmed`](crate::scan::Finding::unconfirmed)
//! (found past the import check, so it only exists for the resolver to confirm).

use crate::rules::{Argument, Kind, Rule, split};
use crate::scan::{Finding, PackageReport};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A trait or type a called method belongs to. A method of a trait impl has two: the
/// trait (in its crate) and the self type (in the impl's crate).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    /// The defining crate, e.g. `rand` or `core`.
    pub krate: String,
    /// The trait or self type, e.g. `Rng` or `str`.
    pub name: String,
    /// Where it's defined, e.g. `rand::rng::Rng` (`None` for a primitive like `str`).
    #[serde(default)]
    pub path: Option<String>,
}

/// A name in a file: 1-based `line`, and `column` in chars.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Query {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// What a resolver found at a [`Query`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    /// Can't tell: not loaded, not parsed, or the code doesn't type-check.
    Unknown,
    /// A function: its path if it's a free function, and its owners if it's a method.
    Function { path: Option<String>, owners: Vec<Owner> },
    /// Anything else (an enum variant, a constant, a type), with where it's defined.
    Item { path: Option<String> },
}

pub trait Resolver {
    /// Resolve every query; the answer at index `i` is for `queries[i]`.
    fn resolve(&self, queries: &[Query]) -> Vec<Resolution>;
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Refined {
    pub confirmed: usize,
    pub dropped: usize,
    /// Left as they were (found through an import, so the name match stands).
    pub unresolved: usize,
}

/// Does the finding depend on a resolver?
pub fn needs_resolver(f: &Finding) -> bool {
    !f.resolve_at.is_empty()
}

/// The queries for the findings that need a resolver, in report order. Empty means
/// there's nothing to resolve (and no need to load one).
pub fn queries(reports: &[PackageReport], ws_root: &Path) -> Vec<Query> {
    reports.iter().flat_map(|r| file_queries(&r.findings, ws_root)).collect()
}

/// [`queries`] for one list of findings; their paths are relative to `ws_root` (or
/// absolute).
pub fn file_queries(findings: &[Finding], ws_root: &Path) -> Vec<Query> {
    findings
        .iter()
        .flat_map(|f| {
            f.resolve_at.iter().map(|&(line, column)| Query { file: ws_root.join(&f.file), line, column })
        })
        .collect()
}

/// Confirm or drop the findings that need a resolver.
pub fn refine(reports: &mut [PackageReport], ws_root: &Path, resolver: &dyn Resolver) -> Refined {
    let queries = queries(reports, ws_root);
    if queries.is_empty() {
        return Refined::default();
    }
    let answers = resolver.resolve(&queries);
    apply(reports, answers)
}

/// Settle the findings with the answers to [`queries`] (`Unknown` for any missing, e.g.
/// when no resolver could be loaded).
pub fn apply(reports: &mut [PackageReport], answers: Vec<Resolution>) -> Refined {
    let mut stats = Refined::default();
    let mut answers = answers.into_iter();
    for report in reports {
        settle(&mut report.findings, &mut answers, &mut stats);
    }
    stats
}

/// [`apply`] for one list of findings, with the answers to its [`file_queries`].
#[allow(dead_code)] // library API (the language server); unused by the CLI binary
pub fn apply_to(findings: &mut Vec<Finding>, answers: Vec<Resolution>) -> Refined {
    let mut stats = Refined::default();
    settle(findings, &mut answers.into_iter(), &mut stats);
    stats
}

fn settle(findings: &mut Vec<Finding>, answers: &mut impl Iterator<Item = Resolution>, stats: &mut Refined) {
    findings.retain_mut(|f| {
        if !needs_resolver(f) {
            return true;
        }
        let mine: Vec<Resolution> =
            (0..f.resolve_at.len()).map(|_| answers.next().unwrap_or(Resolution::Unknown)).collect();
        match verdict(&f.rule, &mine) {
            Verdict::Confirmed(what) => {
                stats.confirmed += 1;
                f.unconfirmed = false;
                f.detail.get_or_insert_with(|| format!("resolved to `{what}`"));
                true
            }
            Verdict::Disproved => {
                stats.dropped += 1;
                false
            }
            Verdict::Unknown if f.unconfirmed => {
                stats.dropped += 1;
                false
            }
            Verdict::Unknown => {
                stats.unresolved += 1;
                true
            }
        }
    });
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// With what the name resolved to, for the finding's detail.
    Confirmed(String),
    Disproved,
    Unknown,
}

/// Judge a finding by what its names resolve to: `answers[0]` is the method, function
/// or item it's about; for an argument rule, `answers[1]` is the argument.
fn verdict(rule: &Rule, answers: &[Resolution]) -> Verdict {
    let item = match rule.kind {
        Kind::Method | Kind::Pattern if !rule.owner.is_empty() => match answers.first() {
            Some(Resolution::Function { owners, .. }) => {
                match rule.owner.iter().find(|o| owners.iter().any(|owner| owner_matches(o, owner))) {
                    Some(o) => Verdict::Confirmed(o.clone()),
                    None => Verdict::Disproved,
                }
            }
            Some(Resolution::Item { .. }) => Verdict::Disproved,
            _ => Verdict::Unknown,
        },
        Kind::Symbol => match answers.first() {
            Some(r @ (Resolution::Function { .. } | Resolution::Item { .. })) => {
                match rule.symbol.iter().find(|s| defines(r, s)) {
                    Some(s) => Verdict::Confirmed(s.clone()),
                    None => Verdict::Disproved,
                }
            }
            _ => Verdict::Unknown,
        },
        _ => return Verdict::Unknown,
    };
    if !matches!(rule.argument, Some(Argument::Index(_))) || item == Verdict::Disproved {
        return item;
    }
    let argument = match answers.get(1) {
        Some(Resolution::Item { path: Some(path) }) if flags_value(rule, path) => Verdict::Confirmed(path.clone()),
        Some(Resolution::Item { path: Some(_) } | Resolution::Function { .. }) => Verdict::Disproved,
        _ => Verdict::Unknown,
    };
    match (item, argument) {
        (Verdict::Confirmed(what), Verdict::Confirmed(value)) => Verdict::Confirmed(format!("{what}` with `{value}")),
        (_, Verdict::Disproved) => Verdict::Disproved,
        _ => Verdict::Unknown,
    }
}

/// Is `resolution` the item a `symbol` pattern names?
fn defines(resolution: &Resolution, symbol: &str) -> bool {
    let name = symbol.rsplit("::").next().unwrap_or(symbol);
    match resolution {
        Resolution::Function { path, owners } => {
            path.as_deref().is_some_and(|p| path_matches(symbol, p))
                || owners.iter().filter_map(|o| o.path.as_deref()).any(|o| path_matches(symbol, &format!("{o}::{name}")))
        }
        Resolution::Item { path } => path.as_deref().is_some_and(|p| path_matches(symbol, p)),
        Resolution::Unknown => false,
    }
}

/// Should an argument that resolved to `value` be flagged?
pub(crate) fn flags_value(rule: &Rule, value: &str) -> bool {
    if !rule.values.is_empty() {
        return rule.values.iter().any(|v| path_matches(v, value));
    }
    let Some(prefer) = &rule.prefer else { return false };
    // Another variant of the preferred one's enum.
    let parent = |p: &str| p.rsplit_once("::").map(|(head, _)| head.to_owned());
    match (parent(prefer), parent(value)) {
        (Some(want), Some(got)) => path_matches(&want, &got) && !path_matches(prefer, value),
        _ => false,
    }
}

/// Does the rule's `crate::Name` owner match a resolved owner? With a resolved path it's
/// [`path_matches`]; for a primitive, the crate and name.
fn owner_matches(pattern: &str, owner: &Owner) -> bool {
    match &owner.path {
        Some(path) => path_matches(pattern, path),
        None => {
            let Some((krate, name)) = pattern.split_once("::") else { return false };
            same_crate(krate, &owner.krate) && name.rsplit("::").next() == Some(owner.name.as_str())
        }
    }
}

/// Does a rule's path name the item defined at `actual`? Same crate (`std`, `core` and
/// `alloc` are one), same item name, and the pattern's other segments appear in order:
/// `rand::Rng::gen` matches `rand::rng::Rng::gen`, not `rand::Other::gen`.
pub fn path_matches(pattern: &str, actual: &str) -> bool {
    let (p, a) = (split(pattern), split(actual));
    let (Some((p_crate, p_rest)), Some((a_crate, a_rest))) = (p.split_first(), a.split_first()) else {
        return false;
    };
    if !same_crate(p_crate, a_crate) || p_rest.last() != a_rest.last() {
        return false;
    }
    let mut actual = a_rest.iter();
    p_rest.iter().all(|seg| actual.any(|a| a == seg))
}

fn same_crate(a: &str, b: &str) -> bool {
    let std_like = |c: &str| matches!(c, "std" | "core" | "alloc");
    a.replace('-', "_") == b.replace('-', "_") || (std_like(a) && std_like(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(krate: &str, name: &str, path: Option<&str>) -> Owner {
        Owner { krate: krate.into(), name: name.into(), path: path.map(Into::into) }
    }

    fn rule(toml: &str) -> Rule {
        crate::rules::parse("test", &format!("[[rule]]\nmessage = \"m\"\ncategory = \"upgrade\"\n{toml}")).unwrap().remove(0)
    }

    fn report(rule: &Rule, lines: &[(usize, bool)]) -> PackageReport {
        let findings = lines
            .iter()
            .map(|&(line, unconfirmed)| Finding {
                rule: rule.clone(),
                level: crate::Level::Warn,
                file: "src/lib.rs".into(),
                line,
                column: 1,
                end_line: line,
                end_column: 4,
                source_line: String::new(),
                snippet: String::new(),
                detail: None,
                note: None,
                fix: None,
                unconfirmed,
                resolve_at: vec![(line, 1)],
            })
            .collect();
        PackageReport {
            name: "t".into(),
            version: "0.0.0".into(),
            edition: 2021,
            rust_version: String::new(),
            msrv: String::new(),
            findings,
            coverage: Default::default(),
        }
    }

    #[test]
    fn only_disproved_or_unconfirmed_findings_are_dropped() {
        let gen_rule = rule("id = \"rand/gen\"\nkind = \"method\"\nnames = [\"gen\"]\nowner = [\"rand::Rng\"]");
        let mut reports = [report(&gen_rule, &[(1, false), (2, true), (3, false), (4, false), (5, true), (6, false)])];
        let answers = vec![
            Resolution::Unknown,                              // imported: name match stands
            Resolution::Unknown,                              // no import, unsettled: drop
            Resolution::Item { path: None },                  // not a function: drop
            Resolution::Function { path: Some("app::gen".into()), owners: vec![] }, // free fn: drop
            Resolution::Function { path: None, owners: vec![owner("rand", "Rng", Some("rand::rng::Rng"))] },
            Resolution::Function { path: None, owners: vec![owner("app", "Codegen", Some("app::Codegen"))] },
        ];
        let stats = apply(&mut reports, answers);
        let kept: Vec<(usize, bool)> = reports[0].findings.iter().map(|f| (f.line, f.unconfirmed)).collect();
        assert_eq!(kept, [(1, false), (5, false)]);
        assert_eq!(stats, Refined { confirmed: 1, dropped: 4, unresolved: 1 });
    }

    #[test]
    fn paths_match_by_crate_name_and_segments_in_order() {
        assert!(path_matches("rand::Rng", "rand::rng::Rng"));
        assert!(path_matches("std::sync::atomic::Ordering::Relaxed", "core::sync::atomic::Ordering::Relaxed"));
        assert!(path_matches("app::store::Backend::fetch", "app::store::backend::Backend::fetch"));
        assert!(!path_matches("app::store::Backend::fetch", "app::legacy::Backend::fetch"));
        assert!(!path_matches("rand::Rng", "my_crate::Rng"));
        assert!(!path_matches("rand::Rng", "rand::RngCore"));
        assert!(owner_matches("std::str", &owner("core", "str", None)));
    }

    #[test]
    fn symbols_and_arguments() {
        let fetch = rule("id = \"app/fetch\"\nkind = \"symbol\"\nsymbol = \"app::store::Backend::fetch\"");
        let trait_method = Resolution::Function { path: None, owners: vec![owner("app", "Backend", Some("app::store::Backend"))] };
        let other = Resolution::Function { path: None, owners: vec![owner("app", "Cache", Some("app::Cache"))] };
        assert_eq!(verdict(&fetch, &[trait_method]), Verdict::Confirmed("app::store::Backend::fetch".into()));
        assert_eq!(verdict(&fetch, &[other]), Verdict::Disproved);

        let store = rule(
            "id = \"a/seqcst\"\nkind = \"symbol\"\nsymbol = \"std::sync::atomic::AtomicBool::store\"\n\
             argument = 1\nprefer = \"std::sync::atomic::Ordering::SeqCst\"",
        );
        let method = Resolution::Function {
            path: None,
            owners: vec![owner("core", "AtomicBool", Some("core::sync::atomic::AtomicBool"))],
        };
        let variant = |v: &str| Resolution::Item { path: Some(format!("core::sync::atomic::Ordering::{v}")) };
        assert!(matches!(verdict(&store, &[method.clone(), variant("Relaxed")]), Verdict::Confirmed(_)));
        assert_eq!(verdict(&store, &[method.clone(), variant("SeqCst")]), Verdict::Disproved);
        assert_eq!(verdict(&store, &[method, Resolution::Unknown]), Verdict::Unknown);
    }
}
