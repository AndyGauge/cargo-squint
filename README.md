# modernize

Ecosystem-wide modernization for Rust crates. Clippy tells you about your code; `cargo squint` tells you where the ecosystem has moved on. It works like an ESLint rule set: `warn`/`deny` for things you should act on, and `suggest` for opinions ("here's a newer way to be Rusty") that you're free to ignore.

```
▸ rand → 0.10  12 finding(s), 8 auto-fixable
  Cargo.toml:10:1  rand/upgrade
    │ rand = "0.8.5"
    = fix: 0.8.5 → 0.10
    = note: needs rust-version >= 1.85 (crate declares 1.70)
  src/main.rs:28:25  rand/thread_rng
    `rand::thread_rng()` was renamed `rand::rng()` and removed from the prelude (0.9).
    = fix: thread_rng → rng
▸ Now in std  7 finding(s)
  src/main.rs:19:1  std/lazy_static
    `lazy_static!` is replaced by `std::sync::LazyLock` (Rust 1.80).
  src/main.rs:24:15  std/num_cpus
    `num_cpus::get()` → `std::thread::available_parallelism()` (Rust 1.59).
```

| crate | what |
|---|---|
| [`cargo-squint`](cargo-squint) | The `cargo squint` subcommand: static analysis with `syn`, import-aware path resolution, and TOML rule packs |
| [`modernize-ecosystem`](modernize-ecosystem) | Generator for `rules/ecosystem.toml`: latest versions, maintenance status with evidence, and successor forks (RustSec, crates.io, GitHub) |
| [`squint-battery-pack`](squint-battery-pack) | Battery pack: the modern replacement crates, plus agent skills for running a modernization pass and writing rules |

## Usage

`cargo squint` reports like rustc and rewrites like rustfmt:

```sh
cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint
# or, from a checkout: cargo install --path cargo-squint
cargo squint                       # rustc-style diagnostics with suggested rewrites
cargo squint --diff                # preview the safe rewrites as a diff (exit 1 if any)
cargo squint --fix                 # apply safe, behavior-preserving rewrites
cargo squint --dangerous           # modernize everything it can, then `cargo check` and revert what broke
cargo squint --only rand --dangerous   # one plan at a time
cargo squint --format plans        # grouped by upgrade plan instead of rustc-style
cargo squint --category rusty      # upgrade | std | deprecated | edition | idiom | rusty
cargo squint --min-level warn      # hide opinions
cargo squint --fail-on warn        # CI: exit 2 on warn or deny (default: deny only)
cargo squint --explain rusty/let-else   # rationale + real-world before/after
cargo squint --format json         # for tools and agents
cargo squint --typed               # check method and symbol rules against real types (see below)
cargo squint --list-rules
```

```
note[rusty/matches-macro]: A `match` that only returns `true`/`false` is `matches!(x, Pat)`.
  --> src/main.rs:31:5
   |
31 |     match c {
   |     ^^^^^
   |
help: rewrite, applied by `cargo squint --fix`
   |
31 -     match c {
32 -         '0'..='9' => true,
33 -         _ => false,
34 -     }
31 +     matches!(c, '0'..='9')
   |
```

### Two tiers of rewrites

