# D121 examples

Runnable Rust examples for the ArtInChip D121. The local `weird.toml` selects
the Guition JC4827Q343 and the `interactive` multitouch demo. The demo draws a
colored marker for each of up to five contacts. Custom board definitions can
select other wiring.

## Run the demo

Install `weirdo` from the repository root, then enter this directory:

```sh
cargo install --path crates/weirdo --locked
cd examples/d121
weirdo build interactive
# Close other monitors and remove any recovery SD card.
# Hold BOOT, tap RESET, keep BOOT held for two seconds, then release it.
weirdo run
```

`run` loads and verifies SRAM without writing flash, then opens the terminal.
Ctrl-] exits. RESET boots the image already in flash. The board needs the
manual BOOT/RESET sequence before every `run`. Use `--port` if several serial
adapters match. To reattach to running firmware, use `weirdo monitor`.

The installed CLI includes the sources for these examples and the flash agent.
Given a board, it builds them outside this checkout:

```sh
weirdo --board guition-jc4827q343 build interactive
```

To install persistently, use the `q343-flash` environment, for example
`weirdo --env q343-flash flash`. See the
[CLI reference](../../docs/reference/weirdo/cli.md) and
[flash and recovery](../../docs/reference/chips/d121/flash-and-recovery.md).

## Applications

| Preset | Source | Behavior |
| --- | --- | --- |
| `console` | [console.rs](src/bin/console.rs) | Async UART echo and heartbeat |
| `interactive` | [interactive.rs](src/bin/interactive.rs) | Five-contact touch display |

Build either application with `weirdo build <preset>`.

Each uses Embassy's `#[main]` with the HAL entry attribute:

```rust,ignore
#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: embassy_executor::Spawner) {
    let peripherals = board::init().unwrap();
    // Initialize peripherals and run application tasks.
}
```

The runtime handles the assembly boundary. Embassy creates the executor and
main task. Board initialization sets up the time driver and enables interrupts.
A safe board helper sets up PSRAM, relying on the runtime's SRAM guarantees.
The example library supplies a shared halt-on-panic policy.

The interactive example's main loop reads contacts, draws markers, awaits
presentation, and waits for its next poll. Device setup, buffer history and
serial telemetry each have their own helpers. The example has five-contact
tracking, overlap handling, clipping, error reporting and the software BOOT
recovery path.
See the [interactive demo guide](../../docs/internal/development/interactive-demo.md)
for its behavior and serial protocol.

## Source layout

`src/lib.rs` declares the shared example modules. Binaries import them normally:

```rust,ignore
use weird_hal_d121_examples::{board, interactive, multitouch};
```

| Location | Purpose |
| --- | --- |
| `src/bin/` | Runnable async applications |
| `src/interactive.rs` | Device setup and status task for the touch application |
| `src/multitouch/` | Portable marker renderer and telemetry encoding |

The desktop simulator tests depend on this library with only the `multitouch`
feature enabled. They exercise the same renderer and telemetry as the firmware,
without initializing board hardware.

## Status

D121BBV and custom pinouts are cross-build targets only. Only the Q343/BAV
configuration has hardware validation.
