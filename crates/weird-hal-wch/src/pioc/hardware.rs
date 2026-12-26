//! Register-level PIOC ownership, loading, mailbox and interrupt waits.
use super::{
    Command, Error, Program, Registers, Reply, Route, SRAM_ADDRESS, Shared, SharedValue, ToHost,
    ToPioc, budget, route, sfr,
};
use crate::pac;
use ch32_hal::{
    Peri,
    gpio::{AnyPin, Pin as _},
    interrupt::typelevel::{Interrupt, PIOC},
};
use core::{cell::Cell, future::poll_fn, task::Poll};
use critical_section::Mutex;
use embassy_sync::waitqueue::AtomicWaker;

static TAKEN: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));
static WAKER: AtomicWaker = AtomicWaker::new();

unsafe extern "C" {
    // QingKe link.x: the top of the stack, which is the end of linker RAM.
    static _stack_start: u8;
}

const SYS_CFG_CLOCK: u8 = 1 << sfr::sys::MST_CLK_GATE;
const SYS_CFG_RESET: u8 = 1 << sfr::sys::MST_RESET;
const INT_REQ: u8 = 1 << sfr::sys::INT_REQ;
const SW_MR: u8 = 1 << sfr::sys::DATA_SW_MR;
const MW_SR: u8 = 1 << sfr::sys::DATA_MW_SR;

pub(super) fn regs() -> pac::pioc::Pioc {
    pac::PIOC
}
pub(super) fn sys_cfg() -> u8 {
    regs().sys_cfg().read().0
}
fn pad(pin: &Peri<'static, AnyPin>) -> u8 {
    pin.port() * 32 + pin.pin()
}
/// Turn on the pull-ups of these pins, two bits. Their pads become inputs, which
/// the PIOC can still read. The others go back to the PIOC.
pub(super) fn pull_up(pins: u8) {
    let remapped = pac::AFIO.pcfr1().read().pioc_rm();
    let io0 = if remapped { super::PC7 } else { super::PC18 };
    for (n, pad, enable) in [
        (0, io0, sfr::sys::MST_IO_EN0),
        (1, super::PC19, sfr::sys::MST_IO_EN1),
    ] {
        if sys_cfg() & 1 << enable == 0 {
            continue;
        }
        if pins & 1 << n != 0 {
            crate::pad::pull_up(pad, true);
            crate::pad::configure(pad, crate::pad::INPUT_PULL);
        } else {
            crate::pad::configure(pad, crate::pad::AF_PUSH_PULL);
        }
    }
}
/// Wait about 10 us while the program starts, then turn on the pull-ups that it
/// asks for. The PIOC has no pull-ups of its own on this chip.
pub(super) fn started() {
    for _ in 0..100 {
        sys_cfg();
    }
    let dir = regs().port_dir().read().0;
    pull_up(dir >> sfr::dir::PU0 & !dir & 3);
}
pub(super) fn sram() -> *mut u16 {
    SRAM_ADDRESS as *mut u16
}

/// Whether a [`Pioc`] exists.
#[cfg(feature = "usb")]
pub(super) fn is_taken() -> bool {
    critical_section::with(|cs| TAKEN.borrow(cs).get())
}

/// Whether the linked image leaves the PIOC SRAM alone.
pub fn sram_reserved() -> bool {
    (&raw const _stack_start) as usize <= SRAM_ADDRESS
}

/// The PIOC interrupt: wake waiters and mask until the next wait.
#[ch32_hal::interrupt]
fn PIOC() {
    PIOC::disable();
    WAKER.wake();
}

/// Owner of the PIOC and its pins.
pub struct Pioc {
    io0: Option<Peri<'static, AnyPin>>,
    io1: Option<Peri<'static, AnyPin>>,
    route: Route,
    swd: u32,
    running: bool,
    /// The program has not answered the last call.
    called: bool,
}

impl Registers for Pioc {
    fn read_register(&mut self, index: usize) -> u8 {
        regs().data_reg(index).read()
    }
    fn write_register(&mut self, index: usize, value: u8) {
        regs().data_reg(index).write_value(value);
    }
}

