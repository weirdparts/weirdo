//! Concrete HAL owners. No registers or peripheral initialization are duplicated.
use crate::*;
#[cfg(feature = "pioc")]
compile_error!("the PIOC is a CH32X035 peripheral");
#[cfg(feature = "display")]
mod display;
#[cfg(feature = "touch")]
mod touch;
#[cfg(any(feature = "display", feature = "touch"))]
use crate::devices::Devices;
#[cfg(feature = "display")]
pub use display::Display;
#[cfg(feature = "touch")]
pub use touch::{Touch, TouchBus};
#[cfg(feature = "analog")]
mod analog;
mod console;
mod digital;
#[cfg(feature = "analog")]
pub(crate) use analog::duty as pwm_duty;
#[cfg(feature = "analog")]
pub(crate) use analog::{AnalogPin, Pwm};
#[cfg(feature = "spi")]
mod hardware_spi;
#[cfg(feature = "i2c")]
mod i2c;
mod serial;
#[cfg(feature = "spi")]
pub(crate) use hardware_spi::HardwareSpi;
#[cfg(feature = "storage")]
mod storage;
#[cfg(feature = "storage")]
pub use storage::Storage;
#[cfg(feature = "soft-spi")]
mod spi;
pub use console::Console;
pub(crate) use digital::Pin;
#[cfg(feature = "irq")]
pub(crate) use digital::interrupts_set;
/// One callback slot per pad ID, bank * 32 + pad.
#[cfg(feature = "irq")]
pub(crate) const IRQ_SLOTS: usize = 160;
#[cfg(feature = "i2c")]
pub(crate) use i2c::I2cBus;
#[cfg(feature = "i2c")]
pub use i2c::I2cInstance;
pub use serial::UartInstance;
#[cfg(feature = "soft-spi")]
pub(crate) use spi::SoftSpi;
pub(crate) use weird_hal::chip::watchdog::Watchdog;
use weird_hal::chip::{gpio, timer};
pub(crate) fn reset() -> Result<(), u32> {
    weird_hal::chip::watchdog::reset()
}
pub(crate) fn reset_flags() -> u32 {
    weird_hal::chip::watchdog::reset_flags()
}
/// D121 low-power modes are not implemented.
pub(crate) fn power_sleep() -> Result<(), u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_wake_pad(_pin: &Pin) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_deep_sleep(
    _standby: bool,
    _timeout_ms: u32,
    _pin: Option<(u32, u32)>,
) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_vdd_below(_mv: u32) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}

