# cargo squint

A Rust linter that's as fast as a syntax check and as precise as a type check, by doing each only where it pays.

Most linters pick one model. Syntactic tools parse each file and match patterns: milliseconds per file, but they can't tell `Option::map_or` from your own type's `map_or`. Type-aware tools (Clippy, rust-analyzer diagnostics) know exactly what every call resolves to, but they need a compiled or fully analyzed crate first: seconds to minutes, and gigabytes of memory.

`cargo squint` is a hybrid. Every file goes through a fast syntactic pass. Only the handful of findings that need types to be sure are sent to rust-analyzer, which answers from a warm, shared instance, so the type-aware part costs milliseconds per edit instead of seconds per run.

![In Zed: a deprecated `trim_left` is flagged the moment it's pasted, fixed from the quick-fix menu, then undone and redone](docs/media/quick-fix.gif)

_In Zed: `name.trim_left()` is flagged as soon as it's pasted (types confirm it's `str`'s method), the quick fix makes it `trim_start`, and undo/redo bring the problem back and fix it again. Each typed check takes about 3 ms._

```
        every file                      a few spans                     one warm instance
┌──────────────────────────┐   ┌───────────────────────────────┐   ┌──────────────────────────┐
│ syntax pass (syn)        │──▶│ typed pass (rust-analyzer)    │◀──│ shared: LSP ⇄ CLI socket │
│ parse, resolve imports,  │   │ only findings marked "needs   │   │ or a helper kept for the │
│ match rules              │   │ types"; batched per file,     │   │ whole run                │
│ ~0.4 ms per keystroke    │   │ parallel; ~3 ms per keystroke │   │                          │
└──────────────────────────┘   └───────────────────────────────┘   └──────────────────────────┘
```

## Why a hybrid

|                                    | syntax only     | type-aware only         | hybrid (`cargo squint`)                          |
| ---------------------------------- | --------------- | ----------------------- | ------------------------------------------------ |
| per keystroke                      | sub-millisecond | needs a warm analyzer   | 0.4 ms syntax; 2–4 ms with types                 |
| whole crate, cold                  | ~150 ms         | seconds (build or load) | ~150 ms; types load only if a finding needs them |
| `Cache::fetch` vs `Backend::fetch` | guesses by name | exact                   | exact, checked only where names are ambiguous    |
| a call through a type alias        | missed          | found                   | found                                            |
| peak memory, `sqlx-postgres`       | 28 MB           | 1.4 GB (rust-analyzer)  | 28 MB; 1.3 GB for types, loaded once and shared  |

Measured on one machine (Apple Silicon, 12 threads) while building this; the numbers are reproducible with the tests below, not a benchmark suite. On `sqlx-postgres` (20k lines, ~200 dependencies): the syntax pass takes ~140 ms, a typed CLI run that loads rust-analyzer itself takes ~2.8 s, and the same run with the language server already open takes **0.16 s**. In the editor, a keystroke to updated typed diagnostics is ~3.3 ms.

Memory is peak resident size from `/usr/bin/time -l` on the same crate. The syntax pass peaks at **28 MB**. Stock rust-analyzer (`rust-analyzer analysis-stats`, the full analysis an editor works toward) peaks at 1.4 GB. The typed pass is rust-analyzer too, so it costs about the same (1.3 GB with `cargo-squint-ra` loading it alone; it skips type inference for bodies no finding asks about). The hybrid doesn't make types cheaper. It saves memory in two ways: a run that types can't change stays at 28 MB, and when types are needed, one instance serves the editor, the CLI and agents, for every workspace (below). An editor running its own rust-analyzer next to `cargo-squint-lsp` still holds two copies.

### How the typed pass stays cheap

- **Lazy.** The syntax pass marks findings that need types (`resolve_at` positions). No marks, no rust-analyzer: most runs never load it.
- **Narrow.** rust-analyzer answers only at those positions, never for the whole crate. Queries are batched per file and answered on parallel database snapshots.
- **Warm-up in dependency order.** Name resolution for the queried crates and their dependencies is built on a work queue as soon as each crate's dependencies are done, with impl tables off the critical path. The floor is `core`'s own name resolution (~0.75 s), paid once per process.
- **Shared.** The language server keeps rust-analyzer warm and answers other processes over a private Unix socket, so `cargo squint --typed` borrows it instead of loading a second copy. With no server running, the CLI starts one helper (`cargo-squint-ra --stdio`) and keeps it for every pass of `--fix`.
- **Incremental.** In the editor, each edit updates rust-analyzer's database; only bodies that changed are re-inferred. Bursts of edits are applied together, and only the newest request per file is answered.

### Why it's sound

The typed pass only ever removes findings it can disprove, or confirms ones the syntax pass couldn't prove on its own. A finding the analyzer can't settle stays exactly as the syntax pass reported it. Findings that exist only because types might confirm them (a call in a file that never names the trait) are dropped unless they are confirmed. So `--typed` is never noisier than a plain run, and a missing or failing analyzer degrades to the syntax result, not to wrong answers.

## Usage

```sh
cargo install --locked cargo-squint
cargo squint                       # rustc-style diagnostics with suggested rewrites
cargo squint --typed               # settle method and symbol rules with real types
cargo squint json                  # the report as JSON for agents; typed when a daemon is warm
cargo squint daemon                # one warm rust-analyzer for every workspace you open
cargo squint --diff                # preview the safe rewrites as a diff (exit 1 if any)
cargo squint --fix                 # apply safe, behavior-preserving rewrites
cargo squint --dangerous           # apply everything it can, then `cargo check` and revert what broke
cargo squint --only rand --dangerous   # one plan at a time
cargo squint --format plans        # grouped by plan instead of rustc-style
cargo squint --category rusty      # upgrade | std | deprecated | edition | idiom | rusty
cargo squint --min-level warn      # hide opinions
cargo squint --fail-on warn        # CI: exit 2 on warn or deny (default: deny only)
cargo squint --changed-since main  # CI: only lines changed since main (see In CI)
cargo squint --explain rusty/let-else   # rationale + real-world before/after
cargo squint --format json         # for tools and agents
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

`--typed` needs rust-analyzer: a running `cargo-squint-lsp` for the workspace, or the helper (`cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint-ra`; needs Rust 1.98). The CLI itself builds on Rust 1.88 and never links rust-analyzer.

### One daemon for every workspace

`cargo squint daemon` keeps rust-analyzer warm without an editor, for every workspace on your machine at once. It loads a workspace the first time any `cargo squint` run asks about it and keeps it. All workspaces live in one rust-analyzer database, so what they have in common (the standard library, and dependencies at the same version and features) is loaded and analyzed once:

|                                               | memory   |
| --------------------------------------------- | -------- |
| `project-rules` fixture alone                 | 540 MB   |
| …and `sqlx-postgres` added to the same daemon | 1,127 MB |
| the two in separate processes                 | 1,828 MB |

A run that can't wait (`cargo squint json`, the agent hook) only uses a workspace the daemon has already loaded; asking about a new one starts its load, so the next run is typed. An explicit `--typed` waits for the load. A workspace whose `Cargo.lock` changes is reloaded. `cargo squint daemon --status` lists what's loaded. The daemon is `cargo-squint-ra` (Rust 1.98); the CLI starts it.

### For agents

`cargo squint json` is the report for tools and agents: every finding with its rule, level and message, each fix's edits with exact positions (line, column and byte offsets), and a top-level `typed` saying whether types were checked (`shared`, `helper` or `off`). A finding with a `fix` is mechanical; one without needs judgment (`cargo squint --explain <rule>` gives the rationale and examples).

`cargo squint hook` is a PostToolUse hook: after an agent edits a Rust file, it prints that file's findings as context for the agent, and nothing if the file is clean. It reads Symposium's hook format (any agent Symposium drives) or Claude Code's (`--format claude`), takes a fraction of a second, uses types when a daemon is warm, and always exits 0. `squint-battery-pack` declares it for [Symposium](https://symposium.dev), so adding the pack (with `cargo-squint` installed) wires it up.

### In CI

`--changed-since REF` keeps only the findings on lines changed since the merge base with `REF`, so a pull request answers for what it touched, not for the whole crate. It narrows `--fail-on` (and `--fix`) too. Two formats speak GitHub:

- `--format github` prints [workflow commands](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-commands): annotations on the pull request's changed files. They need no token, so they work on pull requests from forks. GitHub shows at most 10 warnings and 10 errors per step.
- `--format github-review` prints a pull request review for `gh api …/pulls/N/reviews --input -`. Each finding is a comment on its line; a rewrite whose lines are all in the diff is a ` ```suggestion ` block the author can commit with one click, and any other rewrite is shown as a diff. It needs `--changed-since`, since GitHub rejects comments outside the diff.

```yaml
on: pull_request
jobs:
  squint:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      pull-requests: write
    steps:
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.event.pull_request.head.sha }} # line numbers of the branch, not the merge commit
          fetch-depth: 0 # the base, for the merge base
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install --locked cargo-squint
      - name: Suggest rewrites
        # A fork's token can't comment; the annotations below still reach it.
        if: github.event.pull_request.head.repo.full_name == github.repository
        env:
          GH_TOKEN: ${{ github.token }}
          BASE: origin/${{ github.base_ref }}
          REVIEWS: repos/${{ github.repository }}/pulls/${{ github.event.pull_request.number }}/reviews
        run: |
          cargo squint --no-typed --changed-since "$BASE" --fail-on off --format github-review > review.json
          if [ "$(jq '.comments | length' review.json)" -gt 0 ]; then gh api "$REVIEWS" --input review.json; fi
      - name: Gate
        env:
          BASE: origin/${{ github.base_ref }}
        run: cargo squint --no-typed --changed-since "$BASE" --min-level warn --fail-on warn --format github
```

`--no-typed` keeps CI from looking for rust-analyzer. Each push posts a new review on the lines it still flags.

### In the editor

`cargo-squint-lsp` publishes diagnostics on every edit: the syntax pass first, then the typed pass, waiting up to 250 ms for typed verdicts so ambiguous findings don't flash on and off. The repository includes a Zed extension (`zed-extension/`).

Language servers use the shared daemon: the first one starts it (`cargo-squint-lsp --daemon`, detached), and every editor window, on any workspace, uses that one rust-analyzer along with your CLI runs. Requests carry the editor's unsaved buffers, which the daemon applies over the disk for that request only, so a CLI run still sees the saved files. A second workspace costs only the crates it doesn't share (the test fixtures: +1 crate, 0.4 s). The daemon exits after 30 minutes without requests (`CARGO_SQUINT_DAEMON_IDLE_SECS`); the next edit starts it again. `CARGO_SQUINT_DAEMON=0` gives each language server its own rust-analyzer instead, and `CARGO_SQUINT_TYPED=0` runs without one.

```sh
cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint-lsp
```

## Rules are data

Rules are TOML, not code: built-in packs ship in `cargo-squint/rules/`, and any folder can add or override rules in a `.squint` file. Each rule says how much evidence it needs. A path rule is exact from syntax alone (imports are resolved); a `method` or `symbol` rule matches by name and marks its findings for the typed pass.

### `.squint` files

A `.squint` file configures its folder and everything below it. Files cascade like `.editorconfig`: every `.squint` from the workspace root down to a file's folder applies, the deeper one wins, and `root = true` ignores everything above.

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

A rule whose replacement needs a newer Rust than your MSRV says so in a note, e.g. `needs rust-version >= 1.80 (MSRV 1.70, from clippy.toml)`, and its fix becomes dangerous. The MSRV is, most specific first:

1. `msrv = "1.75"` in a `.squint` file, for its folder and below (it cascades like everything else in `.squint`);
2. Clippy's `msrv`, from `clippy.toml` or `.clippy.toml`, found the way Clippy finds it (`$CLIPPY_CONF_DIR`, else the crate's folder and its parents), so the two tools agree;
3. `rust-version` in `Cargo.toml`.

