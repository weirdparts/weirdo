//! PIN21, PIN5 and the 10 MHz system clock can drive independent registers
//! and either port of split x18 RAMs. Lower their logical clock nets to
//! one P&R spine, retaining the physical domain of every register and port.

use super::{enable_entry, pin_entry};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, VecDeque};

pub(crate) const STYLE: &str = "agrv2k_split_clock_x18";
pub(crate) const SECOND_CELL: &str = "AG32_PIN_CLKBUF1";
pub(crate) const PIN5_PORT: &str = "agrv2k_pin5_ram_input";
pub(crate) const SYSTEM_PORT: &str = "agrv2k_system_ram_input";
pub(crate) const SYSTEM_DOMAIN: &str = "system";
const DOMAIN: &str = "agrv2k_clock_domain";

pub(crate) fn lower(doc: &mut Value, opts: &crate::Options) -> Result<BTreeSet<u8>> {
    let Some(cells) = doc["modules"]["top"]["cells"].as_object_mut() else {
        return Ok(BTreeSet::new());
    };
    let dual = opts.enabled(enable_entry::CLOCK_OPTION);
    ensure!(
        dual == cells.values().any(|c| c["type"] == SECOND_CELL),
        "PIN5 clock source mismatch"
    );
    if !dual && !cells.values().any(|c| c["attributes"].get(STYLE).is_some()) {
        return Ok(BTreeSet::new());
    }
    options(opts)?;
    let source = |ty: &str| -> Result<(String, i64)> {
        let mut matches = cells.iter().filter(|(_, c)| c["type"] == ty);
        let (name, cell) = matches
            .next()
            .with_context(|| format!("split18 missing {ty}"))?;
        ensure!(
            matches.next().is_none(),
            "split18 has multiple {ty} sources"
        );
        Ok((name.clone(), single_clock(&cell["connections"]["CLK"])?))
    };
    let (other_name, alternate) = source(if dual { SECOND_CELL } else { "MCU_BUS_CLOCK" })?;
    let (primary, pin) = source(pin_entry::CELL)?;
    let system = if dual && cells.values().any(|c| c["type"] == "MCU_BUS_CLOCK") {
        let (name, bit) = source("MCU_BUS_CLOCK")?;
        ensure!(
            bit != pin && bit != alternate,
            "split18 requires distinct sources"
        );
        Some((name, bit))
    } else {
        None
    };
    let system_bit = system.as_ref().map(|(_, bit)| *bit);
    if dual {
        let other = &cells[&other_name]["connections"]["I"];
        ensure!(
            other
                .as_array()
                .is_some_and(|v| v.len() == 1 && v[0].is_i64()),
            "invalid PIN5 clock input"
        );
        let primary_ports = &cells[&primary]["connections"];
        ensure!(
            primary_ports.get("SECOND").is_none() && bits(&primary_ports["ENA"]).next().is_none(),
            "conflicting PIN5 clock input"
        );
        let other = other.clone();
        let buffer = &mut cells[&primary];
        buffer["connections"]["SECOND"] = other;
        buffer["port_directions"]["SECOND"] = json!("input");
    }
    ensure!(alternate != pin, "split18 requires distinct sources");
    let mut alternate_inputs = BTreeSet::new();
    let mut counts = [0usize; 3];
    for cell in cells.values_mut() {
        let ty = cell["type"].as_str().context("missing cell type")?;
        let attrs = &cell["attributes"];
        ensure!(
            attrs.get(DOMAIN).is_none()
                && attrs.get(SYSTEM_PORT).is_none()
                && attrs.get(PIN5_PORT).is_none()
                && attrs.get(COUNTS).is_none(),
            "split18 rejects preassigned domains"
        );
        let ports = &cell["connections"];
        for (port, bits) in ports.as_object().context("missing ports")? {
            if bits.as_array().is_some_and(|bits| {
                bits.iter()
                    .any(|b| b == alternate || b == pin || system_bit.is_some_and(|sys| b == sys))
            }) {
                ensure!(
                    matches!(
                        (ty, port.as_str()),
                        (
                            "DFF" | "MCU_BUS_CLOCK" | SECOND_CELL | "AG32_PIN_CLKBUF0",
                            "CLK"
                        ) | ("ALTA_BRAM9K", "Clk0" | "Clk1")
                    ),
                    "split18 clock used as data at {ty}.{port}"
                );
            }
        }
        match ty {
            "DFF" => {
                let clk = single_clock(&ports["CLK"])?;
                let class = if clk == pin {
                    0
                } else if clk == alternate {
                    1
                } else if Some(clk) == system_bit {
                    2
                } else {
                    bail!("split18 foreign register clock")
                };
                counts[class] += 1;
                if class != 0 {
                    cell["attributes"][DOMAIN] = if class == 1 {
                        json!("core")
                    } else {
                        json!(SYSTEM_DOMAIN)
                    };
                    cell["connections"]["CLK"] = json!([pin]);
                }
            }
            "ALTA_BRAM9K" => {
                ensure!(
                    attrs.get(STYLE).is_some(),
                    "split18 requires a split clock on every memory"
                );
                let inputs = [single_clock(&ports["Clk0"])?, single_clock(&ports["Clk1"])?];
                ensure!(
                    inputs[0] != inputs[1],
                    "split18 expects a different source on each port"
                );
                for (port, clk) in inputs.into_iter().enumerate() {
                    if clk == pin {
                        continue;
                    }
                    let key = if clk == alternate {
                        if dual { PIN5_PORT } else { SYSTEM_PORT }
                    } else if Some(clk) == system_bit {
                        SYSTEM_PORT
                    } else {
                        bail!("split18 foreign RAM clock")
                    };
                    alternate_inputs.insert(port as u8);
                    cell["attributes"][key] = json!(port.to_string());
                    cell["connections"][format!("Clk{port}")] = json!([pin]);
                }
            }
            "LUT" | "GENERIC_IOB" | "MCU_BUS_CLOCK" | SECOND_CELL | "AG32_PIN_CLKBUF0"
            | "$scopeinfo" => {}
            _ => bail!("unsupported split18 cell {ty}"),
        }
    }
    let tag = clock_tag(counts, dual, cells, false)?;
    if !alternate_inputs.is_empty() {
        for ram in cells.values_mut().filter(|c| c["type"] == "ALTA_BRAM9K") {
            ram["attributes"][COUNTS] = tag.clone();
        }
    } else {
        ensure!(
            dual && !counts[..2].contains(&0),
            "independent pin clocks require registers on both inputs"
        );
        cells[&primary]["attributes"][COUNTS] = tag;
    }
    if let Some((name, _)) = system {
        ensure!(
            counts[2] > 0
                || cells
                    .values()
                    .any(|c| c["attributes"].get(SYSTEM_PORT).is_some()),
            "unused system clock"
        );
        cells.remove(&name);
    }
    cells.remove(&other_name);
    Ok(alternate_inputs)
}

