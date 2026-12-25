//! What Rust 1.101 replaces. Decoys are marked `none`.
use std::convert::Infallible;
use unwrap_infallible::UnwrapInfallible;

enum Void {}

fn parse(s: &str) -> Result<usize, Infallible> {
    Ok(s.len())
}

fn never_fails() -> Result<Infallible, String> {
    Err("boom".into())
}

fn own_void() -> Result<u8, Void> {
    Ok(1)
}

fn infallible() -> usize {
    // expect-next: walk/into-ok
    let a = match parse("ab") {
        Ok(n) => n,
        Err(e) => match e {},
    };
    let b = parse("abc").unwrap_or_else(|never| match never {}); // expect: walk/into-ok
    // expect-next: walk/into-ok
    let c = match never_fails() {
        #[allow(unreachable_patterns)]
        Ok(never) => match never {},
        Err(message) => message,
    };
    let d = parse("x").unwrap_infallible(); // expect: std/unwrap-infallible
    // expect-next: walk/into-ok
    let e = match own_void() {
        Ok(v) => usize::from(v),
        Err(void) => match void {},
    };
    let f = match parse("abcd") { // none: a real error arm
        Ok(n) => n,
        Err(_) => 0,
    };
    a + b + c.len() + d + e + f
}

fn split(bytes: &[u8], sep: u8) -> Option<(&[u8], &[u8])> {
    bytes.iter().position(|b| *b == sep).map(|i| (&bytes[..i], &bytes[i + 1..])) // expect: walk/slice-split-once
}

fn rsplit(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    bytes.iter().rposition(|b| *b == b'/').map(|i| (&bytes[..i], &bytes[i + 1..])) // expect: walk/slice-split-once
}

fn keep_sep(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    bytes.iter().position(|b| *b == b'=').map(|i| (&bytes[..i], &bytes[i..])) // none: keeps the separator
}

#[allow(deprecated)]
fn zeros() -> Vec<u8> {
    std::vec::from_elem(0, 4) // expect: std/vec-from-elem
}

fn main() {
    println!("{}", infallible());
    println!("{:?} {:?} {:?}", split(b"a=b", b'='), rsplit(b"a/b/c"), keep_sep(b"k=v"));
    println!("{:?}", zeros());
}
