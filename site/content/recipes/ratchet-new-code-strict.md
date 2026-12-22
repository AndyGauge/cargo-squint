+++
title = "Ratchet: strict in new code, quiet in old"
description = "`deny` by default, `suggest` in legacy folders, and `--min-level warn` in CI."
date = 2026-12-22
weight = 34
[taxonomies]
topics = ["ci", "cascading"]
+++
New code must be clean; legacy code is reported but never blocks. As folders get cleaned up, delete their `.modernize` and they join the strict default.

```toml
# .modernize
[rules]
"Deprecated std APIs" = "deny"
```

```toml
# src/legacy/.modernize
[rules]
"Deprecated std APIs" = "suggest"
```

```rust
// src/lib.rs
mod legacy;

pub fn fresh(s: &str) -> &str {
    s.trim_left()
}
```

```rust
// src/legacy/mod.rs
pub fn old(s: &str) -> &str {
    s.trim_left()
}
```

```text
# findings
src/lib.rs:5 deny rusty/trim_left  trim_left → trim_start
src/legacy/mod.rs:3 suggest rusty/trim_left  trim_left → trim_start
```

```text
# findings with --min-level warn
src/lib.rs:5 deny rusty/trim_left  trim_left → trim_start
```
