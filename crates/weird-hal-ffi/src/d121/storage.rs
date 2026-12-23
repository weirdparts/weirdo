//! An exclusively owned NOR partition. All foreign offsets are partition-relative.
use crate::*;
use weird_hal::chip::qspi::{Nor, Qspi};

/// Validated application storage, excluding the bootloader and application image.
pub struct Storage {
    nor: Nor<Qspi>,
    offset: u32,
    size: u32,
}
impl Storage {
    /// Limit an owned NOR to an aligned partition selected by board resolution.
    /// The caller must choose a partition not occupied by firmware or other data.
    pub fn new(nor: Nor<Qspi>, offset: u32, size: u32) -> Result<Self, Nor<Qspi>> {
        if size == 0
            || offset % 4096 != 0
            || size % 4096 != 0
            || offset
                .checked_add(size)
                .is_none_or(|end| end > nor.profile().capacity())
        {
            return Err(nor);
        }
        Ok(Self { nor, offset, size })
    }
    pub(crate) fn block_size(&self) -> u32 {
        WEIRD_STORAGE_BLOCK_SIZE
    }
    pub(crate) fn blocks(&self) -> u32 {
        self.size / 4096
    }
    fn address(&self, offset: u32, len: usize) -> Result<u32, u32> {
        if len > self.size as usize
            || offset
                .checked_add(len as u32)
                .is_none_or(|end| end > self.size)
        {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        Ok(self.offset + offset)
    }
    pub(crate) fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), u32> {
        let address = self.address(offset, bytes.len())?;
        self.nor.read(address, bytes).map_err(|_| WEIRD_IO)
    }
    pub(crate) fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<(), u32> {
        let address = self.address(offset, bytes.len())?;
        self.nor.write(address, bytes).map_err(|_| WEIRD_IO)
    }
    pub(crate) fn erase(&mut self, block: u32) -> Result<(), u32> {
        if block >= self.blocks() {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let from = self.offset + block * 4096;
        self.nor.erase(from, from + 4096).map_err(|_| WEIRD_IO)
    }
}
