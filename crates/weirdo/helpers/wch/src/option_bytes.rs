//! CH32X035 user option bytes in the 12-byte layout the ROM's READ_CONFIG and
//! WRITE_CONFIG commands use (upstream wchisp `constants.rs`):
//! RDPR, nRDPR, USER, nUSER | DATA0, nDATA0, DATA1, nDATA1 | WRPR0..WRPR3.
//! USER bits follow WCH's `FLASH_UserOptionByteConfig`: bit 0 IWDG_SW,
//! bit 1 STOP_RST, bit 2 STANDBY_RST, bits 4:3 RST_MODE, bits 7:5 reserved.
//! Only RST_MODE (and its complement) is ever changed.
use anyhow::{Result, ensure};
use std::fmt::{self, Write};

pub const LEN: usize = 12;
const UNPROTECTED: [u8; 2] = [0xa5, 0x5a];
const NO_WRITE_PROTECTION: [u8; 4] = [0xff; 4];
const RST_MODE: u8 = 0b11 << 3;

/// PA21's function on CH32X035C8T6, as named on the command line and in the
/// board definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum PinMode {
    Gpio,
    Reset,
}
/// RST input filter: pulses shorter than this are ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Delay {
    #[value(name = "128us")]
    Us128,
    #[value(name = "1ms")]
    Ms1,
    #[value(name = "12ms")]
    Ms12,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetPin {
    Reset(Delay),
    Gpio,
}
impl ResetPin {
    fn bits(self) -> u8 {
        match self {
            Self::Reset(Delay::Us128) => 0b00 << 3,
            Self::Reset(Delay::Ms1) => 0b01 << 3,
            Self::Reset(Delay::Ms12) => 0b10 << 3,
            Self::Gpio => 0b11 << 3,
        }
    }
    pub fn mode(self) -> PinMode {
        match self {
            Self::Reset(_) => PinMode::Reset,
            Self::Gpio => PinMode::Gpio,
        }
    }
}
impl fmt::Display for ResetPin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Reset(Delay::Us128) => "RST input, 128 us filter",
            Self::Reset(Delay::Ms1) => "RST input, 1 ms filter",
            Self::Reset(Delay::Ms12) => "RST input, 12 ms filter",
            Self::Gpio => "GPIO (RST disabled)",
        })
    }
}

