//! DMAC0, the processor's eight-channel DMA controller.
//!
//! A channel copies memory to memory, or moves data between memory and a UART
//! or SPI master as the peripheral asks. Transfers are at most 4095 items.
//! Channel 0 has the highest priority. At the 10 MHz system clock a copy takes about 9.5
//! cycles a word, slower than the processor's 7: the gain is the processor
//! being free meanwhile.

use core::ptr::{read_volatile, write_volatile};

const AHB_RESET: *mut u32 = 0x0300_0050 as *mut u32;
const AHB_ENABLE: *mut u32 = 0x0300_0070 as *mut u32;
const BASE: usize = 0x4100_0000;
const TC_CLEAR: *mut u32 = (BASE + 0x08) as *mut u32;
const ERROR_CLEAR: *mut u32 = (BASE + 0x10) as *mut u32;
const RAW_TC: *const u32 = (BASE + 0x14) as *const u32;
const RAW_ERROR: *const u32 = (BASE + 0x18) as *const u32;
const ACTIVE: *const u32 = (BASE + 0x1c) as *const u32;
const CONFIG: *mut u32 = (BASE + 0x30) as *mut u32;

/// The most items one transfer moves.
pub const MAX_ITEMS: usize = 0xfff;

const fn channel(n: usize, offset: usize) -> *mut u32 {
    (BASE + 0x100 + 0x20 * (n & 7) + offset) as *mut u32
}

const WIDTH_8: u32 = 0;
const BURST_4: u32 = 1;
const WIDTH_32: u32 = 2;
const SOURCE_INCREMENT: u32 = 1 << 26;
const DESTINATION_INCREMENT: u32 = 1 << 27;
const DESTINATION_MASTER_2: u32 = 1 << 25;
const DONE_INTERRUPT: u32 = 1 << 31;
const ENABLE: u32 = 1;
const CHANNEL_ACTIVE: u32 = 1 << 17;
const HALT: u32 = 1 << 18;
const ERROR_MASK: u32 = 1 << 14;
const DONE_MASK: u32 = 1 << 15;
const MEMORY_TO_PERIPHERAL: u32 = 1 << 11;
const PERIPHERAL_TO_MEMORY: u32 = 2 << 11;
const TO_PERIPHERAL_PERIPHERAL_ENDS: u32 = 5 << 11;
const TO_MEMORY_PERIPHERAL_ENDS: u32 = 6 << 11;

/// UART transmit request lines, UART0 to UART4.
const UART_TX_REQUEST: [u32; 5] = [13, 15, 1, 3, 5];
/// UART receive request lines, UART0 to UART4.
const UART_RX_REQUEST: [u32; 5] = [14, 0, 2, 4, 6];

/// Why a transfer did not start or did not finish.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// The channel is still busy with an earlier transfer.
    Busy,
    /// Empty, longer than [`MAX_ITEMS`], or of different lengths.
    Length,
    /// The controller reported a bus error.
    Bus,
}

/// DMAC0.
pub struct Dma {
    _private: (),
}

