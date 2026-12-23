//! BRAM configuration, control blobs and BramTile routing resolution (`features/bram.py`).

use super::bram_emit::{self, BramEmit};
use super::pint::{param_i64, param_int};
use crate::canvas::Canvas;
use crate::cells::{Bit, CellMap};
use crate::csv::Table;
use crate::data::Data;
use crate::options::Options;
use crate::ownership::Writer;
use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

const BRAM_TYPES: [&str; 5] = ["BRAM9K", "ALTA_BRAM9K", "ALTA_BRAM", "$mem", "BRAM"];
const BRAM_FAMILIES: [&str; 9] = [
    "IMUX",
    "RMUX",
    "SeamMUX",
    "CtrlMUX",
    "TileClkMUX",
    "TileClkEnMUX",
    "TileAsyncMUX",
    "KMUX",
    "TMUX",
];
const BRAM_FLAT_FAMILIES: [&str; 7] = [
    "SeamMUX",
    "CtrlMUX",
    "TileClkMUX",
    "TileClkEnMUX",
    "TileAsyncMUX",
    "KMUX",
    "TMUX",
];
const BRAM_CONTROL_FAMILIES: [&str; 2] = ["KMUX", "TMUX"];
/// The routing feature's `NPG`, which it passes as `mux_groups`.
const NPG: [(&str, i64); 3] = [("RMUX", 6), ("IMUX", 4), ("OMUX", 3)];

pub const QUALIFIED_WRITE_WIDTHS: [i64; 2] = [0b00000, 0b01110];
pub const BOARD_PROVEN_NARROW_WRITES: [(i64, bool); 2] = [(0b01100, true), (0b01111, false)];

/// `(source, destination)` of the fixed TMUX09 source presentation.
pub const BRAM_FIXED_PRESENTATION: ((i32, i32, &str, i32), (i32, i32, &str, i32)) =
    ((14, 8, "OMUX", 8), (14, 8, "OMUX", 6));
const BRAM_TMUX9_QUALIFIED_PROFILES: [&str; 4] = [
    "bram-tmux9-i0-d1-we0",
    "bram-tmux9-i0-d1-we1",
    "bram-tmux9-i1-d0-we0",
    "bram-tmux9-i1-d0-we1",
];

pub const X1_UNREGISTERED_WRITE_REFUSAL: &str = "x1 single-port BRAM write without PORTA_OUTREG refused: fresh open \
images of this mode fail the completed-read board oracle (0/64 reset releases, source-paired vendor image passes), \
while the same RTL with PORTA_OUTREG=1 passes. Register the read output (PORTA_OUTREG=1), use an x18 or x2 \
dual-port memory, or build with --research-unsafe to emit it anyway; see \
qualification/bram_narrow_write_evidence.jsonl.";

static BRAM_BEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_BRAM").unwrap());
static BRAM_BEL_PLAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X\d+Y\d+_BRAM").unwrap());
static MESH_DST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(RMUX|IMUX)(\d+)$").unwrap());

/// One placed BRAM: `(x, y, width, width_b, clock_mode)`.
pub type BramCell = (i32, i32, i64, i64, i64);
/// `(dst_res, src_res, ddx, ddy)`.
pub type PipKey = (String, String, i32, i32);
/// `(dst_family, dst_index, src_family, src_index, ddx, ddy)`.
pub type CodewordKey = (String, i32, String, i32, i32, i32);
/// A wire endpoint `(x, y, family, index)`.
pub type Wire<'a> = (i32, i32, &'a str, i32);

/// `bram_resolver.json`.
#[derive(Default)]
pub struct Resolver {
    pub npi: HashMap<String, i64>,
    pub bs: HashMap<String, i64>,
    pub l0: HashMap<String, Vec<i64>>,
    pub l1: HashMap<String, Vec<i64>>,
}

#[derive(Default)]
pub struct BramState {
    pub sets: Vec<Bit>,
    pub clears: Vec<Bit>,
    pub cells: Vec<BramCell>,
    pub portb_read: bool,
    pub portb_dynamic_address: usize,
    pub dual_rw: bool,
    pub exact_pips: IndexMap<PipKey, Vec<Bit>>,
    pub exact_codewords: HashMap<CodewordKey, (String, Vec<i32>, Vec<i32>)>,
    pub control_owners: HashMap<(i32, i32, String, i32), (i32, i32, String, i32)>,
    pub resolver: Option<Resolver>,
    pub qualified_profile: Option<String>,
    pub overruled: usize,
    /// Use site-relative routing and control bits on lower PIN21 RAM rows.
    pub external_sites: bool,
    /// Alternate buffer for each split-clock (column, row, input).
    pub alternate_pin_clocks: HashMap<(i32, i32, u8), u8>,
    pub core_clock_inputs: BTreeSet<(i32, i32, u8)>,
}

fn int(text: &str) -> Result<i64> {
    crate::py::int(text)
}

fn row_bit(byte: &str, mask: &str) -> Result<Bit> {
    let mask = int(mask)?;
    if !(0..=255).contains(&mask) {
        bail!("cell mask {mask} is not a byte mask");
    }
    Ok((int(byte)? as usize, mask as u8))
}

fn json_int(value: &Value) -> Option<i64> {
    value.as_i64()
}

fn connection<'a>(cell: &'a Value, port: &str) -> Option<&'a Vec<Value>> {
    cell.get("connections")
        .and_then(|c| c.get(port))
        .and_then(Value::as_array)
}

pub fn narrow_write_board_proven(width: i64, dual_port: bool) -> bool {
    BOARD_PROVEN_NARROW_WRITES.contains(&(width, dual_port))
}

pub fn narrow_write_windows(width: i64) -> Option<(usize, &'static [usize])> {
    match width {
        0b01000 => Some((9, &[0, 9])),
        0b01100 => Some((4, &[0, 4, 9, 13])),
        0b01110 => Some((2, &[0, 2, 4, 6, 9, 11, 13, 15])),
        0b01111 => Some((1, &[0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 16])),
        _ => None,
    }
}

pub fn narrow_write_windows_populated(width: i64, datain_a: Option<&Vec<Value>>) -> bool {
    let (Some((w, windows)), Some(datain)) = (narrow_write_windows(width), datain_a) else {
        return false;
    };
    let needed: BTreeSet<usize> = windows
        .iter()
        .flat_map(|base| (0..w).map(move |j| base + j))
        .collect();
    if needed.iter().any(|&lane| lane >= datain.len()) {
        return false;
    }
    needed.iter().all(|&lane| json_int(&datain[lane]).is_some())
}

fn write_enabled(wea: Option<&Vec<Value>>) -> bool {
    wea.is_some_and(|bits| bits.iter().any(|bit| json_int(bit).is_some()))
}

