+++
title = "Type-checked rules in CI"
description = "Install `cargo-modernize-ra` next to the CLI and add `--typed`."
date = 2026-12-22
weight = 33
[taxonomies]
topics = ["ci", "deprecations"]
+++
`--typed` needs rust-analyzer, which comes with `cargo-modernize-ra` (Rust 1.98 or newer to build). In CI nothing else is running, so the CLI starts it once for the run.

```yaml
# .github/workflows/modernize.yml
name: modernize
on:
  pull_request:

jobs:
  modernize:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - run: |
          cargo install --locked --git https://github.com/AndyGauge/cargo-modernize cargo-modernize
          cargo install --locked --git https://github.com/AndyGauge/cargo-modernize cargo-modernize-ra
      - run: cargo modernize --typed --fail-on warn --min-level warn
```

- Loading takes a few seconds, more on a crate whose build scripts haven't run yet (it runs them, in `target/`).
- Building `cargo-modernize-ra` takes minutes; cache `~/.cargo/bin` between runs.
- The CLI finds the helper on `PATH`, next to its own executable, or at `$CARGO_MODERNIZE_RA`.
