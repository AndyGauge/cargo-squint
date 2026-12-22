//! Doesn't name the trait: without types, a `.fetch()` here isn't a finding.
pub struct Cache;
impl Cache {
    pub fn fetch(&self) -> u32 {
        1
    }
}

pub fn warm(c: &Cache) -> u32 {
    c.fetch()
}
