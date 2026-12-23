#![no_std]
#![forbid(unsafe_code)]
//! Experimental fixed-address RV32IMAC/ILP32 application envelope.
//!
//! A checked header describes initialized bytes, zero-filled image memory and a
//! separate stack. CRC32 detects accidental corruption; this is not secure boot.
//! Validation grants no permission to execute arbitrary bytes or access hardware.
use weird_chip_config::d121::Part;

/// Encoded header size. All integer fields use little endian.
pub const HEADER_LEN: usize = 128;
/// Format marker, followed by version 1 at offset 8.
pub const MAGIC: &[u8; 8] = b"WEIRDAPP";
/// PSRAM base and fixed handoff-record location, outside application storage.
pub const BASE: u32 = 0x4000_0000;
/// Initial 64 KiB is reserved for first-stage state and the handoff record.
pub const APP_MIN: u32 = BASE + 64 * 1024;
/// Table-free checksum suitable for the small first stage.
pub const CRC: crc::Crc<u32, crc::NoTable> =
    crc::Crc::<u32, crc::NoTable>::new(&crc::CRC_32_ISO_HDLC);

/// Reasons an image cannot be loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Unknown version, magic, header length or nonzero reserved bytes.
    Format,
    /// Header or initialized payload checksum differs.
    Checksum,
    /// Exact chip, capacity or board fingerprint differs from loader policy.
    Identity,
    /// Image length, address, alignment or entry is invalid.
    Image,
    /// Stack is outside memory, too small, unaligned or overlaps the image.
    Stack,
    /// Global pointer is outside the reserved application address range.
    GlobalPointer,
    /// Input/output storage length differs from the declared extent.
    Length,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Format => "unsupported application header",
            Self::Checksum => "application checksum mismatch",
            Self::Identity => "application chip or board identity mismatch",
            Self::Image => "invalid application image range or entry",
            Self::Stack => "invalid or overlapping application stack",
            Self::GlobalPointer => "invalid application global pointer",
            Self::Length => "application storage length mismatch",
        })
    }
}
impl core::error::Error for Error {}

/// Trusted loader configuration; never obtain it from the incoming image.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// Exact chip that owns the initialized memory.
    pub part: Part,
    /// Fingerprint generated from the same resolved board configuration.
    pub board: [u8; 32],
}

/// Untrusted image metadata. Use [`Header::validate`] before loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Exact chip variant.
    pub part: Part,
    /// Resolved board fingerprint.
    pub board: [u8; 32],
    /// Absolute address of the first initialized byte.
    pub load: u32,
    /// Initialized byte count, excluding the header.
    pub file_size: u32,
    /// Total image extent, including zero-filled BSS/heap but excluding stack.
    pub memory_size: u32,
    /// Executable entry, inside initialized bytes.
    pub entry: u32,
    /// Inclusive stack allocation start.
    pub stack_bottom: u32,
    /// Exclusive stack end and initial stack pointer, aligned to 16 bytes.
    pub stack_top: u32,
    /// Initial RISC-V global pointer.
    pub global_pointer: u32,
    /// CRC32 of exactly `file_size` initialized bytes.
    pub payload_crc: u32,
}

/// Validated addresses. Fields stay private so callers cannot bypass checks.
#[derive(Clone, Copy, Debug)]
pub struct Layout(Header);

