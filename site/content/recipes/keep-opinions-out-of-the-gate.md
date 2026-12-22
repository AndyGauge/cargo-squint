+++
title = "Keep opinions out of the CI gate"
description = "`--min-level warn` hides `suggest` findings; `--fail-on warn` fails on what's left."
date = 2026-12-22
weight = 31
[taxonomies]
topics = ["ci", "levels"]
+++
Suggestions are for people reading the report, not for blocking merges. Set the levels in `.modernize`, and let CI look only at `warn` and up.

```toml
# .modernize
[rules]
"rusty/trim_right" = "suggest"
```

```rust
// src/lib.rs
pub fn tidy(s: &str) -> &str {
    s.trim_left().trim_right()
}
```

Locally, you see both:

```text
# findings
src/lib.rs:3 warn rusty/trim_left  trim_left → trim_start
src/lib.rs:3 suggest rusty/trim_right  trim_right → trim_end
```

In CI, `cargo modernize --fail-on warn --min-level warn` sees only the first, and exits 2 because of it:

```text
# findings with --min-level warn
src/lib.rs:3 warn rusty/trim_left  trim_left → trim_start
```
