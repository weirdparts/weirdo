//! Owned general-purpose hardware SPI; register behavior lives in the HAL.
use super::Platform;
use crate::*;
use weird_hal::{
    chip::{gpio, spi},
    embedded_hal::spi::SpiBus,
};
pub(crate) struct HardwareSpi(spi::Spi);
impl HardwareSpi {
    pub(crate) fn transfer(&mut self, bytes: &mut [u8]) -> Result<(), u32> {
        self.0.transfer_in_place(bytes).map_err(|_| WEIRD_IO)
    }
    pub(crate) fn configure(&mut self, hz: u32, mode: u32, lsb: bool) -> Result<u32, u32> {
        self.0
            .configure(hz, mode as u8, lsb)
            .map_err(|_| WEIRD_INVALID_ARGUMENT)
    }
}
impl Platform {
    /// Transfer the unused SPI1 controller to the foreign platform.
    pub fn add_spi(&mut self, instance: spi::Instance) -> Result<(), spi::Instance> {
        if self.spi1.is_some() {
            return Err(instance);
        }
        self.spi1 = Some(instance);
        Ok(())
    }
    pub(crate) fn open_hardware_spi(
        &mut self,
        index: u32,
        sck: u32,
        mosi: u32,
        miso: u32,
    ) -> Result<HardwareSpi, u32> {
        if index != 1 {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        // Both documented SPI1 routes use bank B and mux 3.
        if !matches!((sck, mosi, miso), (36, 37, 33) | (41, 40, 39)) {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let instance = self.spi1.take().ok_or(WEIRD_BUSY)?;
        let Some([sck, mosi, miso]) = self
            .pins
            .take_many([sck, mosi, miso].map(|id| (gpio::Port::B, (id - 32) as u8)))
        else {
            self.spi1 = Some(instance);
            return Err(WEIRD_BUSY);
        };
        spi::Spi::try_new(instance, sck, mosi, miso)
            .map(HardwareSpi)
            .map_err(|(_, instance, pins)| {
                self.spi1 = Some(instance);
                for pin in pins {
                    self.pins.release(pin);
                }
                WEIRD_IO
            })
    }
    pub(crate) fn release_hardware_spi(&mut self, bus: HardwareSpi) {
        let (instance, pins) = bus.0.free();
        self.spi1 = Some(instance);
        for pin in pins {
            self.pins.release(pin);
        }
    }
}
