+++
title = "One rule for several symbols"
description = "`symbol` takes a list, and `renames` gives each name its own fix."
date = 2026-12-22
weight = 18
[taxonomies]
topics = ["deprecations"]
+++
A whole family of methods moves to async at once: one rule, one message, one fix per name.

```toml
# .modernize
[[rule]]
id = "shop/blocking-store"
kind = "symbol"
category = "deprecated"
symbol = ["crate::store::Backend::fetch", "crate::store::Backend::save"]
renames = { fetch = "fetch_async", save = "save_async" }
message = "The blocking `Backend` methods are deprecated; use the `_async` ones."
```

```rust
// src/lib.rs
mod store;

use store::Backend;

pub fn roundtrip(b: &dyn Backend) -> u32 {
    b.save(1);
    b.fetch()
}
```

```rust
// src/store.rs
pub trait Backend {
    fn fetch(&self) -> u32;
    fn save(&self, v: u32);
    fn fetch_async(&self) -> u32;
    fn save_async(&self, v: u32);
}
```

```text
# findings
src/lib.rs:7 warn shop/blocking-store  save → save_async
src/lib.rs:8 warn shop/blocking-store  fetch → fetch_async
```

Use `rename` instead of `renames` when every symbol gets the same new name.
