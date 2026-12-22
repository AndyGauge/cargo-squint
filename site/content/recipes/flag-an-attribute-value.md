+++
title = "Flag a placeholder attribute value"
description = "`values` without `prefer` reports a value without suggesting a fix."
date = 2026-12-22
weight = 25
[taxonomies]
topics = ["arguments-attributes"]
+++
Someone deprecated a function and meant to fill in the version later.

```toml
# .modernize
[[rule]]
id = "shop/deprecated-since"
kind = "attribute"
category = "idiom"
level = "warn"
names = ["deprecated"]
argument = "since"
values = ["TBD", ""]
message = "`since` should be the release that deprecates it."
```

```rust
// src/lib.rs
#[deprecated(since = "TBD", note = "use `run`")]
pub fn start() {}

#[deprecated(since = "2.1.0", note = "use `run`")]
pub fn begin() {}

pub fn run() {}
```

```text
# findings
src/lib.rs:2 warn shop/deprecated-since
```