fn single_clock(port: &Value) -> Result<i64> {
    let [bit] = port.as_array().context("missing split18 clock")?.as_slice() else {
        bail!("split18 expects a single clock bit")
    };
    bit.as_i64().context("invalid split18 clock bit")
}

const COUNTS: &str = "agrv2k_split_registers";
// Bind a mixed design to the original site/port pairs even when a port
// has only constant inputs. Keep the legacy tag for uniform designs.
fn clock_tag(
    [pin, alternate, system]: [usize; 3],
    dual: bool,
    cells: &Map<String, Value>,
    routed: bool,
) -> Result<Value> {
    let other = if dual { "pin5" } else { "system" };
    let mut tag = format!("pin={pin},{other}={alternate}");
    let key = if dual { PIN5_PORT } else { SYSTEM_PORT };
    let bel = if routed { "NEXTPNR_BEL" } else { "BEL" };
    let triple = dual
        && (system != 0
            || cells
                .values()
                .any(|c| c["attributes"].get(SYSTEM_PORT).is_some()));
    if triple {
        tag.push_str(&format!(",system={system}"));
    }
    let mut used = [pin > 0, alternate > 0, system > 0];
    let mut ports = Vec::new();
    for ram in cells.values().filter(|c| c["type"] == "ALTA_BRAM9K") {
        let attrs = &ram["attributes"];
        let site = attrs[bel].as_str().context("split18 missing RAM site")?;
        let port = if triple {
            let [read, write] = ram_domains(attrs, dual)?;
            used[read] = true;
            used[write] = true;
            format!("{read}/{write}")
        } else {
            attrs[key]
                .as_str()
                .context("split18 missing clock assignment")?
                .to_owned()
        };
        ports.push((site, port));
    }
    ensure!(
        !triple || used.into_iter().all(|present| present),
        "three-clock design requires all three sources"
    );
    if triple || ports.windows(2).any(|pair| pair[0].1 != pair[1].1) {
        ports.sort_unstable();
        for (site, port) in ports {
            tag.push_str(&format!(",{site}={port}"));
        }
    }
    Ok(json!(tag))
}