impl Pioc {
    /// Take the PIOC with IO0 (PC18 or PC7) and/or IO1 (PC19). The PIOC is
    /// reset and stopped; the pins go to the PIOC. Using PC18 or PC19
    /// disables SWD until the `Pioc` is dropped. Ownership returns on error.
    #[allow(clippy::type_complexity, clippy::result_large_err)]
    pub fn new(
        io0: Option<Peri<'static, AnyPin>>,
        io1: Option<Peri<'static, AnyPin>>,
    ) -> Result<
        Self,
        (
            Error,
            Option<Peri<'static, AnyPin>>,
            Option<Peri<'static, AnyPin>>,
        ),
    > {
        let lqfp48 = cfg!(feature = "ch32x035c8t6");
        let checked = route(io0.as_ref().map(pad), io1.as_ref().map(pad), lqfp48).and_then(|r| {
            if !sram_reserved() {
                Err(Error::SramNotReserved)
            } else if ch32_hal::rcc::clocks().hclk.0 != 48_000_000 {
                Err(Error::Clock)
            } else {
                Ok(r)
            }
        });
        let route = match checked {
            Ok(r) => r,
            Err(e) => return Err((e, io0, io1)),
        };
        if critical_section::with(|cs| TAKEN.borrow(cs).replace(true)) {
            return Err((Error::Busy, io0, io1));
        }
        let rcc = pac::RCC;
        rcc.apb2pcenr().modify(|w| {
            w.set_afioen(true);
            w.set_iopcen(true);
        });
        rcc.ahbrstr().modify(|w| w.set_piocrst(true));
        rcc.ahbrstr().modify(|w| w.set_piocrst(false));
        let mut swd = 0;
        critical_section::with(|_| {
            pac::AFIO.pcfr1().modify(|w| {
                swd = w.0 >> 24 & 7;
                w.set_pioc_rm(route.remap);
                if route.swd {
                    // SWJ_CFG = 0b100: SDI disabled, as WCH's GPIO_Remap_SWJ_Disable.
                    w.0 = w.0 & !(7 << 24) | 4 << 24;
                }
            })
        });
        regs()
            .sys_cfg()
            .write_value(pac::pioc::regs::SysCfg(SYS_CFG_RESET));
        for pin in [&io0, &io1].into_iter().flatten() {
            crate::pad::configure(pad(pin), crate::pad::AF_PUSH_PULL);
        }
        PIOC::disable();
        PIOC::unpend();
        Ok(Self {
            io0,
            io1,
            route,
            swd,
            running: false,
            called: false,
        })
    }

    /// The pin route in use.
    pub fn route(&self) -> Route {
        self.route
    }

    /// Release the PIOC and return its pins as floating inputs, restoring SWD.
    pub fn free(mut self) -> (Option<Peri<'static, AnyPin>>, Option<Peri<'static, AnyPin>>) {
        self.reset();
        for pin in [&self.io0, &self.io1].into_iter().flatten() {
            crate::pad::configure(pad(pin), crate::pad::INPUT_FLOATING);
        }
        (self.io0.take(), self.io1.take())
    }

    fn write_cfg(&mut self, bits: u8) {
        let keep = sys_cfg() & 1 << sfr::sys::MST_CFG_B4;
        regs().sys_cfg().write_value(pac::pioc::regs::SysCfg(
            bits | keep | self.route.io_enable(),
        ));
        self.running = bits & SYS_CFG_CLOCK != 0;
    }

    /// Hold the PIOC in reset with its clock stopped; the SRAM belongs to the host.
    pub fn reset(&mut self) {
        self.write_cfg(SYS_CFG_RESET);
        pull_up(0);
        self.called = false;
    }

    /// Stop the clock; the program pauses where it is and the SRAM belongs to the host.
    pub fn stop(&mut self) {
        self.write_cfg(0);
    }

    /// Run (from address 1 after [`reset`](Self::reset) or [`load`](Self::load),
    /// otherwise from where [`stop`](Self::stop) paused it). Waits about 10 us
    /// while a `#[program]` writes the initial value of its statics, then turns
    /// on the pull-up of each input whose `SB_PORT_PU*` bit is set.
    pub fn start(&mut self) {
        self.write_cfg(SYS_CFG_CLOCK);
        started();
    }

