use crate::store::Backend;

pub fn third_party(b: &dyn Backend) -> u32 {
    b.fetch()
}
