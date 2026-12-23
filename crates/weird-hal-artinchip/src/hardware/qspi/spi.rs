//! Standard device transactions on QSPI0's owned CS0 pad. The NOR fast path
//! remains separate. No DMA, allocation, or additional chip-select owner escapes.
use super::*;
use core::convert::Infallible;
use embedded_hal::{
    digital,
    spi::{ErrorType, Operation, SpiBus, SpiDevice},
};
use embedded_hal_bus::spi::{DeviceError, ExclusiveDevice};

// These adapters exist only while Qspi is exclusively borrowed. CS and transfer
// control share a hardware register, so neither adapter is publicly exposed.
struct Bus<'a>(&'a mut Qspi);
struct Cs;
impl digital::ErrorType for Cs {
    type Error = Infallible;
}
impl digital::OutputPin for Cs {
    fn set_low(&mut self) -> Result<(), Infallible> {
        write(SPI + 8, CONTROL & !0x80);
        timer::delay_us(1);
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Infallible> {
        write(SPI + 8, CONTROL);
        timer::delay_us(1);
        Ok(())
    }
}
impl SpiDevice for Qspi {
    /// Mode 0, MSB first, single lane, fixed CS0, at the clock set by `new`.
    /// Read clocks transmit 0xff. CS stays asserted across operations and delays.
    /// The controller is stopped and poisoned on error before CS is released.
    fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), Error> {
        if self.faulted {
            return Err(Error::Range);
        }
        let mut device = match ExclusiveDevice::new(Bus(self), Cs, timer::Delay) {
            Ok(device) => device,
            Err(never) => match never {},
        };
        device.transaction(operations).map_err(|error| match error {
            DeviceError::Spi(error) => error,
            DeviceError::Cs(never) => match never {},
        })
    }
}
impl ErrorType for Bus<'_> {
    type Error = Error;
}
impl SpiBus for Bus<'_> {
    fn read(&mut self, read: &mut [u8]) -> Result<(), Error> {
        self.transfer(read, &[])
    }
    fn write(&mut self, write: &[u8]) -> Result<(), Error> {
        self.transfer(&mut [], write)
    }
    fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
        crate::spi_transfer::transfer(read, write, |bytes| self.shift(bytes))
    }
    fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Error> {
        for chunk in words.chunks_mut(64) {
            self.shift(chunk)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        // shift waits for both the RX data and the transfer-complete flag.
        if self.0.faulted {
            Err(Error::Range)
        } else {
            Ok(())
        }
    }
}
impl Bus<'_> {
    fn shift(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
        debug_assert!(!bytes.is_empty() && bytes.len() <= 64);
        if self.0.faulted {
            return Err(Error::Range);
        }
        let result = super::super::spi::shift(SPI, CONTROL & !(0x80 | 0x100), bytes);
        if result.is_err() {
            self.0.faulted = true;
            write(SPI + 4, 0x82);
        }
        result
    }
}
