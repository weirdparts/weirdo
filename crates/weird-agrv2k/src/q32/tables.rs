//! Editable Q32 characterization data originally imported from q32_pads.py and
//! default_frame.py. The ordered lane list lives in lane_order.rs. Cargo
//! regenerates its sorted view from that input without the reference tools.

#![allow(clippy::type_complexity)]

// The input-ring replay reads these pad anchors directly from this file.
use super::{CornerPad, Pad};

#[rustfmt::skip]
pub const NEUTRAL_PARK: &[((i32, i32), &[(i32, &[i32])])] = &[
    ((0, 1), &[(0, &[6, 20, 27, 34, 41]), (1, &[6, 20, 27, 34, 41]), (2, &[6, 20, 27, 34, 41]), (3, &[6, 20, 27, 34, 41]), (4, &[6, 20, 27, 34, 41]), (5, &[6, 20, 27, 34, 41])]),
    ((0, 2), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41]), (4, &[6, 13, 20, 27, 34, 41]), (5, &[6, 13, 20, 27, 34, 41])]),
    ((0, 3), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41]), (4, &[6, 13, 20, 27, 34, 41]), (5, &[6, 13, 20, 27, 34, 41])]),
    ((0, 4), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41]), (4, &[6, 13, 20, 27, 34, 41]), (5, &[6, 13, 20, 27, 34, 41])]),
    ((1, 0), &[(0, &[6, 13, 27, 34, 41]), (1, &[13, 20, 27, 41]), (2, &[6, 13, 27, 34, 41]), (3, &[13, 20, 27, 41])]),
    ((2, 0), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41])]),
    ((3, 0), &[(0, &[6, 34]), (1, &[20]), (2, &[6, 34]), (3, &[20])]),
    ((14, 13), &[(0, &[6, 20, 27, 34]), (1, &[6, 13, 20, 34, 41]), (2, &[6, 20, 27, 34]), (3, &[6, 13, 20, 34, 41])]),
    ((15, 13), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41])]),
    ((16, 0), &[(0, &[6, 13, 20, 34, 41]), (1, &[6, 20, 27, 34]), (2, &[6, 13, 20, 34, 41]), (3, &[6, 20, 27, 34])]),
    ((16, 13), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41])]),
    ((17, 0), &[(0, &[6, 13, 27, 34, 41]), (1, &[13, 20, 27, 41]), (2, &[6, 13, 27, 34, 41]), (3, &[13, 20, 27, 41])]),
    ((17, 13), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41])]),
    ((18, 0), &[(0, &[13, 27, 41]), (1, &[13, 27, 41]), (2, &[13, 27, 41]), (3, &[13, 27, 41])]),
    ((18, 13), &[(0, &[6, 13, 20, 27, 34, 41]), (1, &[6, 13, 20, 27, 34, 41]), (2, &[6, 13, 20, 27, 34, 41]), (3, &[6, 13, 20, 27, 34, 41])]),
    ((19, 0), &[(0, &[6, 20, 34]), (1, &[6, 20, 34]), (2, &[6, 20, 34]), (3, &[6, 20, 34])]),
    ((19, 13), &[(0, &[13, 20, 27, 41]), (1, &[6, 13, 27, 34, 41]), (2, &[13, 20, 27, 41]), (3, &[6, 13, 27, 34, 41])]),
    ((22, 1), &[(0, &[6, 20, 27, 34]), (1, &[6, 20, 27, 34]), (2, &[6, 20, 27, 34]), (3, &[6, 20, 27, 34]), (4, &[6, 20, 27, 34]), (5, &[6, 20, 27, 34])]),
    ((22, 2), &[(0, &[27, 41]), (1, &[27, 41]), (2, &[27, 41]), (3, &[27, 41]), (4, &[27, 41]), (5, &[27, 41])]),
    ((22, 3), &[(0, &[6, 13, 20, 27]), (1, &[6, 13, 20, 27]), (2, &[6, 13, 20, 27]), (3, &[6, 13, 20, 27]), (4, &[6, 13, 20, 27]), (5, &[6, 13, 20, 27])]),
];

#[rustfmt::skip]
pub const NEUTRAL_PAD_CELLS: &[u8] = &[
    0xa2, 0x00, 0x00, 0x20, 0x00, 0x03, 0x41, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00,
    0x80, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00, 0x80,
    0x20, 0xa1, 0x00, 0x40, 0x10, 0x04, 0x01, 0x00, 0x40, 0x10, 0x00, 0x00, 0x08, 0x02, 0x00, 0x80,
    0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x00, 0x00, 0x10, 0x04, 0x01, 0x00, 0x00, 0x10, 0x04,
    0x00, 0x80, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00,
    0x80, 0x20, 0x08, 0x02, 0x00, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20,
    0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08, 0x02, 0x00, 0x80, 0x20, 0x08,
    0x00,
];

