//! The netlist inspections and edits `cli.py` performs between synthesis
//! and nextpnr: top presentation, async-clear and BRAM surfaces, direct-D
//! admission, `--pin`, the GPIO4 request corridor and the placer choice.

#[cfg(not(feature = "ordered"))]
use super::ShiftRemove as _;
use super::pyjson::{self, conn, is_int, py_str};
use super::qin::{REPLICATION_EXEMPT_WIDTH, bram_width_code, narrow_write_spec};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};

/// `cli._present_top_module`: rename the synthesized top to
/// `modules['top']`. Returns the original name when a module was presented
/// (or `"top"` when already so named); `Some(name) != "top"` means the
/// document was rewritten (`indent=2`).
pub fn present_top_module(design: &mut Value, requested: Option<&str>) -> Option<String> {
    let modules = design
        .get_mut("modules")?
        .as_object_mut()
        .filter(|m| !m.is_empty())?;
    if modules.get("top").is_some_and(Value::is_object) {
        return Some("top".into());
    }
    let name = match requested
        .filter(|r| !r.is_empty() && modules.get(*r).is_some_and(Value::is_object))
    {
        Some(r) => r.to_string(),
        None => {
            let marked: Vec<&String> = modules
                .iter()
                .filter(|(_, m)| m.is_object() && pyjson::is_marked_top(m))
                .map(|(k, _)| k)
                .collect();
            if marked.len() == 1 {
                marked[0].clone()
            } else if modules.len() == 1 {
                modules.keys().next().unwrap().clone()
            } else {
                return None;
            }
        }
    };
    let mut module = modules.shift_remove(&name).unwrap();
    if !module.get("attributes").is_some_and(Value::is_object) {
        module["attributes"] = json!({});
    }
    module["attributes"]
        .as_object_mut()
        .unwrap()
        .entry("top")
        .or_insert_with(|| json!("00000000000000000000000000000001"));
    let mut presented = Map::new();
    presented.insert("top".into(), module);
    presented.extend(std::mem::take(modules));
    *modules = presented;
    Some(name)
}

/// `cli._json_uses_async_clear`: the top has a `$_DFF_PP0_` or an
/// async-clear shared-control cell.
pub fn uses_async_clear(design: &Value) -> Result<bool> {
    let top = design
        .get("modules")
        .and_then(|m| m.get("top"))
        .ok_or_else(|| anyhow!("KeyError: 'top'"))?;
    Ok(pyjson::sub(top, "cells")
        .into_iter()
        .flat_map(|c| c.values())
        .any(|c| {
            pyjson::cell_type(c) == Some("$_DFF_PP0_")
                || c.get("attributes")
                    .and_then(|a| a.get("AGRV2K_SHARED_CONTROL_MODE"))
                    .and_then(Value::as_str)
                    == Some("ASYNC_CLEAR_POS_ZERO")
        }))
}

/// Which board-witnessed BRAM surfaces the netlist calls for
/// (`cli._bram_auto_features`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BramAuto {
    /// A read-ported BRAM in a design with an MCU boundary cell.
    pub reads: bool,
    /// A read-ported BRAM in a fabric-only design.
    pub fabric_reads: bool,
    /// A grounded `ByteEnA` lane.
    pub byteen: bool,
    /// A dynamically written x9/x4/x1 Port A.
    pub narrow_write: bool,
}

