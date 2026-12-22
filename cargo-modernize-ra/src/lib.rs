//! A [`Resolver`] for `cargo-modernize` backed by rust-analyzer.
//!
//! Loading a workspace runs `cargo metadata`, build scripts and the proc-macro server, so
//! it costs seconds. Queries after that are cheap, and only made at spans the syntactic
//! scan already flagged.

use anyhow::Result;
use cargo_modernize::resolve::{Owner, Resolver};
use ra_ap_hir::{AsAssocItem, AssocItemContainer, Crate, Function, ModuleDef, PathResolution, Semantics};
use ra_ap_ide_db::RootDatabase;
use ra_ap_load_cargo::{LoadCargoConfig, ProcMacroServerChoice, load_workspace_at};
use ra_ap_paths::AbsPathBuf;
use ra_ap_ide_db::base_db::SourceDatabase;
use ra_ap_proc_macro_api::client::ProcMacroClient;
use ra_ap_project_model::{CargoConfig, CargoFeatures, RustLibSource};
use ra_ap_syntax::{AstNode, SyntaxKind, TextSize, ast};
use ra_ap_vfs::{Vfs, VfsPath};
use std::path::Path;

pub struct RaResolver {
    db: RootDatabase,
    vfs: Vfs,
    _proc_macros: Option<ProcMacroClient>,
}

impl RaResolver {
    /// Load the Cargo workspace containing `dir`.
    pub fn load(dir: &Path) -> Result<Self> {
        let cargo = CargoConfig {
            sysroot: Some(RustLibSource::Discover),
            all_targets: true,
            // The syntactic scan reads every file, so resolve with every feature on.
            features: CargoFeatures::All,
            set_test: true,
            ..Default::default()
        };
        let load = LoadCargoConfig {
            load_out_dirs_from_check: true,
            with_proc_macro_server: ProcMacroServerChoice::Sysroot,
            prefill_caches: false,
            num_worker_threads: 1,
            proc_macro_processes: 1,
        };
        let (db, vfs, proc_macros) = load_workspace_at(dir, &cargo, &load, &|_| {})?;
        Ok(Self { db, vfs, _proc_macros: proc_macros })
    }

    /// The function named by the method call or path at `offset`.
    fn function_at(&self, sema: &Semantics<'_, RootDatabase>, file: &Path, line: usize, column: usize) -> Option<Function> {
        let path = AbsPathBuf::try_from(file.to_str()?).ok()?;
        let (file_id, _) = self.vfs.file_id(&VfsPath::from(path))?;
        let text = self.db.file_text(file_id).text(&self.db).clone();
        let offset = byte_offset(&text, line, column)?;
        let source = sema.parse_guess_edition(file_id);
        let token = source.syntax().token_at_offset(TextSize::new(offset as u32)).right_biased()?;
        if token.kind() != SyntaxKind::IDENT {
            return None;
        }
        // The nearest call or path is the one named; don't fall back to an outer one.
        let node = token
            .parent_ancestors()
            .find(|n| ast::MethodCallExpr::can_cast(n.kind()) || ast::Path::can_cast(n.kind()))?;
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            return sema.resolve_method_call(&call);
        }
        match sema.resolve_path(&ast::Path::cast(node)?)? {
            PathResolution::Def(ModuleDef::Function(f)) => Some(f),
            _ => None,
        }
    }
}

impl Resolver for RaResolver {
    fn method_owners(&self, file: &Path, line: usize, column: usize) -> Option<Vec<Owner>> {
        let db = &self.db;
        let sema = Semantics::new(db);
        let func = self.function_at(&sema, file, line, column)?;
        let owner = |krate: Crate, name: &str| Owner { krate: crate_name(db, krate), name: name.to_owned() };
        let mut owners = Vec::new();
        match func.as_assoc_item(db)?.container(db) {
            AssocItemContainer::Trait(t) => owners.push(owner(t.module(db).krate(db), t.name(db).as_str())),
            AssocItemContainer::Impl(i) => {
                if let Some(t) = i.trait_(db) {
                    owners.push(owner(t.module(db).krate(db), t.name(db).as_str()));
                }
                let ty = i.self_ty(db);
                let krate = i.module(db).krate(db);
                if let Some(adt) = ty.as_adt() {
                    owners.push(owner(adt.module(db).krate(db), adt.name(db).as_str()));
                } else if let Some(b) = ty.as_builtin() {
                    owners.push(owner(krate, b.name().as_str()));
                }
            }
        }
        Some(owners)
    }
}

fn crate_name(db: &RootDatabase, krate: Crate) -> String {
    krate.display_name(db).map(|n| n.canonical_name().as_str().to_owned()).unwrap_or_default()
}

/// Byte offset of a 1-based line and char column.
fn byte_offset(text: &str, line: usize, column: usize) -> Option<usize> {
    let start: usize = text.split_inclusive('\n').take(line.checked_sub(1)?).map(str::len).sum();
    let rest = text.get(start..)?;
    let col = rest.char_indices().nth(column.checked_sub(1)?).map(|(i, _)| i)?;
    Some(start + col)
}

#[cfg(test)]
mod tests {
    use super::byte_offset;

    #[test]
    fn offsets_count_chars() {
        let text = "fn a() {}\nlet é = x.gen();\n";
        assert_eq!(byte_offset(text, 1, 1), Some(0));
        assert_eq!(&text[byte_offset(text, 2, 11).unwrap()..][..3], "gen");
    }
}
