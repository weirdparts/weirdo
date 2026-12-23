//! `features/shared_control_graph.py` `add_architecture`: CLKEN / async-clear
//! control bels and pips.

use super::{Arch, wire_name};
use crate::csv::Table;
use anyhow::Result;
use std::collections::HashSet;

const SHARED_CONTROL_GRAPH_OPTION: &str = "AGRV2K_SHARED_CONTROL_GRAPH";
const ASYNC_CLEAR_GRAPH_OPTION: &str = "AGRV2K_SHARED_CONTROL_ASYNC_CLEAR";
const TILE_CONTROL_BEL: &str = "AGRV2K_TILE_CONTROL";
const TILE_CONTROL_Z_BASE: i64 = 16;
const ASYNC_CONTROL_Z_BASE: i64 = 18;

/// What the shared-control graph puts in `shared`.
#[derive(Default)]
pub struct ControlShared {
    /// `shared["shared_control_pips"]`.
    pub pips: usize,
    /// `shared["shared_control_bels"]`.
    pub bels: usize,
    /// `shared["async_control_bels"]` (set only with the async-clear graph).
    pub async_bels: Option<usize>,
}

/// Rows as `(src_x, src_y, src_res, dst_x, dst_y, dst_res)`.
type EdgeRow = (String, String, String, String, String, String);

fn read_edges(path: &std::path::Path) -> Result<Vec<EdgeRow>> {
    let table = Table::read(path)?;
    table
        .rows()
        .map(|r| {
            Ok((
                r.req("src_x")?.to_string(),
                r.req("src_y")?.to_string(),
                r.req("src_res")?.to_string(),
                r.req("dst_x")?.to_string(),
                r.req("dst_y")?.to_string(),
                r.req("dst_res")?.to_string(),
            ))
        })
        .collect()
}

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    let base_on = a.opts.env_set(SHARED_CONTROL_GRAPH_OPTION);
    let async_on = a.opts.env_set(ASYNC_CLEAR_GRAPH_OPTION);
    if !base_on && !async_on {
        return Ok(0);
    }
    let engine = a.data.engine.clone();
    let async_whitelist: Option<HashSet<EdgeRow>> = if async_on && !base_on {
        Some(
            read_edges(&engine.join("async_feeder_wl.csv"))?
                .into_iter()
                .collect(),
        )
    } else {
        None
    };
    let mut edge_rows = Vec::new();
    let mut control = read_edges(&engine.join("tile_control_edges.csv"))?;
    if a.opts.env("AGRV2K_DEVICE") == Some("AGRV2KQ32") {
        control.extend(read_edges(&engine.join("q32_control_edges.csv"))?);
    }
    for row in control {
        if row.5.starts_with("CtrlMUX") {
            if let Some(wl) = &async_whitelist
                && !wl.contains(&row)
            {
                continue;
            }
            edge_rows.push(row);
        } else if base_on {
            edge_rows.push(row);
        }
    }
    if async_on {
        edge_rows.extend(read_edges(&engine.join("async_control_edges.csv"))?);
    }
    let (mut added, mut skipped_missing, mut skipped_present) = (0, 0, 0);
    for (sx, sy, sres, dx, dy, dres) in &edge_rows {
        let source = wire_name(sx, sy, sres);
        let destination = wire_name(dx, dy, dres);
        if !a.wires.contains(&source) || !a.wires.contains(&destination) {
            skipped_missing += 1;
            continue;
        }
        let name = format!("{source}.{destination}");
        if a.seen_pips.contains(&name) {
            skipped_present += 1;
            continue;
        }
        let loc = (crate::py::int(dx)?, crate::py::int(dy)?, 0);
        a.rec.add_pip(
            &name,
            "SHARED_CONTROL",
            source,
            destination,
            0.05,
            Some(loc),
        );
        a.seen_pips.insert(name);
        added += 1;
    }
    a.control.pips = added;
    add_control_sinks(a)?;
    a.print(format!(
        "AGRV2K arch: added {added} shared-control pips ({skipped_present} already in the graph, {skipped_missing} skipped, wire absent)"
    ));
    Ok(added)
}

