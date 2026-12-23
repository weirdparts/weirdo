//! Reconstruct pad-only owners from the routed JSON before their bits are emitted.
use super::*;
use crate::agrv2k::Arch;
use crate::device::PortType;
use crate::env::Env;
use crate::id::ids;
use anyhow::ensure;

// This exact pre-marker image was measured with four additional fabric taps.
// No fresh checkpoint receives the historical fanout exception.
const OBSERVED_FANOUT_IMAGE: &str =
    "b2ac1448106262a71bba927f03e262808adf620c49aa310a06f12f1ee76f3d3c";
const FABRIC_TAPS: [(&str, &[&str]); 4] = [
    (
        "X16Y11_SLICE0",
        &[
            "X14Y11_OMUX12",
            "X15Y11_RMUX31",
            "X16Y11_RMUX41",
            "X16Y11_IMUX03",
        ],
    ),
    (
        "X14Y10_SLICE0",
        &[
            "X14Y11_OMUX15",
            "X15Y11_RMUX33",
            "X14Y11_RMUX39",
            "X14Y10_RMUX53",
            "X14Y10_IMUX03",
        ],
    ),
    (
        "X14Y10_SLICE2",
        &[
            "X14Y11_RMUX44",
            "X14Y10_RMUX75",
            "X14Y11_RMUX21",
            "X14Y10_RMUX83",
            "X14Y10_IMUX11",
        ],
    ),
    (
        "X16Y11_SLICE2",
        &[
            "X14Y11_OMUX23",
            "X14Y11_RMUX31",
            "X16Y11_RMUX47",
            "X16Y11_IMUX11",
        ],
    ),
];

/// Release-strict L48 PIP tables, with and without native shared controls.
/// The same reviewed graph identities are used by AGaMEMnon.
fn physical_graph(devdb: &str, options: &Options) -> Result<Arch> {
    let dir = Path::new(devdb);
    let rows = read_exact_csv(&dir.join("dev_special_route_meta.csv"), &["key", "value"])?;
    let meta: HashMap<_, _> = rows
        .iter()
        .map(|r| (r["key"].as_str(), r["value"].as_str()))
        .collect();
    let (count, digest) = match meta.get("shared_control_graph").copied() {
        Some("0") => (
            "319650",
            "e97cef61f713acc50a3f68f835aebf45fd93f7c225a728ba7c444bf02d06bcaa",
        ),
        Some("1") => (
            "320723",
            "331ad45b45ae29aeaedab0b0f8f1decf1a07d33f2e23f77ba6b7bfe6e4d72f34",
        ),
        _ => bail!("unknown L48 physical shared-control graph"),
    };
    ensure!(
        meta.get("graph_pip_count") == Some(&count)
            && meta.get("graph_pips_sha256") == Some(&digest)
            && crate::py::sha256_hex(&std::fs::read(dir.join("dev_pips.csv"))?) == digest,
        "L48 left outputs require the reviewed release-strict physical routing graph"
    );
    let mut arch = Arch::new([("chipdb", devdb)], Env::from_vars(options.vars().clone()))?;
    arch.load_db()?;
    arch.load_special_routes()?;
    ensure!(
        arch.ua.special_routes_enabled,
        "L48 left outputs require an enabled physical graph"
    );
    Ok(arch)
}

fn at_bel(cell: &Value, bel: &str) -> Result<bool> {
    let attrs = &cell["attributes"];
    let placed = [attrs.get("BEL"), attrs.get("NEXTPNR_BEL")];
    let present = placed
        .iter()
        .any(|v| v.and_then(Value::as_str) == Some(bel));
    if present {
        ensure!(
            placed
                .into_iter()
                .flatten()
                .all(|v| v.as_str() == Some(bel)),
            "conflicting BEL/NEXTPNR_BEL placement for {bel}"
        );
    }
    Ok(present)
}

fn occupant<'a>(
    cells: &'a Map<String, Value>,
    bel: &str,
) -> Result<Option<(&'a String, &'a Value)>> {
    let mut found = None;
    for (name, cell) in cells {
        if at_bel(cell, bel)? {
            ensure!(found.is_none(), "duplicate occupancy of {bel}");
            found = Some((name, cell));
        }
    }
    Ok(found)
}

fn scalar_bit(port: &Value) -> Option<i64> {
    let [bit] = port.as_array()?.as_slice() else {
        return None;
    };
    as_int(bit)
}

