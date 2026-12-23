//! Open BRAM configuration emitter (`bram_emit.py`).

use super::pint::PInt;
use crate::cells::Bit;
use crate::data::Data;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const SUPPORTED_DIRECT_WIDTH_CODES: [i64; 5] = [0b00000, 0b01000, 0b01100, 0b01110, 0b01111];
pub const EXPERIMENTAL_DIRECT_WIDTH_CODES: [i64; 1] = [0b10000];

/// `EXPERIMENTAL_FIELDS`: name -> (mux, width bits, legal values), in dict order.
pub const EXPERIMENTAL_FIELDS: [(&str, &str, usize, &[i64]); 7] = [
    ("PACKEDMODE", "CFG_PACKEDMODE", 1, &[0, 1]),
    ("DLYTIME", "CFG_DLYTIME", 2, &[0, 1, 2, 3]),
    ("PORTA_OUTREG", "CFG_SELOUT_A", 1, &[0, 1]),
    ("PORTB_OUTREG", "CFG_SELOUT_B", 1, &[0, 1]),
    ("PORTA_WRITETHRU", "CFG_SEL_WRITHU_A", 1, &[0, 1]),
    ("PORTB_WRITETHRU", "CFG_SEL_WRITHU_B", 1, &[0, 1]),
    ("RSEN_DLY", "CFG_RSEN_DLY", 2, &[0, 1, 2]),
];

pub const BOARD_PROVEN_CONFIG_FIELDS: [&str; 4] = [
    "PORTA_OUTREG",
    "PORTB_OUTREG",
    "PORTA_WRITETHRU",
    "PORTB_WRITETHRU",
];

pub const OWNED_MUXES: [&str; 12] = [
    "INIT_VAL",
    "CFG_DWSEL_A",
    "CFG_DWSEL_B",
    "CFG_CLKMODE",
    "CFG_PORTA_CLKIN_EN",
    "CFG_PORTA_CLKOUT_EN",
    "CFG_PORTA_RSTIN_EN",
    "CFG_PORTA_RSTOUT_EN",
    "CFG_PORTB_CLKIN_EN",
    "CFG_PORTB_CLKOUT_EN",
    "CFG_PORTB_RSTIN_EN",
    "CFG_PORTB_RSTOUT_EN",
];

pub const PORT_ENABLE_NAMES: [&str; 8] = [
    "PORTA_CLKIN_EN",
    "PORTA_CLKOUT_EN",
    "PORTA_RSTIN_EN",
    "PORTA_RSTOUT_EN",
    "PORTB_CLKIN_EN",
    "PORTB_CLKOUT_EN",
    "PORTB_RSTIN_EN",
    "PORTB_RSTOUT_EN",
];

pub const BYTEEN_BOARD_PROVEN_TILES: [(i32, i32); 1] = [(13, 4)];

fn board_proven(name: &str) -> bool {
    BOARD_PROVEN_CONFIG_FIELDS.contains(&name)
}

/// `bram_emit` module state: the BRAM/PLL cell table and derived sets.
pub struct BramEmit {
    /// `CELLS`: (x, y, mux) -> {sel: (byte, mask)}.
    pub cells: IndexMap<(i32, i32, String), IndexMap<i32, Bit>>,
    /// `BYTEEN_GND_TIE`: (x, y) -> [low lane, high lane].
    pub byteen_gnd_tie: HashMap<(i32, i32), [Bit; 2]>,
    pub configurable_tiles: BTreeSet<(i32, i32)>,
}

fn int(text: &str) -> Result<i64> {
    crate::py::int(text)
}

fn bit(byte: &str, mask: &str) -> Result<Bit> {
    let mask = int(mask)?;
    if !(0..=255).contains(&mask) {
        bail!("cell mask {mask} is not a byte mask");
    }
    Ok((int(byte)? as usize, mask as u8))
}

