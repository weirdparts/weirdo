//! Clock-distribution selectors, preamble profile and HSE enable (`features/clocks.py`).

use super::distribution::ClockDistribution;
use crate::canvas::Canvas;
use crate::cells::{Bit, CellMap};
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use crate::pll;
use anyhow::{Result, bail};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

const VP_AGM_007_CLOCK_TILES: [(i32, i32); 5] = [(1, 1), (12, 4), (14, 5), (20, 1), (20, 12)];
const LINE1_PROFILE: (&str, &str) = ("MCU_BUS_DEFAULT_V1", "MCU_BUS");
const CLKSEL0_TEMPLATE_CELL: (i64, i64, &str) = (32, 30, "CFG_TILECLKMUX[0]");
const CLKSEL1_TEMPLATE_CELL: (i64, i64, &str) = (35, 30, "CFG_TILECLKMUX[4]");

pub const CORE_CLOCK_SEAM_SELECTION: i32 = 1;
pub const CORE_CLOCK_GLOBAL_BITS: [Bit; 2] = [(67214, 0x10), (68489, 0x04)];
const CLKOUT3_ENABLE: Bit = (133, 0x40);
const CLKOUT3_HIGH: [(usize, u8); 8] = [
    (139, 5),
    (139, 4),
    (139, 3),
    (139, 2),
    (139, 1),
    (139, 0),
    (140, 7),
    (140, 6),
];
const CLKOUT3_LOW: [(usize, u8); 8] = [
    (138, 6),
    (138, 5),
    (138, 4),
    (138, 3),
    (138, 2),
    (138, 1),
    (138, 0),
    (139, 7),
];
const CLKOUT3_TRIM: (usize, u8) = (139, 6);
/// `CONSTANTS["hse_input_bit"]`.
pub const HSE_INPUT_BIT: Bit = (71737, 0x04);

/// The routed clock validator's result (`clock_validate.ClockValidationResult`).
#[derive(Clone, Debug, Default)]
pub struct ValidatedClock {
    /// Subset using the independent system buffer in a three-clock profile.
    pub system_tiles: BTreeSet<(i32, i32)>,
    pub owner_bit: Option<i64>,
    pub source_profile: Option<String>,
    pub source_class: Option<String>,
    pub clocked_tiles: BTreeSet<(i32, i32)>,
    pub active_slice_leaves: BTreeSet<String>,
    pub bram_edges: BTreeSet<(String, String)>,
    pub quarantined_extra_leaves: BTreeSet<String>,
    pub quarantined_bitstream_sha256: Option<String>,
    pub catalog_sha256: String,
    pub topology_sha256: String,
}

#[derive(Clone, Debug, Default)]
pub struct ClockState {
    pub sets: Vec<Bit>,
    pub clears: Vec<Bit>,
    pub clocked_tiles: BTreeSet<(i32, i32)>,
    pub registered: bool,
    pub bram_x9_hse_input: bool,
    pub bram_site_read_hse_input: bool,
    pub bram_hse_input: bool,
    pub ownership_exclusions: HashMap<usize, u8>,
    pub owner_bit: Option<i64>,
    pub source_profile: Option<String>,
    pub source_class: Option<String>,
    pub active_slice_leaves: BTreeSet<String>,
    pub bram_edges: BTreeSet<(String, String)>,
    pub quarantined_extra_leaves: BTreeSet<String>,
    pub quarantined_bitstream_sha256: Option<String>,
    pub catalog_sha256: String,
    pub topology_sha256: String,
    /// PLL output 3 divider when some tiles take global line 1 (the cores' clock).
    pub core_clock_divider: Option<i64>,
}

/// `control_encode.bit_position`.
fn bit_position(x: i64, y: i64, row: i64, column: i64) -> Result<Bit> {
    let mut base = 779736 - y * 63104 - x * 36;
    if x < 13 {
        base += 18 * 8;
    }
    let index = base + row * 928 - (column - 31);
    if index < 0 {
        bail!("tile ({x},{y}) row {row} column {column} is before the image");
    }
    Ok(((index / 8) as usize, 0x80u8 >> (index % 8)))
}

