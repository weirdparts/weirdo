//! 1-Wire bus master on IO0 (standard speed), plus CRC-8 and ROM search.
//!
//! See `asm/onewire.asm` for the mailbox protocol. The PIOC times every
//! slot; the host runs the ROM search state machine ([`Search`]) one
//! triplet at a time, as with a DS2482 bridge.
use weird_pioc::Program;

/// The assembled program.
pub const PROGRAM: Program<'static> = weird_pioc_macros::pioc!(file = "asm/onewire.asm");

/// Reset and presence detect.
pub const CMD_RESET: u8 = 1;
/// Write `REG0` bytes from `REG1..`.
pub const CMD_WRITE: u8 = 2;
/// Read `REG0` bytes into `REG1..`.
pub const CMD_READ: u8 = 3;
/// Write the bit in `REG0` bit 0.
pub const CMD_WRITE_BIT: u8 = 4;
/// Read one bit into `REG0` bit 0.
pub const CMD_READ_BIT: u8 = 5;
/// Search triplet; direction in `REG0` bit 0.
pub const CMD_TRIPLET: u8 = 6;
/// Write bytes, then drive IO0 high until the next command.
pub const CMD_WRITE_STRONG: u8 = 7;
/// Reply: success / a device answered the reset.
pub const REPLY_OK: u8 = 0;
/// Reply: no presence pulse.
pub const REPLY_NO_DEVICE: u8 = 2;
/// Reply: the bus was low before the reset.
pub const REPLY_BUS_LOW: u8 = 3;
/// Largest byte block per command.
pub const BLOCK: usize = 16;

/// ROM command: search all devices.
pub const SEARCH_ROM: u8 = 0xf0;
/// ROM command: search devices with an alarm.
pub const ALARM_SEARCH: u8 = 0xec;
/// ROM command: address one device by ROM.
pub const MATCH_ROM: u8 = 0x55;
/// ROM command: address every device.
pub const SKIP_ROM: u8 = 0xcc;
/// ROM command: read the ROM of the only device.
pub const READ_ROM: u8 = 0x33;

/// Dallas/Maxim CRC-8 (x^8 + x^5 + x^4 + 1, reflected). Zero over a valid ROM
/// or scratchpad including its CRC byte.
pub const fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    let mut i = 0;
    while i < bytes.len() {
        let mut byte = bytes[i];
        let mut bit = 0;
        while bit < 8 {
            let mix = (crc ^ byte) & 1;
            crc >>= 1;
            if mix != 0 {
                crc ^= 0x8c;
            }
            byte >>= 1;
            bit += 1;
        }
        i += 1;
    }
    crc
}

/// Decoded triplet reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Triplet {
    /// First read: the bit of devices still in the search.
    pub id: bool,
    /// Second read: its complement.
    pub complement: bool,
    /// Direction written.
    pub direction: bool,
}
impl Triplet {
    /// Decode the program's `REG0` result.
    pub fn from_register(value: u8) -> Self {
        Self {
            id: value & 1 != 0,
            complement: value & 2 != 0,
            direction: value & 4 != 0,
        }
    }
}

/// ROM search failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchError {
    /// No device answered a bit (both reads high).
    NoResponse,
    /// The collected ROM failed its CRC.
    Crc,
}

/// ROM search state (Maxim application note 187), driven by triplets.
#[derive(Clone, Debug, Default)]
pub struct Search {
    rom: [u8; 8],
    last_discrepancy: u8,
    last_zero: u8,
    done: bool,
}

impl Search {
    /// A search starting from the lowest ROM.
    pub const fn new() -> Self {
        Self {
            rom: [0; 8],
            last_discrepancy: 0,
            last_zero: 0,
            done: false,
        }
    }
    /// The previous pass found the last device.
    pub fn finished(&self) -> bool {
        self.done
    }
    /// Begin a pass (after a reset with presence and the search command).
    pub fn begin(&mut self) {
        self.last_zero = 0;
    }
    /// Direction to take for `bit` (0..64) if devices disagree.
    pub fn direction(&self, bit: u8) -> bool {
        let n = bit + 1;
        if n < self.last_discrepancy {
            self.rom[usize::from(bit / 8)] >> (bit % 8) & 1 != 0
        } else {
            n == self.last_discrepancy
        }
    }
    /// Record the triplet result for `bit`.
    pub fn record(&mut self, bit: u8, t: Triplet) -> Result<(), SearchError> {
        if t.id && t.complement {
            *self = Self::new();
            return Err(SearchError::NoResponse);
        }
        if !t.id && !t.complement && !t.direction {
            self.last_zero = bit + 1;
        }
        let byte = &mut self.rom[usize::from(bit / 8)];
        if t.direction {
            *byte |= 1 << (bit % 8);
        } else {
            *byte &= !(1 << (bit % 8));
        }
        Ok(())
    }
    /// Finish a pass of 64 recorded bits; returns the ROM found.
    pub fn end(&mut self) -> Result<[u8; 8], SearchError> {
        if crc8(&self.rom) != 0 || self.rom[0] == 0 {
            *self = Self::new();
            return Err(SearchError::Crc);
        }
        self.last_discrepancy = self.last_zero;
        self.done = self.last_discrepancy == 0;
        Ok(self.rom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crc_of_a_known_rom() {
        // Maxim AN27 example ROM: family 0x02, serial 1C B8 01 00 00 00, CRC A2.
        let rom = [0x02, 0x1c, 0xb8, 0x01, 0, 0, 0, 0xa2];
        assert_eq!(crc8(&rom[..7]), 0xa2);
        assert_eq!(crc8(&rom), 0);
    }

    #[test]
    fn search_enumerates_a_simulated_wired_and() {
        // Model the bus: all remaining devices answer each read together.
        let roms = {
            let mut r = [
                [0x28u8, 1, 2, 3, 4, 5, 6, 0],
                [0x28, 1, 2, 3, 4, 5, 7, 0],
                [0x10, 0xff, 0, 0, 0, 0, 0x80, 0],
            ];
            for rom in &mut r {
                rom[7] = crc8(&rom[..7]);
            }
            r
        };
        let bit = |rom: &[u8; 8], n: u8| rom[usize::from(n / 8)] >> (n % 8) & 1 != 0;
        let mut search = Search::new();
        let mut found = [[0; 8]; 3];
        for slot in &mut found {
            search.begin();
            let mut active = [true; 3];
            for n in 0..64 {
                let id = !(0..3).any(|d| active[d] && !bit(&roms[d], n));
                let complement = !(0..3).any(|d| active[d] && bit(&roms[d], n));
                let direction = if id != complement {
                    id
                } else {
                    search.direction(n)
                };
                for d in 0..3 {
                    active[d] &= bit(&roms[d], n) == direction;
                }
                search
                    .record(
                        n,
                        Triplet {
                            id,
                            complement,
                            direction,
                        },
                    )
                    .unwrap();
            }
            *slot = search.end().unwrap();
        }
        assert!(search.finished());
        let mut want = roms;
        want.sort_by_key(|r| u64::from_le_bytes(*r).reverse_bits());
        assert_eq!(found, want);
    }
}
