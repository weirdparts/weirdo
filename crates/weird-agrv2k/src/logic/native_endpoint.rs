//! Strict routed-netlist protocol for native fixed-I/O endpoint placement (`native_endpoint.py`)
//! and the qualified endpoint BEL tables it checks against (`physical_io.qualified_*_endpoint_bels`).

use super::pyval::{
    as_int, attrs, cell_type, connections, list, list_of, obj, params, py_str, repr_opt, repr_str,
};
use crate::data::Data;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

const MODE_TOKENS: [&str; 5] = ["NONE", "IOB_OUTPUT", "IOB_INPUT", "UNKNOWN", "MALFORMED"];
static SLICE_BEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X\d+Y\d+_SLICE\d+$").unwrap());
static BINARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[01]+$").unwrap());

/// Additional package-specific endpoint BELs. Q32 supplies both directions,
/// as do the fixed L64 and L100 pad routes.
#[derive(Clone, Debug, Default)]
pub struct Q32EndpointBels {
    pub output: Vec<String>,
    pub input: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeEndpointRequirement {
    pub mode: String,
    pub fixed_endpoints: Vec<String>,
}

fn reject(cell_name: &str, mode: &str, reason: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "native endpoint: cell {} mode {} is malformed: {}",
        repr_str(cell_name),
        mode,
        reason
    )
}

