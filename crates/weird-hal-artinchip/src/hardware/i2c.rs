//! Blocking seven-bit D121 I²C master, using the 24 MHz APB1 clock.
//! Nominal 100/400 kHz, with a 100 ms whole-transaction limit.
//! External pull-ups are required. Async I²C and bus recovery are not implemented.
use super::{
    gpio::{Pin, Port},
    mmio, timer,
};
pub use crate::i2c_engine::Error;
use crate::i2c_engine::{Engine, Registers};
use embedded_hal::i2c::{ErrorType, I2c as I2cTrait, Operation};

/// Exclusive ownership of I²C controller N, where N is 0 or 1.
#[derive(Debug)]
pub struct Instance<const N: u8> {
    _private: (),
}
impl<const N: u8> Instance<N> {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }
}
struct Hardware<const N: u8>;
impl<const N: u8> Registers for Hardware<N> {
    fn read(&mut self, offset: usize) -> u32 {
        mmio::read(0x1922_0000 + usize::from(N) * 0x1000 + offset)
    }
    fn write(&mut self, offset: usize, value: u32) {
        mmio::write(0x1922_0000 + usize::from(N) * 0x1000 + offset, value);
        mmio::fence();
    }
    fn now(&mut self) -> u64 {
        timer::now()
    }
}

