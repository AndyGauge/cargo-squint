+++
title = "Deprecate a free function"
description = "The same `symbol` rule works for functions in a module."
date = 2026-12-22
weight = 15
[taxonomies]
topics = ["deprecations"]
+++
```toml
# .modernize
[[rule]]
id = "shop/old-parse"
kind = "symbol"
category = "deprecated"
symbol = "crate::util::old_parse"
rename = "parse"
message = "`old_parse` ignores whitespace rules; use `util::parse`."
```

```rust
// src/lib.rs
mod util;

pub fn run(s: &str) -> u32 {
    util::old_parse(s)
}
```

```rust
// src/util.rs
pub fn old_parse(s: &str) -> u32 {
    s.len() as u32
}

pub fn parse(s: &str) -> u32 {
    s.trim().len() as u32
}
```

```text
# findings
src/lib.rs:5 warn shop/old-parse  old_parse → parse
```

The definition itself isn't a finding: rules match uses, not declarations.
