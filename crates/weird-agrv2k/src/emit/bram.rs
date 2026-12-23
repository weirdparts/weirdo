//! `features/bram.py` `add_architecture`: BRAM routing pips (BramTILE <->
//! fabric boundary and the intra-BRAM crossbar), the opt-in qualified
//! four-site read paths and TMUX09 source-profile trees, and the
//! ALTA_BRAM9K bels.

use super::routing::{EdgeRow, pad_resource};
use super::{Arch, chipdb_file, wire_name};
use crate::csv::Table;
use crate::py;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

static WIRE_XY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X(-?\d+)Y(-?\d+)_").unwrap());
static CROSSBAR_DST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(IMUX|RMUX)\d+\n?$").unwrap());

const BRAM_SCALAR: [&str; 11] = [
    "WeA",
    "WeB",
    "ReA",
    "ReB",
    "Clk0",
    "Clk1",
    "ClkEn0",
    "ClkEn1",
    "AsyncReset0",
    "AddressStallA",
    "AddressStallB",
];

fn py_bool(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}

/// `(x, y)` of a wire name, as `re.match(r"X(-?\d+)Y(-?\d+)_", wire)`.
fn wire_xy(wire: &str) -> Option<(i64, i64)> {
    let c = WIRE_XY.captures(wire)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    let bram_csv = chipdb_file(a, "bram9k_edges.csv");

    let mut recovered_y4_keys: HashSet<(String, String)> = HashSet::new();
    let rec = chipdb_file(a, "bram_vendor_recovered_exits.csv");
    if rec.exists() {
        for r in Table::read(&rec)?.rows() {
            if (r.req("dst_x")?, r.req("dst_y")?) == ("13", "4") {
                recovered_y4_keys
                    .insert((r.req("dst_res")?.to_string(), r.req("src_res")?.to_string()));
            }
        }
    }
    let mut input_terminals: HashSet<String> = HashSet::new();
    let bel_csv = chipdb_file(a, "bram9k_bel.csv");
    if bel_csv.exists() {
        for r in Table::read(&bel_csv)?.rows() {
            let port = r.req("port")?;
            if port != "DataOutA" && port != "DataOutB" {
                input_terminals.insert(r.req("res")?.to_string());
            }
        }
    }

    let (mut n_bpip, mut b_skip, mut b_prune, mut b_terminal_prune) =
        (0usize, 0usize, 0usize, 0usize);
    if bram_csv.exists() {
        let trace = a
            .opts
            .env("AGRV2K_TRACE_BRAM_EDGE")
            .unwrap_or("")
            .to_string();
        let table = Table::read(&bram_csv)?;
        for r in table.rows() {
            let row = EdgeRow {
                src_res: r.req("src_res")?,
                src_x: r.req("src_x")?,
                src_y: r.req("src_y")?,
                dst_res: r.req("dst_res")?,
                dst_x: r.req("dst_x")?,
                dst_y: r.req("dst_y")?,
            };
            let tr = |a: &mut Arch, why: &str| {
                if !trace.is_empty()
                    && (row.src_res.contains(&*trace) || row.dst_res.contains(&*trace))
                {
                    a.print(format!(
                        "AGRV2K arch: bram edge trace {},{},{} -> {},{},{} : {}",
                        row.src_res, row.src_x, row.src_y, row.dst_res, row.dst_x, row.dst_y, why
                    ));
                }
            };
            if a.routing.outside_bram_corridor(&row) {
                tr(a, "pruned: outside Port-B corridor");
                b_prune += 1;
                continue;
            }
            if a.routing.is_blacklisted(&row) {
                tr(a, "pruned: blacklisted");
                b_prune += 1;
                continue;
            }
            let s = wire_name(row.src_x, row.src_y, row.src_res);
            let t = wire_name(row.dst_x, row.dst_y, row.dst_res);
            let (has_s, has_t) = (a.wires.contains(&s), a.wires.contains(&t));
            if !has_s || !has_t {
                tr(
                    a,
                    &format!(
                        "skipped: wire not in wireset ({} {})",
                        py_bool(has_s),
                        py_bool(has_t)
                    ),
                );
                b_skip += 1;
                continue;
            }
            if input_terminals.contains(row.src_res) {
                tr(a, "pruned: input-terminal transit");
                b_terminal_prune += 1;
                continue;
            }
            if recovered_y4_keys.contains(&(row.dst_res.to_string(), row.src_res.to_string()))
                && (row.dst_x, row.dst_y) != ("13", "4")
            {
                tr(a, "pruned: recovered exit is encoded at X13Y4 only");
                b_prune += 1;
                continue;
            }
            if a.routing.bram_coverage_only()
                && a.routing.has_bram_resolver()
                && r.req("dst_tile")? == "BramTILE"
                && CROSSBAR_DST.is_match(row.dst_res)
            {
                let (dx, dy) = (py::int(row.dst_x)?, py::int(row.dst_y)?);
                let (sx, sy) = (py::int(row.src_x)?, py::int(row.src_y)?);
                if !a.routing.bram_resolvable(
                    row.dst_res,
                    row.src_res,
                    dx - sx,
                    dy - sy,
                    Some((dx, dy)),
                    Some((sx, sy)),
                ) {
                    tr(a, "pruned: no exact config (bram_pip_cfg.csv)");
                    b_prune += 1;
                    continue;
                }
            }
            let dres = pad_resource(row.dst_res);
            if a.routing
                .bram_final_destination(row.dst_x, row.dst_y, &dres)
                && !a.routing.bram_final_edge(
                    (row.src_x, row.src_y, &pad_resource(row.src_res)),
                    (row.dst_x, row.dst_y, &dres),
                )
            {
                tr(a, "pruned: final-hop whitelist");
                b_prune += 1;
                continue;
            }
            let nm = format!("{s}.{t}");
            if a.seen_pips.contains(&nm) {
                tr(a, "duplicate");
                continue;
            }
            tr(a, &format!("ADDED as {nm}"));
            let pip_type = if (s == "X13Y0_BufMUX05" && t == "X13Y4_SeamMUX01")
                || (s == "X13Y4_SeamMUX01" && t == "X13Y4_TileClkMUX01")
            {
                "GCLK0_BRAM_BRANCH"
            } else {
                "ROUTE"
            };
            let delay = a.routing.wire_delay(row.src_res);
            let loc = Some((py::int(row.dst_x)?, py::int(row.dst_y)?, 0));
            a.rec.add_pip(&nm, pip_type, s, t, delay, loc);
            a.seen_pips.insert(nm);
            n_bpip += 1;
        }
        a.print(format!(
            "AGRV2K arch: added {n_bpip} BRAM routing pip(s) ({b_skip} skipped, {b_prune} pruned:no-config, {b_terminal_prune} pruned:input-terminal-transit)"
        ));
    }

    if a.opts
        .enabled(crate::validate::clock_resources::EXTERNAL_SITES)
    {
        add_external_sites(a)?;
    }

    // Qualified four-site x18 read paths (opt-in).
    let site_read_paths = chipdb_file(a, "bram_site_read_paths.csv");
    if a.opts.enabled("AGRV2K_BRAM_SITE_READ_PATHS") && site_read_paths.exists() {
        let (mut added, mut existing, mut missing) = (0usize, 0usize, 0usize);
        let table = Table::read(&site_read_paths)?;
        for row in table.rows() {
            let (source, destination) = (row.req("src_wire")?, row.req("dst_wire")?);
            if a.opts.enabled("AGRV2K_BRAM_MULTISITE")
                && [source, destination]
                    .iter()
                    .any(|w| matches!(wire_xy(w), Some((13, 1 | 2))))
            {
                continue;
            }
            // Vendor paths may cross a configured identity LUT. Such a LUT
            // must be a placed cell, not a free interconnect edge. Multi-array
            // allocation uses the real input/output pins and explicit bridges.
            if a.opts.enabled("AGRV2K_BRAM_MULTISITE")
                && [source, destination].iter().any(|w| {
                    w.split_once('_').is_some_and(|(_, r)| {
                        r.starts_with("alta_slice") || r.starts_with("BBMUXW")
                    })
                })
            {
                continue;
            }
            if a.routing.is_blacklisted_wires(source, destination) {
                continue;
            }
            let name = format!("{source}.{destination}");
            if a.seen_pips.contains(&name) {
                existing += 1;
                continue;
            }
            if !a.wires.contains(source) || !a.wires.contains(destination) {
                missing += 1;
                continue;
            }
            let Some((x, y)) = wire_xy(destination) else {
                bail!("qualified four-site BRAM path destination is malformed: {destination}");
            };
            let source_resource = source.split_once('_').map_or("", |(_, r)| r);
            let delay = a.routing.wire_delay(source_resource);
            let clock_branch = a.opts.enabled("AGRV2K_BRAM_MULTISITE")
                && crate::validate::clock_resources::bram_branch_site(
                    source,
                    destination,
                    crate::validate::clock_resources::BramSites::Pair,
                )
                .is_some();
            a.rec.add_pip(
                &name,
                if clock_branch {
                    "GCLK0_BRAM_BRANCH"
                } else {
                    "ROUTE"
                },
                source,
                destination,
                delay,
                Some((x, y, 0)),
            );
            a.seen_pips.insert(name);
            added += 1;
        }
        a.print(format!(
            "AGRV2K arch: admitted {added} exact four-site BRAM read-path pip(s) ({existing} already present, {missing} missing endpoint)"
        ));
    }

    // Exact TMUX09 source-build profile trees (opt-in).
    if a.opts.enabled("AGRV2K_BRAM_TMUX9_SOURCE_PROFILE") {
        let table = Table::read(&chipdb_file(a, "bram_tmux9_source_paths.csv"))?;
        let mut paths: BTreeSet<(String, String)> = BTreeSet::new();
        for row in table.rows() {
            paths.insert((
                row.req("src_wire")?.to_string(),
                row.req("dst_wire")?.to_string(),
            ));
        }
        for (s, d) in TMUX9_REQUIRED_PATH_EDGES {
            paths.insert((s.to_string(), d.to_string()));
        }
        let mut added = 0usize;
        for (source, destination) in &paths {
            if a.routing.is_blacklisted_wires(source, destination) {
                continue;
            }
            if !a.wires.contains(source) || !a.wires.contains(destination) {
                bail!("qualified TMUX09 path wire is absent: {source} -> {destination}");
            }
            let name = format!("{source}.{destination}");
            if a.seen_pips.contains(&name) {
                continue;
            }
            let Some((x, y)) = wire_xy(destination) else {
                bail!("qualified TMUX09 destination is malformed: {destination}");
            };
            a.rec
                .add_pip(&name, "ROUTE", source, destination, 0.0, Some((x, y, 0)));
            a.seen_pips.insert(name);
            n_bpip += 1;
            added += 1;
        }
        a.print(format!(
            "AGRV2K arch: added {added} scoped qualified TMUX09 path pip(s)"
        ));
    }

    // ALTA_BRAM9K bels with every port pin bound to its harvested wire.
    if bel_csv.exists() {
        let table = Table::read(&bel_csv)?;
        let mut tiles: IndexMap<(i64, i64), Vec<(String, String, String, String, i64)>> =
            IndexMap::new();
        for r in table.rows() {
            let (x, y) = (r.req("x")?, r.req("y")?);
            tiles.entry((py::int(x)?, py::int(y)?)).or_default().push((
                x.to_string(),
                y.to_string(),
                r.req("res")?.to_string(),
                r.req("port")?.to_string(),
                py::int(r.req("bit")?)?,
            ));
        }
        let (mut n_bram_bel, mut bb_skip) = (0usize, 0usize);
        for ((bx, by), pins) in &tiles {
            if pins
                .iter()
                .any(|(x, y, res, _, _)| !a.wires.contains(&wire_name(x, y, res)))
            {
                bb_skip += pins.len();
                continue;
            }
            let bel = wire_name(bx, by, "BRAM");
            a.rec.add_bel(&bel, "ALTA_BRAM9K", *bx, *by, 0);
            for (x, y, res, port, bit) in pins {
                let w = wire_name(x, y, res);
                let pin = if BRAM_SCALAR.contains(&port.as_str()) {
                    port.clone()
                } else {
                    format!("{port}[{bit}]")
                };
                if port == "DataOutA" || port == "DataOutB" {
                    a.rec.add_bel_output(&bel, pin, w);
                } else {
                    a.rec.add_bel_input(&bel, pin, w);
                }
            }
            n_bram_bel += 1;
        }
        a.print(format!(
            "AGRV2K arch: added {n_bram_bel} BRAM bel(s) ({bb_skip} pins skipped)"
        ));
    }

    Ok(n_bpip)
}

