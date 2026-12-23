//! The AGRV2KQ32 package pad rewrite (`q32_pads.py`) and the design-neutral base frame
//! (`default_frame.py`, with `agasc.load_feature_map`).

pub mod frame;
pub(crate) mod lane_order;
pub mod pads;
pub mod tables;

pub use frame::{FeatureMap, build as build_frame, header, load_feature_map};
pub use pads::*;

/// A characterized pad: pad tile, slot, config tile, slots in that tile and the preamble
/// input-enable `(byte, bit)`.
#[derive(Clone, Copy, Debug)]
pub struct Pad {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub cfg: (i32, i32),
    pub slots: i32,
    pub enable: (usize, u8),
}

/// The corner pad whose cells the feature tables do not name; cells are raw `(byte, mask)`.
#[derive(Clone, Copy, Debug)]
pub struct CornerPad {
    pub site: (i32, i32, i32),
    pub park: &'static [(usize, u8)],
    /// Preamble input enable `(byte, bit)`.
    pub enable: (usize, u8),
    pub feeder: i32,
    pub select: &'static [(usize, u8)],
    pub feed: &'static [(usize, u8)],
    pub feed_pip: &'static str,
    pub oe_feeder: i32,
    pub oe_select: &'static [(usize, u8)],
    pub oe_feed: &'static [(usize, u8)],
    pub oe_feed_pip: &'static str,
}

#[cfg(test)]
mod tests;
