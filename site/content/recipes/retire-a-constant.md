+++
title = "Retire a constant"
description = "Symbols aren't only functions: name a `const` or `static` the same way."
date = 2026-12-22
weight = 17
[taxonomies]
topics = ["deprecations"]
+++
```toml
# .modernize
[[rule]]
id = "shop/old-max"
kind = "symbol"
category = "deprecated"
symbol = "crate::limits::OLD_MAX"
rename = "MAX"
message = "`OLD_MAX` was per-request; use the per-connection `MAX`."
```

```rust
// src/lib.rs
mod limits;

pub fn cap(n: u32) -> u32 {
    n.min(limits::OLD_MAX)
}
```

```rust
// src/limits.rs
pub const OLD_MAX: u32 = 10;
pub const MAX: u32 = 100;
```

```text
# findings
src/lib.rs:5 warn shop/old-max  OLD_MAX → MAX
```
