+++
title = "Give a subfolder its own version of a rule"
description = "Define the same rule id in a deeper `.modernize`; it replaces the outer one below that folder."
date = 2026-12-22
weight = 11
[taxonomies]
topics = ["cascading", "deprecations"]
+++
The crate-wide rule says "use `fetch_async`" and offers a fix. Legacy code can't move yet: it should get a softer message, at `suggest`, with no fix. Redefine the rule under the same `id` in the legacy folder.

```toml
# .modernize
[[rule]]
id = "shop/fetch"
kind = "symbol"
category = "deprecated"
symbol = "crate::store::Backend::fetch"
rename = "fetch_async"
message = "`Backend::fetch` blocks; use `fetch_async`."
```

```toml
# src/legacy/.modernize
[[rule]]
id = "shop/fetch"
kind = "symbol"
category = "deprecated"
level = "suggest"
symbol = "crate::store::Backend::fetch"
message = "Legacy code: migrate off `Backend::fetch` by Q3."
```

```rust
// src/lib.rs
mod legacy;
mod store;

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
// src/legacy/mod.rs
use crate::store::Backend;

pub fn old(b: &dyn Backend) -> u32 {
    b.fetch()
}
```

```text
# findings
src/lib.rs:6 warn shop/fetch  fetch → fetch_async
src/legacy/mod.rs:5 suggest shop/fetch
```

The deepest definition of an id is the only one that applies to a file. This also works on [built-in rules](@/recipes/reword-a-built-in-rule.md).
