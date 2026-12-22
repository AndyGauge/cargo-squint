+++
title = "Share rules across repositories"
description = "Keep team rules in one file and pass it with `--rules`; `.modernize` files still refine them per folder."
date = 2026-12-22
weight = 30
[taxonomies]
topics = ["built-ins", "ci"]
+++
A rule pack is a TOML file of `[[rule]]` tables, the same schema as a `.modernize` (without `[rules]` levels). Check it into a shared repository and pass it to every run.

```toml
# team-rules.toml
[[rule]]
id = "team/no-exit"
kind = "symbol"
category = "idiom"
level = "deny"
symbol = "std::process::exit"
message = "Libraries return errors; only `main` decides to exit."
```

```rust
// src/lib.rs
pub fn fail() {
    std::process::exit(2);
}
```

```text
# findings with --rules team-rules.toml
src/lib.rs:3 deny team/no-exit
```

Rules from `--rules` apply to the whole workspace and replace built-in rules with the same id. A `.modernize` can still set their levels per folder or redefine them below it, as with any other rule.
