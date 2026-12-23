//! Each `expect:` comment names the owner-checked finding that must survive on its line
//! after rust-analyzer refines the scan; `none` means any finding there must be dropped.
#![allow(deprecated, dead_code, unused)]
mod no_import;
mod store;

use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

static READY: AtomicBool = AtomicBool::new(false);

/// Not an `AtomicBool`, with a `store` that takes an `Ordering` too.
struct Shelf;
impl Shelf {
    fn store(&self, _: bool, _: Ordering) {}
}

/// Not rand: a code generator with its own `gen`.
pub struct Codegen;
impl Codegen {
    pub fn gen(&self) -> u32 { 1 }
    fn gen_range(&self, _: u32) -> u32 { 2 }
    fn description(&self) -> &str { "codegen" }
}

/// Not str: a text buffer with its own `trim_left`.
struct Buffer(String);
impl Buffer {
    fn trim_left(&self) -> &str { &self.0 }
}

/// A local trait with the same method name as `Rng::gen`.
mod mine {
    pub trait Gen {
        fn gen(&self) -> u8;
    }
    impl Gen for u8 {
        fn gen(&self) -> u8 { *self }
    }
    pub fn gen_range(n: u32) -> u32 { n }
}

#[derive(Debug)]
struct MyError;
impl fmt::Display for MyError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("my error") }
}
impl Error for MyError {
    fn description(&self) -> &str { "my error" }
}

fn main() {
    let mut rng = StdRng::from_entropy(); // expect: rand/from_entropy
    let a: u32 = rng.gen(); // expect: rand/gen
    let b = rng.gen_range(0..10); // expect: rand/gen_range
    let c = Codegen.gen(); // expect: none
    let d = Codegen.gen_range(3); // expect: none
    let e = MyError.description().len(); // expect: std/error-description
    let f = Codegen.description().len(); // expect: none
    let g = "  x".trim_left(); // expect: rusty/trim_left
    let h = Buffer(" y".into()).trim_left().len(); // expect: none

    // Through a macro: the call is only a method call once expanded.
    println!("{}", rng.gen::<u8>()); // expect: rand/gen
    // The macro's tokens must not resolve as the call around them.
    let i = format!("{}", Codegen.gen()).trim_left().len(); // expect: rusty/trim_left

    // Paths and qualified calls.
    let j = <StdRng as SeedableRng>::from_entropy(); // expect: rand/from_entropy
    let k: u8 = Rng::gen(&mut rng); // expect: rand/gen
    let l = mine::gen_range(4); // expect: none

    // A local trait method of the same name.
    use mine::Gen;
    let m = 5u8.gen(); // expect: none

    // Autoderef and trait objects.
    let n = String::from(" z").trim_left().len(); // expect: rusty/trim_left
    let boxed: Box<dyn Error> = Box::new(MyError);
    let o = boxed.description().len(); // expect: std/error-description

    // An argument rule: only the `AtomicBool` store, only with another variant.
    READY.store(true, Ordering::Relaxed); // expect: decoys/seqcst
    Shelf.store(true, Ordering::Relaxed); // expect: none

    // A pattern rule with an owner: `Result` has `map_or` but no `is_none_or`.
    let p = Some(3).map_or(true, |v| v > 2); // expect: rusty/is-none-or
    let q = "4".parse::<u8>().map_or(true, |v| v > 2); // expect: none
}
