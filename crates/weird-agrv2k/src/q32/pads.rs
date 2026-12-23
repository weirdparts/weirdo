//! AGRV2KQ32 pad parking, direction, pad cells and processor-lane selects (`q32_pads.py`).

use super::frame::FeatureMap;
use super::tables::*;
use super::{CornerPad, Pad};
use crate::cells::{Bit, CellMap};
use crate::data::Data;
use crate::options::Options;
use crate::py;
use anyhow::{Result, bail};
use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

pub const DEVICE: &str = "AGRV2KQ32";

/// `padfeed_exact` key: `(dx, dy, di, sx, sy, source family, si)`.
pub type FeedKey = (i32, i32, i32, i32, i32, String, i32);
/// `vendor_exact` key: `(dst family, dx, dy, di, sx, sy, src family, si)`.
pub type VendorKey = (String, i32, i32, i32, i32, i32, String, i32);
/// `(x, y, index, x, y, index)` of a two-wire hop.
pub type HopKey = (i32, i32, i32, i32, i32, i32);
/// A hop selector: `(cfg x, cfg y, cfg group, selections)`.
pub type HopCode = (i32, i32, String, Vec<i32>);

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

static BEL: LazyLock<Regex> = LazyLock::new(|| re(r"^X(\d+)Y(\d+)_(IPAD|OPAD|IOB|OEPAD|IO)(\d+)$"));
static FEED: LazyLock<Regex> =
    LazyLock::new(|| re(r"^X(\d+)Y(\d+)_RMUX(\d+)\.X(\d+)Y(\d+)_IOMUX(\d+)$"));
static FEED_HOP: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^X(\d+)Y(\d+)_(RMUX|InputMUX|BufMUX|OMUX)(\d+)\.X(\d+)Y(\d+)_RMUX(\d+)$")
});
static RMUX_HOP: LazyLock<Regex> =
    LazyLock::new(|| re(r"^X(\d+)Y(\d+)_RMUX(\d+)\.X(\d+)Y(\d+)_RMUX(\d+)$"));
static ENTRY_HOP: LazyLock<Regex> =
    LazyLock::new(|| re(r"^X(\d+)Y(\d+)_InputMUX(\d+)\.X(\d+)Y(\d+)_RMUX(\d+)$"));
static EXIT: LazyLock<Regex> = LazyLock::new(|| re(r"\.X(\d+)Y(\d+)_(BBMUX[SEW])(\d+)$"));
static LANE_EXIT: LazyLock<Regex> =
    LazyLock::new(|| re(r"^X\d+Y\d+_BufMUX(\d+)\.X(\d+)Y(\d+)_InputMUX(\d+)$"));
static ANALOG_EXIT: LazyLock<Regex> = LazyLock::new(|| re(r"^(X(\d+)Y(\d+)_InputMUX(\d+))\."));

fn int(text: &str) -> Result<i32> {
    Ok(py::int(text)? as i32)
}

fn pad(pin: &str) -> Option<&'static Pad> {
    PADS.iter()
        .find(|(name, _)| *name == pin)
        .map(|(_, pad)| pad)
}

fn corner(pin: &str) -> Option<&'static CornerPad> {
    CORNER_PADS
        .iter()
        .find(|(name, _)| *name == pin)
        .map(|(_, pad)| pad)
}

fn site(pin: &str) -> (i32, i32, i32) {
    match pad(pin) {
        Some(p) => (p.x, p.y, p.z),
        None => corner(pin).expect("characterized pin").site,
    }
}

fn slots(pin: &str) -> i32 {
    pad(pin).map_or(4, |p| p.slots)
}

fn park(slots: i32, z: i32, k: i32) -> String {
    let group = z + slots * k;
    format!(
        "CFG_IOMUX{}[{}]",
        group.div_euclid(6),
        7 * group.rem_euclid(6) + 6
    )
}

fn selects(slots: i32, z: i32, k: i32) -> Vec<String> {
    let group = z + slots * k;
    (0..6)
        .map(|bit| {
            format!(
                "CFG_IOMUX{}[{}]",
                group.div_euclid(6),
                7 * group.rem_euclid(6) + bit
            )
        })
        .collect()
}

