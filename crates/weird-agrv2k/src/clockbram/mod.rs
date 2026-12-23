//! Clock distribution and BRAM features (`features/clocks.py`, `features/bram.py`, `bram_emit.py`).

pub mod bram;
pub mod bram_emit;
pub mod clocks;
pub mod distribution;
pub mod enable_entry;
pub mod pint;

pub mod pin_entry;
pub(crate) mod split;
