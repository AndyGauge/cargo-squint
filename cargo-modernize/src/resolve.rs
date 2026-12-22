//! Optional type-aware pass over findings.
//!
//! The scan matches method rules by name, so `.gen()` on any type in a file that imports
//! `rand` is a hit. A [`Resolver`] that knows types (see `cargo-modernize-ra`) says where
//! the called method is really defined; [`refine`] then confirms or drops each finding of
//! a rule that declares an `owner`. This crate has no dependency on any resolver.

use crate::rules::Kind;
use crate::scan::PackageReport;
use std::path::Path;

/// A trait or type a called method belongs to. A method of a trait impl has two: the
/// trait (in its crate) and the self type (in the impl's crate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    /// The defining crate, e.g. `rand` or `core`.
    pub krate: String,
    /// The trait or self type, e.g. `Rng` or `str`.
    pub name: String,
}

pub trait Resolver {
    /// The owners of the method named at 1-based `line`/`column` (in chars) of `file`,
    /// or `None` when it can't tell (the finding is then kept as is).
    fn method_owners(&self, file: &Path, line: usize, column: usize) -> Option<Vec<Owner>>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Refined {
    pub confirmed: usize,
    pub dropped: usize,
    pub unresolved: usize,
}

/// Confirm or drop method findings whose rule names an `owner`. `ws_root` turns the
/// findings' relative paths back into the paths the resolver knows.
pub fn refine(reports: &mut [PackageReport], ws_root: &Path, resolver: &dyn Resolver) -> Refined {
    let mut stats = Refined::default();
    for report in reports {
        report.findings.retain_mut(|f| {
            if f.rule.kind != Kind::Method || f.rule.owner.is_empty() {
                return true;
            }
            let Some(owners) = resolver.method_owners(&ws_root.join(&f.file), f.line, f.column) else {
                stats.unresolved += 1;
                return true;
            };
            let found = f.rule.owner.iter().find(|o| owners.iter().any(|owner| matches(o, owner)));
            match found {
                Some(o) => {
                    stats.confirmed += 1;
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
    stats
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

    #[test]
    fn matches_crate_and_name() {
        assert!(matches("rand::Rng", &owner("rand", "Rng")));
        assert!(matches("std::Error", &owner("core", "Error")));
        assert!(matches("rand_core::SeedableRng", &owner("rand_core", "SeedableRng")));
        assert!(!matches("rand::Rng", &owner("my_crate", "Rng")));
        assert!(!matches("rand::Rng", &owner("rand", "RngCore")));
    }
}
