+++
title = "Reword a built-in rule for your team"
description = "Define a rule with a built-in's id: yours replaces it everywhere below that `.modernize`."
date = 2026-12-22
weight = 27
[taxonomies]
topics = ["built-ins", "cascading"]
+++
The built-in message is generic; your style guide has a name for it. Redefine the rule under the same id: message, level, fix, all yours.

```toml
# .modernize
[[rule]]
id = "rusty/trim_left"
kind = "method"
category = "idiom"
level = "warn"
names = ["trim_left"]
renames = { trim_left = "trim_start" }
fix = "safe"
message = "Style guide §4.2: `trim_start`, never `trim_left`."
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
```

Only one definition of an id applies to a file: the deepest one. Built-in rules count as defined above the workspace root, so any `.modernize` replaces them. The replacement is complete: copy over any fields you want to keep (`renames`, `fix`), since nothing is inherited from the built-in.
