//! D121 CPU PLL plans, shared by host validation and hardware setup.
/// Validated exact clock plan. Construct with [`cpu_plan`], including in consts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuPlan {
    pll: u32,
    divider: u32,
    hz: u32,
}
impl CpuPlan {
    /// Exact CPU frequency in Hz.
    pub const fn hz(self) -> u32 {
        self.hz
    }
    /// PLL_INT0 register value, before the hardware enable sequence.
    pub const fn pll_register(self) -> u32 {
        self.pll
    }
    /// CPU divider register field, encoded as divider minus one.
    pub const fn divider_register(self) -> u32 {
        self.divider
    }
}
/// Find an exact rate without changing the peripheral or memory PLLs.
/// PLL VCO stays in the vendor's 720..1584 MHz range; CPU stays <=400 MHz.
pub const fn cpu_plan(hz: u32) -> Option<CpuPlan> {
    if hz < 24_000_000 || hz > 400_000_000 {
        return None;
    }
    if hz == 24_000_000 {
        return Some(CpuPlan {
            pll: 0,
            divider: 0,
            hz,
        });
    }
    let mut div = 1u64;
    while div <= 16 {
        let mut p = 1u64;
        while p <= 2 {
            let mut m = 1u64;
            while m <= 4 {
                let mut n = 15u64;
                while n <= 200 {
                    let vco = 24_000_000 * n / p;
                    if vco >= 720_000_000
                        && vco <= 1_584_000_000
                        && 24_000_000 * n == hz as u64 * p * m * div
                    {
                        return Some(CpuPlan {
                            pll: 0x0800_0000
                                | if m > 1 { 1 << 19 } else { 0 }
                                | ((n as u32 - 1) << 8)
                                | ((m as u32 - 1) << 4)
                                | (p as u32 - 1),
                            divider: div as u32 - 1,
                            hz,
                        });
                    }
                    n += 1;
                }
                m += 1;
            }
            p += 1;
        }
        div += 1;
    }
    None
}
/// Decode the integer PLL rate, or the oscillator frequency in bypass.
pub fn pll_rate(register: u32, oscillator: u32) -> u32 {
    if register & (1 << 20) == 0 {
        return oscillator;
    }
    let n = ((register >> 8) & 0xff) + 1;
    let m = ((register >> 4) & 3) + 1;
    let p = (register & 1) + 1;
    ((u64::from(oscillator) * u64::from(n)) / u64::from(m * p)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_clock_plans() {
        const FIXED: Option<CpuPlan> = cpu_plan(396_000_000);
        assert_eq!(FIXED, cpu_plan(396_000_000));
        for hz in [
            24_000_000,
            48_000_000,
            96_000_000,
            216_000_000,
            240_000_000,
            396_000_000,
            400_000_000,
        ] {
            let p = cpu_plan(hz).unwrap();
            assert_eq!(p.hz, hz);
            if hz != 24_000_000 {
                assert_eq!(
                    pll_rate(p.pll | (1 << 20), 24_000_000) / (p.divider + 1),
                    hz
                );
            }
        }
        assert_eq!(cpu_plan(400_000_001), None);
        assert_eq!(cpu_plan(99_123_456), None);
    }
}