fn check_token(cell: &Value, lane: usize, digest: &str) -> bool {
    let attrs = &cell["attributes"];
    let text = py_str(attrs.get(TOKEN_LANE));
    let index = if text.bytes().all(|b| b == b'0' || b == b'1') {
        usize::from_str_radix(&text, 2).ok()
    } else {
        match text.as_str() {
            "2" => Some(2),
            "3" => Some(3),
            _ => None,
        }
    };
    index == Some(lane)
        && attrs[TOKEN_CLASS] == CLASS
        && attrs[TOKEN_VERSION] == ROUTED_VERSION
        && attrs[TOKEN_DIGEST] == digest
}

fn owner<'a>(
    cells: &'a Map<String, Value>,
    sink_name: &str,
    sink: &Value,
    source_bel: &str,
    n: usize,
    historical_tap: bool,
) -> Result<(&'a String, &'a Value, &'static str, i64)> {
    let input = &sink["connections"]["I"];
    let bit = scalar_bit(input).context("L48 pad input must have one integer signal bit")?;
    ensure!(
        sink["port_directions"]["I"] == "input",
        "wrong L48 pad input direction"
    );
    let (driver_name, driver) = occupant(cells, source_bel)?.context("missing L48 pad driver")?;
    ensure!(
        driver["type"] == "GENERIC_SLICE",
        "wrong L48 pad driver cell type"
    );
    let conns = &driver["connections"];
    let port = if scalar_bit(&conns["Q"]) == Some(bit) {
        "Q"
    } else {
        ensure!(
            (conns["Q"].is_null() || conns["Q"].as_array().is_some_and(Vec::is_empty))
                && driver["parameters"]
                    .get("FF_USED")
                    .is_none_or(|v| v.as_i64() == Some(0)
                        || v.as_str()
                            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b == b'0')))
                && scalar_bit(&conns["F"]) == Some(bit),
            "L48 lane {n} lacks its exact Q or combinational F driver"
        );
        "F"
    };
    ensure!(
        driver["port_directions"][port] == "output",
        "wrong L48 driver direction"
    );
    let mut found_tap = false;
    // Count every occurrence, even on a port with missing direction metadata.
    for (cell_name, cell) in cells {
        if let Some(connections) = cell["connections"].as_object() {
            for (name, bits) in connections {
                if bits
                    .as_array()
                    .is_some_and(|bits| bits.iter().any(|v| as_int(v) == Some(bit)))
                {
                    if historical_tap && name == "I" && at_bel(cell, FABRIC_TAPS[n].0)? {
                        ensure!(
                            !found_tap
                                && cell["type"] == "GENERIC_SLICE"
                                && cell["port_directions"][name] == "input",
                            "L48 retained tap differs on lane {n}"
                        );
                        found_tap = true;
                        continue;
                    }
                    ensure!(
                        (cell_name == driver_name && name == port)
                            || (cell_name == sink_name && name == "I"),
                        "L48 lane {n} must have one driver and one pad-only consumer"
                    );
                }
            }
        }
    }
    ensure!(
        found_tap == historical_tap,
        "L48 retained tap missing on lane {n}"
    );

    Ok((driver_name, driver, port, bit))
}

fn carrier(
    records: &[RouteRecord],
    n: usize,
    bit: i64,
    root_name: &str,
    expected: &EdgeSet,
    protected: &HashSet<&str>,
    strict: bool,
) -> Result<()> {
    let mut found = false;
    for r in records.iter().filter(|r| r.route.is_some()) {
        if r.bits.as_slice() == [bit] {
            ensure!(
                &r.edges == expected && r.roots.len() == 1 && r.roots.contains(root_name),
                "L48 lane {n} has an incomplete or non-catalog route or wrong root"
            );
            found = true;
        } else {
            ensure!(
                !r.roots.iter().any(|w| protected.contains(w.as_str()))
                    && !r
                        .edges
                        .iter()
                        .any(|(s, d)| protected.contains(s.as_str())
                            || protected.contains(d.as_str())),
                "foreign net touches L48 lane {n}"
            );
        }
    }
    ensure!(found || !strict, "L48 lane {n} has no routed carrier");
    Ok(())
}

