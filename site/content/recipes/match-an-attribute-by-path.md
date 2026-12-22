+++
title = "Match an attribute by its full path"
description = "Use `paths` instead of `names` when the attribute's last segment isn't distinctive."
date = 2026-12-22
weight = 26
[taxonomies]
topics = ["arguments-attributes"]
+++
`main` alone could be anything; `tokio::main` is the one you mean. Servers here should run on the multi-threaded runtime.

```toml
# .modernize
[[rule]]
id = "shop/multi-thread"
kind = "attribute"
category = "idiom"
level = "warn"
paths = ["tokio::main"]
argument = "flavor"
prefer = "multi_thread"
message = "Servers use the multi-threaded runtime."
```

```rust
// src/main.rs
#[tokio::main(flavor = "current_thread")]
async fn main() {}
```

```text
# findings
src/main.rs:2 warn shop/multi-thread  "current_thread" → "multi_thread"
```

A bare `#[tokio::main]` has no `flavor`, so it isn't reported: there's no value to compare.
