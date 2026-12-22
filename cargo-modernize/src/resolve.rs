//! Optional type-aware pass over findings.
//!
//! The scan matches method rules by name, so `.gen()` on any type in a file that imports
//! `rand` is a hit. A [`Resolver`] that knows types (see `cargo-modernize-ra`) says where
//! the called method is really defined; [`refine`] then confirms or drops each finding of
//! a rule that declares an `owner`. This crate has no dependency on any resolver.
//!
//! The pass only ever removes findings it can disprove: a finding the resolver can't
//! settle stays, unless the scan marked it [`unconfirmed`](crate::scan::Finding::unconfirmed)
//! (found past the import check, so it only exists for the resolver to confirm).

use crate::rules::Kind;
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
}

/// A method name in a file: 1-based `line`, and `column` in chars.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Query {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// What a resolver found at a [`Query`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    /// Can't tell: not loaded, not parsed, or the call doesn't type-check.
    Unknown,
    /// A function, with its owners (none for a free function).
    Function(Vec<Owner>),
    /// Something that isn't a function (a module, a field, a constant).
    NotAFunction,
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
    f.rule.kind == Kind::Method && !f.rule.owner.is_empty()
}

/// The queries for the findings that need a resolver, in report order. Empty means
/// there's nothing to resolve (and no need to load one).
pub fn queries(reports: &[PackageReport], ws_root: &Path) -> Vec<Query> {
    reports
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| needs_resolver(f))
        .map(|f| Query { file: ws_root.join(&f.file), line: f.line, column: f.column })
        .collect()
}

/// Confirm or drop method findings whose rule names an `owner`.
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

/// [`apply`] for one list of findings, e.g. one file's in an editor; `answers` are for
/// the findings that [`needs_resolver`], in order.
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
        let found = match answers.next().unwrap_or(Resolution::Unknown) {
            Resolution::Unknown => {
                if f.unconfirmed {
                    stats.dropped += 1;
                    return false;
                }
                stats.unresolved += 1;
                return true;
            }
            Resolution::NotAFunction => None,
            Resolution::Function(owners) => {
                f.rule.owner.iter().find(|o| owners.iter().any(|owner| matches(o, owner)))
            }
        };
        match found {
            Some(o) => {
                stats.confirmed += 1;
                f.unconfirmed = false;
                f.detail.get_or_insert_with(|| format!("resolved to `{o}`"));
                true
            }
            None => {
                stats.dropped += 1;
                false
            }
        }
    });
}

/// Does `crate::Name` from a rule match a resolved owner?
fn matches(pattern: &str, owner: &Owner) -> bool {
    let Some((krate, name)) = pattern.split_once("::") else { return false };
    let name = name.rsplit("::").next().unwrap_or(name);
    same_crate(krate, &owner.krate) && owner.name == name
}

fn same_crate(a: &str, b: &str) -> bool {
    let std_like = |c: &str| matches!(c, "std" | "core" | "alloc");
    a.replace('-', "_") == b.replace('-', "_") || (std_like(a) && std_like(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(krate: &str, name: &str) -> Owner {
        Owner { krate: krate.into(), name: name.into() }
    }

    fn report(lines: &[(usize, bool)]) -> PackageReport {
        let rule = crate::rules::parse(
            "test",
            r#"
            [[rule]]
            id = "rand/gen"
            kind = "method"
            category = "upgrade"
            names = ["gen"]
            owner = ["rand::Rng"]
            message = "renamed"
            "#,
        )
        .unwrap()
        .remove(0);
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
            })
            .collect();
        PackageReport {
            name: "t".into(),
            version: "0.0.0".into(),
            edition: 2021,
            rust_version: String::new(),
            findings,
            coverage: Default::default(),
        }
    }

    #[test]
    fn only_disproved_or_unconfirmed_findings_are_dropped() {
        let mut reports = [report(&[(1, false), (2, true), (3, false), (4, false), (5, true), (6, false)])];
        let answers = vec![
            Resolution::Unknown,                              // imported: name match stands
            Resolution::Unknown,                              // no import, unsettled: drop
            Resolution::NotAFunction,                         // drop
            Resolution::Function(vec![]),                     // free function: drop
            Resolution::Function(vec![owner("rand", "Rng")]), // no import, confirmed: keep
            Resolution::Function(vec![owner("app", "Codegen")]),
        ];
        let stats = apply(&mut reports, answers);
        let kept: Vec<(usize, bool)> = reports[0].findings.iter().map(|f| (f.line, f.unconfirmed)).collect();
        assert_eq!(kept, [(1, false), (5, false)]);
        assert_eq!(stats, Refined { confirmed: 1, dropped: 4, unresolved: 1 });
    }

    #[test]
    fn matches_crate_and_name() {
        assert!(matches("rand::Rng", &owner("rand", "Rng")));
        assert!(matches("std::Error", &owner("core", "Error")));
        assert!(matches("rand_core::SeedableRng", &owner("rand_core", "SeedableRng")));
        assert!(!matches("rand::Rng", &owner("my_crate", "Rng")));
        assert!(!matches("rand::Rng", &owner("rand", "RngCore")));
    }
}
