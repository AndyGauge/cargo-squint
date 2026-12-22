//! A trait whose `fetch` the project deprecates (see `.modernize`).

pub trait Backend {
    fn fetch(&self) -> u32;
    fn fetch_async(&self) -> u32 {
        self.fetch() // expect: decoys/fetch
    }
}

/// Names the trait without saying `Backend`, so names alone can't find calls through it.
pub type Dyn = dyn Backend;

/// Not a `Backend`. This file names the trait, so names alone would flag it.
pub struct Cache;
impl Cache {
    pub fn fetch(&self) -> u32 {
        2
    }
}

pub fn both(b: &dyn Backend, c: &Cache) -> u32 {
    let x = b.fetch(); // expect: decoys/fetch
    let y = c.fetch(); // expect: none
    x + y
}
