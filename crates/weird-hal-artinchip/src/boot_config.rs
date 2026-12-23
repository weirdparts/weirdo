//! ROM upgrade entry selection from vendor code and the Q343 factory PBP.

pub(crate) fn recovery_entry(date: &[u8; 10]) -> Option<(usize, usize)> {
    // Q343 factory PBP: date selection at flash 0xe48..0xeba chooses the
    // table at 0x4a04 for this exact date. Its upgrade slot at +0x7c is
    // 0x30004f50; the caller at 0x3fc2 uses SP=0x30042f00.
    if date == b"2024-01-08" {
        return Some((0x3000_4f50, 0x3004_2f00));
    }
    // Luban-Lite d12x/boot_rom.c uses byte 0x30000066 for newer ROMs.
    // This is a character in the build date, not a numeric revision counter.
    match date[6] {
        0x33 => Some((0x3000_7be6, 0x3004_4000)),
        0x37 => Some((0x3000_7dd0, 0x3004_4000)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_rom_requires_exact_build_date() {
        assert_eq!(
            recovery_entry(b"2024-01-08"),
            Some((0x3000_4f50, 0x3004_2f00))
        );
        for date in [
            b"2024-01-09",
            b"2023-01-08",
            b"2023-05-05",
            b"\0\0\0\0\0\0\0\0\0\0",
        ] {
            assert_eq!(recovery_entry(date), None);
        }
    }

    #[test]
    fn newer_vendor_entries_keep_their_stack_convention() {
        assert_eq!(
            recovery_entry(b"2024-03-01"),
            Some((0x3000_7be6, 0x3004_4000))
        );
        assert_eq!(
            recovery_entry(b"2024-07-01"),
            Some((0x3000_7dd0, 0x3004_4000))
        );
    }
}
