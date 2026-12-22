+++
title = "Read a cascade top to bottom"
description = "Every `.modernize` from the workspace root down to a file's folder applies; the deepest one wins."
date = 2026-12-22
weight = 8
[taxonomies]
topics = ["cascading"]
+++
Three folders, three opinions about the same rule:

```toml
# .modernize
[rules]
"rusty/trim_left" = "deny"
```

```toml
# src/api/.modernize
[rules]
"rusty/trim_left" = "warn"
```

```toml
# src/api/v1/.modernize
[rules]
"rusty/trim_left" = "off"
```

```rust
// src/lib.rs
mod api;

pub fn a(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/api/mod.rs
mod v1;

pub fn b(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/api/v1/mod.rs
pub fn c(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/lib.rs:5 deny rusty/trim_left  trim_left → trim_start
src/api/mod.rs:5 warn rusty/trim_left  trim_left → trim_start
```

For each file, start at the workspace root and walk down to the file's folder, letting each `.modernize` override what came before. A key that a deeper file doesn't mention keeps the value from above.
