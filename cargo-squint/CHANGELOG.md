# Changelog

All notable changes to `cargo-squint` are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `--changed-since REF`: only findings on lines changed since the merge base with `REF` (uncommitted changes included). It narrows `--fail-on` and fixes too, so a pull request answers for what it touched.
- `--format github`: GitHub Actions annotations (workflow commands). No token needed, so they work for pull requests from forks.
- `--format github-review`: a pull request review for `gh api …/pulls/N/reviews --input -`, one comment per finding, with a `suggestion` block when the rewrite's lines are all in the diff. Needs `--changed-since`.

## [0.2.2] - 2026-12-24

### Added

- Rust 1.101:
  - `walk/into-ok`: `match r { Ok(v) => v, Err(e) => match e {} }` and `r.unwrap_or_else(|e| match e {})` → `r.into_ok()`, and the mirror → `into_err()`. Dangerous fix: `into_ok` takes `Infallible`, not your own empty enum, and syntax can't tell them apart.
  - `walk/slice-split-once`: `s.iter().position(p).map(|i| (&s[..i], &s[i + 1..]))` → `s.split_once(p)`, and `rposition` → `rsplit_once`. Safe fix.
  - `std/unwrap-infallible` and `std/unwrap-infallible-dep`: the `unwrap-infallible` crate's `unwrap_infallible()` → `into_ok()`.
  - `std/vec-from-elem`: `std::vec::from_elem(x, n)`, deprecated in 1.101 → `vec![x; n]`.
  - A `Walk: Rust 1.100–1.109` band.

- Detectors for one-call replacements, by release. None of the fixes apply inside a function named like the replacement (`fn flatten(..) { ..flat_map(|n| n) }`), which is how the replacement is often defined, and where the fix would call itself.
  - `walk/flat-map-identity`: `.flat_map(|x| x)` → `.flatten()` (1.29). Safe fix.
  - `walk/eprintln`: `writeln!(io::stderr(), …).unwrap()` → `eprintln!(…)` (1.19), and `write!` → `eprint!`, `io::stdout()` → `println!`/`print!`. Safe fix for the `unwrap`/`expect` forms, which panic either way; `let _ = writeln!(…)` is left alone.
  - `walk/dotdotdot-range`: `a...b` range patterns → `a..=b` (1.26; an error in edition 2021). Safe fix.
  - `walk/find-map`: `.filter_map(f).next()` → `.find_map(f)` (1.30). Safe fix.
  - `walk/tau`: `2.0 * PI` → `TAU` (1.47), when `PI` resolves to std's. Safe fix.
  - `walk/stream-position`: `seek(SeekFrom::Current(0))` → `stream_position()` (1.51), with `owner = std::io::Seek`. Safe fix; not before `.await`.
  - `walk/int-bits`: `size_of::<u32>() * 8` → `u32::BITS as usize` (1.53). Safe fix.
  - `walk/abs-diff`: `if a > b { a - b } else { b - a }` → `a.abs_diff(b)` (1.60). Suggestion only.
  - `walk/ilog2`: `63 - x.leading_zeros()` → `x.ilog2()` (1.67). Suggestion only: a mismatched width compiles either way.
  - `walk/div-ceil`: `(a + b - 1) / b` and `(a + 7) / 8` → `a.div_ceil(b)` (1.73). Dangerous fix: unsigned integers only.
  - `walk/file-create-new`: `OpenOptions::new().write(true).create_new(true).open(p)` → `File::create_new(p)` (1.77). Safe fix.
  - `walk/get-or-insert-default`: `get_or_insert_with(Default::default)` → `get_or_insert_default()` (1.83), with `owner = Option`. Safe fix.
  - `walk/cfg-boolean`: `cfg(any())` / `cfg(all())` → `cfg(false)` / `cfg(true)` (1.88) in `#[cfg]`, `#[cfg_attr]` and `cfg!`. Safe fix.

