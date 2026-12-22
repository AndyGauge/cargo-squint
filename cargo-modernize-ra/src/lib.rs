//! A [`Resolver`] for `cargo-modernize` backed by rust-analyzer.
//!
//! Loading a workspace runs `cargo metadata`, build scripts and the proc-macro server, so
//! it costs seconds; load only when [`resolve::queries`](cargo_modernize::resolve::queries)
//! is non-empty. Queries are grouped by file and answered on parallel snapshots of the
//! database, each only inferring the bodies that contain a query.

use anyhow::Result;
use cargo_modernize::resolve::{Owner, Query, Resolution, Resolver};
use ra_ap_hir::HasSource as _;
use ra_ap_hir::{
    AsAssocItem, AssocItemContainer, Crate, Function, ModuleDef, PathResolution, Semantics, TraitImpls, attach_db,
    crate_def_map,
};
use ra_ap_hir_ty::method_resolution::InherentImpls;
use ra_ap_ide_db::RootDatabase;
use ra_ap_ide_db::base_db::{self, SourceDatabase, relevant_crates};
use ra_ap_load_cargo::{LoadCargoConfig, ProcMacroServerChoice, load_workspace_at};
use ra_ap_paths::AbsPathBuf;
use ra_ap_proc_macro_api::client::ProcMacroClient;
use ra_ap_project_model::{CargoConfig, CargoFeatures, RustLibSource};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxToken, TextSize, ast};
use ra_ap_vfs::{FileId, Vfs, VfsPath};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Condvar, Mutex};
use std::path::Path;

pub mod shared;

#[derive(Debug, Clone)]
pub struct Options {
    /// Run build scripts, for code that `include!`s their output. Uses the workspace's
    /// `target/`, so it's quick when the crate was built before.
    pub build_scripts: bool,
    /// Expand proc macros. Without them, derived impls are missing and a method call can
    /// resolve to a different candidate than rustc picks.
    pub proc_macros: bool,
    /// Worker threads for answering queries.
    pub threads: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            build_scripts: true,
            proc_macros: true,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
        }
    }
}

pub struct RaResolver {
    db: RootDatabase,
    vfs: Vfs,
    threads: usize,
    _proc_macros: Option<ProcMacroClient>,
}

impl RaResolver {
    /// Load the Cargo workspace containing `dir`.
    pub fn load(dir: &Path, options: &Options) -> Result<Self> {
        let cargo = CargoConfig {
            sysroot: Some(RustLibSource::Discover),
            all_targets: true,
            // The syntactic scan reads every file, so resolve with every feature on.
            features: CargoFeatures::All,
            set_test: true,
            ..Default::default()
        };
        let load = LoadCargoConfig {
            load_out_dirs_from_check: options.build_scripts,
            with_proc_macro_server: if options.proc_macros {
                ProcMacroServerChoice::Sysroot
            } else {
                ProcMacroServerChoice::None
            },
            prefill_caches: false,
            num_worker_threads: options.threads,
            proc_macro_processes: 1,
        };
        let (db, vfs, proc_macros) = load_workspace_at(dir, &cargo, &load, &|_| {})?;
        Ok(Self { db, vfs, threads: options.threads.max(1), _proc_macros: proc_macros })
    }

    /// Compute, in parallel, what every query will need: the name resolution and impls of
    /// the queried files' crates and all their dependencies, in dependency order. Without
    /// this the first query computes them one crate at a time. [`Resolver::resolve`] calls
    /// it; calling it first just moves the cost.
    pub fn prepare(&self, queries: &[Query]) {
        let db = &self.db;
        let mut files: Vec<&Path> = queries.iter().map(|q| q.file.as_path()).collect();
        files.sort();
        files.dedup();
        let roots: HashSet<base_db::Crate> = files
            .into_iter()
            .filter_map(|f| self.file_id(f))
            .flat_map(|id| relevant_crates(db, id).iter().copied())
            .collect();
        self.prime_closure(roots);
    }

