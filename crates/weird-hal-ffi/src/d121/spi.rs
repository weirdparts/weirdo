//! Software SPI uses the upstream embedded-hal implementation and HAL GPIO.
use super::Platform;
use crate::*;
use bitbang_hal_ng::spi::{BitOrder, SPI, SpiConfig};
use weird_hal::{
    chip::{gpio, timer},
    embedded_hal::spi::{MODE_0, MODE_1, MODE_2, MODE_3, SpiBus},
};
pub(crate) struct SoftSpi(SPI<gpio::Input, gpio::Output, gpio::Output, timer::Delay>);
impl SoftSpi {
    pub(crate) fn byte(&mut self, byte: u8) -> Result<u8, u32> {
        let mut data = [byte];
        self.0.transfer_in_place(&mut data).map_err(|_| WEIRD_IO)?;
        Ok(data[0])
    }
}
impl Platform {
    pub(crate) fn open_spi(
        &mut self,
        sck: u32,
        mosi: u32,
        miso: u32,
        baud: u32,
        mode: u32,
        lsb: bool,
    ) -> Result<SoftSpi, u32> {
        let pin = |id: u32| {
            let bank = match id / 32 {
                0 => gpio::Port::A,
                1 => gpio::Port::B,
                2 => gpio::Port::C,
                3 => gpio::Port::D,
                4 => gpio::Port::E,
                _ => return None,
            };
            Some((bank, (id % 32) as u8))
        };
        let (Some(sck), Some(mosi), Some(miso)) = (pin(sck), pin(mosi), pin(miso)) else {
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        let Some([sck, mosi, miso]) = self.pins.take_many([sck, mosi, miso]) else {
            return Err(WEIRD_BUSY);
        };
        let config = SpiConfig::new([MODE_0, MODE_1, MODE_2, MODE_3][mode as usize])
            .with_frequency_hz(baud)
            .with_bit_order(if lsb {
                BitOrder::LSBFirst
            } else {
                BitOrder::MSBFirst
            });
        let sck = sck.into_output(if mode >= 2 {
            gpio::Level::High
        } else {
            gpio::Level::Low
        });
        let mosi = mosi.into_output(gpio::Level::Low);
        let miso = miso.into_input(gpio::Pull::None);
        match SPI::new(miso, mosi, sck, timer::Delay, config) {
            Ok(bus) => Ok(SoftSpi(bus)),
            Err(bitbang_hal_ng::spi::Error::Bus(never)) => match never {},
        }
    }
    pub(crate) fn release_spi(&mut self, bus: SoftSpi) {
        let (miso, mosi, sck, _) = bus.0.free();
        self.pins.release(miso.free());
        self.pins.release(mosi.free());
        self.pins.release(sck.free());
    }
}
