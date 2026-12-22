+++
title = "Turn a project rule off in one folder"
description = "Project rules take levels like built-in ones: set the id to `off` in a folder's `[rules]`."
date = 2026-12-22
weight = 12
[taxonomies]
topics = ["cascading", "levels"]
+++
Your own rules answer to `[rules]` just like the built-in ones. The tests may keep calling the deprecated method.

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
# src/testing/.modernize
[rules]
"shop/fetch" = "off"
```

```rust
// src/lib.rs
mod store;
mod testing;

pub fn sync(b: &dyn store::Backend) -> u32 {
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
// src/testing/mod.rs
use crate::store::Backend;

pub fn check(b: &dyn Backend) -> u32 {
    b.fetch()
}
```

```text
# findings
src/lib.rs:6 warn shop/fetch
```

Globs work too: `"shop/*" = "off"` silences every rule whose id starts with `shop/`.
