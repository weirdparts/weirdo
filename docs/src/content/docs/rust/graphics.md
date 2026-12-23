---
title: "Graphics"
---

`weird_hal::framebuffer` wraps memory you already own in a checked RGB565
view. With the `embedded-graphics` feature, that view implements the upstream
`DrawTarget` and `OriginDimensions` traits, so you can draw text, shapes and
images with the `embedded-graphics` crate. The HAL itself depends only on
`embedded-graphics-core`.

The framebuffer needs no chip selection, allocator or executor. It works the
same on the D121, in host tests and in the desktop simulator.

## Add the dependencies

In a `weirdo init` project, add the drawing library:

```sh
weirdo add embedded-graphics@0.8 --no-default-features
```

Then enable the HAL's `embedded-graphics` feature next to the features already
in `Cargo.toml`:

```toml
[dependencies]
weird-hal = { path = "vendor/weird-hal", default-features = false, features = ["embassy-time-driver", "embedded-graphics"] }
embedded-graphics = { version = "0.8", default-features = false }
```

## Draw into a buffer

```rust
use embedded_graphics::{
    pixelcolor::Rgb565,
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle},
};
use weird_hal::framebuffer::{Rgb565Framebuffer, Rgb565Layout};

// A small local buffer for illustration. A full 480 x 272 frame needs 255 KiB,
// which does not fit in the D121's SRAM; use PSRAM for that.
let mut pixels = [0u16; 32 * 16];
let layout = Rgb565Layout::new(32, 16, 32).unwrap();
let mut frame = Rgb565Framebuffer::new(layout, &mut pixels).unwrap();
frame.clear(Rgb565::BLACK).unwrap();
Rectangle::new(Point::new(2, 2), Size::new(12, 8))
    .into_styled(PrimitiveStyle::with_fill(Rgb565::GREEN))
    .draw(&mut frame)
    .unwrap();
```

`Rgb565Layout::new(width, height, stride)` checks the dimensions.
`Rgb565Framebuffer::new(layout, words)` checks that the slice is large enough.
Drawing returns `Infallible` errors, so `unwrap` never panics on a valid view.

## Draw on a custom D121 display

On the D121 the display driver owns two framebuffers in PSRAM and lends you the
one it is not showing. Wrap that slice in a framebuffer, draw, then present:

```rust
let pixels = display.back_buffer_mut().unwrap();
let mut frame = Rgb565Framebuffer::new(layout, pixels).unwrap();
frame.clear(Rgb565::BLUE).unwrap();
display.queue_present().unwrap();
display.wait_present(&mut Delay).await.unwrap();
```

The [Display](/chips/d121/display/#show-a-frame) page has the complete program,
including PSRAM setup and the backlight.

## How drawing behaves

- The constructor does not clear the memory you supply.
- `clear`, `draw_iter`, `fill_solid` and `fill_contiguous` change only visible
  pixels. Row padding is never written.
- The framebuffer clips drawing outside the frame. A clipped
  `fill_contiguous` keeps the original rectangle's color order, including when
  the top or left edge is off screen.
- A color iterator that runs out early leaves the remaining pixels unchanged.

## Storage contract

- Width and height are nonzero and fit signed 32-bit drawing coordinates.
- Stride is counted in `u16` words and is at least the visible width. Every
  row, including the last, reserves the full stride. Size calculations reject
  overflow.
- Each word holds R5G6B5 in bits 15 to 0, in native byte order. Red is in
  bits 15 to 11, green in 10 to 5 and blue in 4 to 0. A driver that sends
  big-endian SPI bytes must do its own conversion.
- `row` and `row_mut` return visible pixels without padding. `words` and
  `words_mut` include padding but not any surplus storage beyond the layout.
- The exclusive borrow stops other safe CPU code from touching the pixels. It
  does not prove that a display or DMA engine can reach the memory, and it
  says nothing about cache-line alignment, physical addresses or coherency.

RGB565 is the only format for now. Other formats can get their own checked
storage and adapters when a backend needs them. To plug in another renderer,
use the raw row access. It works without the graphics feature.

## Drawing and presentation

`DrawTarget` is synchronous. It draws into CPU memory and does not promise that
the pixels have reached a panel. Submission, cache synchronization, transfer
completion and vsync belong to the display driver.

For continuous scanout, the driver owns a fixed pool of buffers. It lends a
writable view only of a buffer the hardware is not reading. Submitting returns
the buffer to the driver. An async wait observes completion. Dropping that
wait does not release or expose a buffer that is still in use. The current
front buffer stays with the device until a replacement takes effect or
scanout stops. The D121 [`Scanout`](/chips/d121/display/) driver works this
way.

An SPI panel transfer can return its source buffer when the transfer completes.
Reuse existing panel drivers such as `mipidsi` where they fit. Command-mode
panels should not be forced into continuous scanout semantics. Boards that can
use small SRAM tiles should not need PSRAM.

PSRAM initialization belongs to the chip backend. Board configuration comes in
only where the wiring or memory part differs. The backend must return
controlled access to usable memory before any safe framebuffer view exists.
Ordinary transaction-based SPI RAM cannot provide a Rust memory slice.

Slint and LVGL could later use buffer access and presentation directly.
Neither should have to render through `DrawTarget`. Hardware acceleration can
come after a verified CPU implementation. The async presentation trait stays
open until real scanout and transfer backends show what it needs.

## Preview on the desktop

The [graphics simulator](https://github.com/weirdparts/weirdo/tree/main/examples/graphics-simulator)
draws a 480 x 272 scene into the HAL framebuffer. It compares every pixel with
a separate rendering by the upstream simulator, and it can export a PNG or
open an SDL window. It never touches hardware. The scene itself lives in the
[`graphics-scene`](https://github.com/weirdparts/weirdo/tree/main/examples/graphics-scene)
crate, which also builds for the D121.

```sh
cargo run --locked --manifest-path examples/graphics-simulator/Cargo.toml -- \
  --output /tmp/weird-hal-graphics.png
```

See [Examples](https://github.com/weirdparts/weirdo/blob/main/docs/reference/host-examples.md#graphics-simulator) for the window mode and tests.

## Upstream interfaces

- [embedded-graphics-core](https://docs.rs/embedded-graphics-core/0.4.1/embedded_graphics_core/)
- [DrawTarget](https://docs.rs/embedded-graphics/0.8.2/embedded_graphics/draw_target/trait.DrawTarget.html)
- [embedded-graphics-simulator](https://docs.rs/embedded-graphics-simulator/0.8.0/embedded_graphics_simulator/)
- [mipidsi](https://docs.rs/mipidsi/0.10.0/mipidsi/)

## Status

Host tests cover layout and overflow checks, native RGB565 values and extreme
clipping coordinates. The simulator compares the full scene pixel for pixel
and runs 8,316 solid and contiguous fill cases with offscreen rectangles, short
color iterators, zero-sized areas and padded rows. The adapter and scene
cross-build for the D121. These tests do not cover PSRAM, DMA, caches, panel
timing or physical output. The [display](/chips/d121/display/#status) has its
own hardware evidence. See the
[graphics validation notes](https://github.com/weirdparts/weirdo/blob/main/docs/internal/development/graphics-tests.md).