Every rule has a default level: `deny`, `warn`, `suggest` (an opinion), or `off`. Findings for APIs that are only on the beta channel are capped at `suggest` until they reach stable.

### Your own rules

A `.squint` can define rules too (`[[rule]]` tables, the same schema as the built-in packs). They cascade like levels: a rule applies in its folder and below, a deeper `.squint` that defines the same `id` replaces it there (built-in rules included), and `root = true` hides the rules of the folders above.

`kind = "symbol"` names the exact item you mean: a method of a trait or type, a free function, a constant. Paths start with the crate (`crate::` for your own). Modules in between may be left out, so `rand::Rng::gen` matches `rand::rng::Rng::gen`; spell more of the path to be stricter.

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

This is where the hybrid model shows. Without types, a symbol rule matches by name where the file spells out the path or names the owner (`Backend`, `AtomicBool`), so a `Cache::fetch` in a file that also uses `Backend` is a false positive, and a call through a type alias that never names the trait is missed. With `--typed`, both are settled, and each finding says what it resolved to (``resolved to `shop::store::Backend::fetch` ``).

**[40 tested recipes for `.squint` files](https://andygauge.github.io/cargo-squint/recipes/)**: levels, cascading, deprecating your API, argument and attribute values, built-in rules, CI, and troubleshooting. Every recipe is a crate that CI builds and checks against the findings it shows.

### Built-in rules

The built-in packs (`cargo-squint/rules/`) cover changes that are easy to miss across a dependency tree:

| pack                                     | checks                                                                                                                                                                                                    |
| ---------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `upgrades`, `rand`, `ring`, `chrono`     | API changes across crate versions (rand 0.8 → 0.10, ring 0.17, clap 4, tokio 1, …), sourced from each crate's changelog                                                                                   |
| `std`                                    | crates std now covers (`lazy_static` → `LazyLock`, `num_cpus` → `available_parallelism`, …) and deprecated std APIs                                                                                       |
| `deprecated`, `ecosystem`, `maintenance` | unmaintained, archived, yanked or vulnerable dependencies and their successors: `deprecated` is hand-written, `ecosystem` is generated weekly by `modernize-ecosystem` from RustSec, crates.io and GitHub |
| `edition`, `features`                    | edition migrations, and `#![feature]` gates for features that are now stable                                                                                                                              |
| `rusty`, `walk`                          | newer idioms by Rust release (let-else, inline format args, `is_some_and`, …), one plan per release band                                                                                                  |

A rule applies only when its crate is a dependency at a matching (locked) version and its replacement's `since_rust` is available; if your `rust-version` is too low, the finding says so. Every pack, how ecosystem status and successors are scored, and the full rewrite tables: [docs/RULES.md](docs/RULES.md). The research behind the idiom rules: [docs/RESEARCH.md](docs/RESEARCH.md) and [docs/ECOSYSTEM-STUDY.md](docs/ECOSYSTEM-STUDY.md).

## Rewrites

|               | applied by    | examples                                                                                                                                                                     |
| ------------- | ------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **safe**      | `--fix`       | inline format args, let-else, `matches!`, `mem::take`, `u32::max_value()` → `u32::MAX`, `trim_left` → `trim_start`, `try!` → `?`, stable `#![feature]` gates, `extern crate` |
| **dangerous** | `--dangerous` | version bumps and their API migrations, std replacements, rewrites that syntax can't prove type-correct, and anything needing a newer Rust than your `rust-version`          |

Rewriting follows `cargo fix`: it refuses a dirty working tree (`--allow-dirty`, or `--allow-no-vcs` outside git), applies fixes in passes since one rewrite can expose another, runs rustfmt on files that were rustfmt-clean, and runs `cargo check` afterwards, reverting any file whose rewrites don't compile (`--no-verify` to skip). Rewrites are built from slices of your source, so comments inside a rewritten expression survive.

## Crates

| crate                                        | what                                                                                                                                                                            |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`cargo-squint`](cargo-squint)               | The `cargo squint` subcommand: the syntax pass, rule packs, `.squint` cascading, rewrites, and the client side of `--typed` (Rust 1.88)                                         |
| [`cargo-squint-ra`](cargo-squint-ra)         | The typed pass on rust-analyzer's `ra_ap_*` crates: lazy loading, dependency-ordered warm-up, batched parallel queries, the shared socket, and the `--stdio` helper (Rust 1.98) |
| [`cargo-squint-lsp`](cargo-squint-lsp)       | Language server: incremental two-pass diagnostics, and the warm instance the CLI borrows (Rust 1.98)                                                                            |
| [`modernize-ecosystem`](modernize-ecosystem) | Generator for the ecosystem data: latest versions, maintenance status with evidence, successor forks                                                                            |
| [`squint-battery-pack`](squint-battery-pack) | Battery pack (`cargo bp add squint`): the replacement crates the built-in rules recommend, plus agent skills                                                                    |

