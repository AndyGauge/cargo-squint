+++
title = "Which entry wins inside one file"
description = "Exact id beats plan name beats the longest glob beats `\"*\"`."
date = 2026-12-22
weight = 7
[taxonomies]
topics = ["levels", "troubleshooting"]
+++
When several keys in one `.modernize` match a rule, the most specific one decides, wherever it is in the file.

```toml
# .modernize
[rules]
"*" = "off"
"Deprecated std APIs" = "suggest"
"rusty/trim_left" = "deny"
```

```rust
// src/lib.rs
pub fn tidy(s: &str) -> &str {
    s.trim_left().trim_right()
}
```

```text
# findings
src/lib.rs:3 deny rusty/trim_left  trim_left → trim_start
src/lib.rs:3 suggest rusty/trim_right  trim_right → trim_end
```

`rusty/trim_left` is named exactly, so it's `deny`. `rusty/trim_right` isn't named, but its plan is, so it's `suggest`. Everything else falls through to `"*"`. Between files, the deeper `.modernize` wins; see [reading a cascade](@/recipes/read-a-cascade.md).