impl BramEmit {
    pub fn load(data: &Data) -> Result<BramEmit> {
        let table = data.table(&data.engine.join("pips_bram_pll.csv"))?;
        let mut cells: IndexMap<(i32, i32, String), IndexMap<i32, Bit>> = IndexMap::new();
        for row in table.rows() {
            cells
                .entry((
                    int(row.req("x")?)? as i32,
                    int(row.req("y")?)? as i32,
                    row.req("mux")?.to_string(),
                ))
                .or_default()
                .insert(
                    int(row.req("sel")?)? as i32,
                    bit(row.req("byte")?, row.req("mask")?)?,
                );
        }
        let mut lanes: IndexMap<(i32, i32), BTreeMap<usize, Bit>> = IndexMap::new();
        if let Ok(table) = data.table(&data.package_chipdb.join("bram_cell.csv")) {
            for row in table.rows() {
                if row.get("mux") != Some("CFG_KMUX") {
                    continue;
                }
                let sel = int(row.req("sel")?)?;
                for (lane, s) in [(0usize, 17), (1, 26)] {
                    if sel == s {
                        lanes
                            .entry((int(row.req("x")?)? as i32, int(row.req("y")?)? as i32))
                            .or_default()
                            .insert(lane, bit(row.req("byte")?, row.req("mask")?)?);
                    }
                }
            }
        }
        let byteen_gnd_tie = lanes
            .into_iter()
            .filter(|(_, lanes)| lanes.len() == 2)
            .map(|(tile, lanes)| (tile, [lanes[&0], lanes[&1]]))
            .collect();
        let tiles: BTreeSet<(i32, i32)> = cells.keys().map(|(x, y, _)| (*x, *y)).collect();
        let configurable_tiles = tiles
            .into_iter()
            .filter(|&(x, y)| {
                OWNED_MUXES
                    .iter()
                    .all(|mux| cells.contains_key(&(x, y, mux.to_string())))
            })
            .collect();
        Ok(BramEmit {
            cells,
            byteen_gnd_tie,
            configurable_tiles,
        })
    }

    fn cell(&self, x: i32, y: i32, mux: &str, sel: i32) -> Option<Bit> {
        self.cells
            .get(&(x, y, mux.to_string()))
            .and_then(|sels| sels.get(&sel))
            .copied()
    }

    /// `byteen_gnd_ties`.
    pub fn byteen_gnd_ties(
        &self,
        x: i32,
        y: i32,
        mask_low: bool,
        mask_high: bool,
    ) -> Result<BTreeSet<Bit>> {
        let Some(site) = self.byteen_gnd_tie.get(&(x, y)) else {
            bail!(
                "no decoded ByteEn gnd-tie for BramTILE X{x}Y{y}; refusing to emit a byte \
                 mask that would silently leave both bytes writable"
            );
        };
        let mut out = BTreeSet::new();
        if mask_low {
            out.insert(site[0]);
        }
        if mask_high {
            out.insert(site[1]);
        }
        Ok(out)
    }

    /// `owned_surface`.
    pub fn owned_surface(
        &self,
        x: i32,
        y: i32,
        experimental: bool,
        board_proven_on: bool,
    ) -> BTreeSet<Bit> {
        let mut muxes: Vec<&str> = OWNED_MUXES.to_vec();
        for (name, mux, _, _) in EXPERIMENTAL_FIELDS {
            if (board_proven_on && board_proven(name)) || (experimental && !board_proven(name)) {
                muxes.push(mux);
            }
        }
        self.cells
            .iter()
            .filter(|((cx, cy, mux), _)| (*cx, *cy) == (x, y) && muxes.contains(&mux.as_str()))
            .flat_map(|(_, sels)| sels.values().copied())
            .collect()
    }