fn modules(document: &Value) -> impl Iterator<Item = &serde_json::Map<String, Value>> {
    document
        .get("modules")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(Value::as_object)
}

/// Every routed pip (`ROUTING` fields 1, 4, 7, ...) of every net of every module, in document order.
fn routed_pips(document: &Value) -> Vec<&str> {
    let mut out = Vec::new();
    for module in modules(document) {
        let Some(nets) = module.get("netnames").and_then(Value::as_object) else {
            continue;
        };
        for net in nets.values() {
            let Some(routing) = net
                .get("attributes")
                .and_then(|a| a.get("ROUTING"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            out.extend(routing.split(';').skip(1).step_by(3));
        }
    }
    out
}

/// `pad_roles`: `{pin: "in" | "out" | "tri" | "io"}` in first-use order.
pub fn pad_roles(document: &Value) -> Result<IndexMap<String, &'static str>> {
    let mut by_site: HashMap<(i32, i32, i32), &str> = PADS
        .iter()
        .map(|(pin, p)| ((p.x, p.y, p.z), *pin))
        .collect();
    by_site.extend(CORNER_PADS.iter().map(|(pin, p)| (p.site, *pin)));
    let mut roles: IndexMap<String, &'static str> = IndexMap::new();
    for module in modules(document) {
        let Some(cells) = module.get("cells").and_then(Value::as_object) else {
            continue;
        };
        for cell in cells.values() {
            if cell.get("type").and_then(Value::as_str) != Some("GENERIC_IOB") {
                continue;
            }
            let bel = cell
                .get("attributes")
                .and_then(|a| a.get("NEXTPNR_BEL"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let Some(m) = BEL.captures(bel) else { continue };
            let key = (int(&m[1])?, int(&m[2])?, int(&m[4])?);
            let Some(pin) = by_site.get(&key) else {
                bail!(
                    "q32_pads: pad bel {} is not a characterized {DEVICE} pin",
                    &m[0]
                );
            };
            let role = match &m[3] {
                "IPAD" => "in",
                "OPAD" => "out",
                "OEPAD" => "tri",
                "IOB" => "io",
                kind => bail!(
                    "q32_pads: {pin} uses pad bel kind {kind}, which is not characterized on {DEVICE}"
                ),
            };
            if *roles.entry(pin.to_string()).or_insert(role) != role {
                bail!("q32_pads: {pin} is used as both input and output");
            }
        }
    }
    Ok(roles)
}

/// `pad_feeders`: `{(pad_x, pad_y, z): pad-tile RMUX index}` from the routed pips.
pub fn pad_feeders(document: &Value) -> Result<IndexMap<(i32, i32, i32), i32>> {
    let mut feeders = IndexMap::new();
    for pip in routed_pips(document) {
        if let Some(m) = FEED.captures(pip)
            && m[1] == m[4]
            && m[2] == m[5]
        {
            feeders.insert((int(&m[4])?, int(&m[5])?, int(&m[6])?), int(&m[3])?);
        }
    }
    Ok(feeders)
}

fn hop_code(code: &(i32, i32, &str, &[i32])) -> HopCode {
    (code.0, code.1, code.2.to_string(), code.3.to_vec())
}

/// `feed_hop_codewords`: FEED_HOPS (and the corner pad's feeds) in `padfeed_exact` form.
pub fn feed_hop_codewords(selector_cells: &CellMap) -> Result<IndexMap<FeedKey, Vec<Bit>>> {
    let mut out = IndexMap::new();
    for (pip, (cx, cy, cfg, selections)) in FEED_HOPS {
        let Some(m) = FEED_HOP.captures(pip) else {
            bail!("q32_pads: FEED_HOPS pip {pip} has no feed-hop shape")
        };
        let cells: Vec<Option<Bit>> = selections
            .iter()
            .map(|&s| selector_cells.get(*cx, *cy, cfg, s))
            .collect();
        if cells.iter().any(Option::is_none) {
            bail!(
                "q32_pads: no selector cell for {pip} {cfg}{}",
                py_tuple(selections)
            );
        }
        out.insert(
            (
                int(&m[5])?,
                int(&m[6])?,
                int(&m[7])?,
                int(&m[1])?,
                int(&m[2])?,
                m[3].to_string(),
                int(&m[4])?,
            ),
            cells.into_iter().flatten().collect(),
        );
    }
    for (_, pad) in CORNER_PADS {
        for (pip, cells) in [(pad.feed_pip, pad.feed), (pad.oe_feed_pip, pad.oe_feed)] {
            let m = RMUX_HOP.captures(pip).unwrap();
            out.insert(
                (
                    int(&m[4])?,
                    int(&m[5])?,
                    int(&m[6])?,
                    int(&m[1])?,
                    int(&m[2])?,
                    "RMUX".to_string(),
                    int(&m[3])?,
                ),
                cells.to_vec(),
            );
        }
    }
    Ok(out)
}

fn py_tuple(values: &[i32]) -> String {
    match values {
        [one] => format!("({one},)"),
        _ => format!(
            "({})",
            values
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `mcu_entry_hops`: `{(dx, dy, di, sx, sy, si): (cfg, selections)}`.
pub fn mcu_entry_hops() -> Result<IndexMap<HopKey, (String, Vec<i32>)>> {
    let mut out = IndexMap::new();
    for (pip, (_, _, cfg, selections)) in FEED_HOPS {
        if let Some(m) = ENTRY_HOP.captures(pip) {
            out.insert(
                (
                    int(&m[4])?,
                    int(&m[5])?,
                    int(&m[6])?,
                    int(&m[1])?,
                    int(&m[2])?,
                    int(&m[3])?,
                ),
                (cfg.to_string(), selections.to_vec()),
            );
        }
    }
    Ok(out)
}

/// `FEED_HOPS` as an ordered map.
pub fn feed_hops() -> IndexMap<&'static str, HopCode> {
    FEED_HOPS
        .iter()
        .map(|(pip, code)| (*pip, hop_code(code)))
        .collect()
}

/// `pad_sites`.
pub fn pad_sites() -> HashSet<(i32, i32, i32)> {
    PADS.iter()
        .map(|(_, p)| (p.x, p.y, p.z))
        .chain(CORNER_PADS.iter().map(|(_, p)| p.site))
        .collect()
}

/// `enable_mux`.
pub fn enable_mux(pin: &str) -> i32 {
    site(pin).2 + slots(pin)
}

/// `pad_terminals`.
pub fn pad_terminals() -> BTreeSet<(i32, i32, i32)> {
    let mut out = BTreeSet::new();
    for (pin, _) in INPUT_MUX {
        let (x, y, z) = site(pin);
        out.insert((x, y, z));
        out.insert((x, y, enable_mux(pin)));
    }
    out
}

/// `terminal_pips`.
pub fn terminal_pips() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (x, y, index) in pad_terminals() {
        let feeders = FEEDERS
            .iter()
            .find(|(key, _)| *key == (x, y))
            .expect("feeders")
            .1;
        let terminals = TERMINALS
            .iter()
            .find(|(key, _)| *key == (x, y, index))
            .expect("terminals")
            .1;
        for feeder in feeders {
            if terminals.contains(feeder) {
                out.push((
                    format!("X{x}Y{y}_RMUX{feeder:02}"),
                    format!("X{x}Y{y}_IOMUX{index:02}"),
                ));
            }
        }
    }
    out
}

/// An `enabled_bels` row.
#[derive(Clone, Debug)]
pub struct EnabledBel {
    pub kind: &'static str,
    pub bel: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub input: String,
    pub data: String,
    pub enable: String,
}

/// `enabled_bels`: IOB and OEPAD bels of every pad with an input mux, by pin name.
pub fn enabled_bels() -> Vec<EnabledBel> {
    let mut pins: Vec<(&str, i32)> = INPUT_MUX.to_vec();
    pins.sort();
    let mut out = Vec::new();
    for (pin, inputmux) in pins {
        let (x, y, z) = site(pin);
        for kind in ["IOB", "OEPAD"] {
            out.push(EnabledBel {
                kind,
                bel: format!("X{x}Y{y}_{kind}{z}"),
                x,
                y,
                z,
                input: format!("X{x}Y{y}_InputMUX{inputmux:02}"),
                data: format!("X{x}Y{y}_IOMUX{z:02}"),
                enable: format!("X{x}Y{y}_IOMUX{:02}", enable_mux(pin)),
            });
        }
    }
    out
}

fn extra_input_hop(
    pin: &str,
) -> &'static (i32, i32, i32, i32, i32, i32, &'static str, &'static [i32]) {
    &EXTRA_INPUT_HOPS
        .iter()
        .find(|(name, _)| *name == pin)
        .expect("input hop")
        .1
}

/// `new_output_bels`: `(bel, pad x, pad y, z)`.
pub fn new_output_bels() -> Vec<(String, i32, i32, i32)> {
    NEW_OUTPUT_PADS
        .iter()
        .map(|pin| {
            let (x, y, z) = site(pin);
            (format!("X{x}Y{y}_OPAD{z}"), x, y, z)
        })
        .collect()
}

/// `new_input_bels`: `(bel, pad x, pad y, z, InputMUX resource)`.
pub fn new_input_bels() -> Vec<(String, i32, i32, i32, String)> {
    NEW_INPUT_PADS
        .iter()
        .map(|pin| {
            let (x, y, z) = site(pin);
            (
                format!("X{x}Y{y}_IPAD{z}"),
                x,
                y,
                z,
                format!("InputMUX{:02}", extra_input_hop(pin).2),
            )
        })
        .collect()
}

/// `new_input_pips`.
pub fn new_input_pips() -> Vec<(String, String)> {
    NEW_INPUT_PADS
        .iter()
        .map(|pin| extra_input_hop(pin))
        .chain(ALTERNATE_INPUT_HOPS.iter())
        .map(|hop| {
            (
                format!("X{}Y{}_InputMUX{:02}", hop.0, hop.1, hop.2),
                format!("X{}Y{}_RMUX{:02}", hop.3, hop.4, hop.5),
            )
        })
        .collect()
}

/// `input_bels`.
pub fn input_bels() -> HashSet<String> {
    EXTRA_INPUT_HOPS
        .iter()
        .map(|(pin, _)| {
            let (x, y, z) = site(pin);
            format!("X{x}Y{y}_IPAD{z}")
        })
        .collect()
}

/// `input_edges`: `{(pad_x, pad_y, inputmux, dst_x, dst_y, dst_rmux): (cfg, selections)}`; the
/// Python value carries two further empty lists.
pub fn input_edges() -> IndexMap<HopKey, (String, Vec<i32>)> {
    EXTRA_INPUT_HOPS
        .iter()
        .map(|(_, hop)| hop)
        .chain(ALTERNATE_INPUT_HOPS.iter())
        .map(|h| {
            (
                (h.0, h.1, h.2, h.3, h.4, h.5),
                (h.6.to_string(), h.7.to_vec()),
            )
        })
        .collect()
}

/// `output_bels`.
pub fn output_bels() -> HashSet<String> {
    EXTRA_OUTPUTS
        .iter()
        .map(|pin| {
            let (x, y, z) = site(pin);
            format!("X{x}Y{y}_OPAD{z}")
        })
        .collect()
}

/// `lane_sites`: lane index -> analog block tile.
pub fn lane_sites() -> IndexMap<i32, (i32, i32)> {
    LANE_SITES.iter().copied().collect()
}

/// `VENDOR_HOPS` (`engine/q32_vendor_hops.csv`): pip -> selector, later rows overriding.
pub fn vendor_hops(data: &Data) -> Result<IndexMap<String, HopCode>> {
    let table = data.table(&data.engine.join("q32_vendor_hops.csv"))?;
    let mut out = IndexMap::with_capacity(table.len());
    for row in table.rows() {
        let selections = row
            .req("selections")?
            .split_whitespace()
            .map(int)
            .collect::<Result<Vec<_>>>()?;
        out.insert(
            row.req("pip")?.to_string(),
            (
                int(row.req("cfg_x")?)?,
                int(row.req("cfg_y")?)?,
                row.req("cfg")?.to_string(),
                selections,
            ),
        );
    }
    Ok(out)
}

/// Final `EXTRA_PIPS`: the static hops, then every vendor hop that is not a feed hop.
pub fn extra_pips(vendor_hops: &IndexMap<String, HopCode>) -> Vec<(String, String)> {
    let feed: HashSet<&str> = FEED_HOPS.iter().map(|(pip, _)| *pip).collect();
    let mut out: Vec<(String, String)> = EXTRA_PIPS_STATIC
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    for pip in vendor_hops.keys() {
        if !feed.contains(pip.as_str()) {
            let mut parts = pip.split('.');
            out.push((
                parts.next().unwrap_or("").to_string(),
                parts.next().unwrap_or("").to_string(),
            ));
        }
    }
    out
}

/// `vendor_hop_codewords`: VENDOR_HOPS as `{(df, dx, dy, di, sx, sy, sf, si): cells}`.
pub fn vendor_hop_codewords(
    vendor_hops: &IndexMap<String, HopCode>,
    selector_cells: &CellMap,
) -> Result<IndexMap<VendorKey, Vec<Bit>>> {
    let mut out = IndexMap::with_capacity(vendor_hops.len());
    for (pip, (cx, cy, cfg, selections)) in vendor_hops {
        let Some(((sx, sy, sf, si), (dx, dy, df, di))) = vendor_hop_shape(pip) else {
            bail!("q32_pads: vendor hop {pip} has no vendor-hop shape");
        };
        let cells: Vec<Option<Bit>> = selections
            .iter()
            .map(|&s| selector_cells.get(*cx, *cy, cfg, s))
            .collect();
        if cells.iter().any(Option::is_none) {
            bail!(
                "q32_pads: no selector cell for {pip} {cfg}{}",
                py_tuple(selections)
            );
        }
        out.insert(
            (df.to_string(), dx, dy, di, sx, sy, sf.to_string(), si),
            cells.into_iter().flatten().collect(),
        );
    }
    Ok(out)
}

/// `_VENDOR_HOP`: `X(\d+)Y(\d+)_(RMUX|OMUX|IMUX)(\d+)\.X(\d+)Y(\d+)_(RMUX|IMUX)(\d+)`, in full.
fn vendor_hop_shape(pip: &str) -> Option<((i32, i32, &str, i32), (i32, i32, &str, i32))> {
    fn number(text: &str) -> Option<(i32, &str)> {
        let end = text
            .bytes()
            .position(|b| !b.is_ascii_digit())
            .unwrap_or(text.len());
        if end == 0 || end > 9 {
            return None;
        }
        Some((text[..end].parse().ok()?, &text[end..]))
    }
    fn wire<'a>(
        text: &'a str,
        families: &[&'static str],
    ) -> Option<((i32, i32, &'static str, i32), &'a str)> {
        let (x, rest) = number(text.strip_prefix('X')?)?;
        let (y, rest) = number(rest.strip_prefix('Y')?)?;
        let rest = rest.strip_prefix('_')?;
        let family = *families.iter().find(|family| rest.starts_with(**family))?;
        let (index, rest) = number(&rest[family.len()..])?;
        Some(((x, y, family, index), rest))
    }
    let (source, rest) = wire(pip, &["RMUX", "OMUX", "IMUX"])?;
    let (destination, rest) = wire(rest.strip_prefix('.')?, &["RMUX", "IMUX"])?;
    rest.is_empty().then_some((source, destination))
}

fn input_enable(pin: &str) -> (usize, u8) {
    match pad(pin) {
        Some(p) => p.enable,
        None => corner(pin).expect("characterized pin").enable,
    }
}

/// The preamble `(byte, bit)` `offset` cells after the pad's input enable.
/// Each pad's cells run up a byte and on into the byte below: from the enable,
/// +1 weak pull-up, +2 slow slew, +3 open drain, +5 and +7 drive strength
/// (set and clear for full drive, the default), +8 and +9 bus hold. Found by
/// building every fabric pin with each of AGM Supra's pin settings.
pub fn pad_cell(pin: &str, offset: u8) -> (usize, u8) {
    let (mut byte, mut bit) = input_enable(pin);
    for _ in 0..offset {
        (byte, bit) = if bit < 7 {
            (byte, bit + 1)
        } else {
            (byte - 1, 0)
        };
    }
    (byte, bit)
}

/// `pull_up_cell`: the preamble `(byte, bit)` after the pad's input enable.
pub fn pull_up_cell(pin: &str) -> (usize, u8) {
    pad_cell(pin, 1)
}

/// `pull_ups`: pins named in `AGRV2K_Q32_PULLUP`.
pub fn pull_ups(options: &Options) -> Result<Vec<String>> {
    pins_of(options, "AGRV2K_Q32_PULLUP")
}

/// Pins named in a comma-separated pin option.
fn pins_of(options: &Options, key: &str) -> Result<Vec<String>> {
    let text = options.env_or(key, "");
    let pins: Vec<String> = text
        .split(',')
        .filter(|pin| !pin.trim().is_empty())
        .map(|pin| pin.trim().to_uppercase())
        .collect();
    for pin in &pins {
        if pad(pin).is_none() && corner(pin).is_none() {
            bail!("q32_pads: no pad cells are known for {pin} on {DEVICE} ({key})");
        }
    }
    Ok(pins)
}

const USB_PLL: [(&str, &[(usize, u8)]); 4] = [
    ("enable", &[(129, 0)]),
    (
        "high",
        &[
            (143, 1),
            (143, 0),
            (144, 7),
            (144, 6),
            (144, 5),
            (144, 4),
            (144, 3),
            (144, 2),
        ],
    ),
    (
        "low",
        &[
            (142, 2),
            (142, 1),
            (142, 0),
            (143, 7),
            (143, 6),
            (143, 5),
            (143, 4),
            (143, 3),
        ],
    ),
    ("trim", &[(143, 2)]),
];
const USB_CELLS: [(usize, u8); 4] = [(64306, 0x80), (64421, 0x40), (67330, 0x10), (68489, 0x04)];
const USB_PADS: [(usize, u8); 4] = [(34, 4), (32, 0), (34, 3), (33, 3)];

fn put(image: &mut [u8], byte: usize, mask: u8, value: bool) {
    if value {
        image[byte] |= mask;
    } else {
        image[byte] &= !mask;
    }
}

/// `usb_clock`: the 60 MHz USB clock when `AGRV2K_Q32_USB_DIVIDER` gives VCO / 60 MHz.
pub fn usb_clock(image: &mut [u8], options: &Options) -> Result<()> {
    let text = options.env_or("AGRV2K_Q32_USB_DIVIDER", "").trim();
    if text.is_empty() {
        return Ok(());
    }
    let divider = py::int(text)?;
    if !(2..=127).contains(&divider) {
        bail!("q32_pads: USB clock divider {divider} is out of range");
    }
    let high = (divider >> 1) - 1;
    let low = divider - high - 2;
    let fields = [1, high, low, i64::from(high != low)];
    for ((_, cells), value) in USB_PLL.iter().zip(fields) {
        for (index, &(byte, bit)) in cells.iter().enumerate() {
            put(image, byte, 1 << bit, (value >> index) & 1 != 0);
        }
    }
    for (byte, mask) in USB_CELLS {
        image[byte] |= mask;
    }
    for (byte, bit) in USB_PADS {
        image[byte] |= 1 << bit;
    }
    Ok(())
}

/// `pll_from_oscillator`: the RC oscillator as PLL input when `AGRV2K_Q32_PLL_OSC` gives its
/// calibration.
pub fn pll_from_oscillator(image: &mut [u8], options: &Options) -> Result<()> {
    let text = options.env_or("AGRV2K_Q32_PLL_OSC", "").trim();
    if text.is_empty() {
        return Ok(());
    }
    let calibration = py::int(text)?;
    if !(0..=127).contains(&calibration) {
        bail!("q32_pads: oscillator calibration {calibration} is out of range");
    }
    let word = (calibration << 7) | (1 << 14);
    for bit in 5..15 {
        put(
            image,
            60 + bit as usize / 8,
            0x80 >> (bit % 8),
            (word >> bit) & 1 != 0,
        );
    }
    image[125] |= 0x80;
    Ok(())
}

/// Park the user-pad muxes on the shared die before selecting any active pins.
pub(crate) fn park_user_muxes(image: &mut [u8], by_feature: &FeatureMap) {
    for ((x, y), banks) in NEUTRAL_PARK {
        for (bank, sels) in *banks {
            for select in (6..42).step_by(7) {
                let feature = format!("CFG_IOMUX{bank}[{select}]");
                if let Some((byte, mask)) = by_feature.get(*x, *y, &feature) {
                    put(image, byte, mask, sels.contains(&select));
                }
            }
        }
    }
}

/// `apply`: rewrite the pad state of a finished image; returns the pad roles.
pub fn apply(
    image: &mut [u8],
    document: &Value,
    by_feature: &FeatureMap,
    options: &Options,
) -> Result<IndexMap<String, &'static str>> {
    let roles = pad_roles(document)?;
    let feeders = pad_feeders(document)?;

    let write = |image: &mut [u8], x: i32, y: i32, feature: &str, value: bool| -> Result<()> {
        let Some((byte, mask)) = by_feature.get(x, y, feature) else {
            bail!("q32_pads: no cell for {feature} at ({x},{y})");
        };
        put(image, byte, mask, value);
        Ok(())
    };

    park_user_muxes(image, by_feature);
    for (pin, p) in PADS {
        let role = roles.get(*pin).copied();
        let driven = matches!(role, Some("out" | "tri" | "io"));
        let (cx, cy) = p.cfg;
        let parked: &[i32] = if role == Some("in") {
            &[2, 3]
        } else if driven {
            &[0, 1, 2, 3]
        } else {
            &[]
        };
        for &k in parked {
            write(image, cx, cy, &park(p.slots, p.z, k), false)?;
        }
        for (k, used, what) in [
            (0, driven, "data"),
            (1, matches!(role, Some("tri" | "io")), "output enable"),
        ] {
            let mut chosen: Option<(i32, i32)> = None;
            if used {
                if let Some(&feeder) = feeders.get(&(p.x, p.y, p.z + p.slots * k)) {
                    let choice = feeder.div_euclid(if p.slots == 6 { 6 } else { 4 });
                    chosen = Some((choice & 3, 4 + (choice >> 2)));
                } else if k == 1 || role == Some("out") {
                    let mut routed: Vec<i32> = feeders
                        .keys()
                        .filter(|key| (key.0, key.1) == (p.x, p.y))
                        .map(|key| key.2)
                        .collect();
                    routed.sort();
                    bail!(
                        "q32_pads: {pin} has no pad-tile RMUX for its {what} in the route (IOMUX{:02}; \
                         routed pad muxes of the tile: [{}])",
                        p.z + p.slots * k,
                        routed
                            .iter()
                            .map(i32::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                } else {
                    write(image, cx, cy, &park(p.slots, p.z, 0), true)?;
                }
            }
            for (bit, feature) in selects(p.slots, p.z, k).iter().enumerate() {
                let set = chosen.is_some_and(|(a, b)| a == bit as i32 || b == bit as i32);
                write(image, cx, cy, feature, set)?;
            }
        }
    }

    for (pin, pad) in CORNER_PADS {
        let role = roles.get(*pin).copied();
        let driven = matches!(role, Some("out" | "tri" | "io"));
        let parked: &[usize] = if driven {
            &[]
        } else if role == Some("in") {
            &[0, 1]
        } else {
            &[0, 1, 2, 3]
        };
        for (k, &(byte, mask)) in pad.park.iter().enumerate() {
            put(image, byte, mask, parked.contains(&k));
        }
        let (x, y, z) = pad.site;
        if driven && feeders.get(&(x, y, z)) != Some(&pad.feeder) {
            bail!("q32_pads: {pin} is not fed by its characterized RMUX");
        }
        for &(byte, mask) in pad.select.iter().chain(pad.feed) {
            put(image, byte, mask, driven);
        }
        let enabled = matches!(role, Some("tri" | "io"));
        if enabled && feeders.get(&(x, y, z + 4)) != Some(&pad.oe_feeder) {
            bail!("q32_pads: {pin} output enable is not on its characterized RMUX");
        }
        for &(byte, mask) in pad.oe_select.iter().chain(pad.oe_feed) {
            put(image, byte, mask, enabled);
        }
    }

    let pips = routed_pips(document);
    let mut exits: HashMap<(i32, i32), IndexSet<(String, i32)>> = HashMap::new();
    for pip in &pips {
        if let Some(m) = EXIT.captures(pip) {
            exits
                .entry((int(&m[1])?, int(&m[2])?))
                .or_default()
                .insert((m[3].to_string(), int(&m[4])?));
        }
    }
    let lane_pips: HashSet<String> = MCU_LANE_PIPS
        .iter()
        .map(|(a, b)| format!("{a}.{b}"))
        .collect();
    for pip in &pips {
        if let Some(m) = LANE_EXIT.captures(pip)
            && lane_pips.contains(*pip)
        {
            let feature = format!("CFG_INPUTMUX[{}]", int(&m[4])?);
            write(
                image,
                int(&m[2])?,
                int(&m[3])?,
                &feature,
                int(&m[1])? % 2 != 0,
            )?;
        }
        if let Some(m) = ANALOG_EXIT.captures(pip)
            && let Some((_, select)) = ANALOG_OUTPUT_SELECTS
                .iter()
                .find(|(wire, _)| *wire == &m[1])
        {
            let feature = format!("CFG_INPUTMUX[{}]", int(&m[4])?);
            write(image, int(&m[2])?, int(&m[3])?, &feature, *select != 0)?;
        }
    }
    for ((x, y), bank) in BOUNDARY_IDLE {
        let empty = IndexSet::new();
        let used = exits.get(&(*x, *y)).unwrap_or(&empty);
        let linked = LINKED_IDLE
            .iter()
            .find(|(tile, _)| *tile == (*x, *y))
            .is_some_and(|(_, tiles)| {
                tiles
                    .iter()
                    .any(|tile| exits.get(tile).is_some_and(|e| !e.is_empty()))
            });
        let any_used = bank
            .iter()
            .any(|(family, mux, _)| used.contains(&(family.to_string(), *mux)));
        if linked || any_used {
            for (family, mux, idle) in *bank {
                if !used.contains(&(family.to_string(), *mux)) {
                    write(image, *x, *y, &format!("{family}{mux}[{idle}]"), true)?;
                }
            }
        }
    }

    image[..NEUTRAL_PAD_CELLS.len()].copy_from_slice(NEUTRAL_PAD_CELLS);
    for (pin, role) in &roles {
        if matches!(*role, "in" | "io") {
            let (byte, bit) = input_enable(pin);
            image[byte] |= 1 << bit;
        }
    }
    for pin in pull_ups(options)? {
        let (byte, bit) = pull_up_cell(&pin);
        image[byte] |= 1 << bit;
    }
    for (key, set, clear) in [
        ("AGRV2K_Q32_SLOW_SLEW", &[2u8][..], &[][..]),
        ("AGRV2K_Q32_OPEN_DRAIN", &[3], &[]),
        ("AGRV2K_Q32_LOW_DRIVE", &[7], &[5]),
        ("AGRV2K_Q32_BUS_HOLD", &[8, 9], &[]),
    ] {
        for pin in pins_of(options, key)? {
            for &offset in set {
                let (byte, bit) = pad_cell(&pin, offset);
                image[byte] |= 1 << bit;
            }
            for &offset in clear {
                let (byte, bit) = pad_cell(&pin, offset);
                image[byte] &= !(1 << bit);
            }
        }
    }
    usb_clock(image, options)?;
    pll_from_oscillator(image, options)?;
    Ok(roles)
}
