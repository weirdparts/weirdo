// Pure calculations used by the hardware driver, kept host-testable.
pub(crate) use weird_chip_config::d121::clock::pll_rate;

// D12x user manual v1.7.4, section 11.2.1: OSC24M / 750, not 32768 Hz.
pub(crate) const WATCHDOG_HZ: u32 = 24_000_000 / 750;

pub(crate) const fn watchdog_ticks(ms: u32) -> Option<u32> {
    if ms == 0 || ms > 60_000 {
        return None;
    }
    Some(ms * (WATCHDOG_HZ / 1000))
}

// PWM counts 0..period-1. Round both dividers upward so the resulting rate
// never exceeds the request, even across the 16-bit counter boundary.
pub(crate) fn pwm_timing(clock: u32, hz: u32) -> Option<(u16, u16)> {
    if hz == 0 || clock == 0 || hz > clock / 2 {
        return None;
    }
    let ticks = clock.div_ceil(hz);
    let divider = ticks.div_ceil(65535).max(1);
    if divider > 4096 {
        return None;
    }
    Some((divider as u16, ticks.div_ceil(divider) as u16))
}

pub(crate) fn spi_divider(clock: u32, hz: u32) -> Option<u32> {
    if clock == 0 || hz == 0 {
        return None;
    }
    (0..=15).find(|d| clock >> d <= hz && clock >> d != 0)
}

#[cfg(test)]
mod peripheral_tests {
    use super::*;
    #[test]
    fn watchdog_uses_documented_clock_and_rejects_out_of_range_intervals() {
        assert_eq!(watchdog_ticks(1), Some(32));
        assert_eq!(watchdog_ticks(1000), Some(32_000));
        assert_eq!(watchdog_ticks(60_000), Some(1_920_000));
        for ms in [0, 60_001, u32::MAX] {
            assert_eq!(watchdog_ticks(ms), None);
        }
    }
    #[test]
    fn pwm_respects_frequency_and_register_limits() {
        for clock in [24_000_000, 396_000_000, u32::MAX] {
            for hz in [1, 2, 100, 366, 367, 1000, 44100, 1000000, clock / 2] {
                if let Some((div, period)) = pwm_timing(clock, hz) {
                    assert!((1..=4096).contains(&div));
                    assert!(period >= 2);
                    assert!(u64::from(clock) <= u64::from(hz) * u64::from(div) * u64::from(period));
                }
            }
        }
        assert_eq!(pwm_timing(24_000_000, 1000), Some((1, 24000)));
        assert_eq!(pwm_timing(24_000_000, 0), None);
        assert_eq!(pwm_timing(24_000_000, 12_000_001), None);
        assert_eq!(pwm_timing(u32::MAX, 1), None);
    }
    #[test]
    fn spi_chooses_fastest_rate_below_request() {
        for hz in [3000, 10000, 100000, 1000000, 24000000, 96000000] {
            let d = spi_divider(96000000, hz).unwrap();
            assert!(96000000 >> d <= hz);
            assert!(d == 0 || 96000000 >> (d - 1) > hz);
        }
        assert_eq!(spi_divider(96000000, 1), None);
        assert_eq!(spi_divider(96000000, 0), None);
        assert_eq!(spi_divider(0, 100), None);
    }
}

pub(crate) fn baud_divisor(clock: u32, baud: u32) -> Option<u16> {
    if clock == 0 || baud == 0 {
        return None;
    }
    let denominator = u64::from(baud) * 16;
    let divisor = (u64::from(clock) + denominator / 2) / denominator;
    if divisor == 0 || divisor > u64::from(u16::MAX) {
        return None;
    }
    // Reject >2% error rather than silently accepting an unusable baud rate.
    let requested = denominator * divisor;
    if u64::from(clock).abs_diff(requested) * 100 > requested * 2 {
        return None;
    }
    Some(divisor as u16)
}

// Prefer the most accurate baud while keeping the UART input clock <=60 MHz.
// Use only the low four divider bits documented in the D12x manual, even though
// the vendor SDK's shared clock table describes a five-bit field.
pub(crate) fn uart_dividers(pll: u32, baud: u32) -> Option<(u32, u16)> {
    let mut best = None;
    let mut best_error = u64::MAX;
    for module in 1..=16 {
        let clock = pll / module;
        if clock > 60_000_000 {
            continue;
        }
        if let Some(divisor) = baud_divisor(clock, baud) {
            let actual = u64::from(pll) * 1_000_000 / (16 * u64::from(module) * u64::from(divisor));
            let error = actual.abs_diff(u64::from(baud) * 1_000_000);
            if error < best_error {
                best_error = error;
                best = Some((module, divisor));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn board_rom_clock_generates_accurate_console_baud() {
        assert_eq!(pll_rate(0x081d3010, 24_000_000), 588_000_000);
        assert_eq!(uart_dividers(588_000_000, 115_200), Some((11, 29)));
        assert_eq!(uart_dividers(24_000_000, 115_200), Some((1, 13)));
        assert_eq!(uart_dividers(588_000_000, 0), None);
    }
    #[test]
    fn baud_validation_and_rounding() {
        assert_eq!(baud_divisor(24_000_000, 115_200), Some(13));
        assert_eq!(baud_divisor(48_000_000, 115_200), Some(26));
        assert_eq!(baud_divisor(24_000_000, 921_600), None);
        assert_eq!(baud_divisor(0, 115_200), None);
        assert_eq!(baud_divisor(u32::MAX, 1), None);
        assert_eq!(baud_divisor(24_000_000, 0), None);
        assert_eq!(baud_divisor(24_000_000, u32::MAX), None);
    }
    #[test]
    fn reads_bypass_and_all_pll_dividers() {
        assert_eq!(pll_rate(0, 24_000_000), 24_000_000);
        assert_eq!(pll_rate((1 << 20) | (49 << 8), 24_000_000), 1_200_000_000);
        assert_eq!(
            pll_rate((1 << 20) | (49 << 8) | (1 << 4) | 1, 24_000_000),
            300_000_000
        );
    }
}
