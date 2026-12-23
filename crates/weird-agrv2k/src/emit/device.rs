//! Package selection (`device.py`): name, pin counts and the bond map.

use anyhow::{Result, bail};
use indexmap::IndexMap;
use std::path::Path;

/// `(name, package pins, bonded user pins, bond-map file)`.
const PACKAGES: &[(&str, usize, usize, &str)] = &[
    ("AGRV2KL100", 100, 79, "bondmap_L100.csv"),
    ("AGRV2KL64", 64, 49, "bondmap_L64.csv"),
    ("AGRV2KL48", 48, 34, "bondmap_L48.csv"),
    ("AGRV2KQ32", 32, 26, "bondmap_Q32.csv"),
];

/// A measured logic RMUX -> pad RMUX -> IOMUX path. The feeder selects
/// live in CFG_RMUX[feeder / 8] one tile west, except on the X14 boundary.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TopOutput {
    pub x: i32,
    pub z: i32,
    pub row: i32,
    pub source: i32,
    pub feeder: i32,
    pub selects: [i32; 2],
}

impl TopOutput {
    pub fn wires(self) -> [String; 3] {
        [
            format!("X{}Y{}_RMUX{:02}", self.x, self.row, self.source),
            format!("X{}Y13_RMUX{:02}", self.x, self.feeder),
            format!("X{}Y13_IOMUX{:02}", self.x, self.z),
        ]
    }
}

// Supra NATIVE routes and selector deltas, ag32-top-bank-2026-12-14.
// Each slot has a distinct feeder within its tile, including the two
// previously measured X19 paths. The two X14 codes use explicit cells.
fn top_output(x: i32, z: i32) -> Option<TopOutput> {
    let (row, source, feeder, selects) = match (x, z) {
        (20, 1) => (12, 62, 16, [1, 4]),
        (20, 2) => (12, 32, 8, [1, 4]),
        (20, 3) => (12, 2, 0, [1, 4]),
        (19, 0) => (9, 55, 8, [0, 4]),
        (19, 1) => (9, 19, 24, [0, 4]),
        (19, 2) => (12, 39, 20, [26, 27]),
        (19, 3) => (12, 9, 12, [26, 27]),
        (18, 0) => (12, 32, 8, [1, 4]),
        (18, 1) => (12, 75, 4, [26, 27]),
        (18, 2) => (12, 62, 16, [1, 4]),
        (18, 3) => (12, 39, 20, [26, 27]),
        (17, 0) => (12, 75, 4, [26, 27]),
        (17, 1) => (11, 69, 28, [24, 28]),
        (17, 2) => (12, 25, 0, [0, 3]),
        (17, 3) => (12, 62, 16, [1, 4]),
        (16, 0) => (11, 75, 4, [24, 28]),
        (16, 1) => (12, 25, 0, [0, 3]),
        (16, 2) => (12, 92, 24, [1, 4]),
        (16, 3) => (12, 32, 8, [1, 4]),
        (15, 0) => (12, 75, 4, [26, 27]),
        (15, 2) => (12, 55, 8, [0, 3]),
        (15, 3) => (12, 9, 12, [26, 27]),
        (14, 0) => (12, 32, 8, [1, 4]),
        (14, 2) => (12, 9, 12, [26, 27]),
        _ => return None,
    };
    Some(TopOutput {
        x,
        z,
        row,
        source,
        feeder,
        selects,
    })
}

/// Use the same bond maps for the CLI, routing graph and independent PCF
/// validation. A modified external map still has to match the placed BEL.
pub(super) fn large_bonds(device: &str) -> crate::csv::Table {
    crate::csv::Table::parse(match device {
        "AGRV2KL64" => include_str!("../../data/chipdb/bondmap_L64.csv"),
        "AGRV2KL100" => include_str!("../../data/chipdb/bondmap_L100.csv"),
        _ => "pin,x,y,z,edge",
    })
}

pub(crate) fn top_outputs(device: &str) -> IndexMap<String, TopOutput> {
    large_bonds(device)
        .rows()
        .filter_map(|row| {
            if row.s("edge") != "TOP" || row.s("y") != "13" {
                return None;
            }
            let route = top_output(row.s("x").parse().ok()?, row.s("z").parse().ok()?)?;
            Some((row.s("pin").to_owned(), route))
        })
        .collect()
}

/// Bottom and side output paths. See ag32-output-ring-2026-12-14 for
/// the reference images and the independently decoded mux settings.
#[derive(Clone, Copy)]
pub(crate) struct RingOutput {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub sx: i32,
    pub sy: i32,
    pub source: i32,
    pub feeder: i32,
    pub selects: [i32; 2],
}

impl RingOutput {
    pub fn wires(self) -> [String; 3] {
        [
            format!("X{}Y{}_RMUX{:02}", self.sx, self.sy, self.source),
            format!("X{}Y{}_RMUX{:02}", self.x, self.y, self.feeder),
            format!("X{}Y{}_IOMUX{:02}", self.x, self.y, self.z),
        ]
    }

