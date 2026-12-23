//! Slice inputs fed only by same-tile OMUX wires refuse free cells.

use crate::agrv2k_a_support as support;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use support::*;
use weird_agrv2k::agrv2k::{Arch, slice_data_inputs_have_ingress};
use weird_agrv2k::id::ids;

fn family(wire: &str) -> &str {
    let fam = wire.split_once('_').map_or(wire, |(_, f)| f);
    fam.trim_end_matches(|c: char| c.is_ascii_digit())
}

/// `(bel, pin, wire)` of every slice `I[..]` pin whose admitted feeders are
/// all OMUX wires.
fn omux_only_slice_inputs(devdb: &Path) -> Vec<(String, String, String)> {
    let mut feeders: HashMap<String, HashSet<String>> = HashMap::new();
    for row in csv_rows(&devdb.join("dev_pips.csv")) {
        feeders
            .entry(row["dst"].clone())
            .or_default()
            .insert(family(&row["src"]).to_string());
    }
    let mut pins = Vec::new();
    for row in csv_rows(&devdb.join("dev_belpins.csv")) {
        if !row["bel"].contains("_SLICE") || !row["pin"].starts_with("I[") {
            continue;
        }
        if let Some(fams) = feeders.get(&row["wire"])
            && !fams.is_empty()
            && fams.iter().all(|f| f == "OMUX")
        {
            pins.push((row["bel"].clone(), row["pin"].clone(), row["wire"].clone()));
        }
    }
    pins
}

/// From test_agrv2k_external_ingress.py::test_tiered_graph_has_only_a_few_omux_only_slice_inputs_all_on_i0
#[test]
fn tiered_graph_has_only_a_few_omux_only_slice_inputs_all_on_i0() {
    let pins = omux_only_slice_inputs(&devdb("tiered_pcf"));
    assert!(
        !pins.is_empty(),
        "the trap this rule guards against is gone"
    );
    assert!(pins.len() <= 16, "{pins:?}");
    let names: BTreeSet<&str> = pins.iter().map(|p| p.1.as_str()).collect();
    assert_eq!(names, BTreeSet::from(["I[0]"]));
    let wires: BTreeSet<&str> = pins.iter().map(|p| p.2.as_str()).collect();
    assert!(wires.contains("X20Y10_IMUX56") && wires.contains("X20Y11_IMUX56"));
}

/// From test_agrv2k_external_ingress.py::test_uarch_refuses_omux_only_inputs_for_free_cells
/// (rewritten from a source grep to the placement validity rule itself).
#[test]
fn free_cells_are_refused_on_omux_only_inputs_but_cluster_members_are_not() {
    let db = devdb("tiered_pcf");
    let db_s = db.to_string_lossy().into_owned();
    let mut arch = Arch::new([("chipdb", db_s.as_str())], vars(&[])).unwrap();
    arch.init().unwrap();
    let ctx = &mut arch.ctx;
    let name = ctx.id("free_lut");
    let cell = ctx.create_cell(name, ids::GENERIC_SLICE);
    ctx.add_input(cell, ids::I0);
    let net_name = ctx.id("external");
    let net = ctx.create_net(net_name);
    ctx.connect_port(cell, ids::I0, net);
    let trap = arch.ctx.bel_by_name_checked("X20Y10_SLICE14").unwrap();
    let ordinary = arch.ctx.bel_by_name_checked("X20Y10_SLICE13").unwrap();

    let mark = arch.ctx.log.len();
    assert!(!slice_data_inputs_have_ingress(&arch, cell, trap, true));
    assert_eq!(
        arch.ctx.log.lines()[mark..],
        [
            "Info: agrv2k validity: cell 'free_lut' at X20Y10_SLICE14: I[0] has only same-tile OMUX feeders"
        ]
    );
    // A pin with an external feeder is fine for the same cell.
    assert!(slice_data_inputs_have_ingress(&arch, cell, ordinary, false));
    // A cluster member (dedicated carry: its I[0] is the slice's own Q
    // feedback) keeps the count rule on the same pin.
    arch.ctx.cell_mut(cell).cluster = Some(cell);
    assert!(slice_data_inputs_have_ingress(&arch, cell, trap, false));
}
