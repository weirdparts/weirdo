//! `features/clocks.py` `add_architecture`: the global clock net and its pips.

use super::{Arch, wire_name};
use anyhow::{Result, ensure};

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    let global_count = a.opts.integer("AGRV2K_NGCLK")?.max(0);
    for index in 0..global_count {
        a.rec
            .add_wire(format!("GCLK{index}"), format!("GCLK{index}_SPINE"), 0, 0);
    }
    if global_count > 0 {
        for (clock_type, z) in [("MCU_SYS_CLOCK", 118), ("MCU_BUS_CLOCK", 119)] {
            let bel = format!("X10Y5_{clock_type}");
            a.rec.add_bel(&bel, clock_type, 10, 5, z);
            a.rec.add_bel_output(&bel, "CLK", "GCLK0");
        }
    }
    if crate::validate::clock_resources::pin_clock0_enabled(a.opts.env("AGRV2K_PIN_CLOCK0"))? {
        ensure!(
            a.dev.name == "AGRV2KQ32" && global_count == 1,
            "PIN21 clock profile requires Q32 and one global clock"
        );
        let endpoint = crate::clockbram::pin_entry::Buffer::select(
            a.opts.env(crate::clockbram::pin_entry::BUFFER_OPTION),
        )?
        .wires()[9];
        ensure!(a.wires.contains(endpoint), "pin-clock input wire is absent");
        let bel = "X22Y4_PIN_CLKBUF0";
        a.rec.add_bel(bel, "AG32_PIN_CLKBUF0", 22, 4, 160);
        a.rec.add_bel_input(bel, "I", endpoint);
        a.rec.add_bel_output(bel, "CLK", "GCLK0");
        if let Some(route) = crate::clockbram::enable_entry::Pin5::profile(&a.opts)? {
            a.rec.add_bel_input(bel, route.port(), route.wires()[5]);
        }
    }
    crate::clockbram::enable_entry::validate(&a.opts)?;
    let delay = 0.05;
    let mut pip_count = 0;
    let inputs = a.io.inputs.clone();
    for ((x, y), resource) in &inputs {
        let source = wire_name(x, y, resource);
        for index in 0..global_count {
            a.rec.add_pip(
                format!("{source}.GCLK{index}"),
                format!("GCLK{index}_ENTRY"),
                &source,
                format!("GCLK{index}"),
                delay,
                Some((0, 0, 0)),
            );
            pip_count += 1;
        }
    }
    let clock_wires = a.clock_wires.clone();
    for clock_wire in &clock_wires {
        for index in 0..global_count {
            a.rec.add_pip(
                format!("GCLK{index}.{clock_wire}"),
                format!("GCLK{index}_SLICE_LEAF"),
                format!("GCLK{index}"),
                clock_wire,
                delay,
                Some((0, 0, 0)),
            );
            pip_count += 1;
        }
    }
    let bram_feed = wire_name(13, 0, "BufMUX05");
    if a.wires.contains(&bram_feed) {
        for index in 0..global_count {
            a.rec.add_pip(
                format!("GCLK{index}.{bram_feed}"),
                format!("GCLK{index}_BRAM_ROOT"),
                format!("GCLK{index}"),
                &bram_feed,
                delay,
                Some((13, 0, 0)),
            );
            pip_count += 1;
        }
        a.print("AGRV2K arch: added BRAM clock feed (GCLK -> ClkdisTILE(13,0) BufMUX05)");
    }
    a.print(format!(
        "AGRV2K arch: added {global_count} global-clock nets + {pip_count} clock pips"
    ));
    Ok((global_count + pip_count) as usize)
}

/// Expose only the complete, encoded input corridor when the prototype is selected.
pub fn reserve_pin_entry(a: &mut Arch) -> Result<()> {
    use crate::clockbram::pin_entry;
    if !crate::validate::clock_resources::pin_clock0_enabled(a.opts.env("AGRV2K_PIN_CLOCK0"))? {
        return Ok(());
    }
    let buffer = pin_entry::Buffer::select(a.opts.env(pin_entry::BUFFER_OPTION))?;
    let wires = buffer.wires();
    buffer.configuration(&a.data)?;
    // This profile uses the vendor's InputMUX00 presentation of PIN21. The
    // ordinary data-input profile uses InputMUX01 and retains its old graph.
    if !a
        .rec
        .bels
        .iter()
        .any(|(bel, _, _, _, _)| bel == pin_entry::PAD_BEL)
    {
        a.rec.add_bel(pin_entry::PAD_BEL, "GENERIC_IOB", 0, 1, 200);
        a.rec.add_bel_output(pin_entry::PAD_BEL, "O", wires[0]);
    } else {
        for (bel, pin, wire, _) in &mut a.rec.belpins {
            if bel == pin_entry::PAD_BEL && pin == "O" {
                *wire = wires[0].into();
            }
        }
    }
    let aliases = ["X0Y1_IOB0", "X0Y1_OPAD0", "X0Y1_OEPAD0"];
    a.rec
        .bels
        .retain(|(name, _, _, _, _)| !aliases.contains(&name.as_str()));
    a.rec
        .belpins
        .retain(|(name, _, _, _)| !aliases.contains(&name.as_str()));

    a.rec.pips.retain(|pip| {
        pip.ty == "GCLK0_ENTRY"
            || (!wires.contains(&pip.src.as_str()) && !wires.contains(&pip.dst.as_str()))
    });
    for (src, dst) in buffer.edges() {
        ensure!(
            a.wires.contains(src) && a.wires.contains(dst),
            "clock-entry corridor wire missing"
        );
        // Nine conservatively bounded hops exceed the vendor's 3.549 ns path.
        a.rec.add_pip(
            format!("{src}.{dst}"),
            "PIN21_CLOCK_ENTRY",
            src,
            dst,
            0.5,
            Some((22, 4, 0)),
        );
    }
    if let Some(route) = crate::clockbram::enable_entry::Pin5::profile(&a.opts)? {
        use crate::clockbram::enable_entry as enable;
        route.configuration(&a.data)?;
        if !a
            .rec
            .bels
            .iter()
            .any(|(bel, _, _, _, _)| bel == enable::PAD_BEL)
        {
            a.rec.add_bel(enable::PAD_BEL, "GENERIC_IOB", 22, 3, 201);
            a.rec.add_bel_output(enable::PAD_BEL, "O", route.wires()[0]);
        }
        for (bel, pin, wire, _) in &mut a.rec.belpins {
            if bel == enable::PAD_BEL && pin == "O" {
                *wire = route.wires()[0].into();
            }
        }
        let aliases = ["X22Y3_IOB1", "X22Y3_OPAD1", "X22Y3_OEPAD1"];
        a.rec
            .bels
            .retain(|(name, _, _, _, _)| !aliases.contains(&name.as_str()));
        a.rec
            .belpins
            .retain(|(name, _, _, _)| !aliases.contains(&name.as_str()));
        a.rec.pips.retain(|pip| {
            pip.ty == "GCLK0_ENTRY"
                || (!route.wires().contains(&pip.src.as_str())
                    && !route.wires().contains(&pip.dst.as_str()))
        });
        for (src, dst) in route.edges() {
            ensure!(
                a.wires.contains(src) && a.wires.contains(dst),
                "enable-entry corridor wire missing"
            );
            a.rec.add_pip(
                format!("{src}.{dst}"),
                route.kind(),
                src,
                dst,
                0.5,
                Some((22, 4, 0)),
            );
        }
    }
    Ok(())
}
