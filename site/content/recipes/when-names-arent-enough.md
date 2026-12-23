+++
title = "When names aren't enough: --typed"
description = "Names can flag the wrong type's method and miss calls that never name the trait; `--typed` settles both."
date = 2026-12-22
weight = 20
[taxonomies]
topics = ["deprecations", "troubleshooting"]
+++
Without types, a `symbol` rule matches a method by name in files that name its owner. That has two blind spots, both in this crate: `Cache::fetch` sits in a file that names `Backend`, and a call through a type alias never names `Backend` at all.

```toml
# .squint
[[rule]]
id = "shop/fetch"
kind = "symbol"
category = "deprecated"
symbol = "crate::store::Backend::fetch"
message = "`Backend::fetch` blocks; use `fetch_async`."
```

```rust
// src/lib.rs
mod aliases;
mod cache;
mod store;

use cache::Cache;
use store::Backend;

pub fn both(b: &dyn Backend, c: &Cache) -> u32 {
    let x = b.fetch();
    let y = c.fetch();
    x + y
}
```

```rust
// src/store.rs
pub trait Backend {
    fn fetch(&self) -> u32;
}

pub type Shared = dyn Backend;
```

```rust
// src/cache.rs
pub struct Cache;

impl Cache {
    pub fn fetch(&self) -> u32 {
        0
    }
}
```

```rust
// src/aliases.rs
pub fn via_alias(b: &crate::store::Shared) -> u32 {
    b.fetch()
}
```

By name, the `Cache` call is flagged and the alias call is missed:

```text
# findings
src/lib.rs:10 warn shop/fetch
src/lib.rs:11 warn shop/fetch
```

With types, every match must resolve to `Backend::fetch`:

```text
# findings with --typed
src/lib.rs:10 warn shop/fetch
src/aliases.rs:3 warn shop/fetch
```

`cargo squint --typed` asks a running `cargo-squint-lsp` for the workspace, or starts `cargo-squint-ra` (`cargo install --locked --git https://github.com/AndyGauge/cargo-squint cargo-squint-ra`, needs Rust 1.98) and keeps it for the run. Each typed finding notes what it resolved to, e.g. ``resolved to `shop::store::Backend::fetch` ``.
