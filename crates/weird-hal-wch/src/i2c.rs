//! Blocking seven-bit I2C1 master with its pads chosen at run time.
//!
//! The register sequence follows upstream ch32-hal's blocking driver. Unlike
//! upstream, a segment can end without STOP so a later call continues with a
//! repeated START, which Arduino `endTransmission(false)` needs. Each bus phase
//! is bounded by a polling budget of about 25 ms at 48 MHz (measured on a
//! ch32-pico). A bus already held low, typically missing pull-ups, fails fast
//! with [`Error::Bus`]. Any error releases the bus with STOP, resets the
//! controller and clocks a stuck target free.
//!
//! With the `i2c-irq` feature the I2C1 interrupts drive an async master
//! (`embedded-hal-async`, with `embassy`) and a seven-bit `Target` mode.
//! Both share the blocking driver's frame planning in `engine`.

mod engine;
pub use engine::{Handler, TARGET_BUFFER};
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "i2c-irq"))]
mod irq;
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "i2c-irq"))]
pub use irq::Target;

/// Whether a seven-bit target address is outside the reserved 0x00..=0x07
/// and 0x78..=0x7f blocks.
pub fn target_address(address: u8) -> bool {
    (0x08..=0x77).contains(&address)
}

/// AFIO remap for an (SCL, SDA) pad pair, as port * 32 + pin. Routes over the
/// USB (PC16/PC17) and SWD (PC18/PC19) pads are not offered.
pub fn route(scl: u8, sda: u8) -> Option<u8> {
    match (scl, sda) {
        (10, 11) => Some(0), // PA10, PA11
        (13, 14) => Some(1), // PA13, PA14
        _ => None,
    }
}

/// CKCFGR clock divider and fast-mode flag for `hz` from a `clock_hz` bus clock.
pub fn timing(clock_hz: u32, hz: u32) -> Option<(u16, bool)> {
    if !(10_000..=400_000).contains(&hz) {
        return None;
    }
    let (ccr, fast) = if hz <= 100_000 {
        (clock_hz.div_ceil(2 * hz).max(4), false)
    } else {
        (clock_hz.div_ceil(3 * hz).max(1), true)
    };
    (ccr <= 0xfff).then_some((ccr as u16, fast))
}

/// Bus or configuration error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The pads are not an I2C1 route.
    Route,
    /// The frequency is outside 10 kHz..=400 kHz.
    Frequency,
    /// The address was not acknowledged.
    AddressNack,
    /// A data byte was not acknowledged.
    DataNack,
    /// Another master won arbitration.
    Arbitration,
    /// Received data was overwritten.
    Overrun,
    /// A bus phase exceeded its polling budget.
    Timeout,
    /// SDA or SCL stayed low before START: missing pull-ups or a stuck target.
    Bus,
    /// Address above 0x7f, or an empty segment.
    InvalidArgument,
}

impl embedded_hal::i2c::Error for Error {
    fn kind(&self) -> embedded_hal::i2c::ErrorKind {
        use embedded_hal::i2c::{ErrorKind, NoAcknowledgeSource};
        match self {
            Self::AddressNack => ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address),
            Self::DataNack => ErrorKind::NoAcknowledge(NoAcknowledgeSource::Data),
            Self::Arbitration => ErrorKind::ArbitrationLoss,
            Self::Overrun => ErrorKind::Overrun,
            Self::Bus => ErrorKind::Bus,
            _ => ErrorKind::Other,
        }
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::*;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::engine::{End, len, step};
    use super::{Error, route, timing};
    use crate::pac::{self, i2c::regs::Star1};
    use ch32_hal::{
        Peri,
        gpio::{AnyPin, Pin as _},
        peripherals,
    };
    use embedded_hal::i2c::{ErrorType, Operation, SevenBitAddress};

