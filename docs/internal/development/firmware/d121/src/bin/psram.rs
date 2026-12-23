#![no_std]
#![no_main]
//! SRAM-only PSRAM diagnostic. No heap, panel configuration, or flash writes.

use core::fmt::Write;
use weird_hal::{chip, embedded_io::Write as IoWrite};
use weird_hal_d121_diagnostics::board;

struct Console(board::Console);
impl core::fmt::Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.0
            .write_all(text.as_bytes())
            .map_err(|_| core::fmt::Error)
    }
}
fn register(address: usize) -> u32 {
    // SAFETY: called only with documented read-only diagnostic MMIO locations.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

#[weird_hal::entry]
fn main() -> ! {
    let mut peripherals = board::init().unwrap();
    let mut log = Console(
        board::console(
            peripherals.console,
            &mut peripherals.pins,
            board::CONSOLE_BAUD,
        )
        .unwrap()
        .unwrap(),
    );
    writeln!(
        log,
        "\r\nweird-hal D121BAV PSRAM diagnostic; code/stack in SRAM\r"
    )
    .unwrap();
    for address in [
        0x18020020, 0x18020060, 0x18020080, 0x1802045c, 0x18020800, 0x18000020, 0x18000024,
        0x2ffff028, 0x2ffff030, 0x2ffff034,
    ] {
        writeln!(log, "REG {address:08x} {:08x}\r", register(address)).unwrap();
    }
    let mhcr: u32;
    // SAFETY: machine-mode E907 diagnostic CSR read.
    unsafe {
        core::arch::asm!("csrr {0}, 0x7c1", out(reg) mhcr, options(nostack));
    }
    writeln!(log, "MHCR {mhcr:08x}\r").unwrap();
    log.0.flush().unwrap();
    let started = chip::timer::now();
    let result = board::psram(peripherals.psram, |event| {
        writeln!(log, "PSRAM {event:?}\r").unwrap();
    });
    match result {
        Ok(mut memory) => {
            if let Err(error) = memory.test_and_clear(|event| {
                writeln!(log, "PSRAM {event:?}\r").unwrap();
            }) {
                writeln!(log, "PSRAM FAIL {error:?}\r").unwrap();
                loop {
                    core::hint::spin_loop();
                }
            }
            writeln!(
                log,
                "PSRAM PASS bytes={} hz={} elapsed_ms={}\r",
                memory.capacity(),
                memory.clock_hz(),
                (chip::timer::now() - started) / 4000
            )
            .unwrap();
            framebuffer_test(&mut memory, &mut log);
            loop {
                chip::timer::delay_us(1_000_000);
                writeln!(log, "PSRAM ready; SRAM console alive\r").unwrap();
            }
        }
        Err(error) => {
            writeln!(log, "PSRAM FAIL {error:?}\r").unwrap();
            for offset in [0, 4, 8, 0xc, 0x10, 0x14, 0x24, 0x28, 0x2c] {
                // Only inspect XSPI registers if its register bus is enabled.
                if register(0x1802045c) & 0x3000 == 0x3000 {
                    writeln!(
                        log,
                        "XSPI {offset:03x} {:08x}\r",
                        register(0x10300000 + offset)
                    )
                    .unwrap();
                }
            }
            loop {
                core::hint::spin_loop();
            }
        }
    }
}

fn framebuffer_test(memory: &mut chip::psram::Psram, log: &mut Console) {
    use weird_hal::{
        embedded_graphics_core::{
            draw_target::DrawTarget,
            geometry::{Point, Size},
            pixelcolor::{Rgb565, RgbColor},
            primitives::Rectangle,
        },
        framebuffer::{Rgb565Framebuffer, Rgb565Layout},
    };
    let layout = Rgb565Layout::new(480, 272, 480).unwrap();
    let (first, rest) = memory.words_mut().split_at_mut(layout.required_words());
    let (second, _) = rest.split_at_mut(layout.required_words());
    for (index, words) in [first, second].into_iter().enumerate() {
        let mut frame = Rgb565Framebuffer::new(layout, words).unwrap();
        frame.clear(Rgb565::BLACK).unwrap();
        for (band, color) in [Rgb565::RED, Rgb565::GREEN, Rgb565::BLUE]
            .into_iter()
            .enumerate()
        {
            frame
                .fill_solid(
                    &Rectangle::new(Point::new(band as i32 * 160, 0), Size::new(160, 272)),
                    color,
                )
                .unwrap();
        }
        let expected = [0xf800u16, 0x07e0, 0x001f];
        for y in 0..272 {
            for (x, word) in frame.row(y).unwrap().iter().enumerate() {
                // SAFETY: initialized uncached memory, exclusively borrowed;
                // volatile read forces the physical readback diagnostic.
                let actual = unsafe { core::ptr::read_volatile(word) };
                if actual != expected[x / 160] {
                    writeln!(
                        log,
                        "FRAMEBUFFER FAIL frame={index} x={x} y={y} actual={actual:04x}\r"
                    )
                    .unwrap();
                    return;
                }
            }
        }
    }
    writeln!(
        log,
        "FRAMEBUFFER PASS two 480x272 RGB565 buffers; panel not enabled\r"
    )
    .unwrap();
}