/// Resources transferred once from board startup to the foreign runtime.
/// Console pins stay reserved, including while no foreign console handle exists.
pub struct Platform {
    watchdog: Option<weird_hal::chip::watchdog::Instance>,
    pins: gpio::Pins,
    #[cfg(feature = "spi")]
    spi1: Option<weird_hal::chip::spi::Instance>,
    #[cfg(feature = "analog")]
    adc: Option<weird_hal::chip::analog::Adc>,
    #[cfg(feature = "analog")]
    pwm_instance: Option<weird_hal::chip::analog::PwmInstance>,
    #[cfg(feature = "analog")]
    pwm_channels: [Option<weird_hal::chip::analog::PwmChannel>; 2],
    reserved_nor_pins: Option<[gpio::Pin; 6]>,
    #[cfg(feature = "storage")]
    pub(crate) storage: Option<Storage>,
    #[cfg(feature = "storage")]
    pub(crate) storage_claimed: bool,
    uarts: [Option<UartInstance>; 4],
    #[cfg(feature = "i2c")]
    i2cs: [Option<I2cInstance>; 2],
    #[cfg(feature = "i2c")]
    faulted_i2cs: [Option<I2cBus>; 2],
    pub(crate) console: Option<Console>,
    #[cfg(feature = "display")]
    displays: Devices<Display>,
    #[cfg(feature = "touch")]
    touches: Devices<Touch>,
}
impl Platform {
    /// Transfer the existing pin allocator and configured console without stealing peripherals.
    pub fn new(pins: gpio::Pins, console: Console) -> Self {
        Self {
            watchdog: None,
            pins,
            #[cfg(feature = "spi")]
            spi1: None,
            #[cfg(feature = "analog")]
            adc: None,
            #[cfg(feature = "analog")]
            pwm_instance: None,
            #[cfg(feature = "analog")]
            pwm_channels: [None, None],
            reserved_nor_pins: None,
            #[cfg(feature = "storage")]
            storage: None,
            #[cfg(feature = "storage")]
            storage_claimed: false,
            uarts: [const { None }; 4],
            #[cfg(feature = "i2c")]
            i2cs: [const { None }; 2],
            #[cfg(feature = "i2c")]
            faulted_i2cs: [const { None }; 2],
            console: Some(console),
            #[cfg(feature = "display")]
            displays: Devices::new(),
            #[cfg(feature = "touch")]
            touches: Devices::new(),
        }
    }
    /// Install the watchdog register owner without starting its counter.
    pub fn add_watchdog(
        &mut self,
        instance: weird_hal::chip::watchdog::Instance,
    ) -> Result<(), weird_hal::chip::watchdog::Instance> {
        if self.watchdog.is_some() {
            return Err(instance);
        }
        self.watchdog = Some(instance);
        Ok(())
    }
    pub(crate) fn watchdog_start(&mut self, timeout: u32) -> Result<Watchdog, u32> {
        let instance = self.watchdog.take().ok_or(WEIRD_BUSY)?;
        match instance.start(timeout) {
            Ok(w) => Ok(w),
            Err((instance, error)) => {
                self.watchdog = Some(instance);
                Err(match error {
                    weird_hal::chip::watchdog::Error::InvalidTimeout => WEIRD_INVALID_ARGUMENT,
                    _ => WEIRD_IO,
                })
            }
        }
    }
    pub(crate) fn watchdog_release(&mut self, watchdog: Watchdog) {
        self.watchdog = Some(watchdog.into_instance());
    }
    /// Install a partition without exposing the rest of the underlying NOR.
    #[cfg(feature = "storage")]
    pub fn add_storage(&mut self, storage: Storage) -> Result<(), Storage> {
        if self.storage.is_some() {
            return Err(storage);
        }
        self.storage = Some(storage);
        Ok(())
    }
    /// Keep the board's fixed NOR pads unavailable to general GPIO and buses.
    /// This does not initialize or issue commands to the storage device.
    pub fn reserve_nor_pins(&mut self) -> Result<(), u32> {
        if self.reserved_nor_pins.is_some() {
            return Err(WEIRD_BUSY);
        }
        self.reserved_nor_pins = Some(
            self.pins
                .take_many(core::array::from_fn(|n| (gpio::Port::B, n as u8)))
                .ok_or(WEIRD_BUSY)?,
        );
        Ok(())
    }
    /// Register an owned display, returning its board-local index. At most four
    /// displays may be installed; failure returns the unchanged owner.
    #[cfg(feature = "display")]
    pub fn add_display(&mut self, display: Display) -> Result<u32, Display> {
        self.displays.add(display)
    }
    /// Register an independent touch controller, returning its board-local index.
    /// At most four may be installed; failure returns the unchanged owner.
    #[cfg(feature = "touch")]
    pub fn add_touch(&mut self, touch: Touch) -> Result<u32, Touch> {
        self.touches.add(touch)
    }
    pub(crate) fn display_count(&self) -> u32 {
        #[cfg(feature = "display")]
        {
            return self.displays.count();
        }
        #[cfg(not(feature = "display"))]
        0
    }
    pub(crate) fn touch_count(&self) -> u32 {
        #[cfg(feature = "touch")]
        {
            return self.touches.count();
        }
        #[cfg(not(feature = "touch"))]
        0
    }
    pub(crate) fn claim_display(&mut self, index: u32) -> Result<(), u32> {
        #[cfg(feature = "display")]
        {
            return self.displays.claim(index);
        }
        #[cfg(not(feature = "display"))]
        {
            let _ = index;
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn claim_touch(&mut self, index: u32) -> Result<(), u32> {
        #[cfg(feature = "touch")]
        {
            return self.touches.claim(index);
        }
        #[cfg(not(feature = "touch"))]
        {
            let _ = index;
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn release_display(&mut self, index: u32) {
        #[cfg(feature = "display")]
        self.displays.release(index);
        let _ = index;
    }
    pub(crate) fn release_touch(&mut self, index: u32) {
        #[cfg(feature = "touch")]
        self.touches.release(index);
        let _ = index;
    }
    pub(crate) fn touch_poll(&mut self, index: u32) -> Result<WeirdTouchReport, u32> {
        #[cfg(feature = "touch")]
        {
            return self.touches.get(index).touch_poll();
        }
        #[cfg(not(feature = "touch"))]
        {
            let _ = index;
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn display_info(&mut self, index: u32) -> Result<WeirdDisplayInfo, u32> {
        #[cfg(feature = "display")]
        {
            return Ok(self.displays.get(index).info());
        }
        #[cfg(not(feature = "display"))]
        {
            let _ = index;
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn fill_rect(
        &mut self,
        index: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        color: u16,
    ) -> Result<(), u32> {
        #[cfg(feature = "display")]
        {
            return self
                .displays
                .get(index)
                .fill_rect(x, y, width, height, color);
        }
        #[cfg(not(feature = "display"))]
        {
            let _ = (index, x, y, width, height, color);
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn blit(
        &mut self,
        index: u32,
        x: i32,
        y: i32,
        pixels: &crate::exports::pixels::Pixels<'_>,
    ) -> Result<(), u32> {
        #[cfg(feature = "display")]
        {
            self.displays.get(index).blit(x, y, pixels)
        }
        #[cfg(not(feature = "display"))]
        {
            let _ = (index, x, y, pixels);
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn present(&mut self, index: u32) -> Result<(), u32> {
        #[cfg(feature = "display")]
        {
            return self.displays.get(index).present();
        }
        #[cfg(not(feature = "display"))]
        {
            let _ = index;
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn open(&mut self, id: u32, mode: u32, initial: u32) -> Result<Pin, u32> {
        let port = match id / 32 {
            0 => gpio::Port::A,
            1 => gpio::Port::B,
            2 => gpio::Port::C,
            3 => gpio::Port::D,
            4 => gpio::Port::E,
            _ => return Err(WEIRD_INVALID_ARGUMENT),
        };
        let id = gpio::PinId::new(port, (id % 32) as u8).ok_or(WEIRD_INVALID_ARGUMENT)?;
        let pin = self.pins.take_id(id).ok_or(WEIRD_BUSY)?;
        Ok(match mode {
            WEIRD_OUTPUT => Pin::Output(pin.into_output(if initial == 0 {
                gpio::Level::Low
            } else {
                gpio::Level::High
            })),
            _ => Pin::Input(pin.into_input(match mode {
                WEIRD_INPUT_PULL_UP => gpio::Pull::Up,
                WEIRD_INPUT_PULL_DOWN => gpio::Pull::Down,
                _ => gpio::Pull::None,
            })),
        })
    }
    pub(crate) fn release(&mut self, pin: Pin) {
        self.pins.release(match pin {
            Pin::Input(p) => p.free(),
            Pin::Output(p) => p.free(),
        });
    }
    pub(crate) fn now_us(&mut self) -> u64 {
        timer::now() / 4
    }
    pub(crate) fn delay_us(&mut self, micros: u32) {
        timer::delay_us(micros);
    }
}
