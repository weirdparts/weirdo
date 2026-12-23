//! The logic-tile selector cell map (`sel_byteexact.load_pips`, `pips_full.csv`).

use crate::data::Data;
use anyhow::{Result, anyhow};
use indexmap::{Equivalent, IndexMap};
use std::hash::{Hash, Hasher};

/// `(x, y, mux, sel)`.
pub type CellKey = (i32, i32, String, i32);
/// `(x, y, mux)`.
pub type GroupKey = (i32, i32, String);
/// A configuration cell: `(byte, mask)`.
pub type Bit = (usize, u8);

/// The hasher of the large chipdb maps.
pub type FastHash = rustc_hash::FxBuildHasher;

/// `cell_map` and `mux_groups`, in the insertion order of the Python dicts.
#[derive(Clone, Default)]
pub struct CellMap {
    pub cells: IndexMap<CellKey, Bit, FastHash>,
    pub groups: IndexMap<GroupKey, IndexMap<i32, Bit>, FastHash>,
}

/// A borrowed [`CellKey`], hashing exactly like the owned key.
struct CellRef<'a>(i32, i32, &'a str, i32);

impl Hash for CellRef<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.0, self.1, self.2, self.3).hash(state);
    }
}

struct GroupRef<'a>(i32, i32, &'a str);

impl Hash for GroupRef<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.0, self.1, self.2).hash(state);
    }
}

impl Equivalent<GroupKey> for GroupRef<'_> {
    fn equivalent(&self, key: &GroupKey) -> bool {
        self.0 == key.0 && self.1 == key.1 && self.2 == key.2
    }
}

impl Equivalent<CellKey> for CellRef<'_> {
    fn equivalent(&self, key: &CellKey) -> bool {
        self.0 == key.0 && self.1 == key.1 && self.2 == key.2 && self.3 == key.3
    }
}

impl CellMap {
    pub fn load(data: &Data) -> Result<CellMap> {
        let table = data.table(&data.chipdb_path("pips_full.csv"))?;
        let column = |name: &str| {
            table
                .column(name)
                .ok_or_else(|| anyhow!("pips_full.csv has no {name:?} column"))
        };
        let (x_at, y_at, mux_at, sel_at, byte_at, mask_at) = (
            column("x")?,
            column("y")?,
            column("mux")?,
            column("sel")?,
            column("byte")?,
            column("mask")?,
        );
        let mut map = CellMap::default();
        map.cells.reserve(table.len());
        for row in table.rows() {
            let field = |at: usize| {
                row.field(at)
                    .ok_or_else(|| anyhow!("short row in pips_full.csv"))
            };
            let x = crate::py::int(field(x_at)?)? as i32;
            let y = crate::py::int(field(y_at)?)? as i32;
            let mux = field(mux_at)?;
            let sel = crate::py::int(field(sel_at)?)? as i32;
            let bit = (
                crate::py::int(field(byte_at)?)? as usize,
                crate::py::int(field(mask_at)?)? as u8,
            );
            map.cells.insert((x, y, mux.to_string(), sel), bit);
            match map.groups.get_mut(&GroupRef(x, y, mux)) {
                Some(group) => {
                    group.insert(sel, bit);
                }
                None => {
                    map.groups
                        .insert((x, y, mux.to_string()), IndexMap::from([(sel, bit)]));
                }
            }
        }
        Ok(map)
    }

    pub fn get(&self, x: i32, y: i32, mux: &str, sel: i32) -> Option<Bit> {
        self.cells.get(&CellRef(x, y, mux, sel)).copied()
    }
}
