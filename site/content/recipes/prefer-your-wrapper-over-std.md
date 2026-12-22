+++
title = "Prefer your wrapper over a std function"
description = "However the code spells the path, a `symbol` rule finds it through imports."
date = 2026-12-22
weight = 19
[taxonomies]
topics = ["deprecations"]
+++
Your crate has `config::load`, which adds the file name to errors. Point everyone at it instead of bare `std::fs::read_to_string`.

```toml
# .modernize
[[rule]]
id = "shop/read-config"
kind = "symbol"
category = "idiom"
level = "warn"
symbol = "std::fs::read_to_string"
message = "Use `config::load`: its errors say which file failed."
```

```rust
// src/lib.rs
use std::fs;
use std::fs::read_to_string;

pub fn a() -> std::io::Result<String> {
    std::fs::read_to_string("a.toml")
}

pub fn b() -> std::io::Result<String> {
    fs::read_to_string("b.toml")
}

pub fn c() -> std::io::Result<String> {
    read_to_string("c.toml")
}
```

```text
# findings
src/lib.rs:6 warn shop/read-config
src/lib.rs:10 warn shop/read-config
src/lib.rs:14 warn shop/read-config
```

All three spellings resolve to `std::fs::read_to_string` through the file's `use` lines. `std`, `core` and `alloc` count as the same crate, so `core::…` paths match `std::…` rules.