    pub(super) fn clock() -> u32 {
        ch32_hal::rcc::clocks().hclk.0
    }
    pub(super) fn pad(pin: &Peri<'static, AnyPin>) -> u8 {
        pin.port() * 32 + pin.pin()
    }

    /// I2C1 master owning its controller and pads.
    pub struct I2c {
        i2c: Peri<'static, peripherals::I2C1>,
        scl: Peri<'static, AnyPin>,
        sda: Peri<'static, AnyPin>,
        pub(super) hz: u32,
        /// A segment ended without STOP; the next one starts with repeated START.
        pub(super) held: bool,
        /// A read frame already requested that repeated START with its NACK.
        pub(super) armed: bool,
    }

    pub(super) type Refused = (
        Error,
        Peri<'static, peripherals::I2C1>,
        Peri<'static, AnyPin>,
        Peri<'static, AnyPin>,
    );

    impl I2c {
        /// Configure the route's pads and start the controller at `hz`.
        /// External pull-ups are required. Ownership returns on refusal.
        #[allow(clippy::result_large_err, reason = "ownership is returned on refusal")]
        pub fn new(
            i2c: Peri<'static, peripherals::I2C1>,
            scl: Peri<'static, AnyPin>,
            sda: Peri<'static, AnyPin>,
            hz: u32,
        ) -> Result<Self, Refused> {
            let Some(remap) = route(pad(&scl), pad(&sda)) else {
                return Err((Error::Route, i2c, scl, sda));
            };
            if timing(clock(), hz).is_none() {
                return Err((Error::Frequency, i2c, scl, sda));
            }
            power_on(remap);
            let mut bus = Self {
                i2c,
                scl,
                sda,
                hz,
                held: false,
                armed: false,
            };
            attach(pad(&bus.scl), pad(&bus.sda));
            bus.init();
            Ok(bus)
        }

        fn init(&mut self) {
            init_controller(self.hz);
            self.held = false;
            self.armed = false;
        }

        pub(super) fn pads(&self) -> (u8, u8) {
            (pad(&self.scl), pad(&self.sda))
        }

        /// Configured bus frequency.
        pub fn frequency(&self) -> u32 {
            self.hz
        }

        /// Change frequency. A held sequence is released first. An invalid
        /// frequency leaves the bus unchanged.
        pub fn set_frequency(&mut self, hz: u32) -> Result<(), Error> {
            timing(clock(), hz).ok_or(Error::Frequency)?;
            self.cancel();
            self.hz = hz;
            self.init();
            Ok(())
        }

        /// Release a held sequence with STOP. The bus stays configured.
        pub fn cancel(&mut self) {
            if self.held {
                if self.armed {
                    // The repeated START was already requested; let it go out first.
                    let _ = wait(|s| s.sb());
                }
                stop();
                if wait_stop().is_err() {
                    self.init();
                }
                self.held = false;
                self.armed = false;
            }
        }

        /// Address the device for writing, then STOP; no data byte is sent.
        pub fn probe(&mut self, address: u8) -> Result<(), Error> {
            if address > 0x7f {
                self.cancel();
                return Err(Error::InvalidArgument);
            }
            let (repeated, armed) = (self.held, self.armed);
            self.armed = false;
            let result = start(address, false, repeated, armed).map(|()| stop());
            self.finish(result, true)
        }

        /// Run `operations` as one segment. Adjacent operations of the same
        /// direction share a frame; a direction change sends repeated START.
        /// Empty operations are ignored. With `stop == false` the bus stays
        /// held for the next segment. Any error releases the bus.
        pub fn segment(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
            stop: bool,
        ) -> Result<(), Error> {
            if address > 0x7f || operations.iter().all(|op| len(op) == 0) {
                self.cancel();
                return Err(Error::InvalidArgument);
            }
            let result = self.run(address, operations, stop);
            self.finish(result, stop)
        }

