+++
title = "A GitHub Actions gate"
description = "Run cargo modernize on every pull request and fail on warnings."
date = 2026-12-22
weight = 32
[taxonomies]
topics = ["ci"]
+++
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
      - run: cargo install --locked --git https://github.com/AndyGauge/cargo-modernize cargo-modernize
      - run: cargo modernize --fail-on warn --min-level warn
```

- Exit status 2 means a finding at or above `--fail-on`; 0 means clean. Anything else is an error (for example, a `.modernize` that doesn't parse).
- `.modernize` files are read from the checkout, so the levels you set per folder apply in CI exactly as they do locally.
- To report without blocking, drop `--fail-on` (it defaults to `deny`) and post `cargo modernize --format plans` as a comment.
