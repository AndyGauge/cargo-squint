+++
title = "Retire a built-in rule, then bring it back in one folder"
description = "`off` at the root, a level again in the folder that wants it."
date = 2026-12-22
weight = 28
[taxonomies]
topics = ["built-ins", "levels"]
+++
```toml
# .modernize
[rules]
"rusty/trim_left" = "off"
```

```toml
# src/strict/.modernize
[rules]
"rusty/trim_left" = "warn"
```

```rust
// src/lib.rs
mod strict;

pub fn a(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/strict/mod.rs
pub fn b(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/strict/mod.rs:3 warn rusty/trim_left  trim_left → trim_start
```
