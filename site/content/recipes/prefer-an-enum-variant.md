+++
title = "Prefer one variant for an argument"
description = "Flag calls whose argument is any variant but the one you want, and fix them to it."
date = 2026-12-22
weight = 21
[taxonomies]
topics = ["arguments-attributes"]
+++
`READY` is read from other threads, so every store must be `SeqCst`. `argument` picks the argument (0-based, counted as written: in `READY.store(true, order)` the order is argument 1), and `prefer` names the variant to use.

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

pub fn publish() {
    READY.store(true, Ordering::Relaxed);
}

pub fn publish_strict() {
    READY.store(true, Ordering::SeqCst);
}
```

```text
# findings
src/lib.rs:7 warn shop/seqcst  Relaxed → SeqCst
```

The finding points at the argument, and the fix swaps the variant's name. Without `values`, any other variant of the same enum is flagged. To flag only some, see [flag specific variants](@/recipes/flag-specific-variants.md).
