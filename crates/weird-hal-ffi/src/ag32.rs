//! Diretta USB and the configured GPIO bank. The FFI guard serializes
//! access to all pins sharing the bank's direction and output registers.
use crate::*;
use weird_hal::chip::{fabric::Gpio, system, usb::UsbSerial};

pub(crate) struct Console(UsbSerial);
impl Console {
    pub(crate) fn read(&mut self) -> Result<Option<u8>, u32> {
        Ok(self.0.read_byte())
    }
    pub(crate) fn write(&mut self, byte: u8) -> bool {
        !self.0.is_open() || self.0.write(&[byte]) == 1
    }
    pub(crate) fn idle(&mut self) -> bool {
        !self.0.is_open() || self.0.tx_idle()
    }
}

pub(crate) struct Pin(u8);

/// Owns the configured pins and the USB serial controller.
pub struct Platform {
    pub(crate) console: Option<Console>,
    gpio: Gpio,
    pads: [u8; 8],
    claimed: u8,
    outputs: u8,
    latch: u8,
    epoch: u64,
    cycles_per_us: u64,
}

impl Platform {
    /// Each entry is the physical IO number of one lane, or 255 for unused.
    pub fn new(usb: UsbSerial, mut gpio: Gpio, pads: [u8; 8], hz: u32) -> Self {
        gpio.set_outputs(0);
        gpio.write(0);
        system::set_mtime_prescaler(0);
        Self {
            // SAFETY: `gpio` is a core on the processor's bus.
            console: Some(Console(unsafe { usb.with_capture() })),
            gpio,
            pads,
            claimed: 0,
            outputs: 0,
            latch: 0,
            epoch: system::mtime(),
            cycles_per_us: u64::from(hz / 1_000_000).max(1),
        }
    }
    pub(crate) fn now_us(&mut self) -> u64 {
        system::mtime().wrapping_sub(self.epoch) / self.cycles_per_us
    }
    pub(crate) fn delay_us(&mut self, us: u32) {
        let start = self.now_us();
        while self.now_us().wrapping_sub(start) < u64::from(us) {
            core::hint::spin_loop();
        }
    }
    pub(crate) fn open(&mut self, id: u32, mode: u32, initial: u32) -> Result<Pin, u32> {
        let index = self
            .pads
            .iter()
            .position(|&pad| pad != 255 && u32::from(pad) == id)
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        let pin = Pin(1 << index);
        if self.claimed & pin.0 != 0 {
            return Err(WEIRD_BUSY);
        }
        match mode {
            WEIRD_INPUT => (),
            WEIRD_OUTPUT => {
                self.outputs |= pin.0;
                self.write(&pin, initial != 0)?;
                self.gpio.set_outputs(self.outputs);
            }
            _ => return Err(WEIRD_NOT_SUPPORTED),
        }
        self.claimed |= pin.0;
        Ok(pin)
    }
    pub(crate) fn release(&mut self, pin: Pin) {
        self.outputs &= !pin.0;
        self.gpio.set_outputs(self.outputs);
        self.claimed &= !pin.0;
    }
    pub(crate) fn read(&self, pin: &Pin) -> bool {
        let levels = if self.outputs & pin.0 == 0 {
            self.gpio.read()
        } else {
            self.latch
        };
        levels & pin.0 != 0
    }
    pub(crate) fn write(&mut self, pin: &Pin, high: bool) -> Result<(), u32> {
        if self.outputs & pin.0 == 0 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        self.latch = (self.latch & !pin.0) | if high { pin.0 } else { 0 };
        self.gpio.write(self.latch);
        Ok(())
    }
    pub(crate) fn open_uart(&mut self, _: u32, _: u32, _: u32, _: u32) -> Result<Console, u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn release_uart(&mut self, _: Console) {}
    pub(crate) fn watchdog_start(&mut self, _: u32) -> Result<Watchdog, u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn watchdog_release(&mut self, _: Watchdog) {}
}

pub(crate) enum Watchdog {}
impl Watchdog {
    pub(crate) fn feed(&mut self) {
        match *self {}
    }
}
pub(crate) fn reset() -> Result<(), u32> {
    system::reset()
}
pub(crate) fn reset_flags() -> u32 {
    system::reset_cause().0
}
pub(crate) fn power_sleep() -> Result<(), u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_wake_pad(_: &Pin) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_deep_sleep(_: bool, _: u32, _: Option<(u32, u32)>) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_vdd_below(_: u32) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