    /// The clock is running.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Reset the PIOC, copy `program` into its SRAM and verify it. Call
    /// [`start`](Self::start) to run it.
    pub fn load(&mut self, program: &Program<'_>) -> Result<(), Error> {
        self.reset();
        self.write_sram(0, program.code)?;
        for (i, &word) in program.code.iter().enumerate() {
            // SAFETY: inside the 4 KiB SRAM the linker leaves to the PIOC
            // (checked in `new`), which the host owns while the clock is stopped.
            if unsafe { sram().add(i).read_volatile() } != word {
                return Err(Error::Verify(i as u16));
            }
        }
        Ok(())
    }

    /// [`load`](Self::load) then [`start`](Self::start).
    pub fn run(&mut self, program: &Program<'_>) -> Result<(), Error> {
        self.load(program)?;
        self.start();
        Ok(())
    }

    /// Write SRAM words (program or data the program reads with `RDCODE`).
    pub fn write_sram(&mut self, word: usize, data: &[u16]) -> Result<(), Error> {
        if self.running {
            return Err(Error::Running);
        }
        if word
            .checked_add(data.len())
            .is_none_or(|end| end > super::PROGRAM_WORDS)
        {
            return Err(Error::TooLarge);
        }
        for (i, &w) in data.iter().enumerate() {
            // SAFETY: bounds checked above; see `load`.
            unsafe { sram().add(word + i).write_volatile(w) }
        }
        Ok(())
    }

    /// Write SRAM bytes at a byte offset; word `n` holds bytes `2n` (low) and `2n + 1`.
    pub fn write_sram_bytes(&mut self, offset: usize, data: &[u8]) -> Result<(), Error> {
        if self.running {
            return Err(Error::Running);
        }
        if offset
            .checked_add(data.len())
            .is_none_or(|end| end > super::SRAM_BYTES)
        {
            return Err(Error::TooLarge);
        }
        let base = SRAM_ADDRESS as *mut u8;
        for (i, &b) in data.iter().enumerate() {
            // SAFETY: bounds checked above; see `load`.
            unsafe { base.add(offset + i).write_volatile(b) }
        }
        Ok(())
    }

    /// Read SRAM words while stopped.
    pub fn read_sram(&self, word: usize, data: &mut [u16]) -> Result<(), Error> {
        if self.running {
            return Err(Error::Running);
        }
        if word
            .checked_add(data.len())
            .is_none_or(|end| end > super::PROGRAM_WORDS)
        {
            return Err(Error::TooLarge);
        }
        for (i, w) in data.iter_mut().enumerate() {
            // SAFETY: bounds checked above; see `load`.
            *w = unsafe { sram().add(word + i).read_volatile() };
        }
        Ok(())
    }

    // ----- shared registers --------------------------------------------

    /// Write shared data registers `SFR_DATA_REG{index}..`. The PIOC must be
    /// running (out of reset) for writes to take effect.
    pub fn write_data(&mut self, index: usize, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate().take(32usize.saturating_sub(index)) {
            regs().data_reg(index + i).write_value(b);
        }
    }
    /// Read shared data registers.
    pub fn read_data(&self, index: usize, bytes: &mut [u8]) {
        for (i, b) in bytes
            .iter_mut()
            .enumerate()
            .take(32usize.saturating_sub(index))
        {
            *b = regs().data_reg(index + i).read();
        }
    }
    /// Read a `#[program]` variable from the shared registers. Multi-byte
    /// values are read a byte at a time and can tear while the PIOC writes.
    pub fn get<T: SharedValue>(&self, var: Shared<T>) -> T {
        let mut bytes = [0u8; sfr::DATA_REGS];
        self.read_data(var.index(), &mut bytes[..T::BYTES]);
        T::from_bytes(&bytes[..T::BYTES])
    }
    /// Write a `#[program]` variable. The PIOC must be running.
    pub fn set<T: SharedValue>(&mut self, var: Shared<T>, value: T) {
        let mut bytes = [0u8; sfr::DATA_REGS];
        value.to_bytes(&mut bytes);
        self.write_data(var.index(), &bytes[..T::BYTES]);
    }
    /// `SFR_DATA_EXCH`.
    pub fn exchange(&self) -> u8 {
        regs().data_exch().read()
    }
    /// Set `SFR_DATA_EXCH`.
    pub fn set_exchange(&mut self, value: u8) {
        regs().data_exch().write_value(value);
    }
    /// `SFR_PORT_IO` as the host sees it: pin levels, outputs and compare bits.
    pub fn port_io(&self) -> u8 {
        regs().port_io().read().0
    }
    /// The PIOC general bits X and Y (`SB_GP_BIT_X`/`Y`, kept across PIOC resets).
    pub fn general_bits(&self) -> (bool, bool) {
        let t = regs().tmr0_ctrl().read().0;
        (t & 0x10 != 0, t & 0x20 != 0)
    }
    /// Set the host-defined `SB_MST_CFG_B4` bit the program can read.
    pub fn set_config_bit(&mut self, on: bool) {
        let mut v = sys_cfg() & 0x1f;
        v = if on { v | 0x10 } else { v & !0x10 };
        regs().sys_cfg().write_value(pac::pioc::regs::SysCfg(v));
    }

