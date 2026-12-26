//! FPGA fabric cores for AG32 parts.
//!
//! A project lists cores under `[env.<name>.fabric.cores]`. Each is either a
//! library core (`core = "pwm"`) or a Verilog module of the project
//! (`source`, `module`). This module checks the list, writes the top-level
//! design and pin constraints `weirdo build` hands to the open toolchain, and
//! writes the handles `board::init()` returns.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

/// The processor's External AHB window into the fabric.
pub const BUS_BASE: u32 = 0x6000_0000;
/// Address space of one core.
pub const CORE_SPAN: u32 = 0x100;

/// Size of a fabric image: an 8-byte header and the raw configuration.
pub const IMAGE_BYTES: u32 = 99_944;
const MAX_BUS_CORES: usize = 8;
const MAX_REGISTERS: u32 = 64;

mod config;
pub use config::*;

#[cfg(not(feature = "vhdl"))]
#[path = "fabric/no_vhdl.rs"]
mod weird_vhdl;
#[cfg(feature = "vhdl")]
use weird_vhdl;

mod library;
pub use library::library;
use library::{ANALOG_PINS, Handle, LIBRARY, Library};

mod capture;
pub use capture::{CAPTURE_BITS, CAPTURE_SAMPLES, Recorded, Recorder, SET, TAP, added, recorder};

mod control;

mod clock;
pub use clock::*;

mod pins;
use pins::*;

mod layout;
use layout::*;

mod packages;

mod properties;
pub use properties::{Assertions, assertions, provable};

mod sources;
pub use sources::{
    Sources, is_bench, is_python, is_source, is_system, is_verilog, is_vhdl, plain, project_files,
};

mod timing;
use timing::{PWM_MULTICYCLE, timing};
pub use timing::{TimingRule, timing_rules};

mod verilog;
pub use verilog::{Bundle, Design, Part, circuit, design, formal, formal_core};

mod rust;
pub(crate) use rust::board_source_for_boot;
pub use rust::{Start, addresses, board_source, connections, starts, usb_core, uses_jtag_pins};

#[cfg(test)]
mod tests;