/// Repeat the full-width read exits and the B write-enable path on the
/// other three rows. Each row has its own physical selector cells.
fn add_external_sites(a: &mut Arch) -> Result<()> {
    for y in 1..=3 {
        let mut edge = |source: String, destination: String, kind: &str| -> Result<()> {
            let name = format!("{source}.{destination}");
            if a.seen_pips.contains(&name) {
                return Ok(());
            }
            if !a.wires.contains(&source)
                || !a.wires.contains(&destination)
                || a.routing.is_blacklisted_wires(&source, &destination)
            {
                bail!("missing external RAM path {name}");
            }
            let (x, dy) = wire_xy(&destination).unwrap();
            let delay = a.routing.wire_delay(source.split_once('_').unwrap().1);
            a.rec
                .add_pip(&name, kind, source, destination, delay, Some((x, dy, 0)));
            a.seen_pips.insert(name);
            Ok(())
        };
        for (source, destination) in crate::validate::clock_resources::bram_site_branches(y) {
            edge(source, destination, "GCLK0_BRAM_BRANCH")?;
        }
        for (buf, rmux) in [9, 20, 2, 8, 38, 25, 39, 32, 62, 55, 69, 71, 75, 92, 80, 74]
            .into_iter()
            .enumerate()
        {
            edge(
                format!("X13Y{y}_BufMUX{buf:02}"),
                format!("X14Y{y}_RMUX{rmux:02}"),
                "ROUTE",
            )?;
        }
        for (buf, rmux) in [(32, 3), (33, 43)] {
            edge(
                format!("X13Y{y}_BufMUX{buf}"),
                format!("X13Y{y}_RMUX{rmux:02}"),
                "ROUTE",
            )?;
        }
        for (x, rmux) in [(14, 24), (16, 79)] {
            edge(
                format!("X{x}Y{y}_RMUX{rmux}"),
                format!("X13Y{y}_TMUX04"),
                "ROUTE",
            )?;
        }
        edge(
            format!("X13Y{y}_TMUX04"),
            format!("X13Y{y}_KMUX00"),
            "ROUTE",
        )?;
    }
    Ok(())
}

