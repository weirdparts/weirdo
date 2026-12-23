/// Fixed-capacity text line for `core::fmt` without allocation.
pub struct Line {
    bytes: [u8; 128],
    len: usize,
}
impl Line {
    pub const fn new() -> Self {
        Self {
            bytes: [0; 128],
            len: 0,
        }
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        self.bytes
            .get_mut(self.len..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}