fn word(bytes: &[u8; HEADER_LEN], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
fn put(bytes: &mut [u8; HEADER_LEN], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn chip_id(part: Part) -> u32 {
    match part {
        Part::D121Bav => 1,
        Part::D121Bbv => 2,
        _ => 0,
    }
}

impl Header {
    /// Encode canonical metadata with its header checksum. Still requires layout
    /// validation; encoding alone does not establish trust in caller values.
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut bytes = [0; HEADER_LEN];
        bytes[..8].copy_from_slice(MAGIC);
        for (at, value) in [
            (8, 1),
            (12, HEADER_LEN as u32),
            (16, chip_id(self.part)),
            (20, self.part.psram_bytes() as u32),
            (56, self.load),
            (60, self.file_size),
            (64, self.memory_size),
            (68, self.entry),
            (72, self.stack_bottom),
            (76, self.stack_top),
            (80, self.global_pointer),
            (84, self.payload_crc),
        ] {
            put(&mut bytes, at, value);
        }
        bytes[24..56].copy_from_slice(&self.board);
        let checksum = CRC.checksum(&bytes[..88]);
        put(&mut bytes, 88, checksum);
        bytes
    }

    /// Decode a complete header, rejecting corruption and unknown fields before
    /// checking it against trusted policy. Does not inspect payload bytes.
    pub fn decode(bytes: &[u8; HEADER_LEN], policy: Policy) -> Result<Layout, Error> {
        if &bytes[..8] != MAGIC
            || word(bytes, 8) != 1
            || word(bytes, 12) != HEADER_LEN as u32
            || bytes[92..].iter().any(|&b| b != 0)
        {
            return Err(Error::Format);
        }
        if CRC.checksum(&bytes[..88]) != word(bytes, 88) {
            return Err(Error::Checksum);
        }
        if word(bytes, 16) != chip_id(policy.part)
            || word(bytes, 20) != policy.part.psram_bytes() as u32
            || bytes[24..56] != policy.board
        {
            return Err(Error::Identity);
        }
        Self {
            part: policy.part,
            board: policy.board,
            load: word(bytes, 56),
            file_size: word(bytes, 60),
            memory_size: word(bytes, 64),
            entry: word(bytes, 68),
            stack_bottom: word(bytes, 72),
            stack_top: word(bytes, 76),
            global_pointer: word(bytes, 80),
            payload_crc: word(bytes, 84),
        }
        .validate(policy)
    }

    /// Check bounds and non-overlap without accessing or modifying memory.
    pub fn validate(self, policy: Policy) -> Result<Layout, Error> {
        if self.part != policy.part || self.board != policy.board {
            return Err(Error::Identity);
        }
        let end = BASE + policy.part.psram_bytes() as u32;
        let file_end = self.load.checked_add(self.file_size).ok_or(Error::Image)?;
        let memory_end = self
            .load
            .checked_add(self.memory_size)
            .ok_or(Error::Image)?;
        if self.load < APP_MIN
            || !self.load.is_multiple_of(64)
            || self.file_size == 0
            || self.file_size > self.memory_size
            || memory_end > end
            || self.entry < self.load
            || self.entry >= file_end
            || !self.entry.is_multiple_of(2)
        {
            return Err(Error::Image);
        }
        let stack_size = self
            .stack_top
            .checked_sub(self.stack_bottom)
            .ok_or(Error::Stack)?;
        if self.stack_bottom < memory_end
            || self.stack_top > end
            || !self.stack_bottom.is_multiple_of(16)
            || !self.stack_top.is_multiple_of(16)
            || !(4096..=1024 * 1024).contains(&stack_size)
        {
            return Err(Error::Stack);
        }
        if self.global_pointer < self.load
            || self.global_pointer >= self.stack_bottom
            || !self.global_pointer.is_multiple_of(4)
        {
            return Err(Error::GlobalPointer);
        }
        Ok(Layout(self))
    }
}

impl Layout {
    /// Check that the complete stored envelope fits an independently declared
    /// partition. Call before reading payload bytes from persistent storage.
    pub fn check_storage(self, capacity: u32) -> Result<(), Error> {
        if self
            .0
            .file_size
            .checked_add(HEADER_LEN as u32)
            .is_none_or(|size| size > capacity)
        {
            return Err(Error::Length);
        }
        Ok(())
    }
    /// A copy of validated metadata; changing it does not change this layout.
    pub fn header(self) -> Header {
        self.0
    }
    /// Entire image destination relative to PSRAM base, including BSS/heap.
    pub fn image_range(self) -> core::ops::Range<usize> {
        let start = (self.0.load - BASE) as usize;
        start..start + self.0.memory_size as usize
    }
    /// Stack destination relative to PSRAM base.
    pub fn stack_range(self) -> core::ops::Range<usize> {
        (self.0.stack_bottom - BASE) as usize..(self.0.stack_top - BASE) as usize
    }
    /// First unreserved PSRAM address. Bytes below it must not be returned as
    /// mutable application memory owners after handoff.
    pub fn free_start(self) -> u32 {
        self.0.stack_top
    }
    /// Verify initialized bytes before executing, including after readback.
    pub fn verify(self, payload: &[u8]) -> Result<(), Error> {
        if payload.len() != self.0.file_size as usize {
            return Err(Error::Length);
        }
        if CRC.checksum(payload) != self.0.payload_crc {
            return Err(Error::Checksum);
        }
        Ok(())
    }
    /// Initialize a dedicated image slice. All checks finish before mutation.
    /// The caller retains responsibility for exclusive, initialized storage and
    /// separate stack/loader ownership. No executable pointer is returned.
    pub fn copy_image(self, payload: &[u8], destination: &mut [u8]) -> Result<(), Error> {
        self.verify(payload)?;
        if destination.len() != self.0.memory_size as usize {
            return Err(Error::Length);
        }
        destination[..payload.len()].copy_from_slice(payload);
        destination[payload.len()..].fill(0);
        self.verify(&destination[..payload.len()])
    }
}

#[cfg(test)]
mod tests;