        fn run(&mut self, address: u8, ops: &mut [Operation<'_>], end: bool) -> Result<(), Error> {
            let held = self.held;
            for i in 0..ops.len() {
                let Some(step) = step(ops, i, held, end) else {
                    continue;
                };
                let armed = core::mem::take(&mut self.armed);
                match &mut ops[i] {
                    Operation::Write(bytes) => {
                        if step.restart {
                            start(address, false, step.repeated, armed)?;
                        }
                        for &byte in bytes.iter() {
                            wait(|s| s.tx_e())?;
                            pac::I2C1.datar().write(|w| w.set_datar(byte));
                        }
                        if step.last_of_frame {
                            wait(|s| s.btf())?;
                        }
                        if step.stop {
                            stop();
                        }
                    }
                    Operation::Read(buffer) => {
                        read_frame(
                            address,
                            buffer,
                            step.restart,
                            step.repeated,
                            armed,
                            step.ending,
                        )?;
                        self.armed = step.ending == End::Restart;
                    }
                }
            }
            Ok(())
        }

        pub(super) fn finish(
            &mut self,
            result: Result<(), Error>,
            stop_requested: bool,
        ) -> Result<(), Error> {
            match result {
                Ok(()) if stop_requested => {
                    self.held = false;
                    self.armed = false;
                    wait_stop().inspect_err(|_| self.init())
                }
                Ok(()) => {
                    self.held = true;
                    Ok(())
                }
                Err(error) => {
                    let (scl, sda) = self.pads();
                    abort(self.hz, scl, sda);
                    self.held = false;
                    self.armed = false;
                    Err(error)
                }
            }
        }

        /// Stop the controller and return its owners. A held sequence is released.
        pub fn free(
            mut self,
        ) -> (
            Peri<'static, peripherals::I2C1>,
            Peri<'static, AnyPin>,
            Peri<'static, AnyPin>,
        ) {
            self.cancel();
            pac::I2C1.ctlr1().write(|w| w.set_pe(false));
            pac::RCC.apb1pcenr().modify(|w| w.set_i2c1en(false));
            (self.i2c, self.scl, self.sda)
        }
    }

    /// Clock, reset and route I2C1.
    pub(super) fn power_on(remap: u8) {
        critical_section::with(|_| {
            let rcc = pac::RCC;
            rcc.apb2pcenr().modify(|w| w.set_afioen(true));
            rcc.apb1pcenr().modify(|w| w.set_i2c1en(true));
            rcc.apb1prstr().modify(|w| w.set_i2c1rst(true));
            rcc.apb1prstr().modify(|w| w.set_i2c1rst(false));
            pac::AFIO.pcfr1().modify(|w| w.set_i2c1_rm(remap));
        });
    }

    pub(super) fn attach(scl: u8, sda: u8) {
        // X035 has no open-drain output mode; the I2C alternate function
        // drives the pads open-drain itself (as in WCH's examples).
        crate::pad::configure(scl, crate::pad::AF_PUSH_PULL);
        crate::pad::configure(sda, crate::pad::AF_PUSH_PULL);
    }

    /// Reset the controller and enable it as an idle master at `hz`.
    pub(super) fn init_controller(hz: u32) {
        let r = pac::I2C1;
        let clock = clock();
        let (ccr, fast) = timing(clock, hz).unwrap();
        r.ctlr1().write(|w| w.set_swrst(true));
        r.ctlr1().write(|w| w.set_swrst(false));
        r.ctlr2().write(|w| w.set_freq((clock / 1_000_000) as u8));
        r.ckcfgr().write(|w| {
            w.set_f_s(fast);
            w.set_ccr(ccr);
        });
        r.ctlr1().write(|w| w.set_pe(true));
    }

    /// After an error: NACK whatever is in flight, release the bus, reset
    /// the controller and clock a stuck target free.
    pub(super) fn abort(hz: u32, scl: u8, sda: u8) {
        let r = pac::I2C1;
        if r.star2().read().msl() {
            r.ctlr1().modify(|w| {
                w.set_ack(false);
                w.set_stop(true);
            });
            let _ = wait_stop();
        }
        init_controller(hz);
        // A target still holding SDA low would block every later START.
        if !level(sda) {
            recover(scl, sda);
            init_controller(hz);
        }
    }

