# Host examples

## Graphics simulator

[`examples/graphics-simulator`](https://github.com/weirdparts/weirdo/tree/main/examples/graphics-simulator)
draws a 480 x 272 RGB565 scene into `weird-hal`'s framebuffer. It compares
every pixel with a separate rendering by the upstream simulator, and it can
export a PNG or open a window. It never touches hardware. It has its own Cargo
workspace, so feature unification cannot pull `std`, image export or SDL into
firmware builds. Run it from the repository root:

```sh
# Headless comparison and PNG export; no SDL needed.
cargo run --locked --manifest-path examples/graphics-simulator/Cargo.toml -- \
  --output /tmp/weird-hal-graphics.png

# Padded-buffer, clipping and multitouch renderer comparisons.
cargo test --locked --manifest-path examples/graphics-simulator/Cargo.toml
```

For a window, install the SDL2 development libraries. On macOS with Homebrew:

```sh
brew install sdl2
LIBRARY_PATH="$(brew --prefix sdl2)/lib${LIBRARY_PATH:+:$LIBRARY_PATH}" \
  cargo run --locked --manifest-path examples/graphics-simulator/Cargo.toml \
  --features window -- --window
```

On Debian or Ubuntu, install `libsdl2-dev` and run the same Cargo command
without the `LIBRARY_PATH` assignment. Close the window or press Escape to
exit. One run can write the PNG and open the window.

The tests also cover the `d121` example's multitouch renderer and telemetry.
They enable only its `multitouch` feature and never initialize hardware.

## graphics-scene

[`examples/graphics-scene`](https://github.com/weirdparts/weirdo/tree/main/examples/graphics-scene)
is a `no_std` library with one `draw` function for any RGB565 `DrawTarget`. It
uses fixed 480 x 272 coordinates and needs no allocator or executor. The
simulator draws it, and it cross-builds for the D121 target:

```sh
cargo build --locked -p weird-hal-graphics-scene --target riscv32imac-unknown-none-elf
```

## Portable and embassy-host

[`examples/portable`](https://github.com/weirdparts/weirdo/tree/main/examples/portable)
is a `no_std` library with `pulse`, an async blink helper written only against
`embedded-hal` `OutputPin` and `embedded-hal-async` `DelayNs`.
[`examples/embassy-host`](https://github.com/weirdparts/weirdo/tree/main/examples/embassy-host)
runs it on your computer against a simulated LED, with Embassy's `std`
executor and time driver. It exits after its checks pass:

```sh
cargo run --locked --manifest-path examples/embassy-host/Cargo.toml
```

It prints `Embassy smoke test passed: three pulses, six timed waits.` The host
example has its own workspace, so host-only features cannot enter firmware
builds.
