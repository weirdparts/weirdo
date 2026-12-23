//! Owned single-lane QSPI0 command transport on PB0..PB5.
//! Runs without DMA or XIP; implements the processor-independent NOR transport.

mod spi;

use super::{
    gpio::{Level, Output, Pin, Pins, Port},
    timer,
};

const SPI: usize = 0x1040_0000;
const CMU: usize = 0x1802_0000;
const CONTROL: u32 = 0x61c4; // mode 0, software CS high, discard TX input, delays
const TIMEOUT: u64 = 400_000; // 100 ms
#[cfg(feature = "nor")]
pub use weird_nor::{CommandBus, Nor};

/// Exclusive QSPI0 ownership.
#[derive(Debug)]
pub struct Instance {
    _private: (),
}
impl Instance {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }
}

#[derive(Clone, Copy)]
/// Controller initialization or transfer failure.
pub enum Error {
    /// Safe initialization requires the HAL's SRAM startup to have completed.
    Startup,
    /// Required pin is already owned.
    Pins,
    /// Shared PLL state cannot supply a supported module clock.
    Clock,
    /// Register polling deadline, with register offset.
    Timeout(u8),
    /// FIFO/controller error status.
    Transfer(u32),

    /// Invalid transfer length or a faulted controller.
    Range,
}

impl core::fmt::Debug for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Startup => f.write_str("Startup"),
            Self::Pins => f.write_str("Pins"),
            Self::Clock => f.write_str("Clock"),
            Self::Range => f.write_str("Range"),
            Self::Timeout(offset) => write!(f, "Timeout({offset:02x})"),
            Self::Transfer(status) => write!(f, "Transfer({status:08x})"),
        }
    }
}

impl embedded_hal::spi::Error for Error {
    fn kind(&self) -> embedded_hal::spi::ErrorKind {
        embedded_hal::spi::ErrorKind::Other
    }
}

impl embedded_hal::spi::ErrorType for Qspi {
    type Error = Error;
}

/// QSPI0 and all six NOR pins, retained for the transport lifetime.
pub struct Qspi {
    _instance: Instance,
    faulted: bool,
    _pins: [Pin; 4],
    _wp: Output,
    _hold: Output,
}

fn read(address: usize) -> u32 {
    // SAFETY: callers use documented, aligned D12x MMIO registers.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn write(address: usize, value: u32) {
    // SAFETY: private diagnostic exclusively owns these peripherals.
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}
fn wait(offset: usize, mask: u32, expected: u32) -> Result<(), Error> {
    let start = timer::now();
    while read(SPI + offset) & mask != expected {
        if timer::now().wrapping_sub(start) > TIMEOUT {
            return Err(Error::Timeout(offset as u8));
        }
    }
    Ok(())
}

impl Qspi {
    /// Configure QSPI0 under a checked HAL RAM runtime, with no QSPI DMA or XIP users.
    ///
    /// Returns [`Error::Startup`] before touching hardware when startup has not
    /// run. SRAM startup drains inherited DMA. The checked PSRAM second stage
    /// runs outside NOR and must already have an enabled memory PLL; this method
    /// rejects a missing PLL before any clock writes. The instance excludes
    /// other safe QSPI users. Other runtimes must uphold [`Self::new`]'s contract.
    pub fn from_runtime(instance: Instance, pins: &mut Pins) -> Result<Self, Error> {
        #[cfg(feature = "rt")]
        #[allow(unused_mut)]
        let mut ready = super::runtime::has_sram_startup();
        #[cfg(not(feature = "rt"))]
        let ready = false;
        #[cfg(feature = "rt-psram")]
        if super::runtime::psram_free_start().is_some() {
            // configure() calls prepare_clock(), which only reads an already
            // enabled PLL. Never attempt to establish a memory clock while
            // instructions or stack are being fetched from that memory.
            if read(CMU + 0x20) & (1 << 16) == 0 {
                return Err(Error::Clock);
            }
            ready = true;
        }
        if !ready {
            return Err(Error::Startup);
        }
        // SAFETY: checked startup runs code/data in RAM, the PSRAM path above
        // preserves its clock, and exclusive ownership excludes QSPI DMA/XIP.
        unsafe { Self::new(instance, pins) }
    }
    /// # Safety
    /// Code and data must reside in initialized RAM, with no QSPI XIP or DMA users.
    /// If using PSRAM, its memory PLL must already be enabled and remain unchanged.
    /// PB0..PB5 must be connected to the factory NOR as observed on this Q343.
    pub unsafe fn new(instance: Instance, pins: &mut Pins) -> Result<Self, Error> {
        // SAFETY: forwarded constructor has the same requirements.
        unsafe { Self::try_new(instance, pins) }.map_err(|(error, _)| error)
    }
    /// Initialize QSPI, returning the controller and releasing all reservations
    /// on failure. A failed hardware setup leaves the controller held in reset.
    ///
    /// # Safety
    /// Same RAM, exclusive controller, DMA and wiring requirements as `new`.
    pub unsafe fn try_new(instance: Instance, pins: &mut Pins) -> Result<Self, (Error, Instance)> {
        // Retain all six tokens. WP# and HOLD# are inactive GPIOs in single SPI.
        let Some([wp, miso, cs, hold, clk, mosi]) =
            pins.take_many(core::array::from_fn(|n| (Port::B, n as u8)))
        else {
            return Err((Error::Pins, instance));
        };
        if let Err(error) = Self::configure() {
            write(CMU + 0x460, read(CMU + 0x460) & !(1 << 13));
            super::mmio::fence();
            for pin in [wp, miso, cs, hold, clk, mosi] {
                pins.release(pin);
            }
            return Err((error, instance));
        }
        let wp = wp.into_output(Level::High);
        let hold = hold.into_output(Level::High);
        let pins = [miso, cs, clk, mosi].map(|pin| pin.alternate(2));
        timer::delay_us(10);
        Ok(Self {
            _instance: instance,
            faulted: false,
            _pins: pins,
            _wp: wp,
            _hold: hold,
        })
    }
    fn configure() -> Result<(), Error> {
        // Preserve the shared PLL. Derive a <=96 MHz module clock instead of
        // assuming the UART-loader ROM's 384 MHz PLL state after flash boot.
        let pll = super::psram::prepare_clock().map_err(|_| Error::Clock)?;
        if pll & 0x0015_0000 != 0x0015_0000
            || read(CMU + 0x60) & (1 << 20) != 0
            || read(CMU + 0x80) & (1 << 31) != 0
        {
            return Err(Error::Clock);
        }
        let source = crate::calculations::pll_rate(pll, 24_000_000);
        let divider = (1..=16)
            .find(|d| source / d <= 96_000_000)
            .ok_or(Error::Clock)?;
        write(CMU + 0x460, 0x1000 | (divider - 1));
        timer::delay_us(10);
        write(CMU + 0x460, 0x3100 | (divider - 1));
        timer::delay_us(10);
        write(SPI + 4, 0x8000_0083);
        wait(4, 1 << 31, 0)?;
        write(SPI + 4, 0x83); // master, stall on full RX, no XIP/DMA
        write(SPI + 8, CONTROL);
        write(SPI + 0x10, 0); // no interrupts
        write(SPI + 0x24, 5 << 8); // 96 / 32 = 3 MHz
        write(SPI + 0x40, 0); // byte mode
        Ok(())
    }
    /// Hold the controller in reset and return PB0..PB5 as floating input pads.
    /// No DMA or XIP users can exist through this owner. The external NOR may
    /// still be busy after a failed command; its next owner must check status.
    pub fn free(self) -> (Instance, [Pin; 6]) {
        write(CMU + 0x460, read(CMU + 0x460) & !(1 << 13));
        super::mmio::fence();
        let [miso, cs, clk, mosi] = self._pins;
        (
            self._instance,
            [
                self._wp.free(),
                miso.into_floating(),
                cs.into_floating(),
                self._hold.free(),
                clk.into_floating(),
                mosi.into_floating(),
            ],
        )
    }
}

