//! Stop-and-wait USB upload to Diretta. Offsets are relative to one image,
//! never physical addresses. Both ends use the same checksummed framing.
use crate::{MAX_DATA, crc32, header};

pub const PRODUCT: &str = "Diretta Boot";
pub const REQUEST: &[u8; 4] = b"DUB1";
pub const RESPONSE: &[u8; 4] = b"DUR1";
pub const HELLO: u8 = 0;
pub const RAM: u8 = 1;
pub const FLASH: u8 = 2;
pub const DATA: u8 = 3;
pub const FINISH: u8 = 4;
/// Erase only application storage. Early v1 loaders return INVALID.
pub const ERASE: u8 = 5;
pub const OK: u8 = 0;
pub const INVALID: u8 = 1;
pub const STORAGE: u8 = 2;
pub const VERIFY: u8 = 3;
pub const HEADER: usize = 16;
pub const OVERHEAD: usize = HEADER + 4;
pub const FRAME: usize = OVERHEAD + MAX_DATA;
pub const RECORD: usize = 24;
const MAGIC: &[u8; 4] = b"DUP1";

fn word(bytes: &[u8], start: usize) -> u32 {
    u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap())
}

pub fn frame_len(header: &[u8]) -> Option<usize> {
    if header.len() < HEADER || header[15] != 0 {
        return None;
    }
    let length = u16::from_le_bytes([header[12], header[13]]) as usize;
    (length <= MAX_DATA).then_some(OVERHEAD + length)
}

pub struct Packet<'a> {
    pub seq: u32,
    pub offset: u32,
    pub op: u8,
    pub data: &'a [u8],
}

impl<'a> Packet<'a> {
    pub fn encode<'b>(&self, magic: &[u8; 4], out: &'b mut [u8]) -> &'b [u8] {
        assert!(self.data.len() <= MAX_DATA);
        let end = HEADER + self.data.len();
        out[..HEADER].copy_from_slice(&header(
            magic,
            self.seq,
            self.offset,
            self.data.len() as u16,
            self.op,
        ));
        out[HEADER..end].copy_from_slice(self.data);
        let sum = crc32(&out[..end]);
        out[end..end + 4].copy_from_slice(&sum.to_le_bytes());
        &out[..end + 4]
    }

    pub fn decode(magic: &[u8; 4], bytes: &'a [u8]) -> Option<Self> {
        if frame_len(bytes)? != bytes.len() || &bytes[..4] != magic {
            return None;
        }
        let end = bytes.len() - 4;
        (crc32(&bytes[..end]) == word(bytes, end)).then(|| Self {
            seq: word(bytes, 4),
            offset: word(bytes, 8),
            op: bytes[14],
            data: &bytes[HEADER..end],
        })
    }
}

/// Sizes and checksums of the two independent payloads. The first word
/// is programmed last. Stored records always describe flash applications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub program: u32,
    pub program_crc: u32,
    pub fabric: u32,
    pub fabric_crc: u32,
}

impl Image {
    pub fn new(program: &[u8], fabric: &[u8]) -> Self {
        Self {
            program: program.len() as u32,
            program_crc: crc32(program),
            fabric: fabric.len() as u32,
            fabric_crc: crc32(fabric),
        }
    }

    pub fn record(self) -> [u8; RECORD] {
        let mut out = [0; RECORD];
        out[..4].copy_from_slice(MAGIC);
        out[4..8].copy_from_slice(&self.program.to_le_bytes());
        out[8..12].copy_from_slice(&self.program_crc.to_le_bytes());
        out[12..16].copy_from_slice(&self.fabric.to_le_bytes());
        out[16..20].copy_from_slice(&self.fabric_crc.to_le_bytes());
        let sum = crc32(&out[..20]);
        out[20..].copy_from_slice(&sum.to_le_bytes());
        out
    }

    pub fn parse(bytes: &[u8], limit: u32, fabric_size: u32) -> Option<Self> {
        if bytes.len() != RECORD || &bytes[..4] != MAGIC || crc32(&bytes[..20]) != word(bytes, 20) {
            return None;
        }
        let image = Self {
            program: word(bytes, 4),
            program_crc: word(bytes, 8),
            fabric: word(bytes, 12),
            fabric_crc: word(bytes, 16),
        };
        (image.program > 0
            && image.program <= limit
            && image.program.is_multiple_of(4)
            && (image.fabric == fabric_size || (image.fabric == 0 && image.fabric_crc == 0)))
            .then_some(image)
    }
}

/// The layout comes from the board resolver. A transfer cannot name an
/// address outside these two ranges or supply its own jump target.
#[derive(Clone, Copy)]
pub struct Layout {
    pub program: u32,
    pub limit: u32,
    pub fabric: u32,
    pub fabric_size: u32,
    pub persistent: bool,
}

pub trait Storage {
    /// Invalidate the previous record before modifying either payload.
    fn invalidate(&mut self) -> bool;
    fn erase_application(&mut self) -> bool;
    fn write(&mut self, persistent: bool, address: u32, bytes: &[u8]) -> bool;
    fn verify(&self, layout: Layout, image: Image) -> bool;
    fn commit(&mut self, record: &[u8; RECORD]) -> bool;
}

/// A failed transaction can only be restarted by a fresh handshake.
#[derive(Default)]
pub struct Session {
    next: u32,
    transfer: Option<(Layout, Image, u32)>,
}

impl Session {
    pub fn handle(
        &mut self,
        p: Packet<'_>,
        ram: Layout,
        flash: Layout,
        storage: &mut impl Storage,
    ) -> Result<Option<u32>, u8> {
        let next = core::mem::take(&mut self.next);
        let transfer = self.transfer.take();
        if p.op == HELLO && p.seq == 0 && p.offset == 0 && p.data.is_empty() {
            self.next = 1;
            return Ok(None);
        }
        if next == 0 || p.seq != next {
            return Err(INVALID);
        }
        match (p.op, transfer) {
            (ERASE, None) if p.seq == 1 && p.offset == 0 && p.data.is_empty() => {
                if !storage.invalidate() || !storage.erase_application() {
                    return Err(STORAGE);
                }
                return Ok(None);
            }
            (RAM | FLASH, None) if p.offset == 0 => {
                let layout = if p.op == RAM { ram } else { flash };
                let image =
                    Image::parse(p.data, layout.limit, layout.fabric_size).ok_or(INVALID)?;
                if layout.persistent && !storage.invalidate() {
                    return Err(STORAGE);
                }
                self.transfer = Some((layout, image, 0));
            }
            (DATA, Some((layout, image, offset))) if p.offset == offset => {
                let (base, pos, length) = if offset < image.program {
                    (layout.program, offset, image.program)
                } else {
                    (layout.fabric, offset - image.program, image.fabric)
                };
                let count = p.data.len() as u32;
                if count == 0 || !count.is_multiple_of(4) || count > length - pos {
                    return Err(INVALID);
                }
                if !storage.write(layout.persistent, base + pos, p.data) {
                    return Err(STORAGE);
                }
                self.transfer = Some((layout, image, offset + count));
            }
            (FINISH, Some((layout, image, offset)))
                if p.offset == offset
                    && offset == image.program + image.fabric
                    && p.data.is_empty() =>
            {
                if !storage.verify(layout, image) {
                    return Err(VERIFY);
                }
                if layout.persistent && !storage.commit(&image.record()) {
                    return Err(STORAGE);
                }
                return Ok(Some(layout.program));
            }
            _ => return Err(INVALID),
        }
        self.next = next + 1;
        Ok(None)
    }
}