/// `_bits(cell, port)`: integer (and bool) list elements.
fn bits(cell: &Value, port: &str) -> Vec<i64> {
    match connections(cell).get(port) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|b| match b {
                Value::Bool(v) => Some(*v as i64),
                other => as_int(other),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn int_of(value: Option<&Value>) -> Option<i128> {
    match value? {
        Value::Bool(b) => Some(*b as i128),
        Value::Number(n) => n.as_i64().map(i128::from),
        Value::String(s) => {
            if BINARY.is_match(s) {
                super::pyval::int_base(s, 2)
            } else {
                super::pyval::int_base(s, 0)
            }
        }
        _ => None,
    }
}

fn parameter_int(cell: &Value, name: &str) -> Option<i128> {
    int_of(params(cell).get(name))
}

fn attribute_int(cell: &Value, name: &str) -> Option<i128> {
    int_of(attrs(cell).get(name))
}

struct Live {
    named: HashSet<i64>,
    occurrences: HashMap<i64, usize>,
}

impl Live {
    fn new(module: &Value) -> Live {
        let ints = |v: &[Value]| -> Vec<i64> { v.iter().filter_map(as_int).collect() };
        let mut named = HashSet::new();
        for net in obj(module, "netnames").values() {
            named.extend(ints(list(net, "bits")));
        }
        for port in obj(module, "ports").values() {
            named.extend(ints(list(port, "bits")));
        }
        let mut occurrences = HashMap::new();
        for other in obj(module, "cells").values() {
            for port in connections(other).keys() {
                for bit in bits(other, port) {
                    *occurrences.entry(bit).or_insert(0) += 1;
                }
            }
        }
        Live { named, occurrences }
    }

    fn bits(&self, cell: &Value, port: &str) -> Vec<i64> {
        bits(cell, port)
            .into_iter()
            .filter(|b| self.named.contains(b) || self.occurrences.get(b).copied().unwrap_or(0) > 1)
            .collect()
    }
}

fn validate_pad_input_identity(
    module: &Value,
    live: &Live,
    cell_name: &str,
    cell: &Value,
    input_endpoints: &[String],
    mode: &str,
) -> Result<()> {
    if attribute_int(cell, "AGRV2K_PAD_INPUT_IDENTITY") != Some(1) {
        return Err(reject(
            cell_name,
            mode,
            "pad identity marker is not numeric 1",
        ));
    }
    if parameter_int(cell, "INIT") != Some(0xAAAA) {
        return Err(reject(
            cell_name,
            mode,
            "pad identity requires exact INIT=0xAAAA",
        ));
    }
    if parameter_int(cell, "K") != Some(4) {
        return Err(reject(cell_name, mode, "pad identity requires exact K=4"));
    }
    if parameter_int(cell, "FF_USED") != Some(0) {
        return Err(reject(
            cell_name,
            mode,
            "pad identity requires explicit FF_USED=0",
        ));
    }
    let conns = connections(cell);
    let directions = obj(cell, "port_directions");
    let direction = |port: &str| directions.get(port).and_then(Value::as_str);
    let inputs = conns.get("I");
    let live_inputs: HashSet<i64> = live.bits(cell, "I").into_iter().collect();
    let in_live = |v: &Value| as_int(v).is_some_and(|b| live_inputs.contains(&b));
    let inputs_ok = match inputs {
        Some(Value::Array(items)) => {
            items.len() == 4 && in_live(&items[0]) && !items[1..].iter().any(in_live)
        }
        None => false,
        Some(_) => false,
    };
    if direction("I") != Some("input") || !inputs_ok {
        return Err(reject(
            cell_name,
            mode,
            "pad identity requires only I[0] live and I[1:3] disconnected",
        ));
    }
    let outputs = list_of(conns.get("F"));
    let live_outputs = live.bits(cell, "F");
    let outputs_ok = matches!(conns.get("F"), Some(Value::Array(_)) | None)
        && outputs.len() == 1
        && live_outputs.len() == 1
        && Some(live_outputs[0]) == as_int(&outputs[0]);
    if direction("F") != Some("output") || !outputs_ok {
        return Err(reject(
            cell_name,
            mode,
            "pad identity requires one live F output",
        ));
    }
    if !live.bits(cell, "Q").is_empty()
        || (directions.contains_key("Q") && direction("Q") != Some("output"))
    {
        return Err(reject(
            cell_name,
            mode,
            "pad identity requires Q disconnected",
        ));
    }
    if ["CIN", "COUT"]
        .iter()
        .any(|p| conns.contains_key(*p) || directions.contains_key(*p))
    {
        return Err(reject(
            cell_name,
            mode,
            "pad identity cannot carry dedicated carry ports",
        ));
    }
    for port in conns.keys() {
        if port != "I" && port != "F" && !live.bits(cell, port).is_empty() {
            return Err(reject(
                cell_name,
                mode,
                &format!(
                    "pad identity has an unexpected live port {}",
                    repr_str(port)
                ),
            ));
        }
    }
    if input_endpoints.len() != 1 {
        return Err(reject(
            cell_name,
            mode,
            "pad identity requires exactly one fixed GENERIC_IOB.O endpoint",
        ));
    }
    let endpoint = obj(module, "cells")
        .get(&input_endpoints[0])
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let input0 = list_of(inputs)[0].clone();
    let endpoint_bits = bits(&endpoint, "O");
    if !(endpoint_bits.len() == 1 && as_int(&input0) == Some(endpoint_bits[0])) {
        return Err(reject(
            cell_name,
            mode,
            "pad identity fixed GENERIC_IOB.O endpoint must drive I[0]",
        ));
    }
    let output0 = as_int(&outputs[0]);
    let mut consumers = 0;
    for (other_name, other) in obj(module, "cells") {
        if other_name == cell_name {
            continue;
        }
        for port in connections(other).keys() {
            if !output0.is_some_and(|o| bits(other, port).contains(&o)) {
                continue;
            }
            if cell_type(other) != Some("GENERIC_SLICE")
                || obj(other, "port_directions")
                    .get(port)
                    .and_then(Value::as_str)
                    != Some("input")
            {
                return Err(reject(
                    cell_name,
                    mode,
                    "pad identity F may drive only ordinary fabric consumers",
                ));
            }
            consumers += 1;
        }
    }
    if consumers == 0 {
        return Err(reject(
            cell_name,
            mode,
            "pad identity F requires at least one ordinary fabric consumer",
        ));
    }
    let attrs = attrs(cell);
    for attribute in [
        "agrv2k_pad_sync_stage",
        "agrv2k_pad_sync_group",
        "agrv2k_direct_d_feedback",
        "AGRV2K_ROUTE_THROUGH",
        "AGRV2K_IO_PINPACKED",
        "AGRV2K_BRAM_PINPACKED",
        "AGRV2K_MCU_PINPACKED",
        "NEXTPNR_CLUSTER",
    ] {
        if attrs.contains_key(attribute) {
            return Err(reject(
                cell_name,
                mode,
                &format!(
                    "pad identity cannot carry special attribute {}",
                    repr_str(attribute)
                ),
            ));
        }
    }
    if attrs.contains_key("AGRV2K_REGISTER_INPUT_MODE")
        && attrs
            .get("AGRV2K_REGISTER_INPUT_MODE")
            .and_then(Value::as_str)
            != Some("NONE")
    {
        return Err(reject(
            cell_name,
            mode,
            "pad identity requires AGRV2K_REGISTER_INPUT_MODE=NONE",
        ));
    }
    Ok(())
}

fn expected_direction(port: &str) -> Option<&'static str> {
    match port {
        "I" | "CLK" | "CIN" => Some("input"),
        "F" | "Q" | "COUT" => Some("output"),
        _ => None,
    }
}

fn endpoint_shapes(
    module: &Value,
    driver_name: &str,
    driver: &Value,
    output_bels: &HashSet<String>,
    input_bels: &HashSet<String>,
    mode: &str,
) -> Result<(Vec<String>, Vec<String>)> {
    let driver_bel = attrs(driver).get("NEXTPNR_BEL");
    if !SLICE_BEL.is_match(&driver_bel.map(py_str).unwrap_or_else(|| "None".into())) {
        return Err(reject(
            driver_name,
            mode,
            &format!(
                "requires a valid placed slice NEXTPNR_BEL, got {}",
                repr_opt(driver_bel)
            ),
        ));
    }
    let Some(directions) = driver.get("port_directions").and_then(Value::as_object) else {
        return Err(reject(
            driver_name,
            mode,
            "requires a port_directions object matching known GENERIC_SLICE semantics",
        ));
    };
    let mut output_bits = HashSet::new();
    let mut input_bits = HashSet::new();
    for port in connections(driver).keys() {
        let port_bits = bits(driver, port);
        if port_bits.is_empty() {
            continue;
        }
        let Some(expected) = expected_direction(port) else {
            return Err(reject(
                driver_name,
                mode,
                &format!("connected unknown GENERIC_SLICE port {}", repr_str(port)),
            ));
        };
        let declared = directions.get(port);
        if declared.and_then(Value::as_str) != Some(expected) {
            return Err(reject(
                driver_name,
                mode,
                &format!(
                    "connected GENERIC_SLICE port {} requires direction {}, got {}",
                    port,
                    expected,
                    repr_opt(declared)
                ),
            ));
        }
        if expected == "output" {
            output_bits.extend(port_bits);
        } else {
            input_bits.extend(port_bits);
        }
    }
    if mode == "IOB_OUTPUT" && output_bits.is_empty() {
        return Err(reject(
            driver_name,
            mode,
            "requires at least one connected output port",
        ));
    }
    if mode == "IOB_INPUT" && input_bits.is_empty() {
        return Err(reject(
            driver_name,
            mode,
            "requires at least one connected input port",
        ));
    }
    let input_endpoint_bits: HashSet<i64> = input_bits.difference(&output_bits).copied().collect();
    let mut output_endpoints = BTreeSet::new();
    let mut input_endpoints = BTreeSet::new();
    for (other_name, other) in obj(module, "cells") {
        if other_name == driver_name {
            continue;
        }
        let other_dirs = obj(other, "port_directions");
        let mut output_overlaps: Vec<&String> = Vec::new();
        let mut input_overlaps: Vec<&String> = Vec::new();
        let is_iob = cell_type(other) == Some("GENERIC_IOB");
        for port in connections(other).keys() {
            let port_bits = bits(other, port);
            if port_bits.iter().any(|b| output_bits.contains(b)) {
                output_overlaps.push(port);
            }
            if port_bits.iter().any(|b| input_endpoint_bits.contains(b)) {
                if is_iob
                    && (port == "I" || port == "EN")
                    && other_dirs.get(port).and_then(Value::as_str) == Some("input")
                {
                    continue;
                }
                input_overlaps.push(port);
            }
        }
        let other_bel_value = attrs(other).get("NEXTPNR_BEL");
        let other_bel = other_bel_value.and_then(Value::as_str);
        let in_output_bels = other_bel.is_some_and(|b| output_bels.contains(b));
        let in_input_bels = other_bel.is_some_and(|b| input_bels.contains(b));
        if !output_overlaps.is_empty() && (is_iob || in_output_bels) {
            if !is_iob {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "endpoint-shaped cell {} has type {}, not GENERIC_IOB",
                        repr_str(other_name),
                        repr_opt(other.get("type"))
                    ),
                ));
            }
            if output_overlaps.len() != 1 || !matches!(output_overlaps[0].as_str(), "I" | "EN") {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} has a malformed mixed output endpoint claim on port(s) {}",
                        repr_str(other_name),
                        output_overlaps
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
            let driven = output_overlaps[0].as_str();
            if other_dirs.get(driven).and_then(Value::as_str) != Some("input") {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} port {} is not declared input",
                        repr_str(other_name),
                        driven
                    ),
                ));
            }
            if bits(other, driven).len() != 1 {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} port {} is not one connected net bit",
                        repr_str(other_name),
                        driven
                    ),
                ));
            }
            if !in_output_bels {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} has malformed or unqualified fixed output NEXTPNR_BEL {}",
                        repr_str(other_name),
                        repr_opt(other_bel_value)
                    ),
                ));
            }
            output_endpoints.insert(other_name.clone());
        }
        if !input_overlaps.is_empty() && (is_iob || in_input_bels) {
            if !is_iob {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "input-endpoint-shaped cell {} has type {}, not GENERIC_IOB",
                        repr_str(other_name),
                        repr_opt(other.get("type"))
                    ),
                ));
            }
            if input_overlaps.len() != 1 || input_overlaps[0] != "O" {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} has a malformed mixed input endpoint claim on port(s) {}",
                        repr_str(other_name),
                        input_overlaps
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
            }
            if other_dirs.get("O").and_then(Value::as_str) != Some("output") {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} port O is not declared output",
                        repr_str(other_name)
                    ),
                ));
            }
            if bits(other, "O").len() != 1 {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} port O is not one connected net bit",
                        repr_str(other_name)
                    ),
                ));
            }
            if !in_input_bels {
                return Err(reject(
                    driver_name,
                    mode,
                    &format!(
                        "GENERIC_IOB {} has malformed or unqualified fixed input NEXTPNR_BEL {}",
                        repr_str(other_name),
                        repr_opt(other_bel_value)
                    ),
                ));
            }
            input_endpoints.insert(other_name.clone());
        }
    }
    Ok((
        output_endpoints.into_iter().collect(),
        input_endpoints.into_iter().collect(),
    ))
}

