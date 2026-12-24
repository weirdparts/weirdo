//! Processor peripheral interrupts, through the PLIC.
//!
//! The processor's own peripherals (UARTs, timers, SPI, I2C, CAN, DMA and
//! the rest) share the machine external interrupt. Each has a numbered
//! source; the trap claims the source, runs its handler and completes it.
//! The peripheral must also be told to raise its interrupt, and the handler
//! must clear the cause or the source interrupts again at once.

#[cfg(all(not(browser), target_has_atomic = "ptr"))]
pub(crate) use core::sync::atomic::AtomicUsize;
#[cfg(not(browser))]
use core::sync::atomic::Ordering;
#[cfg(all(not(browser), not(target_has_atomic = "ptr")))]
pub(crate) use portable_atomic::AtomicUsize;

const PLIC: usize = 0x0c00_0000;
const ENABLE: usize = PLIC + 0x2000;
const THRESHOLD: *mut u32 = (PLIC + 0x20_0000) as *mut u32;
#[cfg(not(browser))]
const CLAIM: *mut u32 = (PLIC + 0x20_0004) as *mut u32;
const SOURCES: usize = 45;
const EXTERNAL: u32 = 11;

/// RTC.
pub const RTC: u8 = 2;
/// WATCHDOG0.
pub const WATCHDOG0: u8 = 4;
/// SPI0.
pub const SPI0: u8 = 5;
/// SPI1.
pub const SPI1: u8 = 6;
/// GPIO port 0; ports 1 to 9 follow.
pub const GPIO0: u8 = 7;
/// TIMER0.
pub const TIMER0: u8 = 17;
/// TIMER1.
pub const TIMER1: u8 = 18;
/// GPTIMER0; GPTIMER1 to 4 follow.
pub const GPTIMER0: u8 = 19;
/// UART0; UART1 to 4 follow.
pub const UART0: u8 = 24;
/// CAN0.
pub const CAN0: u8 = 29;
/// I2C0.
pub const I2C0: u8 = 30;
/// I2C1.
pub const I2C1: u8 = 31;
/// DMAC0, any channel.
pub const DMAC0: u8 = 32;
/// DMAC0 transfer complete.
pub const DMAC0_DONE: u8 = 33;
/// DMAC0 error.
pub const DMAC0_ERROR: u8 = 34;
/// USB0.
pub const USB0: u8 = 35;
/// External interrupt line 0, from an `extint` core; lines 1 to 7 follow.
/// Level-sensitive: the source is raised for as long as its line is high, so
/// a handler must disable it or wait for the pin to fall. Loading the fabric
/// leaves each line pending once, so enabling it calls the handler once.
pub const EXT_INT0: u8 = 37;

// The browser IDE compiles the drivers with the application. The trap and its
// handlers are in the runtime that comes with it.
#[cfg(not(browser))]
static HANDLERS: [AtomicUsize; SOURCES] = [const { AtomicUsize::new(0) }; SOURCES];

fn set_handler(source: usize, handler: fn()) {
    #[cfg(not(browser))]
    HANDLERS[source].store(handler as usize, Ordering::Release);
    #[cfg(browser)]
    crate::set_handler(source, handler);
}

/// One processor peripheral interrupt source, 1 to 44.
pub struct Interrupt {
    source: u8,
}

impl Interrupt {
    /// # Safety
    /// No other handle for `source` may exist.
    pub const unsafe fn new(source: u8) -> Self {
        Self { source }
    }

    /// Call `handler` from the trap whenever the source is raised, and enable
    /// it. The handler runs with interrupts off and must be short.
    pub fn enable(&mut self, handler: fn()) {
        let source = usize::from(self.source) % SOURCES;
        set_handler(source, handler);
        // SAFETY: this source's priority and enable bit, owned through this
        // handle; the threshold is left at zero, which passes every priority.
        unsafe {
            core::ptr::write_volatile((PLIC + 4 * source) as *mut u32, 1);
            let word = (ENABLE + 4 * (source / 32)) as *mut u32;
            critical(|| {
                core::ptr::write_volatile(word, core::ptr::read_volatile(word) | 1 << (source % 32))
            });
            core::ptr::write_volatile(THRESHOLD, 0);
        }
        #[cfg(target_arch = "riscv32")]
        // SAFETY: the external interrupt enable and the global machine
        // enable; the trap entry and a handler are in place.
        unsafe {
            core::arch::asm!(
                "csrs mie, {mask}",
                "csrsi mstatus, 8",
                mask = in(reg) 1u32 << EXTERNAL,
                options(nomem, nostack)
            );
        }
    }

    /// Stop the source from interrupting.
    pub fn disable(&mut self) {
        mask(u32::from(self.source));
    }
}

pub(crate) fn critical<T>(f: impl FnOnce() -> T) -> T {
    #[cfg(target_arch = "riscv32")]
    {
        let status: u32;
        // SAFETY: clears and restores the global machine interrupt enable.
        unsafe {
            core::arch::asm!("csrrci {s}, mstatus, 8", s = out(reg) status, options(nostack));
        }
        let result = f();
        if status & 8 != 0 {
            // SAFETY: as above.
            unsafe { core::arch::asm!("csrsi mstatus, 8", options(nostack)) };
        }
        result
    }
    #[cfg(not(target_arch = "riscv32"))]
    f()
}

fn mask(source: u32) {
    let source = source as usize % SOURCES;
    let word = (ENABLE + 4 * (source / 32)) as *mut u32;
    // SAFETY: clears one PLIC enable bit.
    critical(|| unsafe {
        core::ptr::write_volatile(word, core::ptr::read_volatile(word) & !(1 << (source % 32)))
    });
}

/// Run the handlers of every claimed source. Returns false for any other cause.
#[cfg(not(browser))]
#[cfg_attr(not(target_arch = "riscv32"), allow(dead_code))]
pub(crate) fn dispatch(cause: u32) -> bool {
    if cause != 0x8000_0000 | EXTERNAL {
        return false;
    }
    loop {
        // SAFETY: claiming returns the highest pending source and holds it
        // until completed.
        let source = unsafe { core::ptr::read_volatile(CLAIM) };
        if source == 0 {
            return true;
        }
        match HANDLERS
            .get(source as usize)
            .map_or(0, |h| h.load(Ordering::Acquire))
        {
            // A source with no handler would interrupt forever.
            0 => mask(source),
            // SAFETY: only `Interrupt::enable` stores here, and it stores a `fn()`.
            handler => unsafe { core::mem::transmute::<usize, fn()>(handler)() },
        }
        // SAFETY: completes the claimed source.
        unsafe { core::ptr::write_volatile(CLAIM, source) };
    }
}
