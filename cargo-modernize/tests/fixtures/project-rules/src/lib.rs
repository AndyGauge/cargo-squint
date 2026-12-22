mod cache;
mod legacy;
mod store;
mod vendored;

use std::sync::atomic::{AtomicBool, Ordering};

static READY: AtomicBool = AtomicBool::new(false);

pub fn sync(b: &dyn store::Backend) -> u32 {
    READY.store(true, Ordering::Relaxed);
    READY.store(true, Ordering::SeqCst);
    let order = Ordering::Release;
    READY.store(true, order);
    b.fetch()
}

#[serde(rename_all = "snake_case")]
pub struct Order;

#[serde(rename_all = "camelCase")]
pub struct Invoice;

pub fn pad(s: &str) -> &str {
    s.trim_left()
}
