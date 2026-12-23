# modernize-battery-pack

**Renamed: use [`squint-battery-pack`](https://crates.io/crates/squint-battery-pack).**

`cargo-modernize` is now **`cargo squint`**, and its battery pack is `squint-battery-pack`:

```sh
cargo install --locked cargo-squint
cargo bp add squint
```

This pack stays as an alias with the same crates, so `cargo bp add modernize` keeps working. New features, docs and agent skills are in `squint-battery-pack`. Recipes for `.squint` files: <https://andygauge.github.io/cargo-squint/>.
