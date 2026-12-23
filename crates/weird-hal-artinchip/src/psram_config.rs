// D12x XSPI LUT encoding and training selection, independent of MMIO.

// Address 2 alternates MR2 (ID) with MR4 (writable latency), not four ID bytes.
pub(crate) fn initial_write_dummy(registers: u32) -> Option<u8> {
    match registers {
        0x00c9_00c9 => Some(0),
        0x80c9_80c9 => Some(2),
        _ => None,
    }
}

pub(crate) const fn instruction(opcode: u16, operand: u8) -> u16 {
    (opcode << 10) | (3 << 8) | operand as u16 // eight data lines
}

pub(crate) const fn sequence(command: u8, dummy: u8, read: bool, count: u8) -> [u32; 4] {
    [
        ((instruction(0x11, command) as u32) << 16) | instruction(0x13, 24) as u32,
        ((instruction(0x10, dummy) as u32) << 16)
            | instruction(if read { 0x15 } else { 0x14 }, count - 1) as u32,
        0,
        0,
    ]
}

// Use the middle of the longest contiguous passing interval. Do not bridge
// failing phases or wrap 14 -> 0: phase 15 is a distinct bypass mode.
pub(crate) fn training_phase(mask: u16) -> Option<u8> {
    let mut best_start = 0;
    let mut best_len = 0;
    let mut start = 0;
    let mut len = 0;
    for phase in 0..15 {
        if mask & (1 << phase) != 0 {
            if len == 0 {
                start = phase;
            }
            len += 1;
            if len > best_len {
                best_start = start;
                best_len = len;
            }
        } else {
            len = 0;
        }
    }
    // Reject isolated passing samples; require margin on each side.
    if best_len < 3 {
        None
    } else {
        Some(best_start + (best_len - 1) / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_power_on_id_from_configured_latency_and_corrupt_reads() {
        assert_eq!(initial_write_dummy(0x00c9_00c9), Some(0));
        assert_eq!(initial_write_dummy(0x80c9_80c9), Some(2));
        for value in [0, u32::MAX, 0x80c9_00c9, 0x80c8_80c8, 0xc900_c900] {
            assert_eq!(initial_write_dummy(value), None);
        }
    }
    #[test]
    fn lut_matches_documented_command_address_dummy_data_fields() {
        assert_eq!(sequence(0x80, 2, false, 2), [0x47804f18, 0x43025301, 0, 0]);
        assert_eq!(sequence(0x00, 6, true, 3), [0x47004f18, 0x43065702, 0, 0]);
    }
    #[test]
    fn training_rejects_missing_or_disconnected_windows() {
        assert_eq!(training_phase(0), None);
        assert_eq!(training_phase(0x5555), None);
        assert_eq!(training_phase(0b11), None);
        assert_eq!(training_phase(0x7fff), Some(7));
        assert_eq!(training_phase(0b11111000111), Some(8));
        assert_eq!(training_phase(0b111), Some(1));
        assert_eq!(training_phase(0b111 << 12), Some(13));
        assert_eq!(training_phase(0x8000), None);
    }
}
