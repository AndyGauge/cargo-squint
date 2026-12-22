+++
title = "Flag only specific variants"
description = "`values` lists the variants to flag; everything else is fine."
date = 2026-12-22
weight = 22
[taxonomies]
topics = ["arguments-attributes"]
+++
`Release` and `SeqCst` are both acceptable here; only `Relaxed` is a bug. List what to flag in `values`, and leave out `prefer` when there's no single right answer (there's no fix then).

```toml
# .modernize
[[rule]]
id = "shop/no-relaxed-store"
kind = "symbol"
category = "idiom"
level = "warn"
symbol = "std::sync::atomic::AtomicBool::store"
argument = 1
values = ["std::sync::atomic::Ordering::Relaxed"]
message = "A `Relaxed` store isn't seen in order by other threads; use `Release` or `SeqCst`."
```

```rust
// src/lib.rs
use std::sync::atomic::{AtomicBool, Ordering};

static READY: AtomicBool = AtomicBool::new(false);

pub fn a() {
    READY.store(true, Ordering::Relaxed);
}

pub fn b() {
    READY.store(true, Ordering::Release);
}
```

```text
# findings
src/lib.rs:7 warn shop/no-relaxed-store
```

`load` takes the ordering as argument 0, so it needs its own rule with `argument = 0`.