    // The database omits two bottom tiles. Their cells follow the
    // same row pattern as X7 and X8, translated within each word line.
    pub fn config(self) -> (i32, i32, usize) {
        pad_config(self.x, self.y)
    }
}

pub(crate) fn pad_config(x: i32, y: i32) -> (i32, i32, usize) {
    match (x, y) {
        (1, 0) => (1, 0, 27),
        (6, 0) => (2, 0, 9),
        (7 | 8, 0) => (x - 6, 0, 0),
        (_, 0 | 13) => (x - 1, y, 0),
        _ => (x, y, 0),
    }
}

fn ring_output(x: i32, y: i32, z: i32) -> Option<RingOutput> {
    // Source row (bottom) or column (sides), source RMUX, local RMUX,
    // and the two local feeder bits. Each tile uses disjoint feeders.
    let (axis, source, feeder, selects) = match (x, y, z) {
        (0, 1, 0) => (4, 63, 24, [3, 4]),
        (0, 1, 2) => (4, 56, 12, [31, 32]),
        (0, 1, 3) => (4, 86, 18, [17, 19]),
        (0, 1, 4) => (4, 26, 0, [3, 5]),
        (0, 1, 5) => (4, 20, 30, [45, 46]),
        (0, 2, 0) => (4, 79, 6, [45, 47]),
        (0, 2, 1) => (2, 20, 30, [43, 46]),
        (0, 2, 2) => (4, 56, 12, [31, 32]),
        (0, 2, 3) => (1, 24, 36, [28, 33]),
        (0, 2, 4) => (4, 63, 24, [3, 4]),
        (0, 2, 5) => (4, 49, 0, [3, 4]),
        (0, 3, 0) => (4, 13, 18, [17, 18]),
        (0, 3, 1) => (1, 72, 42, [14, 19]),
        (0, 3, 2) => (4, 56, 12, [31, 32]),
        (0, 3, 3) => (4, 79, 6, [45, 47]),
        (0, 3, 4) => (4, 63, 24, [3, 4]),
        (0, 3, 5) => (1, 18, 36, [31, 32]),
        (0, 4, 4) => (1, 0, 36, [28, 32]),
        (0, 4, 5) => (1, 60, 42, [16, 18]),
        (1, 0, 0) => (2, 14, 16, [2, 4]),
        (1, 0, 1) => (3, 50, 4, [24, 27]),
        (1, 0, 2) => (3, 80, 12, [24, 27]),
        (1, 0, 3) => (2, 44, 24, [2, 4]),
        (6, 0, 0) => (3, 80, 12, [24, 27]),
        (6, 0, 3) => (3, 37, 16, [2, 3]),
        (7, 0, 0) => (3, 21, 28, [25, 28]),
        (7, 0, 1) => (1, 7, 8, [0, 3]),
        (7, 0, 3) => (4, 67, 24, [0, 4]),
        (8, 0, 0) => (3, 73, 0, [2, 3]),
        (8, 0, 1) => (3, 14, 20, [24, 27]),
        (8, 0, 2) => (1, 7, 8, [0, 3]),
        (8, 0, 3) => (4, 80, 12, [25, 27]),
        (17, 0, 0) => (4, 73, 0, [0, 4]),
        (17, 0, 1) => (1, 7, 8, [0, 3]),
        (17, 0, 2) => (3, 27, 4, [25, 28]),
        (18, 0, 0) => (4, 44, 28, [25, 27]),
        (18, 0, 1) => (1, 73, 0, [0, 3]),
        (19, 0, 1) => (3, 37, 16, [2, 3]),
        (19, 0, 3) => (3, 73, 0, [2, 3]),
        (20, 0, 0) => (1, 73, 0, [0, 3]),
        (20, 0, 2) => (2, 7, 8, [1, 3]),
        (22, 1, 0) => (18, 61, 18, [17, 18]),
        (22, 1, 2) => (19, 15, 24, [2, 4]),
        (22, 1, 3) => (18, 8, 12, [31, 32]),
        (22, 1, 4) => (18, 68, 30, [45, 46]),
        (22, 2, 3) => (18, 15, 24, [3, 4]),
        (22, 2, 5) => (19, 45, 30, [44, 47]),
        (22, 3, 0) => (18, 8, 12, [31, 32]),
        (22, 3, 1) => (18, 1, 0, [3, 4]),
        (22, 3, 2) => (18, 31, 6, [45, 47]),
        (22, 3, 3) => (18, 38, 18, [17, 19]),
        _ => return None,
    };
    let (sx, sy) = if y == 0 { (x, axis) } else { (axis, y) };
    Some(RingOutput {
        x,
        y,
        z,
        sx,
        sy,
        source,
        feeder,
        selects,
    })
}

pub(crate) fn ring_outputs(device: &str) -> IndexMap<String, RingOutput> {
    large_bonds(device)
        .rows()
        .filter_map(|row| {
            let pad = ring_output(
                row.s("x").parse().ok()?,
                row.s("y").parse().ok()?,
                row.s("z").parse().ok()?,
            )?;
            Some((row.s("pin").to_owned(), pad))
        })
        .collect()
}

