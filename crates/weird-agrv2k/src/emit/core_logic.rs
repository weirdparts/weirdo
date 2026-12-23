//! `features/core_logic.py` `add_architecture`: one GENERIC_SLICE bel per
//! LogicTILE slice (or a dual-LUT constant bel at `AGRV2K_DUAL_LUT_CONST_BEL`).

use super::{Arch, wire_name};
use crate::logic::physmap::direct_d_arch_sites;
use anyhow::Result;
use std::collections::HashSet;

const LEFT_VENDOR_SLICES: [(i64, i64, i64); 3] = [(14, 11, 4), (14, 11, 5), (14, 4, 0)];
const BRAM_PORTB_QSEL: [((i64, i64, i64), i64); 3] =
    [((14, 10, 0), 0), ((14, 10, 4), 0), ((14, 10, 15), 0)];

fn coordinates(a: &Arch, name: &str) -> Result<Option<(i64, i64, i64)>> {
    if a.opts.raw(name).is_some_and(|v| !v.is_empty()) {
        let c = a.opts.coordinates(name, 3)?;
        Ok(Some((c[0], c[1], c[2])))
    } else {
        Ok(None)
    }
}

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    let vendor_out = coordinates(a, "AGRV2K_VENDOR_OUT_SLICE")?;
    let vendor_out_all = a.opts.enabled("AGRV2K_VENDOR_OUT_ALL");
    let experimental_bram_control = a.opts.enabled("AGRV2K_BRAM_SITE_READ_PATHS");
    let left_vendor: HashSet<_> = if a.opts.enabled("AGRV2K_LEFT_PAD_OUT") {
        LEFT_VENDOR_SLICES.into_iter().collect()
    } else {
        HashSet::new()
    };
    let direct_d_sites = direct_d_arch_sites(&a.opts)?;
    let bram_qsel: Vec<((i64, i64, i64), i64)> = if a.opts.enabled("AGRV2K_BRAM_PORTB_EXIT") {
        BRAM_PORTB_QSEL.to_vec()
    } else {
        Vec::new()
    };
    let dual_const = coordinates(a, "AGRV2K_DUAL_LUT_CONST_BEL")?;
    if vendor_out_all {
        a.print("AGRV2K arch: VENDOR-OUT enabled for every slice (F=OMUX[3z], Q=OMUX[3z+1])");
    } else if let Some((x, y, z)) = vendor_out {
        a.print(format!(
            "AGRV2K arch: VENDOR-OUT slice ({x}, {y}, {z}) -> F on OMUX[3z+0], Q on OMUX[3z+1]"
        ));
    }

    let mut count = 0;
    let mut clock_wires = Vec::new();
    let tiles: Vec<((String, String), String)> = a
        .tile_types
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for ((x, y), tile_type) in tiles {
        if tile_type != "LogicTILE" {
            continue;
        }
        let (xi, yi) = (crate::py::int(&x)?, crate::py::int(&y)?);
        for z in 0..16i64 {
            let inputs: Vec<String> = (0..4).map(|i| format!("IMUX{:02}", 4 * z + i)).collect();
            if dual_const == Some((xi, yi, z)) {
                let output0 = format!("OMUX{:02}", 3 * z);
                let output2 = format!("OMUX{:02}", 3 * z + 2);
                if !(a.has(&x, &y, &output0) && a.has(&x, &y, &output2)) {
                    continue;
                }
                let bel = format!("X{x}Y{y}_DUAL_SLICE{z}");
                a.rec.add_bel(&bel, "AGRV2K_DUAL_LUT_CONST", xi, yi, z);
                a.rec
                    .add_bel_output(&bel, "F0", wire_name(&x, &y, &output0));
                a.rec
                    .add_bel_output(&bel, "F2", wire_name(&x, &y, &output2));
                count += 1;
                continue;
            }
            let mut output_f = format!("OMUX{:02}", 3 * z + 2);
            let mut output_q = output_f.clone();
            let clock = format!("ClkMUX{z:02}");
            let site = (xi, yi, z);
            if let Some((_, q)) = bram_qsel.iter().find(|(s, _)| *s == site) {
                output_f = format!("OMUX{:02}", 3 * z + q);
                output_q = output_f.clone();
            }
            if vendor_out_all
                || vendor_out == Some(site)
                || left_vendor.contains(&site)
                || direct_d_sites.contains(&site)
                || (experimental_bram_control && (site == (14, 4, 3) || site == (14, 5, 4)))
            {
                output_f = format!("OMUX{:02}", 3 * z);
                output_q = format!("OMUX{:02}", 3 * z + 1);
            }
            if !inputs
                .iter()
                .chain([&output_f, &output_q, &clock])
                .all(|w| a.has(&x, &y, w))
            {
                continue;
            }
            let bel = format!("X{x}Y{y}_SLICE{z}");
            a.rec.add_bel(&bel, "GENERIC_SLICE", xi, yi, z);
            a.rec.add_bel_input(&bel, "CLK", wire_name(&x, &y, &clock));
            for (index, input) in inputs.iter().enumerate() {
                a.rec
                    .add_bel_input(&bel, format!("I[{index}]"), wire_name(&x, &y, input));
            }
            a.rec
                .add_bel_output(&bel, "F", wire_name(&x, &y, &output_f));
            a.rec
                .add_bel_output(&bel, "Q", wire_name(&x, &y, &output_q));
            clock_wires.push(wire_name(&x, &y, &clock));
            a.slice_bels.entry((xi, yi)).or_default().insert(z, bel);
            count += 1;
        }
    }
    a.clock_wires = clock_wires;
    a.print(format!("AGRV2K arch: added {count} GENERIC_SLICE bels"));
    Ok(count)
}