/// `qualified_bram_tmux9.required_path_edges()` (sorted; static profile data).
const TMUX9_REQUIRED_PATH_EDGES: [(&str, &str); 197] = [
    ("X10Y4_OMUX02", "X10Y4_RMUX08"),
    ("X10Y4_OMUX02", "X10Y4_RMUX15"),
    ("X10Y4_RMUX08", "X14Y4_RMUX32"),
    ("X10Y4_RMUX15", "X14Y4_RMUX69"),
    ("X10Y4_RMUX74", "X14Y4_RMUX02"),
    ("X11Y3_RMUX39", "X11Y4_RMUX68"),
    ("X11Y4_RMUX66", "X10Y4_IMUX03"),
    ("X11Y4_RMUX68", "X12Y4_RMUX91"),
    ("X11Y4_RMUX74", "X14Y4_RMUX08"),
    ("X11Y4_RMUX74", "X15Y4_RMUX08"),
    ("X12Y3_RMUX39", "X12Y4_RMUX68"),
    ("X12Y4_RMUX68", "X14Y4_RMUX91"),
    ("X12Y4_RMUX91", "X14Y4_RMUX79"),
    ("X13Y12_BBMUXE02", "X0Y5_SinkMUXPseudo02"),
    ("X13Y12_BBMUXE03", "X0Y5_SinkMUXPseudo03"),
    ("X13Y12_BBMUXE04", "X0Y5_SinkMUXPseudo04"),
    ("X13Y12_BBMUXE05", "X0Y5_SinkMUXPseudo05"),
    ("X13Y4_BufMUX01", "X14Y4_RMUX20"),
    ("X13Y4_IMUX32", "X13Y4_TileAsyncMUX00"),
    ("X13Y4_RMUX04", "X13Y4_IMUX22"),
    ("X13Y4_RMUX05", "X13Y4_IMUX29"),
    ("X13Y4_RMUX10", "X13Y4_IMUX00"),
    ("X13Y4_RMUX11", "X13Y4_IMUX05"),
    ("X13Y4_RMUX17", "X13Y4_IMUX21"),
    ("X13Y4_RMUX22", "X13Y4_IMUX24"),
    ("X13Y4_RMUX23", "X13Y4_IMUX15"),
    ("X13Y4_RMUX28", "X13Y4_IMUX04"),
    ("X13Y4_RMUX36", "X13Y4_IMUX27"),
    ("X13Y4_RMUX40", "X13Y4_IMUX32"),
    ("X13Y4_RMUX42", "X13Y4_IMUX17"),
    ("X13Y4_RMUX53", "X13Y4_IMUX29"),
    ("X13Y4_RMUX58", "X13Y4_IMUX08"),
    ("X13Y4_RMUX58", "X13Y4_IMUX16"),
    ("X13Y4_RMUX64", "X13Y4_IMUX08"),
    ("X13Y4_RMUX64", "X13Y4_IMUX20"),
    ("X13Y4_RMUX77", "X13Y4_IMUX19"),
    ("X13Y4_RMUX82", "X13Y4_IMUX28"),
    ("X13Y4_RMUX83", "X13Y4_IMUX25"),
    ("X13Y4_RMUX88", "X13Y4_IMUX18"),
    ("X13Y4_RMUX94", "X13Y4_IMUX14"),
    ("X13Y4_RMUX95", "X13Y4_IMUX07"),
    ("X13Y4_TMUX09", "X13Y4_KMUX03"),
    ("X13Y5_BufMUX19", "X14Y5_RMUX80"),
    ("X14Y12_OMUX02", "X14Y12_RMUX13"),
    ("X14Y12_RMUX13", "X13Y12_BBMUXE05"),
    ("X14Y12_RMUX20", "X13Y12_BBMUXE03"),
    ("X14Y12_RMUX26", "X13Y12_BBMUXE04"),
    ("X14Y12_RMUX29", "X14Y12_IMUX01"),
    ("X14Y12_RMUX32", "X14Y12_RMUX34"),
    ("X14Y12_RMUX34", "X14Y12_IMUX00"),
    ("X14Y12_RMUX79", "X13Y12_BBMUXE02"),
    ("X14Y3_RMUX33", "X11Y3_RMUX39"),
    ("X14Y3_RMUX33", "X12Y3_RMUX39"),
    ("X14Y4_OMUX02", "X14Y4_RMUX06"),
    ("X14Y4_OMUX02", "X14Y4_RMUX08"),
    ("X14Y4_OMUX02", "X14Y4_RMUX13"),
    ("X14Y4_OMUX02", "X14Y4_RMUX15"),
    ("X14Y4_OMUX17", "X14Y4_RMUX30"),
    ("X14Y4_OMUX17", "X14Y4_RMUX39"),
    ("X14Y4_OMUX17", "X14Y4_RMUX43"),
    ("X14Y4_OMUX17", "X14Y4_RMUX45"),
    ("X14Y4_OMUX41", "X14Y4_RMUX74"),
    ("X14Y4_RMUX00", "X13Y4_IMUX26"),
    ("X14Y4_RMUX02", "X14Y8_RMUX19"),
    ("X14Y4_RMUX03", "X13Y4_RMUX04"),
    ("X14Y4_RMUX06", "X13Y4_IMUX05"),
    ("X14Y4_RMUX08", "X15Y4_RMUX33"),
    ("X14Y4_RMUX08", "X15Y4_RMUX43"),
    ("X14Y4_RMUX08", "X16Y4_RMUX26"),
    ("X14Y4_RMUX13", "X13Y4_RMUX64"),
    ("X14Y4_RMUX15", "X15Y4_RMUX63"),
    ("X14Y4_RMUX15", "X15Y4_RMUX68"),
    ("X14Y4_RMUX15", "X16Y4_RMUX62"),
    ("X14Y4_RMUX15", "X16Y4_RMUX69"),
    ("X14Y4_RMUX20", "X10Y4_RMUX74"),
    ("X14Y4_RMUX24", "X13Y4_IMUX02"),
    ("X14Y4_RMUX30", "X13Y4_IMUX03"),
    ("X14Y4_RMUX30", "X13Y4_IMUX23"),
    ("X14Y4_RMUX32", "X14Y8_RMUX32"),
    ("X14Y4_RMUX39", "X14Y5_RMUX62"),
    ("X14Y4_RMUX39", "X14Y5_RMUX69"),
    ("X14Y4_RMUX39", "X14Y6_RMUX62"),
    ("X14Y4_RMUX39", "X14Y6_RMUX68"),
    ("X14Y4_RMUX39", "X14Y7_RMUX62"),
    ("X14Y4_RMUX43", "X13Y4_RMUX95"),
    ("X14Y4_RMUX45", "X15Y4_RMUX93"),
    ("X14Y4_RMUX45", "X16Y4_RMUX92"),
    ("X14Y4_RMUX49", "X13Y4_RMUX17"),
    ("X14Y4_RMUX49", "X13Y4_RMUX22"),
    ("X14Y4_RMUX49", "X13Y4_RMUX23"),
    ("X14Y4_RMUX54", "X13Y4_IMUX03"),
    ("X14Y4_RMUX54", "X13Y4_IMUX13"),
    ("X14Y4_RMUX56", "X13Y4_RMUX42"),
    ("X14Y4_RMUX63", "X13Y4_RMUX58"),
    ("X14Y4_RMUX68", "X15Y4_RMUX74"),
    ("X14Y4_RMUX69", "X14Y8_RMUX77"),
    ("X14Y4_RMUX72", "X13Y4_IMUX06"),
    ("X14Y4_RMUX72", "X13Y4_IMUX30"),
    ("X14Y4_RMUX74", "X15Y4_RMUX03"),
    ("X14Y4_RMUX78", "X13Y4_IMUX01"),
    ("X14Y4_RMUX79", "X13Y4_RMUX40"),
    ("X14Y4_RMUX81", "X15Y4_RMUX45"),
    ("X14Y4_RMUX81", "X16Y4_RMUX38"),
    ("X14Y4_RMUX91", "X15Y4_RMUX79"),
    ("X14Y4_RMUX92", "X14Y7_RMUX80"),
    ("X14Y4_RMUX93", "X13Y4_RMUX77"),
    ("X14Y4_RMUX93", "X13Y4_RMUX82"),
    ("X14Y4_RMUX93", "X13Y4_RMUX83"),
    ("X14Y5_RMUX14", "X14Y4_RMUX56"),
    ("X14Y5_RMUX19", "X14Y6_RMUX73"),
    ("X14Y5_RMUX62", "X14Y6_RMUX50"),
    ("X14Y5_RMUX62", "X14Y6_RMUX67"),
    ("X14Y5_RMUX62", "X14Y7_RMUX51"),
    ("X14Y5_RMUX69", "X14Y6_RMUX87"),
    ("X14Y5_RMUX69", "X14Y6_RMUX92"),
    ("X14Y5_RMUX80", "X14Y3_RMUX33"),
    ("X14Y6_RMUX27", "X14Y5_RMUX14"),
    ("X14Y6_RMUX37", "X14Y4_RMUX49"),
    ("X14Y6_RMUX37", "X14Y4_RMUX54"),
    ("X14Y6_RMUX50", "X14Y4_RMUX03"),
    ("X14Y6_RMUX50", "X14Y4_RMUX08"),
    ("X14Y6_RMUX50", "X14Y4_RMUX13"),
    ("X14Y6_RMUX50", "X14Y5_RMUX19"),
    ("X14Y6_RMUX62", "X14Y7_RMUX67"),
    ("X14Y6_RMUX67", "X14Y4_RMUX72"),
    ("X14Y6_RMUX68", "X15Y6_RMUX80"),
    ("X14Y6_RMUX68", "X15Y6_RMUX85"),
    ("X14Y6_RMUX73", "X14Y4_RMUX00"),
    ("X14Y6_RMUX87", "X14Y4_RMUX63"),
    ("X14Y6_RMUX87", "X14Y4_RMUX68"),
    ("X14Y6_RMUX92", "X14Y7_RMUX80"),
    ("X14Y7_RMUX51", "X17Y7_RMUX14"),
    ("X14Y7_RMUX62", "X14Y8_RMUX67"),
    ("X14Y7_RMUX67", "X14Y6_RMUX73"),
    ("X14Y7_RMUX80", "X14Y6_RMUX27"),
    ("X14Y7_RMUX80", "X14Y6_RMUX37"),
    ("X14Y8_OMUX06", "X15Y8_RMUX02"),
    ("X14Y8_OMUX06", "X15Y8_RMUX21"),
    ("X14Y8_OMUX08", "X14Y8_OMUX06"),
    ("X14Y8_OMUX08", "X14Y8_RMUX09"),
    ("X14Y8_RMUX07", "X14Y4_RMUX24"),
    ("X14Y8_RMUX09", "X14Y12_RMUX29"),
    ("X14Y8_RMUX19", "X14Y12_RMUX79"),
    ("X14Y8_RMUX32", "X14Y12_RMUX26"),
    ("X14Y8_RMUX32", "X14Y12_RMUX32"),
    ("X14Y8_RMUX37", "X14Y4_RMUX54"),
    ("X14Y8_RMUX67", "X14Y4_RMUX78"),
    ("X14Y8_RMUX77", "X14Y8_IMUX11"),
    ("X15Y12_RMUX03", "X14Y12_RMUX20"),
    ("X15Y4_RMUX03", "X13Y4_RMUX05"),
    ("X15Y4_RMUX03", "X13Y4_RMUX10"),
    ("X15Y4_RMUX03", "X13Y4_RMUX11"),
    ("X15Y4_RMUX08", "X16Y4_RMUX43"),
    ("X15Y4_RMUX20", "X11Y4_RMUX74"),
    ("X15Y4_RMUX20", "X14Y4_RMUX81"),
    ("X15Y4_RMUX33", "X13Y4_RMUX28"),
    ("X15Y4_RMUX33", "X14Y4_RMUX39"),
    ("X15Y4_RMUX43", "X13Y4_RMUX94"),
    ("X15Y4_RMUX43", "X13Y4_RMUX95"),
    ("X15Y4_RMUX45", "X16Y4_RMUX86"),
    ("X15Y4_RMUX45", "X16Y4_RMUX93"),
    ("X15Y4_RMUX63", "X13Y4_RMUX53"),
    ("X15Y4_RMUX68", "X16Y4_RMUX85"),
    ("X15Y4_RMUX74", "X16Y4_RMUX03"),
    ("X15Y4_RMUX79", "X13Y4_RMUX40"),
    ("X15Y4_RMUX86", "X11Y4_RMUX66"),
    ("X15Y4_RMUX86", "X13Y4_TMUX09"),
    ("X15Y4_RMUX93", "X13Y4_RMUX77"),
    ("X15Y4_RMUX93", "X14Y4_RMUX92"),
    ("X15Y4_RMUX93", "X14Y4_RMUX93"),
    ("X15Y6_RMUX80", "X15Y4_RMUX33"),
    ("X15Y6_RMUX85", "X15Y8_RMUX49"),
    ("X15Y8_RMUX02", "X15Y12_RMUX03"),
    ("X15Y8_RMUX21", "X15Y4_RMUX86"),
    ("X15Y8_RMUX49", "X14Y8_RMUX07"),
    ("X16Y4_RMUX03", "X13Y4_RMUX10"),
    ("X16Y4_RMUX03", "X13Y4_RMUX11"),
    ("X16Y4_RMUX03", "X15Y4_RMUX20"),
    ("X16Y4_RMUX26", "X14Y4_RMUX03"),
    ("X16Y4_RMUX26", "X14Y4_RMUX13"),
    ("X16Y4_RMUX26", "X15Y4_RMUX03"),
    ("X16Y4_RMUX38", "X17Y4_RMUX56"),
    ("X16Y4_RMUX43", "X13Y4_RMUX88"),
    ("X16Y4_RMUX62", "X16Y8_RMUX56"),
    ("X16Y4_RMUX69", "X16Y6_RMUX86"),
    ("X16Y4_RMUX85", "X16Y8_RMUX49"),
    ("X16Y4_RMUX86", "X14Y4_RMUX56"),
    ("X16Y4_RMUX92", "X16Y5_RMUX80"),
    ("X16Y4_RMUX92", "X16Y7_RMUX80"),
    ("X16Y4_RMUX93", "X14Y4_RMUX93"),
    ("X16Y5_RMUX80", "X16Y4_RMUX26"),
    ("X16Y6_RMUX86", "X14Y6_RMUX67"),
    ("X16Y7_RMUX80", "X16Y4_RMUX43"),
    ("X16Y8_RMUX49", "X14Y8_RMUX07"),
    ("X16Y8_RMUX56", "X14Y8_RMUX37"),
    ("X17Y4_RMUX56", "X13Y4_RMUX36"),
    ("X17Y7_RMUX14", "X17Y4_RMUX56"),
];
