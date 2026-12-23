//! The from-scratch design-neutral base image (`default_frame.py`) and the canonical feature
//! map (`agasc.load_feature_map`).

use super::tables::BORDER_NAMED_CONFIG;
use crate::data::Data;
use crate::options::Options;
use crate::py;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};

pub const RAW_LEN: usize = 99936;
pub const CRC_OFFSET: usize = RAW_LEN - 4;
const BODY_START: usize = crate::pll::PREAMBLE_LENGTH;
const WORD_LINE_BYTES: usize = 116;
const FRAMING_COLUMN: usize = 58;
const FRAMING_NIBBLE: u8 = 0x0F;
const RESERVED_RESET_BYTE: u8 = 0xFF;
const RESERVED_RECTANGLES: [((usize, usize), (usize, usize)); 4] = [
    ((0, 498), (59, 115)),
    ((0, 22), (36, 59)),
    ((0, 22), (0, 4)),
    ((838, 860), (0, 4)),
];
const RESERVED_SELECTOR_FAMILIES: [&str; 4] =
    ["CFG_RMUX", "CFG_IMUX", "CFG_SEAMMUX", "CFG_CTRLMUX"];

/// `HEADER`: DEVICE_ID 0x40200001 | max_index 0x0000ffff, big-endian.
pub fn header() -> Vec<u8> {
    vec![0x40, 0x20, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xFF]
}

/// One-to-one canonical maps between physical cells and `(x, y, feature)` names.
type Feature = (i32, i32, String);

pub struct FeatureMap {
    pub by_feature: IndexMap<(i32, i32, String), (usize, u8), crate::cells::FastHash>,
}

struct FeatureRef<'a>(i32, i32, &'a str);

impl std::hash::Hash for FeatureRef<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (self.0, self.1, self.2).hash(state);
    }
}

impl indexmap::Equivalent<Feature> for FeatureRef<'_> {
    fn equivalent(&self, key: &Feature) -> bool {
        self.0 == key.0 && self.1 == key.1 && self.2 == key.2
    }
}

impl FeatureMap {
    pub fn get(&self, x: i32, y: i32, feature: &str) -> Option<(usize, u8)> {
        self.by_feature.get(&FeatureRef(x, y, feature)).copied()
    }
}

const SOURCES: [(&str, &str, Option<&str>); 5] = [
    ("slice_cfg.csv", "feature", None),
    ("bram_cell.csv", "mux", Some("sel")),
    ("pips_io.csv", "mux", Some("sel")),
    ("pips_mcuedge.csv", "mux", Some("sel_index")),
    ("pips_full.csv", "mux", Some("sel")),
];

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'[' | b']'))
}

/// `agasc.load_feature_map(chipdb_root)`; earlier sources name a shared cell canonically
/// (lowest `(priority, x, y, name)` among a cell's aliases).
fn field<'a>(row: &crate::csv::Row<'a>, at: Option<usize>, column: &str) -> Result<&'a str> {
    at.and_then(|at| row.field(at))
        .ok_or_else(|| anyhow::anyhow!("csv row has no field {column:?}"))
}