/// `cli._bram_auto_features`.
pub fn bram_auto_features(design: &Value) -> BramAuto {
    let (mut read_ported, mut mcu, mut byteen, mut narrow) = (false, false, false, false);
    for module in pyjson::sub(design, "modules")
        .into_iter()
        .flat_map(|m| m.values())
    {
        for cell in pyjson::sub(module, "cells")
            .into_iter()
            .flat_map(|c| c.values())
        {
            let t = cell.get("type").map(py_str).unwrap_or_default();
            if t.starts_with("MCU_") {
                mcu = true;
            }
            if t != "ALTA_BRAM9K" {
                continue;
            }
            if ["DataOutA", "DataOutB"]
                .iter()
                .any(|p| conn(cell, p).iter().any(is_int))
            {
                read_ported = true;
            }
            if conn(cell, "ByteEnA").iter().any(|b| b == "0") {
                byteen = true;
            }
            let width = bram_width_code(cell.get("parameters").and_then(|p| p.get("PORTA_WIDTH")));
            if narrow_write_spec(width).is_some()
                && width != REPLICATION_EXEMPT_WIDTH
                && conn(cell, "WeA").iter().any(is_int)
            {
                narrow = true;
            }
        }
    }
    BramAuto {
        reads: read_ported && mcu,
        fabric_reads: read_ported && !mcu,
        byteen,
        narrow_write: narrow,
    }
}

/// `cli._json_has_live_bram_portb`: a BRAM DataOutB bit has a consumer.
pub fn has_live_bram_portb(design: &Value) -> bool {
    for module in pyjson::sub(design, "modules")
        .into_iter()
        .flat_map(|m| m.values())
    {
        let mut refs: HashMap<i64, usize> = HashMap::new();
        for cell in pyjson::sub(module, "cells")
            .into_iter()
            .flat_map(|c| c.values())
        {
            for bits in pyjson::sub(cell, "connections")
                .into_iter()
                .flat_map(|c| c.values())
            {
                for b in bits
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                {
                    *refs.entry(b).or_insert(0) += 1;
                }
            }
        }
        for cell in pyjson::sub(module, "cells")
            .into_iter()
            .flat_map(|c| c.values())
        {
            if cell
                .get("type")
                .map(py_str)
                .unwrap_or_default()
                .to_uppercase()
                != "ALTA_BRAM9K"
            {
                continue;
            }
            if conn(cell, "DataOutB")
                .iter()
                .filter_map(Value::as_i64)
                .any(|b| refs.get(&b).copied().unwrap_or(0) > 1)
            {
                return true;
            }
        }
    }
    false
}

/// Check the flattened design before routing and again before encoding a larger package.
pub(crate) fn require_pad_free(module: &Value, device: &str) -> Result<()> {
    if let Some(port) = pyjson::sub(module, "ports").and_then(|ports| ports.keys().next()) {
        bail!(
            "{device} requires a PCF for package I/O; external port '{port}' needs a package pad"
        );
    }
    if let Some((name, _)) = pyjson::sub(module, "cells").and_then(|cells| {
        cells
            .iter()
            .find(|(_, cell)| pyjson::cell_type(cell) == Some("GENERIC_IOB"))
    }) {
        bail!("{device} requires a PCF for package I/O; '{name}' is a package I/O cell");
    }
    Ok(())
}