// Class 0 is PIN21. Class 1 is PIN5 when present, otherwise system.
// Class 2 is the additional system domain in a two-pin design.
fn ram_domains(attrs: &Value, dual: bool) -> Result<[usize; 2]> {
    let mut ports = [0; 2];
    for (key, class) in [(PIN5_PORT, 1), (SYSTEM_PORT, if dual { 2 } else { 1 })] {
        let Some(value) = attrs.get(key) else {
            continue;
        };
        ensure!(dual || key != PIN5_PORT, "unexpected PIN5 memory clock");
        let index = match value.as_str() {
            Some("0") => 0,
            Some("1") => 1,
            _ => bail!("invalid split18 clock assignment"),
        };
        ensure!(
            ports[index] == 0,
            "multiple sources on one split18 RAM port"
        );
        ports[index] = class;
    }
    ensure!(
        ports[0] != ports[1],
        "split18 expects a different source on each port"
    );
    Ok(ports)
}

fn options(opts: &crate::Options) -> Result<()> {
    ensure!(
        opts.enabled("AGRV2K_PIN_CLOCK0")
            && opts.integer("AGRV2K_SYSCLK")? == 10
            && opts.integer("AGRV2K_HSE")? == 8,
        "split18 requires Q32 PIN21 and the 10 MHz system clock on HSE8"
    );
    pin_entry::validate_options(opts)?;
    enable_entry::Pin5::profile(opts)?;
    Ok(())
}

fn bits(v: &Value) -> impl Iterator<Item = i64> + '_ {
    v.as_array().into_iter().flatten().filter_map(Value::as_i64)
}

