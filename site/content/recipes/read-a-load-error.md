+++
title = "Read the error when a rule won't load"
description = "Mistakes in a `.modernize` stop the run with the file, the rule id, and what's wrong."
date = 2026-12-22
weight = 39
[taxonomies]
topics = ["troubleshooting"]
+++
`argument = 1` counts call arguments, which only `symbol` rules have:

```toml
# .modernize (rejected)
[[rule]]
id = "shop/seqcst"
kind = "method"
category = "idiom"
names = ["store"]
argument = 1
prefer = "std::sync::atomic::Ordering::SeqCst"
message = "Store with `SeqCst`."
```

```text
# error
`argument = <index>` needs kind = "symbol"
```

The full message names the file and the rule: ``parsing /path/to/.modernize: rule `shop/seqcst` in /path/to/.modernize: `argument = <index>` needs kind = "symbol"``. Other messages you may see:

| Message | Fix |
|---|---|
| `symbol rules need symbol` | add `symbol = "crate::Type::method"` |
| `` `fetch` needs a crate and an item `` | write the full path: `crate::store::Backend::fetch` |
| `` `argument` needs `values` or `prefer` `` | say which values to flag, or which one to use |
| `` `values`/`prefer` need `argument` `` | add `argument = <index>` (calls) or `argument = "key"` (attributes) |
| `` `argument = "<key>"` needs kind = "attribute" with `names` or `paths` `` | name the attribute: `names = ["serde"]` |
| `` `symbol` needs kind = "symbol" `` | set the kind |
| `unknown field` | a typo in a key; the message lists the valid ones |