pub fn load_feature_map(data: &Data) -> Result<FeatureMap> {
    // Per physical bit, in first-seen order: the canonical alias so far.
    let mut order: Vec<(usize, u8)> = Vec::new();
    let mut canonical: HashMap<(usize, u8), (usize, Feature), crate::cells::FastHash> =
        HashMap::default();
    // Per feature: (first-seen sequence, its bit, whether it named a second bit).
    let mut feature_bits: IndexMap<Feature, (usize, (usize, u8), bool), crate::cells::FastHash> =
        IndexMap::default();
    let mut name = String::new();
    for (priority, (filename, name_column, index_column)) in SOURCES.iter().enumerate() {
        let table = data.table(&data.chipdb_path(filename))?;
        let name_at = table.column(name_column);
        let index_at = index_column.map(|column| table.column(column));
        let (x_at, y_at, byte_at, mask_at) = (
            table.column("x"),
            table.column("y"),
            table.column("byte"),
            table.column("mask"),
        );
        for row in table.rows() {
            name.clear();
            name.push_str(field(&row, name_at, name_column)?);
            if let (Some(at), Some(column)) = (index_at, index_column) {
                name.push('[');
                name.push_str(field(&row, at, column)?);
                name.push(']');
            }
            if !safe_name(&name) {
                bail!("feature table contains an unsafe name: {name:?}");
            }
            let x = py::int(field(&row, x_at, "x")?)? as i32;
            let y = py::int(field(&row, y_at, "y")?)? as i32;
            let byte = py::int(field(&row, byte_at, "byte")?)?;
            let mask = py::int(field(&row, mask_at, "mask")?)?;
            if byte < 0 || byte >= RAW_LEN as i64 || ![1, 2, 4, 8, 16, 32, 64, 128].contains(&mask)
            {
                bail!("invalid physical cell in {filename}: ({byte}, {mask})");
            }
            let bit = (byte as usize, mask as u8);
            let sequence = feature_bits.len();
            match feature_bits.get_mut(&FeatureRef(x, y, &name)) {
                Some(entry) => entry.2 |= entry.1 != bit,
                None => {
                    feature_bits.insert((x, y, name.clone()), (sequence, bit, false));
                }
            }
            match canonical.get_mut(&bit) {
                Some(best) => {
                    if (priority, x, y, name.as_str())
                        < (best.0, best.1.0, best.1.1, best.1.2.as_str())
                    {
                        *best = (priority, (x, y, name.clone()));
                    }
                }
                None => {
                    order.push(bit);
                    canonical.insert(bit, (priority, (x, y, name.clone())));
                }
            }
        }
    }
    if let Some((key, _)) = feature_bits
        .iter()
        .filter(|(_, entry)| entry.2)
        .min_by_key(|(_, entry)| entry.0)
    {
        bail!(
            "feature name maps to multiple physical bits: ({}, {}, '{}')",
            key.0,
            key.1,
            key.2
        );
    }
    let mut by_feature: IndexMap<Feature, (usize, u8), crate::cells::FastHash> =
        IndexMap::default();
    by_feature.reserve(order.len());
    for bit in order {
        let (_, key) = canonical.remove(&bit).unwrap();
        if let Some(previous) = by_feature.get(&key)
            && *previous != bit
        {
            bail!(
                "canonical feature collision: ({}, {}, '{}')",
                key.0,
                key.1,
                key.2
            );
        }
        by_feature.insert(key, bit);
    }
    Ok(FeatureMap { by_feature })
}

fn rank_base(x: i64) -> i64 {
    935 - 36 * x - if x >= 13 { 144 } else { 0 }
}

fn cell_to_offset_bit(x: i64, y: i64, word_row: i64, bank_col: i64) -> (i64, i64) {
    let word_line = 838 - 68 * y + word_row;
    let rank = rank_base(x) - bank_col;
    let (column, k) = (rank.div_euclid(8), rank.rem_euclid(8));
    (
        BODY_START as i64 + WORD_LINE_BYTES as i64 * word_line + column,
        7 - k,
    )
}

/// `cells[(word_row, bank_col)] = name` and the decoded `CFG_<MUX>` families.
pub type LogicTileTemplate = (HashMap<(i64, i64), String>, HashSet<String>);

/// `load_logictile_template`: `(cells[(word_row, bank_col)] = name, families)`.
pub fn load_logictile_template(data: &Data) -> Result<LogicTileTemplate> {
    let text = data.text(&data.chipdb_path("logictile_config_template.csv"))?;
    let records = crate::csv::parse_records(&text);
    let mut iter = records.into_iter();
    let header = iter.next().unwrap_or_default();
    let mut index = HashMap::new();
    for (i, name) in header.iter().enumerate() {
        index.insert(name.clone(), i);
    }
    let mut cells = HashMap::new();
    let mut families = HashSet::new();
    for row in iter {
        if row.is_empty() || !row[0].starts_with('W') {
            continue;
        }
        let word_row = py::int(&row[0][1..])?;
        for bank_col in 0..36 {
            let Some(&col) = index.get(&format!("B{bank_col}")) else {
                continue;
            };
            if col >= row.len() {
                continue;
            }
            let cell = row[col].trim();
            if cell.is_empty() || cell == "XXXX" {
                continue;
            }
            let name = cell.replace('<', "[").replace('>', "]");
            families.insert(py::strip_digits(name.split('[').next().unwrap()).to_string());
            cells.insert((word_row, bank_col), name);
        }
    }
    Ok((cells, families))
}

fn reserved_reset_fill(raw: &mut [u8], data: &Data) -> Result<()> {
    let (_, families) = load_logictile_template(data)?;
    let missing: Vec<&str> = RESERVED_SELECTOR_FAMILIES
        .iter()
        .copied()
        .filter(|family| !families.contains(*family))
        .collect();
    if !missing.is_empty() {
        bail!("logictile template does not decode reserved selector families: {missing:?}");
    }
    for ((wl_start, wl_end), (col_start, col_end)) in RESERVED_RECTANGLES {
        for word_line in wl_start..wl_end {
            let base = BODY_START + WORD_LINE_BYTES * word_line;
            for column in col_start..col_end {
                let offset = base + column;
                if offset < CRC_OFFSET {
                    raw[offset] = RESERVED_RESET_BYTE;
                }
            }
        }
    }
    Ok(())
}

