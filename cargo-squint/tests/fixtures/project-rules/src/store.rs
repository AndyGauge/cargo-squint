pub trait Backend {
    fn fetch(&self) -> u32;
}