## Limitations

- Structural `pattern` detectors (`rusty/is-some-and` and friends) match syntax; they can't tell `Option::map_or` from another type's `map_or`, which is one reason they're opinions. The typed pass covers `method` and `symbol` rules, and `pattern` rules that name an `owner` (`rusty/is-none-or` is dropped on a `Result`).
- Paths, macros and attributes are resolved through imports, but not through glob imports, unless `--typed` settles them.
- Bodies of macros that aren't expression lists or statements (e.g. `lazy_static! { static ref … }`) aren't scanned.
- A type alias in a `symbol` rule matches when the impl itself is written through the alias (as std writes `impl AtomicBool`), not when the impl is on the underlying type.
- Old syntax that `syn` rejects but older rustc accepted (bare `Fn()` trait objects, anonymous parameters, `await` as a name, pre-1.0 forms) is patched in memory and re-parsed. Findings in those files keep their original positions but have no autofix. Files that still fail to parse, and nested crates that aren't workspace members, are skipped; every run reports how much (the last line of `human`/`plans` output, `coverage` in JSON).
- Files created after the language server started aren't known to its rust-analyzer until it restarts; their findings stay at the syntax result. If `Cargo.lock` changes, the shared instance declines and the CLI loads its own.

## Tests

`cargo test --workspace` runs the syntax pass's CLI tests, the typed pass against a fixture full of decoys (same-named methods on other types, calls through aliases and macros), an end-to-end language-server test that times keystrokes, and every recipe on the documentation site. To time a real crate in the editor path:

```sh
SQUINT_LSP_BENCH_FILE=/abs/path/src/file.rs SQUINT_LSP_BENCH_LINE=42 \
  cargo test --release -p cargo-squint-lsp --test typed bench -- --ignored --nocapture
```