impl Qspi {
    /// Wait using the D121 hardware timer.
    pub fn delay_us(&mut self, us: u32) {
        timer::delay_us(us);
    }
    /// Send command bytes followed by a receive phase under one chip select.
    /// A transfer error faults the controller until it is reinitialized.
    pub fn command(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), Error> {
        if self.faulted || tx.is_empty() || tx.len() > 260 || rx.len() > 1024 {
            return Err(Error::Range);
        }
        // Each phase is bounded; CS is released even if a transfer fails.
        let result = (|| {
            write(SPI + 0x18, 0x8020_8020);
            wait(0x18, 0x8000_8000, 0)?;
            write(SPI + 0x14, u32::MAX);
            write(SPI + 0x30, (tx.len() + rx.len()) as u32);
            write(SPI + 0x34, tx.len() as u32);
            write(SPI + 0x38, tx.len() as u32); // single lane, no dummy
            write(SPI + 8, CONTROL & !0x80); // assert CS
            timer::delay_us(1);
            let mut sent = 0;
            // Preload the 64-byte FIFO before starting the transfer.
            for &byte in tx.iter().take(64) {
                // SAFETY: byte FIFO, reset above, up to FIFO capacity.
                unsafe {
                    core::ptr::write_volatile((SPI + 0x200) as *mut u8, byte);
                }
                sent += 1;
            }
            write(SPI + 8, (CONTROL & !0x80) | (1 << 31));
            let start = timer::now();
            let mut received = 0;
            while received < rx.len() || sent < tx.len() {
                let space = 64usize.saturating_sub(((read(SPI + 0x1c) >> 16) & 255) as usize);
                for _ in 0..space.min(tx.len() - sent) {
                    // SAFETY: FIFO status established room for this byte.
                    unsafe {
                        core::ptr::write_volatile((SPI + 0x200) as *mut u8, tx[sent]);
                    }
                    sent += 1;
                }
                let status = read(SPI + 0x14);
                if status & 0xf00 != 0 {
                    return Err(Error::Transfer(status));
                }
                let available = (read(SPI + 0x1c) & 0xff) as usize;
                for _ in 0..available.min(rx.len() - received) {
                    // SAFETY: RX FIFO count established that one byte is ready.
                    rx[received] = unsafe { core::ptr::read_volatile((SPI + 0x300) as *const u8) };
                    received += 1;
                }
                if timer::now().wrapping_sub(start) > TIMEOUT {
                    return Err(Error::Timeout(0x1c));
                }
            }
            wait(0x14, 1 << 12, 1 << 12)?;
            wait(8, 1 << 31, 0)?;
            let status = read(SPI + 0x14);
            if status & 0xf00 != 0 {
                return Err(Error::Transfer(status));
            }
            Ok(())
        })();
        if result.is_err() {
            self.faulted = true;
            // Stop the controller before releasing CS after a failed transfer.
            write(SPI + 4, 0x82);
        }
        write(SPI + 8, CONTROL);
        timer::delay_us(1);
        result
    }
}

#[cfg(feature = "nor")]
impl CommandBus for Qspi {
    type Error = Error;
    fn delay_us(&mut self, us: u32) {
        self.delay_us(us);
    }
    fn command(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), Error> {
        self.command(tx, rx)
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}
impl core::error::Error for Error {}
