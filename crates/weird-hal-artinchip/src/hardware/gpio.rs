//! GPIO with unique pin ownership and atomic set/clear registers.
//! Pin numbers name logical SoC pads; consult the package and board pinout.

use super::mmio;
use core::convert::Infallible;
use embedded_hal::digital::{ErrorType, InputPin, OutputPin, StatefulOutputPin};

#[cfg(feature = "gpio-irq")]
pub use super::gpio_irq::Trigger;
pub use weird_chip_config::d121::gpio::{PinId, Port};

/// Internal pull resistor selection.
#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Pull {
    /// No pull resistor.
    None = 0,
    /// Pull down.
    Down = 2,
    /// Pull up.
    Up = 3,
}

/// Initial output state.
#[derive(Clone, Copy)]
pub enum Level {
    /// Logic low.
    Low,
    /// Logic high.
    High,
}

/// Allocates each logical pin at most once.
pub struct Pins {
    taken: [u32; 5],
}
impl Pins {
    pub(crate) fn new() -> Self {
        Self { taken: [0; 5] }
    }
    /// Take a pin. Returns `None` for an invalid or already-owned pin.
    pub fn take(&mut self, port: Port, number: u8) -> Option<Pin> {
        if !self.is_available(port, number) {
            return None;
        }
        mmio::enable_clock(0x083c, true);
        self.taken[port as usize] |= 1 << number;
        Some(Pin {
            id: PinId::new(port, number).unwrap(),
        })
    }
    /// Claim a previously validated pad identity.
    pub fn take_id(&mut self, id: PinId) -> Option<Pin> {
        self.take(id.port(), id.number())
    }
    /// Whether a valid pad is currently unreserved. Does not change hardware.
    pub fn is_available(&self, port: Port, number: u8) -> bool {
        number < [12, 12, 8, 28, 20][port as usize]
            && self.taken[port as usize] & (1 << number) == 0
    }
    /// Reserve a group atomically. Invalid, duplicate, or unavailable pads leave
    /// every reservation and hardware register unchanged.
    pub fn take_many<const N: usize>(&mut self, pads: [(Port, u8); N]) -> Option<[Pin; N]> {
        if !self.reserve(&pads) {
            return None;
        }
        Some(pads.map(|(port, number)| Pin {
            id: PinId::new(port, number).unwrap(),
        }))
    }
    // Keep validation shared between differently sized groups, including RGB
    // routes. Monomorphizing the loop for every group costs scarce SRAM.
    #[inline(never)]
    fn reserve(&mut self, pads: &[(Port, u8)]) -> bool {
        let mut taken = self.taken;
        for &(port, number) in pads {
            let bank = port as usize;
            if number >= [12, 12, 8, 28, 20][bank] || taken[bank] & (1 << number) != 0 {
                return false;
            }
            taken[bank] |= 1 << number;
        }
        mmio::enable_clock(0x083c, true);
        self.taken = taken;
        true
    }
    /// Return an owned pad to this allocator, disabling its output and pull.
    pub fn release(&mut self, pin: Pin) {
        let pin = pin.into_floating();
        self.taken[pin.id.bank()] &= !(1 << pin.id.number());
    }
}

/// Exclusive ownership of one pad, before choosing its function.
#[derive(Debug)]
pub struct Pin {
    id: PinId,
}
impl Pin {
    /// Temporarily borrow a peripheral pad as open drain. Only low is driven;
    /// high releases the driver. The original mux is restored on drop.
    #[cfg(feature = "i2c-probe")]
    pub(crate) fn open_drain(&mut self, wait_rise: bool, start: u64) -> OpenDrain<'_> {
        let config = mmio::read(self.bank() + 0x80 + self.id.number() as usize * 4);
        self.configure(0x1_0001);
        self.set(Level::Low);
        OpenDrain {
            pin: self,
            config,
            wait_rise,
            start,
        }
    }
    /// Physical pad identity. Reading it does not transfer ownership.
    pub fn id(&self) -> PinId {
        self.id
    }
    pub(crate) fn into_floating(self) -> Self {
        self.configure(0x1_0001);
        self
    }
    pub(crate) fn matches(&self, port: Port, number: u8) -> bool {
        Some(self.id) == PinId::new(port, number)
    }
    fn bank(&self) -> usize {
        mmio::GPIO + self.id.bank() * 0x100
    }
    fn configure(&self, value: u32) {
        mmio::write(self.bank() + 0x80 + self.id.number() as usize * 4, value);
        mmio::fence();
    }
    pub(crate) fn alternate(self, function: u8) -> Self {
        self.configure(u32::from(function) | 0x30);
        self
    }
    /// Configure a push-pull output, loading the latch before enabling output.
    pub fn into_output(self, initial: Level) -> Output {
        self.set(initial);
        self.configure(0x2_0031);
        Output(self)
    }
    /// Configure a digital input with the selected pull resistor.
    pub fn into_input(self, pull: Pull) -> Input {
        self.configure(0x1_0001 | ((pull as u32) << 8));
        Input(self)
    }
    fn set(&self, level: Level) {
        let offset = match level {
            Level::Low => 0x10,
            Level::High => 0x14,
        };
        mmio::write(self.bank() + offset, 1 << self.id.number());
    }
}

