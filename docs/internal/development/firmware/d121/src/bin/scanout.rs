#![no_std]
#![no_main]
//! SRAM-only DE/RGB test. Physical output requires `panel-diagnostic`.

use core::fmt::Write;
use weird_hal::{chip, embedded_io::Write as IoWrite};
use weird_hal_d121_diagnostics::{board, halt};

struct Console(board::Console);
impl core::fmt::Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.0
            .write_all(text.as_bytes())
            .map_err(|_| core::fmt::Error)
    }
}

fn dump_display(log: &mut Console) {
    for address in [0x1802_0880usize, 0x1802_08c0] {
        // SAFETY: CMU is always accessible after chip initialization.
        let clock = unsafe { core::ptr::read_volatile(address as *const u32) };
        if clock & 0x3100 != 0x3100 {
            return; // Do not read a gated or reset display controller.
        }
    }
    // Read-only diagnostics for a failed bring-up. These are aligned, documented
    // DE/RGB registers; neither controller is reclaimed after failure.
    for address in [
        0x18a0_0008usize,
        0x18a0_01d0,
        0x18a0_01d8,
        0x18a0_0194,
        0x1880_0000,
    ] {
        // SAFETY: documented MMIO, no FIFO or read-to-clear side effects.
        let value = unsafe { core::ptr::read_volatile(address as *const u32) };
        writeln!(log, "REG {address:08x}={value:08x}\r").unwrap();
    }
}

