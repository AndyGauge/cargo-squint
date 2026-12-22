+++
title = "--typed says it needs a resolver"
description = "What `--typed` looks for, and how to give it one."
date = 2026-12-22
weight = 40
[taxonomies]
topics = ["troubleshooting", "ci"]
+++
```text
error: --typed needs a running cargo-modernize-lsp for this workspace, or cargo-modernize-ra
(`cargo install --path cargo-modernize-ra`; needs Rust 1.98, or set CARGO_MODERNIZE_RA)
```

`--typed` borrows rust-analyzer from one of two places, in order:

1. **A running `cargo-modernize-lsp`** for the same workspace (your editor's, if it uses it). It shares its warm rust-analyzer over a private socket, so the typed run takes milliseconds. Its answers are for the files on disk, not your unsaved edits.
2. **`cargo-modernize-ra`**, started once and kept for the whole run (including every pass of `--fix`). It's found on `PATH`, next to the `cargo-modernize` executable, or at `$CARGO_MODERNIZE_RA`.

Install the helper from a checkout with `cargo install --path cargo-modernize-ra` (it needs Rust 1.98; the CLI itself doesn't). If you see `warning: type-aware resolver: Cargo.lock changed since cargo-modernize-ra loaded; restarting it`, a dependency changed mid-run (for example a version bump from `--dangerous`) and the helper reloaded.
