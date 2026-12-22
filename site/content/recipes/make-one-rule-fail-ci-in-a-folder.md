+++
title = "Make one rule fail CI in one folder"
description = "Raise a rule to `deny` where it matters; `cargo modernize` exits 2 on any `deny` finding."
date = 2026-12-22
weight = 2
[taxonomies]
topics = ["levels", "ci"]
+++
Your public API should never use deprecated std calls, even if the rest of the crate gets away with a warning.

```toml
# src/api/.modernize
[rules]
"rusty/trim_left" = "deny"
```

```rust
// src/lib.rs
mod api;

pub fn internal(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/api/mod.rs
pub fn public(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/lib.rs:5 warn rusty/trim_left  trim_left → trim_start
src/api/mod.rs:3 deny rusty/trim_left  trim_left → trim_start
```

By default `cargo modernize` exits with status 2 when any finding is at `deny` (`--fail-on deny`), so this fails CI for `src/api/` only.
