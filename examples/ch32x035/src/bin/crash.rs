//! Crash reporting and crash-loop recovery, driven from a USB terminal.
//!
//! `p` panics, `t` executes an illegal instruction. Each crash resets the chip,
//! and the next boot prints one `PANIC`/`TRAP` line once a terminal connects.
//! `l` arms two further crashes during early startup, before USB starts: the
//! third consecutive unreported crash enters the ROM bootloader.
//!
//! `h` starts a 1 s watchdog and hangs with interrupts masked, which no USB
//! request can interrupt; the watchdog reset is reported as a crash. `H` also
//! arms two more early hangs, so three consecutive watchdog resets end in ROM.
#![no_std]
#![no_main]
use core::mem::MaybeUninit;
use weird_hal::{
    chip::gpio::{Level, Output},
    crash,
    embedded_io_async::{Read, Write},
    time::Timer,
    watchdog,
};
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const ARMED: u32 = 0x4c4f_4f50; // "LOOP"
const HANG: u32 = 0x4841_4e47; // "HANG"
/// Survives reset, not power loss: [magic, remaining early crashes].
#[unsafe(link_section = ".uninit.crash_example")]
static mut EARLY: MaybeUninit<[u32; 2]> = MaybeUninit::uninit();

fn early() -> [u32; 2] {
    // Plain words; the magic guards against power-on contents.
    unsafe { (&raw const EARLY).cast::<[u32; 2]>().read_volatile() }
}
fn set_early(value: [u32; 2]) {
    unsafe { (&raw mut EARLY).cast::<[u32; 2]>().write_volatile(value) }
}

/// Start the watchdog, then spin with interrupts masked until it resets us.
fn hang() -> ! {
    if let Some(Ok(_dog)) = watchdog::Instance::take().map(|w| w.start(1000)) {
        critical_section::with(|_| {
            loop {
                core::hint::spin_loop();
            }
        })
    }
    illegal_instruction()
}

fn illegal_instruction() -> ! {
    // `unimp` traps with mcause 2 on every RISC-V core.
    unsafe { core::arch::asm!("unimp", options(noreturn)) }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let [magic, remaining] = early();
    if magic == ARMED || magic == HANG {
        if remaining == 0 {
            set_early([0, 0]);
        } else {
            set_early([magic, remaining - 1]);
            if magic == HANG {
                hang();
            }
            illegal_instruction();
        }
    }
    let _motor1 = Output::new(board::pin!(p, motor1), Level::Low, Default::default());
    let _motor2 = Output::new(board::pin!(p, motor2), Level::Low, Default::default());
    let _motor3 = Output::new(board::pin!(p, motor3), Level::Low, Default::default());
    let _motor4 = Output::new(board::pin!(p, motor4), Level::Low, Default::default());
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    // Hosts can discard input that arrives while a port is opening.
    while !console.connected() {
        Timer::after_millis(10).await;
    }
    Timer::after_millis(200).await;
    if let Some(report) = crash::take_report() {
        let _ = console.write_all(report.as_bytes()).await;
    }
    let mut input = [0; 16];
    loop {
        let Ok(n) = console.read(&mut input).await else {
            continue;
        };
        for &command in &input[..n] {
            match command {
                b'p' => panic!("requested panic"),
                b't' => illegal_instruction(),
                b'l' => {
                    set_early([ARMED, 2]);
                    illegal_instruction();
                }
                b'h' => hang(),
                b'H' => {
                    set_early([HANG, 2]);
                    hang();
                }
                _ => {
                    let _ = console
                        .write_all(b"crash example: p, t, l, h or H\r\n")
                        .await;
                }
            }
        }
    }
}