/// `physical_io._qualified_generic_io_bels`.
fn qualified_generic_io_bels(data: &Data) -> Result<HashSet<String>> {
    let path = data.chipdb_path("rrg_edges_full.csv");
    if !path.is_file() {
        bail!(
            "physical_io: required generic-I/O graph is missing: {}",
            path.display()
        );
    }
    let table = data.table(&path)?;
    let mut inputs: BTreeSet<((String, String), String)> = BTreeSet::new();
    let mut outputs: BTreeSet<((String, String), String)> = BTreeSet::new();
    let malformed = || {
        anyhow::anyhow!(
            "physical_io: malformed generic-I/O graph row in {}",
            path.display()
        )
    };
    for row in table.rows() {
        let src_res = row.get("src_res").ok_or_else(malformed)?;
        if src_res.starts_with("InputMUX") {
            let x = row.get("src_x").ok_or_else(malformed)?;
            let y = row.get("src_y").ok_or_else(malformed)?;
            inputs.insert(((x.into(), y.into()), src_res.into()));
        }
        let dst_res = row.get("dst_res").ok_or_else(malformed)?;
        if dst_res.starts_with("IOMUX") {
            let x = row.get("dst_x").ok_or_else(malformed)?;
            let y = row.get("dst_y").ok_or_else(malformed)?;
            outputs.insert(((x.into(), y.into()), dst_res.into()));
        }
    }
    let inputs: Vec<_> = inputs.into_iter().collect();
    let count = inputs.len().min(outputs.len());
    Ok((0..count)
        .map(|z| format!("X{}Y{}_IO{}", inputs[z].0.0, inputs[z].0.1, z))
        .collect())
}