/// Physical endpoints shared by L64 and L100. The left bank at X0Y4
/// uses the same last two wires and selector cells as L48 pins 25–28.
#[derive(Clone, Copy)]
pub(crate) enum PackageOutput {
    Top(TopOutput),
    Ring(RingOutput),
    Left { z: i32, source: i32, feeder: i32 },
}

impl PackageOutput {
    pub fn bel(self) -> String {
        match self {
            Self::Ring(pad) => format!("X{}Y{}_OPAD{}", pad.x, pad.y, pad.z),
            Self::Top(pad) => format!("X{}Y13_OPAD{}", pad.x, pad.z),
            Self::Left { z, .. } => format!("X0Y4_OPAD{z}"),
        }
    }

    pub fn wires(self) -> [String; 3] {
        match self {
            Self::Top(pad) => pad.wires(),
            Self::Ring(pad) => pad.wires(),
            Self::Left { z, source, feeder } => [
                format!("X4Y4_RMUX{source:02}"),
                format!("X0Y4_RMUX{feeder:02}"),
                format!("X0Y4_IOMUX{z:02}"),
            ],
        }
    }
}

fn left_outputs(device: &str) -> IndexMap<String, PackageOutput> {
    let feeds = crate::csv::Table::parse(include_str!("../../data/chipdb/padfeed_L48_left.csv"));
    large_bonds(device)
        .rows()
        .filter_map(|row| {
            if (row.s("edge"), row.s("x"), row.s("y")) != ("LEFT", "0", "4") {
                return None;
            }
            let feed = feeds.rows().find(|f| {
                f.s("iomux_z") == row.s("z")
                    && (
                        f.s("padtile_x"),
                        f.s("padtile_y"),
                        f.s("src_x"),
                        f.s("src_y"),
                    ) == ("0", "4", "4", "4")
            })?;
            let pad = PackageOutput::Left {
                z: row.s("z").parse().ok()?,
                source: feed.s("src_res").strip_prefix("RMUX")?.parse().ok()?,
                feeder: feed.s("padfeed_rmux").parse().ok()?,
            };
            Some((row.s("pin").to_owned(), pad))
        })
        .collect()
}

pub(crate) fn package_outputs(device: &str) -> IndexMap<String, PackageOutput> {
    top_outputs(device)
        .into_iter()
        .map(|(pin, pad)| (pin, PackageOutput::Top(pad)))
        .chain(left_outputs(device))
        .chain(
            ring_outputs(device)
                .into_iter()
                .map(|(pin, pad)| (pin, PackageOutput::Ring(pad))),
        )
        .collect()
}

pub fn fixed_output_pins(device: &str) -> Vec<u8> {
    let mut pins: Vec<u8> = package_outputs(device)
        .keys()
        .map(|pin| pin[4..].parse().unwrap())
        .collect();
    pins.sort_unstable();
    pins
}

pub fn left_output_pins(device: &str) -> Vec<u8> {
    left_outputs(device)
        .keys()
        .map(|pin| pin[4..].parse().unwrap())
        .collect()
}

/// Package lead numbers accepted for fixed-direction top-edge outputs.
pub fn top_output_pins(device: &str) -> Vec<u8> {
    top_outputs(device)
        .keys()
        .map(|pin| pin[4..].parse().unwrap())
        .collect()
}

/// L64 and L100 use a neutral pad frame and explicit package routes.
pub(crate) fn uses_large_package_pads(device: &str) -> bool {
    matches!(device, "AGRV2KL64" | "AGRV2KL100")
}

/// One AGRV2K package (`device.Device`).
#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub package_pin_count: usize,
    pub user_pin_count: usize,
    /// `PIN_n -> (x, y, z, edge)` in file order.
    pub bond_map: IndexMap<String, (i64, i64, i64, String)>,
}

impl Device {
    /// `device.get_device(name)`; the bond map is read from `chipdb`.
    pub fn get(name: &str, chipdb: &Path) -> Result<Device> {
        let name = if name.is_empty() { "AGRV2KL48" } else { name };
        let Some(&(_, package_pin_count, user_pin_count, file)) =
            PACKAGES.iter().find(|p| p.0 == name)
        else {
            bail!("unknown AGRV2K device {name:?}");
        };
        let mut bond_map = IndexMap::new();
        let path = chipdb.join(file);
        if path.exists() {
            let table = crate::csv::Table::read(&path)?;
            for r in table.rows() {
                bond_map.insert(
                    r.req("pin")?.to_string(),
                    (
                        crate::py::int(r.req("x")?)?,
                        crate::py::int(r.req("y")?)?,
                        crate::py::int(r.req("z")?)?,
                        r.req("edge")?.to_string(),
                    ),
                );
            }
        }
        Ok(Device {
            name: name.to_string(),
            package_pin_count,
            user_pin_count,
            bond_map,
        })
    }

    /// `Device.pin_to_pad(pin)`.
    pub fn pin_to_pad(&self, pin: &str) -> Option<&(i64, i64, i64, String)> {
        self.bond_map.get(pin)
    }
}
