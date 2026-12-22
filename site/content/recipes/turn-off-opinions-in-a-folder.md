+++
title = "Turn off opinions in one folder"
description = "Silence every `rusty/*` rule below a folder, keep them everywhere else."
date = 2026-12-22
weight = 1
[taxonomies]
topics = ["levels"]
+++
Old code you don't plan to touch shouldn't drown in style suggestions. Put a `.modernize` in its folder and switch the rule family off there.

```toml
# src/legacy/.modernize
[rules]
"rusty/*" = "off"
```

```rust
// src/lib.rs
mod legacy;

pub fn pad(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/legacy/mod.rs
pub fn pad(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/lib.rs:5 warn rusty/trim_left  trim_left → trim_start
```

Keys in `[rules]` can be a rule id, a glob ending in `*`, a plan name, or `"*"` for everything. The folder's setting covers every file below it, including subfolders, until a deeper `.modernize` says otherwise.
