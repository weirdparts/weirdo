//! Routing selector evidence (`routing_selectors.py`): the block-clean physical edge table, its
//! unanimous tile-relative translation, and the withdrawn (nonportable) translations.

use super::agdb::{self, Parser};
use anyhow::{Result, bail};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::path::Path;

#[derive(Default)]
pub struct U64Hasher(u64);

impl Hasher for U64Hasher {
    fn finish(&self) -> u64 {
        let mut x = self.0;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        x
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = value;
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<U64Hasher>>;
pub type FastSet<K> = HashSet<K, BuildHasherDefault<U64Hasher>>;

pub const BRAM_COLUMN: i64 = 13;

/// `is_bram_destination`: the four configurable BramTILEs, (13, 1..4).
pub fn is_bram_destination(dx: i64, dy: i64) -> bool {
    dx == BRAM_COLUMN && (1..5).contains(&dy)
}

/// Resource family names, interned to small ids.
#[derive(Default, Clone)]
pub struct Families {
    names: Vec<String>,
}

impl Families {
    pub fn id(&self, name: &str) -> Option<u8> {
        self.names.iter().position(|n| n == name).map(|i| i as u8)
    }
    pub fn intern(&mut self, name: &[u8]) -> Result<u8> {
        if let Some(i) = self.names.iter().position(|n| n.as_bytes() == name) {
            return Ok(i as u8);
        }
        if self.names.len() >= 255 {
            bail!("too many AGDB resource families");
        }
        self.names.push(String::from_utf8(name.to_vec())?);
        Ok((self.names.len() - 1) as u8)
    }
    pub fn name(&self, id: u8) -> &str {
        &self.names[id as usize]
    }
}

/// `(dx, dy, df, di, sf, sx, sy, si)` packed into a u64 (every field fits a byte).
pub type EdgeKey = u64;
/// `(df, di, sf, si, dx - sx, dy - sy)` packed into a u64.
pub type RelKey = u64;
pub type Pair = (u8, u8);

fn byte(v: i64) -> Option<u64> {
    (0..=255).contains(&v).then_some(v as u64)
}

fn offset(v: i64) -> Option<u64> {
    (-128..=127).contains(&v).then_some((v + 128) as u64)
}

/// Block-clean physical edge selector pairs (`clean_edge`).
#[derive(Default)]
pub struct CleanEdges {
    pub families: Families,
    pub map: FastMap<EdgeKey, Pair>,
}

#[allow(clippy::too_many_arguments)]
impl CleanEdges {
    pub fn key(
        &self,
        dx: i64,
        dy: i64,
        df: &str,
        di: i64,
        sf: &str,
        sx: i64,
        sy: i64,
        si: i64,
    ) -> Option<EdgeKey> {
        let df = u64::from(self.families.id(df)?);
        let sf = u64::from(self.families.id(sf)?);
        Some(
            byte(dx)? << 56
                | byte(dy)? << 48
                | df << 40
                | byte(di)? << 32
                | sf << 24
                | byte(sx)? << 16
                | byte(sy)? << 8
                | byte(si)?,
        )
    }

    pub fn get(
        &self,
        dx: i64,
        dy: i64,
        df: &str,
        di: i64,
        sf: &str,
        sx: i64,
        sy: i64,
        si: i64,
    ) -> Option<Pair> {
        self.key(dx, dy, df, di, sf, sx, sy, si)
            .and_then(|k| self.map.get(&k).copied())
    }

    pub fn contains(
        &self,
        dx: i64,
        dy: i64,
        df: &str,
        di: i64,
        sf: &str,
        sx: i64,
        sy: i64,
        si: i64,
    ) -> bool {
        self.get(dx, dy, df, di, sf, sx, sy, si).is_some()
    }

    pub fn rel_key(
        &self,
        df: &str,
        di: i64,
        sf: &str,
        si: i64,
        ox: i64,
        oy: i64,
    ) -> Option<RelKey> {
        let df = u64::from(self.families.id(df)?);
        let sf = u64::from(self.families.id(sf)?);
        Some(
            df << 40
                | byte(di)? << 32
                | sf << 24
                | byte(si)? << 16
                | offset(ox)? << 8
                | offset(oy)?,
        )
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// `routing_selectors.load_clean_edges`.
    pub fn load(chipdb: &Path) -> Result<CleanEdges> {
        let raw = agdb::payload(&chipdb.join("sel_edge_pairs.agdb"))?;
        let mut table = CleanEdges::default();
        table.map.reserve(700_000);
        let mut fam_cache: Vec<(Vec<u8>, u8)> = Vec::new();
        let mut fam = |table: &mut CleanEdges, name: &[u8]| -> Result<u64> {
            if let Some((_, id)) = fam_cache.iter().find(|(n, _)| n.as_slice() == name) {
                return Ok(u64::from(*id));
            }
            let id = table.families.intern(name)?;
            fam_cache.push((name.to_vec(), id));
            Ok(u64::from(id))
        };
        let mut failure: Option<anyhow::Error> = None;
        agdb::walk(&raw, &["clean_edge"], |_, p: &mut Parser| {
            p.expect(b'[')?;
            if p.raw_str()? != b"T" {
                bail!("invalid tagged AGDB sequence");
            }
            let mut key = 0u64;
            for field in 0..8 {
                p.expect(b',')?;
                let part = if field == 2 || field == 4 {
                    let name = p.raw_str()?;
                    fam(&mut table, name)?
                } else {
                    let v = p.int()?;
                    match byte(v) {
                        Some(b) => b,
                        None => bail!("clean_edge coordinate out of range: {v}"),
                    }
                };
                key |= part << (56 - 8 * field);
            }
            if p.comma()? {
                bail!("clean_edge key is not an 8-tuple");
            }
            p.expect(b']')?;
            p.expect(b',')?;
            p.expect(b'[')?;
            if p.raw_str()? != b"T" {
                bail!("invalid tagged AGDB sequence");
            }
            p.expect(b',')?;
            let lo = p.int()?;
            p.expect(b',')?;
            let hi = p.int()?;
            if p.comma()? {
                bail!("clean_edge value is not a pair");
            }
            p.expect(b']')?;
            let (Some(lo), Some(hi)) = (byte(lo), byte(hi)) else {
                bail!("clean_edge selector out of range")
            };
            if table.map.insert(key, (lo as u8, hi as u8)).is_some() && failure.is_none() {
                failure = Some(anyhow::anyhow!("duplicate AGDB key in clean_edge"));
            }
            Ok(())
        })?;
        if let Some(err) = failure {
            return Err(err);
        }
        Ok(table)
    }

    pub fn unpack(&self, key: EdgeKey) -> (i64, i64, &str, i64, &str, i64, i64, i64) {
        let f = |shift: u32| ((key >> shift) & 0xFF) as i64;
        (
            f(56),
            f(48),
            self.families.name(f(40) as u8),
            f(32),
            self.families.name(f(24) as u8),
            f(16),
            f(8),
            f(0),
        )
    }
}

/// `NONPORTABLE_RELATIVE_KEYS`.
pub const NONPORTABLE_RELATIVE_KEYS: [(&str, i64, &str, i64, i64, i64); 21] = [
    ("RMUX", 69, "RMUX", 15, 0, 0),
    ("RMUX", 46, "RMUX", 7, 0, 1),
    ("RMUX", 20, "RMUX", 27, 0, 3),
    ("RMUX", 59, "RMUX", 87, 0, 1),
    ("RMUX", 14, "RMUX", 3, 1, 0),
    ("RMUX", 8, "RMUX", 50, 0, 1),
    ("RMUX", 86, "RMUX", 69, 0, 0),
    ("RMUX", 57, "RMUX", 86, 0, 0),
    ("RMUX", 68, "RMUX", 87, 0, 0),
    ("RMUX", 74, "RMUX", 92, 0, -1),
    ("RMUX", 87, "RMUX", 93, 1, 0),
    ("RMUX", 87, "RMUX", 69, 0, 0),
    ("RMUX", 39, "RMUX", 33, 1, 0),
    ("RMUX", 83, "RMUX", 69, 0, -1),
    ("RMUX", 65, "RMUX", 85, 0, -1),
    ("RMUX", 54, "RMUX", 61, -1, 0),
    ("RMUX", 25, "RMUX", 31, -1, 0),
    ("RMUX", 7, "RMUX", 49, 0, 0),
    ("RMUX", 81, "RMUX", 92, 0, -1),
    ("RMUX", 58, "RMUX", 39, 0, -1),
    ("RMUX", 85, "RMUX", 68, -1, 0),
];

/// Unanimous tile-relative selectors (keys use the clean table's family ids).
pub struct Relative {
    pub map: FastMap<RelKey, Pair>,
    pub conflicts: FastSet<RelKey>,
}

/// `relative_edges`: LogicTile-derived unanimous relative keys; `bram_only` gives
/// `bram_relative_edges` (min_tiles=2).
pub fn relative_edges(clean: &CleanEdges, bram_only: bool) -> Relative {
    let mut relative: FastMap<RelKey, Pair> = FastMap::default();
    let mut conflicts: FastSet<RelKey> = FastSet::default();
    let mut tiles: FastMap<RelKey, FastSet<u64>> = FastMap::default();
    for (&key, &pair) in &clean.map {
        let dx = ((key >> 56) & 0xFF) as i64;
        let dy = ((key >> 48) & 0xFF) as i64;
        let sx = ((key >> 16) & 0xFF) as i64;
        let sy = ((key >> 8) & 0xFF) as i64;
        if bram_only {
            if !is_bram_destination(dx, dy) {
                continue;
            }
        } else if dx == BRAM_COLUMN {
            continue;
        }
        let rel = (key & 0x0000_FFFF_FF00_0000)
            | (key & 0xFF) << 16
            | ((dx - sx + 128) as u64) << 8
            | (dy - sy + 128) as u64;
        match relative.get(&rel) {
            Some(&existing) if existing != pair => {
                conflicts.insert(rel);
            }
            Some(_) => {}
            None => {
                relative.insert(rel, pair);
            }
        }
        if bram_only {
            tiles.entry(rel).or_default().insert((dx << 8 | dy) as u64);
        }
    }
    for (df, di, sf, si, ox, oy) in NONPORTABLE_RELATIVE_KEYS {
        if let Some(k) = clean.rel_key(df, di, sf, si, ox, oy)
            && relative.contains_key(&k)
        {
            conflicts.insert(k);
        }
    }
    for k in &conflicts {
        relative.remove(k);
    }
    if bram_only {
        relative.retain(|k, _| tiles.get(k).map_or(0, |t| t.len()) >= 2);
    }
    Relative {
        map: relative,
        conflicts,
    }
}

/// `rmux_identity_conflicts`: exact-coordinate RMUX translations whose codeword names another
/// exact RMUX source at that destination.
pub fn rmux_identity_conflicts(clean: &CleanEdges, relative: &Relative) -> FastSet<EdgeKey> {
    let Some(rmux) = clean.families.id("RMUX").map(u64::from) else {
        return FastSet::default();
    };
    let mut by_selector: FastMap<u64, Vec<(u64, i64, i64)>> = FastMap::default();
    for (&key, &(a, b)) in &relative.map {
        let df = (key >> 40) & 0xFF;
        let sf = (key >> 24) & 0xFF;
        if df == rmux && sf == rmux {
            let di = (key >> 32) & 0xFF;
            let si = (key >> 16) & 0xFF;
            let ox = ((key >> 8) & 0xFF) as i64 - 128;
            let oy = (key & 0xFF) as i64 - 128;
            let (lo, hi) = (a.min(b) as u64, a.max(b) as u64);
            by_selector
                .entry(di << 16 | lo << 8 | hi)
                .or_default()
                .push((si, ox, oy));
        }
    }
    let mut conflicts = FastSet::default();
    for (&exact, &(a, b)) in &clean.map {
        let dx = ((exact >> 56) & 0xFF) as i64;
        let dy = ((exact >> 48) & 0xFF) as i64;
        if dx == BRAM_COLUMN || (exact >> 40) & 0xFF != rmux || (exact >> 24) & 0xFF != rmux {
            continue;
        }
        let di = (exact >> 32) & 0xFF;
        let (lo, hi) = (a.min(b) as u64, a.max(b) as u64);
        let Some(candidates) = by_selector.get(&(di << 16 | lo << 8 | hi)) else {
            continue;
        };
        for &(si, ox, oy) in candidates {
            let (sx, sy) = (dx - ox, dy - oy);
            // A proposed source outside the byte range cannot be in clean_edge, so it is a conflict
            // that no lookup can reach; it is kept out of the packed set.
            let (Some(sx), Some(sy)) = (byte(sx), byte(sy)) else {
                continue;
            };
            let proposed = (exact & 0xFFFF_FFFF_FF00_0000) | sx << 16 | sy << 8 | si;
            if !clean.map.contains_key(&proposed) {
                conflicts.insert(proposed);
            }
        }
    }
    conflicts
}

/// `_WIRE.fullmatch`: `X(-?\d+)Y(-?\d+)_([A-Za-z]+)(\d+)`.
pub fn full_wire(text: &str) -> Option<(i64, i64, &str, i64)> {
    let rest = text.strip_prefix('X')?;
    let (x, rest) = signed_prefix(rest)?;
    let rest = rest.strip_prefix('Y')?;
    let (y, rest) = signed_prefix(rest)?;
    let rest = rest.strip_prefix('_')?;
    let letters = rest.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
    if letters == 0 {
        return None;
    }
    let (family, digits) = rest.split_at(letters);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((x, y, family, digits.parse().ok()?))
}

fn signed_prefix(text: &str) -> Option<(i64, &str)> {
    let negative = text.starts_with('-');
    let body = if negative { &text[1..] } else { text };
    let n = body.bytes().take_while(|b| b.is_ascii_digit()).count();
    if n == 0 {
        return None;
    }
    let value: i64 = body[..n].parse().ok()?;
    Some((if negative { -value } else { value }, &body[n..]))
}

/// `nonportable_translation`.
pub fn nonportable_translation(
    clean: &CleanEdges,
    identity_conflicts: &FastSet<EdgeKey>,
    source: &str,
    destination: &str,
) -> bool {
    let (Some((sx, sy, sf, si)), Some((dx, dy, df, di))) =
        (full_wire(source), full_wire(destination))
    else {
        return false;
    };
    let exact = clean.key(dx, dy, df, di, sf, sx, sy, si);
    if exact.is_some_and(|k| clean.map.contains_key(&k)) {
        return false;
    }
    let relative = (df, di, sf, si, dx - sx, dy - sy);
    if NONPORTABLE_RELATIVE_KEYS.contains(&relative) {
        return true;
    }
    if sf != "RMUX" || df != "RMUX" {
        return false;
    }
    exact.is_some_and(|k| identity_conflicts.contains(&k))
}
