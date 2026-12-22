+++
title = "Everything off except one rule"
description = "Start from silence with `\"*\" = \"off\"` and opt rules back in by id."
date = 2026-12-22
weight = 3
[taxonomies]
topics = ["levels"]
+++
Adopting the tool gradually? Turn everything off, then enable the rules you're ready for.

```toml
# .modernize
[rules]
"*" = "off"
"rusty/trim_left" = "warn"
```

```rust
// src/lib.rs
pub fn tidy(s: &str) -> &str {
    s.trim_left().trim_right()
}
```

```text
# findings
src/lib.rs:3 warn rusty/trim_left  trim_left → trim_start
```

`rusty/trim_right` matches `"*"` too, but within one file the most specific key wins: an exact id beats a plan name, which beats the longest matching glob. See [which entry wins](@/recipes/which-entry-wins.md).
