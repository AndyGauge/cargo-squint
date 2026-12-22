//! No `use rand` here, so the import check alone would skip these lines.

pub fn roll<R: ::rand::Rng>(r: &mut R) -> u8 {
    r.gen() // expect: rand/gen
}

pub fn other(c: &crate::Codegen) -> u32 {
    c.gen() // expect: none
}