/// `default_frame.load_logictile_template` cells: (word_row, bank_col) -> name.
fn load_logictile_template(data: &Data) -> Result<HashMap<(i64, i64), String>> {
    let text = data.text(&data.chipdb_path("logictile_config_template.csv"))?;
    let records = crate::csv::parse_records(&text);
    let mut iter = records.into_iter();
    let header = iter.next().unwrap_or_default();
    let mut index = HashMap::new();
    for (i, name) in header.iter().enumerate() {
        index.insert(name.clone(), i);
    }
    let mut cells = HashMap::new();
    for row in iter {
        if row.is_empty() || !row[0].starts_with('W') {
            continue;
        }
        let word_row = crate::py::int(&row[0][1..])?;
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
            cells.insert(
                (word_row, bank_col as i64),
                cell.replace('<', "[").replace('>', "]"),
            );
        }
    }
    Ok(cells)
}

fn json_bit(value: &Value) -> Option<Bit> {
    let list = value.as_array()?;
    if list.len() != 2 {
        return None;
    }
    let byte = list[0].as_i64()?;
    let mask = list[1].as_i64()?;
    ((0..=255).contains(&mask) && byte >= 0).then_some((byte as usize, mask as u8))
}

fn line1_tiles(
    slice_lines: &[((i32, i32, i32), i64)],
    validated: &ValidatedClock,
) -> Result<BTreeSet<(i32, i32)>> {
    let mut lines: Vec<((i32, i32, i32), i64)> = Vec::new();
    for &(site, line) in slice_lines {
        if let Some(entry) = lines.iter_mut().find(|(s, _)| *s == site) {
            entry.1 = line;
        } else {
            lines.push((site, line));
        }
    }
    let mut line1 = BTreeSet::new();
    for ((x, y, z), line) in lines {
        if !(0..16).contains(&z) || !(line == 0 || line == 1) {
            bail!("clocks: native control slice X{x}Y{y}_SLICE{z} has invalid line {line}");
        }
        if !validated.clocked_tiles.contains(&(x, y)) {
            bail!(
                "clocks: native control slice X{x}Y{y}_SLICE{z} is outside the validated GCLK0 active-leaf tiles"
            );
        }
        if !validated
            .active_slice_leaves
            .contains(&format!("X{x}Y{y}_ClkMUX{z:02}"))
        {
            bail!(
                "clocks: native control slice X{x}Y{y}_SLICE{z} has no validated GCLK0 active leaf"
            );
        }
        if line == 1 {
            line1.insert((x, y));
        }
    }
    if line1.is_empty() {
        return Ok(line1);
    }
    let actual = (
        validated.source_profile.as_deref(),
        validated.source_class.as_deref(),
    );
    if actual != (Some(LINE1_PROFILE.0), Some(LINE1_PROFILE.1)) {
        bail!(
            "clocks: native line 1 requires qualified GCLK0 profile {}/{} (got {:?})",
            LINE1_PROFILE.0,
            LINE1_PROFILE.1,
            actual
        );
    }
    Ok(line1)
}

