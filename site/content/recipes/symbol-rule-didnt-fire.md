+++
title = "My symbol rule didn't fire"
description = "The usual causes, and the one only `--typed` can fix: a file that never names the owner."
date = 2026-12-22
weight = 35
[taxonomies]
topics = ["troubleshooting", "deprecations"]
+++
```toml
# .modernize
[[rule]]
id = "shop/fetch"
kind = "symbol"
category = "deprecated"
symbol = "crate::store::Backend::fetch"
message = "`Backend::fetch` blocks; use `fetch_async`."
```

```rust
// src/lib.rs
mod store;

pub fn run() -> u32 {
    store::open().fetch()
}
```

```rust
// src/store.rs
pub trait Backend {
    fn fetch(&self) -> u32;
}

struct Disk;

impl Backend for Disk {
    fn fetch(&self) -> u32 {
        1
    }
}

pub fn open() -> Box<dyn Backend> {
    Box::new(Disk)
}
```

`lib.rs` calls `fetch` on whatever `open()` returns, and never says `Backend`. By name, that's not enough evidence:

```text
# findings
(none)
```

With types, it's `Backend::fetch`:

```text
# findings with --typed
src/lib.rs:5 warn shop/fetch
```

If `--typed` doesn't find it either, check:

- **The path**: it starts with the crate (`crate::` for this one) and ends with the item's own name, not an alias it was imported as.
- **The folder**: the rule applies only below its `.modernize`, and not past a `root = true` folder.
- **The level**: a `"*" = "off"` or a glob in some `[rules]` table may have turned it off; [which entry wins](@/recipes/which-entry-wins.md).
- **`--min-level`**: a `suggest` rule is hidden by `--min-level warn`.
