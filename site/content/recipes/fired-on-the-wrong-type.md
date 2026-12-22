+++
title = "It fired on the wrong type"
description = "A method with the same name on another type; `--typed` drops it."
date = 2026-12-22
weight = 36
[taxonomies]
topics = ["troubleshooting", "arguments-attributes"]
+++
`Shelf` has a `store(bool, Ordering)` too, and the file names `AtomicBool`, so by name the rule can't tell them apart.

```toml
# .modernize
[[rule]]
id = "shop/seqcst"
kind = "symbol"
category = "idiom"
level = "warn"
symbol = "std::sync::atomic::AtomicBool::store"
argument = 1
prefer = "std::sync::atomic::Ordering::SeqCst"
message = "`READY` is read across threads: store it with `SeqCst`."
```

```rust
// src/lib.rs
use std::sync::atomic::{AtomicBool, Ordering};

static READY: AtomicBool = AtomicBool::new(false);

pub struct Shelf;

impl Shelf {
    pub fn store(&self, _full: bool, _order: Ordering) {}
}

pub fn publish(s: &Shelf) {
    READY.store(true, Ordering::Relaxed);
    s.store(true, Ordering::Relaxed);
}
```

```text
# findings
src/lib.rs:13 warn shop/seqcst  Relaxed → SeqCst
src/lib.rs:14 warn shop/seqcst  Relaxed → SeqCst
```

```text
# findings with --typed
src/lib.rs:13 warn shop/seqcst  Relaxed → SeqCst
```

With `--typed`, each finding's detail says what the call resolved to, e.g. ``resolved to `std::sync::atomic::AtomicBool::store` with `core::sync::atomic::Ordering::Relaxed` ``. That's the quickest way to see why something matched.
