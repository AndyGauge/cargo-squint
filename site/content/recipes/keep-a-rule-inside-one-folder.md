+++
title = "Keep a rule inside one folder"
description = "A rule defined in a folder's `.modernize` applies only there and below."
date = 2026-12-22
weight = 13
[taxonomies]
topics = ["cascading", "deprecations"]
+++
Only the payments code must stop calling `std::process::exit`: a crash there loses money. Define the rule in that folder and nowhere else.

```toml
# src/payments/.modernize
[[rule]]
id = "payments/no-exit"
kind = "symbol"
category = "idiom"
level = "deny"
symbol = "std::process::exit"
message = "Payments code returns errors; it never exits the process."
```

```rust
// src/lib.rs
mod payments;

pub fn cli_main() {
    std::process::exit(0);
}
```

```rust
// src/payments/mod.rs
pub fn charge(ok: bool) {
    if !ok {
        std::process::exit(1);
    }
}
```

```text
# findings
src/payments/mod.rs:4 deny payments/no-exit
```