/// Recover ownership independently on both sides of packing. A LUT carries
/// every domain that can reach it. Only the memory may transfer data between
/// domains. Its synchronous output belongs to the reader.
pub(crate) fn validate(
    module: &Map<String, Value>,
    opts: &crate::Options,
    routed: bool,
) -> Result<()> {
    use crate::validate::pyjson::is_one;
    let Some(cells) = module.get("cells").and_then(Value::as_object) else {
        return Ok(());
    };
    let mut marked = cells.values().filter(|c| {
        [STYLE, SYSTEM_PORT, PIN5_PORT, COUNTS]
            .iter()
            .any(|key| c["attributes"].get(*key).is_some())
    });
    let Some(owner) = marked.next() else {
        ensure!(
            !opts.enabled(enable_entry::CLOCK_OPTION),
            "missing independent PIN5 clock ownership"
        );
        if opts.enabled("AGRV2K_PIN_CLOCK0") {
            ensure!(
                cells
                    .values()
                    .all(|c| c["attributes"].get(DOMAIN).is_none()),
                "PIN21 system registers require split18"
            );
        }
        return Ok(());
    };
    options(opts)?;
    let dual = opts.enabled(enable_entry::CLOCK_OPTION);
    let attrs = &owner["attributes"];

    const ASYNC: u8 = 0b111;
    let standalone = dual && owner["type"] == pin_entry::CELL;
    if standalone {
        ensure!(
            marked.next().is_none()
                && [STYLE, PIN5_PORT, SYSTEM_PORT]
                    .iter()
                    .all(|k| attrs.get(*k).is_none()),
            "invalid standalone clock metadata"
        );
    } else {
        ensure!(
            owner["type"] == "ALTA_BRAM9K" && marked.all(|c| c["type"] == "ALTA_BRAM9K"),
            "unexpected split18 clock owner"
        );
    }
    let mut counts = [0usize; 3];
    let mut tiles = HashMap::new();
    let mut fanout: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut queue = VecDeque::new();
    let mut sinks = Vec::new();
    for (name, c) in cells {
        let a = &c["attributes"];
        let p = &c["connections"];
        let ty = c["type"].as_str().context("missing split18 cell type")?;
        let register = match ty {
            "DFF" if !routed => true,
            "GENERIC_SLICE" if routed => is_one(c["parameters"].get("FF_USED")),
            "LUT" if !routed => false,
            "ALTA_BRAM9K" | "AG32_PIN_CLKBUF0" | "GENERIC_IOB" | "$scopeinfo" => false,
            _ => bail!("unsupported split18 cell {ty}"),
        };
        let class = match a.get(DOMAIN) {
            None => 0,
            Some(tag) if register && tag == "core" => 1,
            Some(tag) if register && dual && tag == SYSTEM_DOMAIN => 2,
            _ => bail!("invalid split18 domain on {name}"),
        };
        if register {
            counts[class] += 1;
            let domain = 1u8 << class;
            if routed {
                let (tile, _) = a["NEXTPNR_BEL"]
                    .as_str()
                    .and_then(|b| b.split_once("_SLICE"))
                    .context("unplaced split18 register")?;
                ensure!(
                    tiles.insert(tile, domain).is_none_or(|prev| prev == domain),
                    "split18 mixed clock tile {tile}"
                );
            }
            queue.extend(bits(&p["Q"]).map(|b| (b, domain)));
            sinks.push((name, if routed { "I" } else { "D" }, domain));
        }
        match ty {
            "LUT" | "GENERIC_SLICE" => {
                let port = if routed { "F" } else { "Q" };
                for input in bits(&p["I"]) {
                    fanout.entry(input).or_default().extend(bits(&p[port]));
                }
            }
            "ALTA_BRAM9K" => {
                ensure!(
                    !standalone
                        && is_one(a.get(STYLE))
                        && a.get("agrv2k_common_clock_x18").is_none()
                        && a.get(COUNTS) == attrs.get(COUNTS),
                    "inconsistent split18 memory clocks at {name}"
                );
                let [read, write] = ram_domains(a, dual)?.map(|class| 1u8 << class);
                queue.extend(bits(&p["DataOutA"]).map(|b| (b, read)));
                for (port, domain) in [
                    ("AddressA", read),
                    ("AddressB", write),
                    ("DataInB", write),
                    ("WeB", write),
                ] {
                    sinks.push((name, port, domain));
                }
            }
            // PIN21 and its optional enable are dedicated routes. Treat any
            // pad reaching a synchronous data input as asynchronous.
            "GENERIC_IOB" => queue.extend(bits(&p["O"]).map(|b| (b, ASYNC))),
            _ => {}
        }
    }
    ensure!(
        attrs[COUNTS] == clock_tag(counts, dual, cells, routed)?
            && (!standalone || !counts[..2].contains(&0)),
        "split18 register ownership changed"
    );
    let mut domains = HashMap::<i64, u8>::new();
    while let Some((bit, domain)) = queue.pop_front() {
        let mask = domains.entry(bit).or_default();
        if *mask & domain == domain {
            continue;
        }
        *mask |= domain;
        if let Some(outputs) = fanout.get(&bit) {
            queue.extend(outputs.iter().map(|&b| (b, domain)));
        }
    }
    for (name, port, expected) in sinks {
        for bit in bits(&cells[name]["connections"][port]) {
            ensure!(
                domains.get(&bit).is_none_or(|d| *d == expected),
                "split18 asynchronous data crossing at {name}.{port}"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triple() -> (Value, crate::Options) {
        let opts = crate::Options::from_vars([
            ("AGRV2K_DEVICE", "AGRV2KQ32"),
            ("AGRV2K_PIN_CLOCK0", "1"),
            ("AGRV2K_PIN_CLOCK_HZ", "6000000"),
            ("AGRV2K_CLK_SEAM", "0"),
            ("AGRV2K_PIN_CLOCK1", "1"),
            ("AGRV2K_SYSCLK", "10"),
            ("AGRV2K_HSE", "8"),
        ]);
        let mut doc = json!({"modules":{"top":{"cells":{
            "a":{"type":"AG32_PIN_CLKBUF0", "connections":{"CLK":[2],"I":[12]}},
            "b":{"type":"AG32_PIN_CLKBUF1", "connections":{"CLK":[3],"I":[13]}},
            "s":{"type":"MCU_BUS_CLOCK", "connections":{"CLK":[4]}}
        }}}});
        for clk in 2..=4 {
            doc["modules"]["top"]["cells"][format!("reg{clk}")] =
                json!({"type":"DFF","connections":{"CLK":[clk],"D":["0"],"Q":[clk+20]}});
        }
        (doc, opts)
    }

    #[test]
    fn third_clock_must_be_unique_used_and_scalar() {
        let (doc, opts) = triple();
        for bad in [
            json!([]),
            json!([4, 5]),
            json!(["0"]),
            json!([2]),
            json!([3]),
        ] {
            let mut bad_source = doc.clone();
            bad_source["modules"]["top"]["cells"]["s"]["connections"]["CLK"] = bad;
            assert!(lower(&mut bad_source, &opts).is_err());
        }
        let mut unused = doc.clone();
        unused["modules"]["top"]["cells"]["reg4"]["connections"]["CLK"] = json!([2]);
        assert!(
            lower(&mut unused, &opts)
                .unwrap_err()
                .to_string()
                .contains("unused system clock")
        );
        let mut preassigned = doc.clone();
        preassigned["modules"]["top"]["cells"]["reg4"]["attributes"][DOMAIN] = json!(SYSTEM_DOMAIN);
        assert!(lower(&mut preassigned, &opts).is_err());
        let mut data = doc;
        data["modules"]["top"]["cells"]["reg2"]["connections"]["D"] = json!([4]);
        assert!(
            lower(&mut data, &opts)
                .unwrap_err()
                .to_string()
                .contains("clock used as data")
        );
    }

    #[test]
    fn three_domains_check_every_direction_through_luts() {
        let (mut doc, opts) = triple();
        lower(&mut doc, &opts).unwrap();
        let module = &doc["modules"]["top"];
        validate(module.as_object().unwrap(), &opts, false).unwrap();
        for src in 2..=4 {
            for dst in 2..=4 {
                let mut m = module.clone();
                m["cells"]["lut"] = json!({"type":"LUT","connections":{"I":[src+20],"Q":[30]}});
                m["cells"][format!("reg{dst}")]["connections"]["D"] = json!([30]);
                let check = validate(m.as_object().unwrap(), &opts, false);
                if src == dst {
                    check.unwrap();
                } else {
                    assert!(
                        check
                            .unwrap_err()
                            .to_string()
                            .contains("asynchronous data crossing")
                    );
                }
            }
        }
    }

    #[test]
    fn third_domain_cannot_alias_a_tile_or_ram_port() {
        let (mut doc, opts) = triple();
        lower(&mut doc, &opts).unwrap();
        let module = &mut doc["modules"]["top"];
        for n in 2..=4 {
            let cell = &mut module["cells"][format!("reg{n}")];
            cell["type"] = json!("GENERIC_SLICE");
            cell["parameters"]["FF_USED"] = json!(1);
            cell["attributes"]["NEXTPNR_BEL"] = json!(format!("X18Y{n}_SLICE0"));
        }
        validate(module.as_object().unwrap(), &opts, true).unwrap();
        for other in [2, 3] {
            module["cells"]["reg4"]["attributes"]["NEXTPNR_BEL"] =
                json!(format!("X18Y{other}_SLICE1"));
            assert!(
                validate(module.as_object().unwrap(), &opts, true)
                    .unwrap_err()
                    .to_string()
                    .contains("mixed clock tile")
            );
        }
        for port in ["0", "1"] {
            assert!(ram_domains(&json!({(SYSTEM_PORT):port,(PIN5_PORT):port}), true).is_err());
        }
    }

    #[test]
    fn three_clock_ram_binding_survives_lowering() {
        for (clocks, expected) in [
            ([2, 4], [0, 2]),
            ([4, 2], [2, 0]),
            ([3, 4], [1, 2]),
            ([4, 3], [2, 1]),
            ([2, 3], [0, 1]),
            ([3, 2], [1, 0]),
        ] {
            let (mut doc, opts) = triple();
            doc["modules"]["top"]["cells"]["ram"] = json!({
                "type":"ALTA_BRAM9K","attributes":{(STYLE):1,"BEL":"X13Y1_BRAM"},
                "connections":{"Clk0":[clocks[0]],"Clk1":[clocks[1]]}
            });
            lower(&mut doc, &opts).unwrap();
            let m = &mut doc["modules"]["top"];
            assert_eq!(
                ram_domains(&m["cells"]["ram"]["attributes"], true).unwrap(),
                expected
            );
            validate(m.as_object().unwrap(), &opts, false).unwrap();
            m["cells"]["ram"]["attributes"]["BEL"] = json!("X13Y2_BRAM");
            assert!(validate(m.as_object().unwrap(), &opts, false).is_err());
        }
    }
}
