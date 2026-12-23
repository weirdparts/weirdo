pub mod ag32;
pub mod ag32_flash;
pub mod ag32_usb;
pub mod ch32;
pub mod d121;
pub mod image;
pub mod wch;

use anyhow::Result;
use std::time::Duration;

/// Transport boundary: loaders do not own terminal settings or board detection.
pub trait Link {
    fn read_exact(&mut self, data: &mut [u8], timeout: Duration) -> Result<()>;
    fn write_all(&mut self, data: &[u8]) -> Result<()>;
}

pub struct ChipInfo {
    pub description: String,
    pub boot_stage: u8,
}

/// Implement per chip/protocol; board profiles select a backend and reset policy.
pub trait Loader {
    fn connect(&mut self, initiate: bool) -> Result<()>;
    fn info(&mut self) -> Result<ChipInfo>;
    fn run_ram(&mut self, image: &[u8]) -> Result<()>;
}

impl<T: Link + ?Sized> Link for &mut T {
    fn read_exact(&mut self, data: &mut [u8], timeout: Duration) -> Result<()> {
        (**self).read_exact(data, timeout)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        (**self).write_all(data)
    }
}
