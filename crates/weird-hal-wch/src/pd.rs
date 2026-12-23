//! Compact USB-PD sink (`pd-sink`): a fixed-PDO sink protocol engine and an
//! interrupt-driven driver for the X035 PD PHY on PC14/PC15.
//!
//! The engine in [`proto`] is target-independent and host-tested. The driver
//! answers GoodCRC and the negotiation from the USBPD interrupt, so neither
//! an executor nor polling is needed to reach a contract; timeouts, detach
//! and application-initiated changes run when [`service`] is called. It
//! never requests more than the configured limit (`board::USB_PD_MAX_MV`).
//! Conflicts with the `usbpd` feature, which binds the same interrupt to
//! upstream's async PHY.
pub mod proto;
#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod sink;
#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use sink::*;
