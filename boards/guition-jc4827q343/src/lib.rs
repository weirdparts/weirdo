#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
//! Fixed Guition JC4827Q343 wiring, generated from the shared board manifest.
//! Custom applications can use weird-board-config in their own build script.
include!(concat!(env!("OUT_DIR"), "/board.rs"));
