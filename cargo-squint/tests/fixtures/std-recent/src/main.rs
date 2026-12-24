//! Crates and idioms std replaced in Rust 1.85–1.98. Decoys are marked `none`.
#![cfg_attr(feature = "cargo-clippy", allow(clippy::float_cmp))] // expect: deprecated/cargo-clippy-feature
#![cfg_attr(feature = "std", allow(unused))] // expect: none

use assert_matches::assert_matches;
use fs2::FileExt;
use futures::task::noop_waker_ref;
use std::fs::File;
use std::pin::pin;
use std::task::Context;

cfg_if::cfg_if! { // expect: std/cfg-if
    if #[cfg(unix)] {
        fn os() -> &'static str { "unix" }
    } else {
        fn os() -> &'static str { "other" }
    }
}

#[cfg(feature = "cargo-clippy")] // expect: deprecated/cargo-clippy-feature
fn clippy_only() {}

async fn work() {}

async fn run() {
    let fut = work();
    futures::pin_mut!(fut); // expect: walk/pin-mut-futures
    let other = work();
    tokio::pin!(other); // expect: walk/pin-mut-futures
    let fine = pin!(work()); // expect: none
    let _ = (fut, other, fine);
}

fn main() {
    let _cx = Context::from_waker(noop_waker_ref()); // expect: std/noop-waker-ref
    let _owned = futures::task::noop_waker(); // expect: std/noop-waker
    let _home = dirs::home_dir(); // expect: std/home-dir
    let f = File::open("Cargo.toml").unwrap();
    f.lock_exclusive().unwrap(); // expect: std/fs2-lock
    let mut buf = itoa::Buffer::new(); // expect: std/itoa
    let _s = buf.format(42);
    assert_matches!(Some(3), Some(1..=3)); // expect: std/assert_matches
    let _ = (os(), run());
}
