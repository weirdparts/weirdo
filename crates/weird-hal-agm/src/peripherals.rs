//! The peripherals that `board::init()` hands out. The browser IDE's SDK shares
//! this file.
use crate::{countdown, crc, dma, flash, iwdg, rtc, watchdog};

/// The processor peripherals that need no pins. Peripherals that reach pins
/// come from the board's fabric.
pub struct Peripherals {
    /// WATCHDOG0.
    pub watchdog: watchdog::Watchdog,
    /// CRC0.
    pub crc: crc::Crc,
    /// The real-time clock.
    pub rtc: rtc::Rtc,
    /// The independent watchdog.
    pub iwdg: iwdg::Iwdg,
    /// DMAC0.
    pub dma: dma::Dma,
    /// The internal flash.
    pub flash: flash::Flash,
    /// TIMER0's first counter.
    pub countdown0: countdown::Countdown<0>,
    /// TIMER0's second counter.
    pub countdown1: countdown::Countdown<1>,
    /// TIMER1's first counter.
    #[cfg(not(feature = "embassy-time-driver"))]
    pub countdown2: countdown::Countdown<2>,
    /// TIMER1's second counter.
    #[cfg(not(feature = "embassy-time-driver"))]
    pub countdown3: countdown::Countdown<3>,
}

impl Peripherals {
    pub(crate) const fn new() -> Self {
        Self {
            watchdog: watchdog::Watchdog::new(),
            crc: crc::Crc::new(),
            rtc: rtc::Rtc::new(),
            iwdg: iwdg::Iwdg::new(),
            dma: dma::Dma::new(),
            flash: flash::Flash::new(),
            countdown0: countdown::Countdown::new(),
            countdown1: countdown::Countdown::new(),
            #[cfg(not(feature = "embassy-time-driver"))]
            countdown2: countdown::Countdown::new(),
            #[cfg(not(feature = "embassy-time-driver"))]
            countdown3: countdown::Countdown::new(),
        }
    }
}
