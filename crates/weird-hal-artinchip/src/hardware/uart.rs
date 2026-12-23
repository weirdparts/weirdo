//! 8N1 UART with blocking I/O and interrupt-driven async I/O.
//! Async methods require `async` and the supplied `rt` runtime.

use super::{
    gpio::{Pin, Port},
    mmio,
};
use crate::calculations::{pll_rate, uart_dividers};

/// Exclusive ownership of a UART instance.
#[derive(Debug)]
pub struct Instance<const N: usize> {
    _private: (),
}
impl<const N: usize> Instance<N> {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }
}

/// Configuration or receive error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Unsupported pin pair for this instance.
    Pins,
    /// Baud rate cannot be generated within 2% of the requested value.
    Baud,
    /// Receive FIFO overrun, parity, framing, or break indication.
    Receive,
}
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Pins => "invalid UART pin pair",
            Self::Baud => "unachievable baud rate",
            Self::Receive => "UART receive error",
        })
    }
}
impl core::error::Error for Error {}
impl embedded_io::Error for Error {
    fn kind(&self) -> embedded_io::ErrorKind {
        match self {
            Self::Receive => embedded_io::ErrorKind::InvalidData,
            _ => embedded_io::ErrorKind::InvalidInput,
        }
    }
}

/// UART owning its instance and both pins. Dropping it disables its interrupts.
pub struct Uart<const N: usize> {
    _instance: Instance<N>,
    _tx: Pin,
    _rx: Pin,
}
impl<const N: usize> Uart<N> {
    /// Configure one of the documented reference pin pairs at `baud`, 8N1.
    /// UART0: PA0/PA1; UART1: PA2/PA3; UART2: PA4/PA5; UART3: PB10/PB11.
    /// The PLL remains unchanged; the UART module divider is configured locally.
    pub fn new(instance: Instance<N>, tx: Pin, rx: Pin, baud: u32) -> Result<Self, Error> {
        Self::try_new(instance, tx, rx, baud).map_err(|(error, ..)| error)
    }
    /// Configure a UART, returning all resources unchanged if validation fails.
    #[inline(always)]
    pub fn try_new(
        instance: Instance<N>,
        tx: Pin,
        rx: Pin,
        baud: u32,
    ) -> Result<Self, (Error, Instance<N>, Pin, Pin)> {
        let (port, pin) = match N {
            0 => (Port::A, 0),
            1 => (Port::A, 2),
            2 => (Port::A, 4),
            3 => (Port::B, 10),
            _ => return Err((Error::Pins, instance, tx, rx)),
        };
        if !tx.matches(port, pin) || !rx.matches(port, pin + 1) {
            return Err((Error::Pins, instance, tx, rx));
        }
        let pll = pll_rate(mmio::read(mmio::CMU + 4), 24_000_000);
        let Some((divider, divisor)) = uart_dividers(pll, baud) else {
            return Err((Error::Baud, instance, tx, rx));
        };
        critical_section::with(|_| Self::configure_baud(divider, divisor, 0, 0));
        let uart = Self {
            _instance: instance,
            _tx: tx.alternate(5),
            _rx: rx.alternate(5),
        };
        mmio::fence();
        #[cfg(all(feature = "async", feature = "rt"))]
        mmio::enable_irq(76 + N);
        Ok(uart)
    }
    /// Disable interrupts, reset the UART, and return its pads as floating inputs.
    /// Pending TX and RX bytes are discarded. Call `flush` first to retain TX.
    pub fn free(self) -> (Instance<N>, Pin, Pin) {
        mmio::write(Self::base() + 4, 0);
        #[cfg(feature = "rt")]
        mmio::write_byte(mmio::CLIC + 0x1000 + (76 + N) * 4 + 1, 0);
        let clock = mmio::CMU + 0x840 + N * 4;
        mmio::write(clock, mmio::read(clock) & !(1 << 13));
        mmio::fence();
        let this = core::mem::ManuallyDrop::new(self);
        // SAFETY: the controller is held in reset, no DMA is used, and `self`
        // cannot be accessed or dropped again. Each owned resource is moved once.
        unsafe {
            (
                core::ptr::read(&this._instance),
                core::ptr::read(&this._tx).into_floating(),
                core::ptr::read(&this._rx).into_floating(),
            )
        }
    }
    fn base() -> usize {
        mmio::UART + N * 0x1000
    }
    /// Drain TX, then change baud without releasing pins or changing the PLL.
    /// The peer must stop transmitting until this method completes. RX FIFO
    /// contents are discarded while the owned UART is held in reset.
    pub fn set_baud(&mut self, baud: u32) -> Result<(), Error> {
        let pll = pll_rate(mmio::read(mmio::CMU + 4), 24_000_000);
        let (divider, divisor) = uart_dividers(pll, baud).ok_or(Error::Baud)?;
        self.flush_blocking();
        critical_section::with(|_| {
            let base = Self::base();
            let interrupts = mmio::read(base + 4);
            mmio::write(base + 4, 0);
            let modem = mmio::read(base + 0x10);
            Self::configure_baud(divider, divisor, modem, interrupts);
        });
        Ok(())
    }
    // Called only with exclusive controller ownership and interrupts masked.
    // Initial acquisition must reset inherited ROM/loader state just as a baud
    // change does. Otherwise a busy receiver can ignore DLAB/divisor writes.
    fn configure_baud(divider: u32, divisor: u16, modem: u32, interrupts: u32) {
        let base = Self::base();
        let clock = mmio::CMU + 0x840 + N * 4;
        let setting = (mmio::read(clock) & !0x200f) | (divider - 1) | (1 << 12) | (1 << 8);
        mmio::write(clock, setting);
        super::timer::delay_us(30);
        mmio::write(clock, setting | (1 << 13));
        super::timer::delay_us(30);
        mmio::write(base + 0x0c, 3);
        mmio::write(base + 4, 0);
        // Vendor UART IP requires CHCFG_AT_BUSY and CHANGE_UPDATE to latch
        // the divisor. Keep the sequence identical for init and baud changes.
        mmio::write(base + 0xa4, mmio::read(base + 0xa4) | 2);
        mmio::write(base + 0x0c, 0x83);
        mmio::write(base, u32::from(divisor & 255));
        mmio::write(base + 4, u32::from(divisor >> 8));
        mmio::write(base + 0x0c, 3);
        mmio::write(base + 0xa4, mmio::read(base + 0xa4) | 4);
        mmio::write(base + 0x10, modem);
        mmio::write(base + 8, 7);
        mmio::write(base + 4, interrupts);
        mmio::fence();
    }
    /// Receive without waiting. Errors consume a damaged byte when present.
    pub fn try_read(&mut self) -> Result<Option<u8>, Error> {
        let status = mmio::read(Self::base() + 0x14);
        if status & 0x1e != 0 {
            if status & 1 != 0 {
                let _ = mmio::read(Self::base());
            }
            return Err(Error::Receive);
        }
        Ok((status & 1 != 0).then(|| mmio::read(Self::base()) as u8))
    }
    /// Transmit without waiting. Returns false if the FIFO is busy.
    pub fn try_write(&mut self, byte: u8) -> bool {
        if mmio::read(Self::base() + 0x14) & 0x20 == 0 {
            return false;
        }
        mmio::write(Self::base(), u32::from(byte));
        true
    }
    /// Write all bytes, waiting for transmitter capacity.
    pub fn write_blocking(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            while !self.try_write(byte) {
                core::hint::spin_loop();
            }
        }
    }
    /// Wait until the final stop bit has left the transmitter.
    pub fn flush_blocking(&mut self) {
        while !self.is_tx_idle() {
            core::hint::spin_loop();
        }
    }
    /// Whether the FIFO and shift register are empty, without waiting.
    /// Useful for event loops that must keep servicing other work while flushing.
    pub fn is_tx_idle(&self) -> bool {
        mmio::read(Self::base() + 0x14) & 0x40 != 0
    }
}
impl<const N: usize> Drop for Uart<N> {
    fn drop(&mut self) {
        mmio::write(Self::base() + 4, 0);
        mmio::fence();
    }
}
impl<const N: usize> embedded_io::ErrorType for Uart<N> {
    type Error = Error;
}
impl<const N: usize> embedded_io::Read for Uart<N> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(byte) = self.try_read()? {
                buffer[0] = byte;
                return Ok(1);
            }
        }
    }
}
impl<const N: usize> embedded_io::Write for Uart<N> {
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.write_blocking(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.flush_blocking();
        Ok(())
    }
}

