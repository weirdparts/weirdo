#![no_std]
//! ArtInChip chip support, starting with D121.
//!
//! D121 SRAM runtime, GPIO, UART, Embassy core timer, and experimental PSRAM.
//! See `docs/internal/development/d121.md` for startup implementation notes.

#[cfg(all(feature = "d121bav", feature = "d121bbv"))]
compile_error!("select at most one chip: `d121bav` or `d121bbv`");

pub use weird_chip_config::d121;
pub use weird_chip_config::d121::clock as clock_config;

#[cfg(all(feature = "rt", not(any(feature = "d121bav", feature = "d121bbv"))))]
compile_error!("the runtime requires a chip selection, currently `d121bav`");

#[cfg(any(target_arch = "riscv32", test))]
mod boot_config;
#[cfg(any(target_arch = "riscv32", test))]
mod calculations;
#[cfg(any(target_arch = "riscv32", test))]
mod display_config;
#[cfg(any(target_arch = "riscv32", test))]
mod i2c_engine;
#[cfg(any(target_arch = "riscv32", test))]
mod psram_config;
#[cfg(any(target_arch = "riscv32", test))]
mod scanout_state;
#[cfg(any(target_arch = "riscv32", test))]
mod timing;

#[cfg(any(target_arch = "riscv32", test))]
mod spi_transfer;

#[cfg(all(
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
mod hardware;
#[cfg(all(
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
pub use hardware::*;

#[cfg(test)]
extern crate std;

/// Compile-time part selection. This does not detect or initialize a chip.
#[cfg(feature = "d121bav")]
pub const PART: d121::Part = d121::Part::D121Bav;

/// Compile-time part selection. This does not detect or initialize a chip.
#[cfg(all(feature = "d121bbv", not(feature = "d121bav")))]
pub const PART: d121::Part = d121::Part::D121Bbv;
