+++
title = "Check an argument of your own function"
description = "Argument rules work on your API too: forbid an insecure mode, fix it to the safe one."
date = 2026-12-22
weight = 23
[taxonomies]
topics = ["arguments-attributes", "deprecations"]
+++
```toml
# .modernize
[[rule]]
id = "shop/no-insecure"
kind = "symbol"
category = "idiom"
level = "deny"
symbol = "crate::net::connect"
argument = 1
values = ["crate::net::Mode::Insecure"]
prefer = "crate::net::Mode::Tls"
message = "Production connections use TLS."
```

```rust
// src/lib.rs
mod net;

use net::Mode;

pub fn start() {
    net::connect("db:5432", Mode::Insecure);
    net::connect("cache:6379", Mode::Tls);
}
```

```rust
// src/net.rs
pub enum Mode {
    Insecure,
    Tls,
}

pub fn connect(_addr: &str, _mode: Mode) {}
```

```text
# findings
src/lib.rs:7 deny shop/no-insecure  Insecure → Tls
```

`values` and `prefer` together: flag exactly these, and fix them to that.
