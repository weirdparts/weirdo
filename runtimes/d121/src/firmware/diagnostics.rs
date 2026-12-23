//! Bounded fatal and opt-in trace output on the configured application UART.
//! Output stays disabled until board setup initializes that UART. The loader's
//! transport may be a different UART and is never borrowed by these diagnostics.
use core::{
    fmt::{self, Write},
    sync::atomic::{AtomicBool, Ordering},
};

const UART: usize = 0x1871_0000 + super::board::CONSOLE_UART * 0x1000;
static READY: AtomicBool = AtomicBool::new(false);

pub(super) fn enable() {
    READY.store(true, Ordering::Release);
}
struct EarlyConsole;

fn wait(mask: u32) -> fmt::Result {
    // Bounded polling also makes diagnostics safe to abandon if the inherited
    // console is unavailable. These diagnostics never change clocks or pinmux.
    for _ in 0..1_000_000 {
        // SAFETY: Configured D121 UART line-status register, read-only MMIO.
        if unsafe { core::ptr::read_volatile((UART + 0x14) as *const u32) } & mask != 0 {
            return Ok(());
        }
    }
    Err(fmt::Error)
}

impl Write for EarlyConsole {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            wait(0x20)?;
            // SAFETY: early startup or fatal handling has sole execution and
            // UART access. Board setup left DLAB clear and the selected UART in 8N1 mode.
            unsafe { core::ptr::write_volatile(UART as *mut u32, u32::from(byte)) };
        }
        Ok(())
    }
}

pub(super) fn message(args: fmt::Arguments<'_>) {
    if !READY.load(Ordering::Acquire) {
        return;
    }
    let _ = EarlyConsole.write_fmt(args);
    let _ = wait(0x40);
}

/// Opt-in development trace, removed from ordinary builds.
#[inline(always)]
pub(super) fn trace(args: fmt::Arguments<'_>) {
    #[cfg(weird_startup_trace)]
    message(args);
    #[cfg(not(weird_startup_trace))]
    let _ = args;
}

/// Private development snapshot called after foreign console borrows end.
#[cfg(weird_startup_trace)]
#[unsafe(no_mangle)]
extern "C" fn weird_startup_console_trace(
    polls: u32,
    received: u32,
    errors: u32,
    interrupts: u32,
    last_byte: u32,
    interrupt_char: i32,
) {
    message(format_args!(
        "CONSOLE polls={polls} rx={received} errors={errors} ctrl={interrupts} last={last_byte:02x} intr={interrupt_char}\r\n"
    ));
    message(format_args!("IER LCR MCR USR RFL HALT CMU: "));
    for address in [
        UART + 4,
        UART + 0x0c,
        UART + 0x10,
        UART + 0x7c,
        UART + 0x84,
        UART + 0xa4,
        0x1802_0840 + super::board::CONSOLE_UART * 4,
    ] {
        // SAFETY: read-only configuration/FIFO-count snapshot with no concurrent
        // UART owner executing. Excludes RX data and clear-on-read line status.
        let value = unsafe { core::ptr::read_volatile(address as *const u32) };
        message(format_args!("{value:08x} "));
    }
    message(format_args!("\r\n"));
}

// The internal application linker uses --wrap=d121_trap. Normal HAL startup
// and public firmware retain their usual handler. Maskable interrupts must
// reach that handler; only exceptions use the diagnostic terminal here.
#[unsafe(no_mangle)]
extern "C" fn __wrap_d121_trap(cause: u32, pc: u32, value: u32) {
    if cause & 0x8000_0000 != 0 {
        unsafe extern "C" {
            fn __real_d121_trap(cause: u32, pc: u32, value: u32);
        }
        // SAFETY: linker wrapping names the shared runtime's normal trap handler.
        unsafe {
            __real_d121_trap(cause, pc, value);
        }
        return;
    }
    message(format_args!(
        "PSRAM TRAP cause={cause:08x} pc={pc:08x} value={value:08x}\r\n"
    ));
    loop {
        core::hint::spin_loop();
    }
}
