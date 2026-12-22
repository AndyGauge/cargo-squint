+++
title = "Why isn't a variable argument flagged?"
description = "Argument rules judge what's written at the call; a variable's value isn't known there."
date = 2026-12-22
weight = 37
[taxonomies]
topics = ["troubleshooting", "arguments-attributes"]
+++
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

pub fn publish(order: Ordering) {
    READY.store(true, order);
}
```

```text
# findings
(none)
```

```text
# findings with --typed
(none)
```

Types tell you `order` is an `Ordering`, not which one. Only arguments written as a variant (`Ordering::Relaxed`, or `Relaxed` imported by name) can be judged. To catch the variable's source instead, add a rule for the call that chooses it.