| | applied by | examples |
|---|---|---|
| **safe** | `--fix` | inline format args, let-else, `matches!`, `mem::take`, `io::Error::other`, `as_deref`, `u32::max_value()` / `std::u32::MAX` → `u32::MAX`, `#[derive(Default)]` + `#[default]`, `trim_left` → `trim_start`, `try!` → `?`, removing stable `#![feature]` gates, `extern crate`, and imports the prelude now covers |
| **dangerous** | `--dangerous` | version bumps and the API migrations that go with them (rand 0.8 → 0.10, ring, tokio, clap), `lazy_static!` → `LazyLock`, `once_cell` → std, `num_cpus::get()` → `available_parallelism()`, `crossbeam::scope` → `std::thread::scope`, `is_some_and` / `is_none_or` (syntax can't tell `Option` from `Result`), let chains, `bool::ok_or`, `LocalKey::update`, `#[non_exhaustive]` (an API change for your users), and any rewrite that needs a newer Rust than your `rust-version` |

Rewriting follows `cargo fix`:
- It refuses a dirty working tree unless you pass `--allow-dirty` (or `--allow-no-vcs` outside git).
- It applies fixes in passes, since one rewrite can expose another. Each fix is atomic, and fixes that overlap wait for the next pass.
- It runs rustfmt on files that were rustfmt-clean before (`--no-format` to skip).
- It runs `cargo check` and reverts any file whose rewrites don't compile (`--no-verify` to skip). If the project didn't build to begin with, verification is skipped with a warning.

Rewrites are built from slices of your source, so comments inside a rewritten expression survive. A rewrite that introduces a std item adds the `use` once (e.g. `use std::sync::LazyLock;`).

## Levels and `.squint` files

Every rule has a default level: `deny`, `warn`, `suggest` (opinion), or `off`. Upgrades,
std replacements, deprecations, and edition work default to `warn`; idioms and "rusty" rules default to
`suggest`. A few, like `rusty/expect-lint`, ship `off`, so you opt in.

Drop a `.squint` file in any folder to configure the files in it. Files cascade like
`.editorconfig`: every `.squint` from the workspace root down to the file's folder applies, and
the deeper one wins.

```toml
# src/legacy_api/.squint
[rules]                         # key: rule id, plan name, glob, or "*"
"rusty/*" = "off"               # no opinions in this folder…
"rusty/non-exhaustive" = "deny" # …except this one, which fails CI here
"Edition 2024" = "suggest"
```

```toml
# src/generated/.squint
root = true                     # ignore everything configured above this folder
[rules]
"*" = "off"
```

Findings for APIs that are only on the **beta** channel are shown, but capped at `suggest` until
they reach stable.

### Project rules

A `.squint` can also define rules (`[[rule]]` tables, same schema as the built-in packs). They
cascade like levels: a rule applies in its folder and below, a deeper `.squint` that defines the
same `id` replaces it there (built-in rules included), and `root = true` hides the rules of the
folders above.

Name the exact item you mean with `kind = "symbol"`: a method of a trait or type, a free function,
a constant. Paths start with the crate (`crate::` for your own). Modules in between may be left out,
so `rand::Rng::gen` matches `rand::rng::Rng::gen`; spell more of the path to be stricter.

```toml
# Deprecate a method of your own trait
[[rule]]
id = "store/fetch"
kind = "symbol"
category = "deprecated"
symbol = "crate::store::Backend::fetch"     # or a list
rename = "fetch_async"                      # optional fix
message = "`Backend::fetch` blocks; use `fetch_async`."

# Prefer one variant for an argument (0-based, as written: `a.store(v, order)`)
[[rule]]
id = "atomics/seqcst"
kind = "symbol"
category = "idiom"
level = "warn"
symbol = "std::sync::atomic::AtomicBool::store"
argument = 1
prefer = "std::sync::atomic::Ordering::SeqCst"   # flags any other `Ordering`; the fix uses this
# values = ["std::sync::atomic::Ordering::Relaxed"]   # or flag only these
message = "Store `READY` with `SeqCst`."

# Prefer one value for an attribute's `key = value`
[[rule]]
id = "serde/camel"
kind = "attribute"
category = "idiom"
names = ["serde"]
argument = "rename_all"
values = ["snake_case"]
prefer = "camelCase"
message = "API types are camelCase."
```

Without types, a symbol rule matches by name where the file spells out the path or names the owner
(`Backend`, `AtomicBool`) and can reach the crate, so a `Cache::fetch` in a file that also uses
`Backend` is a false positive, and a call through a type alias or generic that never names the
trait is missed. `--typed` settles both: every match must resolve to that exact item (and argument
value). It asks a running `cargo-squint-lsp` for the workspace, or else starts
`cargo-squint-ra` (`cargo install --path cargo-squint-ra`; needs Rust 1.98) and keeps it for
the whole run. Each finding then says what it resolved to.

## How it works

1. `cargo metadata --no-deps` for packages, editions, `rust-version`, and dependency requirements, plus `Cargo.lock` for resolved versions.
2. A rule applies only when its crate is a dependency at a matching version and the replacement's `since_rust` is available. If the declared MSRV is too low, it says so instead of staying quiet.
3. Every `.rs` file is parsed with `syn`. `use` trees are flattened into an alias map, so `use rand::distributions::Standard; Standard.sample(..)` resolves to `rand::distributions::Standard`. Renamed dependencies (`dice = { package = "rand" }`) are mapped back too. Common macro bodies (`println!`, `vec!`, `assert!`) are parsed and scanned as well.
4. `--fix` applies only mechanical edits: identifier renames at exact spans, and version bumps in `Cargo.toml`, including `workspace = true` dependencies.

## Abandoned crates and successors

`rules/ecosystem.toml` is generated data, not hand-written rules. `cargo run -p modernize-ecosystem` rebuilds it, and `.github/workflows/ecosystem.yml` does that weekly and opens a PR. For every crate RustSec flags as unmaintained or unpatched, plus the top N by downloads (and anything in `--crates` / `--lock`), it records:

- **Status, with evidence**, strongest signal first:
  - a RustSec `unmaintained` advisory
  - the maintainer's own marker: a `+deprecated` release, or a description saying deprecated/unmaintained
  - every version yanked
  - the GitHub repository archived, gone, or moved
  - an unpatched vulnerability
  - `at-risk`: no release in 3 years, no commits in 2, *and* unmet demand (an open "is this maintained?" issue or 15+ open issues). Quiet alone doesn't count; plenty of finished crates never need a release.
- **Successors, scored on evidence**:
  - named in the advisory (+3) or recommended in its text (+2)
  - a GitHub fork of the original that publishes a crate (+2)
  - a description like "maintained fork of …" (+2)
  - a release in the last 18 months (+1)
  - 20% or more of recent downloads between the two (+1)
  
  The top successor is *recommended* only if the advisory endorses it or its score is 5+. Otherwise successors are listed as candidates.
- **The latest version**, for "a newer major version exists" suggestions.

`cargo squint` reads this data offline. It uses the built-in snapshot, or a fresher file via `--ecosystem FILE` / `CARGO_SQUINT_ECOSYSTEM`. It reports direct dependencies with a status (`ecosystem/unmaintained`, `archived`, `deprecated`, `yanked` (deny), `vulnerable`, `at-risk` (suggest)), majors behind (`ecosystem/outdated`, suggest), and hard problems in **transitive** dependencies, with the chain from `Cargo.lock` (e.g. `syntect 3.3.0 → yaml-rust 0.4.3`). Crates with a hand-written rule (rand, ring, lazy_static, …) are skipped there, because that advice is more specific.

## Built-in rule packs (`cargo-squint/rules/`)

- **std.toml**: lazy_static, once_cell, num_cpus, atty/is-terminal, crossbeam scoped threads, byteorder, maplit, static_assertions, array-init, memoffset, matches, async-trait, deprecated std APIs (`std::u32::MAX`, `mem::uninitialized`, `ATOMIC_*_INIT`, `Error::description`, `PanicInfo`), `addr_of!` → `&raw`, `try!`
- **rand.toml**: 0.8 → 0.9 → 0.10 (from rand's CHANGELOG)
- **ring.toml**: 0.16 → 0.17 and APIs deprecated in 0.17 (checked against ring 0.17.14 source)
- **chrono.toml**: the deprecated panicking constructors and timestamp APIs (checked against chrono 0.4 source)
- **upgrades.toml**: thiserror 2, syn 1, clap 4, bitflags 2, hyper 1, tokio 1, base64 Engine API
- **deprecated.toml**: error-chain, failure, structopt, tempdir, memmap, dotenv, ansi_term, yaml-rust, serde_yaml, proc-macro-error, instant, rustc-serialize, difference, paste, async-std
- **edition.toml**: 2018 idioms, 2024 migration, `env::set_var` becoming `unsafe`
- **rusty.toml**: opinions with the release that enabled each one, mostly with real before/after examples. Inline format args (1.58), let-else (1.65), let chains (1.88), `is_some_and` / `is_none_or`, `as_deref`, `matches!`, `mem::take`, `io::Error::other`, `split_once`, `#[derive(Default)]` + `#[default]`, `#[non_exhaustive]`, trait upcasting (1.86), associated constants (`u32::MAX`, `char::from_u32`), `std::hint::black_box`, `bool::ok_or` (1.98), `LocalKey::update` / `fs::set_times` / `from_utf8_lossy_owned` (1.99), and on beta (1.100): `trim_prefix`, `Vec::from_fn`, `bool::toggle`, `mem::DropGuard`
- **walk.toml**: small steps from Rust 1.0 to today, one plan per release band (`Walk: Rust 1.0–1.29`, `1.30–1.49`, `1.50–1.59`, …). Move a crate one band at a time with `cargo squint --only "1.3" --diff --dangerous`, or silence the whole walk with `"walk/*" = "off"`. The old-idiom detectors (`is_empty`, field shorthand, `dyn`, `or_default`, `while let`, `.then`, `clamp`, …) live in `src/legacy.rs`; the rest are data-only rules for std moves and dependencies. The edition steps (`walk/edition-2018`, `walk/edition-2021`) come with a preview: on edition 2015, `extern crate` and `#[macro_use]` show up as suggestions with no fix, since they are still needed there. After the bump, `edition/extern-crate` and `edition/macro-use` take over with fixes.
- **maintenance.toml**: the rules that turn ecosystem data into findings, with their levels and plans
- **ecosystem.toml**: generated data (see above)
- **features.toml**: every stabilized language and library feature gate, up to the current beta, generated by `scripts/update-features.sh`. A `#![feature(x)]` for a stable feature is flagged.

The rules were researched against 2019 vs 2026 snapshots of eight long-lived projects. See [docs/RESEARCH.md](docs/RESEARCH.md). [docs/ECOSYSTEM-STUDY.md](docs/ECOSYSTEM-STUDY.md) records what the community recommended in 2015, 2018, 2021 and 2024, and the hit rates and detection failures of running the tool on 120 projects from those lists.

Add your own in a `.squint` file (scoped to its folder) or with `--rules FILE`. See `squint-battery-pack/skills/writing-squint-rules`.

## Limitations

- No type information by default: `method` and `symbol` rules match by name, gated by imports and version; `--typed` checks them against real types with rust-analyzer. Structural `pattern` detectors always match syntax only. For example, `rusty/is-some-and` can't tell `Option::map_or` from another type's `map_or`. That's one reason they're opinions.
- Paths, macros, and attributes are resolved precisely through imports, but not through glob imports.
- Bodies of macros that aren't expression lists or statements (e.g. `lazy_static! { static ref … }`) aren't scanned.
- Old syntax that `syn` 3 rejects but rustc 2015/2018 (and some pre-1.0 code) accepted is patched in memory and re-parsed: bare `Fn()` trait objects get `dyn`, anonymous trait parameters get `_:`, `await`/`async`/`dyn`/`try` used as names are renamed, `crate` visibility becomes `pub`, and pre-1.0 forms such as `proc() {}`, `box x`, `[T, ..N]`, `#[deriving]`, `v[]` and `x as u32 << 8` are rewritten. Findings in those files have positions in the original source but no autofix, and the coverage line says how many files this applies to.
- Files that still fail to parse and nested crates that aren't workspace members are skipped. Every run says how much: the last line of the `plans` and `human` output, and `coverage` in `--format json` (files and lines scanned and skipped, `skipped_pct`, the skipped files with their error, `unanalyzed_crates`).
