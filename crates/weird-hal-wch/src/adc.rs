//! Single-conversion ADC1 reads on a channel chosen at run time.
//!
//! Upstream's `Adc::convert` needs a typed pin. This keeps upstream's
//! initialization and selects the channel by register. Results are raw
//! 12-bit samples referenced to VDD.

/// ADC1 channel of a pad (port * 32 + pin), if any. Whether the pad is
/// bonded depends on the package; callers only pass pads they own.
pub fn channel(pad: u8) -> Option<u8> {
    match pad {
        0..=7 => Some(pad),
        32 | 33 => Some(pad - 24),
        64 => Some(10),
        67 => Some(13),
        _ => None,
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use crate::pac::{self, adc::vals::SampleTime};
    use ch32_hal::{Peri, peripherals};

    /// Conversion did not finish within its bound.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Timeout;

    /// Owned ADC1.
    pub struct Adc(ch32_hal::adc::Adc<'static, peripherals::ADC1>);
    impl Adc {
        /// Enable ADC1 for software-triggered single conversions.
        pub fn new(adc: Peri<'static, peripherals::ADC1>) -> Self {
            // HCLK / 8 = 6 MHz, as qualified for VREFINT/VBUS on the example board.
            Self(ch32_hal::adc::Adc::new(
                adc,
                ch32_hal::adc::Config {
                    clkdiv: 7,
                    ..Default::default()
                },
            ))
        }
        /// Switch a pad to analog input. The caller owns the pad.
        pub fn configure_pad(&mut self, pad: u8) -> Option<u8> {
            let channel = super::channel(pad)?;
            crate::pad::configure(pad, crate::pad::ANALOG);
            Some(channel)
        }
        fn select(channel: u8) {
            let adc = pac::ADC1;
            let n = usize::from(channel);
            if n < 10 {
                adc.samptr2().modify(|w| w.set_smp(n, SampleTime::CYCLES11));
            } else {
                adc.samptr1()
                    .modify(|w| w.set_smp(n - 10, SampleTime::CYCLES11));
            }
            adc.rsqr3().modify(|w| w.set_sq(0, channel & 0x1f));
        }
        fn finish() -> Result<u16, Timeout> {
            let adc = pac::ADC1;
            // About 20 us at 6 MHz ADC clock; allow a wide margin.
            for _ in 0..100_000 {
                if adc.statr().read().eoc() {
                    return Ok(adc.rdatar().read().data());
                }
            }
            Err(Timeout)
        }
        /// One conversion of `channel` (0..=15).
        pub fn read(&mut self, channel: u8) -> Result<u16, Timeout> {
            Self::select(channel);
            pac::ADC1.ctlr2().modify(|w| w.set_swstart(true));
            Self::finish()
        }
        /// One touch-key measurement of `channel` (0..=13), whose pad the
        /// caller owns and has made analog. `charge` and `discharge` are in
        /// ADC clock cycles; pick `charge` with [`Adc::calibrate_touch`].
        /// Touch mode is enabled only for this conversion, so [`Adc::read`]
        /// still works on other channels.
        pub fn touch(&mut self, channel: u8, charge: u16, discharge: u16) -> Result<u16, Timeout> {
            let adc = pac::ADC1;
            Self::select(channel);
            adc.ctlr1().modify(|w| w.set_tkenable(true));
            // IDATAR1 (offset 0x3C) holds the charge time in touch mode; the
            // PAC only exposes it as read-only injected data.
            // SAFETY: an aligned ADC1 register owned through `self`.
            unsafe {
                (adc.as_ptr() as *mut u8)
                    .add(0x3c)
                    .cast::<u32>()
                    .write_volatile(u32::from(charge));
            }
            // Writing the discharge time to RDATAR starts the measurement.
            adc.rdatar().write(|w| w.0 = u32::from(discharge));
            let result = Self::finish();
            adc.ctlr1().modify(|w| w.set_tkenable(false));
            result
        }
        /// Choose the charge time that brings the untouched pad on `channel`
        /// near [`crate::touchkey::TARGET`], averaging four measurements per
        /// step. Returns `(charge, reading)`; see [`crate::touchkey::calibrate`].
        pub fn calibrate_touch(&mut self, channel: u8, discharge: u16) -> Option<(u16, u16)> {
            crate::touchkey::calibrate(|charge| {
                let mut sum = 0u32;
                for _ in 0..4 {
                    sum += u32::from(self.touch(channel, charge, discharge).ok()?);
                }
                Some((sum / 4) as u16)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn channels_follow_the_x035_adc_map() {
        assert_eq!(super::channel(1), Some(1));
        assert_eq!(super::channel(33), Some(9));
        assert_eq!(super::channel(64), Some(10));
        assert_eq!(super::channel(67), Some(13));
        assert_eq!(super::channel(35), None);
        assert_eq!(super::channel(65), None);
    }
}