/// `cli._json_physical_top_module`: the one marked top, else the unique
/// largest module.
pub fn physical_top_module<'a>(design: &'a Value, label: &str) -> Result<(&'a String, &'a Value)> {
    let modules = pyjson::sub(design, "modules")
        .filter(|m| !m.is_empty())
        .ok_or_else(|| anyhow!("{label} has no modules"))?;
    let marked: Vec<(&String, &Value)> = modules
        .iter()
        .filter(|(_, m)| pyjson::is_marked_top(m))
        .collect();
    if marked.len() > 1 {
        bail!(
            "{label} marks multiple physical top modules: {}",
            marked
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    if let Some(m) = marked.first() {
        return Ok(*m);
    }
    let size = |m: &Value| pyjson::sub(m, "cells").map_or(0, Map::len);
    let largest_size = modules.values().map(size).max().unwrap();
    let largest: Vec<(&String, &Value)> = modules
        .iter()
        .filter(|(_, m)| size(m) == largest_size)
        .collect();
    if largest.len() != 1 {
        bail!(
            "{label} has no unique physical top: largest-module tie at {largest_size} cells among {}",
            largest
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    Ok(largest[0])
}

/// The output port that a clock drives directly, which no route can do.
pub fn clock_on_pin(design: &Value) -> Option<String> {
    let cells = pyjson::sub(&design["modules"]["top"], "cells")?;
    let clocks: BTreeSet<i64> = cells
        .values()
        .filter(|cell| cell["type"] == "DFF")
        .filter_map(|cell| cell["connections"]["CLK"][0].as_i64())
        .collect();
    cells
        .iter()
        .filter(|(_, cell)| cell["type"] == "GENERIC_IOB")
        .find(|(_, cell)| {
            cell["connections"]["I"][0]
                .as_i64()
                .is_some_and(|bit| clocks.contains(&bit))
        })
        .map(|(name, _)| name.rsplit('.').next().unwrap_or(name).to_string())
}

/// `cli._json_cell_placement_bel`: the one normalized `BEL`/`NEXTPNR_BEL`.
pub fn cell_placement_bel(cell: &Value, name: &str, label: &str) -> Result<Option<String>> {
    let mut placements: Vec<(String, String)> = Vec::new();
    for (raw, value) in pyjson::sub(cell, "attributes").into_iter().flatten() {
        let upper = raw.to_uppercase();
        if upper != "BEL" && upper != "NEXTPNR_BEL" {
            continue;
        }
        if *raw != upper {
            bail!(
                "{label} cell {name} placement metadata key {} must use exact casing {upper}",
                super::pcf::py_repr(raw)
            );
        }
        let Some(text) = value.as_str() else {
            bail!("{label} cell {name} placement metadata {upper} must be a string");
        };
        let normalized = text.trim().to_uppercase();
        if normalized.is_empty() {
            bail!("{label} cell {name} placement metadata {upper} is empty");
        }
        placements.push((upper, normalized));
    }
    if placements.len() > 1 {
        placements.sort();
        let values: BTreeSet<&String> = placements.iter().map(|(_, v)| v).collect();
        let detail = placements
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        if values.len() == 1 {
            bail!(
                "{label} cell {name} uses multiple identical placement metadata surfaces ({detail}); duplicates are forbidden"
            );
        }
        bail!("{label} cell {name} has conflicting placement metadata surfaces ({detail})");
    }
    Ok(placements.pop().map(|(_, v)| v))
}

fn checkpoint_bels(checkpoint: Option<&Value>) -> Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    let Some(checkpoint) = checkpoint else {
        return Ok(out);
    };
    let (_, top) = physical_top_module(checkpoint, "direct-D checkpoint JSON")?;
    for (name, cell) in pyjson::sub(top, "cells").into_iter().flatten() {
        if let Some(bel) = cell_placement_bel(cell, name, "direct-D checkpoint JSON")? {
            out.insert(name.clone(), bel);
        }
    }
    Ok(out)
}

fn resolve_explicit_bel(
    name: &str,
    source: Option<String>,
    checkpoint: &HashMap<String, String>,
) -> Result<Option<String>> {
    match (source, checkpoint.get(name)) {
        (Some(s), Some(c)) if s == *c => bail!(
            "direct-D cell {name} uses multiple identical source/checkpoint placement metadata surfaces ({s}); duplicates are forbidden"
        ),
        (Some(s), Some(c)) => bail!(
            "direct-D cell {name} has conflicting source/checkpoint placement metadata (source={s}, checkpoint={c})"
        ),
        (Some(s), None) => Ok(Some(s)),
        (None, c) => Ok(c.cloned()),
    }
}

fn is_tagged(cell: &Value) -> bool {
    let value = cell
        .get("attributes")
        .and_then(|a| a.get("agrv2k_direct_d_feedback"));
    let text = value.map(py_str).unwrap_or_else(|| "None".into());
    matches!(text.trim(), "1" | "00000000000000000000000000000001")
}

fn is_native(attrs: &Value) -> bool {
    attrs.get("AGRV2K_NATIVE_DIRECT_D_POOL").is_some()
        || attrs.get("AGRV2K_NATIVE_DIRECT_D_COUNT").is_some()
}

/// `cli._direct_d_source_shape_error`.
fn direct_d_source_shape_error(module: &Value, cell_name: &str, cell: &Value) -> Option<String> {
    let references = |bit: &Value| -> Vec<(String, String)> {
        let mut found = Vec::new();
        for (user, c) in pyjson::sub(module, "cells").into_iter().flatten() {
            for (port, bits) in pyjson::sub(c, "connections").into_iter().flatten() {
                for (i, v) in bits.as_array().into_iter().flatten().enumerate() {
                    if v == bit {
                        found.push((
                            user.clone(),
                            if port == "I" {
                                format!("I[{i}]")
                            } else {
                                port.clone()
                            },
                        ));
                    }
                }
            }
        }
        for (pname, port) in pyjson::sub(module, "ports").into_iter().flatten() {
            for (i, v) in port
                .get("bits")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                if v == bit {
                    let dir = port
                        .get("direction")
                        .map(py_str)
                        .unwrap_or_else(|| "unknown".into());
                    found.push((format!("$port:{pname}"), format!("{dir}[{i}]")));
                }
            }
        }
        found
    };
    let (q_bit, dff_name) = match pyjson::cell_type(cell) {
        Some("LUT") => {
            let lut_q = conn(cell, "Q");
            if lut_q.len() != 1 {
                return Some("tagged LUT requires one Q output".into());
            }
            let dffs: Vec<(&String, &Value)> = pyjson::sub(module, "cells")
                .into_iter()
                .flatten()
                .filter(|(_, c)| pyjson::cell_type(c) == Some("DFF") && conn(c, "D") == lut_q)
                .collect();
            if dffs.len() != 1 {
                return Some("tagged LUT requires one attached DFF".into());
            }
            let q = conn(dffs[0].1, "Q");
            if q.len() != 1 {
                return Some("attached DFF requires one Q output".into());
            }
            (q[0].clone(), dffs[0].0.clone())
        }
        Some("GENERIC_SLICE") => {
            let q = conn(cell, "Q");
            if q.len() != 1 {
                return Some("tagged slice requires one Q output".into());
            }
            (q[0].clone(), cell_name.to_string())
        }
        _ => return None,
    };
    let inputs = conn(cell, "I");
    if inputs.len() <= 3 || inputs[3] != q_bit {
        return Some("registered Q is not on the tagged cell's I[3]".into());
    }
    let mut found = references(&q_bit);
    found.sort();
    let mut expected = vec![
        (dff_name, "Q".to_string()),
        (cell_name.to_string(), "I[3]".to_string()),
    ];
    expected.sort();
    (found != expected).then(|| "registered Q must be local-only on the tagged cell's I[3]".into())
}

/// The direct-D experiment selectors `cli._json_admits_direct_d` reads.
#[derive(Clone, Debug, Default)]
pub struct DirectDEnv {
    /// `AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT`.
    pub x15y8_s12: bool,
    /// `AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT`.
    pub x14y11_s8: bool,
    /// `AGRV2K_DIRECT_D_EXTRA_SITES` (`;`-separated).
    pub extra_sites: String,
}

const NATIVE_POOL: [&str; 4] = [
    "X14Y11_SLICE4",
    "X14Y11_SLICE5",
    "X14Y11_SLICE6",
    "X14Y11_SLICE7",
];

/// `cli._json_admits_direct_d`: true when tagged own-Q direct-D cells form
/// an admitted composition, false when there are none; refuses otherwise.
pub fn admits_direct_d(
    design: &Value,
    env: &DirectDEnv,
    checkpoint: Option<&Value>,
) -> Result<bool> {
    const LABEL: &str = "direct-D source JSON";
    let (_, top) = physical_top_module(design, LABEL)?;
    let mut tagged: Vec<(String, Option<String>, Option<String>, Value)> = Vec::new();
    let mut shape_errors = Vec::new();
    for (name, cell) in pyjson::sub(top, "cells").into_iter().flatten() {
        let bel = cell_placement_bel(cell, name, LABEL)?;
        if is_tagged(cell) {
            tagged.push((
                name.clone(),
                pyjson::cell_type(cell).map(str::to_string),
                bel,
                cell.get("attributes").cloned().unwrap_or(json!({})),
            ));
            if let Some(e) = direct_d_source_shape_error(top, name, cell) {
                shape_errors.push(format!("{name}={e}"));
            }
        }
    }
    if tagged.is_empty() {
        return Ok(false);
    }
    let mut qualified: BTreeSet<String> = NATIVE_POOL.iter().map(|s| s.to_string()).collect();
    if env.x15y8_s12 {
        qualified.insert("X15Y8_SLICE12".into());
    }
    if env.x14y11_s8 {
        qualified.insert("X14Y11_SLICE8".into());
    }
    qualified.extend(
        env.extra_sites
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    );
    let ck = checkpoint_bels(checkpoint)?;
    let mut resolved = Vec::new();
    for (name, t, bel, attrs) in tagged {
        let bel = if is_native(&attrs) {
            bel
        } else {
            resolve_explicit_bel(&name, bel, &ck)?
        };
        resolved.push((name, t, bel, attrs));
    }
    let tagged = resolved;
    let type_text = |t: &Option<String>| t.clone().unwrap_or_else(|| "None".into());
    let wrong_type: Vec<String> = tagged
        .iter()
        .filter(|(_, t, _, _)| !matches!(t.as_deref(), Some("LUT" | "GENERIC_SLICE")))
        .map(|(n, t, _, _)| format!("{n}={}", type_text(t)))
        .collect();
    let native: Vec<&(String, Option<String>, Option<String>, Value)> =
        tagged.iter().filter(|t| is_native(&t.3)).collect();
    if !native.is_empty() {
        let mut errors = Vec::new();
        let mut expected: BTreeSet<i64> = BTreeSet::new();
        for (name, _, bel, attrs) in &native {
            if attrs
                .get("AGRV2K_NATIVE_DIRECT_D_POOL")
                .and_then(Value::as_str)
                != Some("X14Y11_SLICE4_7_V1")
            {
                errors.push(format!("{name}=unknown-pool"));
            }
            let count = attrs
                .get("AGRV2K_NATIVE_DIRECT_D_COUNT")
                .map(py_str)
                .unwrap_or_default();
            match count.as_str() {
                "1" | "2" | "3" => {
                    expected.insert(count.parse().unwrap());
                }
                _ => errors.push(format!("{name}=bad-count")),
            }
            if attrs.get("agrv2k_direct_d_origin").and_then(Value::as_str)
                != Some("qin-pack-inferred-own-q")
            {
                errors.push(format!("{name}=bad-origin"));
            }
            if bel.is_some() {
                errors.push(format!("{name}=fixed-native"));
            }
        }
        let fixed: Vec<String> = tagged
            .iter()
            .filter(|t| !is_native(&t.3))
            .filter_map(|t| t.2.clone())
            .collect();
        let missing_fixed: Vec<String> = tagged
            .iter()
            .filter(|t| !is_native(&t.3) && t.2.is_none())
            .map(|t| t.0.clone())
            .collect();
        let unique: BTreeSet<&String> = fixed.iter().collect();
        let n = tagged.len() as i64;
        let exp_ok = expected.len() == 1 && expected.contains(&n);
        if wrong_type.is_empty()
            && shape_errors.is_empty()
            && errors.is_empty()
            && exp_ok
            && (1..=3).contains(&n)
            && missing_fixed.is_empty()
            && unique.len() == fixed.len()
            && fixed.iter().all(|b| NATIVE_POOL.contains(&b.as_str()))
        {
            return Ok(true);
        }
        let mut detail = errors;
        if !exp_ok {
            let declared = if expected.is_empty() {
                "missing".to_string()
            } else {
                expected
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            detail.push(format!("declared={declared} actual={n}"));
        }
        if !missing_fixed.is_empty() {
            detail.push(format!("unbound-explicit={}", missing_fixed.join(",")));
        }
        let outside: Vec<&String> = fixed
            .iter()
            .filter(|b| !NATIVE_POOL.contains(&b.as_str()))
            .collect();
        if !outside.is_empty() {
            detail.push(format!(
                "outside-pool={}",
                outside
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if unique.len() != fixed.len() {
            let dups: BTreeSet<&String> = fixed
                .iter()
                .filter(|b| fixed.iter().filter(|x| x == b).count() > 1)
                .collect();
            detail.push(format!(
                "duplicate={}",
                dups.into_iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if !wrong_type.is_empty() {
            detail.push(format!("wrong-cell-type={}", wrong_type.join(",")));
        }
        if !shape_errors.is_empty() {
            detail.push(format!("wrong-shape={}", shape_errors.join(",")));
        }
        let detail = if detail.is_empty() {
            "not admitted".to_string()
        } else {
            detail.join("; ")
        };
        bail!(
            "design requests a malformed native direct-D composition ({detail}); only exact one-, two-, and \
             three-cell allocations over X14Y11_SLICE4..7 are qualified"
        );
    }
    let bels: Vec<String> = tagged.iter().filter_map(|t| t.2.clone()).collect();
    let unique: BTreeSet<&String> = bels.iter().collect();
    if wrong_type.is_empty()
        && shape_errors.is_empty()
        && bels.len() == tagged.len()
        && unique.len() == bels.len()
        && bels.iter().all(|b| qualified.contains(b))
    {
        return Ok(true);
    }
    let missing: Vec<&String> = tagged
        .iter()
        .filter(|t| t.2.is_none())
        .map(|t| &t.0)
        .collect();
    let outside: Vec<String> = tagged
        .iter()
        .filter_map(|t| {
            t.2.as_ref()
                .filter(|b| !qualified.contains(*b))
                .map(|b| format!("{}={b}", t.0))
        })
        .collect();
    let dups: BTreeSet<&String> = bels
        .iter()
        .filter(|b| bels.iter().filter(|x| x == b).count() > 1)
        .collect();
    let mut detail = Vec::new();
    let cap = |items: Vec<String>, n: usize| -> String {
        let more = if items.len() > n { "..." } else { "" };
        format!(
            "{}{more}",
            items.into_iter().take(n).collect::<Vec<_>>().join(",")
        )
    };
    if !missing.is_empty() {
        detail.push(format!(
            "unbound={}",
            cap(missing.into_iter().cloned().collect(), 8)
        ));
    }
    if !outside.is_empty() {
        detail.push(format!("outside-pool={}", cap(outside, 4)));
    }
    if !dups.is_empty() {
        detail.push(format!(
            "duplicate={}",
            dups.into_iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if !wrong_type.is_empty() {
        detail.push(format!("wrong-cell-type={}", wrong_type.join(",")));
    }
    if !shape_errors.is_empty() {
        detail.push(format!("wrong-shape={}", shape_errors.join(",")));
    }
    let detail = if detail.is_empty() {
        "not admitted".to_string()
    } else {
        detail.join("; ")
    };
    bail!(
        "design requires {} own-Q direct-D cell(s), but generic direct-D placement is outside the qualified \
         release envelope ({detail}). Use an exact qualified profile or constrain every cell to a distinct one of \
         X14Y11_SLICE4..7",
        tagged.len()
    )
}

/// `cli._json_direct_d_bels`: the emission site envelope after admission.
pub fn direct_d_bels(design: &Value, checkpoint: Option<&Value>) -> Result<Vec<String>> {
    const LABEL: &str = "direct-D source JSON";
    let ck = checkpoint_bels(checkpoint)?;
    let (_, top) = physical_top_module(design, LABEL)?;
    let mut found = BTreeSet::new();
    let mut native = false;
    for (name, cell) in pyjson::sub(top, "cells").into_iter().flatten() {
        let source = cell_placement_bel(cell, name, LABEL)?;
        if !is_tagged(cell) {
            continue;
        }
        if cell.get("attributes").is_some_and(is_native) {
            native = true;
            continue;
        }
        let bel = resolve_explicit_bel(name, source, &ck)?
            .ok_or_else(|| anyhow!("direct-D cell {name} has no admitted BEL"))?;
        found.insert(bel);
    }
    if native {
        return Ok(NATIVE_POOL.iter().map(|s| s.to_string()).collect());
    }
    Ok(found.into_iter().collect())
}

/// `cli._uarch_prefers_heap`: MCU-boundary or dense (>16 fabric cells)
/// designs try HeAP placement first.
pub fn uarch_prefers_heap(design: &Value) -> bool {
    let types: Vec<String> = pyjson::sub(design, "modules")
        .into_iter()
        .flat_map(|m| m.values())
        .flat_map(|m| pyjson::sub(m, "cells").into_iter().flat_map(|c| c.values()))
        .map(|c| {
            c.get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let boundary = types.iter().any(|t| {
        t == "MCU_DIN"
            || t == "MCU_DOUT"
            || t.starts_with("MCU_AHB_")
            || t.starts_with("MCU_SLAVE_AHB_")
    });
    let dense = types
        .iter()
        .filter(|t| ["LUT", "DFF", "GENERIC_SLICE", "AG32_FA"].contains(&t.as_str()))
        .count()
        > 16;
    boundary || dense
}

/// `cli._pin_uarch_single_slice` (`--pin`): place the design's one user
/// LUT/slice on `bel`. Returns the cell name; the document is rewritten.
pub fn pin_uarch_single_slice(design: &mut Value, bel: &str) -> Result<String> {
    let ok = bel
        .strip_prefix('X')
        .and_then(|r| r.split_once('Y'))
        .and_then(|(x, r)| r.split_once("_SLICE").map(|(y, z)| (x, y, z)))
        .is_some_and(|(x, y, z)| {
            [x, y, z]
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        });
    if !ok {
        bail!("--pin must be X<n>Y<n>_SLICE<n>, got {bel}");
    }
    let mut candidates = Vec::new();
    for (m, module) in pyjson::sub(design, "modules").into_iter().flatten() {
        for (name, cell) in pyjson::sub(module, "cells").into_iter().flatten() {
            if matches!(pyjson::cell_type(cell), Some("LUT" | "GENERIC_SLICE"))
                && !name.contains("PACKER_GND")
            {
                candidates.push((m.clone(), name.clone()));
            }
        }
    }
    if candidates.len() != 1 {
        bail!(
            "--pin requires exactly one non-ground LUT/slice before uarch packing; found {}",
            candidates.len()
        );
    }
    let (m, name) = candidates.pop().unwrap();
    let cell = pyjson::cells_mut(design, &m)?.get_mut(&name).unwrap();
    let attrs = pyjson::setdefault_obj(cell, "attributes")?;
    if let Some(prior) = attrs.get("BEL").filter(|p| pyjson_truthy(p))
        && prior != bel
    {
        bail!(
            "--pin {bel} conflicts with existing {name} placement {}",
            py_str(prior)
        );
    }
    attrs.insert("BEL".into(), json!(bel));
    Ok(name)
}

fn pyjson_truthy(v: &Value) -> bool {
    !matches!(v, Value::Null | Value::Bool(false)) && v != "" && v != &json!(0)
}

/// Whether the design uses the GPIO4 request corridor (an
/// `MCU_GPIO4_OUT_DATA1` cell, or the name in any source file).
pub fn uses_gpio4_request(design: &Value, sources: &[std::path::PathBuf]) -> bool {
    let in_netlist = pyjson::sub(design, "modules")
        .into_iter()
        .flat_map(|m| m.values())
        .flat_map(|m| pyjson::sub(m, "cells").into_iter().flat_map(|c| c.values()))
        .any(|c| pyjson::cell_type(c) == Some("MCU_GPIO4_OUT_DATA1"));
    in_netlist
        || sources.iter().any(|p| {
            std::fs::read(p)
                .is_ok_and(|b| String::from_utf8_lossy(&b).contains("MCU_GPIO4_OUT_DATA1"))
        })
}