#[cfg(all(feature = "async", feature = "rt"))]
mod asynchronous {
    use super::*;
    use core::{future::poll_fn, task::Poll};
    use embassy_sync::waitqueue::AtomicWaker;
    static WAKERS: [AtomicWaker; 4] = [const { AtomicWaker::new() }; 4];
    // Cancellation must disable an armed level interrupt even if no byte arrives.
    struct Armed<const N: usize>;
    impl<const N: usize> Drop for Armed<N> {
        fn drop(&mut self) {
            mmio::write(Uart::<N>::base() + 4, 0);
            mmio::fence();
        }
    }
    pub(crate) fn on_interrupt(index: usize) {
        mmio::write(mmio::UART + index * 0x1000 + 4, 0);
        mmio::fence();
        WAKERS[index].wake();
    }
    impl<const N: usize> Uart<N> {
        /// Receive one byte, sleeping until a receive or line-status interrupt.
        /// Cancellation consumes no bytes unless the future completes.
        pub async fn read_byte(&mut self) -> Result<u8, Error> {
            let _armed = Armed::<N>;
            poll_fn(|cx| {
                critical_section::with(|_| {
                    WAKERS[N].register(cx.waker());
                    match self.try_read() {
                        Ok(Some(byte)) => Poll::Ready(Ok(byte)),
                        Err(error) => Poll::Ready(Err(error)),
                        Ok(None) => {
                            mmio::write(Self::base() + 4, 5);
                            mmio::fence();
                            Poll::Pending
                        }
                    }
                })
            })
            .await
        }
        /// Write one byte, sleeping until a transmit-empty interrupt if needed.
        pub async fn write_byte(&mut self, byte: u8) {
            let _armed = Armed::<N>;
            poll_fn(|cx| {
                critical_section::with(|_| {
                    WAKERS[N].register(cx.waker());
                    if self.try_write(byte) {
                        Poll::Ready(())
                    } else {
                        mmio::write(Self::base() + 4, 2);
                        mmio::fence();
                        Poll::Pending
                    }
                })
            })
            .await
        }
    }
    impl<const N: usize> embedded_io_async::Read for Uart<N> {
        async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
            if buffer.is_empty() {
                return Ok(0);
            }
            buffer[0] = self.read_byte().await?;
            Ok(1)
        }
    }
    impl<const N: usize> embedded_io_async::Write for Uart<N> {
        async fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
            // One byte per completion makes the reported progress unambiguous
            // when a caller cancels a larger write_all operation.
            if let Some(&byte) = bytes.first() {
                self.write_byte(byte).await;
                Ok(1)
            } else {
                Ok(0)
            }
        }
        async fn flush(&mut self) -> Result<(), Error> {
            // Hardware has no shift-register-empty interrupt. Once THRE fires,
            // at most one character remains on the wire, so finish synchronously.
            let _armed = Armed::<N>;
            poll_fn(|cx| {
                critical_section::with(|_| {
                    WAKERS[N].register(cx.waker());
                    if mmio::read(Self::base() + 0x14) & 0x20 != 0 {
                        Poll::Ready(())
                    } else {
                        mmio::write(Self::base() + 4, 2);
                        mmio::fence();
                        Poll::Pending
                    }
                })
            })
            .await;
            self.flush_blocking();
            Ok(())
        }
    }
}
#[cfg(all(feature = "async", feature = "rt"))]
pub(super) use asynchronous::on_interrupt;
