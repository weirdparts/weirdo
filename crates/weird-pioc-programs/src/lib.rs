//! Ready-made PIOC programs and their host-side protocol logic.
//!
//! Each module holds an assembled [`Program`](weird_pioc::Program), its
//! mailbox constants and the pure logic the host needs (byte layouts, CRC,
//! ROM search, NEC framing). The register-level drivers live in
//! `weird_hal::pioc`; this crate is `no_std`, allocation-free and fully
//! testable on the host against `weird_pioc::sim`.
//!
//! All programs assume a 48 MHz system clock (`CLOCK_MHZ` in each source).
#![no_std]
#![forbid(unsafe_code)]

pub mod nec;
pub mod onewire;
pub mod ws2812;

/// Command byte mailbox reply meaning "unknown command or bad argument".
pub const REPLY_BAD_COMMAND: u8 = 1;
