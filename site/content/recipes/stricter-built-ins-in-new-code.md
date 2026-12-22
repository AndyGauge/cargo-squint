+++
title = "Stricter built-ins in new code"
description = "Raise a whole plan to `deny` for a new module so it starts clean and stays clean."
date = 2026-12-22
weight = 29
[taxonomies]
topics = ["built-ins", "ci"]
+++
```toml
# src/v2/.modernize
[rules]
"Deprecated std APIs" = "deny"
```

```rust
// src/lib.rs
mod v2;

pub fn v1(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/v2/mod.rs
pub fn v2(s: &str) -> &str {
    s.trim_right()
}
```

```text
# findings
src/lib.rs:5 warn rusty/trim_left  trim_left → trim_start
src/v2/mod.rs:3 deny rusty/trim_right  trim_right → trim_end
```
