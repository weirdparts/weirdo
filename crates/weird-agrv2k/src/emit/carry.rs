//! `features/carry.py` `add_architecture`: synthetic carry wires, in-tile
//! COUT->CIN pips and the two qualified downward seams.

use super::Arch;
use anyhow::Result;

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    if !a.opts.env_set("AGRV2K_HW_CARRY") {
        return Ok(0);
    }
    let (mut wire_count, mut pip_count) = (0, 0);
    let tiles: Vec<_> = a.slice_bels.iter().map(|(k, v)| (*k, v.clone())).collect();
    for ((tx, ty), bels) in &tiles {
        for (z, bel) in bels {
            let carry_in = format!("X{tx}Y{ty}_CARRYIN{z:02}");
            let carry_out = format!("X{tx}Y{ty}_CARRYOUT{z:02}");
            a.rec.add_wire(&carry_in, "CARRY", *tx, *ty);
            a.rec.add_wire(&carry_out, "CARRY", *tx, *ty);
            a.rec.add_bel_input(bel, "CIN", carry_in);
            a.rec.add_bel_output(bel, "COUT", carry_out);
            wire_count += 2;
        }
        for z in bels.keys() {
            if !bels.contains_key(&(z + 1)) {
                continue;
            }
            let source = format!("X{tx}Y{ty}_CARRYOUT{z:02}");
            let destination = format!("X{tx}Y{ty}_CARRYIN{:02}", z + 1);
            a.rec.add_pip(
                format!("{source}.{destination}"),
                "CARRY",
                source,
                destination,
                0.05,
                Some((*tx, *ty, 0)),
            );
            pip_count += 1;
        }
    }
    for (sx, sy, dx, dy) in [(20i64, 12i64, 20i64, 11i64), (20, 11, 20, 10)] {
        let source = format!("X{sx}Y{sy}_CARRYOUT15");
        let destination = format!("X{dx}Y{dy}_CARRYIN00");
        let has = |x: i64, y: i64, z: i64| {
            a.slice_bels
                .get(&(x, y))
                .is_some_and(|b| b.contains_key(&z))
        };
        if has(sx, sy, 15) && has(dx, dy, 0) {
            a.rec.add_pip(
                format!("{source}.{destination}"),
                "CARRY_SEAM",
                source,
                destination,
                0.10,
                Some((sx, sy, 0)),
            );
            pip_count += 1;
        }
    }
    a.print(format!(
        "AGRV2K arch: HW-CARRY on: {wire_count} synthetic carry wires + {pip_count} qualified COUT->CIN pips"
    ));
    Ok(wire_count + pip_count)
}
