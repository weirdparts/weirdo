//! I2C0 and I2C1, the processor's I2C controllers.
//!
//! A handle comes from an `i2c0` or `i2c1` core in the project's fabric, which
//! puts the two lines on open-drain pads. The bus needs pull-ups: external ones, or
//! the pads' weak ones through `pull_ups` in the fabric configuration.

use core::ptr::{read_volatile, write_volatile};

const APB_RESET: *mut u32 = 0x0300_0040 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;
const APB_GPIO3: u32 = 1 << 7;
const GPIO3_AFSEL: *mut u32 = 0x4001_7420 as *mut u32;

const fn register(controller: usize, offset: usize) -> *mut u32 {
    (0x4002_b000 + 0x1000 * controller + offset) as *mut u32
}

const PRESCALE_LOW: usize = 0;
const PRESCALE_HIGH: usize = 0x04;
const CONTROL: usize = 0x08;
/// Transmit when written, receive when read.
const DATA: usize = 0x0c;
/// Command when written, status when read.
const COMMAND: usize = 0x10;

const START: u32 = 1 << 7;
const STOP: u32 = 1 << 6;
const READ: u32 = 1 << 5;
const WRITE: u32 = 1 << 4;
const NACK: u32 = 1 << 3;
const STATUS_NACK: u32 = 1 << 7;
const STATUS_LOST: u32 = 1 << 5;
const STATUS_BUSY: u32 = 1 << 1;
const SPINS: u32 = 2_000_000;

/// Why a transfer stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No device acknowledged the address or a byte.
    Nack,
    /// Another controller won the bus.
    ArbitrationLost,
    /// The controller did not finish; a line may be held low.
    Timeout,
}

/// An I2C controller whose number the program chooses while it runs.
pub struct AnyI2c {
    controller: usize,
    clock_hz: u32,
}

impl AnyI2c {
    const fn register(&self, offset: usize) -> *mut u32 {
        register(self.controller, offset)
    }

