//! Owned I2C controllers; the HAL implements transfer and cleanup semantics.
use super::Platform;
use crate::*;
use weird_hal::{
    chip::{gpio, i2c},
    embedded_hal::i2c::Operation,
};

/// Unused I2C controller transferred from startup.
pub enum I2cInstance {
    /// Controller 0.
    I2c0(i2c::Instance<0>),
    /// Controller 1.
    I2c1(i2c::Instance<1>),
}
impl From<i2c::Instance<0>> for I2cInstance {
    fn from(value: i2c::Instance<0>) -> Self {
        Self::I2c0(value)
    }
}
impl From<i2c::Instance<1>> for I2cInstance {
    fn from(value: i2c::Instance<1>) -> Self {
        Self::I2c1(value)
    }
}
pub(crate) enum I2cBus {
    I2c0(i2c::I2c<0>),
    I2c1(i2c::I2c<1>),
}
impl I2cBus {
    pub(crate) fn probe(&mut self, address: u8) -> Result<(), u32> {
        match self {
            Self::I2c0(bus) => bus.probe(address),
            Self::I2c1(bus) => bus.probe(address),
        }
        .map_err(|e| match e {
            i2c::Error::NoAcknowledge(_) => WEIRD_ADDRESS_NACK,
            i2c::Error::Timeout => WEIRD_TIMEOUT,
            _ => WEIRD_IO,
        })
    }
    pub(crate) fn set_frequency(&mut self, hz: u32) -> Result<(), u32> {
        if !matches!(hz, 100_000 | 400_000) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        match self {
            Self::I2c0(bus) => bus.set_frequency(hz),
            Self::I2c1(bus) => bus.set_frequency(hz),
        }
        .map_err(|_| WEIRD_IO)
    }
    pub(crate) fn segment(
        &mut self,
        address: u8,
        tx: &[u8],
        rx: &mut [u8],
        stop: bool,
    ) -> Result<(), u32> {
        let mut operations = [Operation::Write(tx), Operation::Read(rx)];
        let start = usize::from(tx.is_empty());
        let end = if matches!(&operations[1], Operation::Read(b) if b.is_empty()) {
            1
        } else {
            2
        };
        match self {
            Self::I2c0(bus) => bus.segment(address, &mut operations[start..end], stop),
            Self::I2c1(bus) => bus.segment(address, &mut operations[start..end], stop),
        }
        .map_err(|e| match e {
            i2c::Error::NoAcknowledge(
                weird_hal::embedded_hal::i2c::NoAcknowledgeSource::Address,
            ) => WEIRD_ADDRESS_NACK,
            i2c::Error::NoAcknowledge(_) => WEIRD_DATA_NACK,
            i2c::Error::Timeout => WEIRD_TIMEOUT,
            i2c::Error::InvalidAddress | i2c::Error::EmptyOperation => WEIRD_INVALID_ARGUMENT,
            _ => WEIRD_IO,
        })
    }
    pub(crate) fn cancel(&mut self) -> Result<(), u32> {
        match self {
            Self::I2c0(bus) => bus.cancel(),
            Self::I2c1(bus) => bus.cancel(),
        }
        .map_err(|_| WEIRD_IO)
    }
}
impl Platform {
    /// Register a controller that is not reserved by touch or another device.
    pub fn add_i2c(&mut self, instance: I2cInstance) -> Result<(), I2cInstance> {
        let index = match &instance {
            I2cInstance::I2c0(_) => 0,
            I2cInstance::I2c1(_) => 1,
        };
        if self.i2cs[index].is_some() {
            return Err(instance);
        }
        self.i2cs[index] = Some(instance);
        Ok(())
    }
    pub(crate) fn open_i2c(
        &mut self,
        index: u32,
        scl: u32,
        sda: u32,
        frequency: u32,
    ) -> Result<I2cBus, u32> {
        if !matches!(frequency, 100_000 | 400_000) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let slot = self
            .i2cs
            .get_mut(index as usize)
            .ok_or(WEIRD_INVALID_ARGUMENT)?;
        let instance = slot.take().ok_or(WEIRD_BUSY)?;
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
        let Some(pair) = pin(scl).zip(pin(sda)) else {
            *slot = Some(instance);
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        let Some([scl, sda]) = self.pins.take_many([pair.0, pair.1]) else {
            *slot = Some(instance);
            return Err(WEIRD_BUSY);
        };
        macro_rules! open {
            ($instance:expr, $variant:ident) => {
                i2c::I2c::try_new_with_frequency($instance, scl, sda, frequency)
                    .map(I2cBus::$variant)
                    .map_err(|(_, token, scl, sda)| {
                        *slot = Some(I2cInstance::$variant(token));
                        self.pins.release(scl);
                        self.pins.release(sda);
                        WEIRD_IO
                    })
            };
        }
        match instance {
            I2cInstance::I2c0(i) => open!(i, I2c0),
            I2cInstance::I2c1(i) => open!(i, I2c1),
        }
    }
    pub(crate) fn release_i2c(&mut self, bus: I2cBus) -> Result<(), u32> {
        macro_rules! release {
            ($bus:expr, $n:literal, $variant:ident) => {
                match $bus.free() {
                    Ok((token, scl, sda)) => {
                        self.pins.release(scl);
                        self.pins.release(sda);
                        self.i2cs[$n] = Some(I2cInstance::$variant(token));
                        Ok(())
                    }
                    Err((_, bus)) => {
                        // Hardware may still drive the pins. Retain the whole
                        // owner until reset instead of making its pads reusable.
                        self.faulted_i2cs[$n] = Some(I2cBus::$variant(bus));
                        Err(WEIRD_IO)
                    }
                }
            };
        }
        match bus {
            I2cBus::I2c0(b) => release!(b, 0, I2c0),
            I2cBus::I2c1(b) => release!(b, 1, I2c1),
        }
    }
}
