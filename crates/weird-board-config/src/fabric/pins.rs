use super::*;

/// Package pin number of a board pin name usable by the fabric.
pub(super) fn package_pin(name: &str) -> Result<u32> {
    match name {
        "U0_TX" => return Ok(20),
        "U0_RX" => return Ok(21),
        _ => {}
    }
    ensure!(
        crate::ag32::QFN32_PINS.contains(&name),
        "{name} is not a fabric pin of this package; use IO1, IO5, IO7 to IO14, IO18, IO19, IO26 to IO29, IO31, U0_TX or U0_RX"
    );
    Ok(name[2..].parse()?)
}

/// Core names become fields of the generated `Fabric`.
pub(super) const RUST_KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

pub(super) fn port_name(name: &str) -> bool {
    crate::identifier(name)
        && !name.contains('-')
        && name.as_bytes()[0].is_ascii_lowercase()
        && name != "clk"
        && !name.starts_with("bus_")
}

/// Board pins of `ports`, claimed for core `name`. With `taps`, `core.pin`
/// references to other cores' pins are skipped (a scope watches them).
pub(super) fn assign<'a>(
    name: &'a str,
    ports: &'a BTreeMap<String, String>,
    taps: bool,
    used: &mut BTreeMap<u32, &'a str>,
) -> Result<Vec<(&'a str, u32)>> {
    let mut list = Vec::new();
    for (port, pin) in ports {
        if taps && pin.contains('.') {
            continue;
        }
        let number = package_pin(pin).with_context(|| format!("fabric core {name}"))?;
        if let Some(other) = used.insert(number, name) {
            bail!("fabric cores {other} and {name} both use pin {pin}");
        }
        list.push((port.as_str(), number));
    }
    Ok(list)
}

/// The pad settings and their pins, `pull_ups` first.
pub(super) fn pad_settings(fabric: &Fabric) -> [(&'static str, &Vec<String>); 5] {
    [
        ("pull_ups", &fabric.pull_ups),
        ("slow_slew", &fabric.slow_slew),
        ("open_drain", &fabric.open_drain),
        ("low_drive", &fabric.low_drive),
        ("bus_hold", &fabric.bus_hold),
    ]
}
