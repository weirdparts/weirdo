//! CH32X035G8U6 code flash packets. The CLI's synchronous native wchisp
//! transport cannot run in a browser. This subset has no option-byte,
//! data-flash, unprotect or arbitrary-address operations.
use super::{FRAME, PROGRAM};

const CHIP: u8 = 0x56;
const CHUNK: usize = 56;
pub(super) const LIMIT: usize = 60 * 1024; // Leave the last 2 KiB for storage.

// Return a transport byte (0..255), or a negative validation error.
// FRAME contains the payload of the ROM's READ_CONFIG(0x1f) response.
#[unsafe(no_mangle)]
pub extern "C" fn chiare_config(len: usize) -> i32 {
    if !(26..=60).contains(&len) {
        return -1;
    }
    // SAFETY: one synchronous call on the instance's fixed packet buffer.
    let config = unsafe { &FRAME[..len] };
    if config[..2] != [0x1f, 0] {
        return -1;
    }
    if config[2..4] != [0xa5, 0x5a] || config[10..14] != [0xff; 4] {
        return -2;
    }
    let uid = &config[18..26];
    let word = |i: usize| u16::from_le_bytes([uid[i], uid[i + 1]]);
    if uid == [0; 8] || word(0).wrapping_add(word(2)).wrapping_add(word(4)) != word(6) {
        return -1;
    }
    i32::from(uid.iter().copied().fold(0u8, u8::wrapping_add))
}

// Number of 56-byte packets per pass. Zero indicates an invalid application.
#[unsafe(no_mangle)]
pub extern "C" fn chiare_chunks(size: usize) -> usize {
    if size > LIMIT {
        0
    } else {
        size.div_ceil(CHUNK)
    }
}

// The final program packet is empty. Verify only the actual padded bytes.
#[unsafe(no_mangle)]
pub extern "C" fn chiare_packet(size: usize, index: usize, verify: bool, mask: u8) -> usize {
    let count = chiare_chunks(size);
    if count == 0 || index > count || (verify && index == count) {
        return 0;
    }
    let end = size.next_multiple_of(8);
    let offset = (index * CHUNK).min(end);
    let n = (end - offset).min(CHUNK);
    // SAFETY: size and index are bounded above. No imports or callbacks,
    // and PROGRAM and FRAME are disjoint.
    let (code, frame) = unsafe { (&PROGRAM[..size], &mut FRAME[..64]) };
    frame[..3].copy_from_slice(&[if verify { 0xa6 } else { 0xa5 }, (5 + n) as u8, 0]);
    frame[3..7].copy_from_slice(&(offset as u32).to_le_bytes());
    frame[7] = 0;
    for (i, byte) in frame[8..8 + n].iter_mut().enumerate() {
        let transport = if i % 8 == 7 {
            mask.wrapping_add(CHIP)
        } else {
            mask
        };
        *byte = code.get(offset + i).copied().unwrap_or(0xff) ^ transport;
    }
    8 + n
}