fn line1_clock_select_bits(
    data: &Data,
    clksel0: &serde_json::Map<String, Value>,
    tiles: &BTreeSet<(i32, i32)>,
) -> Result<HashMap<(i32, i32), Bit>> {
    let cells = load_logictile_template(data)?;
    if cells
        .get(&(CLKSEL0_TEMPLATE_CELL.0, CLKSEL0_TEMPLATE_CELL.1))
        .map(String::as_str)
        != Some(CLKSEL0_TEMPLATE_CELL.2)
    {
        bail!("clocks: LogicTile template lacks CFG_TILECLKMUX[0] at W32/B30");
    }
    if cells
        .get(&(CLKSEL1_TEMPLATE_CELL.0, CLKSEL1_TEMPLATE_CELL.1))
        .map(String::as_str)
        != Some(CLKSEL1_TEMPLATE_CELL.2)
    {
        bail!("clocks: LogicTile template lacks CFG_TILECLKMUX[4] at W35/B30");
    }
    for (key, bit) in clksel0 {
        let parsed: Option<Vec<i64>> = key.split(',').map(|v| crate::py::int(v).ok()).collect();
        let (Some(xy), Some(observed)) = (parsed.filter(|p| p.len() == 2), json_bit(bit)) else {
            bail!("clocks: logictile_clksel0.json has malformed entry {key:?}");
        };
        if bit_position(
            xy[0],
            xy[1],
            CLKSEL0_TEMPLATE_CELL.0,
            CLKSEL0_TEMPLATE_CELL.1,
        )? != observed
        {
            bail!(
                "clocks: logictile_clksel0.json disagrees with the shipped LogicTile template at X{}Y{}",
                xy[0],
                xy[1]
            );
        }
    }
    tiles
        .iter()
        .map(|&(x, y)| {
            Ok((
                (x, y),
                bit_position(
                    x as i64,
                    y as i64,
                    CLKSEL1_TEMPLATE_CELL.0,
                    CLKSEL1_TEMPLATE_CELL.1,
                )?,
            ))
        })
        .collect()
}

/// `refuse_silicon_negative_clock_reach`.
pub fn refuse_silicon_negative_clock_reach(
    clocked_tiles: &BTreeSet<(i32, i32)>,
    options: &Options,
) -> Result<()> {
    if options.integer("AGRV2K_SYSCLK")? == 100
        && options.integer("AGRV2K_HSE")? == 8
        && VP_AGM_007_CLOCK_TILES
            .iter()
            .all(|tile| clocked_tiles.contains(tile))
    {
        let mut sites = VP_AGM_007_CLOCK_TILES.to_vec();
        sites.sort();
        let sites: Vec<String> = sites.iter().map(|(x, y)| format!("X{x}Y{y}")).collect();
        bail!(
            "VP-AGM-007: refusing the retained silicon-negative 100MHz/8MHz five-tile clock-reach \
             constellation ({}); changed routes remain unqualified",
            sites.join(", ")
        );
    }
    Ok(())
}

/// `apply_clkout3`: PLL output 3 divider and enable in the preamble.
pub fn apply_clkout3(image: &mut [u8], divider: i64) -> Result<()> {
    let (divh, divl, trim, _) = pll::get_pll_div(divider);
    if divider < 2 || divh > 255 || divl > 255 {
        bail!("clocks: PLL output 3 divider {divider} is out of range");
    }
    for (bits, value) in [(CLKOUT3_HIGH, divh), (CLKOUT3_LOW, divl)] {
        for (index, (byte, bit)) in bits.iter().enumerate() {
            if (value >> index) & 1 != 0 {
                image[*byte] |= 1 << bit;
            } else {
                image[*byte] &= !(1u8 << bit);
            }
        }
    }
    let (byte, bit) = CLKOUT3_TRIM;
    if trim != 0 {
        image[byte] |= 1 << bit;
    } else {
        image[byte] &= !(1u8 << bit);
    }
    image[CLKOUT3_ENABLE.0] |= CLKOUT3_ENABLE.1;
    Ok(())
}