    // ----- mailbox -------------------------------------------------------

    /// The PIOC has not yet read the last byte sent.
    pub fn send_pending(&self) -> bool {
        sys_cfg() & MW_SR != 0
    }
    /// A reply is waiting in `SFR_CTRL_RD`.
    pub fn reply_pending(&self) -> bool {
        sys_cfg() & SW_MR != 0
    }
    /// `SB_INT_REQ` is set.
    pub fn interrupt_pending(&self) -> bool {
        sys_cfg() & INT_REQ != 0
    }
    /// Send a byte to `SFR_CTRL_WR` unless the previous one is unread.
    pub fn try_send(&mut self, byte: u8) -> Result<(), u8> {
        if self.send_pending() {
            return Err(byte);
        }
        regs().ctrl_wr().write_value(byte);
        Ok(())
    }
    /// Take the reply in `SFR_CTRL_RD`; the read clears `SB_DATA_SW_MR`.
    /// The host never writes `SFR_CTRL_RD`: the program drops `SB_INT_REQ`
    /// itself once it sees the read, as in WCH's examples.
    pub fn try_receive(&mut self) -> Option<u8> {
        if !self.reply_pending() {
            return None;
        }
        Some(regs().ctrl_rd().read())
    }
    /// Discard replies the caller never collected, e.g. after a cancelled
    /// transaction, so the program is not left waiting for a read.
    pub fn drain(&mut self) -> usize {
        let mut n = 0;
        while self.try_receive().is_some() {
            n += 1;
        }
        n
    }

    /// Send, spinning until the PIOC reads the previous byte.
    pub fn blocking_send(&mut self, byte: u8) {
        while self.try_send(byte).is_err() {
            core::hint::spin_loop();
        }
    }
    /// Spin until a reply arrives.
    pub fn blocking_receive(&mut self) -> u8 {
        loop {
            if let Some(b) = self.try_receive() {
                return b;
            }
            core::hint::spin_loop();
        }
    }
    /// Send `command` and wait at most about `clocks` PIOC clocks for the
    /// reply. On timeout the loaded program restarts from address 1.
    /// Unread replies from earlier commands are discarded first.
    pub fn blocking_transact(&mut self, command: u8, clocks: u64) -> Result<u8, Error> {
        let mut spins = budget(clocks);
        self.drain();
        while self.try_send(command).is_err() {
            // A program waiting for us to read cannot take the command.
            self.drain();
            spins = spins.checked_sub(1).ok_or_else(|| self.timed_out())?;
        }
        loop {
            if let Some(b) = self.try_receive() {
                return Ok(b);
            }
            spins = spins.checked_sub(1).ok_or_else(|| self.timed_out())?;
        }
    }
    /// Call a `#[command]` of the program and wait at most about `clocks`
    /// PIOC clocks for it. On timeout the loaded program restarts from
    /// address 1.
    pub fn blocking_call<R: Reply>(
        &mut self,
        command: Command<R>,
        clocks: u64,
    ) -> Result<R, Error> {
        let mut spins = budget(clocks);
        // An async call that was dropped may still use its arguments.
        while self.called && self.try_receive().is_none() {
            spins = spins.checked_sub(1).ok_or_else(|| self.timed_out())?;
        }
        self.called = false;
        command.write_arguments(self);
        let byte = self.blocking_transact(command.number(), clocks)?;
        Ok(command.read_reply(byte, self))
    }
    fn timed_out(&mut self) -> Error {
        self.reset();
        self.start();
        Error::Timeout
    }