fn add_control_sinks(a: &mut Arch) -> Result<usize> {
    let mut tiles: Vec<(i64, i64)> = crate::logic::shared_control_graph::logic_tiles(&a.data)?
        .into_iter()
        .collect();
    tiles.sort();
    let mut bels = 0;
    if a.opts.env_set(SHARED_CONTROL_GRAPH_OPTION) {
        for &(x, y) in &tiles {
            for line in 0..2i64 {
                let wire = wire_name(x, y, &format!("TileClkEnMUX{line:02}"));
                if !a.wires.contains(&wire) {
                    continue;
                }
                let bel = format!("X{x}Y{y}_CLKEN{line}");
                a.rec
                    .add_bel(&bel, TILE_CONTROL_BEL, x, y, TILE_CONTROL_Z_BASE + line);
                a.rec.add_bel_input(&bel, "I", wire);
                bels += 1;
            }
        }
    }
    a.control.bels = bels;
    a.print(format!(
        "AGRV2K arch: added {bels} tile clock-enable sink bels"
    ));
    let mut async_bels = 0;
    if a.opts.env_set(ASYNC_CLEAR_GRAPH_OPTION) {
        for &(x, y) in &tiles {
            let wire = wire_name(x, y, "TileAsyncMUX01");
            if !a.wires.contains(&wire) {
                continue;
            }
            let bel = format!("X{x}Y{y}_ASYNCCLR1");
            a.rec
                .add_bel(&bel, TILE_CONTROL_BEL, x, y, ASYNC_CONTROL_Z_BASE);
            a.rec.add_bel_input(&bel, "I", wire);
            async_bels += 1;
        }
        a.control.async_bels = Some(async_bels);
        a.print(format!(
            "AGRV2K arch: added {async_bels} tile async-clear sink bels"
        ));
    }
    Ok(bels + async_bels)
}

/// Development aid: replay this feature against a reference devdb. The wire
/// set is the reference's wires and `seen_pips` holds every reference pip
/// before its first `SHARED_CONTROL` row; the rows added must equal the
/// reference's `SHARED_CONTROL` pips and `AGRV2K_TILE_CONTROL` bels and pins.
pub fn check_against(
    opts: crate::options::Options,
    data_root: &std::path::Path,
    reference: &std::path::Path,
) -> Result<String> {
    let reference = super::meta::load_tables(reference)?;
    let mut a = super::meta::bare_arch(opts, data_root)?;
    a.wires = reference.wires.iter().map(|w| w.0.clone()).collect();
    for p in reference
        .pips
        .iter()
        .take_while(|p| p.ty != "SHARED_CONTROL")
    {
        a.seen_pips.insert(p.name.clone());
    }
    add_architecture(&mut a)?;
    let want_pips: Vec<_> = reference
        .pips
        .iter()
        .filter(|p| p.ty == "SHARED_CONTROL")
        .cloned()
        .collect();
    let want_bels: Vec<_> = reference
        .bels
        .iter()
        .filter(|b| b.1 == TILE_CONTROL_BEL)
        .cloned()
        .collect();
    let names: HashSet<&str> = want_bels.iter().map(|b| b.0.as_str()).collect();
    let want_pins: Vec<_> = reference
        .belpins
        .iter()
        .filter(|p| names.contains(p.0.as_str()))
        .cloned()
        .collect();
    let ok = a.rec.pips == want_pips && a.rec.bels == want_bels && a.rec.belpins == want_pins;
    Ok(format!(
        "{}: pips {}/{}, bels {}/{}, belpins {}/{}\n{}",
        if ok { "MATCH" } else { "MISMATCH" },
        a.rec.pips.len(),
        want_pips.len(),
        a.rec.bels.len(),
        want_bels.len(),
        a.rec.belpins.len(),
        want_pins.len(),
        a.log.join("\n")
    ))
}