/// Owned controller and SCL/SDA pins. Transactions preserve repeated starts
/// across direction changes and concatenate adjacent operations of the same kind.
/// Empty operation buffers are rejected before bus activity; an empty list is a
/// no-op. Errors attempt bounded abort/disable; failed cleanup faults the owner.
pub struct I2c<const N: u8> {
    engine: Engine<Hardware<N>>,
    _instance: Instance<N>,
    _scl: Pin,
    _sda: Pin,
}
impl<const N: u8> I2c<N> {
    /// Address-only write probe with STOP, without writing a dummy byte. The
    /// controller lacks this command, so borrow its owned pads using upstream
    /// bitbang-hal. SCL stretching is bounded and the hardware mux is restored.
    /// Any preceding held transaction is aborted first.
    #[cfg(feature = "i2c-probe")]
    pub fn probe(&mut self, address: u8) -> Result<(), Error> {
        use embedded_hal::digital::{InputPin, OutputPin};
        if address > 127 {
            return Err(Error::InvalidAddress);
        }
        self.cancel()?;
        let start = timer::now();
        let mut scl = self._scl.open_drain(true, start);
        let mut sda = self._sda.open_drain(false, start);
        scl.set_high().map_err(|_| Error::Timeout)?;
        if !sda.is_high().map_err(|_| Error::Timeout)? {
            return Err(Error::Timeout);
        }
        let mut bus = bitbang_hal_ng::i2c::I2cBB::new(scl, sda, timer::Delay, 100_000);
        bus.write(address, &[]).map_err(|error| match error {
            bitbang_hal_ng::i2c::Error::NoAck => {
                Error::NoAcknowledge(embedded_hal::i2c::NoAcknowledgeSource::Address)
            }
            _ => Error::Timeout,
        })
    }
    /// Transfer with an explicit STOP choice. Without STOP, the controller holds
    /// SCL until the next segment to the same address, which emits a repeated
    /// START. Call `cancel` or `free` if the sequence is abandoned. Empty buffers
    /// are rejected; this controller does not expose an address-only command.
    pub fn segment(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
        stop: bool,
    ) -> Result<(), Error> {
        self.engine.segment(address, operations, stop)
    }
    /// Abort a held sequence and leave the controller disabled.
    pub fn cancel(&mut self) -> Result<(), Error> {
        self.engine.disable()
    }
    /// Configure nominal 100 kHz operation. Supported pairs are I²C0 PA0/PA1 or
    /// PA8/PA9, and I²C1 PA2/PA3, PC4/PC5, PD2/PD3, or PD4/PD5. Arguments are SCL
    /// then SDA. The supplied runtime's 24 MHz oscillator is required.
    pub fn new(instance: Instance<N>, scl: Pin, sda: Pin) -> Result<Self, Error> {
        Self::try_new(instance, scl, sda).map_err(|(error, ..)| error)
    }
    /// Configure I²C while retaining instance and pad ownership on every error.
    /// The pads are not reconfigured until controller setup succeeds.
    #[inline(always)]
    pub fn try_new(
        instance: Instance<N>,
        scl: Pin,
        sda: Pin,
    ) -> Result<Self, (Error, Instance<N>, Pin, Pin)> {
        Self::try_new_with_frequency(instance, scl, sda, 100_000)
    }
    /// Configure standard 100 kHz or fast 400 kHz operation, preserving all
    /// ownership on initialization failure. External pull-ups are required.
    pub fn try_new_with_frequency(
        instance: Instance<N>,
        scl: Pin,
        sda: Pin,
        hz: u32,
    ) -> Result<Self, (Error, Instance<N>, Pin, Pin)> {
        if !matches!(hz, 100_000 | 400_000) {
            return Err((Error::InvalidFrequency, instance, scl, sda));
        }
        let pair = |port, n| scl.matches(port, n) && sda.matches(port, n + 1);
        let valid = match N {
            0 => pair(Port::A, 0) || pair(Port::A, 8),
            1 => pair(Port::A, 2) || pair(Port::C, 4) || pair(Port::D, 2) || pair(Port::D, 4),
            _ => false,
        };
        if !valid {
            return Err((Error::InvalidPins, instance, scl, sda));
        }
        mmio::enable_clock(0x960 + usize::from(N) * 4, false);
        let mut engine = Engine::new(Hardware::<N>);
        if let Err(error) = engine.disable() {
            // A timed-out handoff cannot leave an inherited controller driving
            // pads that the caller may reclaim. Hold our controller in reset;
            // a subsequent try_new releases reset through enable_clock.
            let clock = mmio::CMU + 0x960 + usize::from(N) * 4;
            mmio::write(clock, mmio::read(clock) & !(1 << 13));
            mmio::fence();
            return Err((error, instance, scl, sda));
        }
        if engine.registers.read(0xfc) != 0x100 {
            return Err((Error::UnsupportedRevision, instance, scl, sda));
        }
        // SCL high = (HCNT + spike + 8)/24MHz = 5 us; low = (LCNT+1)/24MHz = 5 us.
        // This is conservative for standard mode; rise/fall time slows it further.
        for (offset, value) in [
            (0x38, 0),
            (0x00, if hz == 400_000 { 0x263 } else { 0x253 }),
            (0x20, 110),
            (0x24, 119),
            (0x28, 18),
            (0x2c, 31),
            (0xb0, 2),
            (0x30, 7),
            (0x34, 7),
            (0x90, 0),
            (0x94, 0),
        ] {
            engine.registers.write(offset, value);
        }
        Ok(Self {
            engine,
            _instance: instance,
            _scl: scl.alternate(4),
            _sda: sda.alternate(4),
        })
    }
    /// Change bus speed after aborting any unfinished held sequence.
    pub fn set_frequency(&mut self, hz: u32) -> Result<(), Error> {
        if !matches!(hz, 100_000 | 400_000) {
            return Err(Error::InvalidFrequency);
        }
        self.engine.disable()?;
        self.engine
            .registers
            .write(0x00, if hz == 400_000 { 0x263 } else { 0x253 });
        Ok(())
    }
    /// Stop the controller and return its instance and floating input pads.
    /// A failed disable retains the entire owner so pins cannot be reassigned
    /// while hardware may still be driving the bus.
    pub fn free(mut self) -> Result<(Instance<N>, Pin, Pin), (Error, Self)> {
        if let Err(error) = self.engine.disable() {
            return Err((error, self));
        }
        let this = core::mem::ManuallyDrop::new(self);
        // SAFETY: disable was acknowledged, there is no DMA, and this owner
        // will not run Drop. Its ZST register accessor needs no destruction.
        unsafe {
            Ok((
                core::ptr::read(&this._instance),
                core::ptr::read(&this._scl).into_floating(),
                core::ptr::read(&this._sda).into_floating(),
            ))
        }
    }
}
impl<const N: u8> ErrorType for I2c<N> {
    type Error = Error;
}
impl<const N: u8> I2cTrait for I2c<N> {
    fn transaction(&mut self, address: u8, operations: &mut [Operation<'_>]) -> Result<(), Error> {
        self.engine.transaction(address, operations)
    }
}
impl<const N: u8> Drop for I2c<N> {
    fn drop(&mut self) {
        let _ = self.engine.disable();
    }
}
