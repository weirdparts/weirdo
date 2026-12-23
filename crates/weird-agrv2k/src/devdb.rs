//! Load the device graph from a devdb directory (`dev_*.csv`).

use crate::device::{Delay, Device, Loc, PortType};
use crate::id::Interner;
use anyhow::{Context as _, Result, bail};
use std::path::Path;

/// Rows of a simple comma-separated file without quoting, header skipped.
fn rows(path: &Path) -> Result<Vec<Vec<String>>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(text
        .lines()
        .skip(1)
        .filter(|l| !l.is_empty())
        .map(|l| l.split(',').map(str::to_string).collect())
        .collect())
}

fn int(field: &str) -> i32 {
    field.trim().parse().unwrap_or(0)
}

/// Load bels, wires, bel pins and pips. Pip delays are the generator's
/// `delay_ns` column as is.
pub fn load(dir: &Path, ids: &mut Interner) -> Result<Device> {
    load_with(dir, ids, |_, _, delay| {
        Ok(delay.parse::<f64>().unwrap_or(0.05) as Delay)
    })
}

/// [`load`], with each pip's delay given by `pip_delay(src_wire, dst_wire,
/// delay_ns_field)`, called once per pip in file order.
pub fn load_with(
    dir: &Path,
    ids: &mut Interner,
    mut pip_delay: impl FnMut(&str, &str, &str) -> Result<Delay>,
) -> Result<Device> {
    let mut dev = Device {
        lut_k: 4,
        ..Default::default()
    };
    for r in rows(&dir.join("dev_meta.csv"))? {
        if r[0] == "lutk" {
            dev.lut_k = r.get(1).map_or(4, |v| v.parse().unwrap_or(4));
        }
    }
    for r in rows(&dir.join("dev_wires.csv"))? {
        if r[0].is_empty() {
            continue;
        }
        let (name, ty) = (ids.intern(&r[0]), ids.intern(&r[1]));
        dev.add_wire(name, ty, int(&r[2]), int(&r[3]));
    }
    for r in rows(&dir.join("dev_bels.csv"))? {
        if r[0].is_empty() {
            continue;
        }
        let (name, ty) = (ids.intern(&r[0]), ids.intern(&r[1]));
        dev.add_bel(
            name,
            ty,
            Loc::new(int(&r[2]), int(&r[3]), int(&r[4])),
            false,
            false,
        );
    }
    for r in rows(&dir.join("dev_belpins.csv"))? {
        if r[0].is_empty() {
            continue;
        }
        let Some(&bel) = ids.lookup(&r[0]).and_then(|id| dev.bel_by_name.get(&id)) else {
            bail!("belpin references unknown bel '{}'", r[0]);
        };
        let Some(&wire) = ids.lookup(&r[2]).and_then(|id| dev.wire_by_name.get(&id)) else {
            bail!("belpin '{}.{}' -> unknown wire '{}'", r[0], r[1], r[2]);
        };
        let dir = match r[3].as_str() {
            "out" => PortType::Out,
            "inout" => PortType::Inout,
            _ => PortType::In,
        };
        let pin = ids.intern(&r[1]);
        dev.add_bel_pin(bel, pin, wire, dir);
    }
    let text = std::fs::read_to_string(dir.join("dev_pips.csv")).context("reading dev_pips.csv")?;
    dev.pips.reserve(text.len() / 72);
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        if f[0].is_empty() {
            continue;
        }
        let src = ids
            .lookup(f[2])
            .and_then(|id| dev.wire_by_name.get(&id))
            .copied();
        let dst = ids
            .lookup(f[3])
            .and_then(|id| dev.wire_by_name.get(&id))
            .copied();
        let (Some(src), Some(dst)) = (src, dst) else {
            bail!("pip '{}' references unknown endpoint", f[0]);
        };
        let delay = pip_delay(f[2], f[3], f.get(4).copied().unwrap_or(""))?;
        let (name, ty) = (ids.intern(f[0]), ids.intern(f[1]));
        dev.add_pip(
            name,
            ty,
            src,
            dst,
            delay,
            Loc::new(int(f[5]), int(f[6]), int(f[7])),
        );
    }
    Ok(dev)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a device database; set AGRV2K_TEST_DEVDB"]
    fn loads_devdb() {
        let dir = std::env::var("AGRV2K_TEST_DEVDB").unwrap();
        let mut ids = Interner::default();
        let t = std::time::Instant::now();
        let dev = load(Path::new(&dir), &mut ids).unwrap();
        eprintln!(
            "{} wires, {} pips, {} bels in {:?}",
            dev.wires.len(),
            dev.pips.len(),
            dev.bels.len(),
            t.elapsed()
        );
        assert!(dev.pips.len() > 400_000);
    }
}
