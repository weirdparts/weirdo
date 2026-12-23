---
title: "Display"
---

`chip::display::Scanout` is an experimental RGB565 driver for the D121 display
engine. The hardware scans two framebuffers in PSRAM continuously, and you draw
into the idle buffer. This guide assumes a [custom D121 board](/hal/board-files/#d121-wiring)
with panel timing, RGB pins and an active-high backlight configured in
`[display]`. One 480 × 272 panel has run on D121BAV. D121BBV has build coverage only.

## Show a frame

This Embassy program draws text and a moving square on that panel. It needs
the `embedded-graphics` feature on `weird-hal` and the `embedded-graphics`
crate. See [Graphics](/rust/graphics/#add-the-dependencies).

```rust
#![no_std]
#![no_main]

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}
use embedded_graphics::{
    mono_font::{MonoTextStyle, ascii::FONT_10X20},
    pixelcolor::Rgb565,
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle},
    text::Text,
};
use weird_hal as hal;
use hal::{
    chip::display::Scanout,
    embedded_hal::digital::OutputPin,
    framebuffer::{Rgb565Framebuffer, Rgb565Layout},
    time::{Delay, Timer},
};

#[embassy_executor::main(entry = "hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut p = board::init().unwrap();
    let panel = board::display::take(&mut p.pins).unwrap();
    let memory = board::psram(p.psram, |_| {}).unwrap();
    let (front, back, _rest) = board::display_memory(memory);
    let mut display = Scanout::new(
        p.display,
        [front, back],
        board::display::TIMING,
        panel.rgb,
        board::display::CLOCK_PHASE,
    )
    .unwrap();
    let mut backlight = panel.backlight;
    Timer::after_millis(60).await;
    backlight.set_high().unwrap();

    let t = board::display::TIMING;
    let layout = Rgb565Layout::new(t.width.into(), t.height.into(), t.stride_words.into()).unwrap();
    let style = MonoTextStyle::new(&FONT_10X20, Rgb565::WHITE);
    let mut x = 0;
    loop {
        let pixels = display.back_buffer_mut().unwrap();
        let mut frame = Rgb565Framebuffer::new(layout, pixels).unwrap();
        frame.clear(Rgb565::BLUE).unwrap();
        Text::new("Hello, D121", Point::new(20, 40), style)
            .draw(&mut frame)
            .unwrap();
        Rectangle::new(Point::new(x, 120), Size::new(40, 40))
            .into_styled(PrimitiveStyle::with_fill(Rgb565::YELLOW))
            .draw(&mut frame)
            .unwrap();
        display.queue_present().unwrap();
        display.wait_present(&mut Delay).await.unwrap();
        x = (x + 4) % 480;
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
```

This program fits the SRAM budget only with `opt-level = "z"`. See
[Memory budget](/rust/#memory-budget).

## How it fits together

Storage, drawing and presentation are separate steps.

1. Initialize PSRAM with `board::psram` and split off two framebuffer regions.
   `board::display_memory` does this for the board's panel. To do it by hand,
   call `into_region` and `Region::split_at_words`. See
   [PSRAM](/chips/d121/psram/).
2. Pass both regions to `Scanout::new`. The driver checks their capacity, a
   64-byte base alignment and a 64-byte row alignment. The panel shows the
   first region first. Both must already hold initialized RGB565 words. PSRAM
   initialization leaves them zeroed, which is black.
3. Draw through `back_buffer_mut()`. It returns `None` while a presentation is
   pending or after a fault. Wrap the slice in
   `weird_hal::framebuffer::Rgb565Framebuffer` to use `embedded-graphics`, or
   write raw pixels for another renderer.
4. Call `queue_present()` to submit the back buffer, then wait for it.

The application keeps whatever PSRAM is left over. You do not need an
allocator.

### Why regions instead of slices

Each region has a stable physical address and cannot be cloned. It lends CPU
access only through an exclusive borrow. Once the regions move into `Scanout`,
the application cannot keep a pointer to pixels the hardware is reading. A
borrowed framebuffer gives none of these DMA guarantees.

### Presentation

`queue_present` submits the back buffer and makes both regions unavailable to
the CPU. `poll_present` first waits for the hardware shadow-update bit to clear,
then for a fresh vertical blank. If the driver sees a vertical blank together
with the latch, it keeps the old front buffer for one more boundary before
releasing it. Device and CPU accesses use explicit memory fences. A blocking
program calls `poll_present()` until it returns `Ok(true)`. The physical panel
diagnostic works that way.

With the `async` feature, `wait_present(&mut delay).await` runs the same state
machine with a 1 ms async delay between polls. Embassy programs pass
`embassy_time::Delay`, also available as `weird_hal::time::Delay`. The driver
still polls. It does not use display interrupts. It needs a working time
driver, which the `embassy-time-driver` feature supplies on the D121.

If you cancel the wait, ownership and the pending flip stay in `Scanout`. Wait
or poll again to finish it. Submitting again while a flip is pending returns
`Error::Busy`.

### Failures and shutdown

An underflow (`Error::Underflow`) or a 500 ms timeout (`Error::Timeout`) faults
the driver, and both regions stay reserved. Later calls return `Error::Fault`.

Dropping the driver disables timing and RGB output. It does not return the
buffers, pins or peripheral token. Forgetting the driver with
`core::mem::forget` cannot hand live DMA memory to safe code either. The
driver gets no shutdown-and-reclaim API until hardware shutdown behavior has
been validated.

`frame_crc()` returns the hardware CRC of the most recently completed frame,
for diagnostics.

## Board configuration

The chip driver takes a `Timing` and a `ClockPhase`. `Timing` holds the
dimensions, stride, porch lengths, sync widths and polarities, and a pixel
clock that the PLL can produce exactly. `ClockPhase` is `Degrees0`,
`Degrees90`, `Degrees180` or `Degrees270`. The driver programs PLL_FRA2 in
integer mode, and only while that PLL's display consumers are disabled. It
leaves the CPU, UART and PSRAM PLLs alone. The current entry contract uses the
24 MHz oscillator and the 4 MHz core timer from the SRAM runtime.

Parallel output consumes the GPIO tokens for its route:

| Route | Pins |
| --- | --- |
| `Output::Rgb565High` | PD0 to PD15, then PD24 to PD27 |
| `Output::Rgb565Low` | PD8 to PD27 |
| `Output::Rgb888` | PD0 to PD27. The display engine converts the RGB565 input |
| `Output::Internal` | No pins. Scanout runs inside the controller only |

`Output::Internal` refuses to run when RGB pins are already muxed. Use it to
test the controller without inventing a board profile.

Configure reset, power, backlight and touch separately from scanout.
For a display configured in the board file, the generated module provides these resources.

- `board::display::take(&mut p.pins)` reserves the RGB and backlight pads and
  returns `PanelPins { rgb, backlight }`.
  `try_take` returns `None` without reserving anything when a pin is already
  taken.
- `board::display::TIMING` holds the panel timing and
  `board::display::CLOCK_PHASE` the configured clock phase.
- The backlight implements `OutputPin`. Match its polarity to your circuit.

Board definitions describe these values in the `[display]` table. See
[custom boards](/hal/board-files/).

## Design scope

These interfaces are specific to continuous scanout. SPI panels can keep using
existing command-mode panel drivers and small SRAM tiles. A shared
presentation API should come after real use on both kinds of hardware. Not
every board needs PSRAM or double buffering. See
[Graphics](/rust/graphics/#drawing-and-presentation).

## Status

On a D121BAV, internal scanout passed 12 alternating RGB565 flips with
repeatable hardware frame CRCs. One 480 × 272 configuration passed a physical
color-bar test, an Embassy animation with concurrent UART and timer tasks, and
cancellation of async presentation. Other output routes and boards remain
untested on hardware. Register programming follows the D12x manual and
Luban-Lite `77fbe30d`.

See the [controller diagnostics](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/firmware/d121/README.md).
