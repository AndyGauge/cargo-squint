mod fresh;

pub fn old() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Other, "old")
}