    /// `emit`: the (byte, mask) set to OR in for one BRAM cell.
    #[allow(clippy::too_many_arguments)]
    pub fn emit(
        &self,
        x: i32,
        y: i32,
        width: i64,
        clkmode: i64,
        init_val: &PInt,
        enables: &[(String, i64)],
        width_b: i64,
        experimental: &[(String, i64)],
        allow_experimental: bool,
        allow_board_proven: bool,
    ) -> Result<BTreeSet<Bit>> {
        let mut unknown: Vec<&str> = experimental
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| !EXPERIMENTAL_FIELDS.iter().any(|field| field.0 == *name))
            .collect();
        unknown.sort();
        if !unknown.is_empty() {
            bail!(
                "unsupported experimental BRAM field(s): {}",
                unknown.join(", ")
            );
        }
        let value = |name: &str| {
            experimental
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| *v)
                .unwrap_or(0)
        };
        let mut requested: Vec<&str> = EXPERIMENTAL_FIELDS
            .iter()
            .map(|f| f.0)
            .filter(|name| value(name) != 0)
            .collect();
        requested.sort();
        let mut rows: Vec<String> = requested.iter().map(|s| s.to_string()).collect();
        if EXPERIMENTAL_DIRECT_WIDTH_CODES.contains(&width) {
            rows.push("PORTA_WIDTH=10000".into());
        }
        if EXPERIMENTAL_DIRECT_WIDTH_CODES.contains(&width_b) {
            rows.push("PORTB_WIDTH=10000".into());
        }
        let board_proven_only = !rows.is_empty() && rows.iter().all(|row| board_proven(row));
        let board_proven_admitted = board_proven_only && allow_board_proven;
        if !rows.is_empty() && !allow_experimental && !board_proven_admitted {
            bail!("experimental BRAM config requires AGRV2K_BRAM_EXPERIMENTAL_CONFIG");
        }
        validate_width_code(width, "A", allow_experimental)?;
        validate_width_code(width_b, "B", allow_experimental)?;
        if rows.len() > 1 && !board_proven_only {
            bail!(
                "at most one B4 experimental config row may be selected per BRAM cell: {}",
                rows.join(", ")
            );
        }
        if (allow_experimental || board_proven_admitted) && (x != 13 || !(1..=4).contains(&y)) {
            bail!("experimental BRAM config is scoped to BramTILE X13Y1..Y4");
        }
        for (name, _, _, legal) in EXPERIMENTAL_FIELDS {
            if !legal.contains(&value(name)) {
                bail!("unsupported experimental BRAM {name} value {}", value(name));
            }
        }
        if !self.configurable_tiles.contains(&(x, y)) {
            let tiles: Vec<String> = self
                .configurable_tiles
                .iter()
                .map(|(a, b)| format!("({a}, {b})"))
                .collect();
            bail!(
                "BramTILE X{x}Y{y} has no decoded configuration surface in pips_bram_pll.csv \
                 (tiles with a complete surface: [{}]); refusing to emit a BRAM whose \
                 INIT/width/clock/enable fields would all be silently absent",
                tiles.join(", ")
            );
        }
        let mut unknown_enables: Vec<&str> = enables
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| !PORT_ENABLE_NAMES.contains(name))
            .collect();
        unknown_enables.sort();
        unknown_enables.dedup();
        if !unknown_enables.is_empty() {
            let mut names = PORT_ENABLE_NAMES.to_vec();
            names.sort();
            bail!(
                "unsupported BRAM port-enable field(s) {}; supported: {}",
                unknown_enables.join(", "),
                names.join(", ")
            );
        }
        let mut out = BTreeSet::new();
        let mut put = |mux: &str, sel: i32| -> Result<()> {
            let Some(bit) = self.cell(x, y, mux, sel) else {
                bail!(
                    "BRAM {mux} sel {sel} has no decoded cell at BramTILE X{x}Y{y} \
                     (pips_bram_pll.csv); refusing to emit a config that would silently leave \
                     the default in place"
                );
            };
            out.insert(bit);
            Ok(())
        };
        if !init_val.is_zero() {
            if init_val.negative {
                bail!("negative BRAM INIT_VAL is not supported");
            }
            for k in 0..9216 {
                if init_val.bit(k) {
                    put("INIT_VAL", k as i32)?;
                }
            }
        }
        for k in 0..5 {
            if (width >> k) & 1 != 0 {
                put("CFG_DWSEL_A", k)?;
            }
            if (width_b >> k) & 1 != 0 {
                put("CFG_DWSEL_B", k)?;
            }
        }
        for k in 0..2 {
            if (clkmode >> k) & 1 != 0 {
                put("CFG_CLKMODE", k)?;
            }
        }
        for (name, v) in enables {
            if *v != 0 {
                put(&format!("CFG_{name}"), 0)?;
            }
        }
        if allow_experimental || board_proven_admitted {
            for (name, mux, bits, _) in EXPERIMENTAL_FIELDS {
                for b in 0..bits {
                    if (value(name) >> b) & 1 != 0 {
                        if self.cell(x, y, mux, b as i32).is_none() {
                            bail!(
                                "experimental BRAM {name} bit {b} has no decoded cell at BramTILE \
                                 X{x}Y{y} ({mux}); refusing to emit a config that would silently \
                                 leave the default in place"
                            );
                        }
                        put(mux, b as i32)?;
                    }
                }
            }
        }
        Ok(out)
    }
}

fn validate_width_code(width: i64, port: &str, allow_experimental: bool) -> Result<()> {
    if SUPPORTED_DIRECT_WIDTH_CODES.contains(&width)
        || (allow_experimental && EXPERIMENTAL_DIRECT_WIDTH_CODES.contains(&width))
    {
        return Ok(());
    }
    let supported: Vec<String> = SUPPORTED_DIRECT_WIDTH_CODES
        .iter()
        .map(|c| format!("{c:05b}"))
        .collect();
    let suffix = if width == 0b10000 {
        "; 32/36-bit memories require the unrecovered packed dual-half lowering"
    } else {
        ""
    };
    bail!(
        "unsupported BRAM PORT{port}_WIDTH code {width:05b}; supported direct codes are {}{suffix}",
        supported.join(", ")
    )
}
