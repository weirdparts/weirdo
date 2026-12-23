# Graphics simulator

This example draws a 480 x 272 RGB565 scene into `weird-hal`'s framebuffer. It
compares every pixel against a separate rendering by the upstream simulator,
and it can export a PNG or open a window. The drawing code lives in the shared
[`no_std` scene crate](../graphics-scene/src/lib.rs), which also cross-builds
for the D121 target. The desktop runner owns its heap allocation.

From the repository root:

```sh
# Headless comparison and PNG export, no SDL required.
cargo run --locked --manifest-path examples/graphics-simulator/Cargo.toml -- \
  --output /tmp/weird-hal-graphics.png

# Includes padded-buffer and clipping comparisons against the simulator.
cargo test --locked --manifest-path examples/graphics-simulator/Cargo.toml
```

For a desktop window, install SDL2 development libraries. On macOS with Homebrew:

```sh
brew install sdl2
LIBRARY_PATH="$(brew --prefix sdl2)/lib${LIBRARY_PATH:+:$LIBRARY_PATH}" \
  cargo run --locked --manifest-path examples/graphics-simulator/Cargo.toml \
  --features window -- --window
```

On Debian/Ubuntu, install `libsdl2-dev`, then run the same Cargo command without
the `LIBRARY_PATH` assignment. Close the window or press Escape to exit. One
run can write the PNG and open the window.

This package has its own workspace, so feature unification cannot pull `std`,
image export or SDL dependencies into bare-metal builds. The example never
touches hardware. On the D121, a full-size framebuffer needs the experimental
PSRAM driver. See [PSRAM usage](../../docs/src/content/docs/chips/d121/psram.md).
The Q343 interactive demo uses the same framebuffer adapter for its multitouch
markers.
