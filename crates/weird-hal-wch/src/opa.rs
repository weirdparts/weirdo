//! Op-amps OPA1/OPA2 and comparators CMP1–CMP3, with pads chosen at run time.
//!
//! Routes follow the CH32X035 datasheet (V2.0) pin table; the register fields
//! follow WCH's header and peripheral library. Both packages share the tables;
//! callers only pass pads they own and the package bonds.
//!
//! An op-amp's non-inverting input is P0, P1 or P2. Its inverting input is a
//! pad (N0, N1, or PA1 as N2) for external feedback or open-loop comparison,
//! or the internal PGA ladder at x4, x8, x16 or x32. The ladder normally
//! returns to ground; [`Feedback::PgaReferenced`] returns it to PA1 instead
//! (x16 with PA1 grounded). The output goes to OUT0 or OUT1, where the ADC can
//! sample it if that pad has a channel. There is no internal unity-gain
//! follower: wire the output to an inverting-input pad.
//!
//! A comparator's output drives its fixed pad (PA1, PB2, PB3) high while P is
//! above N. Its edges reach EXTI through that pad (`gpio_irq` on the output
//! pad). The hardware has no polarity bit; select the other edge instead. The
//! TIM2 capture route is not offered because TIM2 runs the time driver, and
//! the TIM1 break route is not offered: WCH's material does not say which
//! comparator feeds it.

/// Op-amp/comparator open error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No op-amp 1–2 or comparator 1–3 of that number.
    Unit,
    /// A pad is not one of that unit's inputs or outputs.
    Route,
    /// The unit is already open.
    Busy,
}

/// Internal PGA gain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gain {
    /// x4.
    X4,
    /// x8.
    X8,
    /// x16.
    X16,
    /// x32.
    X32,
}
impl Gain {
    /// 4, 8, 16 or 32.
    pub fn from_factor(factor: u32) -> Option<Self> {
        Some(match factor {
            4 => Self::X4,
            8 => Self::X8,
            16 => Self::X16,
            32 => Self::X32,
            _ => return None,
        })
    }
    /// The multiplication factor.
    pub fn factor(self) -> u32 {
        match self {
            Self::X4 => 4,
            Self::X8 => 8,
            Self::X16 => 16,
            Self::X32 => 32,
        }
    }
}

/// What drives an op-amp's inverting input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feedback {
    /// An inverting-input pad: external feedback (a wire to the output makes
    /// a follower) or none (open-loop comparator).
    Pin(u8),
    /// Internal non-inverting PGA; the inverting input stays internal.
    Pga(Gain),
    /// The x16 PGA with its ladder returned to PA1 ([`PGA_REFERENCE`]) instead
    /// of ground. PA1 is claimed as an input.
    PgaReferenced,
}

/// PA1, OPA1_N2 and OPA2_N2: the referenced PGA ladder foot.
pub const PGA_REFERENCE: u8 = 1;

/// Op-amp pads and inverting-input arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpampConfig {
    /// Non-inverting input pad.
    pub positive: u8,
    /// Inverting input.
    pub feedback: Feedback,
    /// Output pad, OUT0 or OUT1.
    pub output: u8,
}

/// CTLR1 fields for one op-amp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpampFields {
    /// PSEL: P0..P2.
    pub psel: u8,
    /// NSEL: 0..2 pads (2 also the referenced ladder), 3..6 PGA x4..x32.
    pub nsel: u8,
    /// FB_EN: internal feedback resistors.
    pub feedback: bool,
    /// MODE: OUT1 instead of OUT0.
    pub out1: bool,
}

/// PSEL of `pad` on op-amp `unit` (1 or 2).
pub fn opamp_positive(unit: u8, pad: u8) -> Option<u8> {
    let pads: [u8; 3] = match unit {
        1 => [32, 40, 36], // PB0, PB8, PB4
        2 => [7, 35, 39],  // PA7, PB3, PB7
        _ => return None,
    };
    pads.iter().position(|&p| p == pad).map(|i| i as u8)
}

/// NSEL of an inverting-input `pad` on op-amp `unit`.
pub fn opamp_negative(unit: u8, pad: u8) -> Option<u8> {
    let pads: [u8; 3] = match unit {
        1 => [6, 38, PGA_REFERENCE], // PA6, PB6, PA1
        2 => [5, 33, PGA_REFERENCE], // PA5, PB1, PA1
        _ => return None,
    };
    pads.iter().position(|&p| p == pad).map(|i| i as u8)
}

/// MODE of an output `pad` on op-amp `unit`: false for OUT0, true for OUT1.
pub fn opamp_output(unit: u8, pad: u8) -> Option<bool> {
    let pads: [u8; 2] = match unit {
        1 => [3, 37], // PA3, PB5
        2 => [4, 2],  // PA4, PA2
        _ => return None,
    };
    pads.iter().position(|&p| p == pad).map(|i| i == 1)
}

