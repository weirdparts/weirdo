//! Private bring-up implementation, not a public SPI HAL.
//! D12x manual and Luban-Lite 77fbe30d hal/qspi/qspi_hw_v1.1.h.
//! The only flash instructions emitted are JEDEC ID (9f) and read (03).

use weird_hal::chip::{
    gpio::{Level, Output, Pin, Pins, Port},
    timer,
};

const SPI: usize = 0x1040_0000;
const CMU: usize = 0x1802_0000;
const CONTROL: u32 = 0x61c4; // mode 0, software CS high, discard TX input, delays
const TIMEOUT: u64 = 400_000; // 100 ms
pub const CAPACITY: u32 = 0x0100_0000;

#[derive(Clone, Copy)]
pub enum Error {
    Pins,
    Clock,
    Timeout(u8),
    Transfer(u32),
    Id([u8; 3]),
    Range,
}

impl core::fmt::Debug for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Pins => f.write_str("Pins"),
            Self::Clock => f.write_str("Clock"),
            Self::Range => f.write_str("Range"),
            Self::Timeout(offset) => write!(f, "Timeout({offset:02x})"),
            Self::Transfer(status) => write!(f, "Transfer({status:08x})"),
            Self::Id(id) => write!(f, "Id({id:02x?})"),
        }
    }
}

pub struct Flash {
    _pins: [Pin; 4],
    _wp: Output,
    _hold: Output,
    pub id: [u8; 3],
}

fn read(address: usize) -> u32 {
    // SAFETY: callers use documented, aligned D12x MMIO registers.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn write(address: usize, value: u32) {
    // SAFETY: private diagnostic exclusively owns these peripherals.
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}
fn wait(offset: usize, mask: u32, expected: u32) -> Result<(), Error> {
    let start = timer::now();
    while read(SPI + offset) & mask != expected {
        if timer::now().wrapping_sub(start) > TIMEOUT {
            return Err(Error::Timeout(offset as u8));
        }
    }
    Ok(())
}

impl Flash {
    /// Caller must enter from ROM into SRAM with no XIP, QSPI, or DMA users.
    /// PB0..PB5 must be connected to the factory NOR as observed on this Q343.
    pub unsafe fn new(pins: &mut Pins) -> Result<Self, Error> {
        // Retain all six tokens. WP# and HOLD# are inactive GPIOs in single SPI.
        let wp = pins.take(Port::B, 0).ok_or(Error::Pins)?;
        let miso = pins.take(Port::B, 1).ok_or(Error::Pins)?;
        let cs = pins.take(Port::B, 2).ok_or(Error::Pins)?;
        let hold = pins.take(Port::B, 3).ok_or(Error::Pins)?;
        let clk = pins.take(Port::B, 4).ok_or(Error::Pins)?;
        let mosi = pins.take(Port::B, 5).ok_or(Error::Pins)?;
        // Preserve the ROM's known 384 MHz PLL_FRA0. No shared PLL writes.
        if read(CMU + 0x20) != 0x081d_1f10
            || read(CMU + 0x60) & (1 << 20) != 0
            || read(CMU + 0x80) & (1 << 31) != 0
        {
            return Err(Error::Clock);
        }
        write(CMU + 0x460, 0x1003); // 384 / 4 = 96 MHz, hold reset
        timer::delay_us(10);
        write(CMU + 0x460, 0x3103);
        timer::delay_us(10);
        write(SPI + 4, 0x8000_0083);
        wait(4, 1 << 31, 0)?;
        write(SPI + 4, 0x83); // master, stall on full RX, no XIP/DMA
        write(SPI + 8, CONTROL);
        write(SPI + 0x10, 0); // no interrupts
        write(SPI + 0x24, 5 << 8); // 96 / 32 = 3 MHz
        write(SPI + 0x40, 0); // byte mode
        let wp = wp.into_output(Level::High);
        let hold = hold.into_output(Level::High);
        for pin in [1, 2, 4, 5] {
            write(0x1870_0180 + pin * 4, 0x32);
        }
        timer::delay_us(10);
        let mut device = Self {
            _pins: [miso, cs, clk, mosi],
            _wp: wp,
            _hold: hold,
            id: [0; 3],
        };
        let mut id = [0; 3];
        device.command(&[0x9f], &mut id)?;
        if id != [0x85, 0x20, 0x18] {
            return Err(Error::Id(id));
        }
        device.id = id;
        Ok(device)
    }

    pub fn read(&mut self, address: u32, bytes: &mut [u8]) -> Result<(), Error> {
        if bytes.is_empty()
            || bytes.len() > 1024
            || address
                .checked_add(bytes.len() as u32)
                .is_none_or(|end| end > CAPACITY)
        {
            return Err(Error::Range);
        }
        self.command(
            &[
                0x03,
                (address >> 16) as u8,
                (address >> 8) as u8,
                address as u8,
            ],
            bytes,
        )
    }

    fn command(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), Error> {
        // This private function is called only with the two fixed read opcodes.
        // Each phase is bounded; CS is released even if a transfer fails.
        let result = (|| {
            write(SPI + 0x18, 0x8020_8020);
            wait(0x18, 0x8000_8000, 0)?;
            write(SPI + 0x14, u32::MAX);
            write(SPI + 0x30, (tx.len() + rx.len()) as u32);
            write(SPI + 0x34, tx.len() as u32);
            write(SPI + 0x38, tx.len() as u32); // single lane, no dummy
            write(SPI + 8, CONTROL & !0x80); // assert CS
            timer::delay_us(1);
            write(SPI + 8, (CONTROL & !0x80) | (1 << 31));
            for &byte in tx {
                // SAFETY: documented byte-wide TX FIFO; at most four bytes.
                unsafe {
                    core::ptr::write_volatile((SPI + 0x200) as *mut u8, byte);
                }
            }
            let start = timer::now();
            let mut received = 0;
            while received < rx.len() {
                let status = read(SPI + 0x14);
                if status & 0xf00 != 0 {
                    return Err(Error::Transfer(status));
                }
                let available = (read(SPI + 0x1c) & 0xff) as usize;
                for _ in 0..available.min(rx.len() - received) {
                    // SAFETY: RX FIFO count established that one byte is ready.
                    rx[received] = unsafe { core::ptr::read_volatile((SPI + 0x300) as *const u8) };
                    received += 1;
                }
                if timer::now().wrapping_sub(start) > TIMEOUT {
                    return Err(Error::Timeout(0x1c));
                }
            }
            wait(0x14, 1 << 12, 1 << 12)?;
            wait(8, 1 << 31, 0)?;
            let status = read(SPI + 0x14);
            if status & 0xf00 != 0 {
                return Err(Error::Transfer(status));
            }
            Ok(())
        })();
        if result.is_err() {
            // Stop the controller before releasing CS after a failed transfer.
            write(SPI + 4, 0x82);
        }
        write(SPI + 8, CONTROL);
        timer::delay_us(1);
        result
    }

    pub fn registers() -> [u32; 5] {
        [
            read(CMU + 0x460),
            read(SPI),
            read(SPI + 4),
            read(SPI + 0x14),
            read(SPI + 0x1c),
        ]
    }
}