    /// # Safety
    /// As [`I2c::new`], for `controller` 0 or 1.
    #[inline]
    pub unsafe fn new(controller: usize, clock_hz: u32) -> Self {
        let enable = 1 << (27 + controller);
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | APB_GPIO3 | enable);
            // I2C0 is SCL GPIO3.4 and SDA GPIO3.5; I2C1 the next two bits.
            write_volatile(
                GPIO3_AFSEL,
                read_volatile(GPIO3_AFSEL) | 0x30 << (2 * controller),
            );
            write_volatile(APB_RESET, read_volatile(APB_RESET) | enable);
            write_volatile(APB_RESET, read_volatile(APB_RESET) & !enable);
        }
        let mut i2c = Self {
            controller,
            clock_hz,
        };
        i2c.set_speed(100_000);
        i2c
    }

    /// Set the SCL rate in hertz.
    pub fn set_speed(&mut self, hz: u32) {
        let prescale = (self.clock_hz / (5 * hz.max(1)))
            .saturating_sub(1)
            .min(0xffff);
        // SAFETY: this controller's registers, owned through this handle.
        unsafe {
            write_volatile(self.register(CONTROL), 0);
            write_volatile(self.register(PRESCALE_LOW), prescale & 0xff);
            write_volatile(self.register(PRESCALE_HIGH), prescale >> 8);
            write_volatile(self.register(CONTROL), 1 << 7);
        }
    }

    /// Issue a command and wait for it; `nack_ok` for the last byte of a read.
    fn command(&mut self, command: u32, nack_ok: bool) -> Result<(), Error> {
        // SAFETY: this controller's registers, owned through this handle.
        unsafe {
            write_volatile(self.register(COMMAND), command);
            for _ in 0..SPINS {
                let status = read_volatile(self.register(COMMAND));
                if status & STATUS_BUSY != 0 {
                    continue;
                }
                if status & STATUS_LOST != 0 {
                    return Err(Error::ArbitrationLost);
                }
                if status & STATUS_NACK != 0 && !nack_ok {
                    self.stop();
                    return Err(Error::Nack);
                }
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    /// Start, or start again, with the 7-bit `address`.
    pub fn address(&mut self, address: u8, read: bool) -> Result<(), Error> {
        // SAFETY: the transmit register, owned through this handle.
        unsafe {
            write_volatile(
                self.register(DATA),
                u32::from(address) << 1 | u32::from(read),
            )
        };
        self.command(START | WRITE, false)
    }

    /// Send bytes after [`address`](Self::address), and stop after the last.
    pub fn send(&mut self, bytes: &[u8], stop: bool) -> Result<(), Error> {
        for (index, byte) in bytes.iter().enumerate() {
            // SAFETY: the transmit register, owned through this handle.
            unsafe { write_volatile(self.register(DATA), u32::from(*byte)) };
            let last = stop && index + 1 == bytes.len();
            self.command(WRITE | if last { STOP } else { 0 }, false)?;
        }
        Ok(())
    }

    /// Receive bytes after [`address`](Self::address), and stop after the last.
    /// Without `stop` the last byte is still refused, so an address must follow.
    pub fn receive(&mut self, buffer: &mut [u8], stop: bool) -> Result<(), Error> {
        let count = buffer.len();
        for (index, byte) in buffer.iter_mut().enumerate() {
            let last = index + 1 == count;
            self.command(
                READ | if last {
                    NACK | if stop { STOP } else { 0 }
                } else {
                    0
                },
                last,
            )?;
            // SAFETY: the receive register, owned through this handle.
            *byte = unsafe { read_volatile(self.register(DATA)) } as u8;
        }
        Ok(())
    }

    /// Let go of the bus, and wait until it is free.
    pub fn stop(&mut self) {
        // SAFETY: the command register, owned through this handle.
        unsafe {
            write_volatile(self.register(COMMAND), STOP);
            for _ in 0..SPINS {
                if read_volatile(self.register(COMMAND)) & STATUS_BUSY == 0 {
                    break;
                }
            }
        }
    }
}

/// I2C controller `N`, at 100 kHz until [`I2c::set_speed`] says otherwise.
pub struct I2c<const N: usize> {
    clock_hz: u32,
}

/// The processor's I2C0.
pub type I2c0 = I2c<0>;
/// The processor's I2C1.
pub type I2c1 = I2c<1>;

impl<const N: usize> I2c<N> {
    #[inline]
    fn any(&self) -> AnyI2c {
        AnyI2c {
            controller: N,
            clock_hz: self.clock_hz,
        }
    }

    /// # Safety
    /// The loaded fabric image must route this controller to pads, `clock_hz`
    /// must be the current system clock, and no other handle to it may exist.
    pub unsafe fn new(clock_hz: u32) -> Self {
        // SAFETY: forwarded to the caller.
        unsafe { AnyI2c::new(N, clock_hz) };
        Self { clock_hz }
    }

    /// Set the SCL rate in hertz.
    pub fn set_speed(&mut self, hz: u32) {
        self.any().set_speed(hz);
    }

    /// Write `bytes` to the device at the 7-bit `address`. With no bytes this
    /// only probes for an acknowledge.
    pub fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), Error> {
        let mut bus = self.any();
        bus.address(address, false)?;
        if bytes.is_empty() {
            bus.stop();
            return Ok(());
        }
        bus.send(bytes, true)
    }

    /// Read `buffer.len()` bytes from the device at `address`.
    pub fn read(&mut self, address: u8, buffer: &mut [u8]) -> Result<(), Error> {
        let mut bus = self.any();
        bus.address(address, true)?;
        bus.receive(buffer, true)
    }

    /// Write `bytes`, then read into `buffer` after a repeated start.
    pub fn write_read(
        &mut self,
        address: u8,
        bytes: &[u8],
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let mut bus = self.any();
        bus.address(address, false)?;
        bus.send(bytes, false)?;
        bus.address(address, true)?;
        bus.receive(buffer, true)
    }
}