/// Validate a configuration and produce its register fields.
pub fn opamp_fields(unit: u8, config: &OpampConfig) -> Result<OpampFields, Error> {
    if !(1..=2).contains(&unit) {
        return Err(Error::Unit);
    }
    let psel = opamp_positive(unit, config.positive).ok_or(Error::Route)?;
    let out1 = opamp_output(unit, config.output).ok_or(Error::Route)?;
    let (nsel, feedback) = match config.feedback {
        Feedback::Pin(pad) => (opamp_negative(unit, pad).ok_or(Error::Route)?, false),
        Feedback::PgaReferenced => (2, true),
        Feedback::Pga(gain) => (gain.factor().trailing_zeros() as u8 + 1, true),
    };
    Ok(OpampFields {
        psel,
        nsel,
        feedback,
        out1,
    })
}

/// Comparator pads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComparatorConfig {
    /// Non-inverting input pad, P0 or P1.
    pub positive: u8,
    /// Inverting input pad, N0 or N1.
    pub negative: u8,
    /// About ±24 mV of hysteresis (datasheet typical).
    pub hysteresis: bool,
}

/// PSEL of `pad` on comparator `unit` (1..=3): false for P0, true for P1.
/// CMP1's P0 is PC19, the SWD clock.
pub fn comparator_positive(unit: u8, pad: u8) -> Option<bool> {
    let pads: [u8; 2] = match unit {
        1 => [83, 0],  // PC19, PA0
        2 => [12, 11], // PA12, PA11
        3 => [13, 14], // PA13, PA14
        _ => return None,
    };
    pads.iter().position(|&p| p == pad).map(|i| i == 1)
}

/// NSEL of `pad` on comparator `unit`: false for N0, true for N1. PC3 is
/// bonded on QFN28 but not LQFP48.
pub fn comparator_negative(unit: u8, pad: u8) -> Option<bool> {
    let pads: [u8; 2] = match unit {
        1 => [67, 23], // PC3, PA23
        2 => [22, 67], // PA22, PC3
        3 => [2, 67],  // PA2, PC3
        _ => return None,
    };
    pads.iter().position(|&p| p == pad).map(|i| i == 1)
}

/// Output pad of comparator `unit`: PA1, PB2 or PB3.
pub fn comparator_output(unit: u8) -> Option<u8> {
    match unit {
        1 => Some(1),
        2 => Some(34),
        3 => Some(35),
        _ => None,
    }
}

/// CTLR2 bits for comparator `unit`, enabled and routed to its output pad.
pub fn comparator_bits(unit: u8, config: &ComparatorConfig) -> Result<u32, Error> {
    if !(1..=3).contains(&unit) {
        return Err(Error::Unit);
    }
    let p = comparator_positive(unit, config.positive).ok_or(Error::Route)?;
    let n = comparator_negative(unit, config.negative).ok_or(Error::Route)?;
    // EN, MODE (1 = pad), NSEL, PSEL, HYEN, five bits per comparator.
    let bits =
        1 | 1 << 1 | u32::from(n) << 2 | u32::from(p) << 3 | u32::from(config.hysteresis) << 4;
    Ok(bits << comparator_shift(unit))
}

