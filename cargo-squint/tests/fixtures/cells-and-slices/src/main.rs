//! Cells, thread locals, `map_or`, prefixes and slice loops. Decoys are marked `none`.
use std::cell::{Cell, RefCell};

thread_local! {
    static COUNT: Cell<u32> = const { Cell::new(0) };
    static NAME: RefCell<String> = RefCell::new(String::new());
}

struct Stats {
    hits: Cell<u32>,
    misses: Cell<u32>,
}

struct Knob {
    level: u32,
}

impl Knob {
    fn get(&self) -> u32 {
        self.level
    }
    fn set(&mut self, level: u32) {
        self.level = level;
    }
}

fn cells(stats: &Stats, knob: &mut Knob) {
    stats.hits.set(stats.hits.get() + 1); // expect: rusty/cell-update
    let v = 2;
    stats.misses.set(stats.misses.get() * v); // expect: rusty/cell-update
    stats.hits.set(stats.misses.get()); // expect: none
    let k = knob.get(); // expect: none
    knob.set(k + 1); // expect: none
    COUNT.with(|c| c.set(c.get() + 1)); // expect: rusty/local-key-update
}

fn thread_locals() -> u32 {
    COUNT.with(|c| c.set(7)); // expect: rusty/local-key-accessor
    let old = COUNT.with(|c| c.replace(3)); // expect: rusty/local-key-accessor
    NAME.with(|n| *n.borrow_mut() = String::from("x")); // expect: rusty/local-key-accessor
    let len = NAME.with(|n| n.borrow().len()); // expect: none
    COUNT.with(|c| c.get()) + old + len as u32 // expect: rusty/local-key-accessor
}

fn defaults(name: Option<&str>, r: Result<u8, ()>) -> (String, Vec<u8>, usize) {
    let upper = name.map_or(String::new(), |n| n.to_uppercase()); // expect: rusty/map-or-default
    let bytes = r.map_or(Vec::new(), |b| vec![b]); // expect: rusty/map-or-default
    let n = name.map_or_else(Default::default, str::len); // expect: rusty/map-or-default
    let flag = name.map_or(false, |n| n.is_empty()); // expect: rusty/is-some-and
    let _ = flag;
    (upper, bytes, n)
}

fn strip<'a>(line: &'a str, word: &str) -> &'a str {
    if line.starts_with("last") { // expect: walk/manual-strip
        return &line[4..];
    }
    if line.ends_with(word) { // expect: walk/manual-strip
        return &line[..line.len() - word.len()];
    }
    if line.starts_with("x") { // expect: none
        return &line[2..];
    }
    line
}

fn fill(table: &mut [Option<u8>], counts: &mut [i32; 4], other: &mut Vec<u32>) {
    // expect-next: walk/slice-fill
    for slot in table.iter_mut() {
        *slot = None;
    }
    // expect-next: walk/slice-fill
    for c in &mut *counts {
        *c = -1;
    }
    // expect-next: walk/slice-fill
    for c in counts.iter_mut() {
        *c = 0; // reset: a comment keeps the loop for a hand edit
    }
    for (i, o) in other.iter_mut().enumerate() { // expect: none
        *o = i as u32;
    }
    for o in other.iter_mut() { // expect: none
        *o += 1;
    }
}

fn main() {
    let stats = Stats { hits: Cell::new(0), misses: Cell::new(1) };
    let mut knob = Knob { level: 0 };
    cells(&stats, &mut knob);
    let mut table = [Some(1u8); 3];
    let mut counts = [0; 4];
    let mut other = vec![1, 2];
    fill(&mut table, &mut counts, &mut other);
    println!("{} {:?} {} {}", thread_locals(), defaults(Some("a"), Ok(1)), strip("lastday", "day"), stats.hits.get());
}
