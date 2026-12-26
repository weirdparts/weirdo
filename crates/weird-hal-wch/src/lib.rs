#![no_std]
//! WCH hardware extensions missing from upstream ch32-hal.
//!
//! GPIO, clocks and startup remain upstream. Internal flash program/erase is
//! implemented here because upstream's X035 backend is `unimplemented!()`. USBFS support is experimental until
//! enumeration, transfers and recovery have been qualified on hardware.
/// The function that the linker has for a name, if any.
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
macro_rules! linked {
    ($name:literal, $kind:ty) => {{
        let address: usize;
        // SAFETY: loads an address, which is 0 if the linker has none.
        unsafe {
            core::arch::asm!(
                concat!(".weak ", $name),
                concat!("lui {0}, %hi(", $name, ")"),
                concat!("addi {0}, {0}, %lo(", $name, ")"),
                out(reg) address,
                options(pure, nomem, nostack),
            )
        };
        // SAFETY: the linker arguments only name functions of this kind.
        (address != 0).then(|| unsafe { core::mem::transmute::<usize, $kind>(address) })
    }};
}
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
pub(crate) use linked;

pub mod adc;
#[cfg(any(test, all(target_arch = "riscv32", feature = "x035", feature = "usb")))]
mod capture;
pub mod complementary;
pub mod crash;
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
mod debug;
#[cfg(feature = "exti")]
pub mod exti;
pub mod flash;
pub mod i2c;
pub mod opa;
#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod pad;
#[cfg(any(feature = "pd-sink", test))]
pub mod pd;
#[cfg(feature = "pioc")]
pub mod pioc;
pub mod power;
pub mod pwm;
pub mod spi;
pub mod tim;
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
mod tools;
pub mod touchkey;
#[cfg(feature = "uart")]
pub mod uart;
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
pub mod usb;
#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usbpd"))]
pub mod usbpd;
#[cfg(all(feature = "pd-sink", feature = "usbpd"))]
compile_error!("`pd-sink` and `usbpd` both own the USBPD interrupt; select one");
pub mod watchdog;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
use ch32_hal::pac;
#[cfg(test)]
extern crate std;
#[cfg(all(test, not(target_arch = "riscv32")))]
use ch32_metapac as pac;
#[cfg(all(test, not(target_arch = "riscv32")))]
#[path = "usb/bus.rs"]
mod bus;
#[cfg(all(test, not(target_arch = "riscv32")))]
#[path = "usb/device.rs"]
mod device;
#[cfg(all(test, not(target_arch = "riscv32")))]
#[path = "usb/hid.rs"]
mod hid;