impl Dma {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }

    fn start(
        &mut self,
        n: usize,
        source: u32,
        destination: u32,
        control: u32,
        config: u32,
    ) -> Result<(), Error> {
        if self.is_busy(n) {
            return Err(Error::Busy);
        }
        // SAFETY: DMAC0 is owned through this handle; the callers pass
        // buffers that outlive the transfer.
        unsafe {
            if read_volatile(CONFIG) & ENABLE == 0 {
                write_volatile(AHB_ENABLE, read_volatile(AHB_ENABLE) | 1);
                write_volatile(AHB_RESET, read_volatile(AHB_RESET) | 1);
                write_volatile(AHB_RESET, read_volatile(AHB_RESET) & !1);
                write_volatile(CONFIG, ENABLE);
            }
            write_volatile(TC_CLEAR, 1 << (n & 7));
            write_volatile(ERROR_CLEAR, 1 << (n & 7));
            write_volatile(channel(n, 0x00), source);
            write_volatile(channel(n, 0x04), destination);
            write_volatile(channel(n, 0x08), 0);
            write_volatile(channel(n, 0x0c), control | DONE_INTERRUPT);
            write_volatile(channel(n, 0x10), config | ERROR_MASK | DONE_MASK | ENABLE);
        }
        Ok(())
    }

    /// Start filling `buffer` on channel `n` with words read from `register`,
    /// one each time fabric DMA request line `line` (0 to 3) asks, and return.
    /// The `adc0` to `adc2` cores ask on lines 0 to 2; see
    /// [`Adc::dma`](crate::fabric::Adc::dma).
    pub fn from_fabric(
        &mut self,
        n: usize,
        line: usize,
        register: usize,
        buffer: &'static mut [u32],
    ) -> Result<(), Error> {
        const FROM_PERIPHERAL: u32 = 2 << 11;
        if buffer.is_empty() || buffer.len() > MAX_ITEMS || line > 3 {
            return Err(Error::Length);
        }
        let control = buffer.len() as u32
            | WIDTH_32 << 18
            | WIDTH_32 << 21
            | DESTINATION_INCREMENT
            | DESTINATION_MASTER_2;
        let config = (line as u32 + 1) << 1 | FROM_PERIPHERAL;
        self.start(
            n,
            register as u32,
            buffer.as_mut_ptr() as u32,
            control,
            config,
        )
    }

    /// Copy `source` into `destination` on channel `n` (0 to 7), and wait.
    pub fn copy(&mut self, n: usize, destination: &mut [u32], source: &[u32]) -> Result<(), Error> {
        let items = source.len();
        if items == 0 || items > MAX_ITEMS || destination.len() != items {
            return Err(Error::Length);
        }
        let control = items as u32
            | WIDTH_32 << 18
            | WIDTH_32 << 21
            | SOURCE_INCREMENT
            | DESTINATION_INCREMENT
            | DESTINATION_MASTER_2
            | BURST_4 << 12
            | BURST_4 << 15;
        self.start(
            n,
            source.as_ptr() as u32,
            destination.as_mut_ptr() as u32,
            control,
            0,
        )?;
        self.wait(n)
    }

    /// Start sending `bytes` through `uart` on channel `n`, and return. The
    /// UART takes each byte as its FIFO has room; [`wait`](Self::wait) or
    /// interrupt [`irq::DMAC0_DONE`](crate::irq::DMAC0_DONE) tells when it is done.
    pub fn send<const U: usize>(
        &mut self,
        n: usize,
        uart: &mut crate::uart::Uart<U>,
        bytes: &'static [u8],
    ) -> Result<(), Error> {
        if bytes.is_empty() || bytes.len() > MAX_ITEMS {
            return Err(Error::Length);
        }
        uart.set_dma(1, true);
        let control = bytes.len() as u32
            | WIDTH_8 << 18
            | WIDTH_8 << 21
            | SOURCE_INCREMENT
            | DESTINATION_MASTER_2;
        let config = UART_TX_REQUEST[U] << 6 | MEMORY_TO_PERIPHERAL;
        self.start(
            n,
            bytes.as_ptr() as u32,
            crate::uart::Uart::<U>::data_register(),
            control,
            config,
        )
    }

    /// Start filling `buffer` from `uart`'s receive FIFO on channel `n`, and
    /// return. The channel finishes when the buffer is full; until then the
    /// UART's bytes go to the buffer, not to [`read_byte`](crate::uart::Uart::read_byte).
    pub fn receive<const U: usize>(
        &mut self,
        n: usize,
        uart: &mut crate::uart::Uart<U>,
        buffer: &'static mut [u8],
    ) -> Result<(), Error> {
        if buffer.is_empty() || buffer.len() > MAX_ITEMS {
            return Err(Error::Length);
        }
        let control = buffer.len() as u32
            | WIDTH_8 << 18
            | WIDTH_8 << 21
            | DESTINATION_INCREMENT
            | DESTINATION_MASTER_2;
        let config = UART_RX_REQUEST[U] << 1 | PERIPHERAL_TO_MEMORY;
        self.start(
            n,
            crate::uart::Uart::<U>::data_register(),
            buffer.as_mut_ptr() as u32,
            control,
            config,
        )?;
        uart.set_dma(0, true);
        Ok(())
    }

    /// Stop the UART asking for receive DMA, as when a [`receive`](Self::receive) is done.
    pub fn end_receive<const U: usize>(&mut self, uart: &mut crate::uart::Uart<U>) {
        uart.set_dma(0, false);
    }

    /// Move 32-bit words between memory and a peripheral register on its
    /// request line, with the peripheral ending the transfer.
    pub(crate) fn words(
        &mut self,
        n: usize,
        register: u32,
        words: *mut u32,
        request: u32,
        to_peripheral: bool,
    ) -> Result<(), Error> {
        let control = WIDTH_32 << 18 | WIDTH_32 << 21 | DESTINATION_MASTER_2;
        if to_peripheral {
            self.start(
                n,
                words as u32,
                register,
                control | SOURCE_INCREMENT,
                request << 6 | TO_PERIPHERAL_PERIPHERAL_ENDS,
            )
        } else {
            self.start(
                n,
                register,
                words as u32,
                control | DESTINATION_INCREMENT,
                request << 1 | TO_MEMORY_PERIPHERAL_ENDS,
            )
        }
    }

    /// Stop channel `n`: ignore further requests, let the data already in
    /// the controller's FIFO land, then turn the channel off.
    pub fn halt(&mut self, n: usize) {
        let config = channel(n, 0x10);
        // SAFETY: the channel's configuration register, owned through this handle.
        unsafe {
            write_volatile(config, read_volatile(config) | HALT);
            for _ in 0..100_000 {
                if read_volatile(config) & CHANNEL_ACTIVE == 0 {
                    break;
                }
            }
            write_volatile(config, read_volatile(config) & !ENABLE);
        }
    }

    /// Whether channel `n` is still moving data.
    pub fn is_busy(&self, n: usize) -> bool {
        // SAFETY: a status register of DMAC0.
        unsafe { read_volatile(ACTIVE) & 1 << (n & 7) != 0 }
    }

    /// Wait for channel `n` to finish.
    pub fn wait(&mut self, n: usize) -> Result<(), Error> {
        while self.is_busy(n) {
            core::hint::spin_loop();
        }
        // SAFETY: a status register of DMAC0.
        if unsafe { read_volatile(RAW_ERROR) } & 1 << (n & 7) != 0 {
            return Err(Error::Bus);
        }
        Ok(())
    }

    /// The channels that finished since the last call, one bit each. Taking
    /// them lowers the done interrupt. Needs no handle, so an interrupt
    /// handler can call it.
    pub fn take_done() -> u8 {
        // SAFETY: status and clear registers of DMAC0.
        unsafe {
            let done = read_volatile(RAW_TC) & 0xff;
            write_volatile(TC_CLEAR, done);
            done as u8
        }
    }
}
