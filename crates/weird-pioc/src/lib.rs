//! Tools for the CH32X035 PIOC, WCH's RISC8B protocol co-processor ("eMCU").
//!
//! - [`isa`]: instruction encodings, decoding and disassembly.
//! - [`sfr`]: SFR addresses, bit numbers and the assembler's predefined names.
//! - [`asm`] (feature `alloc`): a WASM53B-compatible two-pass assembler.
//! - [`sim`]: a cycle-counting simulator of the core, SFRs, timer, bit
//!   codec, pins and host handshake, for host-side tests of PIOC programs.
//! - [`timing`] (feature `alloc`): how long each path between two events takes.
//! - [`Program`]: assembled code plus its labels, as produced by the
//!   `pioc!` and `#[program]` macros and consumed by `weird_hal::pioc`.
//! - [`Shared`]: a typed handle to a variable a `#[program]` module keeps in
//!   the shared data registers.
//! - [`host`]: the commands and queues of a `#[program]` module.
//!
//! The crate is `no_std`; only the assembler and [`timing`] need `alloc`.
#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

#[cfg(feature = "alloc")]
pub mod asm;
#[cfg(feature = "alloc")]
pub mod devices;
pub mod host;
pub mod isa;
pub mod sfr;
pub mod sim;
#[cfg(feature = "alloc")]
pub mod timing;

pub use host::{Command, Registers, Reply, ToHost, ToPioc};

/// Program words the PIOC can address: its 4 KiB SRAM as 16-bit words.
pub const PROGRAM_WORDS: usize = 2048;

/// A label or constant exported by an assembled program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label {
    /// Name as written in the source.
    pub name: &'static str,
    /// Address or `EQU` value.
    pub value: u16,
}

/// An assembled PIOC program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Program<'a> {
    /// Words from address 0. Word 0 is not executed by the PIOC.
    pub code: &'a [u16],
    /// Labels and constants, for host code that patches or locates data.
    pub labels: &'a [Label],
}

impl<'a> Program<'a> {
    /// A program without symbols.
    pub const fn new(code: &'a [u16]) -> Self {
        Self { code, labels: &[] }
    }

    /// Value of a label or constant. Usable in `const` context; names are
    /// compared ASCII case-insensitively, as in the assembler.
    pub const fn label(&self, name: &str) -> Option<u16> {
        let mut i = 0;
        while i < self.labels.len() {
            if eq_ignore_case(self.labels[i].name.as_bytes(), name.as_bytes()) {
                return Some(self.labels[i].value);
            }
            i += 1;
        }
        None
    }

    /// Number of words.
    pub const fn len(&self) -> usize {
        self.code.len()
    }

    /// True for a program with no words.
    pub const fn is_empty(&self) -> bool {
        self.code.is_empty()
    }
}

/// A value stored in consecutive shared data registers (`SFR_DATA_REG0..31`).
pub trait SharedValue: Sized {
    /// Registers used.
    const BYTES: usize;
    /// Decode from `BYTES` register values, lowest register first.
    fn from_bytes(bytes: &[u8]) -> Self;
    /// Encode into `BYTES` register values, lowest register first.
    fn to_bytes(&self, bytes: &mut [u8]);
}

impl SharedValue for u8 {
    const BYTES: usize = 1;
    fn from_bytes(bytes: &[u8]) -> Self {
        bytes[0]
    }
    fn to_bytes(&self, bytes: &mut [u8]) {
        bytes[0] = *self;
    }
}

impl SharedValue for bool {
    const BYTES: usize = 1;
    fn from_bytes(bytes: &[u8]) -> Self {
        bytes[0] & 1 != 0
    }
    fn to_bytes(&self, bytes: &mut [u8]) {
        bytes[0] = u8::from(*self);
    }
}

/// Little-endian: the low byte is in the lower register.
impl SharedValue for u16 {
    const BYTES: usize = 2;
    fn from_bytes(bytes: &[u8]) -> Self {
        u16::from_le_bytes([bytes[0], bytes[1]])
    }
    fn to_bytes(&self, bytes: &mut [u8]) {
        bytes[..2].copy_from_slice(&self.to_le_bytes());
    }
}

impl<const N: usize> SharedValue for [u8; N] {
    const BYTES: usize = N;
    fn from_bytes(bytes: &[u8]) -> Self {
        core::array::from_fn(|i| bytes[i])
    }
    fn to_bytes(&self, bytes: &mut [u8]) {
        bytes[..N].copy_from_slice(self);
    }
}

/// A variable of a `#[program]` module in the shared data registers, as the
/// host sees it: `SFR_DATA_REG{index}` onwards. The driver's `get`/`set` and
/// the simulator's [`Sim::get`](sim::Sim::get)/[`set`](sim::Sim::set) take it.
///
/// Multi-byte values are read and written one register at a time, so a value
/// the PIOC changes while the host reads it can tear.
pub struct Shared<T> {
    index: u8,
    _value: core::marker::PhantomData<fn() -> T>,
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Shared<T> {}
impl<T> core::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Shared(SFR_DATA_REG{})", self.index)
    }
}
impl<T> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}
impl<T> Eq for Shared<T> {}

impl<T> Shared<T> {
    /// The variable starting at `SFR_DATA_REG{index}`.
    pub const fn new(index: u8) -> Self {
        assert!(index < sfr::DATA_REGS as u8);
        Self {
            index,
            _value: core::marker::PhantomData,
        }
    }
    /// Index of the first data register (0..=31).
    pub const fn index(self) -> usize {
        self.index as usize
    }
    /// SFR address of the first data register.
    pub const fn address(self) -> u8 {
        sfr::DATA_REG0 + self.index
    }
}

const fn eq_ignore_case(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if !a[i].eq_ignore_ascii_case(&b[i]) {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    const P: Program<'static> = Program {
        code: &[0, 0x6001],
        labels: &[Label {
            name: "Start",
            value: 1,
        }],
    };
    const START: u16 = P.label("START").unwrap();
    #[test]
    fn labels_are_const() {
        assert_eq!(START, 1);
        assert_eq!(P.label("missing"), None);
        assert_eq!(P.len(), 2);
    }
}
