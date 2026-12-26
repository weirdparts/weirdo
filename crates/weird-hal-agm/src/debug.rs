//! The debugger of [`weird_link::debug`] on this chip. The IDE stops and steps
//! the program and reads its memory over the program's own USB serial port.
//!
//! A debug build is a normal build with `weird_debug_entry` as the trap entry
//! and `weird_debug_ready` as the function to call when USB is up. Both are
//! linker symbols, so other builds hold none of this module.
//!
//! The processor has eight triggers that stop it before an instruction or a
//! store. Six belong to the IDE and two step.

use crate::{fabric, irq, usb};
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
use weird_link::debug::{Breakpoint, Debugger, Frame, Machine, Reason, halt, size, stop};

// In sections of their own, so that builds without the debugger drop them.
#[unsafe(link_section = ".data.weird_debugger")]
static mut DEBUGGER: Debugger<6> = Debugger::new();
/// The debugger accesses memory that may not exist, and it did not.
#[unsafe(link_section = ".data.weird_debugger_probe")]
static mut PROBE: (bool, bool) = (false, false);

weird_link::debug_entry!(trap);
core::arch::global_asm!(
    r#"
    .section .text.weird_debug_ready, "ax", @progbits
    .globl weird_debug_ready
    .type weird_debug_ready, @function
weird_debug_ready:
    tail {ready}
    .text
"#,
    ready = sym ready,
);

struct Chip;

macro_rules! csr {
    ($name:literal, $value:expr) => {
        // SAFETY: a trigger register, which only the debugger uses.
        unsafe {
            core::arch::asm!(concat!("csrw ", $name, ", {0}"), in(reg) $value, options(nomem, nostack))
        }
    };
}

impl Machine for Chip {
    const WATCHES: bool = true;

    fn trigger(&mut self, index: usize, at: Breakpoint) {
        // An address match in machine mode that raises a breakpoint
        // exception, for execution or for a store.
        const MATCH: u32 = 0x2000_0040;
        const WORD: u32 = 1 << 7;
        let (control, address) = match at {
            Breakpoint::None => (0, 0),
            Breakpoint::Code(address) => (MATCH | 4, address),
            // The lowest bits say which size of region to match.
            Breakpoint::Data(address) => (MATCH | WORD | 2, address & !3 | 1),
        };
        csr!("0x7a0", index);
        csr!("0x7a1", 0);
        csr!("0x7a2", address);
        csr!("0x7a1", control);
    }
    fn read(&mut self, address: u32) -> Option<u32> {
        probe(|| {
            // SAFETY: a fault in here skips the load.
            unsafe {
                let value: u32;
                core::arch::asm!("li {0}, 0", "lw {0}, 0({1})", out(reg) value, in(reg) address, options(nostack));
                value
            }
        })
    }
    fn write(&mut self, address: u32, value: u32) -> bool {
        probe(|| {
            // SAFETY: a fault in here skips the store. The IDE asked for it.
            unsafe {
                core::arch::asm!("sw {0}, 0({1})", in(reg) value, in(reg) address, options(nostack))
            }
        })
        .is_some()
    }
    fn serve(&mut self) -> bool {
        usb::service()
    }
}

fn probe<T>(access: impl FnOnce() -> T) -> Option<T> {
    // SAFETY: `trap` reads and sets these two flags when `access` faults.
    // They are never held in a reference across it.
    unsafe {
        let probing = addr_of_mut!(PROBE.0);
        let fault = addr_of_mut!(PROBE.1);
        fault.write_volatile(false);
        probing.write_volatile(true);
        let value = access();
        probing.write_volatile(false);
        (!fault.read_volatile()).then_some(value)
    }
}

fn cycles() -> u32 {
    let value;
    // SAFETY: reads the cycle counter.
    unsafe { core::arch::asm!("csrr {0}, mcycle", out(reg) value, options(nomem, nostack)) };
    value
}

/// Called by the USB driver when the port can be used. Gives the IDE the
/// time to set breakpoints before the program starts.
extern "C" fn ready() {
    usb::set_debugger(answer);
    // SAFETY: the interrupt handler changes this.
    let attached = || unsafe { addr_of_mut!(DEBUGGER.attached).read_volatile() };
    // At 20 MHz this is about 2 seconds, and a minute with a computer. Its
    // user may have to choose the port first.
    const TICK: u32 = 1_000_000;
    let mut left = 40u32;
    let mut configured = false;
    while left > 0 && !attached() {
        let start = cycles();
        while cycles().wrapping_sub(start) < TICK {}
        if !configured && usb::is_configured() {
            configured = true;
            left = 1200;
        }
        left -= 1;
    }
    if attached() {
        // SAFETY: stops in `trap`, which steps over the instruction.
        unsafe { core::arch::asm!("ebreak") };
    }
}

/// The USB driver got a packet that starts like one of ours.
unsafe fn answer(request: &[u8], reply: &mut [u8]) -> usize {
    weird_link::reply(request, reply, |body, out| {
        // SAFETY: called with interrupts off, by the driver's handler or by
        // `halt`, which hold no reference to the debugger meanwhile.
        unsafe { (*addr_of_mut!(DEBUGGER)).answer(&mut Chip, body, out) }
    })
}

extern "C" fn trap(frame: &mut Frame, cause: u32, value: u32) {
    let debugger = addr_of_mut!(DEBUGGER);
    // SAFETY: one hart with interrupts off. Handlers and `halt` can run
    // code that uses the debugger, so references end before they start.
    unsafe {
        if cause >> 31 != 0 {
            (*debugger).depth += 1;
            let known = fabric::dispatch(cause) || irq::dispatch(cause);
            let d = &mut *debugger;
            d.depth -= 1;
            if !known {
                d.detail = [cause, value];
                return halt(debugger, &mut Chip, frame, Reason::Fault);
            }
            if d.pause && !d.halted && d.depth == 0 {
                halt(debugger, &mut Chip, frame, Reason::Pause);
            }
            return;
        }
        if read_volatile(addr_of_mut!(PROBE.0)) {
            write_volatile(addr_of_mut!(PROBE.1), true);
            // `lw` and `sw` may be compressed.
            let half = (frame.pc as *const u16).read();
            frame.pc += size(half.into());
            return;
        }
        if cause != 3 {
            (*debugger).detail = [cause, value];
            return halt(debugger, &mut Chip, frame, Reason::Fault);
        }
        // The USB driver works with interrupts off, and the IDE needs it.
        // Such code runs to its end, except in an interrupt's handler.
        let busy = frame.status & 1 << 7 == 0 && (*debugger).depth == 0;
        stop(debugger, &mut Chip, frame, busy);
    }
}
