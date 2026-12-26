//! The debugger of [`weird_link::debug`] on this chip. The IDE stops and steps
//! the program and reads its memory over the program's own USB serial port.
//!
//! A debug build is a normal build with some linker symbols, see
//! `weird_board_config::ch32::tool_symbols`. Other builds hold none of this
//! module.
//!
//! The processor has four triggers that stop it before an instruction. Three
//! belong to the IDE and one steps. None can stop it before a store.

use crate::{tools, usb};
use core::ptr::{addr_of_mut, with_exposed_provenance};
use qingke::riscv::asm::delay;
use weird_link::debug::{Breakpoint, Debugger, Frame, Machine, Panic, Reason, halt, stop};

const TRIGGERS: usize = 4;

// In sections of their own, so that builds without the debugger drop them.
#[unsafe(link_section = ".data.weird_debugger")]
static mut DEBUGGER: Debugger<{ TRIGGERS - 1 }> = Debugger::new();
#[unsafe(link_section = ".data.weird_debugger_panic")]
static mut PANIC: Panic = Panic {
    file: [0; 2],
    line: 0,
};

weird_link::debug_entry!(trap);
core::arch::global_asm!(
    r#"
    .irp name, ready, panic, request
    .section .text.weird_debug_\name, "ax", @progbits
    .globl weird_debug_\name
    .type weird_debug_\name, @function
weird_debug_\name:
    .endr

    .section .text.weird_debug_ready
    tail {ready}
    .section .text.weird_debug_panic
    tail {panic}
    .section .text.weird_debug_request
    tail {request}
    .text
"#,
    ready = sym ready,
    panic = sym panic,
    request = sym request,
);

unsafe extern "C" {
    /// Records a crash and resets, see [`crate::crash`].
    fn ExceptionHandler() -> !;
}

struct Chip;

macro_rules! csr {
    ($name:literal, $value:expr) => {
        // SAFETY: a trigger register, which only the debugger uses.
        unsafe {
            core::arch::asm!(concat!("csrw ", $name, ", {0}"), in(reg) $value, options(nomem, nostack))
        }
    };
}

/// Whether there is something at `address`. Faults on this chip can come late,
/// so the debugger must not try.
fn exists(address: u32) -> bool {
    matches!(
        address,
        // Flash, also at its other address, and the ROM with the option bytes.
        0..0xf800 | 0x0800_0000..0x0800_f800 | 0x1fff_0000..0x1fff_8000
    ) || changes(address)
}

/// Whether a store to `address` does something: RAM and registers.
fn changes(address: u32) -> bool {
    matches!(
        address,
        0x2000_0000..0x2000_5000 | 0x4000_0000..0x4002_8000 | 0xe000_e000..0xe000_f100
    )
}

impl Machine for Chip {
    const WATCHES: bool = false;

    fn trigger(&mut self, index: usize, at: Breakpoint) {
        // An address match in machine mode that raises a breakpoint exception.
        const EXECUTE: u32 = 0x2000_0044;
        // The number of a trigger that does not exist selects another one.
        if index >= TRIGGERS {
            return;
        }
        csr!("0x7a0", index);
        csr!("0x7a1", 0);
        if let Breakpoint::Code(address) = at {
            csr!("0x7a2", address);
            csr!("0x7a1", EXECUTE);
        }
    }
    fn read(&mut self, address: u32) -> Option<u32> {
        // SAFETY: an aligned word that exists.
        exists(address)
            .then(|| unsafe { with_exposed_provenance::<u32>(address as usize).read_volatile() })
    }
    fn write(&mut self, address: u32, value: u32) -> bool {
        let possible = changes(address);
        if possible {
            // SAFETY: as above. The IDE asked for it.
            unsafe {
                core::ptr::with_exposed_provenance_mut::<u32>(address as usize)
                    .write_volatile(value)
            };
        }
        possible
    }
    fn serve(&mut self) -> bool {
        crate::watchdog::keep();
        usb::serve()
    }
}

/// Interrupts whose handlers have not returned.
fn interrupts() -> u32 {
    let active = with_exposed_provenance::<u32>(0xe000_e300);
    // SAFETY: the interrupt controller's active bits. The lowest are exceptions.
    unsafe {
        (active.read_volatile() & !0xfff).count_ones() + active.add(1).read_volatile().count_ones()
    }
}

fn attached() -> bool {
    // SAFETY: the USB interrupt changes this.
    unsafe { addr_of_mut!(DEBUGGER.attached).read_volatile() }
}

fn breakpoint() {
    // SAFETY: stops in `trap`, which steps over the instruction.
    unsafe { core::arch::asm!("ebreak") };
}

/// Called by the USB driver when the port can be used. Gives the IDE the time
/// to set breakpoints before the program starts.
extern "C" fn ready() {
    // About 2 seconds, and a minute with a computer. Its user may have to
    // choose the port first.
    const TICK: u32 = 2_400_000;
    let mut left = 40u32;
    let mut configured = false;
    while left > 0 && !attached() {
        delay(TICK);
        if !configured && usb::configured() {
            configured = true;
            left = 1200;
        }
        left -= 1;
    }
    if attached() {
        breakpoint();
    }
}

/// The program panicked. Let the IDE see where.
extern "C" fn panic(at: &core::panic::Location<'_>) {
    if attached() && usb::ready() {
        // SAFETY: a panic ends the program, so this runs once. `trap` reads it.
        unsafe {
            PANIC = Panic {
                file: [at.file().as_ptr() as u32, at.file().len() as u32],
                line: at.line(),
            };
        }
        breakpoint();
    }
}

/// The host sent `packet`. Returns whether it was for a tool.
unsafe extern "C" fn request(packet: *const u8, length: usize) -> bool {
    let next = crate::linked!("__debug_request", tools::Request);
    // SAFETY: the USB driver's packet. It calls with interrupts off, from its
    // handler or from `halt`, which holds no reference to the debugger.
    unsafe {
        tools::answer(packet, length, b'D', next, |body, out| {
            let debugger = &mut *addr_of_mut!(DEBUGGER);
            let answered = debugger.answer(&mut Chip, body, out);
            if debugger.pause
                && let depth @ 1.. = interrupts()
            {
                // Stop where the USB driver's interrupt returns to.
                debugger.depth = depth - 1;
                debugger.pause_at(&mut Chip, qingke::riscv::register::mepc::read() as u32);
            }
            answered
        })
    }
}

extern "C" fn trap(frame: &mut Frame, cause: u32, value: u32) {
    let debugger = addr_of_mut!(DEBUGGER);
    let ready = usb::ready();
    // An `ebreak` has no address.
    let trigger = cause == 3 && value != 0;
    // SAFETY: one hart in an exception, so no interrupts. `halt` can run code
    // that uses the debugger, so references end before it starts.
    unsafe {
        if !ready && !trigger {
            ExceptionHandler();
        }
        let d = &mut *debugger;
        d.depth = interrupts();
        if cause != 3 {
            d.detail = [cause, value];
            return halt(debugger, &mut Chip, frame, Reason::Fault);
        }
        let panic = addr_of_mut!(PANIC);
        if !trigger && (*panic).line != 0 {
            d.detail = [panic as u32, 0];
            return halt(debugger, &mut Chip, frame, Reason::Panic);
        }
        // Code with interrupts off runs to its end, except in a handler.
        let busy = !ready || frame.status & 1 << 7 == 0 && d.depth == 0;
        if d.pause && trigger && !busy {
            return halt(debugger, &mut Chip, frame, Reason::Pause);
        }
        stop(debugger, &mut Chip, frame, busy);
    }
}