#[rustfmt::skip]
pub const PADS: &[(&str, Pad)] = &[
    ("PIN_1", Pad { x: 22, y: 2, z: 3, cfg: (22, 2), slots: 6, enable: (76, 0) }),
    ("PIN_5", Pad { x: 22, y: 3, z: 1, cfg: (22, 3), slots: 6, enable: (80, 2) }),
    ("PIN_7", Pad { x: 20, y: 13, z: 1, cfg: (19, 13), slots: 4, enable: (85, 0) }),
    ("PIN_8", Pad { x: 20, y: 13, z: 2, cfg: (19, 13), slots: 4, enable: (84, 4) }),
    ("PIN_9", Pad { x: 20, y: 13, z: 3, cfg: (19, 13), slots: 4, enable: (83, 6) }),
    ("PIN_10", Pad { x: 19, y: 13, z: 3, cfg: (18, 13), slots: 4, enable: (87, 6) }),
    ("PIN_11", Pad { x: 19, y: 13, z: 2, cfg: (18, 13), slots: 4, enable: (88, 4) }),
    ("PIN_12", Pad { x: 19, y: 13, z: 1, cfg: (18, 13), slots: 4, enable: (89, 2) }),
    ("PIN_13", Pad { x: 19, y: 13, z: 0, cfg: (18, 13), slots: 4, enable: (90, 0) }),
    ("PIN_14", Pad { x: 18, y: 13, z: 3, cfg: (17, 13), slots: 4, enable: (92, 6) }),
    ("PIN_18", Pad { x: 0, y: 4, z: 2, cfg: (0, 4), slots: 6, enable: (11, 2) }),
    ("PIN_19", Pad { x: 0, y: 4, z: 4, cfg: (0, 4), slots: 6, enable: (14, 6) }),
    ("PIN_20", Pad { x: 0, y: 2, z: 5, cfg: (0, 2), slots: 6, enable: (30, 4) }),
    ("PIN_21", Pad { x: 0, y: 1, z: 0, cfg: (0, 1), slots: 6, enable: (31, 2) }),
    ("PIN_27", Pad { x: 17, y: 0, z: 0, cfg: (16, 0), slots: 4, enable: (58, 7) }),
    ("PIN_28", Pad { x: 17, y: 0, z: 1, cfg: (16, 0), slots: 4, enable: (59, 5) }),
    ("PIN_29", Pad { x: 17, y: 0, z: 2, cfg: (16, 0), slots: 4, enable: (60, 3) }),
    ("PIN_31", Pad { x: 19, y: 0, z: 3, cfg: (18, 0), slots: 4, enable: (66, 0) }),
];

#[rustfmt::skip]
pub const CORNER_PADS: &[(&str, CornerPad)] = &[
    ("PIN_26", CornerPad { site: (1, 0, 1), park: &[(99338, 0x08), (98874, 0x08), (98873, 0x04), (99337, 0x04)], enable: (39, 3), feeder: 0, select: &[(99454, 0x10), (99454, 0x40)], feed: &[(99688, 0x10), (99688, 0x20)], feed_pip: "X1Y3_RMUX73.X1Y0_RMUX00", oe_feeder: 8, oe_select: &[(98990, 0x10), (98990, 0x20)], oe_feed: &[(99688, 0x80), (99571, 0x01)], oe_feed_pip: "X1Y4_RMUX07.X1Y0_RMUX08" }),
];

#[rustfmt::skip]
pub const EXTRA_OUTPUTS: &[&str] = &[
    "PIN_1",
    "PIN_5",
    "PIN_19",
    "PIN_20",
    "PIN_21",
    "PIN_26",
    "PIN_27",
    "PIN_28",
    "PIN_29",
    "PIN_31",
];

#[rustfmt::skip]
pub const NEW_OUTPUT_PADS: &[&str] = &[
    "PIN_1",
    "PIN_5",
    "PIN_21",
    "PIN_26",
];

#[rustfmt::skip]
pub const NEW_INPUT_PADS: &[&str] = &[
    "PIN_1",
    "PIN_5",
    "PIN_18",
    "PIN_19",
    "PIN_20",
    "PIN_21",
    "PIN_26",
    "PIN_27",
    "PIN_28",
    "PIN_29",
    "PIN_31",
];

#[rustfmt::skip]
mod pip_overrides;
pub use pip_overrides::*;
#[rustfmt::skip]
mod feeds;
pub use feeds::*;
#[rustfmt::skip]
mod lanes;
pub use lanes::*;
#[rustfmt::skip]
mod boundary;
pub use boundary::*;
#[rustfmt::skip]
mod frame;
pub use frame::*;

/// Lexicographic view of the emitter's lane hops, including repeated hops.
pub const MCU_LANE_PIPS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/lane_pips.rs"));

#[test]
fn lane_views_preserve_reference_order_and_multiplicity() {
    fn fingerprint(pips: &[(&str, &str)]) -> String {
        let rows: String = pips.iter().map(|(a, b)| format!("{a},{b}\n")).collect();
        crate::py::sha256_hex(rows.as_bytes())
    }
    assert_eq!(
        fingerprint(super::lane_order::MCU_LANE_PIPS),
        "8ab341e351865a09c8f4edce71267c6457260a8aa0e950f6b356930e258f92af"
    );
    assert_eq!(
        fingerprint(MCU_LANE_PIPS),
        "521c6789b8d0dba9babb07ee7908aab032f0b356a288f35c568c37e15e930fe1"
    );
}
