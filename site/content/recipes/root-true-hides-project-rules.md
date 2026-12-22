+++
title = "root = true also hides project rules"
description = "Rules you define in a `.modernize` stop at a `root = true` folder, just like levels."
date = 2026-12-22
weight = 10
[taxonomies]
topics = ["cascading", "deprecations"]
+++
Project rules (`[[rule]]` tables) cascade the same way levels do, so `root = true` keeps them out of a subtree too.

```toml
# .modernize
[[rule]]
id = "shop/fetch"
kind = "symbol"
category = "deprecated"
symbol = "crate::store::Backend::fetch"
message = "`Backend::fetch` blocks; use `fetch_async`."
```

```toml
# src/vendored/.modernize
root = true
```

```rust
// src/lib.rs
mod store;
mod vendored;

pub fn ours(b: &dyn store::Backend) -> u32 {
    b.fetch()
}
```

```rust
// src/store.rs
pub trait Backend {
    fn fetch(&self) -> u32;
}
```

```rust
// src/vendored/mod.rs
use crate::store::Backend;

pub fn theirs(b: &dyn Backend) -> u32 {
    b.fetch()
}
```

```text
# findings
src/lib.rs:6 warn shop/fetch
```
