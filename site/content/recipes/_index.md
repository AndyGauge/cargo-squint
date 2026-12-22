+++
title = "Recipes"
description = "Short, tested answers to “how do I … with a .modernize file?”"
sort_by = "weight"
template = "section.html"
page_template = "page.html"
+++
Each recipe is a small crate. A code block whose first line names a file (`# src/legacy/.modernize`, `// src/lib.rs`) is that file; the crate is package `shop`, edition 2024, unless a recipe shows its `Cargo.toml`. A `# findings` block is what `cargo modernize` reports for it, one per line:

```text
# findings
src/lib.rs:4 warn rusty/trim_left  trim_left → trim_start
```

That's the file and line, the level, the rule, and the fix if it has one (`old → new`). `# findings with --typed` is the same run with types checked. CI builds every recipe and fails if the findings differ, so what you read here is what the tool does.
