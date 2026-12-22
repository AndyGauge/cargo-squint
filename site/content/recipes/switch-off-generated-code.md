+++
title = "Switch everything off for generated code"
description = "`root = true` plus `\"*\" = \"off\"`: nothing configured above applies, and nothing is reported."
date = 2026-12-22
weight = 5
[taxonomies]
topics = ["levels", "cascading"]
+++
Generated code is rewritten by its generator, not by people. Make its folder a fresh start and turn everything off.

```toml
# .modernize
[rules]
"rusty/trim_left" = "deny"
```

```toml
# src/generated/.modernize
root = true
[rules]
"*" = "off"
```

```rust
// src/lib.rs
mod generated;

pub fn pad(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/generated/mod.rs
pub fn pad(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/lib.rs:5 deny rusty/trim_left  trim_left → trim_start
```

`root = true` stops everything from the folders above: their levels and their [project rules](@/recipes/root-true-hides-project-rules.md). `"*" = "off"` then silences the built-in rules too.