/// `physical_io.qualified_output_endpoint_bels`.
pub fn qualified_output_endpoint_bels(
    data: &Data,
    q32: Option<&Q32EndpointBels>,
) -> Result<HashSet<String>> {
    let mut bels = qualified_generic_io_bels(data)?;
    for (filename, kind) in [
        ("pad_output_qualified_L48.csv", "OPAD"),
        ("physical_iob_L48.csv", "IOB"),
        ("physical_oepad_L48.csv", "OEPAD"),
    ] {
        let path = data.chipdb_path(filename);
        if !path.is_file() {
            bail!(
                "physical_io: required qualified-output table is missing: {}",
                path.display()
            );
        }
        let table = data.table(&path)?;
        let malformed = || {
            anyhow::anyhow!(
                "physical_io: malformed qualified-output row in {}",
                path.display()
            )
        };
        for row in table.rows() {
            let x = if table.has_column("x") {
                row.get("x")
            } else {
                row.get("pad_x")
            }
            .ok_or_else(malformed)?;
            let y = if table.has_column("y") {
                row.get("y")
            } else {
                row.get("pad_y")
            }
            .ok_or_else(malformed)?;
            let z = row.get("z").ok_or_else(malformed)?;
            bels.insert(format!("X{x}Y{y}_{kind}{z}"));
        }
    }
    if let Some(q32) = q32 {
        bels.extend(q32.output.iter().cloned());
    }
    Ok(bels)
}

