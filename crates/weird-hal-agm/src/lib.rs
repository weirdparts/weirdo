//! Bare-metal startup, the FPGA fabric and UART0 for AGM AG32 parts.
//!
//! Programs run from the 128 KiB internal SRAM through a debugger. The fabric
//! image a project describes is loaded by its generated `board::init()`; see
//! [`fabric`]. The `ag32vf303kcu6` feature selects the qualified QFN-32 part.

#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![doc = include_str!("../README.md")]

#[cfg(target_arch = "riscv32")]
use core::arch::global_asm;

// The only supported AG32 part in this backend.
#[cfg(not(feature = "ag32vf303kcu6"))]
compile_error!("select the exact AG32 part feature `ag32vf303kcu6`");

#[cfg(feature = "embassy-time-driver")]
mod asynch;
pub mod can;
mod capture;
pub mod countdown;
pub mod crc;
mod debug;
pub mod dma;
pub mod fabric;
pub mod fcb;
pub mod flash;
pub mod i2c;
pub mod irq;
pub mod iwdg;
pub mod mac;
pub mod port;
pub mod rtc;
pub mod spi;
pub mod system;
#[cfg(feature = "embassy-time-driver")]
mod time_driver;
pub mod timer;
pub mod uart;
pub mod usb;
pub mod watchdog;

/// Volatile execution proof area, also read by the host loader.
pub const DIAGNOSTIC: *mut u32 = 0x2000_1000u32 as *mut u32;
/// Fabric staging begins here when one is supplied by the host.
pub const FABRIC_STAGE: usize = 0x2000_2000;
/// Top of the 128 KiB internal SRAM.
pub const SRAM_TOP: usize = 0x2002_0000;
/// Device ID register read by the upstream open toolchain.
pub const DEVICE_ID: *const u32 = 0x0300_0100u32 as *const u32;

/// The processor peripherals that need no pins. Peripherals that reach pins
/// come from the board's fabric.
pub struct Peripherals {
    /// WATCHDOG0.
    pub watchdog: watchdog::Watchdog,
    /// CRC0.
    pub crc: crc::Crc,
    /// The real-time clock.
    pub rtc: rtc::Rtc,
    /// The independent watchdog.
    pub iwdg: iwdg::Iwdg,
    /// DMAC0.
    pub dma: dma::Dma,
    /// The internal flash.
    pub flash: flash::Flash,
    /// TIMER0's first counter.
    pub countdown0: countdown::Countdown<0>,
    /// TIMER0's second counter.
    pub countdown1: countdown::Countdown<1>,
    /// TIMER1's first counter.
    #[cfg(not(feature = "embassy-time-driver"))]
    pub countdown2: countdown::Countdown<2>,
    /// TIMER1's second counter.
    #[cfg(not(feature = "embassy-time-driver"))]
    pub countdown3: countdown::Countdown<3>,
}

impl Peripherals {
    const fn new() -> Self {
        Self {
            watchdog: watchdog::Watchdog::new(),
            crc: crc::Crc::new(),
            rtc: rtc::Rtc::new(),
            iwdg: iwdg::Iwdg::new(),
            dma: dma::Dma::new(),
            flash: flash::Flash::new(),
            countdown0: countdown::Countdown::new(),
            countdown1: countdown::Countdown::new(),
            #[cfg(not(feature = "embassy-time-driver"))]
            countdown2: countdown::Countdown::new(),
            #[cfg(not(feature = "embassy-time-driver"))]
            countdown3: countdown::Countdown::new(),
        }
    }
}

#[inline(always)]
#[cfg(target_arch = "riscv32")]
fn pc() -> u32 {
    let value;
    // SAFETY: no memory is accessed; this records the current instruction address.
    unsafe {
        core::arch::asm!("auipc {value}, 0", value = out(reg) value, options(nomem, nostack))
    };
    value
}

#[inline(always)]
#[cfg(target_arch = "riscv32")]
fn misa() -> u32 {
    let value;
    // SAFETY: `misa` is a read-only machine CSR.
    unsafe {
        core::arch::asm!("csrr {value}, misa", value = out(reg) value, options(nomem, nostack))
    };
    value
}

/// Initialize the core-owned diagnostic mailbox.
///
/// This is not a general peripheral initializer. It proves that reset entry,
/// `.data` copy, `.bss` clearing, Rust relocation and machine-mode execution
/// completed. A host loader reads the four words after resume.
#[cfg(target_arch = "riscv32")]
pub fn init() -> Peripherals {
    // SAFETY: SRAM is the only writable memory in this runtime; the host reserves
    // this 16-byte mailbox and validates that image segments stay below it.
    unsafe {
        DIAGNOSTIC.add(0).write_volatile(0x4147_3332); // "AG32"
        DIAGNOSTIC.add(1).write_volatile(DEVICE_ID.read_volatile());
        DIAGNOSTIC.add(2).write_volatile(misa());
        DIAGNOSTIC.add(3).write_volatile(pc());
    }
    Peripherals::new()
}

/// Host-side stand-in so board configuration can compile and test.
#[cfg(not(target_arch = "riscv32"))]
pub fn init() -> Peripherals {
    Peripherals::new()
}

/// Last machine trap: `mcause`, `mepc`, `mtval`. Inspect while halted.
#[cfg(target_arch = "riscv32")]
#[unsafe(no_mangle)]
pub static mut LAST_TRAP: [u32; 3] = [0; 3];

#[cfg(target_arch = "riscv32")]
#[unsafe(no_mangle)]
extern "C" fn ag32_trap(cause: u32, pc: u32, value: u32) {
    // An interrupt from the fabric or a peripheral returns to the program;
    // anything else is fatal.
    if fabric::dispatch(cause) || irq::dispatch(cause) {
        return;
    }
    // SAFETY: a fatal machine trap has stopped normal execution. No references
    // to Rust data are created; only three diagnostic words are written.
    unsafe {
        core::ptr::write_volatile(&raw mut LAST_TRAP, [cause, pc, value]);
    }
    loop {
        core::hint::spin_loop();
    }
}

#[cfg(target_arch = "riscv32")]
global_asm!(include_str!("startup.S"));
