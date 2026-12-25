# AGENTS.md — instructions for AI coding agents on `cargo-squint`

This repository is **`cargo squint`**: a `cargo` subcommand that finds Rust code the ecosystem has moved past, reports it like rustc, and rewrites it like rustfmt. It covers crate upgrade plans (e.g. rand 0.8 → 0.10), std replacements (`lazy_static!` → `LazyLock`), unmaintained crates, edition migrations, and idiom/rusty opinions.

## Workspace layout

```
modernize/                              # workspace root
  Cargo.toml                            # workspace: edition 2024, rust-version 1.88
  Cargo.lock
  README.md
  AGENTS.md                             # this file
  docs/RULES.md                         # built-in packs, ecosystem data scoring, rewrite tables (moved from README)
  docs/RESEARCH.md                      # 2019-vs-2026 study of 8 long-lived projects

  cargo-squint/                      # the `cargo squint` subcommand (lib + binary)
    Cargo.toml
    src/main.rs                         # CLI (clap), subcommand dispatch
    src/config.rs                       # .squint file discovery + scoped rules
    src/project.rs                      # cargo metadata + lock parsing, Package model
    src/ecosystem.rs                    # generated ecosystem data (maintenance status, successors)
    src/rules.rs                        # Rule struct, TOML parsing, built-in packs
    src/scan.rs                         # syn-based parsing, path resolution, PATTERNS
    src/rewrite.rs                      # structural detectors and span-based rewrites
    src/legacy.rs                       # detectors for idioms older than Rust 1.50 (walk/* rules)
    src/repair.rs                       # patch old syntax (bare Fn(), anonymous params, await ident) so syn can parse it
    src/resolve.rs                      # Resolver trait + refine(): confirm/drop method and symbol findings;
                                        #   with Context.typed, they skip the name/import gate as `unconfirmed`
    src/remote.rs                       # reach a resolver from the CLI: LSP socket, the user's daemon, else `--stdio`
    src/agent.rs                        # `cargo squint daemon` (start/status) and `cargo squint hook` (PostToolUse)
    src/fix.rs                          # apply fixes in passes, cargo check verification, revert
    src/report.rs                       # human / plans / json output, --explain
    src/github.rs                       # --changed-since (git diff), --format github / github-review
    rules/*.toml                        # built-in rule packs (std, rand, ring, chrono, upgrades, deprecated, edition, rusty, walk, maintenance, ecosystem, features)
    tests/cli.rs                        # CLI integration tests
    tests/fixtures/                     # legacy/modern fixture pairs for rule validation

  cargo-squint-ra/                   # type-aware Resolver on rust-analyzer (ra_ap_* =0.0.373, needs Rust 1.98)
    src/lib.rs                          # RaResolver: load, prepare (parallel def maps/impls), resolve queries per file
    src/daemon.rs                       # the user's daemon: many workspaces, one db; overlays; idle exit
    src/shared.rs                       # Unix socket servers: per-workspace (LSP) and the user's daemon
                                        #   (RaResolver::add_workspace: many workspaces, one db, shared crates)
    src/main.rs                         # cargo-squint-ra [DIR]: typed scan, refine (asks a running LSP first)
    tests/decoys.rs                     # checks every `// expect:` line in tests/fixtures/decoys

  cargo-squint-lsp/                  # language server (tower-lsp) with typed diagnostics; rust-version 1.98
    src/diagnostics.rs                  # scans buffers with the real package (crate rules, versions), UTF-16 ranges
    src/server.rs                       # publish per edit; waits ≤250ms for typed verdicts, else follows up
    src/typed.rs                        # typed backend: the shared daemon (started detached; open buffers sent as
                                        #   overlays) or, with CARGO_SQUINT_DAEMON=0, its own rust-analyzer
    tests/typed.rs                      # stdio test (own rust-analyzer): expect lines, latency; `bench` (ignored)
    tests/lsp_daemon.rs                 # two editor sessions on one daemon: buffers vs disk, shared workspaces

  modernize-ecosystem/                  # generates rules/ecosystem.toml (latest versions, RustSec status, successors)
    Cargo.toml
    src/

  squint-battery-pack/               # curated modern replacement crates + agent skills
    Cargo.toml
    build.rs                            # battery-pack build integration
    src/
    examples/
    skills/modernize-crate/SKILL.md     # agent skill: drive a modernization pass
    skills/writing-squint-rules/SKILL.md  # agent skill: add a new TOML rule
    Symposium.toml                      # Symposium plugin: PostToolUse hook → hooks/after-edit.sh → `cargo squint hook`

  .agents/skills/                       # agent skills (mirrored from battery-pack)
    application-errors/, error-handling-basics/, find-crate-source/,
    library-errors/, modernize-crate/, rust-best-practice/, writing-squint-rules/

  .claude/skills/                       # same skills mirrored for Claude
    application-errors/, ..., writing-squint-rules/

  site/                                 # Zola docs site → GitHub Pages (.github/workflows/pages.yml)
    content/recipes/*.md                # tested .squint recipes (cargo-squint-ra/tests/recipes.rs)
    sync.py                             # copies README, AGENTS, docs/, skills into content/docs/ (generated)
    templates/, static/style.css        # Zola 0.23: Tera 2 templates (no macros; partials via include)

  .github/workflows/ecosystem.yml       # weekly ecosystem data regeneration + PR
  .github/workflows/pages.yml           # build the site on PRs, publish it from main
```

## How to build and test

```sh
# Build everything
cargo build --workspace

# Run the tool on this repo itself
cargo run -p cargo-squint

# Run the tool on another crate
cargo run -p cargo-squint --manifest-path /path/to/other/Cargo.toml

# Run tests
cargo test --workspace

# Run only cargo-squint tests (includes CLI + fixtures)
cargo test -p cargo-squint

# Regenerate ecosystem data (needs network; runs in CI weekly)
cargo run -p modernize-ecosystem
```

## Key architecture facts

### Rules are data, not code

Built-in rule packs live in `cargo-squint/rules/*.toml`. Each rule has: `id`, `kind`, `category`, `message`, `level`, `plan`, `crate`/`version`, `paths`/`names`, `since_rust`, `owner` (method rules: `crate::Type`/`crate::Trait` that defines the method, checked by a type-aware resolver; on a `pattern` rule, typed runs drop matches on another type, e.g. `Result::map_or` for `rusty/is-none-or`), `on` (attribute rules: only on these items, e.g. `["trait"]`), `symbol` (symbol rules: `crate::module::Type::method`, `crate::` for the current package), `argument`/`values`/`prefer` (a call's argument index or an attribute's key, the values to flag, the one to use), and optional auto-fix fields (`rename`, `replace_with`, `replace_call`, `drop_prefix`, `remove_use`, `fix` = safe/dangerous). Project rules can go in a `.squint` file (cascades like `.editorconfig`) or be passed with `--rules FILE`.

Rule `kind` values: `path`, `method`, `symbol`, `macro`, `attribute`, `extern-crate`, `dependency`, `edition`, `pattern`, `feature-gate`, `ecosystem`.

Rule paths (`owner`, `symbol`, `values`, `prefer`) match by crate (`std`/`core`/`alloc` are one), item name, and the other segments in order: `rand::Rng::gen` matches `rand::rng::Rng::gen` (`resolve::path_matches`).

`kind = "pattern"` rules name a built-in structural detector from `PATTERNS` in `src/scan.rs` (e.g. `let-else`, `inline-format-args`, `is-some-and`, `mem-take`). Detectors are Rust code in the `Scanner` visitor (`scan.rs`) plus rewrites in `rewrite.rs`.

### Levels and defaults

- `deny`/`warn`: worth acting on. Upgrades, std, deprecated, edition default to `warn`.
- `suggest`: opinion. Idiom and rusty default to `suggest`.
- `off`: disabled.
- CI: `cargo squint --fail-on warn --min-level warn` keeps opinions out of the gate.

### Fix safety

- `safe` fixes (behavior-preserving) are applied by `--fix`.
- `dangerous` fixes (version bumps, std replacements, API migrations, anything needing newer Rust) need `--dangerous`, which runs `cargo check` afterwards and reverts files that no longer compile.

### `.squint` config files

A `.squint` in any folder configures that folder and below (cascades, deeper wins). Example:

```toml
root = true                                 # ignore config from ancestor folders
[rules]
"rusty/*" = "off"                           # no opinions here
"rand/*" = "deny"                           # but this one is mandatory
"Edition 2024" = "suggest"
```

Project rules (`[[rule]]` tables) can also be defined in a `.squint` file. They cascade too: a deeper `.squint` defining the same `id` replaces the rule (or a built-in) below it, and `root = true` hides rules from above (`Config::visible`).

## Common agent tasks and how to approach them

### Adding a new rule

1. Pick a `kind` (`path`, `method`, `pattern`, etc.) and an `id` like `crate/thing`.
2. Add the rule to the appropriate `cargo-squint/rules/*.toml` pack, or to a `.squint` file for project-scoped rules.
3. For `pattern` kinds, add the detector name to `PATTERNS` in `src/scan.rs` and implement it in the `Scanner` visitor; add the rewrite in `src/rewrite.rs`.
4. Add fixtures: old code in `tests/fixtures/legacy` (or `rusty-2019`), new code in `tests/fixtures/modern` (or `rusty-2026`). Fixtures must stay finding-free.
5. Validate on real code: run against a few large crates and check hits are genuine.
6. Source every rule from the crate's CHANGELOG, deprecation attributes, or upgrade guide, and cite it in `docs`.

See `squint-battery-pack/skills/writing-squint-rules/SKILL.md` for the full skill.

### Adding a recipe to the docs site

1. Add `site/content/recipes/<slug>.md` with front matter (`title`, `description`, `date`, `weight`, `[taxonomies] topics`).
2. Label each file block on its first line (`# src/legacy/.squint`, `// src/lib.rs`) and add a `# findings` block (`FILE:LINE LEVEL RULE  OLD → NEW`); line numbers count the label line as line 1.
3. `cargo test -p cargo-squint-ra --test recipes` must pass; `python3 site/sync.py && (cd site && zola build)` must build.

### Running a modernization pass on an external crate

1. `cargo squint --format json > modernize.json` to survey.
2. Work one plan at a time: std replacements and unmaintained crates first, then dependency upgrades, then the edition.
3. `cargo squint --only "<plan>" --diff --dangerous` to preview, then `--fix` or `--dangerous`.
4. `cargo check --all-targets && cargo test`. Fix fallout before moving on.
5. Drop now-unused dependencies. Commit with the plan name.

See `squint-battery-pack/skills/modernize-crate/SKILL.md` for the full skill.

### Adding a new structural pattern detector

1. Add the name to `PATTERNS` in `src/scan.rs`.
2. Implement detection in the `Scanner` visitor (same file) — match syntax, not types.
3. Add the rewrite in `src/rewrite.rs` (span-based, preserves comments inside rewritten expressions).
4. Add a `[[rule]]` TOML entry referencing `pattern = "<name>"`.

## Conventions and gotchas

- **Edition 2024, rust-version 1.88** for the workspace. `cargo-squint-ra` and `cargo-squint-lsp` need 1.98 (the `ra_ap_*` crates) and declare it themselves; keep rust-analyzer out of the other crates so they keep 1.88. Don't raise `rust-version` without asking — it's a compatibility promise to downstream users, and a raise is a semver bump.
- **MSRV**: rules are judged against, most specific first, `msrv` in a `.squint` (cascades per folder), Clippy's `msrv` (`clippy.toml`/`.clippy.toml`, Clippy's lookup: `$CLIPPY_CONF_DIR`, else the crate folder and parents), then `rust-version`. `Package::rust_version` is that effective value, `Package::msrv_from` where it came from.
- **No type information by default**: method and symbol rules match by name, gated by imports and version. `cargo squint --typed` (or the LSP) checks them against real types through `cargo-squint-ra`; pattern detectors stay syntactic — they can't tell `Option::map_or` from another type's `map_or`, which is why they're opinions — unless the rule names an `owner`, which typed runs check.
- **No glob-import resolution**: paths are resolved through explicit `use` imports only.
- **Macro bodies**: only expression-list or statement macros are scanned (e.g. `println!`, `vec!`, `assert!`). Bodies like `lazy_static! { static ref … }` aren't scanned.
- **Changelogs**: each published crate (`cargo-squint`, `squint-battery-pack`, `modernize-battery-pack`) has a `CHANGELOG.md` (Keep a Changelog). Add user-visible changes under `## [Unreleased]`; a release renames that section to the version and date.
- **Markdown is formatted with dprint** (`dprint.json`): run `dprint fmt` after editing docs; CI checks it. `site/content` is excluded (recipe line numbers, generated docs).
- **`--fix` refuses a dirty working tree** unless `--allow-dirty` (or `--allow-no-vcs` outside git).
- **`--dangerous` reverts files** that don't compile after `cargo check`; read the "Reverted" line for files needing hand migration.
- **A finding with a non-null `fix` is mechanical.** A finding with only `suggestion`/`message` needs judgment.
- **Beta-only APIs**: findings for APIs on the beta channel are shown, capped at `suggest` until stable.
- **Ecosystem data is generated**: `rules/ecosystem.toml` is built by `modernize-ecosystem`, not hand-written. It records maintenance status (RustSec, archived, deprecated, yanked, vulnerable, at-risk) and scored successors.

## Relevant skill files

- `squint-battery-pack/skills/modernize-crate/SKILL.md` — drive a modernization pass plan by plan, keeping the build green.
- `squint-battery-pack/skills/writing-squint-rules/SKILL.md` — teach `cargo squint` a new migration in TOML.
- `squint-battery-pack/skills/research-crate-modernization/SKILL.md` — research how Rust crates have modernized and compile findings for cargo-squint rule authors.
- `.agents/skills/rust-best-practice/SKILL.md` — general Rust best practices.
- `.agents/skills/application-errors/SKILL.md` and `.agents/skills/library-errors/SKILL.md` — error handling with anyhow/thiserror.
- `.agents/skills/find-crate-source/SKILL.md` — find sources for a Rust crate from crates.io.

## Documentation

- `README.md` — full user guide: usage, levels, `.squint` files, rule packs, limitations.
- `docs/RESEARCH.md` — the 2019-vs-2026 study behind the `rusty` rules, with real before/after examples.
