+++
title = "Opt in to a rule that ships off"
description = "Some built-in rules are off by default; give them a level to turn them on."
date = 2026-12-22
weight = 6
[taxonomies]
topics = ["levels", "built-ins"]
+++
`rusty/expect-lint` suggests `#[expect(lint)]` over `#[allow(lint)]`: an `expect` warns once the lint stops firing, so stale suppressions don't pile up. It's an opinion with false positives, so it ships `off`.

```toml
# .modernize
[rules]
"rusty/expect-lint" = "suggest"
```

```rust
// src/lib.rs
#[allow(dead_code)]
fn unused() {}
```

```text
# findings
src/lib.rs:2 suggest rusty/expect-lint
```

There's no automatic fix: switching to `expect` is only right if the lint really fires there. `cargo modernize --list-rules` shows every rule with its default level; the ones marked `off` are waiting for an opt-in like this.
