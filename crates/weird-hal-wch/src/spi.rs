//! SPI1 master, mode 0..3, eight-bit frames, with its pads chosen at run
//! time. Chip select stays with the caller.
//!
//! Routes (WCH CH32X035 datasheet V1.3, pin table; `_n` is the AFIO value):
//! remap 0 is PA5 SCK, PA7 MOSI, PA6 MISO on both packages; remap 2 is PA11
//! SCK, PA10 MOSI, PA9 MISO on LQFP48 only. Remaps 1 (SCK PB15) and 3 (SCK
//! PC5) need pins only the LQFP64M package bonds and are not offered.
//!
//! `Spi::with_dma` adds DMA1 channels 2 (RX) and 3 (TX), the fixed SPI1
//! requests (ch32-metapac; WCH's SPI_DMA example). Blocking transfers of at
//! least [`DMA_MIN`] SRAM bytes then use DMA and wait for it, so the buffers
//! stay borrowed for the whole transfer. With the `async` feature the
//! `embedded-hal-async` bus awaits the DMA completion interrupt; a dropped
//! future stops both channels before releasing its buffers.

/// (SCK, MOSI, MISO, AFIO remap) routes, as port * 32 + pin.
pub fn routes(lqfp48: bool) -> &'static [(u8, u8, u8, u8)] {
    const ROUTES: [(u8, u8, u8, u8); 2] = [(5, 7, 6, 0), (11, 10, 9, 2)];
    if lqfp48 { &ROUTES } else { &ROUTES[..1] }
}

/// AFIO remap for (SCK, MOSI, MISO) pads on the selected package.
pub fn route(sck: u8, mosi: u8, miso: u8) -> Option<u8> {
    routes(!cfg!(feature = "ch32x035g8u6"))
        .iter()
        .find(|r| (r.0, r.1, r.2) == (sck, mosi, miso))
        .map(|r| r.3)
}

/// Baud-rate field and achieved rate: the fastest of `clock_hz / 2..256`
/// that does not exceed `hz`.
pub fn divider(clock_hz: u32, hz: u32) -> Option<(u8, u32)> {
    (0u8..8)
        .map(|br| (br, clock_hz >> (br + 1)))
        .find(|&(_, rate)| rate <= hz)
}

/// Shorter blocking transfers are polled even when DMA is attached.
pub const DMA_MIN: usize = 16;

/// Whether DMA can reach `len` bytes at `address`: all of them in the 20 KiB
/// SRAM. Flash-resident data is sent by polling instead.
pub fn in_sram(address: usize, len: usize) -> bool {
    address >= 0x2000_0000
        && address
            .checked_add(len)
            .is_some_and(|end| end <= 0x2000_5000)
}

/// Spans of at most this many bytes per DMA transfer (the 16-bit counter).
pub const DMA_CHUNK: usize = 0xffff;

/// SPI error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The pads are not an SPI1 route.
    Route,
    /// The clock is below `clock / 256`, the mode is above 3, or similar.
    InvalidArgument,
    /// A byte did not complete within its polling budget.
    Timeout,
    /// DMA fell behind and a received byte was lost.
    Overrun,
}

