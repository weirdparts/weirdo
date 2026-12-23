//! Ring-pad output CFG_IOMUX config (`io_emit.py`).

use super::{Bit, int32};
use crate::data::Data;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use std::collections::{BTreeSet, HashMap};

/// `io_emit.CELLS`: `(x, y, CFG_IOMUXn) -> {sel: (byte, mask)}` in `pips_io.csv` order.
pub type IoCells = HashMap<(i32, i32, String), IndexMap<i32, Bit>>;

const BLOCKS_PER_BANK: i32 = 6;
const PARK_OFFSET: i32 = 6;

/// `io_emit.load_io_cells` (reads `AGRV2K_DATA`'s `pips_io.csv`).
pub fn load_io_cells(data: &Data) -> Result<IoCells> {
    let table = data.chipdb_table("pips_io.csv")?;
    let mut cells: IoCells = HashMap::new();
    for row in table.rows() {
        if row.req("kind")? == "mux" && row.req("mux")?.starts_with("CFG_IOMUX") {
            let key = (
                int32(row.req("x")?)?,
                int32(row.req("y")?)?,
                row.req("mux")?.to_string(),
            );
            let value = super::bit(
                crate::py::int(row.req("byte")?)?,
                crate::py::int(row.req("mask")?)?,
            )?;
            cells
                .entry(key)
                .or_default()
                .insert(int32(row.req("sel")?)?, value);
        }
    }
    Ok(cells)
}

fn divmod(a: i32, b: i32) -> (i32, i32) {
    (a.div_euclid(b), a.rem_euclid(b))
}

/// `index_config`: `{iomux_index: feeder_rmux}` -> (set, clear) of `(bank, sel)`.
pub fn index_config(feeders: &IndexMap<i32, i32>) -> (BTreeSet<(i32, i32)>, BTreeSet<(i32, i32)>) {
    let mut sets = BTreeSet::new();
    let mut clears = BTreeSet::new();
    for (&index, &rmux) in feeders {
        let (bank, block) = divmod(index, BLOCKS_PER_BANK);
        let choice = rmux.div_euclid(4);
        clears.insert((bank, 7 * block + PARK_OFFSET));
        sets.insert((bank, 7 * block + (choice & 3)));
        sets.insert((bank, 7 * block + 4 + (choice >> 2)));
    }
    (sets, clears)
}

/// `slot_config`: outputs `(z, R)` -> (set, clear) of `(bank, sel)`.
pub fn slot_config(outputs: &[(i32, i32)]) -> (BTreeSet<(i32, i32)>, BTreeSet<(i32, i32)>) {
    let feeders: IndexMap<i32, i32> = outputs.iter().copied().collect();
    let (sets, mut clears) = index_config(&feeders);
    for &(z, rmux) in outputs {
        let (bank, block) = divmod(z, BLOCKS_PER_BANK);
        let choice = rmux.div_euclid(4);
        let selected = [7 * block + (choice & 3), 7 * block + 4 + (choice >> 2)];
        for offset in 0..6 {
            let sel = 7 * block + offset;
            if !selected.contains(&sel) {
                clears.insert((bank, sel));
            }
        }
        let (bank, block) = divmod(z + 4, BLOCKS_PER_BANK);
        clears.insert((bank, 7 * block + PARK_OFFSET));
    }
    (sets, clears)
}

/// `slot_config_bits`: `slot_config` resolved to cells at the N-1 tile `(nx, ny)`.
pub fn slot_config_bits(
    cells: &IoCells,
    nx: i32,
    ny: i32,
    outputs: &[(i32, i32)],
) -> Result<(BTreeSet<Bit>, BTreeSet<Bit>)> {
    let (sets, clears) = slot_config(outputs);
    let resolve = |pairs: &BTreeSet<(i32, i32)>| -> Result<BTreeSet<Bit>> {
        let mut out = BTreeSet::new();
        for &(bank, sel) in pairs {
            let Some(&cell) = cells
                .get(&(nx, ny, format!("CFG_IOMUX{bank}")))
                .and_then(|m| m.get(&sel))
            else {
                bail!(
                    "ring-pad CFG_IOMUX{bank} sel {sel} has no cell at the ({nx},{ny}) config tile; \
                     refusing to emit a partial pad configuration"
                );
            };
            out.insert(cell);
        }
        Ok(out)
    };
    Ok((resolve(&sets)?, resolve(&clears)?))
}