/// `narrow_write_silently_wrong`.
pub fn narrow_write_silently_wrong(
    width: i64,
    wea: Option<&Vec<Value>>,
    datain_a: Option<&Vec<Value>>,
    narrow_write_optin: bool,
    dual_port: bool,
) -> bool {
    if !write_enabled(wea) {
        return false;
    }
    if QUALIFIED_WRITE_WIDTHS.contains(&width) && (width != 0b01110 || dual_port) {
        return false;
    }
    if narrow_write_optin
        && narrow_write_board_proven(width, dual_port)
        && narrow_write_windows_populated(width, datain_a)
    {
        return false;
    }
    true
}

fn width_name(width: i64) -> Option<&'static str> {
    match width {
        0b00000 => Some("x18"),
        0b01000 => Some("x9"),
        0b01100 => Some("x4"),
        0b01110 => Some("x2"),
        0b01111 => Some("x1"),
        _ => None,
    }
}

fn proven_text() -> String {
    let mut proven = BOARD_PROVEN_NARROW_WRITES.to_vec();
    proven.sort();
    proven
        .iter()
        .map(|(w, d)| {
            format!(
                "{} {}",
                width_name(*w).unwrap(),
                if *d { "dual-port" } else { "single-port" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `narrow_write_refusal`.
pub fn narrow_write_refusal(width: i64, narrow_write_optin: bool, dual_port: bool) -> String {
    let name = width_name(width)
        .map(String::from)
        .unwrap_or_else(|| format!("code {width:05b}"));
    let mode = format!(
        "{} {}",
        name,
        if dual_port {
            "dual-port"
        } else {
            "single-port"
        }
    );
    let proven = proven_text();
    let cause = if !narrow_write_optin {
        "AGRV2K_NO_BRAM_NARROW_WRITE is set, so the DataIn replication that makes a narrow write correct \
         is off and every narrow write is refused"
            .to_string()
    } else if !narrow_write_board_proven(width, dual_port) {
        format!(
            "{mode} is not board-proven in the open flow (proven: {proven}); it stays refused until its open \
             image passes the board oracle"
        )
    } else {
        format!(
            "the routed netlist does not drive every address-selected DataInA write window for {name} \
             (qin_pack replication did not populate them), so writes to the unpopulated windows would \
             silently keep their old value"
        )
    };
    format!(
        "narrow BRAM Port-A write at width {name} (code {width:05b}) refused: {cause}. The vendor alta_bram9k \
         write mask is address-selected (a narrow width packs several logical words per 18-bit row), so every \
         window must carry the data; board-proven open modes: {proven}; x18 (00000) and x2 dual-port (01110, \
         the SERV register file) are always admitted."
    )
}

fn is_bram_cell(cell: &Value) -> bool {
    let cell_type = cell
        .get("type")
        .map(py_str)
        .unwrap_or_default()
        .to_uppercase();
    let bel = cell
        .get("attributes")
        .and_then(|a| a.get("NEXTPNR_BEL"))
        .and_then(Value::as_str)
        .unwrap_or("");
    BRAM_TYPES.contains(&cell_type.as_str()) || BRAM_BEL_PLAIN.is_match(bel)
}

fn py_str(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Recheck the packed sources from the routed netlist. Imported snapshots
/// reach bitgen independently of the packer's registered-mask admission.
fn initialized_mask18_ingress(module: &Value, ram: &Value, writes_b: bool) -> bool {
    let Some(cells) = module.get("cells").and_then(Value::as_object) else {
        return false;
    };
    let mut drivers = HashMap::new();
    for cell in cells.values() {
        let Some(pins) = cell.get("port_directions").and_then(Value::as_object) else {
            continue;
        };
        for (port, direction) in pins {
            if direction != "output" {
                continue;
            }
            for net in connection(cell, port)
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
            {
                if drivers.insert(net, (port.as_str(), cell)).is_some() {
                    return false;
                }
            }
        }
    }
    let Some(clock) = connection(ram, "Clk0")
        .and_then(|pins| pins.first())
        .and_then(Value::as_i64)
    else {
        return false;
    };
    if !drivers
        .get(&clock)
        .is_some_and(|(port, cell)| *port == "CLK" && cell["type"] == "MCU_BUS_CLOCK")
    {
        return false;
    }
    fn staged(
        drivers: &HashMap<i64, (&str, &Value)>,
        bit: &Value,
        clock: i64,
        levels: u8,
        identity_only: bool,
    ) -> bool {
        let Some(&(output, cell)) = bit.as_i64().and_then(|n| drivers.get(&n)) else {
            return false;
        };
        if cell["type"] != "GENERIC_SLICE" {
            return false;
        }
        let params = cell.get("parameters");
        let ff = param_i64(params, "FF_USED", -1).ok().flatten();
        if output == "Q" && ff == Some(1) {
            return connection(cell, "CLK")
                .is_some_and(|pins| pins.len() == 1 && pins[0].as_i64() == Some(clock));
        }
        if levels == 0 || output != "F" || ff != Some(0) {
            return false;
        }
        let Some(init) = param_i64(params, "INIT", -1)
            .ok()
            .flatten()
            .and_then(|v| u16::try_from(v).ok())
        else {
            return false;
        };
        let Some(inputs) = connection(cell, "I") else {
            return false;
        };
        if inputs.len() != 4 || init == 0 || init == u16::MAX || (identity_only && init != 0xaaaa) {
            return false;
        }
        inputs.iter().enumerate().all(|(i, input)| {
            !crate::agrv2k::init_depends_on(u64::from(init), i as i32)
                || staged(drivers, input, clock, levels - 1, identity_only)
        })
    }
    let same_clock = |bit| staged(&drivers, bit, clock, 1, true);
    let control = |bit| staged(&drivers, bit, clock, 2, false);
    let (data, address, write, mask) = if writes_b {
        ("DataInB", "AddressB", "WeB", "ByteEnB")
    } else {
        ("DataInA", "AddressA", "WeA", "ByteEnA")
    };
    let staged_address = |port| {
        connection(ram, port)
            .is_some_and(|bits| bits.len() == 13 && bits[4..].iter().all(same_clock))
    };
    connection(ram, data).is_some_and(|bits| bits.len() == 18 && bits.iter().all(same_clock))
        && staged_address(address)
        && (!writes_b || staged_address("AddressA"))
        && connection(ram, write).is_some_and(|pins| pins.len() == 1 && control(&pins[0]))
        && connection(ram, mask).is_some_and(|pins| pins.len() == 2 && pins.iter().all(control))
}

/// L48 ROM or a qualified Q32 X13Y4 writable profile. The latter uses all
/// 9216 INIT selectors in logical word-major, least-significant-lane-first order.
fn initialized_memory_supported(
    module: &Value,
    cell: &Value,
    options: &Options,
    portb_read: bool,
    live_mask_lanes: usize,
) -> Result<bool> {
    let memories = module
        .get("cells")
        .and_then(Value::as_object)
        .map(|cells| cells.values().filter(|c| is_bram_cell(c)).count())
        .unwrap_or(0);
    if memories != 1 || portb_read {
        return Ok(false);
    }
    if options.enabled("AGRV2K_BRAM_EXPERIMENTAL_CONFIG")
        || options.enabled("AGRV2K_BRAM_SITE_READ_PATHS")
    {
        return Ok(false);
    }
    let q32 = options.raw("AGRV2K_DEVICE") == Some("AGRV2KQ32");
    let sysclk = options.integer("AGRV2K_SYSCLK")?;
    if (!q32 && options.raw("AGRV2K_DEVICE") != Some("AGRV2KL48"))
        || options.integer("AGRV2K_HSE")? != 8
        || !(sysclk == 10 || (q32 && sysclk == 20))
    {
        return Ok(false);
    }
    let attrs = module.get("attributes");
    let attr = |name: &str| attrs.and_then(|a| a.get(name)).and_then(Value::as_str);
    if attr("AGRV2K_CLOCK_SOURCE_PROFILE") != Some("MCU_BUS_DEFAULT_V1")
        || attr("AGRV2K_CLOCK_CLASS") != Some("GCLK0")
        || cell
            .get("attributes")
            .and_then(|a| a.get("NEXTPNR_BEL"))
            .and_then(Value::as_str)
            != Some("X13Y4_BRAM")
    {
        return Ok(false);
    }
    let params = cell.get("parameters");
    if !matches!(param_i64(params, "PORTA_WIDTH", -1)?, Some(0 | 15)) {
        return Ok(false);
    }
    for (name, value) in [
        ("PORTB_WIDTH", 0),
        ("CLKMODE", 0),
        ("PORTB_CLKIN_EN", 1),
        ("PORTB_CLKOUT_EN", 1),
    ] {
        if param_i64(params, name, 0)? != Some(value) {
            return Ok(false);
        }
    }
    let zero_fields = bram_emit::EXPERIMENTAL_FIELDS.iter().map(|f| f.0).chain([
        "PORTA_CLKIN_EN",
        "PORTA_CLKOUT_EN",
        "PORTA_RSTIN_EN",
        "PORTA_RSTOUT_EN",
        "PORTB_RSTIN_EN",
        "PORTB_RSTOUT_EN",
    ]);
    for name in zero_fields {
        if param_i64(params, name, 0)? != Some(0) {
            return Ok(false);
        }
    }
    if q32 {
        let has_width =
            |port, width| connection(cell, port).is_some_and(|bits| bits.len() == width);
        let empty = |port| connection(cell, port).is_some_and(Vec::is_empty);
        // The router leaves two private, undriven integer nets on unmasked RAM.
        // Constants and module inputs can drive a lane without another cell reference.
        let masks = connection(cell, "ByteEnA")
            .map(Vec::as_slice)
            .unwrap_or_default();
        let external_mask = module
            .get("ports")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|ports| ports.values())
            .filter_map(|port| port.get("bits").and_then(Value::as_array))
            .flatten()
            .any(|bit| masks.contains(bit));
        let writes_b = has_width("WeB", 1);
        let valid_ports = if writes_b {
            live_mask_lanes == 0
                && empty("WeA")
                && has_width("Clk1", 1)
                && cell["connections"]["Clk1"] == cell["connections"]["Clk0"]
                && [
                    "ReA",
                    "ReB",
                    "ClkEn0",
                    "ClkEn1",
                    "AsyncReset0",
                    "AsyncReset1",
                    "DataOutB",
                ]
                .iter()
                .all(|port| connection(cell, port).is_none_or(Vec::is_empty))
                && !options.env_set("AGRV2K_CORE_DIVIDER")
                && cell["attributes"]["agrv2k_clock_domain"] != "core"
                && initialized_mask18_ingress(module, cell, true)
        } else {
            (live_mask_lanes == 0
                || (live_mask_lanes == 2 && initialized_mask18_ingress(module, cell, false)))
                && has_width("WeA", 1)
                && ["WeB", "ReA", "ReB", "Clk1", "ClkEn1", "ClkEn0"]
                    .into_iter()
                    .all(empty)
        };
        return Ok(param_i64(params, "PORTA_WIDTH", -1)? == Some(0)
            && valid_ports
            && params.and_then(|p| p.get("AGM_BYTEEN_A_MASK")).is_none()
            && params
                .and_then(|p| p.get("INIT_VAL"))
                .and_then(Value::as_str)
                .is_some_and(|init| {
                    init.len() == 9216 && init.bytes().all(|b| matches!(b, b'0' | b'1'))
                })
            && has_width("AddressA", 13)
            && has_width("DataInA", 18)
            && has_width("DataOutA", 18)
            && masks.len() == 2
            && masks.iter().all(Value::is_i64)
            && !external_mask
            && has_width("Clk0", 1));
    }
    for name in ["WeA", "WeB", "ReA", "ReB", "Clk1", "ClkEn1"] {
        if connection(cell, name).is_some_and(|bits| !bits.is_empty()) {
            return Ok(false);
        }
    }
    if connection(cell, "AddressA").map_or(0, Vec::len) != 13 {
        return Ok(false);
    }
    Ok(["Clk0", "ClkEn0"].iter().all(|name| {
        connection(cell, name).is_some_and(|bits| bits.len() == 1 && json_int(&bits[0]).is_some())
    }))
}

fn read_bits(data: &Data, name: &str) -> Result<Vec<Bit>> {
    let path = data.chipdb_path(name);
    if !path.exists() {
        bail!("bram requires chipdb/{name} for the selected BRAM mode");
    }
    let table = data.table(&path)?;
    table
        .rows()
        .map(|row| row_bit(row.req("byte")?, row.req("mask")?))
        .collect()
}

fn read_selector_cells(table: &Table) -> Result<IndexMap<(i32, i32, String, i32), Bit>> {
    let mut cells = IndexMap::new();
    for row in table.rows() {
        cells.insert(
            (
                int(row.req("x")?)? as i32,
                int(row.req("y")?)? as i32,
                row.req("mux")?.to_string(),
                int(row.req("sel")?)? as i32,
            ),
            row_bit(row.req("byte")?, row.req("mask")?)?,
        );
    }
    Ok(cells)
}

fn read_site_control_bits(
    data: &Data,
    sites: impl Iterator<Item = (i32, i32)>,
) -> Result<Vec<Bit>> {
    let fields_table = data.chipdb_table("bram_site_rom_ctrl.csv")?;
    let mut fields = Vec::new();
    for row in fields_table.rows() {
        fields.push((row.req("mux")?.to_string(), int(row.req("sel")?)? as i32));
    }
    let table = data.chipdb_table("bram_cell.csv")?;
    let mut cells: HashMap<(i32, i32, String, i32), Bit> = HashMap::new();
    for row in table.rows() {
        let key = (
            int(row.req("x")?)? as i32,
            int(row.req("y")?)? as i32,
            row.req("mux")?.to_string(),
            int(row.req("sel")?)? as i32,
        );
        let bit = row_bit(row.req("byte")?, row.req("mask")?)?;
        if let Some(previous) = cells.get(&key)
            && *previous != bit
        {
            bail!("duplicate BRAM site-control cell {key:?}");
        }
        cells.insert(key, bit);
    }
    let sites: BTreeSet<(i32, i32)> = sites.collect();
    let mut bits = Vec::new();
    for (x, y) in sites {
        for (mux, selection) in &fields {
            let Some(bit) = cells.get(&(x, y, mux.clone(), *selection)) else {
                bail!("BRAM site-control field {mux}[{selection}] has no cell at X{x}Y{y}");
            };
            bits.push(*bit);
        }
    }
    Ok(bits)
}

/// `BramFeature.load_selector_cells`: add BramTile selector cells to the shared cell map.
pub fn load_selector_cells(data: &Data, cell_map: &mut CellMap) -> Result<usize> {
    let path = data.chipdb_path("bram_cell.csv");
    if !path.exists() {
        bail!(
            "bram requires chipdb/bram_cell.csv; refusing to continue without release BramTile selector cells"
        );
    }
    let table = data.table(&path)?;
    let mut count = 0;
    for row in table.rows() {
        let key = (
            int(row.req("x")?)? as i32,
            int(row.req("y")?)? as i32,
            row.req("mux")?.to_string(),
            int(row.req("sel")?)? as i32,
        );
        cell_map
            .cells
            .insert(key, row_bit(row.req("byte")?, row.req("mask")?)?);
        count += 1;
    }
    Ok(count)
}

/// `BramFeature.prepare`.
pub fn prepare(module: &Value, data: &Data, options: &Options) -> Result<BramState> {
    if options.enabled("AGRV2K_BRAM_MULTISITE") {
        crate::bram_multisite::validate(module, options, true)?;
    }
    let mut state = BramState {
        external_sites: options.enabled(crate::validate::clock_resources::EXTERNAL_SITES),
        ..Default::default()
    };
    let requested_profile = options
        .env("AGRV2K_QUALIFIED_ROUTE_PROFILE")
        .filter(|v| !v.is_empty());
    let source_profile = options
        .env("AGRV2K_BRAM_TMUX9_SOURCE_PROFILE")
        .filter(|v| !v.is_empty());
    if requested_profile.is_some() && source_profile.is_some() {
        bail!("TMUX09 checkpoint and source profiles are mutually exclusive");
    }
    let l48_context = || -> Result<bool> {
        Ok(options.raw("AGRV2K_DEVICE") == Some("AGRV2KL48")
            && options.integer("AGRV2K_HSE")? == 8
            && options.integer("AGRV2K_SYSCLK")? == 10)
    };
    // The TMUX09 qualified profiles are L48 qualification checkpoints the weirdo flow never
    // selects; outside their L48 context Python refuses them, and inside it they are not ported.
    if source_profile.is_some() {
        if !l48_context()? {
            bail!(
                "qualified TMUX09 BRAM source profile does not match its bounded registered-source x18 \
                 structure and routes (context=False)"
            );
        }
        bail!("qualified TMUX09 BRAM source profiles are not supported by this generator");
    }
    if requested_profile.is_some() {
        if !l48_context()? {
            bail!(
                "qualified TMUX09 BRAM profile does not match its exact registered-source x18 signature"
            );
        }
        bail!("qualified TMUX09 BRAM checkpoint profiles are not supported by this generator");
    }
    let emitter = BramEmit::load(data)?;
    let empty = serde_json::Map::new();
    let cells = module
        .get("cells")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut net_refs: HashMap<i64, usize> = HashMap::new();
    for cell in cells.values() {
        if let Some(connections) = cell.get("connections").and_then(Value::as_object) {
            for bits in connections.values() {
                for bit in bits.as_array().into_iter().flatten() {
                    if let Some(bit) = json_int(bit) {
                        *net_refs.entry(bit).or_default() += 1;
                    }
                }
            }
        }
    }
    if let Some(ports) = module.get("ports").and_then(Value::as_object) {
        for port in ports.values() {
            if port.get("direction").and_then(Value::as_str) != Some("input") {
                for bit in port
                    .get("bits")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(bit) = json_int(bit) {
                        *net_refs.entry(bit).or_default() += 1;
                    }
                }
            }
        }
    }
    let live = |cell: &Value, port: &str| -> usize {
        connection(cell, port)
            .into_iter()
            .flatten()
            .filter_map(json_int)
            .filter(|bit| net_refs.get(bit).copied().unwrap_or(0) > 1)
            .count()
    };

    for cell in cells.values() {
        let cell_type = cell
            .get("type")
            .map(py_str)
            .unwrap_or_default()
            .to_uppercase();
        let bel = cell
            .get("attributes")
            .and_then(|a| a.get("NEXTPNR_BEL"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let captures = BRAM_BEL.captures(bel);
        if !BRAM_TYPES.contains(&cell_type.as_str()) && captures.is_none() {
            continue;
        }
        let (x, y) = match &captures {
            Some(c) => (int(&c[1])? as i32, int(&c[2])? as i32),
            None => (13, 4),
        };
        let params = cell.get("parameters");
        let portb_read = live(cell, "DataOutB") > 0;
        state.portb_read |= portb_read;
        state.dual_rw |= portb_read && connection(cell, "WeA").is_some_and(|bits| !bits.is_empty());
        state.portb_dynamic_address = state.portb_dynamic_address.max(live(cell, "AddressB"));
        let init_value = param_int(params, "INIT_VAL")?.unwrap_or_default();
        let small = |name: &str| -> Result<i64> {
            param_i64(params, name, 0)?
                .ok_or_else(|| anyhow::anyhow!("BRAM parameter {name} is out of range"))
        };
        let width = small("PORTA_WIDTH")?;
        let width_b = small("PORTB_WIDTH")?;
        let clock_mode = small("CLKMODE")?;
        let porta_read = live(cell, "DataOutA") > 0;
        if (width == 0 || width == 15)
            && !init_value.is_zero()
            && porta_read
            && !initialized_memory_supported(
                module,
                cell,
                options,
                portb_read,
                live(cell, "ByteEnA"),
            )?
            && !(options.enabled("AGRV2K_BRAM_SITE_READ_PATHS")
                && options.enabled("AGRV2K_RESEARCH_UNSAFE")
                && width == 0
                && !portb_read
                && x == 13
                && (1..=4).contains(&y))
        {
            bail!(
                "initialized BRAM Port-A width code {width} is unqualified: VP-AGM-006 requires broader \
                 initialized-read qualification after clock-source and constant-input repairs"
            );
        }
        let narrow_write_on = !options.enabled("AGRV2K_NO_BRAM_NARROW_WRITE");
        if narrow_write_silently_wrong(
            width,
            connection(cell, "WeA"),
            connection(cell, "DataInA"),
            narrow_write_on,
            portb_read,
        ) && !options.enabled("AGRV2K_RESEARCH_UNSAFE")
        {
            bail!(
                "{}",
                narrow_write_refusal(width, narrow_write_on, portb_read)
            );
        }
        let porta_outreg = param_int(params, "PORTA_OUTREG")?.is_some_and(|v| !v.is_zero());
        if write_enabled(connection(cell, "WeA"))
            && width == 0b01111
            && !portb_read
            && !porta_outreg
            && !options.enabled("AGRV2K_RESEARCH_UNSAFE")
        {
            bail!("{X1_UNREGISTERED_WRITE_REFUSAL}");
        }
        let experimental_enabled = options.enabled("AGRV2K_BRAM_EXPERIMENTAL_CONFIG");
        let outreg_writethru_on = !options.enabled("AGRV2K_NO_BRAM_OUTREG_WRITETHRU");
        let mut board_proven_requested = false;
        for name in bram_emit::BOARD_PROVEN_CONFIG_FIELDS {
            if param_int(params, name)?.is_some_and(|v| !v.is_zero()) {
                board_proven_requested = true;
                break;
            }
        }
        if experimental_enabled || (board_proven_requested && outreg_writethru_on) {
            if options.raw("AGRV2K_DEVICE") != Some("AGRV2KL48") {
                bail!("experimental BRAM config is scoped to AGRV2KL48/L48");
            }
            if x != 13 || !(1..=4).contains(&y) {
                bail!("experimental BRAM config is scoped to BramTILE X13Y1..Y4");
            }
        }
        let mut experimental = Vec::new();
        for (name, _, _, _) in bram_emit::EXPERIMENTAL_FIELDS {
            let value = param_int(params, name)?.unwrap_or_default();
            // `_param_int(...) or 0`; an out-of-range value fails emit()'s legality check.
            experimental.push((name.to_string(), value.as_i64().unwrap_or(i64::MIN)));
        }
        let mut enables = Vec::new();
        for port in ["PORTA", "PORTB"] {
            for signal in ["CLKIN", "CLKOUT", "RSTIN", "RSTOUT"] {
                let name = format!("{port}_{signal}_EN");
                let value = param_int(params, &name)?.unwrap_or_default();
                enables.push((
                    name,
                    if value.is_zero() {
                        0
                    } else {
                        value.as_i64().unwrap_or(1)
                    },
                ));
            }
        }
        state.sets.extend(emitter.emit(
            x,
            y,
            width,
            clock_mode,
            &init_value,
            &enables,
            width_b,
            &experimental,
            experimental_enabled,
            outreg_writethru_on,
        )?);
        let byteen_mask = match params.and_then(|p| p.get("AGM_BYTEEN_A_MASK")) {
            None | Some(Value::Null) => String::new(),
            Some(value) => py_str(value).trim().to_uppercase(),
        };
        if matches!(byteen_mask.as_str(), "LOW" | "HIGH" | "BOTH")
            && options.enabled("AGRV2K_BRAM_BYTEEN")
        {
            let mask_low = matches!(byteen_mask.as_str(), "LOW" | "BOTH");
            let mask_high = matches!(byteen_mask.as_str(), "HIGH" | "BOTH");
            if !bram_emit::BYTEEN_BOARD_PROVEN_TILES.contains(&(x, y))
                && !options.enabled("AGRV2K_RESEARCH_UNSAFE")
            {
                bail!(
                    "ByteEn write-mask at BramTILE X{x}Y{y} is not silicon-qualified (only X13Y4 is \
                     board-proven); use --research-unsafe to emit it as a documented experiment"
                );
            }
            let ties = emitter.byteen_gnd_ties(x, y, mask_low, mask_high)?;
            state.sets.extend(ties.iter().copied());
            state.clears.extend(ties.iter().copied());
        }
        state
            .clears
            .extend(emitter.owned_surface(x, y, experimental_enabled, outreg_writethru_on));
        state.cells.push((x, y, width, width_b, clock_mode));
        for key in [super::split::SYSTEM_PORT, super::split::PIN5_PORT] {
            if let Some(port) = cell["attributes"].get(key) {
                let buffer = if key == super::split::PIN5_PORT {
                    super::enable_entry::Pin5::profile(options)?
                        .and_then(|route| route.clock_buffer())
                        .context("missing independent PIN5 buffer")?
                        .index()
                } else {
                    5
                };
                let input = match port.as_str() {
                    Some("0") => 0,
                    Some("1") => 1,
                    _ => bail!("bad split18 clock port"),
                };
                anyhow::ensure!(
                    state
                        .alternate_pin_clocks
                        .insert((x, y, input), buffer)
                        .is_none(),
                    "duplicate split18 RAM clock assignment"
                );
            }
        }
        if cell
            .get("attributes")
            .and_then(|a| a.get("agrv2k_clock_domain"))
            .and_then(Value::as_str)
            == Some("core")
        {
            for (input, port) in ["Clk0", "Clk1"].iter().enumerate() {
                if connection(cell, port)
                    .into_iter()
                    .flatten()
                    .any(Value::is_number)
                {
                    state.core_clock_inputs.insert((x, y, input as u8));
                }
            }
        }
    }

    if !state.cells.is_empty() {
        let control_bits = if !state.dual_rw
            && (options.enabled("AGRV2K_BRAM_SITE_READ_PATHS")
                || options.enabled(crate::validate::clock_resources::EXTERNAL_SITES))
        {
            read_site_control_bits(data, state.cells.iter().map(|c| (c.0, c.1)))?
        } else {
            read_bits(
                data,
                if state.dual_rw {
                    "bram_dual_ctrl.csv"
                } else {
                    "bram_rom_ctrl.csv"
                },
            )?
        };
        for bit in control_bits {
            if !state.dual_rw && state.portb_read && bit == (69006, 2) {
                continue;
            }
            state.sets.push(bit);
        }
        if state.portb_read && !state.dual_rw {
            state
                .sets
                .extend(read_bits(data, "bram_portb_read_ctrl.csv")?);
        }
        if state.portb_read && state.portb_dynamic_address <= 2 {
            state
                .sets
                .extend(read_bits(data, "bram_portb_const_ctrl.csv")?);
        }
    }
    load_routing(&mut state, data, options)?;
    Ok(state)
}

/// `BramFeature.inconsistent_exact_pips`: rows whose bits are not cells of their own destination mux.
pub fn inconsistent_exact_pips(
    exact_pips: &IndexMap<PipKey, Vec<Bit>>,
    cells: &IndexMap<(i32, i32, String, i32), Bit>,
) -> Vec<(PipKey, Bit, Vec<(String, i32)>)> {
    let npi = |family: &str| if family == "RMUX" { 6 } else { 4 };
    let bs = |family: &str| if family == "RMUX" { 10 } else { 12 };
    let mut owner: HashMap<Bit, Vec<(String, i32)>> = HashMap::new();
    for ((x, y, mux, sel), bit) in cells {
        if (*x, *y) == (13, 4) {
            owner.entry(*bit).or_default().push((mux.clone(), *sel));
        }
    }
    let mut rejected = Vec::new();
    for (key, bits) in exact_pips {
        let (dst, src, ddx, ddy) = key;
        let Some(m) = MESH_DST.captures(dst) else {
            continue;
        };
        if src.starts_with("BufMUX") && (*ddx, *ddy) != (0, 0) {
            continue;
        }
        let family = &m[1];
        let index: i32 = m[2].parse().unwrap();
        let config = format!("CFG_{}{}", family, index / npi(family));
        let block = (index % npi(family)) * bs(family);
        for bit in bits {
            let owners = owner.get(bit).cloned().unwrap_or_default();
            if !owners
                .iter()
                .any(|(mux, sel)| *mux == config && block <= *sel && *sel < block + bs(family))
            {
                rejected.push((key.clone(), *bit, owners));
            }
        }
    }
    rejected
}

fn parse_selections(value: &str) -> Result<Vec<i32>> {
    value
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| Ok(int(s)? as i32))
        .collect()
}

fn codeword_key(row: &crate::csv::Row) -> Result<CodewordKey> {
    Ok((
        row.req("dst_family")?.to_string(),
        int(row.req("dst_index")?)? as i32,
        row.req("src_family")?.to_string(),
        int(row.req("src_index")?)? as i32,
        int(row.req("ddx")?)? as i32,
        int(row.req("ddy")?)? as i32,
    ))
}

fn read_pip_cfg(state: &mut BramState, table: &Table) -> Result<()> {
    for row in table.rows() {
        let key = (
            row.req("dst_res")?.to_string(),
            row.req("src_res")?.to_string(),
            int(row.req("ddx")?)? as i32,
            int(row.req("ddy")?)? as i32,
        );
        state
            .exact_pips
            .entry(key)
            .or_default()
            .push(row_bit(row.req("byte")?, row.req("mask")?)?);
    }
    Ok(())
}

fn load_routing(state: &mut BramState, data: &Data, options: &Options) -> Result<()> {
    let path = data.chipdb_path("bram_pip_cfg.csv");
    if !path.exists() {
        bail!("bram requires chipdb/bram_pip_cfg.csv when BRAM is used");
    }
    read_pip_cfg(state, &*data.table(&path)?)?;
    let selector_cells = read_selector_cells(&*data.chipdb_table("bram_cell.csv")?)?;
    let rejected = inconsistent_exact_pips(&state.exact_pips, &selector_cells);
    if let Some(((dst, src, ddx, ddy), bit, owners)) = rejected.first() {
        let owners = if owners.is_empty() {
            "no BramTILE cell".to_string()
        } else {
            format!(
                "[{}]",
                owners
                    .iter()
                    .map(|(m, s)| format!("('{m}', {s})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        bail!(
            "bram_pip_cfg.csv: {} row(s) write config cells outside the destination node's own selector \
             block at X13Y4 (first: {} <- {} d=({},{}) bit ({}, {}) is owned by {}); refusing BRAM routing \
             rather than drive the wrong mux",
            rejected.len(),
            dst,
            src,
            ddx,
            ddy,
            bit.0,
            bit.1,
            owners
        );
    }
    let path = data.chipdb_path("bram_route_codewords.csv");
    if !path.exists() {
        bail!("bram requires chipdb/bram_route_codewords.csv when BRAM is used");
    }
    for row in data.table(&path)?.rows() {
        let profiles: HashSet<&str> = row
            .get("qualified_profiles")
            .unwrap_or("")
            .split(';')
            .filter(|s| !s.is_empty())
            .collect();
        if !profiles.is_empty()
            && !state
                .qualified_profile
                .as_deref()
                .is_some_and(|p| profiles.contains(p))
        {
            continue;
        }
        let key = codeword_key(&row)?;
        if state.exact_codewords.contains_key(&key) {
            bail!("duplicate exact BRAM route codeword {key:?}");
        }
        state.exact_codewords.insert(
            key,
            (
                row.req("config")?.to_string(),
                parse_selections(row.req("clear_selections")?)?,
                parse_selections(row.req("set_selections")?)?,
            ),
        );
    }
    load_control_codewords(state, data)?;
    if options.enabled("AGRV2K_BRAM_SITE_READ_PATHS") {
        let path = data.chipdb_path("bram_site_control_route_codewords.csv");
        if !path.exists() {
            bail!("bram site-read mode requires chipdb/bram_site_control_route_codewords.csv");
        }
        for row in data.table(&path)?.rows() {
            let key = codeword_key(&row)?;
            if state.exact_codewords.contains_key(&key) {
                bail!("duplicate experimental BRAM control route codeword {key:?}");
            }
            state.exact_codewords.insert(
                key,
                (
                    row.req("config")?.to_string(),
                    parse_selections(row.req("clear_selections")?)?,
                    parse_selections(row.req("set_selections")?)?,
                ),
            );
        }
    }
    if options.enabled("AGRV2K_X9_Q5_ALT_EXPERIMENT") {
        let path = data.chipdb_path("bram_x9_data5_alt_candidate_pip_cfg.csv");
        if !path.exists() {
            bail!(
                "BRAM x9 Q5 alternate mode requires chipdb/bram_x9_data5_alt_candidate_pip_cfg.csv"
            );
        }
        read_pip_cfg(state, &*data.table(&path)?)?;
    }
    let path = data.chipdb_path("bram_resolver.json");
    if !path.exists() {
        bail!("bram requires chipdb/bram_resolver.json when BRAM is used");
    }
    let json = data.json(&path)?;
    let ints = |value: &Value| -> HashMap<String, i64> {
        value
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_i64()?)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let lists = |value: &Value| -> Result<HashMap<String, Vec<i64>>> {
        let Some(object) = value.as_object() else {
            bail!("bram_resolver.json level is not an object")
        };
        object
            .iter()
            .map(|(k, v)| {
                let list = v
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_i64).collect())
                    .ok_or_else(|| anyhow::anyhow!("bram_resolver.json entry {k} is not a list"))?;
                Ok((k.clone(), list))
            })
            .collect()
    };
    let missing = || anyhow::anyhow!("bram_resolver.json lacks a resolver level");
    state.resolver = Some(Resolver {
        npi: ints(json.get("NPI").ok_or_else(missing)?),
        bs: ints(json.get("BS").ok_or_else(missing)?),
        l0: lists(json.get("L0").ok_or_else(missing)?)?,
        l1: lists(json.get("L1").ok_or_else(missing)?)?,
    });
    json.get("L2").ok_or_else(missing)?;
    Ok(())
}

pub fn load_control_codewords(state: &mut BramState, data: &Data) -> Result<()> {
    let table = data.chipdb_table("bram_control_codewords.csv")?;
    let mut seen = HashSet::new();
    for row in table.rows() {
        let family = row.req("dst_family")?;
        let index = int(row.req("dst_index")?)? as i32;
        let width = match family {
            "KMUX" => 9,
            "TMUX" => 8,
            _ => bail!("invalid BRAM control destination {family}{index}"),
        };
        if !(0 <= index && index < if family == "KMUX" { 10 } else { 16 }) {
            bail!("invalid BRAM control destination {family}{index}");
        }
        let key = (
            family.to_string(),
            index,
            row.req("src_family")?.to_string(),
            int(row.req("src_index")?)? as i32,
            int(row.req("ddx")?)? as i32,
            int(row.req("ddy")?)? as i32,
        );
        if !seen.insert(key.clone()) {
            bail!("duplicate BRAM control codeword {key:?}");
        }
        let clear: Vec<i32> = (index * width..(index + 1) * width).collect();
        let sels = parse_selections(row.req("set_selections")?)?;
        let unique: HashSet<i32> = sels.iter().copied().collect();
        if sels.is_empty()
            || unique.len() != sels.len()
            || !unique.iter().all(|s| clear.contains(s))
        {
            bail!("BRAM control codeword writes outside its field: {key:?}");
        }
        state
            .exact_codewords
            .entry(key)
            .or_insert((format!("CFG_{family}"), clear, sels));
    }
    Ok(())
}

fn resolve(
    state: &BramState,
    df: &str,
    di: i32,
    sf: &str,
    si: i32,
    ddx: i32,
    ddy: i32,
) -> Result<Option<Vec<i64>>> {
    let Some(resolver) = &state.resolver else {
        return Ok(None);
    };
    if BRAM_CONTROL_FAMILIES.contains(&df) {
        return Ok(None);
    }
    let Some(&npi) = resolver.npi.get(df) else {
        bail!("BRAM resolver has no NPI entry for {df}")
    };
    let Some(&bs) = resolver.bs.get(df) else {
        bail!("BRAM resolver has no BS entry for {df}")
    };
    let group = (di as i64).rem_euclid(npi);
    let block = group * bs;
    let exact = format!("{df}|{di}|{sf}|{si}|{ddx}|{ddy}");
    let local = format!("{df}|{group}|{sf}|{si}|{ddx}|{ddy}");
    let selectors = match resolver.l0.get(&exact).filter(|s| !s.is_empty()) {
        Some(found) => Some(found),
        None => resolver.l1.get(&local),
    };
    Ok(selectors.map(|s| s.iter().map(|sel| block + sel).collect()))
}

/// `BramFeature.resolve_route`: emit the BramTILE codeword for one routed pip.
///
/// Returns `None` when the pip is not a BRAM hop, `Some(mapped)` otherwise. `route_sets` and
/// `route_clears` are the routing feature's pending lists; `exact_pair` is its clean_edge
/// selector pair at this coordinate. The routing feature's `mux_groups` argument is its `NPG`.
#[allow(clippy::too_many_arguments)]
pub fn resolve_route(
    state: &mut BramState,
    source: Wire,
    destination: Wire,
    cell_map: &CellMap,
    route_sets: &mut Vec<Bit>,
    route_clears: Option<&mut Vec<Bit>>,
    exact_pair: Option<&[i64]>,
) -> Result<Option<bool>> {
    let (sx, sy, sf, si) = source;
    let (dx, dy, df, di) = destination;
    if (source, destination) == BRAM_FIXED_PRESENTATION {
        return Ok(state
            .qualified_profile
            .as_deref()
            .map(|profile| BRAM_TMUX9_QUALIFIED_PROFILES.contains(&profile)));
    }
    let key: PipKey = (format!("{df}{di}"), format!("{sf}{si}"), dx - sx, dy - sy);
    // Exact PIP entries store physical Y4 bit positions. Resolve the same
    // mux and selector on the occupied row, never a byte displacement.
    if (1..=3).contains(&dy)
        && state.external_sites
        && state.cells.iter().any(|c| (c.0, c.1) == (13, dy))
        && (dx == 13 || (sx == 13 && sy == dy && sf == "BufMUX" && df == "RMUX" && dx == 14))
        && matches!(df, "RMUX" | "IMUX")
        && let Some(exact) = state.exact_pips.get(&key).filter(|b| !b.is_empty())
    {
        let group = if df == "RMUX" { di / 6 } else { di / 4 };
        let config = format!("CFG_{df}{group}");
        for &bit in exact {
            let sel = (0..if df == "IMUX" { 48 } else { 60 })
                .find(|&sel| cell_map.get(dx, 4, &config, sel) == Some(bit))
                .ok_or_else(|| anyhow::anyhow!("unowned BRAM selector {bit:?} for {key:?}"))?;
            route_sets.push(
                cell_map
                    .get(dx, dy, &config, sel)
                    .ok_or_else(|| anyhow::anyhow!("missing {config}[{sel}] at X{dx}Y{dy}"))?,
            );
        }
        return Ok(Some(true));
    }
    if sf == "BufMUX" && (sx, sy) == (13, 4) && df == "RMUX" {
        if let Some(bits) = state.exact_pips.get(&key).filter(|b| !b.is_empty()) {
            route_sets.extend(bits.iter().copied());
            return Ok(Some(true));
        }
        return Ok(Some(false));
    }
    let active = (dx, dy) == (13, 4) || state.cells.iter().any(|c| (c.0, c.1) == (dx, dy));
    if !active || !BRAM_FAMILIES.contains(&df) {
        return Ok(None);
    }
    let codeword_key: CodewordKey = (df.to_string(), di, sf.to_string(), si, dx - sx, dy - sy);
    if let Some((config, clear_selections, set_selections)) =
        state.exact_codewords.get(&codeword_key).cloned()
    {
        let resolved_clears: Vec<Option<Bit>> = clear_selections
            .iter()
            .map(|&sel| cell_map.get(dx, dy, &config, sel))
            .collect();
        let resolved_sets: Vec<Option<Bit>> = set_selections
            .iter()
            .map(|&sel| cell_map.get(dx, dy, &config, sel))
            .collect();
        let mut missing = Vec::new();
        for (op, sels, bits) in [
            ("clear", &clear_selections, &resolved_clears),
            ("set", &set_selections, &resolved_sets),
        ] {
            for (sel, bit) in sels.iter().zip(bits.iter()) {
                if bit.is_none() {
                    missing.push(format!("('{op}', {sel})"));
                }
            }
        }
        if !missing.is_empty() {
            bail!(
                "exact BRAM route codeword {config} has no physical cell(s) [{}]",
                missing.join(", ")
            );
        }
        let Some(route_clears) = route_clears else {
            bail!("exact BRAM route codeword {config} requires clear-bit emission");
        };
        if BRAM_CONTROL_FAMILIES.contains(&df) {
            let field_key = (dx, dy, df.to_string(), di);
            let owner = (sx, sy, sf.to_string(), si);
            if let Some(previous) = state.control_owners.get(&field_key)
                && *previous != owner
            {
                bail!(
                    "conflicting BRAM control sources for {field_key:?}: {previous:?} and {owner:?}"
                );
            }
            state.control_owners.insert(field_key, owner);
        }
        let resolved_clears: Vec<Bit> = resolved_clears.into_iter().flatten().collect();
        let cleared: HashSet<Bit> = resolved_clears.iter().copied().collect();
        state.sets.retain(|bit| !cleared.contains(bit));
        route_clears.extend(resolved_clears);
        route_sets.extend(resolved_sets.into_iter().flatten());
        return Ok(Some(true));
    }
    if BRAM_CONTROL_FAMILIES.contains(&df) {
        return Ok(Some(false));
    }
    if (dx, dy) == (13, 4)
        && let Some(exact) = state.exact_pips.get(&key).filter(|b| !b.is_empty())
    {
        route_sets.extend(exact.iter().copied());
        return Ok(Some(true));
    }
    let mut selectors = resolve(state, df, di, sf, si, dx - sx, dy - sy)?;
    if let (Some(pair), Some(resolver)) = (exact_pair, &state.resolver)
        && let (Some(&npi), false) = (resolver.npi.get(df), BRAM_CONTROL_FAMILIES.contains(&df))
    {
        let Some(&bs) = resolver.bs.get(df) else {
            bail!("BRAM resolver has no BS entry for {df}")
        };
        let block = (di as i64).rem_euclid(npi) * bs;
        let exact_sel: Vec<i64> = pair.iter().map(|s| block + s).collect();
        if selectors
            .as_ref()
            .is_some_and(|s| !s.is_empty() && *s != exact_sel)
        {
            state.overruled += 1;
        }
        selectors = Some(exact_sel);
    }
    let config = if BRAM_FLAT_FAMILIES.contains(&df) {
        format!("CFG_{df}")
    } else {
        let Some(&(_, groups)) = NPG.iter().find(|(family, _)| *family == df) else {
            bail!("routing mux_groups has no entry for {df}");
        };
        format!("CFG_{}{}", df, (di as i64).div_euclid(groups))
    };
    let mut count = 0;
    if let Some(selectors) = selectors.filter(|s| !s.is_empty()) {
        let resolved: Vec<(i64, Option<Bit>)> = selectors
            .iter()
            .map(|&sel| (sel, cell_map.get(dx, dy, &config, sel as i32)))
            .collect();
        let missing: Vec<String> = resolved
            .iter()
            .filter(|(_, b)| b.is_none())
            .map(|(s, _)| s.to_string())
            .collect();
        if !missing.is_empty() && missing.len() != resolved.len() {
            bail!(
                "BRAM routing selector {config} @X{dx}Y{dy} has no config cell for selector(s) [{}] in \
                 bram_cell.csv/pips_full.csv; refusing to emit a partial BramTile codeword for {df}{di} <- {sf}{si}",
                missing.join(", ")
            );
        }
        for (_, bit) in resolved {
            if let Some(bit) = bit {
                route_sets.push(bit);
                count += 1;
            }
        }
    }
    Ok(Some(count > 0))
}

/// Assign both connected RAM clock inputs to the separate fabric core clock.
pub fn assign_core_clocks(state: &mut BramState, cells: &CellMap) -> Result<Vec<Bit>> {
    assign_clocks(state, cells, None)
}

/// Replace the default processor selectors with the validated physical source.
pub(crate) fn assign_clocks(
    state: &mut BramState,
    cells: &CellMap,
    pin: Option<super::pin_entry::Buffer>,
) -> Result<Vec<Bit>> {
    let mut distribution = super::distribution::ClockDistribution::default();
    let mut inputs = state.core_clock_inputs.clone();
    if pin.is_some() && !state.cells.is_empty() {
        anyhow::ensure!(
            inputs.is_empty(),
            "PIN21 arrays do not allow core-clock overrides"
        );
        for &(x, y, width, width_b, mode) in &state.cells {
            anyhow::ensure!(
                x == 13
                    && (1..=4).contains(&y)
                    && (y == 4 || state.external_sites)
                    && (width, width_b, mode) == (0, 0, 0)
                    && inputs.insert((x, y, 0)),
                "PIN21 requires distinct qualified x18 sites"
            );
            inputs.insert((x, y, 1));
        }
    }
    let mut masks = HashMap::<usize, u8>::new();
    let mut selected = Vec::new();
    let mut owned = Vec::new();
    for (x, y, input) in inputs {
        let buffer = if let Some(primary) = pin {
            state
                .alternate_pin_clocks
                .get(&(x, y, input))
                .copied()
                .unwrap_or(primary.index())
        } else {
            1
        };
        for ((byte, mask), enabled) in distribution
            .assign(x, y, buffer, input)?
            .bank(cells, x, y)?
        {
            *masks.entry(byte).or_default() |= mask;
            owned.push((byte, mask));
            if enabled {
                selected.push((byte, mask));
            }
        }
    }
    if !owned.is_empty() {
        // Site control blobs can include the default processor-clock selector.
        state.sets.retain_mut(|(byte, mask)| {
            *mask &= !masks.get(byte).copied().unwrap_or(0);
            *mask != 0
        });
        state.clears.extend_from_slice(&owned);
        state.sets.extend(selected);
    }
    Ok(owned)
}

/// `BramFeature.writable_bits`.
pub fn writable_bits(state: &BramState) -> Vec<Bit> {
    let bits: BTreeSet<Bit> = state
        .clears
        .iter()
        .chain(state.sets.iter())
        .copied()
        .collect();
    bits.into_iter().collect()
}

/// `BramFeature.clear_bitstream`.
pub fn clear_bitstream(canvas: &mut Canvas, writer: &Writer, state: &BramState) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.clears {
        if byte < canvas.image.len() {
            canvas.clear(writer, byte, mask, "BRAM")?;
            count += 1;
        }
    }
    Ok(count)
}

/// `BramFeature.emit_bitstream`.
pub fn emit_bitstream(canvas: &mut Canvas, writer: &Writer, state: &BramState) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "BRAM")?;
            count += 1;
        }
    }
    Ok(count)
}