    /// Free a target left holding SDA low: up to nine SCL pulses, then a
    /// STOP, driven as emulated open-drain GPIO, then reattach the pads.
    fn recover(scl: u8, sda: u8) {
        let release = |p: u8| {
            crate::pad::pull_up(p, true);
            crate::pad::configure(p, crate::pad::INPUT_PULL);
        };
        let low = |p: u8| {
            crate::pad::pull_up(p, false);
            crate::pad::configure(p, crate::pad::OUTPUT_PUSH_PULL);
        };
        // About a 100 kHz half period at 48 MHz.
        let half = || {
            for _ in 0..240 {
                core::hint::spin_loop();
            }
        };
        release(sda);
        release(scl);
        half();
        for _ in 0..9 {
            if level(sda) {
                break;
            }
            low(scl);
            half();
            release(scl);
            half();
        }
        low(sda);
        half();
        release(scl);
        half();
        release(sda);
        half();
        attach(scl, sda);
    }

    /// Pad input level; valid in alternate-function mode too.
    pub(super) fn level(p: u8) -> bool {
        pac::GPIO(usize::from(p / 32)).indr().read().0 & 1 << (p % 32) != 0
    }

    /// Polling budget per phase. A status poll took about 1.3 us at 48 MHz on a
    /// ch32-pico, so this is roughly 25 ms: far beyond a byte at 10 kHz.
    const BUDGET: u32 = 20_000;

    pub(super) fn flags() -> Result<Star1, Error> {
        let r = pac::I2C1;
        let s = r.star1().read();
        if s.af() {
            r.star1().modify(|w| w.set_af(false));
            return Err(Error::DataNack);
        }
        if s.arlo() {
            r.star1().modify(|w| w.set_arlo(false));
            return Err(Error::Arbitration);
        }
        if s.ovr() {
            r.star1().modify(|w| w.set_ovr(false));
            return Err(Error::Overrun);
        }
        // WCH and ST errata: BERR can be reported spuriously; clear and ignore it.
        if s.berr() {
            r.star1().modify(|w| w.set_berr(false));
        }
        Ok(s)
    }

