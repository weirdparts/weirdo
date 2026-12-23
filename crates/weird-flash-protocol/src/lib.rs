#![no_std]
#![forbid(unsafe_code)]
//! Flash-agent wire format, shared by the target and native host CLI.
//! Header: `magic[4]`, sequence:u32, address:u32, length:u16, operation/status:u8,
//! reserved:u8. A CRC32 follows the header and optional payload. Little endian.
pub mod diretta;
pub mod fabric;

pub const REQUEST: &[u8; 4] = b"WFD2";
pub const RESPONSE: &[u8; 4] = b"WFR2";
pub const MAX_DATA: usize = 1024;
pub const INFO: u8 = 0;
pub const READ: u8 = 1;
pub const PROGRAM: u8 = 2;
pub const ERASE: u8 = 3;
pub const BAUD: u8 = 4;
pub const ARM: u8 = 5;
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
pub fn header(
    magic: &[u8; 4],
    sequence: u32,
    address: u32,
    length: u16,
    operation: u8,
) -> [u8; 16] {
    let mut h = [0; 16];
    h[..4].copy_from_slice(magic);
    h[4..8].copy_from_slice(&sequence.to_le_bytes());
    h[8..12].copy_from_slice(&address.to_le_bytes());
    h[12..14].copy_from_slice(&length.to_le_bytes());
    h[14] = operation;
    h
}
pub fn payload_len(operation: u8, length: usize) -> Option<usize> {
    if length > MAX_DATA {
        return None;
    }
    match operation {
        INFO | ERASE if length == 0 => Some(0),
        READ if length > 0 => Some(0),
        PROGRAM if length > 0 && length <= 256 => Some(length),
        BAUD if length == 4 => Some(4),
        ARM if length == 8 => Some(8),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_vectors() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        assert_eq!(
            header(REQUEST, 1, 0x100, 256, PROGRAM),
            [87, 70, 68, 50, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 2, 0]
        );
        assert_eq!(payload_len(READ, 1024), Some(0));
        assert_eq!(payload_len(PROGRAM, 257), None);
        assert_eq!(payload_len(255, 0), None);
    }
}
