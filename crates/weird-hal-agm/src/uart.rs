//! UART0 to UART4, the processor's serial ports.
//!
//! The ports have no pins of their own. The fabric image carries their lines
//! to pads, so a handle comes from a `uart0` to `uart4` core in the project's
//! fabric.

use core::ptr::{read_volatile, write_volatile};

const APB_RESET: *mut u32 = 0x0300_0040 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;

const DR: usize = 0;
const FR: usize = 0x18;
const IBRD: usize = 0x24;
const FBRD: usize = 0x28;
const LCR_H: usize = 0x2c;
const CR: usize = 0x30;
const IMSC: usize = 0x38;
const ICR: usize = 0x44;
const DMACR: usize = 0x48;

const FR_BUSY: u32 = 1 << 3;
const FR_RX_EMPTY: u32 = 1 << 4;
const FR_TX_FULL: u32 = 1 << 5;

/// `(GPIO port, bit)` of each port's transmit and receive lanes.
const LANES: [((usize, u32), (usize, u32)); 5] = [
    ((7, 6), (6, 1)),
    ((8, 0), (6, 3)),
    ((8, 2), (6, 5)),
    ((8, 4), (6, 7)),
    ((8, 6), (7, 1)),
];

const fn register(port: usize, offset: usize) -> *mut u32 {
    (0x4002_5000 + 0x1000 * port + offset) as *mut u32
}

/// Set a lane's GPIO bit under peripheral control.
///
/// # Safety
/// Read-modify-write of a fixed register of this part.
pub(crate) unsafe fn peripheral_lane((port, bit): (usize, u32)) {
    let afsel = (0x4001_4420 + 0x1000 * port) as *mut u32;
    // SAFETY: the caller's.
    unsafe {
        write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | 1 << (4 + port));
        write_volatile(afsel, read_volatile(afsel) | 1 << bit);
    }
}

/// `(GPIO port, bit)` of each port's clear-to-send and request-to-send lanes.
const FLOW_LANES: [((usize, u32), (usize, u32)); 5] = [
    ((6, 0), (7, 5)),
    ((6, 2), (7, 7)),
    ((6, 4), (8, 1)),
    ((6, 6), (8, 3)),
    ((7, 0), (8, 5)),
];

const CR_RTS_ENABLE: u32 = 1 << 14;
const CR_CTS_ENABLE: u32 = 1 << 15;

/// A UART whose number the program chooses while it runs.
pub struct AnyUart {
    port: usize,
}

impl AnyUart {
    const fn register(&self, offset: usize) -> *mut u32 {
        register(self.port, offset)
    }

    /// # Safety
    /// As [`Uart::new`], for UART `port`, 0 to 4.
    #[inline]
    pub unsafe fn new(port: usize, clock_hz: u32, baud: u32) -> Self {
        let uart = Self { port };
        let enable = 1 << (21 + port);
        let (tx, rx) = LANES[port];
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | enable);
            peripheral_lane(tx);
            peripheral_lane(rx);
            write_volatile(APB_RESET, read_volatile(APB_RESET) | enable);
            write_volatile(APB_RESET, read_volatile(APB_RESET) & !enable);
            write_volatile(uart.register(CR), 0);
            // The divisor has six fractional bits and is clocked by SYSCLK.
            let divisor = (clock_hz * 4 + baud / 2) / baud.max(1);
            write_volatile(uart.register(IBRD), (divisor >> 6).clamp(1, 0xffff));
            write_volatile(uart.register(FBRD), divisor & 0x3f);
            // Writing the line control latches the divisor.
            write_volatile(uart.register(LCR_H), 3 << 5 | 1 << 4);
            write_volatile(uart.register(ICR), 0x7ff);
            write_volatile(uart.register(CR), 1 << 9 | 1 << 8 | 1);
        }
        uart
    }

    /// As [`Uart::with_flow_control`].
    #[inline]
    #[must_use]
    pub fn with_flow_control(self, cts: bool, rts: bool) -> Self {
        let (cts_lane, rts_lane) = FLOW_LANES[self.port];
        // SAFETY: this UART's registers and lanes, owned through this handle.
        unsafe {
            let mut control = read_volatile(self.register(CR));
            if cts {
                peripheral_lane(cts_lane);
                control |= CR_CTS_ENABLE;
            }
            if rts {
                peripheral_lane(rts_lane);
                control |= CR_RTS_ENABLE;
            }
            write_volatile(self.register(CR), control);
        }
        self
    }

    /// As [`Uart::steal`], for UART `port`.
    ///
    /// # Safety
    /// As [`Uart::steal`].
    pub const unsafe fn steal(port: usize) -> Self {
        Self { port }
    }

    /// As [`Uart::listen`].
    #[inline]
    pub fn listen(&mut self, rx: bool) {
        // SAFETY: this UART's registers, owned through this handle.
        unsafe { write_volatile(self.register(IMSC), if rx { 1 << 4 | 1 << 6 } else { 0 }) }
    }

    /// Queue one byte. Returns `false` while the transmit FIFO is full.
    #[inline]
    pub fn try_write(&mut self, byte: u8) -> bool {
        // SAFETY: this UART's registers, owned through this handle.
        unsafe {
            if read_volatile(self.register(FR)) & FR_TX_FULL != 0 {
                return false;
            }
            write_volatile(self.register(DR), u32::from(byte));
        }
        true
    }

    /// Whether bytes are still being sent.
    #[inline]
    pub fn is_busy(&self) -> bool {
        // SAFETY: this UART's registers, owned through this handle.
        unsafe { read_volatile(self.register(FR)) & FR_BUSY != 0 }
    }

    /// As [`Uart::read_byte`].
    #[inline]
    pub fn read_byte(&mut self) -> Option<u8> {
        // SAFETY: this UART's registers, owned through this handle.
        unsafe {
            if read_volatile(self.register(FR)) & FR_RX_EMPTY != 0 {
                return None;
            }
            let data = read_volatile(self.register(DR));
            (data & 0xf00 == 0).then_some(data as u8)
        }
    }
}

