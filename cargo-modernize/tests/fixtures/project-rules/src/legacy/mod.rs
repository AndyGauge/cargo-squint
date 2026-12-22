use crate::store::Backend;

pub fn old(b: &dyn Backend) -> u32 {
    b.fetch()
}
