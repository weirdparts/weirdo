//! The closed-form LUT-init bit map (`physmap.py`) and direct-D site profiles
//! (`slice_profiles.py`).

use crate::options::Options;
use anyhow::{Result, bail};
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub type Site = (i64, i64, i64);

fn zblock(z: i64) -> i64 {
    if z < 8 { z } else { z + 1 }
}

fn numerator(x: i64, y: i64, z: i64) -> i64 {
    779736 - y * 63104 - x * 36 + zblock(z) * 3712
}

pub fn init0_byte(x: i64, y: i64, z: i64) -> i64 {
    let b = numerator(x, y, z).div_euclid(8);
    if x < 13 { b + 18 } else { b }
}

const PERM: [[u8; 4]; 2] = [[0x40, 0x08, 0x20, 0x10], [0x20, 0x10, 0x40, 0x08]];

/// `init_bit_pos(x, y, z, b)`: the `(byte, mask)` of LUT-init bit `b`.
pub fn init_bit_pos(x: i64, y: i64, z: i64, b: i64) -> (usize, u8) {
    let g = b.div_euclid(4);
    let phase = numerator(x, y, z).rem_euclid(8);
    let mut byte = init0_byte(x, y, z) + g * 116;
    let perm = PERM[g.rem_euclid(2) as usize][b.rem_euclid(4) as usize];
    let mut bit = (8 - perm.leading_zeros() as i64) - 1 - phase;
    if bit < 0 {
        byte += 1;
        bit += 8;
    }
    (byte as usize, 1u8 << bit)
}

static SLICE_SITE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap());

/// `slice_profiles.direct_d_sites`.
pub fn direct_d_sites(options: &Options) -> Result<BTreeSet<Site>> {
    if !options.enabled("AGRV2K_DIRECT_D") {
        return Ok(BTreeSet::new());
    }
    let raw = options.raw("AGRV2K_DIRECT_D_SITES").unwrap_or("");
    if raw.is_empty() {
        return Ok((4..8).map(|z| (14, 11, z)).collect());
    }
    let mut sites = BTreeSet::new();
    for token in raw.split(';') {
        let Some(caps) = SLICE_SITE.captures(token.trim()) else {
            bail!(
                "invalid AGRV2K_DIRECT_D_SITES token {}",
                super::pyval::repr_str(token)
            );
        };
        let n = |i: usize| caps[i].parse::<i64>().unwrap_or(i64::MAX);
        sites.insert((n(1), n(2), n(3)));
    }
    Ok(sites)
}

/// `slice_profiles.direct_d_arch_sites`.
pub fn direct_d_arch_sites(options: &Options) -> Result<BTreeSet<Site>> {
    let mut sites = direct_d_sites(options)?;
    if options
        .raw("AGRV2K_DIRECT_D_COMB_F2")
        .is_some_and(|v| !v.is_empty())
    {
        let c = options.coordinates("AGRV2K_DIRECT_D_COMB_F2", 3)?;
        sites.remove(&(c[0], c[1], c[2]));
    }
    Ok(sites)
}
