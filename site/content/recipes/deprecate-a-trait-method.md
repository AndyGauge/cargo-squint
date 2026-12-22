+++
title = "Deprecate a method of your trait"
description = "Name the method by its path with `kind = \"symbol\"`, and offer the replacement as a fix."
date = 2026-12-22
weight = 14
[taxonomies]
topics = ["deprecations"]
+++
`Backend::fetch` blocks the thread; `fetch_async` doesn't. Tell every caller, and let `--dangerous` rename the calls.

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

```rust
// src/lib.rs
mod store;

use store::Backend;

pub fn sync(b: &dyn Backend) -> u32 {
    b.fetch()
}
```

```rust
// src/store.rs
pub trait Backend {
    fn fetch(&self) -> u32;
    fn fetch_async(&self) -> u32;
}
```

```text
# findings
src/lib.rs:7 warn shop/fetch  fetch → fetch_async
```

- `crate::` means this package; from another crate, write its name (`shop::store::Backend::fetch`).
- You can leave out modules between the crate and the item: `crate::Backend::fetch` also matches. Write more of the path to be stricter.
- The fix is `dangerous` by default, applied by `--dangerous` (which runs `cargo check` and reverts files that stop compiling). Add `fix = "safe"` if the rename can't change behavior, so `--fix` applies it.
- Without types, the call is matched by name in files that name the owner (`Backend`). [When that isn't enough](@/recipes/when-names-arent-enough.md), use `--typed`.