#[cfg(feature = "i2c-probe")]
pub(crate) struct OpenDrain<'a> {
    pin: &'a mut Pin,
    config: u32,
    wait_rise: bool,
    start: u64,
}
#[cfg(feature = "i2c-probe")]
#[derive(Debug)]
pub(crate) struct StretchTimeout;
#[cfg(feature = "i2c-probe")]
impl embedded_hal::digital::Error for StretchTimeout {
    fn kind(&self) -> embedded_hal::digital::ErrorKind {
        embedded_hal::digital::ErrorKind::Other
    }
}
#[cfg(feature = "i2c-probe")]
impl ErrorType for OpenDrain<'_> {
    type Error = StretchTimeout;
}
#[cfg(feature = "i2c-probe")]
impl InputPin for OpenDrain<'_> {
    fn is_high(&mut self) -> Result<bool, Self::Error> {
        Ok(mmio::read(self.pin.bank()) & (1 << self.pin.id.number()) != 0)
    }
    fn is_low(&mut self) -> Result<bool, Self::Error> {
        self.is_high().map(|v| !v)
    }
}
#[cfg(feature = "i2c-probe")]
impl OutputPin for OpenDrain<'_> {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        self.pin.configure(0x2_0031);
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        self.pin.configure(0x1_0001);
        while self.wait_rise && !self.is_high()? {
            if super::timer::now().wrapping_sub(self.start) >= 400_000 {
                return Err(StretchTimeout);
            }
        }
        Ok(())
    }
}
#[cfg(feature = "i2c-probe")]
impl Drop for OpenDrain<'_> {
    fn drop(&mut self) {
        self.pin.configure(self.config);
    }
}

/// Push-pull digital output.
pub struct Output(Pin);
impl Output {
    /// Disable the output and release the pad for another peripheral.
    pub fn free(self) -> Pin {
        self.0.into_floating()
    }
    /// Release the output driver and configure this same owned pad as an input.
    pub fn into_input(self, pull: Pull) -> Input {
        self.0.into_input(pull)
    }
}
impl ErrorType for Output {
    type Error = Infallible;
}
impl OutputPin for Output {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        self.0.set(Level::Low);
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        self.0.set(Level::High);
        Ok(())
    }
}
impl StatefulOutputPin for Output {
    fn is_set_high(&mut self) -> Result<bool, Self::Error> {
        Ok(mmio::read(self.0.bank() + 4) & (1 << self.0.id.number()) != 0)
    }
    fn is_set_low(&mut self) -> Result<bool, Self::Error> {
        self.is_set_high().map(|v| !v)
    }
    fn toggle(&mut self) -> Result<(), Self::Error> {
        mmio::write(self.0.bank() + 0x18, 1 << self.0.id.number());
        Ok(())
    }
}

/// Digital input.
pub struct Input(Pin);
impl Input {
    /// Physical pad identity, without transferring ownership.
    pub fn id(&self) -> PinId {
        self.0.id()
    }
    /// Install a static, non-nesting interrupt handler. Enable global interrupts
    /// through the runtime after all owners are ready. A handler must be bounded;
    /// level-triggered handlers must remove the asserted source.
    #[cfg(feature = "gpio-irq")]
    pub fn listen(&mut self, trigger: Trigger, handler: fn(PinId)) {
        super::gpio_irq::listen(self.id(), trigger, handler);
    }
    /// Disable this pad's interrupt and forget its callback.
    #[cfg(feature = "gpio-irq")]
    pub fn unlisten(&mut self) {
        super::gpio_irq::unlisten(self.id());
    }
    /// Disable the pull resistor and release the pad for another peripheral.
    pub fn free(self) -> Pin {
        #[cfg(feature = "gpio-irq")]
        super::gpio_irq::unlisten(self.id());
        let this = core::mem::ManuallyDrop::new(self);
        // SAFETY: this owner will not run Drop; the interrupt was detached above.
        unsafe { core::ptr::read(&this.0) }.into_floating()
    }
    /// Change this owned pad to a push-pull output.
    pub fn into_output(self, initial: Level) -> Output {
        self.free().into_output(initial)
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        #[cfg(feature = "gpio-irq")]
        self.unlisten();
    }
}
impl ErrorType for Input {
    type Error = Infallible;
}
impl InputPin for Input {
    fn is_high(&mut self) -> Result<bool, Self::Error> {
        Ok(mmio::read(self.0.bank()) & (1 << self.0.id.number()) != 0)
    }
    fn is_low(&mut self) -> Result<bool, Self::Error> {
        self.is_high().map(|v| !v)
    }
}