/// UART `N` at 8 data bits, no parity, one stop bit.
pub struct Uart<const N: usize> {
    _private: (),
}

/// The processor's UART0.
pub type Uart0 = Uart<0>;
/// The processor's UART1.
pub type Uart1 = Uart<1>;
/// The processor's UART2.
pub type Uart2 = Uart<2>;
/// The processor's UART3.
pub type Uart3 = Uart<3>;
/// The processor's UART4.
pub type Uart4 = Uart<4>;

impl<const N: usize> Uart<N> {
    const fn any() -> AnyUart {
        AnyUart { port: N }
    }

    /// # Safety
    /// The loaded fabric image must route this UART to pads, `clock_hz` must
    /// be the current system clock, and no other handle to it may exist.
    pub unsafe fn new(clock_hz: u32, baud: u32) -> Self {
        // SAFETY: forwarded to the caller.
        unsafe { AnyUart::new(N, clock_hz, baud) };
        Self { _private: () }
    }

    /// Hardware flow control, for a core with `cts` and `rts` pins. With
    /// `cts`, the port sends only while the pin is low. With `rts`, it holds
    /// the pin low while its receive FIFO has room.
    #[must_use]
    pub fn with_flow_control(self, cts: bool, rts: bool) -> Self {
        let _ = Self::any().with_flow_control(cts, rts);
        self
    }

    /// A second handle to this UART, for an interrupt handler.
    ///
    /// # Safety
    /// A handle made by [`new`](Self::new) must exist, and the two must not
    /// be used at the same time.
    pub const unsafe fn steal() -> Self {
        Self { _private: () }
    }

    /// Raise interrupt [`irq::UART0`](crate::irq::UART0) + `N` while received
    /// bytes wait, or stop. Reading them all lowers it.
    pub fn listen(&mut self, rx: bool) {
        Self::any().listen(rx);
    }

    pub(crate) fn data_register() -> u32 {
        Self::any().register(DR) as u32
    }

    /// Bit 0 receive, bit 1 transmit.
    pub(crate) fn set_dma(&mut self, bit: u32, on: bool) {
        let register = Self::any().register(DMACR);
        // SAFETY: this UART's registers, owned through this handle.
        unsafe {
            let value = read_volatile(register) & !(1 << bit) | (on as u32) << bit;
            write_volatile(register, value)
        }
    }

    /// Send one byte, waiting for room in the transmit FIFO.
    pub fn write_byte(&mut self, byte: u8) {
        while !Self::any().try_write(byte) {
            core::hint::spin_loop();
        }
    }

    /// Send every byte.
    pub fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_byte(*byte);
        }
    }

    /// A received byte, if one is waiting. Bytes with a line error are dropped.
    pub fn read_byte(&mut self) -> Option<u8> {
        Self::any().read_byte()
    }
}

impl<const N: usize> core::fmt::Write for Uart<N> {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.write(text.as_bytes());
        Ok(())
    }
}
