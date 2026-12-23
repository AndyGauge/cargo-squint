---
name: writing-squint-rules
description: Add an ecosystem migration (crate upgrade, std replacement, deprecation) to cargo-squint as a TOML rule
---

# Writing cargo-squint rules

Rules are data. Put project rules in a `.squint` file (they apply to that folder and below), pass `--rules FILE`, or send a PR to `cargo-squint/rules/*.toml`. A rule whose `id` matches a built-in replaces it, and a deeper `.squint` defining the same `id` replaces the outer one below it; `root = true` hides rules from above. Tested examples of all of this: the recipes in `site/content/recipes/` (published at https://andygauge.github.io/cargo-squint/recipes/).

## Shape

```toml
[[rule]]
id = "rand/thread_rng"          # unique; "<crate>/<thing>" by convention
kind = "path"                   # path | method | symbol | macro | attribute | extern-crate | dependency | edition | pattern | feature-gate
category = "upgrade"            # upgrade | std | deprecated | edition | idiom | rusty
level = "warn"                  # deny | warn | suggest | off (default: by category)
plan = "rand → 0.10"            # findings with the same plan are reported together
crate = "rand"                  # only when this package is a dependency…
version = "<0.10"               # …at a (locked) version matching this semver req
paths = ["rand::thread_rng"]    # whole-segment prefix match, resolved through `use`; `{a,b}` expands
rename = "rng"                  # auto-fix: replace the matched identifier
fix = "dangerous"               # safe = behavior-preserving (`--fix`); dangerous (default) = `--dangerous`
message = "`rand::thread_rng()` was renamed `rand::rng()` (0.9)."
suggestion = "rand::rng()"      # shown when there is no auto-fix
docs = "https://rust-random.github.io/book/update.html"

[[rule.examples]]               # shown by --explain; prefer real code, and cite it
before = "let mut rng = rand::thread_rng();"
after = "let mut rng = rand::rng();"
source = "project, path/to/file.rs"
```

`kind = "pattern"` rules name a built-in structural detector with `pattern = "let-else"`. The list is `PATTERNS` in `src/scan.rs`. A new detector is Rust code in the `Scanner` visitor plus a TOML rule.

Other auto-fix fields: `renames` (per-name method renames), `replace_with` (swap a whole path, e.g. `once_cell::sync::Lazy` → `std::sync::LazyLock`), `replace_call` (rewrite a zero-argument call), `drop_prefix` (`std::u32::MAX` → `u32::MAX`), `remove_use` (delete a now-redundant import). Mark a fix `safe` only if it can't change behavior or break compilation on the crate's current dependencies and `rust-version`. A fix that needs a newer Rust is treated as dangerous automatically.

### Exact items, argument and attribute values

`kind = "symbol"` names one item by path, crate first (`crate::` for the current package): a trait or type method, a free function, a constant. Modules in between may be left out (`rand::Rng::gen` matches `rand::rng::Rng::gen`). `symbol` takes a string or a list; `rename`/`renames` give the fix.

```toml
[[rule]]
id = "shop/seqcst"
kind = "symbol"
category = "idiom"
symbol = "std::sync::atomic::AtomicBool::store"
argument = 1                    # 0-based, as written: a.store(v, order)
prefer = "std::sync::atomic::Ordering::SeqCst"   # without `values`: flag any other variant
values = ["std::sync::atomic::Ordering::Relaxed"] # optional: flag only these
message = "Store `READY` with `SeqCst`."
```

On `kind = "attribute"` rules (with `names` or `paths`), `argument = "key"` checks a `key = value` inside the attribute against `values`/`prefer`, as written. `on = ["trait"]` limits an attribute rule to those items (an impl's attributes must match its trait's, so rules about how traits are declared name `trait`). For `method` rules, `owner = ["crate::Trait"]` says where the method is defined; on a `pattern` rule, it lets typed runs drop matches on other types. Without types these match by name (symbols where the file names the owner); `cargo squint --typed` checks each match resolves to that item.

Other fields: `names` (method/macro/attribute names), `requires_import` (method rules fire only in files importing one of these paths), `since_rust` (replacement's minimum Rust; noted against `rust-version`), `min_edition` / `below_edition`, `exclude` (extern-crate names), `to_version` (auto-bump for `dependency` rules).

## Guidelines

- **Source every rule** from the crate's CHANGELOG, deprecation attributes, or upgrade guide, and cite it in `docs`. Read the published source in `~/.cargo/registry/src` when unsure.
- Don't version-gate pure renames: the old name only exists in old releases, so the rule still helps a crate that is halfway through the bump. Do gate rules on names that still exist with a different meaning (e.g. `rand::Rng` in 0.10).
- Prefer `path` rules over `method` rules. Method rules can't see types without `--typed`, so always add `requires_import`, and `owner` so typed runs can check them. For a project's own API, prefer `symbol` rules.
- Only add `rename` when swapping the identifier is the whole change. Signature changes get a `suggestion`.
- Opinions ("this reads better") get `category = "rusty"`, which defaults to `suggest`. Use `warn` only when the old form is deprecated or wrong.
- Gate on `since_rust`. It's checked against the effective MSRV: a `.squint` `msrv`, else Clippy's `msrv` (clippy.toml), else `rust-version`. For APIs still in beta, rules fire with a beta note and are capped at `suggest`.
- For a `.squint` how-to, add a recipe to `site/content/recipes/`: it's a test (`cargo test -p cargo-squint-ra --test recipes`), so its `# findings` block must match the tool exactly.
- Add the old pattern to `tests/fixtures/legacy` or `rusty-2019`, and the new one to `tests/fixtures/modern` or `rusty-2026`, which must stay finding-free.
- Validate on real code before shipping: run against a few large crates and check that the hits are genuine.