- New detectors:
  - `walk/assert-matches`: `assert!(matches!(x, P))` → `assert_matches!(x, P)` (1.96). The fix adds `use std::assert_matches;`, since the macro isn't in the prelude.
  - `std/core-error`: `#[cfg(feature = "std")] impl std::error::Error` → an ungated `impl core::error::Error` (1.81). Suggestion only.
  - `walk/range-contains`: `x >= lo && x < hi` → `(lo..hi).contains(&x)` (1.35), and `x < lo || x > hi` → `!(lo..=hi).contains(&x)`. Safe fix; bounds must be literals or constants.
  - `walk/io-read-to-string`: `let mut s = String::new(); r.read_to_string(&mut s)?;` → `std::io::read_to_string(r)?` (1.65). Safe fix when the string is then returned.
  - `walk/first-chunk`: `buf[..4].try_into().unwrap()` → `*buf.first_chunk::<4>().unwrap()` (1.77). Suggestion only.
  - `rusty/cell-update`: `c.set(c.get() + 1)` → `c.update(|v| v + 1)` (1.88), with `owner = core::cell::Cell`. It leaves `KEY.with(|c| c.set(c.get() …))` to `rusty/local-key-update`.
  - `rusty/local-key-accessor`: `KEY.with(|c| c.get())` → `KEY.get()`, and likewise `set`, `take`, `replace`, and `*c.borrow_mut() = v` → `KEY.set(v)` (1.73), with `owner = std::thread::LocalKey`.
  - `rusty/map-or-default`: `map_or(Default::default(), f)` / `map_or_else(String::new, f)` → `map_or_default(f)` (1.98).
  - `walk/manual-strip`: `if s.starts_with(p) { &s[p.len()..] }` → `strip_prefix` (1.45), and `ends_with` → `strip_suffix`. Suggestion only.
  - `walk/slice-fill`: `for x in s.iter_mut() { *x = 0; }` → `s.fill(0)` (1.50), for a literal, `None` or constant. Commented loops get no fix.
  - `walk/question-mark`: `match o { Some(x) => x, None => return None }` and `if let Some(x) = o { x } else { return None }` → `o?` (1.22), and `Ok(x) => x, Err(e) => return Err(e)` (also `e.into()`, `From::from(e)`) → `r?` (1.13). Safe fix; skipped in `const fn`s and `const` initializers, where `?` isn't allowed. No fix for a `match` with comments in it, a borrowed scrutinee, or the `Result` form inside a closure, where `?` would leave the error type to inference.
  - `walk/fs-read-write`: `File::open(p)?` + `read_to_string`/`read_to_end` into a new buffer → `fs::read_to_string(p)?` / `fs::read(p)?`, and `File::create(p)?.write_all(b)?` → `fs::write(p, b)?` (1.26). Safe fix when both calls handle errors the same way. `walk/io-read-to-string` leaves these to it.
  - `walk/ip-constants`: `Ipv4Addr::new(127, 0, 0, 1)` → `Ipv4Addr::LOCALHOST`, and `UNSPECIFIED`, `BROADCAST`, `Ipv6Addr::LOCALHOST`/`UNSPECIFIED` (1.30). Safe fix.
  - `walk/map-into-keys`: `m.into_iter().map(|(k, _)| k)` → `m.into_keys()`, and `into_values()` (1.54), when the file declares `m` as a map, since a `Vec` of pairs reads the same.
  - `walk/c-str-literal`: `CStr::from_bytes_with_nul(b"foo\0").unwrap()` and `unsafe { CStr::from_bytes_with_nul_unchecked(b"foo\0") }` → `c"foo"` (1.77, edition 2021). Safe fix.
- A `Walk: Rust 1.90–1.99` band.
- Rules for crates std replaced in Rust 1.85–1.98: futures' `noop_waker`/`noop_waker_ref` → `Waker::noop()` (1.85, with a fix), `dirs::home_dir`/`home::home_dir` → `std::env::home_dir` (1.87), `fs2`/`fs4` file locking → `File::lock` (1.89), `cfg_if!` → `cfg_select!` (1.95), the `assert_matches` crate → std's `assert_matches!` (1.96), and `itoa::Buffer` → `NumBuffer` (1.98), with dependency rules for `cfg-if`, `assert_matches`, `fs2` and `itoa`.
- `std/cstr-macro` and `std/cstr-dep`: the `cstr` crate's `cstr!(foo)` → `c"foo"` (1.77, edition 2021).
- `walk/pin-mut-futures`: `futures::pin_mut!` and `tokio::pin!` → `std::pin::pin!` (1.68). Only `pin-utils` was covered before.
- `deprecated/cargo-clippy-feature`: Clippy stopped setting `feature = "cargo-clippy"` in 1.83, so `cfg_attr(feature = "cargo-clippy", allow(…))` no longer does anything.

### Changed

- Feature-gate data is regenerated from the 1.102 beta: `#![feature(optimize_attribute)]`, `slice_split_once`, `unwrap_infallible`, `cstr_display` and the rest of 1.101's are flagged as stable, and 1.102's (`int_from_ascii`, `float_bits_const`, `titlecase`, …) as on beta.

### Fixed

- `rusty/let-else` no longer suggests `let Some(x) = o else { return None };` for a `None => return None` arm, which is `o?`.
- `cargo install --locked` no longer warns about yanked `serde` 1.0.229: the lockfile is on 1.0.230.

## [0.2.1] - 2026-12-23

### Added