    /// [`Self::prepare`] for every workspace member: what a long-lived process (the LSP)
    /// does once after loading, so the first query after an edit is already warm.
    pub fn prepare_workspace(&self) {
        let db = &self.db;
        self.prime_closure(base_db::all_crates(db).iter().copied().filter(|c| c.data(db).origin.is_local()).collect());
    }

    fn prime_closure(&self, roots: HashSet<base_db::Crate>) {
        let scope: HashSet<base_db::Crate> = roots.into_iter().flat_map(|c| c.transitive_deps(&self.db)).collect();
        prime(&self.db, &scope, self.threads);
    }

    /// Replace a file's text, e.g. with an editor's unsaved buffer; later queries see it,
    /// and only what depends on the file is recomputed. `false` if the file isn't part of
    /// the loaded workspace (a new file needs a reload).
    pub fn set_file_text(&mut self, file: &Path, text: &str) -> bool {
        let Some(id) = self.file_id(file) else { return false };
        if &**self.db.file_text(id).text(&self.db) != text {
            self.db.set_file_text(id, text);
        }
        true
    }

    /// Reload the workspace's own files (under `root`, outside `target/`) whose text on
    /// disk differs from the database's, e.g. after a checkout or a `--fix`. Returns how
    /// many changed. Files created since loading aren't known and stay unresolved.
    pub fn sync_from_disk(&mut self, root: &Path) -> usize {
        let target = root.join("target");
        let files: Vec<(FileId, std::path::PathBuf)> = self
            .vfs
            .iter()
            .filter_map(|(id, path)| Some((id, AsRef::<Path>::as_ref(path.as_path()?).to_path_buf())))
            .filter(|(_, path)| path.starts_with(root) && !path.starts_with(&target))
            .collect();
        let mut changed = 0;
        for (id, path) in files {
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            if **self.db.file_text(id).text(&self.db) != *text {
                self.db.set_file_text(id, &text);
                changed += 1;
            }
        }
        changed
    }

    fn file_id(&self, file: &Path) -> Option<FileId> {
        let path = AbsPathBuf::try_from(file.to_str()?).ok()?;
        self.vfs.file_id(&VfsPath::from(path)).map(|(id, _)| id)
    }
}

impl Resolver for RaResolver {
    fn resolve(&self, queries: &[Query]) -> Vec<Resolution> {
        self.prepare(queries);
        // Group by file: each file is parsed once, and files are spread over the workers.
        let mut by_file: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
        for (i, q) in queries.iter().enumerate() {
            by_file.entry(&q.file).or_default().push(i);
        }
        // The database isn't `Sync`: look files up here, and give each worker its own handle.
        let files: Vec<(FileId, Vec<usize>)> =
            by_file.into_iter().filter_map(|(file, indices)| Some((self.file_id(file)?, indices))).collect();
        let mut out = vec![Resolution::Unknown; queries.len()];
        // No query is in a known file (none at all, or files created since loading).
        if files.is_empty() {
            return out;
        }
        let workers = self.threads.min(files.len()).max(1);
        let chunk = files.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let handles: Vec<_> = files
                .chunks(chunk)
                .map(|files| {
                    let db = self.db.clone();
                    scope.spawn(move || {
                        let sema = Semantics::new(&db);
                        let mut answers = Vec::new();
                        for &(file_id, ref indices) in files {
                            let text = db.file_text(file_id).text(&db).clone();
                            let source = sema.parse_guess_edition(file_id);
                            for &i in indices {
                                let q = &queries[i];
                                let token = byte_offset(&text, q.line, q.column).and_then(|offset| {
                                    source.syntax().token_at_offset(TextSize::new(offset as u32)).right_biased()
                                });
                                if let Some(token) = token {
                                    answers.push((i, resolve_token(&sema, token)));
                                }
                            }
                        }
                        answers
                    })
                })
                .collect();
            for handle in handles {
                // A panic inside rust-analyzer leaves those answers Unknown.
                for (i, answer) in handle.join().unwrap_or_default() {
                    out[i] = answer;
                }
            }
        });
        out
    }
}