#[weird_hal::entry]
fn main() -> ! {
    use chip::display::Scanout;
    #[cfg(not(feature = "panel-diagnostic"))]
    use chip::display::{ClockPhase, Output, Timing};
    #[cfg(feature = "panel-diagnostic")]
    use weird_hal::embedded_hal::digital::OutputPin;
    let mut p = board::init().unwrap();
    let mut log = Console(
        board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
            .unwrap()
            .unwrap(),
    );
    #[cfg(not(feature = "panel-diagnostic"))]
    writeln!(
        log,
        "\r\nweird-hal internal scanout diagnostic; panel pins untouched\r"
    )
    .unwrap();
    #[cfg(feature = "panel-diagnostic")]
    writeln!(log, "\r\nweird-hal Q343 physical panel diagnostic\r").unwrap();
    #[cfg(feature = "panel-diagnostic")]
    let panel = board::display::take(&mut p.pins).unwrap();
    #[cfg(feature = "panel-diagnostic")]
    let mut backlight = panel.backlight;
    let memory = match board::psram(p.psram, |_| {}) {
        Ok(m) => m,
        Err(e) => {
            #[cfg(not(feature = "panel-diagnostic"))]
            writeln!(log, "PSRAM FAIL {e:?}\r").unwrap();
            #[cfg(feature = "panel-diagnostic")]
            {
                let _ = e;
                writeln!(log, "PSRAM FAIL; run the dedicated memory diagnostic\r").unwrap();
            }
            halt();
        }
    };
    writeln!(log, "PSRAM PASS\r").unwrap();
    #[cfg(feature = "panel-diagnostic")]
    const WIDTH: usize = board::display::TIMING.width as usize;
    #[cfg(feature = "panel-diagnostic")]
    const HEIGHT: usize = board::display::TIMING.height as usize;
    #[cfg(feature = "panel-diagnostic")]
    const STRIDE: usize = board::display::TIMING.stride_words as usize;
    #[cfg(not(feature = "panel-diagnostic"))]
    const WIDTH: usize = 480;
    #[cfg(not(feature = "panel-diagnostic"))]
    const HEIGHT: usize = 272;
    #[cfg(not(feature = "panel-diagnostic"))]
    const STRIDE: usize = 480;
    #[cfg(not(feature = "panel-diagnostic"))]
    const WORDS: usize = STRIDE * HEIGHT;

    #[cfg(not(feature = "panel-diagnostic"))]
    let (mut front, remainder) = memory
        .into_region()
        .split_at_words(WORDS)
        .unwrap_or_else(|_| halt());
    #[cfg(not(feature = "panel-diagnostic"))]
    let (mut back, mut app_memory) = remainder.split_at_words(WORDS).unwrap_or_else(|_| halt());
    #[cfg(feature = "panel-diagnostic")]
    let (mut front, mut back, mut app_memory) = board::display_memory(memory);
    front.words_mut().fill(0xf800);
    back.words_mut().fill(0x001f);
    // Synthetic internal timing only. This is NOT a verified Q343 panel profile.
    #[cfg(not(feature = "panel-diagnostic"))]
    let timing = Timing {
        width: 480,
        height: 272,
        stride_words: 480,
        pixel_clock_hz: 9_000_000,
        hfront: 8,
        hback: 43,
        hsync: 4,
        vfront: 8,
        vback: 12,
        vsync: 4,
        hsync_high: false,
        vsync_high: false,
    };
    #[cfg(not(feature = "panel-diagnostic"))]
    let configuration = (timing, Output::Internal, ClockPhase::Degrees0);
    #[cfg(feature = "panel-diagnostic")]
    let configuration = (
        board::display::TIMING,
        panel.rgb,
        board::display::CLOCK_PHASE,
    );
    let mut display = match Scanout::new(
        p.display,
        [front, back],
        configuration.0,
        configuration.1,
        configuration.2,
    ) {
        Ok(d) => d,
        Err(e) => {
            writeln!(log, "SCANOUT INIT FAIL {e:?}\r").unwrap();
            dump_display(&mut log);
            halt();
        }
    };
    #[cfg(feature = "panel-diagnostic")]
    {
        chip::timer::delay_us(60_000);
        backlight.set_high().unwrap();
    }
    let mut crcs = [Some(display.frame_crc()), None];
    for frame in 0..12 {
        let color = if frame % 2 == 0 { 0x001f } else { 0xf800 };
        let index = if frame % 2 == 0 { 1 } else { 0 };
        // Exercise the standard graphics adapter over the writable region.
        {
            use weird_hal::{
                embedded_graphics_core::{draw_target::DrawTarget, pixelcolor::Rgb565},
                framebuffer::{Rgb565Framebuffer, Rgb565Layout},
            };
            let layout = Rgb565Layout::new(WIDTH as u32, HEIGHT as u32, STRIDE).unwrap();
            let mut surface =
                Rgb565Framebuffer::new(layout, display.back_buffer_mut().unwrap()).unwrap();
            surface
                .clear(if color == 0x001f {
                    Rgb565::new(0, 0, 31)
                } else {
                    Rgb565::new(31, 0, 0)
                })
                .unwrap();
        }
        // The rest of PSRAM stays available while DMA reads the front buffer.
        app_memory.words_mut()[0] = frame;
        display.queue_present().unwrap();
        assert!(display.back_buffer_mut().is_none());
        loop {
            match display.poll_present() {
                Ok(true) => break,
                Ok(false) => chip::timer::delay_us(500),
                Err(e) => {
                    writeln!(log, "SCANOUT FLIP FAIL {e:?}\r").unwrap();
                    dump_display(&mut log);
                    halt();
                }
            }
        }
        let crc = display.frame_crc();
        writeln!(log, "FLIP {frame} color={color:04x} crc={crc:08x}\r").unwrap();
        if crcs[index].is_some_and(|expected| expected != crc) || crcs[1 - index] == Some(crc) {
            writeln!(log, "SCANOUT CRC FAIL\r").unwrap();
            dump_display(&mut log);
            halt();
        }
        crcs[index] = Some(crc);
        assert_eq!(app_memory.words_mut()[0], frame);
        #[cfg(feature = "panel-diagnostic")]
        chip::timer::delay_us(500_000);
    }
    #[cfg(not(feature = "panel-diagnostic"))]
    writeln!(log, "INTERNAL SCANOUT PASS; physical panel not enabled\r").unwrap();
    #[cfg(feature = "panel-diagnostic")]
    {
        let pixels = display.back_buffer_mut().unwrap();
        let colors = [0xffff, 0xffe0, 0x07ff, 0x07e0, 0xf81f, 0xf800, 0x001f, 0];
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                pixels[y * STRIDE + x] = if x == 0 || x == WIDTH - 1 || y == 0 || y == HEIGHT - 1 {
                    0xffff
                } else {
                    colors[x * 8 / WIDTH]
                };
            }
        }
        display.queue_present().unwrap();
        while !display.poll_present().unwrap() {
            chip::timer::delay_us(500);
        }
        writeln!(
            log,
            "PANEL SCANOUT PASS; check eight color bars and white border\r"
        )
        .unwrap();
    }
    loop {
        chip::timer::delay_us(1_000_000);
    }
}