fn comparator_shift(unit: u8) -> u32 {
    (u32::from(unit) - 1) * 5
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::*;
    use crate::pac;
    use ch32_hal::{Peri, peripherals};

    const KEY1: u32 = 0x4567_0123;
    const KEY2: u32 = 0xcdef_89ab;

    /// Owner of the OPA block: both op-amps and all three comparators.
    pub struct Opa {
        _opa: Peri<'static, peripherals::OPA>,
        /// Bits 0–1 op-amps, 2–4 comparators.
        open: u8,
        opa_unlocked: bool,
        cmp_unlocked: bool,
        /// CTLR2 as last written. WCH's library also keeps a copy instead of
        /// reading the register back.
        comparators: u32,
    }

    /// One running op-amp. Close it through [`Opa::close_opamp`].
    pub struct Opamp {
        unit: u8,
        output: u8,
    }

    /// One running comparator. Close it through [`Opa::close_comparator`].
    pub struct Comparator {
        unit: u8,
        output: u8,
    }

    impl Opa {
        /// Take the block. Nothing is written until a unit opens.
        pub fn new(opa: Peri<'static, peripherals::OPA>) -> Self {
            Self {
                _opa: opa,
                open: 0,
                opa_unlocked: false,
                cmp_unlocked: false,
                comparators: 0,
            }
        }

        /// Configure and enable op-amp `unit` (1 or 2). The caller owns the
        /// pads; they become analog.
        pub fn open_opamp(&mut self, unit: u8, config: OpampConfig) -> Result<Opamp, Error> {
            let fields = opamp_fields(unit, &config)?;
            let bit = 1 << (unit - 1);
            if self.open & bit != 0 {
                return Err(Error::Busy);
            }
            let opa = pac::OPA;
            if !self.opa_unlocked {
                opa.opa_key().write(|w| w.set_opa_key(KEY1));
                opa.opa_key().write(|w| w.set_opa_key(KEY2));
                self.opa_unlocked = true;
            }
            crate::pad::configure(config.positive, crate::pad::ANALOG);
            match config.feedback {
                Feedback::Pin(pad) => crate::pad::configure(pad, crate::pad::ANALOG),
                Feedback::PgaReferenced => crate::pad::configure(PGA_REFERENCE, crate::pad::ANALOG),
                Feedback::Pga(_) => {}
            }
            crate::pad::configure(config.output, crate::pad::ANALOG);
            opa.ctlr1().modify(|w| {
                w.set_opa_lock(false);
                if unit == 1 {
                    w.set_mode1(fields.out1);
                    w.set_psel1(fields.psel);
                    w.set_fb_en1(fields.feedback);
                    w.set_nsel1(fields.nsel);
                } else {
                    w.set_mode2(fields.out1);
                    w.set_psel2(fields.psel);
                    w.set_fb_en2(fields.feedback);
                    w.set_nsel2(fields.nsel);
                }
            });
            opa.ctlr1().modify(|w| {
                w.set_opa_lock(false);
                if unit == 1 {
                    w.set_en1(true);
                } else {
                    w.set_en2(true);
                }
            });
            self.open |= bit;
            Ok(Opamp {
                unit,
                output: config.output,
            })
        }

        /// Disable the op-amp. Its pads stay analog until the caller
        /// reconfigures them.
        pub fn close_opamp(&mut self, opamp: Opamp) {
            pac::OPA.ctlr1().modify(|w| {
                w.set_opa_lock(false);
                if opamp.unit == 1 {
                    w.set_en1(false);
                    w.set_fb_en1(false);
                } else {
                    w.set_en2(false);
                    w.set_fb_en2(false);
                }
            });
            self.open &= !(1 << (opamp.unit - 1));
        }

        /// Configure and enable comparator `unit` (1..=3), driving its output
        /// pad. The caller owns the input pads (made analog) and the output
        /// pad (made an alternate-function output).
        pub fn open_comparator(
            &mut self,
            unit: u8,
            config: ComparatorConfig,
        ) -> Result<Comparator, Error> {
            let bits = comparator_bits(unit, &config)?;
            let bit = 1 << (unit + 1);
            if self.open & bit != 0 {
                return Err(Error::Busy);
            }
            let output = comparator_output(unit).ok_or(Error::Unit)?;
            let opa = pac::OPA;
            if !self.cmp_unlocked {
                opa.cmp_key().write(|w| w.set_cmp_key(KEY1));
                opa.cmp_key().write(|w| w.set_cmp_key(KEY2));
                self.cmp_unlocked = true;
            }
            crate::pad::configure(config.positive, crate::pad::ANALOG);
            crate::pad::configure(config.negative, crate::pad::ANALOG);
            let shift = comparator_shift(unit);
            // Route and select first, then enable, as WCH's library does.
            self.comparators = self.comparators & !(0x1f << shift) | bits & !(1 << shift);
            opa.ctlr2().write(|w| w.0 = self.comparators);
            self.comparators |= bits;
            opa.ctlr2().write(|w| w.0 = self.comparators);
            crate::pad::configure(output, crate::pad::AF_PUSH_PULL);
            self.open |= bit;
            Ok(Comparator { unit, output })
        }

        /// Disable the comparator. The output pad stays an alternate-function
        /// output until the caller reconfigures it.
        pub fn close_comparator(&mut self, comparator: Comparator) {
            let shift = comparator_shift(comparator.unit);
            self.comparators &= !(0x1f << shift);
            pac::OPA.ctlr2().write(|w| w.0 = self.comparators);
            self.open &= !(1 << (comparator.unit + 1));
        }
    }

    impl Opamp {
        /// 1 or 2.
        pub fn unit(&self) -> u8 {
            self.unit
        }
        /// The output pad.
        pub fn output_pad(&self) -> u8 {
            self.output
        }
        /// ADC1 channel of the output pad, if it has one (PB5 has none).
        pub fn adc_channel(&self) -> Option<u8> {
            crate::adc::channel(self.output)
        }
    }

    impl Comparator {
        /// 1..=3.
        pub fn unit(&self) -> u8 {
            self.unit
        }
        /// The output pad: listen on it for edges.
        pub fn output_pad(&self) -> u8 {
            self.output
        }
        /// True while the non-inverting input is above the inverting input,
        /// read back from the output pad.
        pub fn read(&self) -> bool {
            let gpio = pac::GPIO(usize::from(self.output / 32));
            gpio.indr().read().0 >> (self.output % 32) & 1 != 0
        }
    }

    impl embedded_hal::digital::ErrorType for Comparator {
        type Error = core::convert::Infallible;
    }
    /// High while the non-inverting input is above the inverting input.
    impl embedded_hal::digital::InputPin for Comparator {
        fn is_high(&mut self) -> Result<bool, Self::Error> {
            Ok(self.read())
        }
        fn is_low(&mut self) -> Result<bool, Self::Error> {
            Ok(!self.read())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ch32_pico_opamp_routes() {
        // OPA1: PB8 +, PA1/PA6/PB6 -, PB5 out. OPA2: PA7 +, PA5 -, PA4 out.
        let opa1 = OpampConfig {
            positive: 40,
            feedback: Feedback::Pin(6),
            output: 37,
        };
        assert_eq!(
            opamp_fields(1, &opa1),
            Ok(OpampFields {
                psel: 1,
                nsel: 0,
                feedback: false,
                out1: true
            })
        );
        assert_eq!(opamp_negative(1, 38), Some(1));
        assert_eq!(opamp_negative(1, 1), Some(2));
        let opa2 = OpampConfig {
            positive: 7,
            feedback: Feedback::Pin(5),
            output: 4,
        };
        assert_eq!(
            opamp_fields(2, &opa2),
            Ok(OpampFields {
                psel: 0,
                nsel: 0,
                feedback: false,
                out1: false
            })
        );
        assert_eq!(opamp_output(2, 2), Some(true));
    }

    #[test]
    fn pga_gains_follow_wch_nsel_encoding() {
        let mut config = OpampConfig {
            positive: 32,
            feedback: Feedback::Pga(Gain::X4),
            output: 3,
        };
        let mut nsel = [0; 4];
        for (n, gain) in [Gain::X4, Gain::X8, Gain::X16, Gain::X32]
            .into_iter()
            .enumerate()
        {
            config.feedback = Feedback::Pga(gain);
            let fields = opamp_fields(1, &config).unwrap();
            assert!(fields.feedback);
            nsel[n] = fields.nsel;
            assert_eq!(Gain::from_factor(gain.factor()), Some(gain));
        }
        assert_eq!(nsel, [3, 4, 5, 6]);
        config.feedback = Feedback::PgaReferenced;
        assert_eq!(opamp_fields(1, &config).unwrap().nsel, 2);
        assert_eq!(Gain::from_factor(2), None);
    }

    #[test]
    fn opamp_refuses_other_units_pads() {
        let config = OpampConfig {
            positive: 7, // OPA2's P0
            feedback: Feedback::Pin(6),
            output: 3,
        };
        assert_eq!(opamp_fields(1, &config), Err(Error::Route));
        assert_eq!(opamp_fields(3, &config), Err(Error::Unit));
        assert_eq!(opamp_fields(0, &config), Err(Error::Unit));
        let config = OpampConfig {
            positive: 32,
            feedback: Feedback::Pin(5), // OPA2's N0
            output: 3,
        };
        assert_eq!(opamp_fields(1, &config), Err(Error::Route));
        let config = OpampConfig {
            positive: 32,
            feedback: Feedback::Pin(6),
            output: 4, // OPA2's OUT0
        };
        assert_eq!(opamp_fields(1, &config), Err(Error::Route));
    }

    #[test]
    fn comparator_bits_match_wch_layout() {
        // WCH CMP example: CMP1 P1 = PA0, N0 = PC3, output to PA1, hysteresis.
        let config = ComparatorConfig {
            positive: 0,
            negative: 67,
            hysteresis: true,
        };
        assert_eq!(comparator_bits(1, &config), Ok(0b11011));
        // ch32-pico CMP2: PA12 / PA22, out PB2; CMP3: PA13 / PA2, out PB3.
        let config = ComparatorConfig {
            positive: 12,
            negative: 22,
            hysteresis: false,
        };
        assert_eq!(comparator_bits(2, &config), Ok(0b00011 << 5));
        let config = ComparatorConfig {
            positive: 14,
            negative: 2,
            hysteresis: false,
        };
        assert_eq!(comparator_bits(3, &config), Ok(0b01011 << 10));
        assert_eq!(comparator_output(1), Some(1));
        assert_eq!(comparator_output(2), Some(34));
        assert_eq!(comparator_output(3), Some(35));
        assert_eq!(comparator_bits(4, &config), Err(Error::Unit));
        assert_eq!(comparator_bits(1, &config), Err(Error::Route));
        assert_eq!(comparator_negative(1, 23), Some(true));
        assert_eq!(comparator_positive(1, 83), Some(false));
    }
}
