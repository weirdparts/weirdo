//! The configuration image under construction and its ownership enforcement.

use crate::ownership::{Ownership, Writer};
use anyhow::Result;

pub struct Canvas {
    /// The 8-byte header [DEVICE_ID | max_index].
    pub header: Vec<u8>,
    /// The 99,936-byte decoded configuration payload.
    pub image: Vec<u8>,
    pub ownership: Ownership,
}

impl Canvas {
    pub fn new(header: Vec<u8>, image: Vec<u8>) -> Canvas {
        let ownership = Ownership::new(image.len());
        Canvas {
            header,
            image,
            ownership,
        }
    }

    /// `image[byte] |= mask` through a feature writer.
    pub fn set(&mut self, writer: &Writer, byte: usize, mask: u8, owner: &str) -> Result<()> {
        self.image[byte] |= mask;
        self.ownership.touch_feature(writer, byte, mask, owner)
    }

    /// `image[byte] &= ~mask` through a feature writer.
    pub fn clear(&mut self, writer: &Writer, byte: usize, mask: u8, owner: &str) -> Result<()> {
        self.image[byte] &= !mask;
        self.ownership.touch_feature(writer, byte, mask, owner)
    }
}
