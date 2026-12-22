+++
title = "Silence a whole upgrade plan"
description = "Use a plan name as the key to turn off every rule in it at once."
date = 2026-12-22
weight = 4
[taxonomies]
topics = ["levels"]
+++
Rules are grouped into plans, like `rand → 0.10` or `Deprecated std APIs`. A plan name works as a key, so you can postpone a whole migration in one line.

```toml
# .modernize
[rules]
"Deprecated std APIs" = "off"
```

```rust
// src/lib.rs
pub fn tidy(s: &str) -> &str {
    s.trim_left().trim_right()
}
```

```text
# findings
(none)
```

Plan names appear in `cargo modernize --format plans` and `cargo modernize --list-rules`. Turn the plan back on (or delete the line) when you're ready to migrate.
