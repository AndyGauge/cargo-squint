+++
title = "Deprecate a method on your type"
description = "Methods in an `impl Type` block are named `crate::module::Type::method`."
date = 2026-12-22
weight = 16
[taxonomies]
topics = ["deprecations"]
+++
```toml
# .modernize
[[rule]]
id = "shop/send-blocking"
kind = "symbol"
category = "deprecated"
symbol = "crate::client::Client::send_blocking"
rename = "send"
message = "`send_blocking` is gone in 2.0; `send` returns a future."
```

```rust
// src/lib.rs
mod client;

use client::Client;

pub fn go(c: &Client) {
    c.send_blocking();
}
```

```rust
// src/client.rs
pub struct Client;

impl Client {
    pub fn send_blocking(&self) {}
    pub fn send(&self) {}
}
```

```text
# findings
src/lib.rs:7 warn shop/send-blocking  send_blocking → send
```
