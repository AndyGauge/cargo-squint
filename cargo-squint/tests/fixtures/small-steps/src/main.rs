//! Small one-call replacements, by release. Decoys are marked `none`.
use std::f64::consts::PI;
use std::fs::OpenOptions;
use std::io::{self, Cursor, Seek, SeekFrom, Write};
use std::mem;

const WORD: usize = mem::size_of::<usize>() * 8; // expect: walk/int-bits
const PAGE: usize = 4096;

struct Angle(f32);

#[cfg(any())] // expect: walk/cfg-boolean
fn never() {}

#[cfg_attr(all(), derive(Debug))] // expect: walk/cfg-boolean
struct Always;

#[cfg_attr(any(unix, windows), derive(Clone))] // none: a real predicate
struct Platform;

fn iterators(words: &[&str], groups: Vec<Vec<u8>>) -> (Option<usize>, usize) {
    let first = words.iter().filter_map(|w| w.parse().ok()).next(); // expect: walk/find-map
    let flat: Vec<u8> = groups.into_iter().flat_map(|g| g).collect(); // expect: walk/flat-map-identity
    let lens: Vec<usize> = words.iter().flat_map(|w| w.find('x')).collect(); // none: not the identity
    (first, flat.len() + lens.len())
}

fn report(e: &str) {
    writeln!(io::stderr(), "error: {}", e).unwrap(); // expect: walk/eprintln
    write!(std::io::stdout(), "done\n").expect("stdout"); // expect: walk/eprintln
    let _ = writeln!(io::stderr(), "ignored"); // none: errors were ignored, `eprintln!` panics
}

fn classify(b: u8) -> &'static str {
    #[allow(ellipsis_inclusive_range_patterns)]
    match b {
        b'0'...b'9' => "digit", // expect: walk/dotdotdot-range
        b'a'..=b'z' => "lower", // none: already `..=`
        _ => "other",
    }
}

fn geometry(r: f64, a: Angle) -> f64 {
    let full = 2.0 * PI; // expect: walk/tau
    let narrow = std::f32::consts::PI * 2.0; // expect: walk/tau
    let half = PI / 2.0; // none
    full * r + half + f64::from(narrow * a.0)
}

fn seeks(data: &[u8]) -> io::Result<u64> {
    let mut c = Cursor::new(data);
    let pos = c.seek(SeekFrom::Current(0))?; // expect: walk/stream-position
    let end = c.seek(SeekFrom::End(0))?; // none: another position
    Ok(pos + end)
}

// `stream_position` and `flatten` defined the old way: reported, but the fix would call itself.
struct Tape(Cursor<Vec<u8>>);

struct Nested(Vec<Vec<u8>>);

impl Nested {
    fn flatten(self) -> Vec<u8> {
        self.0.into_iter().flat_map(|v| v).collect() // expect: walk/flat-map-identity
    }
}


impl Tape {
    fn stream_position(&mut self) -> io::Result<u64> {
        self.0.seek(SeekFrom::Current(0)) // expect: walk/stream-position
    }
}

fn sizes(bits: usize) -> bool {
    let wide = mem::size_of::<u64>() * 8 < bits; // expect: walk/int-bits
    let generic = 8 * mem::size_of::<Angle>(); // none: not an integer type
    wide || generic > WORD
}

fn arithmetic(a: u32, b: u32, len: usize, n: u64) -> u64 {
    let gap = if a > b { a - b } else { b - a }; // expect: walk/abs-diff
    let pages = (len + PAGE - 1) / PAGE; // expect: walk/div-ceil
    let bytes = (len + 7) / 8; // expect: walk/div-ceil
    let halves = (len + 1) / 3; // none: not a ceiling
    let top = 63 - n.leading_zeros(); // expect: walk/ilog2
    u64::from(gap + top) + (pages + bytes + halves) as u64
}

fn files(path: &str, cache: &mut Option<Vec<u8>>) -> io::Result<()> {
    let f = OpenOptions::new().write(true).create_new(true).open(path)?; // expect: walk/file-create-new
    let g = OpenOptions::new().append(true).create_new(true).open(path); // none: appends
    drop((f, g));
    cache.get_or_insert_with(Default::default).push(1); // expect: walk/get-or-insert-default
    cache.get_or_insert_with(|| vec![0]).push(2); // none: not the default
    Ok(())
}

fn main() {
    if cfg!(not(any())) { // expect: walk/cfg-boolean
        println!("{:?} {}", Always, std::mem::size_of::<Platform>());
    }
    println!("{:?}", iterators(&["a", "1"], vec![vec![1]]));
    report("x");
    println!("{}", classify(b'5'));
    println!("{}", geometry(1.0, Angle(1.0)));
    println!("{:?}", seeks(b"abc"));
    println!("{:?}", Tape(Cursor::new(vec![])).stream_position());
    println!("{:?}", Nested(vec![vec![1]]).flatten());
    println!("{}", sizes(3));
    println!("{}", arithmetic(1, 2, 3, 4));
    let _ = std::fs::remove_file("/tmp/small-steps-probe");
    println!("{:?}", files("/tmp/small-steps-probe", &mut None));
}
