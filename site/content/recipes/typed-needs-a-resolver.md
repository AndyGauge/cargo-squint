+++
title = "--typed says it needs a resolver"
description = "What `--typed` looks for, and how to give it one."
date = 2026-12-22
weight = 40
[taxonomies]
topics = ["troubleshooting", "ci"]
+++
```text
error: --typed needs a running cargo-squint-lsp for this workspace, or cargo-squint-ra
(`cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint-ra`;
needs Rust 1.98, or set CARGO_SQUINT_RA)
```

`--typed` borrows rust-analyzer from one of two places, in order:

1. **A running `cargo-squint-lsp`** for the same workspace (your editor's, if it uses it). It shares its warm rust-analyzer over a private socket, so the typed run takes milliseconds. Its answers are for the files on disk, not your unsaved edits.
2. **`cargo-squint-ra`**, started once and kept for the whole run (including every pass of `--fix`). It's found on `PATH`, next to the `cargo-squint` executable, or at `$CARGO_SQUINT_RA`.

Install the helper with `cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint-ra` (it needs Rust 1.98; the CLI itself doesn't). If you see `warning: type-aware resolver: Cargo.lock changed since cargo-squint-ra loaded; restarting it`, a dependency changed mid-run (for example a version bump from `--dangerous`) and the helper reloaded.