impl embedded_hal::spi::Error for Error {
    fn kind(&self) -> embedded_hal::spi::ErrorKind {
        match self {
            Self::Overrun => embedded_hal::spi::ErrorKind::Overrun,
            _ => embedded_hal::spi::ErrorKind::Other,
        }
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::{DMA_CHUNK, DMA_MIN, Error, divider, in_sram, route};
    use crate::pac;
    use ch32_hal::{
        Peri,
        dma::{Transfer, TransferOptions},
        gpio::{AnyPin, Pin as _},
        peripherals,
    };
    use embedded_hal::spi::{ErrorType, SpiBus};

    fn clock() -> u32 {
        ch32_hal::rcc::clocks().hclk.0
    }
    fn pad(pin: &Peri<'static, AnyPin>) -> u8 {
        pin.port() * 32 + pin.pin()
    }
    /// About 100 ms at 48 MHz; a byte at the slowest clock takes 43 us.
    const BUDGET: u32 = 600_000;

    struct Dma {
        rx: Peri<'static, peripherals::DMA1_CH2>,
        tx: Peri<'static, peripherals::DMA1_CH3>,
    }

    /// SPI1 master owning its controller, pads and optional DMA channels.
    pub struct Spi {
        spi: Peri<'static, peripherals::SPI1>,
        pins: [Peri<'static, AnyPin>; 3],
        hz: u32,
        dma: Option<Dma>,
    }

    type Refused = (
        Error,
        Peri<'static, peripherals::SPI1>,
        [Peri<'static, AnyPin>; 3],
    );

    /// Returned DMA channels.
    pub type DmaChannels = (
        Peri<'static, peripherals::DMA1_CH2>,
        Peri<'static, peripherals::DMA1_CH3>,
    );

    fn data_register() -> *mut u8 {
        pac::SPI1.datar().as_ptr() as *mut u8
    }

    /// Discard a stale received byte and clear OVR (read DATAR, then STATR).
    fn flush_rx() {
        let r = pac::SPI1;
        let _ = r.datar().read();
        let _ = r.statr().read();
    }

    fn idle() -> Result<(), Error> {
        let r = pac::SPI1;
        for _ in 0..BUDGET {
            let s = r.statr().read();
            if s.txe() && !s.bsy() {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    /// Ends a DMA exchange, including one whose future was dropped: the
    /// channels stop first (their transfers are dropped before this), then
    /// the last byte finishes, requests are disabled and RX is drained.
    struct Finish;
    impl Drop for Finish {
        fn drop(&mut self) {
            let _ = idle();
            pac::SPI1.ctlr2().modify(|w| {
                w.set_rxdmaen(false);
                w.set_txdmaen(false);
            });
            flush_rx();
        }
    }

    /// One DMA exchange of `len` (1..=DMA_CHUNK) bytes. `tx == None` clocks
    /// `fill`; `rx == None` discards received bytes.
    struct Exchange<'a> {
        rx: Option<Transfer<'a>>,
        tx: Transfer<'a>,
        _finish: Finish,
    }

    impl<'a> Exchange<'a> {
        /// # Safety
        /// `tx`/`rx` must be valid SRAM for `len` bytes until the exchange
        /// is dropped; exact in-place aliasing is allowed (TX stays ahead of
        /// RX). `fill` must outlive it too.
        unsafe fn start(
            dma: &'a mut Dma,
            tx: Option<*const u8>,
            rx: Option<*mut u8>,
            fill: &'a u8,
            len: usize,
        ) -> Self {
            let r = pac::SPI1;
            let finish = Finish;
            flush_rx();
            let options = TransferOptions::default();
            let rx = rx.map(|buffer| {
                r.ctlr2().modify(|w| w.set_rxdmaen(true));
                let buffer = core::ptr::slice_from_raw_parts_mut(buffer, len);
                // SAFETY: the caller keeps the buffer valid; DATAR is the source.
                unsafe {
                    Transfer::new_read_raw(dma.rx.reborrow(), (), data_register(), buffer, options)
                }
            });
            // SAFETY: as above; TX reads SRAM into DATAR.
            let tx = unsafe {
                match tx {
                    Some(buffer) => Transfer::new_write_raw(
                        dma.tx.reborrow(),
                        (),
                        core::ptr::slice_from_raw_parts(buffer, len),
                        data_register(),
                        options,
                    ),
                    None => Transfer::new_write_repeated(
                        dma.tx.reborrow(),
                        (),
                        fill,
                        len,
                        data_register(),
                        options,
                    ),
                }
            };
            // RX requests are armed first so no received byte is missed.
            r.ctlr2().modify(|w| w.set_txdmaen(true));
            Self {
                rx,
                tx,
                _finish: finish,
            }
        }

        /// Poll the TX counter; works with interrupts masked.
        fn wait(self) -> Result<(), Error> {
            let mut remaining = u16::MAX;
            let mut stalled = 0;
            loop {
                let now = self.tx.get_remaining_transfers();
                if now == 0 {
                    break;
                }
                if now == remaining {
                    stalled += 1;
                    if stalled == BUDGET {
                        return Err(Error::Timeout);
                    }
                } else {
                    remaining = now;
                    stalled = 0;
                }
            }
            self.settle()
        }

        /// After the last TX byte: let it shift out, then RX must have taken
        /// every byte. If RX DMA lost one to an overrun it never completes,
        /// so this, not the RX channel, ends the exchange.
        fn settle(mut self) -> Result<(), Error> {
            idle()?;
            if let Some(rx) = self.rx.take() {
                // The final byte lands a few bus cycles after BSY clears.
                for _ in 0..1000 {
                    if rx.get_remaining_transfers() == 0 {
                        return Ok(());
                    }
                }
                return Err(Error::Overrun);
            }
            Ok(())
        }

        #[cfg(feature = "async")]
        async fn finish(mut self) -> Result<(), Error> {
            (&mut self.tx).await;
            self.settle()
        }
    }

    impl Spi {
        /// Configure the route and start at 1 MHz, mode 0, MSB first.
        #[allow(clippy::result_large_err, reason = "ownership is returned on refusal")]
        pub fn new(
            spi: Peri<'static, peripherals::SPI1>,
            sck: Peri<'static, AnyPin>,
            mosi: Peri<'static, AnyPin>,
            miso: Peri<'static, AnyPin>,
        ) -> Result<Self, Refused> {
            let Some(remap) = route(pad(&sck), pad(&mosi), pad(&miso)) else {
                return Err((Error::Route, spi, [sck, mosi, miso]));
            };
            critical_section::with(|_| {
                let rcc = pac::RCC;
                rcc.apb2pcenr().modify(|w| {
                    w.set_afioen(true);
                    w.set_spi1en(true);
                });
                rcc.apb2prstr().modify(|w| w.set_spi1rst(true));
                rcc.apb2prstr().modify(|w| w.set_spi1rst(false));
                pac::AFIO.pcfr1().modify(|w| w.set_spi1_rm(remap));
            });
            crate::pad::configure(pad(&sck), crate::pad::AF_PUSH_PULL);
            crate::pad::configure(pad(&mosi), crate::pad::AF_PUSH_PULL);
            crate::pad::configure(pad(&miso), crate::pad::INPUT_FLOATING);
            let mut bus = Self {
                spi,
                pins: [sck, mosi, miso],
                hz: 0,
                dma: None,
            };
            bus.configure(1_000_000, 0, false).unwrap();
            Ok(bus)
        }

        /// Use DMA1 channel 2 (RX) and 3 (TX) for long transfers and async.
        pub fn with_dma(
            mut self,
            rx: Peri<'static, peripherals::DMA1_CH2>,
            tx: Peri<'static, peripherals::DMA1_CH3>,
        ) -> Self {
            self.set_dma(rx, tx);
            self
        }

        /// `Spi::with_dma` for a bus already in place.
        pub fn set_dma(
            &mut self,
            rx: Peri<'static, peripherals::DMA1_CH2>,
            tx: Peri<'static, peripherals::DMA1_CH3>,
        ) {
            self.dma = Some(Dma { rx, tx });
        }

        /// Whether DMA channels are attached.
        pub fn has_dma(&self) -> bool {
            self.dma.is_some()
        }

        /// Return the DMA channels; later transfers are polled.
        pub fn take_dma(&mut self) -> Option<DmaChannels> {
            self.dma.take().map(|d| (d.rx, d.tx))
        }

        /// Set clock, mode (0..=3) and bit order; returns the achieved clock,
        /// never above `hz`. Invalid settings leave the configuration unchanged.
        pub fn configure(&mut self, hz: u32, mode: u8, lsb_first: bool) -> Result<u32, Error> {
            let (br, achieved) = divider(clock(), hz).ok_or(Error::InvalidArgument)?;
            if mode > 3 {
                return Err(Error::InvalidArgument);
            }
            let r = pac::SPI1;
            r.ctlr1().write(|w| {
                w.set_mstr(true);
                w.set_ssm(true);
                w.set_ssi(true);
                w.set_br(pac::spi::vals::BaudRate::from_bits(br));
                w.set_cpol(mode & 2 != 0);
                w.set_cpha(mode & 1 != 0);
                w.set_lsbfirst(lsb_first);
            });
            r.ctlr1().modify(|w| w.set_spe(true));
            self.hz = achieved;
            Ok(achieved)
        }

        /// Achieved clock.
        pub fn frequency(&self) -> u32 {
            self.hz
        }

        fn byte(&mut self, out: u8) -> Result<u8, Error> {
            let r = pac::SPI1;
            let mut budget = BUDGET;
            while !r.statr().read().txe() {
                budget = budget.checked_sub(1).ok_or(Error::Timeout)?;
            }
            r.datar().write(|w| w.set_datar(out.into()));
            while !r.statr().read().rxne() {
                budget = budget.checked_sub(1).ok_or(Error::Timeout)?;
            }
            Ok(r.datar().read().datar() as u8)
        }

        fn idle(&self) -> Result<(), Error> {
            for _ in 0..BUDGET {
                if !pac::SPI1.statr().read().bsy() {
                    return Ok(());
                }
            }
            Err(Error::Timeout)
        }

        /// Whether a transfer of `len` bytes over these ranges goes by DMA.
        fn dma_for(&self, min: usize, len: usize, ranges: &[usize]) -> bool {
            self.dma.is_some() && len >= min && ranges.iter().all(|&a| in_sram(a, len))
        }

        /// Blocking DMA exchange of SRAM ranges, in counter-sized spans.
        ///
        /// # Safety
        /// As [`Exchange::start`], for `len` bytes.
        unsafe fn dma_blocking(
            &mut self,
            tx: Option<*const u8>,
            rx: Option<*mut u8>,
            fill: u8,
            len: usize,
        ) -> Result<(), Error> {
            let dma = self.dma.as_mut().unwrap();
            let mut done = 0;
            while done < len {
                let n = (len - done).min(DMA_CHUNK);
                // SAFETY: the caller's ranges cover `done + n`; `fill` is local.
                let exchange = unsafe {
                    Exchange::start(
                        dma,
                        tx.map(|p| p.wrapping_add(done)),
                        rx.map(|p| p.wrapping_add(done)),
                        &fill,
                        n,
                    )
                };
                exchange.wait()?;
                done += n;
            }
            Ok(())
        }

        /// Exchange `bytes` in place.
        pub fn transfer_in_place(&mut self, bytes: &mut [u8]) -> Result<(), Error> {
            let p = bytes.as_mut_ptr();
            if self.dma_for(DMA_MIN, bytes.len(), &[p as usize]) {
                // SAFETY: one exclusively borrowed SRAM buffer, read ahead of
                // being overwritten.
                return unsafe { self.dma_blocking(Some(p), Some(p), 0, bytes.len()) };
            }
            for byte in bytes.iter_mut() {
                *byte = self.byte(*byte)?;
            }
            self.idle()
        }

        /// Clock `rx.len()` bytes of `fill`, storing what arrives.
        pub fn read_with(&mut self, rx: &mut [u8], fill: u8) -> Result<(), Error> {
            let p = rx.as_mut_ptr();
            if self.dma_for(DMA_MIN, rx.len(), &[p as usize]) {
                // SAFETY: an exclusively borrowed SRAM buffer.
                return unsafe { self.dma_blocking(None, Some(p), fill, rx.len()) };
            }
            for word in rx.iter_mut() {
                *word = self.byte(fill)?;
            }
            self.idle()
        }

        /// Exchange `len` bytes between caller ranges in one routine, for
        /// callers that hold raw pointers (the C ABI): equal `tx` and `rx` is
        /// in place, no `tx` sends `fill`, no `rx` discards. Long SRAM
        /// ranges use DMA as [`Spi::transfer_in_place`] and the `SpiBus`
        /// methods do; anything else is polled byte by byte.
        ///
        /// # Safety
        /// Each present range is valid for `len` bytes and exclusively
        /// accessible; distinct ranges do not overlap.
        pub unsafe fn exchange(
            &mut self,
            tx: Option<*const u8>,
            rx: Option<*mut u8>,
            fill: u8,
            len: usize,
        ) -> Result<(), Error> {
            let ranges = [tx.map(|p| p as usize), rx.map(|p| p as usize)];
            let sram = ranges.iter().flatten().all(|&a| in_sram(a, len));
            if self.dma.is_some() && len >= DMA_MIN && sram {
                // SAFETY: the caller's ranges, all in SRAM.
                return unsafe { self.dma_blocking(tx, rx, fill, len) };
            }
            for i in 0..len {
                // SAFETY: read before the same index is written, so an
                // in-place exchange never reads a byte it already replaced.
                let out = tx.map_or(fill, |p| unsafe { p.add(i).read() });
                let byte = self.byte(out)?;
                if let Some(p) = rx {
                    // SAFETY: within the caller's writable range.
                    unsafe { p.add(i).write(byte) };
                }
            }
            self.idle()
        }

        /// Stop the controller and return its owners. DMA channels, if any,
        /// stay attached and are dropped; take them first with [`Spi::take_dma`].
        pub fn free(self) -> (Peri<'static, peripherals::SPI1>, [Peri<'static, AnyPin>; 3]) {
            let _ = self.idle();
            pac::SPI1.ctlr1().write(|w| w.set_spe(false));
            pac::RCC.apb2pcenr().modify(|w| w.set_spi1en(false));
            (self.spi, self.pins)
        }
    }

    impl ErrorType for Spi {
        type Error = Error;
    }
    impl SpiBus<u8> for Spi {
        fn read(&mut self, words: &mut [u8]) -> Result<(), Error> {
            self.read_with(words, 0)
        }
        fn write(&mut self, words: &[u8]) -> Result<(), Error> {
            let p = words.as_ptr();
            if self.dma_for(DMA_MIN, words.len(), &[p as usize]) {
                // SAFETY: a borrowed SRAM buffer, only read.
                return unsafe { self.dma_blocking(Some(p), None, 0, words.len()) };
            }
            for &word in words {
                self.byte(word)?;
            }
            self.idle()
        }
        fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
            let n = read.len().min(write.len());
            let (r, w) = (read.as_mut_ptr(), write.as_ptr());
            if self.dma_for(DMA_MIN, n, &[r as usize, w as usize]) {
                // SAFETY: disjoint borrowed SRAM buffers.
                unsafe { self.dma_blocking(Some(w), Some(r), 0, n)? };
                return if read.len() > n {
                    self.read_with(&mut read[n..], 0)
                } else {
                    self.write(&write[n..])
                };
            }
            for i in 0..read.len().max(write.len()) {
                let byte = self.byte(write.get(i).copied().unwrap_or(0))?;
                if let Some(slot) = read.get_mut(i) {
                    *slot = byte;
                }
            }
            self.idle()
        }
        fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Error> {
            Spi::transfer_in_place(self, words)
        }
        fn flush(&mut self) -> Result<(), Error> {
            self.idle()
        }
    }

    #[cfg(feature = "async")]
    impl Spi {
        /// Await DMA exchanges in counter-sized spans. Without DMA channels,
        /// or for flash-resident data, the bus is polled instead.
        ///
        /// # Safety
        /// As [`Exchange::start`]; the caller's borrows outlive the future.
        async unsafe fn dma_async(
            &mut self,
            tx: Option<*const u8>,
            rx: Option<*mut u8>,
            fill: u8,
            len: usize,
        ) -> Result<(), Error> {
            let dma = self.dma.as_mut().unwrap();
            let mut done = 0;
            while done < len {
                let n = (len - done).min(DMA_CHUNK);
                // SAFETY: the caller's ranges cover `done + n`; `fill` lives in
                // this future, which is in RAM.
                let exchange = unsafe {
                    Exchange::start(
                        dma,
                        tx.map(|p| p.wrapping_add(done)),
                        rx.map(|p| p.wrapping_add(done)),
                        &fill,
                        n,
                    )
                };
                exchange.finish().await?;
                done += n;
            }
            Ok(())
        }
    }

    #[cfg(feature = "async")]
    impl embedded_hal_async::spi::SpiBus<u8> for Spi {
        async fn read(&mut self, words: &mut [u8]) -> Result<(), Error> {
            let p = words.as_mut_ptr();
            if self.dma_for(1, words.len(), &[p as usize]) {
                // SAFETY: `words` stays borrowed by this future.
                return unsafe { self.dma_async(None, Some(p), 0, words.len()).await };
            }
            SpiBus::read(self, words)
        }
        async fn write(&mut self, words: &[u8]) -> Result<(), Error> {
            let p = words.as_ptr();
            if self.dma_for(1, words.len(), &[p as usize]) {
                // SAFETY: `words` stays borrowed by this future.
                return unsafe { self.dma_async(Some(p), None, 0, words.len()).await };
            }
            SpiBus::write(self, words)
        }
        async fn transfer(&mut self, read: &mut [u8], write: &[u8]) -> Result<(), Error> {
            let n = read.len().min(write.len());
            let (r, w) = (read.as_mut_ptr(), write.as_ptr());
            if self.dma_for(1, n, &[r as usize, w as usize]) {
                // SAFETY: both buffers stay borrowed by this future.
                unsafe { self.dma_async(Some(w), Some(r), 0, n).await? };
                return if read.len() > n {
                    embedded_hal_async::spi::SpiBus::read(self, &mut read[n..]).await
                } else {
                    embedded_hal_async::spi::SpiBus::write(self, &write[n..]).await
                };
            }
            SpiBus::transfer(self, read, write)
        }
        async fn transfer_in_place(&mut self, words: &mut [u8]) -> Result<(), Error> {
            let p = words.as_mut_ptr();
            if self.dma_for(1, words.len(), &[p as usize]) {
                // SAFETY: `words` stays borrowed by this future.
                return unsafe { self.dma_async(Some(p), Some(p), 0, words.len()).await };
            }
            Spi::transfer_in_place(self, words)
        }
        async fn flush(&mut self) -> Result<(), Error> {
            self.idle()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_follow_package_bonding() {
        assert_eq!(routes(true), [(5, 7, 6, 0), (11, 10, 9, 2)]);
        assert_eq!(routes(false), [(5, 7, 6, 0)]);
        assert_eq!(route(5, 7, 6), Some(0));
        assert_eq!(route(11, 10, 9), Some(2));
        assert_eq!(route(5, 6, 7), None);
        assert_eq!(route(10, 11, 9), None);
        // Remap 1 and 3 SCK pins (PB15, PC5) are not bonded on LQFP48.
        assert_eq!(route(47, 9, 8), None);
        assert_eq!(route(69, 71, 70), None);
    }

    #[test]
    fn divider_never_exceeds_the_request() {
        assert_eq!(divider(48_000_000, 24_000_000), Some((0, 24_000_000)));
        assert_eq!(divider(48_000_000, 30_000_000), Some((0, 24_000_000)));
        assert_eq!(divider(48_000_000, 1_000_000), Some((5, 750_000)));
        assert_eq!(divider(48_000_000, 187_500), Some((7, 187_500)));
        assert_eq!(divider(48_000_000, 100_000), None);
    }

    #[test]
    fn dma_reaches_only_sram() {
        assert!(in_sram(0x2000_0000, 1));
        assert!(in_sram(0x2000_4fff, 1));
        assert!(!in_sram(0x2000_4fff, 2));
        assert!(!in_sram(0x0000_1000, 4));
        assert!(!in_sram(0x1fff_ffff, 2));
        assert!(!in_sram(usize::MAX, 2));
        assert!(in_sram(0x2000_0000, 20 * 1024));
    }
}
