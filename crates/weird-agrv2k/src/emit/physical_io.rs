//! `features/physical_io.py` `add_architecture`: GENERIC_IOB bels, physical
//! pad bels and ring-pad output bels.

use super::{Arch, wire_name};
use crate::csv::Table;
use crate::io::parse_wire;
use crate::py;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use std::collections::{BTreeSet, HashMap};

/// `((x, y), resource)` with the coordinates as the rrg_edges_full.csv text.
pub type IoSite = ((String, String), String);

/// What physical I/O puts in `shared`.
#[derive(Default)]
pub struct IoShared {
    /// `shared["io_input_connections"]`: `(x, y) -> {InputMUX resources}`.
    pub input_connections: IndexMap<(String, String), BTreeSet<String>>,
    /// `shared["io_output_connections"]`: `(x, y) -> {IOMUX resources}`.
    pub output_connections: IndexMap<(String, String), BTreeSet<String>>,
    /// `shared["io_inputs"]`: sorted `((x, y), resource)` of InputMUX sources.
    pub inputs: Vec<IoSite>,
    /// `shared["io_outputs"]`: sorted `((x, y), resource)` of IOMUX sinks.
    pub outputs: Vec<IoSite>,
}

fn int(text: &str) -> Result<i64> {
    py::int(text)
}

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    let root = a.data.chipdb.clone();
    let mut input_connections: IndexMap<(String, String), BTreeSet<String>> = IndexMap::new();
    let mut output_connections: IndexMap<(String, String), BTreeSet<String>> = IndexMap::new();
    {
        let table = Table::read(&root.join("rrg_edges_full.csv"))?;
        for row in table.rows() {
            let src_res = row.req("src_res")?;
            if src_res.starts_with("InputMUX") {
                input_connections
                    .entry((row.req("src_x")?.to_string(), row.req("src_y")?.to_string()))
                    .or_default()
                    .insert(src_res.to_string());
            }
            let dst_res = row.req("dst_res")?;
            if dst_res.starts_with("IOMUX") {
                output_connections
                    .entry((row.req("dst_x")?.to_string(), row.req("dst_y")?.to_string()))
                    .or_default()
                    .insert(dst_res.to_string());
            }
        }
    }
    let flatten = |m: &IndexMap<(String, String), BTreeSet<String>>| {
        let mut v: Vec<IoSite> = m
            .iter()
            .flat_map(|(k, rs)| rs.iter().map(move |r| (k.clone(), r.clone())))
            .collect();
        v.sort();
        v
    };
    let inputs = flatten(&input_connections);
    let outputs = flatten(&output_connections);

    let mut generic_count = 0;
    for z in 0..inputs.len().min(outputs.len()) {
        let ((ix, iy), ires) = &inputs[z];
        let ((ox, oy), ores) = &outputs[z];
        let bel = format!("X{ix}Y{iy}_IO{z}");
        a.rec
            .add_bel(&bel, "GENERIC_IOB", int(ix)?, int(iy)?, z as i64);
        a.rec.add_bel_output(&bel, "O", wire_name(ix, iy, ires));
        a.rec.add_bel_input(&bel, "I", wire_name(ox, oy, ores));
        generic_count += 1;
    }
    a.print(format!(
        "AGRV2K arch: added {generic_count} fully-capable GENERIC_IOB bels ({} in-conn, {} out-conn)",
        inputs.len(),
        outputs.len()
    ));

    if a.opts.env_set("AGRV2K_PHYSICAL_IO") {
        physical_pads(a, &root)?;
    }

    if a.opts.env_set("AGRV2K_LEDPADS") {
        let mut pad_count = 0;
        let top = super::device::top_outputs(&a.dev.name);
        for pad in top.values() {
            let bel = format!("X{}Y13_OPAD{}", pad.x, pad.z);
            let wire = format!("X{}Y13_IOMUX{:02}", pad.x, pad.z);
            anyhow::ensure!(a.wires.contains(&wire), "missing output wire {wire}");
            a.rec.add_bel(
                &bel,
                "GENERIC_IOB",
                pad.x.into(),
                13,
                100 + i64::from(pad.z),
            );
            a.rec.add_bel_input(&bel, "I", wire);
            pad_count += 1;
        }
        let mut ring = if a.opts.env_set("AGRV2K_RING_OUTPUTS") {
            super::device::ring_outputs(&a.dev.name)
        } else {
            IndexMap::new()
        };
        let table = Table::read(&root.join("io_pads.csv"))?;
        for row in table.rows() {
            let (x, y, z) = (row.req("x")?, row.req("y")?, int(row.req("iomux")?)?);
            if !top.is_empty() && y == "13" {
                continue;
            }
            let wire = wire_name(x, y, &format!("IOMUX{z:02}"));
            if !a.wires.contains(&wire) {
                continue;
            }
            let bel = format!("X{x}Y{y}_OPAD{z}");
            let site = (int(x)?, int(y)?, z);
            ring.retain(|_, pad| (i64::from(pad.x), i64::from(pad.y), i64::from(pad.z)) != site);
            a.rec
                .add_bel(&bel, "GENERIC_IOB", int(x)?, int(y)?, 100 + z);
            a.rec.add_bel_input(&bel, "I", wire);
            pad_count += 1;
        }
        for &pad in ring.values() {
            let bel = super::device::PackageOutput::Ring(pad).bel();
            let [_, _, wire] = pad.wires();
            anyhow::ensure!(a.wires.contains(&wire), "missing output wire {wire}");
            a.rec.add_bel(
                &bel,
                "GENERIC_IOB",
                pad.x.into(),
                pad.y.into(),
                100 + i64::from(pad.z),
            );
            a.rec.add_bel_input(&bel, "I", wire);
            pad_count += 1;
        }
        if a.dev.name == "AGRV2KQ32" {
            for (bel, x, y, z) in crate::q32::pads::new_output_bels() {
                let wire = wire_name(x, y, &format!("IOMUX{z:02}"));
                if !a.wires.contains(&wire) {
                    continue;
                }
                a.rec
                    .add_bel(&bel, "GENERIC_IOB", x.into(), y.into(), 100 + i64::from(z));
                a.rec.add_bel_input(&bel, "I", wire);
                pad_count += 1;
            }
            for e in crate::q32::pads::enabled_bels() {
                if ![&e.input, &e.data, &e.enable]
                    .iter()
                    .all(|w| a.wires.contains(*w))
                {
                    bail!("q32_pads: {} needs a wire the graph lacks", e.bel);
                }
                let base = if e.kind == "IOB" { 300 } else { 400 };
                a.rec.add_bel(
                    &e.bel,
                    "GENERIC_IOB",
                    e.x.into(),
                    e.y.into(),
                    base + i64::from(e.z),
                );
                if e.kind == "IOB" {
                    a.rec.add_bel_output(&e.bel, "O", &e.input);
                }
                a.rec.add_bel_input(&e.bel, "I", &e.data);
                a.rec.add_bel_input(&e.bel, "EN", &e.enable);
                pad_count += 1;
            }
        }
        a.print(format!(
            "AGRV2K arch: added {pad_count} ring-pad OUTPUT bels (IOMUX pad wires) + CLKIN"
        ));
    }

    if let Some(((cx, cy), cres)) = inputs.first() {
        a.rec.add_bel("CLKIN", "GENERIC_IOB", 1, 4, 220);
        a.rec.add_bel_output("CLKIN", "O", wire_name(cx, cy, cres));
    }

    a.io = IoShared {
        input_connections,
        output_connections,
        inputs,
        outputs,
    };
    Ok(generic_count)
}