    /// Wait for `SB_INT_REQ` (the PIOC interrupt).
    pub async fn wait_interrupt(&mut self) {
        wait(|| sys_cfg() & INT_REQ != 0).await
    }
    /// Wait for a reply and take it. The program must raise `SB_INT_REQ`
    /// with each reply, or this waits forever, and should drop it once the
    /// host has read (while it stays set, the interrupt keeps re-firing).
    pub async fn receive(&mut self) -> u8 {
        wait(|| sys_cfg() & SW_MR != 0).await;
        self.try_receive().unwrap_or(0)
    }
    /// Send a byte, yielding while the previous one is unread. The PIOC
    /// raises no interrupt when it reads, so this polls cooperatively.
    pub async fn send(&mut self, byte: u8) {
        poll_fn(|cx| {
            if self.try_send(byte).is_ok() {
                Poll::Ready(())
            } else {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        })
        .await
    }
    /// Send `command` and await the reply; earlier unread replies are discarded.
    pub async fn transact(&mut self, command: u8) -> u8 {
        self.drain();
        self.send(command).await;
        self.receive().await
    }
    /// Call a `#[command]` of the program, and wait until it returns. If the
    /// future is dropped, the program still finishes the command, and the
    /// next call waits for that.
    pub async fn call<R: Reply>(&mut self, command: Command<R>) -> R {
        if self.called {
            self.receive().await;
            self.called = false;
        }
        self.drain();
        command.write_arguments(self);
        self.send(command.number()).await;
        self.called = true;
        let byte = self.receive().await;
        self.called = false;
        command.read_reply(byte, self)
    }

    // ----- queues --------------------------------------------------------

    /// Give the program a byte, unless the queue is full.
    pub fn try_push<const N: usize>(&mut self, queue: ToPioc<N>, byte: u8) -> bool {
        queue.push(self, byte)
    }
    /// Give the program bytes, and yield while the queue is full. The PIOC
    /// raises no interrupt when it takes one, so this polls cooperatively.
    pub async fn push<const N: usize>(&mut self, queue: ToPioc<N>, bytes: &[u8]) {
        let mut left = bytes.iter();
        let mut next = left.next();
        poll_fn(|cx| {
            while let Some(&byte) = next {
                if !queue.push(self, byte) {
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
                next = left.next();
            }
            Poll::Ready(())
        })
        .await
    }
    /// Take a byte from the program, if one waits.
    pub fn try_pop<const N: usize>(&mut self, queue: ToHost<N>) -> Option<u8> {
        queue.pop(self)
    }
    /// Take the next byte from the program. Polls cooperatively.
    pub async fn pop<const N: usize>(&mut self, queue: ToHost<N>) -> u8 {
        poll_fn(|cx| match queue.pop(self) {
            Some(byte) => Poll::Ready(byte),
            None => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        })
        .await
    }
}

async fn wait(ready: impl Fn() -> bool) {
    poll_fn(|cx| {
        if ready() {
            return Poll::Ready(());
        }
        WAKER.register(cx.waker());
        // SAFETY: the handler above only masks the line and wakes.
        unsafe { PIOC::enable() };
        if ready() {
            PIOC::disable();
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
}

impl Drop for Pioc {
    fn drop(&mut self) {
        PIOC::disable();
        regs()
            .sys_cfg()
            .write_value(pac::pioc::regs::SysCfg(SYS_CFG_RESET));
        for pin in [&self.io0, &self.io1].into_iter().flatten() {
            crate::pad::configure(pad(pin), crate::pad::INPUT_FLOATING);
        }
        let swd = self.swd;
        critical_section::with(|cs| {
            pac::AFIO.pcfr1().modify(|w| {
                w.set_pioc_rm(false);
                w.0 = w.0 & !(7 << 24) | swd << 24;
            });
            TAKEN.borrow(cs).set(false);
        });
    }
}
