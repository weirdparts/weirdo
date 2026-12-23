//! Single-lane SPI1 bus. CS is an independently owned GPIO (SpiBus semantics).
//! D121 routes come from datasheet Table 5-3, not the SDK's generic pad enum.
pub use super::qspi::Error;
use super::{
    gpio::{Pin, Port},
    mmio, timer,
};
use embedded_hal::spi::{ErrorType, SpiBus};
const BASE: usize = 0x1041_0000;
const CLOCK: usize = mmio::CMU + 0x464;

/// Exclusive SPI1 controller ownership, independent of the NOR controller.
#[derive(Debug)]
pub struct Instance {
    _private: (),
}
impl Instance {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }
}
/// Owned full-duplex bus; no interrupts, DMA, XIP, or implicit chip select.
pub struct Spi {
    instance: Instance,
    pins: [Pin; 3],
    module_hz: u32,
    control: u32,
    faulted: bool,
}
impl Spi {
    /// Own SCK/MOSI/MISO, either PB4/PB5/PB1 or PB9/PB8/PB7, mux 3.
    /// Initialization preserves the existing memory PLL. A failed setup returns
    /// the controller and unchanged pins, holding the SPI module in reset.
    pub fn try_new(
        instance: Instance,
        sck: Pin,
        mosi: Pin,
        miso: Pin,
    ) -> Result<Self, (Error, Instance, [Pin; 3])> {
        let route = |a, b, c| {
            sck.matches(Port::B, a) && mosi.matches(Port::B, b) && miso.matches(Port::B, c)
        };
        if !route(4, 5, 1) && !route(9, 8, 7) {
            return Err((Error::Pins, instance, [sck, mosi, miso]));
        }
        let pll = mmio::read(mmio::CMU + 0x20);
        if pll & 0x0015_0000 != 0x0015_0000
            || mmio::read(mmio::CMU + 0x60) & (1 << 20) != 0
            || mmio::read(mmio::CMU + 0x80) & (1 << 31) != 0
        {
            return Err((Error::Clock, instance, [sck, mosi, miso]));
        }
        let source = crate::calculations::pll_rate(pll, 24_000_000);
        let Some(divider) = (1..=16).find(|d| source / d <= 96_000_000) else {
            return Err((Error::Clock, instance, [sck, mosi, miso]));
        };
        mmio::write(CLOCK, 0x1000 | (divider - 1));
        timer::delay_us(10);
        mmio::write(CLOCK, 0x3100 | (divider - 1));
        timer::delay_us(10);
        mmio::write(BASE + 4, 0x8000_0083);
        if let Err(e) = wait(BASE, 4, 1 << 31, 0) {
            mmio::write(CLOCK, mmio::read(CLOCK) & !(1 << 13));
            return Err((e, instance, [sck, mosi, miso]));
        }
        mmio::write(BASE + 4, 0x83);
        mmio::write(BASE + 0x10, 0);
        mmio::write(BASE + 0x40, 0);
        let mut bus = Self {
            instance,
            pins: [sck, mosi, miso].map(|p| p.alternate(3)),
            module_hz: source / divider,
            control: 0x60c4,
            faulted: false,
        };
        bus.configure(4_000_000, 0, false).unwrap();
        Ok(bus)
    }
    /// Configure 8-bit transfers. Mode is 0..3. Actual SCK never exceeds hz.
    /// Returns the achieved rate; unsupported requests leave the old config intact.
    pub fn configure(&mut self, hz: u32, mode: u8, lsb: bool) -> Result<u32, Error> {
        if self.faulted || mode > 3 || hz == 0 {
            return Err(Error::Range);
        }
        let Some(div) = crate::calculations::spi_divider(self.module_hz, hz) else {
            return Err(Error::Clock);
        };
        self.control = 0x60c4 | u32::from(mode) | (u32::from(lsb) << 12);
        mmio::write(BASE + 0x24, div << 8);
        mmio::write(BASE + 8, self.control);
        Ok(self.module_hz >> div)
    }
    /// Stop hardware before returning pads and controller ownership.
    pub fn free(self) -> (Instance, [Pin; 3]) {
        mmio::write(CLOCK, mmio::read(CLOCK) & !(1 << 13));
        mmio::fence();
        (self.instance, self.pins.map(Pin::into_floating))
    }
    fn shift(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        if self.faulted {
            return Err(Error::Range);
        }
        let result = shift(BASE, self.control, bytes);
        if result.is_err() {
            self.faulted = true;
            mmio::write(BASE + 4, 0x82);
        }
        result
    }
}
impl ErrorType for Spi {
    type Error = Error;
}
impl SpiBus for Spi {
    fn read(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        self.transfer(bytes, &[])
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.transfer(&mut [], bytes)
    }
    fn transfer(&mut self, rx: &mut [u8], tx: &[u8]) -> Result<(), Error> {
        crate::spi_transfer::transfer(rx, tx, |b| self.shift(b))
    }
    fn transfer_in_place(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        for b in bytes.chunks_mut(64) {
            self.shift(b)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        if self.faulted {
            Err(Error::Range)
        } else {
            Ok(())
        }
    }
}
fn wait(base: usize, offset: usize, mask: u32, value: u32) -> Result<(), Error> {
    let start = timer::now();
    while mmio::read(base + offset) & mask != value {
        if timer::now().wrapping_sub(start) > 400_000 {
            return Err(Error::Timeout(offset as u8));
        }
    }
    Ok(())
}
// Shared FIFO engine for SPI1 and the existing QSPI0 SpiDevice adapter. The
// caller owns controller/config/CS; completion includes FIFO and wire completion.
pub(super) fn shift(base: usize, control: u32, bytes: &mut [u8]) -> Result<(), Error> {
    debug_assert!(!bytes.is_empty() && bytes.len() <= 64);
    mmio::write(base + 0x18, 0x8020_8020);
    wait(base, 0x18, 0x8000_8000, 0)?;
    mmio::write(base + 0x14, u32::MAX);
    for offset in [0x30, 0x34, 0x38] {
        mmio::write(base + offset, bytes.len() as u32);
    }
    mmio::write(base + 8, control);
    for &byte in bytes.iter() {
        // SAFETY: caller owns this FIFO, reset above, with capacity >= bytes.len().
        unsafe {
            core::ptr::write_volatile((base + 0x200) as *mut u8, byte);
        }
    }
    mmio::write(base + 8, control | (1 << 31));
    let start = timer::now();
    let mut received = 0;
    while received < bytes.len() {
        let status = mmio::read(base + 0x14);
        if status & 0xf00 != 0 {
            return Err(Error::Transfer(status));
        }
        let available = (mmio::read(base + 0x1c) & 0xff) as usize;
        for byte in bytes.iter_mut().skip(received).take(available) {
            // SAFETY: the owned FIFO reports an available byte.
            *byte = unsafe { core::ptr::read_volatile((base + 0x300) as *const u8) };
            received += 1;
        }
        if timer::now().wrapping_sub(start) > 400_000 {
            return Err(Error::Timeout(0x1c));
        }
    }
    wait(base, 0x14, 1 << 12, 1 << 12)?;
    wait(base, 8, 1 << 31, 0)?;
    let status = mmio::read(base + 0x14);
    if status & 0xf00 != 0 {
        return Err(Error::Transfer(status));
    }
    Ok(())
}