/// The `AGRV2K_PHYSICAL_IO` block.
fn physical_pads(a: &mut Arch, root: &std::path::Path) -> Result<()> {
    let default_top_inputmux = |z: i64| match z {
        0 => Some(1),
        1 => Some(2),
        2 => Some(4),
        3 => Some(7),
        _ => None,
    };
    let path = root.join("pad_input_L48.csv");
    if !path.exists() {
        bail!("physical_io requires chipdb/pad_input_L48.csv");
    }
    let mut verified_inputmux: HashMap<(i64, i64, i64), i64> = HashMap::new();
    {
        let table = Table::read(&path)?;
        for row in table.rows() {
            let Some(pad) = row.get("verified_pin").and_then(|p| a.dev.bond_map.get(p)) else {
                continue;
            };
            if (pad.0, pad.1) == (int(row.req("pad_x")?)?, int(row.req("pad_y")?)?) {
                verified_inputmux.insert((pad.0, pad.1, pad.2), int(row.req("inputmux")?)?);
            }
        }
    }
    let mut input_count = 0;
    let inputs = if a.opts.env_set("AGRV2K_PACKAGE_INPUTS") {
        super::inputs::package_inputs(&a.dev.name)
    } else {
        IndexMap::new()
    };
    for pad in inputs.values() {
        let bel = pad.bel();
        let [wire, _] = pad.wires();
        anyhow::ensure!(a.wires.contains(&wire), "missing package input wire {wire}");
        a.rec.add_bel(
            &bel,
            "GENERIC_IOB",
            pad.x.into(),
            pad.y.into(),
            200 + i64::from(pad.z),
        );
        a.rec.add_bel_output(&bel, "O", wire);
        input_count += 1;
    }
    if a.opts.env_set("AGRV2K_PACKAGE_ENABLES") {
        let outputs = super::device::package_outputs(&a.dev.name);
        for (pin, pad) in super::enables::package_enables(&a.dev.name) {
            let [_, _, data] = outputs[&pin].wires();
            let [_, _, enable] = pad.wires();
            anyhow::ensure!(
                a.wires.contains(&data) && a.wires.contains(&enable),
                "missing output wires for {pin}"
            );
            for input in [false, true] {
                if input && !inputs.contains_key(&pin) {
                    continue;
                }
                let bel = pad.bel(input);
                let base = if input { 300 } else { 400 };
                a.rec.add_bel(
                    &bel,
                    "GENERIC_IOB",
                    pad.x.into(),
                    pad.y.into(),
                    base + i64::from(pad.z),
                );
                if input {
                    a.rec
                        .add_bel_output(&bel, "O", inputs[&pin].wires()[0].clone());
                }
                a.rec.add_bel_input(&bel, "I", &data);
                a.rec.add_bel_input(&bel, "EN", &enable);
            }
        }
    }
    let mut pads: Vec<(String, (i64, i64, i64, String))> = a
        .dev
        .bond_map
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    pads.sort();
    for (_pin, (x, y, z, edge)) in &pads {
        let Some(default) = default_top_inputmux(*z) else {
            continue;
        };
        if !inputs.is_empty() || edge != "TOP" {
            continue;
        }
        let inputmux = verified_inputmux
            .get(&(*x, *y, *z))
            .copied()
            .unwrap_or(default);
        let wire = wire_name(x, y, &format!("InputMUX{inputmux:02}"));
        if !a.wires.contains(&wire) {
            continue;
        }
        let bel = format!("X{x}Y{y}_IPAD{z}");
        a.rec.add_bel(&bel, "GENERIC_IOB", *x, *y, 200 + z);
        a.rec.add_bel_output(&bel, "O", wire);
        input_count += 1;
    }
    a.print(format!(
        "AGRV2K arch: added {input_count} physical input pad bels"
    ));
    if a.dev.name == "AGRV2KQ32" {
        for (bel, x, y, z, resource) in crate::q32::pads::new_input_bels() {
            let wire = wire_name(x, y, &resource);
            if !a.wires.contains(&wire) {
                continue;
            }
            a.rec
                .add_bel(&bel, "GENERIC_IOB", x.into(), y.into(), 200 + i64::from(z));
            a.rec.add_bel_output(&bel, "O", wire);
        }
    }

    let l48 = a.dev.name == "AGRV2KL48";
    let mut left_input_count = 0;
    let left_path = root.join("pad_input_L48_left_corridors.csv");
    if l48 && !left_path.exists() {
        bail!("physical_io requires chipdb/pad_input_L48_left_corridors.csv for AGRV2KL48");
    }
    if l48 {
        let table = Table::read(&left_path)?;
        let mut by_link: IndexMap<i64, Vec<crate::csv::Row>> = IndexMap::new();
        for row in table.rows() {
            let Some(link) = row.get("link").and_then(|l| py::int(l).ok()) else {
                bail!(
                    "bad left-edge input corridor link: {:?}",
                    row.values().collect::<Vec<_>>()
                );
            };
            by_link.entry(link).or_default().push(row);
        }
        let keys: BTreeSet<i64> = by_link.keys().copied().collect();
        if keys != (0..4).collect() {
            bail!("left-edge input corridors must describe exactly links 0..3");
        }
        let target_re = Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap();
        for link in 0..4i64 {
            let rows = &by_link[&link];
            let has_table =
                |r: &crate::csv::Row| r.get("cell_table").is_some_and(|v| !v.is_empty());
            let fixed: Vec<_> = rows.iter().filter(|r| !has_table(r)).collect();
            let configurable: Vec<_> = rows.iter().filter(|r| has_table(r)).collect();
            if fixed.len() != 1 || configurable.len() != 1 {
                bail!("left-edge input link {link} needs one fixed and one configurable row");
            }
            let (row, config) = (fixed[0], configurable[0]);
            let ident = |r: &crate::csv::Row| -> Result<(String, String, String)> {
                Ok((
                    r.req("pin")?.to_string(),
                    r.req("target_bel")?.to_string(),
                    r.req("target_pin")?.to_string(),
                ))
            };
            if ident(row)? != ident(config)? {
                bail!("left-edge input link {link} rows disagree on pin/target identity");
            }
            let pin = row.req("pin")?;
            let pad = a.dev.pin_to_pad(pin).cloned();
            let source = parse_wire(row.req("src_wire")?);
            let boundary = parse_wire(row.req("dst_wire")?);
            let config_source = parse_wire(config.req("src_wire")?);
            let config_destination = parse_wire(config.req("dst_wire")?);
            let target = target_re.captures(row.req("target_bel")?);
            let target_pin = py::int(row.req("target_pin")?).unwrap_or(-1);
            let (
                Some(pad),
                Some(source),
                Some(boundary),
                Some(config_source),
                Some(config_destination),
                Some(target),
            ) = (
                pad,
                source,
                boundary,
                config_source,
                config_destination,
                target,
            )
            else {
                bail!("bad left-edge input corridor identity for {pin}");
            };
            let (x, y, z, edge) = pad;
            let t = |i: usize| target[i].parse::<i64>().unwrap_or(-1);
            let (tx, ty, tz) = (t(1), t(2), t(3));
            let w =
                |w: &crate::io::Wire| (i64::from(w.0), i64::from(w.1), w.2.clone(), i64::from(w.3));
            if edge != "LEFT"
                || z != link
                || (x, y) != (0, 4)
                || w(&source) != (0, 4, "InputMUX".to_string(), 2 * link)
                || boundary != config_source
                || w(&config_destination) != (tx, ty, "IMUX".to_string(), 4 * tz + target_pin)
                || (tx, ty) != (1, 4)
                || !(0..4).contains(&target_pin)
            {
                bail!("left-edge input corridor for {pin} disagrees with the L48 bond map");
            }
            let wire = row.req("src_wire")?.to_string();
            if !a.wires.contains(&wire) {
                bail!("left-edge input corridor source wire {wire} is absent");
            }
            let bel = format!("X{x}Y{y}_IPAD{z}");
            a.rec.add_bel(&bel, "GENERIC_IOB", x, y, 200 + z);
            a.rec.add_bel_output(&bel, "O", wire);
            left_input_count += 1;
        }
    }
    a.print(format!(
        "AGRV2K arch: added {left_input_count} physical L48 left-edge INPUT pad bels"
    ));

    let mut bidirectional_count = 0;
    let path = root.join("physical_iob_L48.csv");
    if l48 && !path.exists() {
        bail!("physical_io requires chipdb/physical_iob_L48.csv for AGRV2KL48");
    }
    if l48 {
        let table = Table::read(&path)?;
        for row in table.rows() {
            let (x, y, z) = (
                int(row.req("x")?)?,
                int(row.req("y")?)?,
                int(row.req("z")?)?,
            );
            let output_wire =
                wire_name(x, y, &format!("InputMUX{:02}", int(row.req("inputmux")?)?));
            let input_wire = wire_name(x, y, &format!("IOMUX{:02}", int(row.req("data_iomux")?)?));
            let enable_wire = wire_name(x, y, &format!("IOMUX{:02}", int(row.req("oe_iomux")?)?));
            if ![&output_wire, &input_wire, &enable_wire]
                .iter()
                .all(|w| a.wires.contains(*w))
            {
                continue;
            }
            let bel = format!("X{x}Y{y}_IOB{z}");
            a.rec.add_bel(&bel, "GENERIC_IOB", x, y, 300 + z);
            a.rec.add_bel_output(&bel, "O", output_wire);
            a.rec.add_bel_input(&bel, "I", input_wire);
            a.rec.add_bel_input(&bel, "EN", enable_wire);
            bidirectional_count += 1;
        }
    }
    a.print(format!(
        "AGRV2K arch: added {bidirectional_count} characterized physical L48 BIDIR pad bels"
    ));

    let mut dynamic_output_count = 0;
    let path = root.join("physical_oepad_L48.csv");
    if l48 && !path.exists() {
        bail!("physical_io requires chipdb/physical_oepad_L48.csv for AGRV2KL48");
    }
    if l48 {
        let table = Table::read(&path)?;
        for row in table.rows() {
            let (x, y, z) = (
                int(row.req("x")?)?,
                int(row.req("y")?)?,
                int(row.req("z")?)?,
            );
            let input_wire = wire_name(x, y, &format!("IOMUX{:02}", int(row.req("data_iomux")?)?));
            let enable_wire = wire_name(x, y, &format!("IOMUX{:02}", int(row.req("oe_iomux")?)?));
            if !(a.wires.contains(&input_wire) && a.wires.contains(&enable_wire)) {
                continue;
            }
            let bel = format!("X{x}Y{y}_OEPAD{z}");
            a.rec.add_bel(&bel, "GENERIC_IOB", x, y, 400 + z);
            a.rec.add_bel_input(&bel, "I", input_wire);
            a.rec.add_bel_input(&bel, "EN", enable_wire);
            dynamic_output_count += 1;
        }
    }
    a.print(format!(
        "AGRV2K arch: added {dynamic_output_count} characterized physical L48 dynamic-output pad bels"
    ));
    Ok(())
}
