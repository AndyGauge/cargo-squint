+++
title = "Stop inheriting with root = true"
description = "A folder with `root = true` ignores every `.modernize` above it and starts from the defaults."
date = 2026-12-22
weight = 9
[taxonomies]
topics = ["cascading"]
+++
A vendored crate in your tree shouldn't follow your house rules. `root = true` cuts the cascade: that folder and everything below it starts from each rule's default level.

```toml
# .modernize
[rules]
"rusty/trim_left" = "deny"
```

```toml
# src/vendor/.modernize
root = true
```

```rust
// src/lib.rs
mod vendor;

pub fn ours(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/vendor/mod.rs
pub fn theirs(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/lib.rs:5 deny rusty/trim_left  trim_left → trim_start
src/vendor/mod.rs:3 warn rusty/trim_left  trim_left → trim_start
```

The vendored file still gets the built-in rule at its default (`warn`); add `"*" = "off"` under `root = true` to [silence it entirely](@/recipes/switch-off-generated-code.md).