/// `physical_io.qualified_input_endpoint_bels`.
pub fn qualified_input_endpoint_bels(
    data: &Data,
    q32: Option<&Q32EndpointBels>,
) -> Result<HashSet<String>> {
    let mut bels = qualified_generic_io_bels(data)?;
    let path = data.chipdb_path("physical_iob_L48.csv");
    if !path.is_file() {
        bail!(
            "physical_io: required qualified-input table is missing: {}",
            path.display()
        );
    }
    let table = data.table(&path)?;
    for row in table.rows() {
        let malformed = || {
            anyhow::anyhow!(
                "physical_io: malformed qualified-input row in {}",
                path.display()
            )
        };
        let (x, y, z) = (
            row.get("x").ok_or_else(malformed)?,
            row.get("y").ok_or_else(malformed)?,
            row.get("z").ok_or_else(malformed)?,
        );
        bels.insert(format!("X{x}Y{y}_IOB{z}"));
    }
    for filename in ["bondmap_L48.csv", "pad_input_L48.csv"] {
        if !data.chipdb_path(filename).is_file() {
            bail!("physical_io: required characterized-input table is missing: {filename}");
        }
    }
    let bond_table = data.chipdb_table("bondmap_L48.csv")?;
    let mut bonds = HashMap::new();
    for row in bond_table.rows() {
        let pin = row.get("pin").unwrap_or("");
        if pin.is_empty() {
            bail!("physical_io: malformed L48 bond pin");
        }
        if bonds.insert(pin.to_string(), row).is_some() {
            bail!("physical_io: duplicate L48 bond pin {pin}");
        }
    }
    let inputs = data.chipdb_table("pad_input_L48.csv")?;
    for row in inputs.rows() {
        let pin = row.get("verified_pin").unwrap_or("");
        if pin.is_empty() {
            bail!("physical_io: malformed characterized input pin");
        }
        if pin == "PIN_HSE" {
            continue;
        }
        let checked = (|| -> Option<(i64, i64, i64)> {
            let x = crate::py::int(row.get("pad_x")?).ok()?;
            let y = crate::py::int(row.get("pad_y")?).ok()?;
            let bond = bonds.get(pin)?;
            let z = crate::py::int(bond.get("z")?).ok()?;
            let bx = crate::py::int(bond.get("x")?).ok()?;
            let by = crate::py::int(bond.get("y")?).ok()?;
            let edge = bond.get("edge")?;
            let valid = (x, y) == (bx, by)
                && (0..4).contains(&z)
                && ((edge == "TOP" && y == 13) || (edge == "LEFT" && (x, y) == (0, 4)));
            valid.then_some((x, y, z))
        })();
        let Some((x, y, z)) = checked else {
            bail!("physical_io: characterized input disagrees with L48 bond map: {pin}");
        };
        bels.insert(format!("X{x}Y{y}_IPAD{z}"));
    }
    if let Some(q32) = q32 {
        bels.extend(q32.input.iter().cloned());
    }
    Ok(bels)
}