/// `ClockFeature.prepare`.
///
/// `slice_lines` is the shared-control graph's (slice site, line) map in its dict order;
/// `bram_cells` are the BRAM state's `(x, y, width, width_b, clock_mode)` cells.
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    clocked_tiles: &BTreeSet<(i32, i32)>,
    bram_cells: &[(i32, i32, i64, i64, i64)],
    selector_cells: &CellMap,
    data: &Data,
    options: &Options,
    validated: &ValidatedClock,
    slice_lines: &[((i32, i32, i32), i64)],
    async_clear_tiles: &BTreeSet<(i32, i32)>,
    core_tiles: &BTreeSet<(i32, i32)>,
    core_bram: bool,
) -> Result<ClockState> {
    let clocked = validated.clocked_tiles.clone();
    if *clocked_tiles != clocked {
        let fmt = |tiles: &BTreeSet<(i32, i32)>| {
            format!(
                "[{}]",
                tiles
                    .iter()
                    .map(|(x, y)| format!("({x}, {y})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        bail!(
            "clocks: routed active-leaf tiles disagree with core-logic placement ({} versus {})",
            fmt(&clocked),
            fmt(clocked_tiles)
        );
    }
    refuse_silicon_negative_clock_reach(&clocked, options)?;
    if !async_clear_tiles.is_subset(&clocked) {
        bail!("clocks: async-clear tile has no validated register clock");
    }
    let spine_json = data.json(&data.chipdb_path("clk0_spine.json"))?;
    let mut spine = Vec::new();
    for bit in spine_json.as_array().into_iter().flatten() {
        spine.push(
            json_bit(bit).ok_or_else(|| anyhow::anyhow!("clk0_spine.json has a malformed bit"))?,
        );
    }
    let clksel0_json = data.json(&data.chipdb_path("logictile_clksel0.json"))?;
    let asyncmux3_json = data.json(&data.chipdb_path("logictile_asyncmux3.json"))?;
    let empty = serde_json::Map::new();
    let clksel0 = clksel0_json.as_object().unwrap_or(&empty);
    let asyncmux3 = asyncmux3_json.as_object().unwrap_or(&empty);
    let mut state = ClockState {
        sets: if options.env_set("AGRV2K_NOSPINE") {
            Vec::new()
        } else {
            spine
        },
        clocked_tiles: clocked.clone(),
        registered: (!validated.active_slice_leaves.is_empty() || !validated.bram_edges.is_empty())
            && !options.enabled("AGRV2K_NO_CLKGEN"),
        owner_bit: validated.owner_bit,
        source_profile: validated.source_profile.clone(),
        source_class: validated.source_class.clone(),
        active_slice_leaves: validated.active_slice_leaves.clone(),
        bram_edges: validated.bram_edges.clone(),
        quarantined_extra_leaves: validated.quarantined_extra_leaves.clone(),
        quarantined_bitstream_sha256: validated.quarantined_bitstream_sha256.clone(),
        catalog_sha256: validated.catalog_sha256.clone(),
        topology_sha256: validated.topology_sha256.clone(),
        ..Default::default()
    };
    let secondary =
        super::enable_entry::Pin5::profile(options)?.and_then(|route| route.clock_buffer());
    use super::pin_entry::{BUFFER_OPTION, Buffer};
    let primary = Buffer::select(options.env(BUFFER_OPTION))?;
    let system = &validated.system_tiles;
    anyhow::ensure!(
        system.is_empty()
            || (secondary.is_some()
                && validated.source_class.as_deref() == Some("PIN_BUFFER0")
                && system.is_subset(&clocked)
                && system.is_disjoint(core_tiles)),
        "invalid system clock tile assignment"
    );
    if primary.index() != 0 {
        anyhow::ensure!(
            validated.source_class.as_deref() == Some("PIN_BUFFER0"),
            "alternate PIN21 buffers require the PIN21 clock source"
        );
        let default_bits = Buffer::DEFAULT.global_bits();
        state.sets.retain(|bit| !default_bits.contains(bit));
        if secondary != Some(Buffer::DEFAULT) {
            state.clears.extend(default_bits);
        }
        let [source, mux, inactive_enable] = primary.global_bits();
        state.sets.extend([source, mux]);
        // With a gate, routing owns the full enable IOMUX codeword.
        if super::enable_entry::gate_mode(options)?.is_none() {
            state.sets.push(inactive_enable);
        }
    }
    if let Some(buffer) = secondary {
        state.sets.extend(buffer.global_bits());
    }
    if let Some(mode) = super::enable_entry::gate_mode(options)? {
        if validated.source_class.as_deref() != Some("PIN_BUFFER0") {
            bail!("PIN5 gate requires the active PIN21 clock source");
        }
        let (bit, selected) =
            super::distribution::Q32ClockGate::new(primary.index(), mode)?.configuration();
        if selected {
            state.sets.push(bit);
        } else {
            state.clears.push(bit);
        }
    }
    let seam_selection = options.integer("AGRV2K_CLK_SEAM")?;
    let line1 = line1_tiles(slice_lines, validated)?;
    if !line1.is_empty() && seam_selection != 5 {
        bail!("clocks: native line 1 requires qualified clock seam selector 5");
    }
    let line1_selects = if line1.is_empty() {
        HashMap::new()
    } else {
        line1_clock_select_bits(data, clksel0, &line1)?
    };
    let entry = |table: &serde_json::Map<String, Value>, key: &str, name: &str| -> Result<Bit> {
        json_bit(&table[key])
            .ok_or_else(|| anyhow::anyhow!("clocks: {name} has a malformed entry for {key}"))
    };
    let mut distribution = ClockDistribution::default();
    for &(x, y) in &clocked {
        let key = format!("{x},{y}");
        for (table, name) in [
            (clksel0, "logictile_clksel0.json"),
            (asyncmux3, "logictile_asyncmux3.json"),
        ] {
            if !table.contains_key(&key) {
                bail!(
                    "clocks: {name} has no entry for clocked LogicTile X{x}Y{y}; refusing to emit a clocked \
                     design whose tile clock select would be left unprogrammed"
                );
            }
        }
        state
            .sets
            .push(entry(clksel0, &key, "logictile_clksel0.json")?);
        if !options.env_set("AGRV2K_NO_SEAM") {
            let tile_seam = if core_tiles.contains(&(x, y))
                && validated.source_class.as_deref() == Some("PIN_BUFFER0")
            {
                secondary.map_or(5, |buffer| i64::from(buffer.index()))
            } else if core_tiles.contains(&(x, y)) {
                CORE_CLOCK_SEAM_SELECTION as i64
            } else {
                seam_selection
            };
            if validated.source_class.as_deref() == Some("PIN_BUFFER0") {
                anyhow::ensure!(
                    seam_selection == 0,
                    "PIN21 requires logical GCLK0 at X{x}Y{y}"
                );
                let buffer = if system.contains(&(x, y)) {
                    5
                } else if !core_tiles.contains(&(x, y)) {
                    primary.index()
                } else {
                    tile_seam as u8
                };
                let tap = distribution.assign(x, y, buffer, 0)?;
                for (bit, active) in tap.bank(selector_cells, x, y)? {
                    if active {
                        state.sets.push(bit);
                    } else {
                        state.clears.push(bit);
                    }
                }
            } else {
                let selection = if (0..6).contains(&tile_seam) {
                    distribution.assign(x, y, tile_seam as u8, 0)?.selector()
                } else {
                    tile_seam as i32
                };
                let Some(seam) = selector_cells.get(x, y, "CFG_SEAMMUX", selection) else {
                    bail!(
                        "clocks: pips_full.csv has no CFG_SEAMMUX sel {tile_seam} cell at clocked LogicTile X{x}Y{y} \
                     (AGRV2K_CLK_SEAM={tile_seam}); refusing to emit a clocked tile with no seam selection"
                    );
                };
                state.sets.push(seam);
            }
        }
        let asyncmux = entry(asyncmux3, &key, "logictile_asyncmux3.json")?;
        if async_clear_tiles.contains(&(x, y)) {
            state.clears.push(asyncmux);
        } else {
            state.sets.push(asyncmux);
        }
        if line1.contains(&(x, y)) {
            let selection = distribution.assign(x, y, 5, 1)?.selector();
            let Some(seam) = selector_cells.get(x, y, "CFG_SEAMMUX", selection) else {
                bail!(
                    "clocks: pips_full.csv has no CFG_SEAMMUX sel {selection} cell at native line-1 \
                     LogicTile X{x}Y{y}"
                );
            };
            state.sets.push(line1_selects[&(x, y)]);
            state.sets.push(seam);
        }
    }
    if !core_tiles.is_subset(&state.clocked_tiles) {
        bail!("clocks: a core-clock tile has no validated register clock");
    }
    if (!core_tiles.is_empty() || core_bram)
        && validated.source_class.as_deref() != Some("PIN_BUFFER0")
    {
        let divider = options.env_or("AGRV2K_CORE_DIVIDER", "");
        let parsed = if !divider.is_empty() && divider.bytes().all(|b| b.is_ascii_digit()) {
            divider.parse::<i64>().ok()
        } else {
            None
        };
        let Some(divider) = parsed.filter(|d| *d >= 1) else {
            bail!("clocks: core-clock registers need AGRV2K_CORE_DIVIDER");
        };
        if line1.intersection(core_tiles).next().is_some() {
            bail!("clocks: native enable line 1 and the cores' clock share a tile");
        }
        state.core_clock_divider = Some(divider);
        state.sets.extend(CORE_CLOCK_GLOBAL_BITS);
    }
    state.bram_x9_hse_input = bram_cells.iter().any(|cell| cell.2 == 8);
    state.bram_site_read_hse_input =
        !bram_cells.is_empty() && options.enabled("AGRV2K_BRAM_SITE_READ_PATHS");
    state.bram_hse_input = state.bram_x9_hse_input
        || state.bram_site_read_hse_input
        || (!bram_cells.is_empty() && options.enabled("AGRV2K_BRAM_HSE_INPUT"));
    Ok(state)
}

/// `ClockFeature.writable_bits`.
pub fn writable_bits(state: &ClockState) -> Vec<Bit> {
    let mut bits: BTreeSet<Bit> = state
        .sets
        .iter()
        .chain(state.clears.iter())
        .copied()
        .collect();
    if state.registered || state.bram_hse_input {
        bits.insert(HSE_INPUT_BIT);
    }
    bits.into_iter().collect()
}

/// `ClockFeature.writable_byte_ranges`.
pub fn writable_byte_ranges() -> Vec<(usize, usize)> {
    vec![(0, pll::PREAMBLE_LENGTH)]
}

/// `ClockFeature.exclude_ownership`.
pub fn exclude_ownership(state: &mut ClockState, bits: impl IntoIterator<Item = Bit>) {
    for (byte, mask) in bits {
        *state.ownership_exclusions.entry(byte).or_insert(0) |= mask;
    }
}

/// `ClockFeature.emit_bitstream`.
pub fn emit_bitstream(canvas: &mut Canvas, writer: &Writer, state: &ClockState) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.clears {
        if byte < canvas.image.len() {
            canvas.clear(writer, byte, mask, "clock")?;
            count += 1;
        }
    }
    for &(byte, mask) in &state.sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "clock")?;
            count += 1;
        }
    }
    Ok(count)
}