/// The option-byte mode does not match what the board definition expects.
#[derive(Debug)]
pub struct Mismatch(pub String);
impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Mismatch {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionBytes(pub [u8; LEN]);
impl OptionBytes {
    /// Parse a READ_CONFIG response payload: a two-byte header, then the
    /// three option-byte words (then BTVER and UID with `CFG_MASK_ALL`).
    pub fn from_payload(payload: &[u8]) -> Result<Self> {
        let bytes = payload
            .get(2..2 + LEN)
            .ok_or_else(|| anyhow::anyhow!("truncated READ_CONFIG response"))?;
        Ok(Self(bytes.try_into().unwrap()))
    }
    pub fn user(&self) -> u8 {
        self.0[2]
    }
    fn complement(&self, at: usize) -> bool {
        self.0[at + 1] == !self.0[at]
    }
    pub fn read_protected(&self) -> bool {
        self.0[0] != UNPROTECTED[0]
    }
    pub fn write_protected(&self) -> bool {
        self.0[8..] != NO_WRITE_PROTECTION
    }
    pub fn reset_pin(&self) -> ResetPin {
        match (self.user() & RST_MODE) >> 3 {
            0 => ResetPin::Reset(Delay::Us128),
            1 => ResetPin::Reset(Delay::Ms1),
            2 => ResetPin::Reset(Delay::Ms12),
            _ => ResetPin::Gpio,
        }
    }
    /// The USER byte decodes only when its complement matches.
    fn user_valid(&self) -> Result<()> {
        ensure!(
            self.complement(2),
            "USER {:#04x} and nUSER {:#04x} are not complements; the option-byte layout is not the one this helper decodes",
            self.0[2],
            self.0[3]
        );
        Ok(())
    }
    /// Refuse unless every word that WRITE_CONFIG rewrites can be sent back
    /// unchanged: no read or write protection and consistent complements.
    fn writable(&self) -> Result<()> {
        ensure!(
            self.0[..2] == UNPROTECTED,
            "read protection is set (RDPR {:#04x}, nRDPR {:#04x}); option-byte writes are refused because removing it erases flash",
            self.0[0],
            self.0[1]
        );
        ensure!(
            !self.write_protected(),
            "flash write protection is set (WRPR {}); option-byte writes are refused",
            hex(&self.0[8..])
        );
        self.user_valid()?;
        ensure!(
            self.complement(4) && self.complement(6),
            "DATA0/DATA1 complements do not match ({}); option-byte writes are refused",
            hex(&self.0[4..8])
        );
        Ok(())
    }
    /// Change only RST_MODE and nUSER; every other byte is sent back as read.
    pub fn with_reset_pin(&self, pin: ResetPin) -> Result<Self> {
        self.writable()?;
        let mut next = *self;
        let user = (self.user() & !RST_MODE) | pin.bits();
        next.0[2] = user;
        next.0[3] = !user;
        debug_assert!(next.0[..2] == self.0[..2] && next.0[4..] == self.0[4..]);
        Ok(next)
    }
    /// Before programming: the device must have the board's PA21 function.
    pub fn expect(&self, mode: PinMode) -> Result<()> {
        self.user_valid()
            .map_err(|e| e.context("cannot check PA21 before flashing; no flash was erased"))?;
        let actual = self.reset_pin();
        if actual.mode() != mode {
            return Err(Mismatch(format!(
                "the board definition expects PA21 as {} but the device option bytes select {actual}; no flash was erased",
                match mode {
                    PinMode::Gpio => "GPIO",
                    PinMode::Reset => "the RST input",
                }
            ))
            .into());
        }
        Ok(())
    }
    /// Before provisioning: no read or write protection, consistent USER.
    pub fn expect_unprotected(&self) -> Result<()> {
        if self.0[..2] != UNPROTECTED || self.write_protected() {
            return Err(Mismatch(format!(
                "the device has read or write protection set (RDPR {:02x} nRDPR {:02x}, WRPR {}); no flash was erased",
                self.0[0],
                self.0[1],
                hex(&self.0[8..])
            ))
            .into());
        }
        self.user_valid()
            .map_err(|e| e.context("cannot decode USER; no flash was erased"))
    }
    pub fn report(&self) -> String {
        let mut s = format!(
            "option bytes {} {} {}\n",
            hex(&self.0[..4]),
            hex(&self.0[4..8]),
            hex(&self.0[8..])
        );
        let rdpr = if self.0[..2] == UNPROTECTED {
            "off"
        } else if self.read_protected() {
            "ON"
        } else {
            "inconsistent nRDPR"
        };
        let _ = writeln!(
            s,
            "  read protection   {rdpr} (RDPR {:02x}, nRDPR {:02x})",
            self.0[0], self.0[1]
        );
        let _ = writeln!(
            s,
            "  write protection  {} (WRPR {})",
            if self.write_protected() {
                "ON for some sectors"
            } else {
                "off"
            },
            hex(&self.0[8..])
        );
        let user = self.user();
        if self.user_valid().is_err() {
            let _ = writeln!(
                s,
                "  USER {user:02x}, nUSER {:02x}: not complements; fields not decoded",
                self.0[3]
            );
            return s;
        }
        let _ = writeln!(s, "  USER {user:02x} (nUSER {:02x})", self.0[3]);
        let _ = writeln!(s, "    reset pin       {}", self.reset_pin());
        let _ = writeln!(
            s,
            "    IWDG            {}",
            if user & 1 != 0 {
                "software start"
            } else {
                "hardware: always running from reset"
            }
        );
        let reset = |bit: u8| {
            if user & bit != 0 { "no reset" } else { "reset" }
        };
        let _ = writeln!(s, "    entering STOP   {}", reset(2));
        let _ = writeln!(s, "    entering STANDBY {}", reset(4));
        let _ = writeln!(
            s,
            "  DATA0 {:02x}, DATA1 {:02x}{}",
            self.0[4],
            self.0[6],
            if self.complement(4) && self.complement(6) {
                ""
            } else {
                " (complements do not match)"
            }
        );
        s
    }
}
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
/// Field-by-field description of a planned change.
pub fn diff(before: &OptionBytes, after: &OptionBytes) -> String {
    let mut s = String::new();
    for (i, (a, b)) in before.0.iter().zip(after.0).enumerate() {
        if *a != b {
            let name = [
                "RDPR", "nRDPR", "USER", "nUSER", "DATA0", "nDATA0", "DATA1", "nDATA1",
            ]
            .get(i)
            .map_or_else(|| format!("WRPR{}", i - 8), |n| n.to_string());
            let _ = writeln!(s, "  {name:<6} {a:02x} -> {b:02x}");
        }
    }
    let _ = writeln!(
        s,
        "  reset pin: {} -> {}",
        before.reset_pin(),
        after.reset_pin()
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    // WCH's FLASH_UserOptionByteConfig(IWDG_SW, STOP_NoRST, STDBY_NoRST,
    // RST_EN_DT128us) writes USER 0xe7 and nUSER 0x18.
    const DEFAULT: [u8; LEN] = [
        0xa5, 0x5a, 0xe7, 0x18, 0x00, 0xff, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff,
    ];
    fn payload(bytes: [u8; LEN]) -> Vec<u8> {
        [&[0x1f, 0x00][..], &bytes, &[0, 2, 9, 0], &[1; 8]].concat()
    }
    #[test]
    fn decodes_the_read_config_payload() {
        let o = OptionBytes::from_payload(&payload(DEFAULT)).unwrap();
        assert_eq!(o, OptionBytes(DEFAULT));
        assert_eq!(o.reset_pin(), ResetPin::Reset(Delay::Us128));
        assert!(!o.read_protected() && !o.write_protected());
        let report = o.report();
        assert!(report.contains("RST input, 128 us filter"), "{report}");
        assert!(report.contains("software start") && report.contains("read protection   off"));
        assert!(OptionBytes::from_payload(&[0x1f, 0, 0xa5]).is_err());
        for (user, pin) in [
            (0xef, ResetPin::Reset(Delay::Ms1)),
            (0xf7, ResetPin::Reset(Delay::Ms12)),
            (0xff, ResetPin::Gpio),
        ] {
            let mut b = DEFAULT;
            b[2] = user;
            b[3] = !user;
            assert_eq!(OptionBytes(b).reset_pin(), pin);
        }
    }
    #[test]
    fn changes_only_rst_mode_and_its_complement() {
        let o = OptionBytes(DEFAULT);
        let gpio = o.with_reset_pin(ResetPin::Gpio).unwrap();
        assert_eq!(
            gpio.0,
            [
                0xa5, 0x5a, 0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff
            ]
        );
        assert_eq!(gpio.reset_pin(), ResetPin::Gpio);
        assert_eq!(
            gpio.with_reset_pin(ResetPin::Reset(Delay::Us128)).unwrap(),
            o
        );
        let slow = gpio.with_reset_pin(ResetPin::Reset(Delay::Ms12)).unwrap();
        assert_eq!(slow.0[2..4], [0xf7, 0x08]);
        // IWDG, STOP, STANDBY and reserved bits are preserved as read.
        let mut odd = DEFAULT;
        odd[2] = 0x02;
        odd[3] = 0xfd;
        let changed = OptionBytes(odd).with_reset_pin(ResetPin::Gpio).unwrap();
        assert_eq!(changed.0[2..4], [0x1a, 0xe5]);
        let d = diff(&o, &gpio);
        assert!(
            d.contains("USER   e7 -> ff") && d.contains("nUSER  18 -> 00"),
            "{d}"
        );
        assert!(!d.contains("RDPR") && !d.contains("WRPR"), "{d}");
    }
    #[test]
    fn refuses_protection_and_inconsistent_complements() {
        let cases: [(usize, u8, &str); 6] = [
            (0, 0xff, "read protection"),
            (1, 0xff, "read protection"),
            (8, 0xfe, "write protection"),
            (11, 0x00, "write protection"),
            (3, 0x19, "complements"),
            (5, 0x00, "DATA0"),
        ];
        for (at, value, why) in cases {
            let mut b = DEFAULT;
            b[at] = value;
            let error = OptionBytes(b)
                .with_reset_pin(ResetPin::Gpio)
                .unwrap_err()
                .to_string();
            assert!(error.contains(why), "{at}: {error}");
        }
        // Upstream wchisp's CH32X03x reset value 0xffff5aa5 has no valid
        // nUSER; it is neither decoded nor rewritten.
        let mut b = DEFAULT;
        b[2..4].copy_from_slice(&[0xff, 0xff]);
        let o = OptionBytes(b);
        assert!(o.with_reset_pin(ResetPin::Reset(Delay::Us128)).is_err());
        assert!(o.expect(PinMode::Gpio).is_err());
        assert!(o.report().contains("not decoded"));
    }
    #[test]
    fn provisioning_refuses_protection() {
        OptionBytes(DEFAULT).expect_unprotected().unwrap();
        for (at, value) in [(0, 0xff), (1, 0x00), (9, 0xfe)] {
            let mut b = DEFAULT;
            b[at] = value;
            let error = OptionBytes(b).expect_unprotected().unwrap_err();
            assert!(error.downcast_ref::<Mismatch>().is_some(), "{at}");
        }
        let mut b = DEFAULT;
        b[3] = 0;
        assert!(OptionBytes(b).expect_unprotected().is_err());
    }
    #[test]
    fn flash_check_reports_a_mismatch_distinctly() {
        let o = OptionBytes(DEFAULT);
        o.expect(PinMode::Reset).unwrap();
        let error = o.expect(PinMode::Gpio).unwrap_err();
        assert!(error.downcast_ref::<Mismatch>().is_some());
        assert!(error.to_string().contains("no flash was erased"));
        let gpio = o.with_reset_pin(ResetPin::Gpio).unwrap();
        gpio.expect(PinMode::Gpio).unwrap();
        assert!(gpio.expect(PinMode::Reset).is_err());
        let mut bad = DEFAULT;
        bad[3] = 0;
        let error = OptionBytes(bad).expect(PinMode::Reset).unwrap_err();
        assert!(error.downcast_ref::<Mismatch>().is_none());
    }
}
