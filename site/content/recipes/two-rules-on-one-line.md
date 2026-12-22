+++
title = "Two rules fire on the same line"
description = "Rules with different ids both apply; reuse the id to replace one with the other."
date = 2026-12-22
weight = 38
[taxonomies]
topics = ["troubleshooting", "built-ins"]
+++
You wrote your own rule for `trim_left` and now see it twice:

```toml
# .modernize
[[rule]]
id = "shop/trim"
kind = "method"
category = "idiom"
level = "warn"
names = ["trim_left"]
message = "Style guide §4.2: `trim_start`."
```

```rust
// src/lib.rs
pub fn pad(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/lib.rs:3 warn rusty/trim_left  trim_left → trim_start
src/lib.rs:3 warn shop/trim
```

A new id is a new rule. To replace the built-in instead, give yours the built-in's id (`rusty/trim_left`); see [reword a built-in rule](@/recipes/reword-a-built-in-rule.md). Or keep both ids and turn one off: `"rusty/trim_left" = "off"`.
