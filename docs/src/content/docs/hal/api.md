---
title: Rust API lookup
description: Find a driver, check its methods and compile a searchable Rust API reference for the exact chip in your project.
---

There are three places to look when you want to know what you can call.

| Name in your program | Where it comes from | Example |
| --- | --- | --- |
| `board::` | Generated from the settings in your project | `board::usb_console` on Chiare |
| `weird_hal::` | Shared library, traits and optional drivers | `weird_hal::embedded_hal::digital::InputPin` |
| `weird_hal::chip::` | The driver library for the selected chip | `weird_hal::chip::countdown::Mode` on AG32 |

## Find a driver

| Chip | Start here | Implementation |
| --- | --- | --- |
| CH32X035 | [Peripheral index](/chips/ch32x035/#what-weird-hal-adds) | [Additional WCH drivers](https://github.com/weirdparts/weirdo/tree/main/crates/weird-hal-wch/src) and the upstream `ch32-hal` crate |
| AG32 | [FPGA peripherals](/hal/ag32/#fabric-cores) and [internal devices](/hal/processor/) | [AGM drivers](https://github.com/weirdparts/weirdo/tree/main/crates/weird-hal-agm/src) |
| D121 | [Peripheral index](/chips/d121/#peripherals) and [bus routes](/hal/d121-buses/) | [ArtInChip drivers](https://github.com/weirdparts/weirdo/tree/main/crates/weird-hal-artinchip/src/hardware) |

## Look up a generated function

Build your Rust project and find its generated files. Run both commands
from the project folder.

```sh
weirdo build
find target/weirdo -name board.rs
```

Open the file for the environment you just built. Search for `pub fn init`
to see its return type. For Diretta, look for `pub struct Fabric` to see
your circuit names. For Chiare, look for the pin name from `boards/chiare.toml`.
The next build can overwrite this file. Change your project settings to
change what it generates.

## Build a searchable method reference

From the [weirdo repository](https://github.com/weirdparts/weirdo), run
**one** of the commands below. Use the checkout that matches your SDK.
These commands use Rust installed with rustup on your computer. They
don't connect to hardware.

The target matters because Rust hides some drivers on desktop builds.
Install the two target libraries once from the repository root.

```sh
rustup target add riscv32imc-unknown-none-elf riscv32imac-unknown-none-elf
```

### CH32X035

```sh
cargo doc --locked -p weird-hal --target riscv32imc-unknown-none-elf --features ch32x035g8u6,rt,usb --open
```

Substitute `ch32x035c8t6` for the 48-pin part. Look in `ch32_hal` for
GPIO types and `weird_hal_wch` for the extra drivers.

### AG32

```sh
cargo doc --locked -p weird-hal --target riscv32imac-unknown-none-elf --features ag32vf303kcu6,rt --open
```

Open `weird_hal_agm` and search for `Gpio`, `Pwm` or `Countdown`.

### D121

```sh
cargo doc --locked -p weird-hal --target riscv32imac-unknown-none-elf --features d121bav,rt --open
```

Substitute `d121bbv` for the 8 MiB version. Open `weird_hal_artinchip`
and search for `Pins`, `I2c` or `Display`.

### Match your project's features

Each command opens a local copy of the Rust documentation. Press **S**
to search. For a method like `set_high`, look under the type's trait
implementations as well as its own methods. Import the trait if required.

If a driver is missing, check the `weird-hal` dependency in your project's
`Cargo.toml`. Add the same [features](/rust/#cargo-features) to the
command. Choose just one chip. Some options are mutually exclusive,
so `--all-features` can't produce a usable reference.
