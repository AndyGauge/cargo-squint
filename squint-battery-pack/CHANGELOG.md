# Changelog

All notable changes to `squint-battery-pack` are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- The `writing-squint-rules` skill covers `on` for attribute rules and `owner` on pattern rules (`cargo-squint` after 0.2.0).

## [0.2.0] - 2026-12-23

### Added

- A [Symposium](https://symposium.dev) plugin (`Symposium.toml`): after the agent edits a Rust file, a `PostToolUse` hook (`hooks/after-edit.sh`) runs `cargo squint hook` and returns that file's findings as context. It uses the `cargo-squint` on your PATH (`cargo install --locked cargo-squint`, 0.2.0 or later) and does nothing without it.
- README: "For agents".

### Changed

- The `modernize-crate` skill surveys with `cargo squint json`.
- The `writing-squint-rules` skill says `since_rust` is checked against the effective MSRV (a `.squint` `msrv`, else Clippy's, else `rust-version`).

## [0.1.1] - 2026-12-23

### Changed

- Install `cargo-squint` from crates.io instead of git.
- Links point at the renamed repository, `AndyGauge/cargo-squint`, and its docs site.

## [0.1.0] - 2026-12-22

First release: the battery pack for `cargo squint` (`cargo bp add squint`).

### Added

- The modern replacement crates the built-in rules recommend, as features: `anyhow` and `thiserror` (default), `cli` (`clap`), `fs` (`tempfile`, `memmap2`), `random` (`rand` 0.10).
- Agent skills: `modernize-crate`, `writing-squint-rules` and `research-crate-modernization`.

[Unreleased]: https://github.com/AndyGauge/cargo-squint/compare/1093cd6b4ada8ca19f7f1dfe23ee9625d03ee491...main
[0.2.0]: https://github.com/AndyGauge/cargo-squint/tree/1093cd6b4ada8ca19f7f1dfe23ee9625d03ee491/squint-battery-pack
[0.1.1]: https://github.com/AndyGauge/cargo-squint/tree/796b022777430bc70eb0f7f04658cc7dd493f5c5/squint-battery-pack
[0.1.0]: https://github.com/AndyGauge/cargo-squint/tree/bc771a5f14922a2b17274e212ddc8ab90a4e7066/squint-battery-pack
