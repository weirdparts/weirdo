//! nextpnr's `FastBels`: bels by cell type or bucket, gridded by tile.

use super::PlaceArch;
use crate::collections::Dict;
use crate::device::BelId;
use crate::id::Id;
use std::sync::Arc;

/// `[x][y]` lists of bels.
pub type FastBelsData = Vec<Vec<Vec<BelId>>>;

/// Lazily built bel grids per cell type and per bel bucket.
pub struct FastBels {
    check_bel_available: bool,
    min_bels_for_grid_pick: i32,
    cell_types: Dict<Id, (Arc<FastBelsData>, i32)>,
    buckets: Dict<Id, (Arc<FastBelsData>, i32)>,
}

impl FastBels {
    /// Empty; `min_bels_for_grid_pick < 0` disables collapsing rare types to `(0, 0)`.
    pub fn new(check_bel_available: bool, min_bels_for_grid_pick: i32) -> Self {
        FastBels {
            check_bel_available,
            min_bels_for_grid_pick,
            cell_types: Dict::new(),
            buckets: Dict::new(),
        }
    }

    fn build<A: PlaceArch + ?Sized>(
        &self,
        arch: &A,
        matches: impl Fn(BelId) -> bool,
    ) -> (Arc<FastBelsData>, i32) {
        let ctx = arch.ctx();
        let n = ctx.dev.bels.len();
        let count = (0..n).filter(|&b| matches(BelId(b as u32))).count() as i32;
        let mut data: FastBelsData = Vec::new();
        for b in 0..n {
            let bel = BelId(b as u32);
            if self.check_bel_available && !arch.check_bel_avail(bel) {
                continue;
            }
            if !matches(bel) {
                continue;
            }
            let mut loc = ctx.bel_location(bel);
            if self.min_bels_for_grid_pick >= 0 && count < self.min_bels_for_grid_pick {
                loc.x = 0;
                loc.y = 0;
            }
            let (x, y) = (loc.x as usize, loc.y as usize);
            if data.len() < x + 1 {
                data.resize(x + 1, Vec::new());
            }
            if data[x].len() < y + 1 {
                data[x].resize(y + 1, Vec::new());
            }
            data[x][y].push(bel);
        }
        (Arc::new(data), count)
    }

    /// Index the bels valid for `cell_type`.
    pub fn add_cell_type<A: PlaceArch + ?Sized>(&mut self, arch: &A, cell_type: Id) {
        if self.cell_types.contains_key(&cell_type) {
            return;
        }
        let entry = self.build(arch, |bel| arch.is_valid_bel_for_cell_type(cell_type, bel));
        self.cell_types.insert(cell_type, entry);
    }

    /// Index the bels in `bucket`.
    pub fn add_bel_bucket<A: PlaceArch + ?Sized>(&mut self, arch: &A, bucket: Id) {
        if self.buckets.contains_key(&bucket) {
            return;
        }
        let entry = self.build(arch, |bel| arch.bel_bucket_for_bel(bel) == bucket);
        self.buckets.insert(bucket, entry);
    }

    /// The grid for `cell_type` and the number of bels that could ever take it.
    pub fn for_cell_type<A: PlaceArch + ?Sized>(
        &mut self,
        arch: &A,
        cell_type: Id,
    ) -> (Arc<FastBelsData>, i32) {
        self.add_cell_type(arch, cell_type);
        let (d, n) = self.cell_types.get(&cell_type).unwrap();
        (d.clone(), *n)
    }

    /// The grid for `bucket` and its size.
    pub fn for_bel_bucket<A: PlaceArch + ?Sized>(
        &mut self,
        arch: &A,
        bucket: Id,
    ) -> (Arc<FastBelsData>, i32) {
        self.add_bel_bucket(arch, bucket);
        let (d, n) = self.buckets.get(&bucket).unwrap();
        (d.clone(), *n)
    }
}
