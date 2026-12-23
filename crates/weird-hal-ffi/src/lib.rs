//! Experimental C ABI for foreground runtime adapters.
//!
//! Native Rust applications should use `weird-hal` directly. Platform startup
//! installs owned resources once; foreign code receives generation-checked handles.
//! See the shipped header and README for pointer, polling, and lifetime contracts.
#![no_std]

#[cfg(all(feature = "host-test", target_os = "none"))]
compile_error!("host-test is only for host conformance tests, never firmware");

mod abi;
#[cfg(all(target_arch = "riscv32", target_os = "none", feature = "ag32vf303kcu6"))]
#[path = "ag32.rs"]
mod backend;
#[cfg(all(feature = "i2c-target", any(feature = "host-test", feature = "x035")))]
mod i2c_target;
#[cfg(any(feature = "irq", feature = "host-test"))]
mod irq_callbacks;
pub use abi::*;

/// Inject a simulated GPIO edge for the explicit host conformance backend.
#[cfg(feature = "host-test")]
pub fn test_gpio_interrupt(pin: u32) {
    if pin < 160 {
        irq_callbacks::dispatch(pin as usize);
    }
}

/// Act as the controller of a simulated I2C target transaction for the host
/// conformance backend: deliver `write` (if any), then request `read`.
/// Returns the reply length.
#[cfg(feature = "host-test")]
pub fn test_i2c_target(write: Option<&[u8]>, read: &mut [u8]) -> usize {
    if let Some(bytes) = write {
        i2c_target::receive(bytes);
    }
    i2c_target::request(read)
}

#[cfg(all(target_arch = "riscv32", target_os = "none", feature = "x035"))]
mod ch32;
#[cfg(all(
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
mod d121;
#[cfg(all(target_arch = "riscv32", target_os = "none", feature = "x035"))]
use ch32 as backend;
#[cfg(all(feature = "x035", any(feature = "d121bav", feature = "d121bbv")))]
compile_error!("select one chip backend");
#[cfg(all(
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
use d121 as backend;
#[cfg(all(not(target_os = "none"), feature = "host-test"))]
mod mock;
#[cfg(all(not(target_os = "none"), feature = "host-test"))]
use mock as backend;

#[cfg(any(
    feature = "host-test",
    all(
        target_arch = "riscv32",
        target_os = "none",
        any(
            feature = "d121bav",
            feature = "d121bbv",
            feature = "x035",
            feature = "ag32vf303kcu6"
        )
    )
))]
mod exports;
#[cfg(all(
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "ag32vf303kcu6", feature = "x035")
))]
impl backend::Platform {
    pub(crate) fn display_count(&self) -> u32 {
        0
    }
    pub(crate) fn touch_count(&self) -> u32 {
        0
    }
    pub(crate) fn claim_display(&mut self, _index: u32) -> Result<(), u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn claim_touch(&mut self, _index: u32) -> Result<(), u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn release_display(&mut self, _index: u32) {}
    pub(crate) fn release_touch(&mut self, _index: u32) {}
    pub(crate) fn touch_poll(&mut self, _index: u32) -> Result<WeirdTouchReport, u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn display_info(&mut self, _index: u32) -> Result<WeirdDisplayInfo, u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn fill_rect(
        &mut self,
        _index: u32,
        _x: i32,
        _y: i32,
        _width: u32,
        _height: u32,
        _color: u16,
    ) -> Result<(), u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn blit(
        &mut self,
        _index: u32,
        _x: i32,
        _y: i32,
        _pixels: &crate::exports::pixels::Pixels<'_>,
    ) -> Result<(), u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn present(&mut self, _index: u32) -> Result<(), u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
}
#[cfg(all(target_arch = "riscv32", target_os = "none", feature = "x035"))]
pub use backend::Console;
#[cfg(all(
    feature = "i2c",
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
pub use backend::I2cInstance;
#[cfg(any(
    feature = "host-test",
    all(
        target_arch = "riscv32",
        target_os = "none",
        any(
            feature = "d121bav",
            feature = "d121bbv",
            feature = "x035",
            feature = "ag32vf303kcu6"
        )
    )
))]
pub use backend::Platform;
#[cfg(all(
    feature = "storage",
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
pub use backend::Storage;
#[cfg(all(
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
pub use backend::{Console, UartInstance};
#[cfg(all(
    feature = "display",
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
pub use d121::Display;
#[cfg(all(
    feature = "touch",
    target_arch = "riscv32",
    target_os = "none",
    any(feature = "d121bav", feature = "d121bbv")
))]
pub use d121::{Touch, TouchBus};
#[cfg(any(
    feature = "host-test",
    all(
        target_arch = "riscv32",
        target_os = "none",
        any(
            feature = "d121bav",
            feature = "d121bbv",
            feature = "x035",
            feature = "ag32vf303kcu6"
        )
    )
))]
pub use exports::*;

#[cfg(any(
    test,
    feature = "host-test",
    all(
        target_arch = "riscv32",
        target_os = "none",
        any(
            feature = "d121bav",
            feature = "d121bbv",
            feature = "x035",
            feature = "ag32vf303kcu6"
        )
    )
))]
mod handles;

#[cfg(any(
    test,
    feature = "host-test",
    all(target_os = "none", any(feature = "display", feature = "touch"))
))]
mod devices;