/// An ordinary large-package route can coincide exactly with a catalogued
/// L48 path. Require the corresponding bonded OPAD and the same single
/// owner, source, root and exclusive edges. No L48 tokens or taps apply.
pub(super) fn validate_shared_output(
    lane: &Lane,
    cells: &Map<String, Value>,
    records: &[RouteRecord],
    module: &Value,
    options: &Options,
) -> Result<()> {
    let device = options.env_or("AGRV2K_DEVICE", "");
    let pcf = crate::front::package_outputs::from_options(device, options)?;
    crate::front::package_outputs::check_module(module, device, &pcf, true)?;
    let n = lane.index;
    let (name, sink) = occupant(cells, &format!("X0Y4_OPAD{n}"))?
        .or(occupant(cells, &format!("X0Y4_IOB{n}"))?)
        .or(occupant(cells, &format!("X0Y4_OEPAD{n}"))?)
        .context("missing large-package output for shared left lane")?;
    ensure!(sink["type"] == "GENERIC_IOB", "wrong shared pad cell");
    let (_, _, port, bit) = owner(cells, name, sink, FROZEN_LANES[n][1], n, false)?;
    ensure!(
        port == "Q" || n >= 2,
        "shared lane starts before its F output"
    );
    let expected = lane.edges.iter().cloned().collect();
    let protected = lane
        .edges
        .iter()
        .flat_map(|(s, d)| [s.as_str(), d.as_str()])
        .collect();
    carrier(
        records,
        n,
        bit,
        &lane.edges[0].0,
        &expected,
        &protected,
        true,
    )
}

pub(super) fn validate(
    catalog: &Catalog,
    cells: &Map<String, Value>,
    records: &[RouteRecord],
    devdb: &str,
    options: &Options,
    strict: bool,
    legacy: Option<&str>,
) -> Result<()> {
    let arch = physical_graph(devdb, options)?;
    let mut claims = HashSet::new();
    for lane in &arch.ua.special_route_lanes {
        let n = lane.index as usize;
        let Some((sink_name, sink)) = occupant(cells, &lane.sink_bel)? else {
            continue;
        };
        ensure!(
            sink["type"] == "GENERIC_IOB",
            "wrong cell on {}",
            lane.sink_bel
        );
        let input = &sink["connections"]["I"];
        if input.is_null() || input.as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        ensure!(
            lane.available,
            "L48 output lane {n} unavailable in selected graph"
        );
        let historical_tap = legacy == Some(OBSERVED_FANOUT_IMAGE);
        let (driver_name, driver, port, bit) =
            owner(cells, sink_name, sink, &lane.source_bel, n, historical_tap)?;
        if strict && legacy.is_none() {
            ensure!(
                check_token(driver, n, &catalog.digest),
                "L48 lane {n} owner token mismatch"
            );
        }
        claims.insert(driver_name);
        let bel = arch.ctx.bel_by_name_str(&lane.source_bel);
        let port_id = if port == "Q" { ids::Q } else { ids::F };
        let root = arch.ctx.dev.bel_pin_wire(bel, port_id);
        // On slots 0 and 1 the F pin starts after the first OMUX bridge.
        let first = usize::from(port == "F" && n < 2);
        ensure!(
            root == lane.wires[first]
                && arch.ctx.dev.bel_pin_type(bel, port_id) == Some(PortType::Out),
            "L48 lane {n} driver root drift"
        );
        let mut expected: EdgeSet = catalog.lanes[n].edges[first..].iter().cloned().collect();
        if historical_tap {
            for pair in FABRIC_TAPS[n].1.windows(2) {
                let name = format!("{}.{}", pair[0], pair[1]);
                ensure!(
                    arch.ctx.pip_by_name_str(&name).is_some(),
                    "L48 retained tap missing PIP {name}"
                );
                expected.insert((pair[0].to_owned(), pair[1].to_owned()));
            }
        }
        let root_name = arch.ctx.wire_name(root);
        let protected: HashSet<_> = lane.wires.iter().map(|w| arch.ctx.wire_name(*w)).collect();
        carrier(records, n, bit, root_name, &expected, &protected, strict)?;
    }
    for (name, cell) in cells {
        if [TOKEN_CLASS, TOKEN_VERSION, TOKEN_DIGEST, TOKEN_LANE]
            .iter()
            .any(|k| cell["attributes"].get(k).is_some())
        {
            ensure!(
                claims.contains(name),
                "L48 route token on a nonowner cell {name}"
            );
        }
    }
    Ok(())
}