/// `ClockFeature.emit_global`: regenerate the preamble, PLL output 3 and the HSE input enable.
pub fn emit_global(
    canvas: &mut Canvas,
    writer: &Writer,
    state: &ClockState,
    options: &Options,
) -> Result<usize> {
    let sysclk = options.integer("AGRV2K_SYSCLK")?;
    let hse = options.integer("AGRV2K_HSE")?;
    pll::apply_preamble(&mut canvas.image, state.registered, sysclk, hse, options)?;
    if let Some(divider) = state.core_clock_divider {
        let core = pll::faster_core(sysclk, options);
        let c = pll::check_pll_with_core(sysclk, core, hse)?;
        let out3 = if core > 0 {
            c.clkout_div[3]
        } else {
            c.clkout_div[0] * divider
        };
        apply_clkout3(&mut canvas.image, out3)?;
    }
    canvas
        .ownership
        .touch_feature_bytes(&writer.clearing(), 0, pll::PREAMBLE_LENGTH, "default")?;
    if state.registered {
        let idle = pll::build_preamble(false, sysclk, hse, options)?;
        for (byte, &idle_byte) in idle.iter().enumerate().take(pll::PREAMBLE_LENGTH) {
            let mut changed = idle_byte ^ canvas.image[byte];
            changed &= !state.ownership_exclusions.get(&byte).copied().unwrap_or(0);
            if changed != 0 {
                canvas
                    .ownership
                    .touch_feature(writer, byte, changed, "clock")?;
            }
        }
    }
    let mut count = pll::PREAMBLE_LENGTH;
    if state.registered || state.bram_hse_input {
        let (byte, mask) = HSE_INPUT_BIT;
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "clock")?;
            count += 1;
        }
    }
    Ok(count)
}
