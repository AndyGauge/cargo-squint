+++
title = "Require an attribute value"
description = "`kind = \"attribute\"` with `argument = \"key\"` checks a `key = value` inside an attribute."
date = 2026-12-22
weight = 24
[taxonomies]
topics = ["arguments-attributes"]
+++
Your API speaks camelCase JSON. Catch the serde attributes that say otherwise.

```toml
# .modernize
[[rule]]
id = "shop/camel"
kind = "attribute"
category = "idiom"
level = "warn"
names = ["serde"]
argument = "rename_all"
values = ["snake_case"]
prefer = "camelCase"
message = "API types are camelCase."
```

```rust
// src/lib.rs
#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Order;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Invoice;
```

```text
# findings
src/lib.rs:3 warn shop/camel  "snake_case" → "camelCase"
```

Attribute values are compared as written (the string, or the path text), so this works for any attribute macro. The fix keeps the quotes when the original value was a string.