fn border_edge_fill(raw: &mut [u8], data: &Data) -> Result<()> {
    let (cells, _) = load_logictile_template(data)?;
    let table = data.table(&data.chipdb_path("border_edge_partial_cells.csv"))?;
    for row in table.rows() {
        let raw_off = py::int(row.req("raw_off")?)?;
        let bit = py::int(row.req("bit")?)?;
        if !((BODY_START as i64..CRC_OFFSET as i64).contains(&raw_off) && (0..8).contains(&bit)) {
            bail!("border/edge cell has out-of-range position: off={raw_off} bit={bit}");
        }
        let resource = row.req("resource")?.trim();
        if !row.req("x")?.is_empty() {
            let (x, y) = (py::int(row.req("x")?)?, py::int(row.req("y")?)?);
            let (word_row, bank_col) = (
                py::int(row.req("word_row")?)?,
                py::int(row.req("bank_col")?)?,
            );
            let (offset, transform_bit) = cell_to_offset_bit(x, y, word_row, bank_col);
            if (offset, transform_bit) != (raw_off, bit) {
                bail!(
                    "border/edge cell transform mismatch at ({x},{y}) w{word_row} b{bank_col}: \
                     ({offset}, {transform_bit}) != recorded ({raw_off}, {bit})"
                );
            }
            let template = cells.get(&(word_row, bank_col));
            if !resource.is_empty() && template.map(String::as_str) != Some(resource) {
                bail!(
                    "border/edge cell resource {resource:?} disagrees with promoted template {template:?}"
                );
            }
        } else if !resource.is_empty() {
            bail!("named border/edge cell {resource:?} lacks decoded coordinates");
        }
        raw[raw_off as usize] |= 1 << bit;
    }
    Ok(())
}

/// `default_frame.build(chipdb_root=...)` with every phase enabled.
pub fn build(data: &Data, options: &Options, feature_map: &FeatureMap) -> Result<Vec<u8>> {
    build_with(data, options, feature_map, false, 100, 8)
}

/// `default_frame.build(clocked=, sysclk=, hse=)`.
pub fn build_with(
    data: &Data,
    options: &Options,
    feature_map: &FeatureMap,
    clocked: bool,
    sysclk: i64,
    hse: i64,
) -> Result<Vec<u8>> {
    let mut raw = vec![0u8; RAW_LEN];
    crate::pll::apply_preamble(&mut raw, clocked, sysclk, hse, options)?;
    let pad_free =
        crate::emit::device::uses_large_package_pads(options.env_or("AGRV2K_DEVICE", ""));
    for ((x, y), features) in BORDER_NAMED_CONFIG {
        for feature in *features {
            if pad_free && feature.starts_with("CFG_IOMUX") {
                continue;
            }
            let Some((byte, mask)) = feature_map.get(*x, *y, feature) else {
                bail!("KeyError: ({x}, {y}, '{feature}')");
            };
            raw[byte] |= mask;
        }
    }
    if pad_free {
        super::pads::park_user_muxes(&mut raw, feature_map);
        // X1Y0 and X6Y0 have no named config tile. These missing park
        // cells are set in both idle Supra images (ag32-output-ring).
        for (byte, mask) in [
            (99105, 4),
            (99569, 4),
            (97692, 128),
            (98156, 128),
            (98155, 192),
            (97691, 192),
        ] {
            raw[byte] |= mask;
        }
        // X14Y13 borders the RAM column. The first two lanes are filled by
        // border_edge_fill, but the last two lie outside the named tile map.
        for byte in [2169, 2633] {
            raw[byte] |= 0xc0;
            raw[byte + 1] |= 0x80;
        }
    }
    for word_line in 22..498 {
        raw[BODY_START + WORD_LINE_BYTES * word_line + FRAMING_COLUMN] = FRAMING_NIBBLE;
    }
    reserved_reset_fill(&mut raw, data)?;
    border_edge_fill(&mut raw, data)?;
    let mut covered = header();
    covered.extend_from_slice(&raw[..CRC_OFFSET]);
    let crc = crate::pll::crc32_bzip2(&covered, 0x04C1_1DB7);
    raw[CRC_OFFSET..].copy_from_slice(&crc.to_be_bytes());
    Ok(raw)
}