/// Resolve the method or path named by `token`, following it into macro expansions. If
/// a macro expands it more than once, the owners of every expansion count.
fn resolve_token(sema: &Semantics<'_, RootDatabase>, token: SyntaxToken) -> Resolution {
    if !token.kind().is_any_identifier() {
        return Resolution::Unknown;
    }
    let mut result = Resolution::Unknown;
    for token in sema.descend_into_macros_exact(token) {
        match (resolve_one(sema, &token), &mut result) {
            (Resolution::Function { path, owners: more }, Resolution::Function { path: p, owners }) => {
                owners.extend(more);
                if p.is_none() {
                    *p = path;
                }
            }
            (found @ Resolution::Function { .. }, result) => *result = found,
            (found @ Resolution::Item { .. }, result @ Resolution::Unknown) => *result = found,
            _ => {}
        }
    }
    result
}

fn resolve_one(sema: &Semantics<'_, RootDatabase>, token: &SyntaxToken) -> Resolution {
    // The nearest call or path is the one named. Stop at an unexpanded macro's tokens:
    // above them is some other expression.
    let Some(node) = token.parent_ancestors().find(|n| {
        ast::MethodCallExpr::can_cast(n.kind()) || ast::Path::can_cast(n.kind()) || n.kind() == SyntaxKind::TOKEN_TREE
    }) else {
        return Resolution::Unknown;
    };
    let names = |name: Option<ast::NameRef>| name.is_some_and(|n| n.syntax().text_range() == token.text_range());
    let func = if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
        if !names(call.name_ref()) {
            return Resolution::Unknown;
        }
        sema.resolve_method_call(&call)
    } else if let Some(path) = ast::Path::cast(node) {
        if !names(path.segment().and_then(|s| s.name_ref())) {
            return Resolution::Unknown;
        }
        match sema.resolve_path(&path) {
            Some(PathResolution::Def(ModuleDef::Function(f))) => Some(f),
            Some(PathResolution::Def(def)) => return Resolution::Item { path: canonical(sema.db, def) },
            Some(_) => return Resolution::Item { path: None },
            None => None,
        }
    } else {
        None
    };
    func.map_or(Resolution::Unknown, |f| function(sema.db, f))
}

/// A function's resolution: its path if it's free, its owners if it's a method.
fn function(db: &RootDatabase, func: Function) -> Resolution {
    match func.as_assoc_item(db) {
        Some(_) => Resolution::Function { path: None, owners: owners(db, func) },
        None => Resolution::Function { path: canonical(db, ModuleDef::Function(func)), owners: Vec::new() },
    }
}

/// Where `def` is defined, crate first, e.g. `core::sync::atomic::Ordering::Relaxed`.
fn canonical(db: &RootDatabase, def: ModuleDef) -> Option<String> {
    if let ModuleDef::EnumVariant(v) = def {
        // A variant's module is its enum's: go through the enum.
        let parent = canonical(db, ModuleDef::Adt(v.parent_enum(db).into()))?;
        return Some(format!("{parent}::{}", v.name(db).as_str()));
    }
    let krate = def.module(db)?.krate(db);
    let path = def.canonical_path(db, krate.edition(db))?;
    Some(format!("{}::{path}", crate_name(db, krate)))
}

/// The type alias an impl is written for (`impl AtomicBool {…}` with
/// `type AtomicBool = Atomic<bool>`): rules name the alias, types only show `Atomic`.
fn written_alias(db: &RootDatabase, imp: ra_ap_hir::Impl) -> Option<ra_ap_hir::TypeAlias> {
    let ast::Type::PathType(ty) = imp.source(db)?.value.self_ty()? else { return None };
    let name = ty.path()?.segment()?.name_ref()?.text().to_string();
    imp.module(db).scope(db, None).into_iter().find_map(|(n, def)| match def {
        ra_ap_hir::ScopeDef::ModuleDef(ModuleDef::TypeAlias(alias)) if n.as_str() == name => Some(alias),
        _ => None,
    })
}

