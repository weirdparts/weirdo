//! CPU clock ownership. PLL_INT1 and PLL_FRA0 remain under peripheral drivers.
use super::{mmio, timer};
/// Exclusive ownership of the CPU clock selector and PLL_INT0.
#[derive(Debug)]
pub struct Instance {
    _private: (),
}
impl Instance {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }
    /// Set an exact CPU rate before starting application peripherals.
    /// The 4 MHz wall clock and UART/memory clocks do not change.
    pub fn configure(self, hz: u32) -> Result<Clocks, Error> {
        self.try_configure(hz).map_err(|(error, _)| error)
    }
    /// Return the unchanged clock owner when no exact clock plan exists.
    pub fn try_configure(self, hz: u32) -> Result<Clocks, (Error, Self)> {
        let Some(plan) = crate::clock_config::cpu_plan(hz) else {
            return Err((Error::Rate, self));
        };
        Ok(self.apply(plan))
    }
    /// Apply a validated plan computed at build time, avoiding runtime PLL search.
    #[inline(always)]
    pub fn apply(self, plan: crate::clock_config::CpuPlan) -> Clocks {
        let hz = plan.hz();

        critical_section::with(|_| {
            let clock = mmio::read(mmio::CMU + 0x200);
            // Switch CPU to the oscillator before touching its exclusive PLL.
            mmio::write(mmio::CMU + 0x200, clock & !0x10f);
            mmio::fence();
            if hz != 24_000_000 {
                mmio::write(mmio::CMU, mmio::read(mmio::CMU) & !(1 << 20));
                mmio::write(mmio::CMU, plan.pll_register());
                mmio::write(mmio::CMU, plan.pll_register() | (1 << 16));
                // Vendor HAL uses 200 us; PLL_LOCK is not reliable on D121BAV.
                timer::delay_us(200);
                mmio::write(mmio::CMU, plan.pll_register() | (1 << 16) | (1 << 18));
                mmio::write(
                    mmio::CMU,
                    plan.pll_register() | (1 << 16) | (1 << 18) | (1 << 20),
                );
                mmio::write(
                    mmio::CMU + 0x200,
                    (clock & !0x10f) | 0x100 | plan.divider_register(),
                );
                mmio::fence();
            }
        });
        Clocks {
            _instance: self,
            cpu_hz: hz,
        }
    }
}
/// Invalid exact CPU clock request. No registers change on this error.
#[derive(Debug)]
pub enum Error {
    /// No supported integer PLL plan.
    Rate,
}
/// Retains exclusive CPU clock ownership after configuration.
pub struct Clocks {
    _instance: Instance,
    cpu_hz: u32,
}
impl Clocks {
    /// Configured CPU frequency.
    pub fn cpu_hz(&self) -> u32 {
        self.cpu_hz
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}
impl core::error::Error for Error {}
