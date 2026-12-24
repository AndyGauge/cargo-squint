//! `assert!(matches!(..))` → `assert_matches!`, which isn't in the prelude: the fix imports it.

#[derive(Debug)]
enum Tok {
    Ident(String),
    Num(u32),
}

fn main() {
    let t = Tok::Num(3);
    assert!(matches!(t, Tok::Num(1..=3)));
    assert!(matches!(t, Tok::Num(_)), "not a number");
    debug_assert!(matches!(t, Tok::Num(n) if n > 0), "bad {:?}", t);
    if let Tok::Ident(name) = Tok::Ident(String::new()) {
        assert!(name.is_empty());
    }
}