- `on` for `attribute` rules: flag the attribute only on these items (`on = ["trait"]`; items are `const`, `enum`, `extern`, `extern-crate`, `fn`, `impl`, `macro`, `mod`, `static`, `struct`, `trait`, `type`, `union`, `use`).
- `owner` on `pattern` rules: typed runs (`--typed`, the language server, the agent hook) drop matches whose method belongs to another type.
- Ecosystem data can say which versions a status doesn't apply to (`unaffected = [">= 0.17"]`), taken from the RustSec advisory's `patched` and `unaffected` ranges. Files passed with `--ecosystem` may use it too.
- `remote::query_daemon`: ask the shared daemon with editor buffers in place of the files on disk (used by `cargo-squint-lsp`).

### Fixed

- Unmaintained and vulnerable statuses only apply to the versions their advisory covers. `ring` 0.17 is no longer reported as unmaintained (RUSTSEC-2025-0010 covers versions before 0.17), nor `hickory-proto` 0.26 as vulnerable; 19 crates in the built-in data are affected.
- `std/async-trait` no longer flags `impl` blocks. An impl must match its trait, so an impl of another crate's `#[async_trait]` trait (tower-lsp's `LanguageServer`) has to keep the attribute; the rule now flags trait declarations only.
- `rusty/is-none-or` is dropped in typed runs when `map_or` is `Result`'s, which has no `is_none_or`.
- Nested crates listed in `[workspace] exclude` are no longer reported as "not workspace members and were not analyzed".
- Source files are scanned in path order, so findings come out in the same order on every filesystem.

## [0.2.0] - 2026-12-23

### Added

- `cargo squint json`: the report for agents. Fix edits carry exact positions (`start`/`end` line and column, `start_byte`/`end_byte`), and a top-level `typed` field says what checked types (`shared`, `helper` or `off`). Types are used automatically when a daemon or language server is already warm.
- `cargo squint daemon`: one per-user daemon (`cargo-squint-ra --daemon`) that keeps rust-analyzer warm for every workspace on the machine, in one database, so the standard library and shared dependencies are loaded once. A workspace is loaded the first time a run asks about it and reloaded when its `Cargo.lock` changes. `--status` lists what's loaded.
- `cargo squint hook`: a `PostToolUse` hook (`--format symposium` or `claude`) that returns an edited Rust file's findings to the agent as context. It stays silent for other files, clean files and errors, and always exits 0.
- `--no-typed` turns off the automatic use of a warm resolver.
- MSRV from Clippy: rules are judged against `msrv` in a `.squint` (cascades per folder; `root = true` cuts it), then Clippy's `msrv` (`clippy.toml` / `.clippy.toml`, found the way Clippy finds it), then `rust-version`. Notes, the human header and the JSON report (`msrv`) say where the number came from.

### Changed

- A malformed `msrv` in a `.squint` stops the run and names the file.

## [0.1.0] - 2026-12-23

First release on crates.io. The project was called `cargo-modernize` before.

### Added

- A syntax pass over every file (`syn`): rules matched against resolved imports, reported like rustc, with rewrites applied like rustfmt (`--fix` for safe ones, `--dangerous` for the rest, checked with `cargo check` and reverted when they don't compile).
- Built-in rule packs: crate upgrades (rand, ring, chrono, clap, tokio, …), std replacements, deprecated std APIs, unmaintained and vulnerable crates (ecosystem data generated weekly from RustSec, crates.io and GitHub), edition migrations, stable feature gates, and idioms by Rust release (`rusty`, `walk`).
- `.squint` files: per-folder levels and project rules that cascade like `.editorconfig`; a deeper file can redefine a rule's `id`, and `root = true` ignores what's above.
- Project rules for exact items (`kind = "symbol"`), a call's argument or an attribute's value (`argument`, `values`, `prefer`), and methods by owner (`owner`).
- `--typed`: settle method and symbol rules with real types through `cargo-squint-ra`, borrowing a running language server's rust-analyzer when there is one.
- Old syntax that `syn` rejects (bare `Fn()` trait objects, anonymous parameters, `await` as a name) is patched in memory so those files are still scanned; every run reports how much source it couldn't scan.
- Output formats `human`, `plans` and `json`; `--explain <rule>` shows real-world examples; `--fail-on` and `--min-level` for CI.

[Unreleased]: https://github.com/AndyGauge/cargo-squint/compare/cargo-squint-v0.2.2...main
[0.2.2]: https://github.com/AndyGauge/cargo-squint/compare/cargo-squint-v0.2.1...cargo-squint-v0.2.2
[0.2.1]: https://github.com/AndyGauge/cargo-squint/compare/5438ed164b2f695708d0c23f59a4f8c882d0ba1a...cargo-squint-v0.2.1
[0.2.0]: https://github.com/AndyGauge/cargo-squint/tree/5438ed164b2f695708d0c23f59a4f8c882d0ba1a/cargo-squint
[0.1.0]: https://github.com/AndyGauge/cargo-squint/tree/796b022777430bc70eb0f7f04658cc7dd493f5c5/cargo-squint