/// Build each crate's name resolution (def map) once its dependencies' are built, and its
/// impls after that. Only def maps wait on dependencies, so they go first: impls fill in
/// around the critical path, which is mostly `core`.
fn prime(db: &RootDatabase, scope: &HashSet<base_db::Crate>, threads: usize) {
    enum Task {
        DefMap(base_db::Crate),
        Impls(base_db::Crate),
    }
    struct Queue {
        tasks: VecDeque<Task>,
        /// Dependencies (in scope) whose def map isn't built yet.
        waiting: HashMap<base_db::Crate, usize>,
        /// Tasks queued or running.
        pending: usize,
    }
    let mut dependents: HashMap<base_db::Crate, Vec<base_db::Crate>> = HashMap::new();
    let mut waiting = HashMap::new();
    for &c in scope {
        let deps: Vec<_> = c.data(db).dependencies.iter().map(|d| d.crate_id).filter(|d| scope.contains(d)).collect();
        for &d in &deps {
            dependents.entry(d).or_default().push(c);
        }
        waiting.insert(c, deps.len());
    }
    let tasks: VecDeque<Task> = waiting.iter().filter(|(_, n)| **n == 0).map(|(&c, _)| Task::DefMap(c)).collect();
    let pending = tasks.len();
    let queue = Mutex::new(Queue { tasks, waiting, pending });
    let ready = Condvar::new();
    std::thread::scope(|s| {
        for _ in 0..threads.clamp(1, scope.len().max(1)) {
            let db = db.clone();
            let (queue, ready, dependents) = (&queue, &ready, &dependents);
            s.spawn(move || {
                loop {
                    let task = {
                        let mut q = queue.lock().unwrap();
                        loop {
                            if let Some(task) = q.tasks.pop_front() {
                                break task;
                            }
                            if q.pending == 0 {
                                return;
                            }
                            q = ready.wait(q).unwrap();
                        }
                    };
                    let mut q = match task {
                        Task::DefMap(c) => {
                            crate_def_map(&db, c);
                            let mut q = queue.lock().unwrap();
                            q.tasks.push_back(Task::Impls(c));
                            q.pending += 1;
                            for &d in dependents.get(&c).into_iter().flatten() {
                                let n = q.waiting.get_mut(&d).unwrap();
                                *n -= 1;
                                if *n == 0 {
                                    q.tasks.push_front(Task::DefMap(d));
                                    q.pending += 1;
                                }
                            }
                            q
                        }
                        Task::Impls(c) => {
                            attach_db(&db, || {
                                TraitImpls::for_crate(&db, c);
                                InherentImpls::for_crate(&db, c);
                            });
                            queue.lock().unwrap()
                        }
                    };
                    q.pending -= 1;
                    ready.notify_all();
                }
            });
        }
    });
}

/// The trait and/or self type that `func` belongs to; none for a free function.
fn owners(db: &RootDatabase, func: Function) -> Vec<Owner> {
    let owner = |krate: Crate, name: &str, def: Option<ModuleDef>| Owner {
        krate: crate_name(db, krate),
        name: name.to_owned(),
        path: def.and_then(|d| canonical(db, d)),
    };
    let Some(assoc) = func.as_assoc_item(db) else { return Vec::new() };
    let mut owners = Vec::new();
    match assoc.container(db) {
        AssocItemContainer::Trait(t) => owners.push(owner(t.module(db).krate(db), t.name(db).as_str(), Some(t.into()))),
        AssocItemContainer::Impl(i) => {
            if let Some(t) = i.trait_(db) {
                owners.push(owner(t.module(db).krate(db), t.name(db).as_str(), Some(t.into())));
            }
            if let Some(alias) = written_alias(db, i) {
                owners.push(owner(alias.module(db).krate(db), alias.name(db).as_str(), Some(alias.into())));
            }
            let ty = i.self_ty(db);
            if let Some(adt) = ty.as_adt() {
                owners.push(owner(adt.module(db).krate(db), adt.name(db).as_str(), Some(adt.into())));
            } else if let Some(b) = ty.as_builtin() {
                owners.push(owner(i.module(db).krate(db), b.name().as_str(), None));
            }
        }
    }
    owners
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