/// `validate_module_native_endpoints(module, chipdb_root)`.
pub fn validate_module_native_endpoints(
    module: &Value,
    data: &Data,
    q32: Option<&Q32EndpointBels>,
) -> Result<IndexMap<String, NativeEndpointRequirement>> {
    let typed: Vec<(&String, &Value)> = obj(module, "cells")
        .iter()
        .filter(|(_, cell)| attrs(cell).contains_key("AGRV2K_NATIVE_ENDPOINT_MODE"))
        .collect();
    let mut requirements = IndexMap::new();
    if typed.is_empty() {
        return Ok(requirements);
    }
    let output_bels = qualified_output_endpoint_bels(data, q32)?;
    let input_bels = qualified_input_endpoint_bels(data, q32)?;
    let live = Live::new(module);
    for (cell_name, cell) in typed {
        let attrs = attrs(cell);
        let mode = py_str(&attrs["AGRV2K_NATIVE_ENDPOINT_MODE"]);
        if !MODE_TOKENS.contains(&mode.as_str()) {
            return Err(reject(
                cell_name,
                "UNKNOWN",
                &format!("unknown protocol token {}", repr_str(&mode)),
            ));
        }
        if mode == "UNKNOWN" || mode == "MALFORMED" {
            return Err(reject(
                cell_name,
                &mode,
                "explicit fail-closed protocol state",
            ));
        }
        if cell_type(cell) != Some("GENERIC_SLICE") {
            return Err(reject(
                cell_name,
                &mode,
                "attribute requires a GENERIC_SLICE cell",
            ));
        }
        let (outputs, inputs) =
            endpoint_shapes(module, cell_name, cell, &output_bels, &input_bels, &mode)?;
        let endpoints = match mode.as_str() {
            "NONE" => {
                if !outputs.is_empty() || !inputs.is_empty() {
                    return Err(reject(
                        cell_name,
                        &mode,
                        "inactive attribute disagrees with a fixed GENERIC_IOB endpoint shape",
                    ));
                }
                Vec::new()
            }
            "IOB_OUTPUT" => {
                if outputs.is_empty() {
                    return Err(reject(
                        cell_name,
                        &mode,
                        "requires one or more genuine fixed GENERIC_IOB.I endpoints",
                    ));
                }
                outputs
            }
            _ => {
                if inputs.is_empty() {
                    return Err(reject(
                        cell_name,
                        &mode,
                        "requires one or more genuine fixed GENERIC_IOB.O endpoints",
                    ));
                }
                if !outputs.is_empty() {
                    return Err(reject(
                        cell_name,
                        &mode,
                        "cannot also claim a GENERIC_IOB.I output endpoint",
                    ));
                }
                if parameter_int(cell, "FF_USED") != Some(0) {
                    return Err(reject(cell_name, &mode, "requires explicit FF_USED=0"));
                }
                if attrs.contains_key("agrv2k_pad_sync_stage")
                    || attrs.contains_key("agrv2k_pad_sync_group")
                {
                    return Err(reject(cell_name, &mode, "cannot claim a synchronizer root"));
                }
                if attrs.contains_key("AGRV2K_PAD_INPUT_IDENTITY") {
                    validate_pad_input_identity(module, &live, cell_name, cell, &inputs, &mode)?;
                }
                inputs
            }
        };
        requirements.insert(
            cell_name.clone(),
            NativeEndpointRequirement {
                mode,
                fixed_endpoints: endpoints,
            },
        );
    }
    Ok(requirements)
}
