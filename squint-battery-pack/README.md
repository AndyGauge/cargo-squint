# squint-battery-pack

Bring an existing crate up to date with the Rust ecosystem. A [battery pack](https://crates.io/crates/battery-pack) built around **`cargo squint`**, a static analyzer that is ecosystem-wide where clippy is crate-local:

- **Upgrade plans.** "Here is rand 0.8 → 0.10 for your code": every call site that hits a renamed or removed API, grouped into one plan, with auto-fixes where the change is mechanical.
- **Now in std.** `lazy_static!` → `LazyLock`, `num_cpus` → `available_parallelism`, `crossbeam::scope` → `std::thread::scope`, `byteorder` → `from_be_bytes`, `once_cell`, `atty`, `maplit`, `memoffset`, and more. Each suggestion is gated on your `rust-version`.
- **Unmaintained crates.** `error-chain`, `failure`, `tempdir`, `memmap`, `structopt`, `dotenv`, …
- **Edition work.** 2015 idioms (`extern crate`, `#[macro_use]`) and 2024 hazards (`env::set_var`).

## Quick start

```sh
cargo install --locked cargo-squint
cargo squint            # report
cargo squint --fix      # apply renames + version bumps, then re-check
cargo bp add squint     # add the modern replacements this pack curates
```

Recipes for configuring it per folder with `.squint` files: <https://andygauge.github.io/cargo-squint/>.

## For agents

The pack is also a [Symposium](https://symposium.dev) plugin (`Symposium.toml`). Once Symposium enables it (it offers to when your project depends on the pack, or `symposium use squint-battery-pack`), every time your agent edits a Rust file it gets that file's `cargo squint` findings back as context: rule, message, and the fix when there is one. Clean files add nothing. The hook uses the `cargo-squint` on your PATH (`cargo install --locked cargo-squint`) and does nothing without it. Run `cargo squint daemon` to have the findings checked against real types too.

The agent skills (`skills/`) teach an agent to run a modernization pass plan by plan and to write new rules.

## What the pack adds

| feature   | crates                     | replaces                       |
|-----------|----------------------------|--------------------------------|
| (default) | `anyhow`, `thiserror`      | `error-chain`, `failure`       |
| `cli`     | `clap` (derive)            | `structopt`, clap 2/3          |
| `fs`      | `tempfile`, `memmap2`      | `tempdir`, `memmap`            |
| `random`  | `rand` 0.10                | rand 0.8 / 0.9                 |

The pack doesn't add `lazy_static`, `once_cell`, `num_cpus`, `byteorder`, or `atty`: std covers those now.

## Agent skills

- `skills/modernize-crate`: drive a modernization pass plan by plan, keeping the build green.
- `skills/writing-squint-rules`: teach `cargo squint` a new migration in TOML.

## License

MIT OR Apache-2.0
