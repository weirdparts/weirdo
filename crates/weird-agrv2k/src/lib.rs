//! Place, route and bitstream generation for the AGM AGRV2K fabric of the AG32.
//!
//! [`bitgen::generate`] turns a routed netlist into the 99,944-byte SRAM image and its
//! compressed flash form, byte-identical to the reference `to_bin.py`; [`bitgen::to_bin`] also
//! writes them.

// The port keeps the reference implementation's shape: its tuple keys, index
// loops, argument lists and conditions, including negated float comparisons
// that are true for NaN.
#![allow(
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::too_many_arguments,
    clippy::nonminimal_bool,
    clippy::neg_cmp_op_on_partial_ord,
    clippy::blocks_in_conditions,
    clippy::explicit_counter_loop
)]

/// The release of this toolchain and its data, a date.
pub const VERSION: &str = "2026.12.10-r2";

pub mod agrv2k;
pub mod bram_multisite;
pub mod build;
pub mod collections;
pub mod ctx;
pub mod delay;
pub mod devdb;
pub mod device;
pub mod emit;
pub mod env;
pub mod front;
pub mod generic_cells;
pub mod id;
pub mod json;
pub mod layout;
pub mod libcxx_sort;
pub mod log;
pub mod place;
pub mod pnr;
pub mod property;
pub mod rng;
pub mod route;
pub mod route_arch;
pub mod timing;
pub mod timing_paths;

pub mod bitgen;
pub mod canvas;
pub mod cells;
pub mod clockbram;
pub mod csv;
pub mod data;
pub mod io;
pub mod logic;
pub mod lzw;
pub mod options;
pub mod ownership;
pub mod parallel;
pub mod pll;
pub mod py;
pub mod q32;
pub mod routing;
pub mod validate;

pub use options::Options;
