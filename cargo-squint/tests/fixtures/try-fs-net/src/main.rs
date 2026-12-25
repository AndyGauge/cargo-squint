//! `?`, whole-file reads and writes, address constants, map keys and C strings.
//! Decoys are marked `none`.
use std::collections::{BTreeMap, HashMap};
use std::ffi::{CStr, FromBytesWithNulError};
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug)]
struct Wrapped(io::Error);

impl From<io::Error> for Wrapped {
    fn from(e: io::Error) -> Self {
        Wrapped(e)
    }
}

fn first_even(v: &[u32]) -> Option<u32> {
    // expect-next: walk/question-mark
    let x = match v.first() {
        Some(x) => x,
        None => return None,
    };
    let y = if let Some(y) = v.get(1) { y } else { return None }; // expect: walk/question-mark
    // expect-next: walk/question-mark
    let z = match v.last() {
        None => {
            return None;
        }
        Some(z) => z,
    };
    // expect-next: walk/question-mark
    let w = match v.get(2) {
        Some(w) => w,
        // nothing there
        None => return None,
    };
    let opt = v.get(3).copied();
    // expect-next: walk/question-mark
    let u = match &opt {
        Some(u) => u,
        None => return None,
    };
    let d = match v.get(4) { // none: returns something else
        Some(d) => d,
        None => return Some(0),
    };
    let e = match v.get(5) { // none: the arm isn't the binding
        Some(e) => e + 1,
        None => return None,
    };
    Some(x + y + z + w + *u + d + e)
}

const fn checked_sum(a: u32, b: u32) -> Option<u32> {
    let s = match a.checked_add(b) { // none: `?` isn't allowed in a const fn
        Some(s) => s,
        None => return None,
    };
    Some(s)
}

fn opened(path: &str) -> Result<u64, Wrapped> {
    // expect-next: walk/question-mark
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) => return Err(e.into()),
    };
    // expect-next: walk/question-mark
    let meta = match f.metadata() {
        Ok(m) => m,
        Err(err) => return Err(From::from(err)),
    };
    let again = match File::open(path) { // none: wraps the error by hand
        Ok(f) => f,
        Err(e) => return Err(Wrapped(e)),
    };
    drop(again);
    Ok(meta.len())
}

fn lengths(paths: &[&str]) -> io::Result<Vec<u64>> {
    paths
        .iter()
        .map(|p| {
            // expect-next: walk/question-mark
            let f = match File::open(p) {
                Ok(f) => f,
                Err(e) => return Err(e),
            };
            Ok(f.metadata()?.len())
        })
        .collect()
}

fn read_all(path: &str) -> io::Result<String> {
    let mut s = String::new();
    File::open(path)?.read_to_string(&mut s)?; // expect: walk/fs-read-write
    Ok(s)
}

fn read_bytes(path: &str) -> Vec<u8> {
    let mut file = File::open(path).unwrap();
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).unwrap(); // expect: walk/fs-read-write
    buf
}

fn read_and_count(path: &str) -> io::Result<usize> {
    let mut s = String::new();
    File::open(path)?.read_to_string(&mut s)?; // expect: walk/fs-read-write
    s.push('\n');
    Ok(s.len())
}

fn parse_len(path: &str) -> usize {
    let mut file = File::open(path).unwrap();
    let mut data = String::new();
    file.read_to_string(&mut data).unwrap(); // expect: walk/fs-read-write
    data.trim().len()
}

fn read_twice(path: &str) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut s = String::new();
    f.read_to_string(&mut s)?; // expect: walk/io-read-to-string
    f.read_to_string(&mut s)?; // none: the file is read again
    Ok(s)
}

fn save(path: &str, bytes: &[u8]) -> io::Result<()> {
    File::create(path)?.write_all(bytes)?; // expect: walk/fs-read-write
    let mut w = BufWriter::new(File::create(path)?);
    w.write_all(bytes)?; // none: buffered
    Ok(())
}

fn addresses() -> Vec<IpAddr> {
    vec![
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), // expect: walk/ip-constants
        IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), // expect: walk/ip-constants
        IpAddr::V4(std::net::Ipv4Addr::new(255, 255, 255, 255)), // expect: walk/ip-constants
        IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1)), // expect: walk/ip-constants
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), // none: no name for it
    ]
}

fn keys(by_name: HashMap<String, u32>, by_id: BTreeMap<u32, String>, pairs: Vec<(u8, u8)>) -> usize {
    let names: Vec<String> = by_name.into_iter().map(|(name, _)| name).collect(); // expect: walk/map-into-keys
    let labels: Vec<String> = by_id.into_iter().map(|(_id, label)| label).collect(); // expect: walk/map-into-keys
    let swapped: Vec<(u8, u8)> = pairs.into_iter().map(|(a, b)| (b, a)).collect(); // none: not a projection
    names.len() + labels.len() + swapped.len()
}

fn c_strings() -> Result<usize, FromBytesWithNulError> {
    let a = CStr::from_bytes_with_nul(b"utimensat\0").unwrap(); // expect: walk/c-str-literal
    let b = CStr::from_bytes_with_nul(b"\xffname\x00").expect("constant"); // expect: walk/c-str-literal
    let c = unsafe { CStr::from_bytes_with_nul_unchecked(b"lib.so\0") }; // expect: walk/c-str-literal
    let d = CStr::from_bytes_with_nul(b"ok\0")?; // expect: walk/c-str-literal
    let e = CStr::from_bytes_with_nul(b"a\0b\0").ok(); // expect: walk/c-str-literal
    let f = CStr::from_bytes_until_nul(b"tail\0rest").ok(); // none: another constructor
    Ok(a.count_bytes() + b.count_bytes() + c.count_bytes() + d.count_bytes() + e.map_or(0, CStr::count_bytes) + f.map_or(0, CStr::count_bytes))
}

fn main() {
    println!("{:?}", first_even(&[1, 2, 3, 4, 5, 6]));
    println!("{:?}", checked_sum(1, 2));
    if let Err(Wrapped(e)) = opened("Cargo.toml") {
        println!("{e}");
    }
    println!("{:?}", lengths(&["Cargo.toml"]));
    println!("{:?}", read_all("Cargo.toml").map(|s| s.len()));
    println!("{}", read_bytes("Cargo.toml").len());
    println!("{:?}", read_and_count("Cargo.toml"));
    println!("{}", parse_len("Cargo.toml"));
    println!("{:?}", read_twice("Cargo.toml").map(|s| s.len()));
    println!("{:?}", save("/dev/null", b"x"));
    println!("{:?}", addresses());
    println!("{}", keys(HashMap::new(), BTreeMap::new(), Vec::new()));
    println!("{:?}", c_strings());
}