    fn wait(mut ready: impl FnMut(Star1) -> bool) -> Result<(), Error> {
        for _ in 0..BUDGET {
            if ready(flags()?) {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    fn stop() {
        pac::I2C1.ctlr1().modify(|w| w.set_stop(true));
    }

    /// Wait for the hardware to finish a requested STOP before another START.
    pub(super) fn wait_stop() -> Result<(), Error> {
        for _ in 0..BUDGET {
            if !pac::I2C1.ctlr1().read().stop() {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    /// Before a first START: the previous STOP has gone out and the bus is
    /// idle. Without pull-ups (or with a target holding SDA) the lines read
    /// low and the controller reports BUSY; START would never be generated.
    pub(super) fn ready() -> Result<(), Error> {
        wait_stop()?;
        for _ in 0..BUDGET {
            if !pac::I2C1.star2().read().busy() {
                return Ok(());
            }
        }
        Err(Error::Bus)
    }

    /// (Repeated) START and address phase. ADDR is left set so a reader can
    /// program ACK/STOP before releasing it. `armed` means a previous read
    /// already requested this START together with its final NACK.
    fn address(address: u8, read: bool, repeated: bool, armed: bool) -> Result<(), Error> {
        let r = pac::I2C1;
        if armed {
            // START was requested with the previous read's NACK. Wait until the
            // hardware has generated and cleared it before any CTLR1 write, so
            // a read-modify-write cannot queue a second START.
            wait(|s| s.sb())?;
            r.ctlr1().modify(|w| w.set_ack(read));
        } else {
            if !repeated {
                ready()?;
            }
            r.ctlr1().modify(|w| {
                w.set_start(true);
                w.set_ack(read);
            });
            wait(|s| s.sb())?;
        }
        if !r.star2().read().msl() {
            return Err(Error::Arbitration);
        }
        r.datar()
            .write(|w| w.set_datar(address << 1 | u8::from(read)));
        wait(|s| s.addr()).map_err(|e| match e {
            Error::DataNack => Error::AddressNack,
            other => other,
        })
    }

    fn start(address_: u8, read: bool, repeated: bool, armed: bool) -> Result<(), Error> {
        address(address_, read, repeated, armed)?;
        // Reading STAR2 after STAR1 clears ADDR.
        let _ = pac::I2C1.star2().read();
        Ok(())
    }

    /// Program the end of a read frame: NACK, then STOP or repeated START.
    pub(super) fn finish_frame(ending: End) {
        if ending == End::Ack {
            return;
        }
        pac::I2C1.ctlr1().modify(|w| {
            w.set_ack(false);
            if ending == End::Stop {
                w.set_stop(true);
            } else {
                w.set_start(true);
            }
        });
    }

    fn read_frame(
        address_: u8,
        buffer: &mut [u8],
        restart: bool,
        repeated: bool,
        armed: bool,
        ending: End,
    ) -> Result<(), Error> {
        let r = pac::I2C1;
        let n = buffer.len();
        if restart {
            address(address_, true, repeated, armed)?;
        }
        // A single byte is clocked as soon as ADDR is released (or the previous
        // merged byte was read), so its NACK and STOP/START go out together.
        if n == 1 {
            critical_section::with(|_| {
                if restart {
                    let _ = r.star2().read();
                }
                finish_frame(ending);
            });
        } else if restart {
            let _ = r.star2().read();
        }
        for (i, byte) in buffer.iter_mut().enumerate() {
            if i + 2 == n {
                // Reading byte N-1 starts byte N, which takes the NACK. Keep the
                // wait, read and NACK together so no interrupt delays them past
                // byte N; this masks interrupts for at most one byte time.
                critical_section::with(|_| {
                    wait(|s| s.rx_ne())?;
                    *byte = r.datar().read().datar();
                    finish_frame(ending);
                    Ok::<_, Error>(())
                })?;
            } else {
                wait(|s| s.rx_ne())?;
                *byte = r.datar().read().datar();
            }
        }
        Ok(())
    }

    impl ErrorType for I2c {
        type Error = Error;
    }
    impl embedded_hal::i2c::I2c<SevenBitAddress> for I2c {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Error> {
            if operations.is_empty() {
                return self.probe(address);
            }
            if operations.iter().all(|op| len(op) == 0) {
                // embedded-hal allows an all-empty transaction; treat it as a probe.
                return self.probe(address);
            }
            self.segment(address, operations, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_avoid_usb_and_swd() {
        assert_eq!(route(10, 11), Some(0));
        assert_eq!(route(13, 14), Some(1));
        assert_eq!(route(11, 10), None);
        assert_eq!(route(80, 81), None);
        assert_eq!(route(83, 82), None);
    }

    #[test]
    fn target_addresses_exclude_reserved_blocks() {
        assert!(!target_address(0x07) && target_address(0x08));
        assert!(target_address(0x77) && !target_address(0x78));
        assert!(!target_address(0x80));
    }

    #[test]
    fn timing_covers_standard_and_fast_mode() {
        assert_eq!(timing(48_000_000, 100_000), Some((240, false)));
        assert_eq!(timing(48_000_000, 400_000), Some((40, true)));
        assert_eq!(timing(48_000_000, 10_000), Some((2400, false)));
        assert_eq!(timing(48_000_000, 9_999), None);
        assert_eq!(timing(48_000_000, 400_001), None);
    }
}
