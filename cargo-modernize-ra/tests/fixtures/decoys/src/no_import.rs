//! No `use rand` here, so the import check alone would skip these lines.

pub fn roll<R: ::rand::Rng>(r: &mut R) -> u8 {
    r.gen() // expect: rand/gen
}

pub fn other(c: &crate::Codegen) -> u32 {
    c.gen() // expect: none
}

/// Through an alias: the trait is never named here.
pub fn via_alias(b: &crate::store::Dyn) -> u32 {
    b.fetch() // expect: decoys/fetch
}
