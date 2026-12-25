use super::*;

/// The top-level port the PCF puts on a board pin.
fn port_of(pcf: &str, pin: &str) -> Result<String> {
    let number = package_pin(pin)?;
    pcf.lines()
        .find_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let port = words.next()?;
            (words.next()? == format!("PIN_{number}")).then(|| port.to_string())
        })
        .with_context(|| format!("[fabric.timing] names pin {pin}, which no core uses"))
}

/// Registers of a library `pwm` core that take only writes, which land on two
/// clocks, or values with two clocks to settle; the build gives them two.
pub(super) const PWM_MULTICYCLE: &[&str] = &[
    "period",
    "high",
    "enable",
    "p_load",
    "h_load",
    "p_hi_less",
    "h_hi_less",
    "hi_less",
    "hl_hi_less",
    "hi_one",
    "hl_hi_one",
    "wdata",
];

/// `[fabric.timing]` in the names the build uses.
pub(super) struct Exceptions {
    pub(super) multicycle: BTreeMap<String, u32>,
    pub(super) false_paths: Vec<String>,
    pub(super) paths: Vec<TimingPath>,
    pub(super) input_delay_ns: BTreeMap<String, f64>,
    pub(super) output_delay_ns: BTreeMap<String, f64>,
}

/// A rule of `[fabric.timing]` about the clocks that data may take, in the
/// names that the project uses.
#[derive(Clone, Debug, PartialEq)]
pub struct TimingRule {
    /// Every register, unless the rule names some.
    pub from: Option<String>,
    pub to: String,
    /// `None` if the path is not timed.
    pub clocks: Option<u32>,
}

pub fn timing_rules(fabric: &Fabric) -> Vec<TimingRule> {
    let t = &fabric.timing;
    let to = |to: &String, clocks| TimingRule {
        from: None,
        to: to.clone(),
        clocks,
    };
    let multicycle = t.multicycle.iter().map(|(name, &n)| to(name, Some(n)));
    let paths = t.paths.iter().map(|path| TimingRule {
        from: Some(path.from.clone()),
        to: path.to.clone(),
        clocks: path.multicycle,
    });
    multicycle
        .chain(t.false_paths.iter().map(|name| to(name, None)))
        .chain(paths)
        .collect()
}

pub(super) fn timing(fabric: &Fabric, pcf: &str) -> Result<Exceptions> {
    let t = &fabric.timing;
    let instance = |name: &String| -> Result<String> {
        let core = name.split('.').next().unwrap_or(name);
        ensure!(
            fabric.cores.contains_key(core),
            "[fabric.timing] names core {core}, which is not under [fabric.cores]"
        );
        let word = |c: char| c.is_ascii_alphanumeric() || "_$[]".contains(c);
        ensure!(
            name.split('.')
                .all(|part| !part.is_empty() && part.chars().all(word)),
            "[fabric.timing] {name} is not a core or a register in one, such as {core}.count"
        );
        Ok(format!("core_{name}"))
    };
    let mut multicycle = BTreeMap::new();
    for (name, &cycles) in &t.multicycle {
        ensure!(
            cycles >= 1,
            "[fabric.timing] multicycle for {name} must be at least 1"
        );
        multicycle.insert(instance(name)?, cycles);
    }
    let false_paths = t.false_paths.iter().map(instance).collect::<Result<_>>()?;
    let mut path_pairs = BTreeSet::new();
    let paths = t
        .paths
        .iter()
        .map(|p| -> Result<TimingPath> {
            ensure!(
                p.false_path != p.multicycle.is_some(),
                "[fabric.timing.paths] requires exactly one of multicycle or false_path"
            );
            ensure!(
                p.multicycle.is_none_or(|n| n >= 1),
                "[fabric.timing.paths] multicycle must be at least 1"
            );
            ensure!(
                path_pairs.insert((p.from.clone(), p.to.clone())),
                "[fabric.timing.paths] duplicates {} -> {}",
                p.from,
                p.to
            );
            Ok(TimingPath {
                from: instance(&p.from)?,
                to: instance(&p.to)?,
                multicycle: p.multicycle,
                false_path: p.false_path,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let pins = |delays: &BTreeMap<String, f64>| -> Result<BTreeMap<String, f64>> {
        delays
            .iter()
            .map(|(pin, &ns)| {
                ensure!(
                    ns.is_finite() && ns >= 0.0,
                    "[fabric.timing] delay for {pin} must be a non-negative number of ns"
                );
                Ok((port_of(pcf, pin)?, ns))
            })
            .collect()
    };
    Ok(Exceptions {
        multicycle,
        false_paths,
        paths,
        input_delay_ns: pins(&t.input_delay_ns)?,
        output_delay_ns: pins(&t.output_delay_ns)?,
    })
}
