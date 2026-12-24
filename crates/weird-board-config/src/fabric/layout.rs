use super::*;

pub(super) struct Instance<'a> {
    pub(super) name: &'a str,
    pub(super) module: &'a str,
    pub(super) verilog: &'a str,
    pub(super) inputs: Vec<(&'a str, u32)>,
    pub(super) outputs: Vec<(&'a str, u32)>,
    pub(super) inouts: Vec<(&'a str, u32)>,
    /// Bidirectional ports of the module left without a pin.
    pub(super) unused: Vec<&'a str>,
    /// Inputs that watch another core's pin (`core.pin`), and inputs tied low.
    pub(super) taps: Vec<(&'a str, &'a str)>,
    pub(super) tied: Vec<&'a str>,
    pub(super) slot: Option<usize>,
    pub(super) irq: Option<usize>,
    pub(super) master: bool,
    pub(super) params: Vec<(String, u32)>,
    pub(super) registers: u32,
    pub(super) handle: Handle,
}

const MAX_INTERRUPTS: usize = 4;

/// Bit k for output `chk` and bit 4 + k for input `ink` that has a pin.
pub(super) fn timer_lanes(library: &Library, pins: &BTreeMap<String, String>) -> u32 {
    library
        .outputs
        .iter()
        .chain(library.inputs)
        .enumerate()
        .filter(|(_, port)| pins.contains_key(**port))
        .fold(0, |mask, (bit, _)| mask | 1 << bit)
}

pub(super) fn address_bits(registers: u32) -> u32 {
    registers.next_power_of_two().trailing_zeros().max(1)
}

pub(super) fn instances(fabric: &Fabric) -> Result<Vec<Instance<'_>>> {
    ensure!(
        !fabric.cores.is_empty(),
        "[fabric] needs at least one core under [fabric.cores]"
    );
    check_clock(fabric)?;
    let clock_hz = core_hz(fabric);
    let mut used = BTreeMap::new();
    if fabric.external_clock.is_some() {
        used.insert(21, "external clock");
        if fabric
            .external_clock
            .as_ref()
            .is_some_and(|clock| clock.enable.is_some())
        {
            used.insert(5, "external clock enable");
        } else if fabric
            .external_clock
            .as_ref()
            .is_some_and(|c| c.second.is_some())
        {
            used.insert(5, "second external clock");
        }
    }
    // Assign both independent address spaces in core name order, once for
    // the Verilog decoder and the corresponding Rust handles.
    let mut slots = 0usize..;
    let mut lines = 0usize..;
    for (name, core) in &fabric.cores {
        let analog = ANALOG_PINS
            .iter()
            .find(|(kind, _)| core.core.as_deref() == Some(*kind));
        if let Some((_, pin)) = analog
            && let Some(other) = used.insert(package_pin(pin)?, name.as_str())
        {
            bail!("fabric cores {other} and {name} both use pin {pin}");
        }
    }
    let mut out = Vec::new();
    for (name, core) in &fabric.cores {
        ensure!(
            port_name(name) && !RUST_KEYWORDS.contains(&name.as_str()),
            "fabric core names must be lowercase Rust identifiers: {name}"
        );
        let mut pins = |ports, taps| assign(name, ports, taps, &mut used);
        let instance = match (&core.core, &core.source) {
            (Some(kind), None) => {
                ensure!(
                    !core.master,
                    "fabric core {name}: only a project module can master the bus"
                );
                let library = LIBRARY.iter().find(|l| l.name == kind).with_context(|| {
                    format!(
                        "fabric core {name}: unknown library core {kind}; available: {}",
                        LIBRARY
                            .iter()
                            .map(|l| l.name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })?;
                ensure!(
                    core.module.is_none()
                        && core.verilog.is_none()
                        && core.registers == 0
                        && core.inputs.is_empty()
                        && core.outputs.is_empty()
                        && core.inouts.is_empty()
                        && !core.interrupt,
                    "fabric core {name}: a library core takes only `pins` and `params`"
                );
                let ports: BTreeSet<&str> = library
                    .inputs
                    .iter()
                    .chain(library.outputs)
                    .chain(library.inouts)
                    .copied()
                    .collect();
                let given: BTreeSet<&str> = core.pins.keys().map(String::as_str).collect();
                if let Handle::Uart(_) = library.handle {
                    ensure!(
                        given.is_superset(&BTreeSet::from(["tx", "rx"])) && given.is_subset(&ports),
                        "fabric core {name}: `{kind}` needs pins `tx` and `rx`, and takes `cts` and `rts`"
                    );
                } else if library.optional_pins {
                    ensure!(
                        !given.is_empty() && given.is_subset(&ports),
                        "fabric core {name}: `{kind}` takes one or more of the pins: {}",
                        ports.into_iter().collect::<Vec<_>>().join(", ")
                    );
                } else {
                    ensure!(
                        given == ports,
                        "fabric core {name}: `{kind}` needs pins for exactly: {}",
                        ports.into_iter().collect::<Vec<_>>().join(", ")
                    );
                }
                let scope = library.handle == Handle::Scope;
                let taps: Vec<(&str, &str)> = core
                    .pins
                    .iter()
                    .filter(|(_, pin)| scope && pin.contains('.'))
                    .map(|(port, pin)| (port.as_str(), pin.as_str()))
                    .collect();
                let assigned = pins(&core.pins, scope)?;
                let tied: Vec<&str> = if scope || library.handle == Handle::FabricSpi {
                    library
                        .inputs
                        .iter()
                        .filter(|port| !core.pins.contains_key(**port))
                        .copied()
                        .collect()
                } else {
                    Vec::new()
                };
                let mut params = Vec::new();
                for (param, value) in &core.params {
                    ensure!(
                        library.params.contains(&param.as_str()),
                        "fabric core {name}: `{kind}` has no parameter {param}"
                    );
                    ensure!(*value != 0, "fabric core {name}: {param} must not be 0");
                    ensure!(
                        kind != "cmp0" || *value <= 2,
                        "fabric core {name}: `cmp0` has units 1 and 2"
                    );
                    params.push((param.to_uppercase(), *value));
                }
                if library.clock_param {
                    params.push(("CLOCK_HZ".into(), clock_hz));
                }
                if let Handle::Port(_) = library.handle {
                    for bit in 0..library.outputs.len() {
                        ensure!(
                            !(core.pins.contains_key(&format!("o{bit}"))
                                && core.pins.contains_key(&format!("i{bit}"))),
                            "fabric core {name}: bit {bit} is either `o{bit}` or `i{bit}`, not both"
                        );
                    }
                }
                if let Handle::Timer(_) | Handle::Uart(_) | Handle::Port(_) | Handle::ExtInt =
                    library.handle
                {
                    params.push(("USED".into(), timer_lanes(library, &core.pins)));
                }
                Instance {
                    name,
                    module: library.module,
                    verilog: library.verilog,
                    inputs: assigned
                        .iter()
                        .filter(|(port, _)| library.inputs.contains(port))
                        .copied()
                        .collect(),
                    outputs: assigned
                        .iter()
                        .filter(|(port, _)| library.outputs.contains(port))
                        .copied()
                        .collect(),
                    inouts: assigned
                        .iter()
                        .filter(|(port, _)| library.inouts.contains(port))
                        .copied()
                        .collect(),
                    unused: library
                        .inouts
                        .iter()
                        .filter(|port| !core.pins.contains_key(**port))
                        .copied()
                        .collect(),
                    taps,
                    tied,
                    slot: (library.registers != 0).then(|| slots.next().unwrap()),
                    irq: library.interrupt.then(|| lines.next().unwrap()),
                    master: false,
                    params,
                    registers: library.registers,
                    handle: library.handle,
                }
            }
            (None, Some(_)) => {
                let module = core
                    .module
                    .as_deref()
                    .with_context(|| format!("fabric core {name}: `source` needs `module`"))?;
                ensure!(
                    crate::identifier(module) && !module.contains('-') && module != "top",
                    "fabric core {name}: invalid module name {module}"
                );
                ensure!(
                    core.pins.is_empty(),
                    "fabric core {name}: a project module names its pins under `inputs`, `outputs` and `inouts`"
                );
                ensure!(
                    core.registers <= MAX_REGISTERS,
                    "fabric core {name}: at most {MAX_REGISTERS} registers"
                );
                let mut names = BTreeSet::new();
                for port in core
                    .inputs
                    .keys()
                    .chain(core.outputs.keys())
                    .chain(core.inouts.keys())
                {
                    ensure!(
                        port_name(port)
                            && !(port == "clk2"
                                && fabric
                                    .external_clock
                                    .as_ref()
                                    .is_some_and(|c| c.second.is_some()))
                            && port != "irq"
                            && !port.starts_with("m_h"),
                        "fabric core {name}: invalid port name {port}"
                    );
                    ensure!(
                        names.insert(port),
                        "fabric core {name}: port {port} is listed twice"
                    );
                }
                let mut params = Vec::new();
                for (param, value) in &core.params {
                    ensure!(
                        crate::identifier(param) && !param.contains('-'),
                        "fabric core {name}: invalid parameter name {param}"
                    );
                    params.push((param.to_uppercase(), *value));
                }
                Instance {
                    name,
                    module,
                    verilog: core.verilog.as_deref().with_context(|| {
                        format!("fabric core {name}: source was not read; resolve the project")
                    })?,
                    inputs: pins(&core.inputs, false)?,
                    outputs: pins(&core.outputs, false)?,
                    inouts: pins(&core.inouts, false)?,
                    unused: Vec::new(),
                    taps: Vec::new(),
                    tied: Vec::new(),
                    slot: (core.registers != 0).then(|| slots.next().unwrap()),
                    irq: core.interrupt.then(|| lines.next().unwrap()),
                    master: core.master,
                    params,
                    registers: core.registers,
                    handle: if core.registers == 0 {
                        Handle::Core
                    } else {
                        Handle::Registers(core.registers)
                    },
                }
            }
            _ => bail!("fabric core {name}: set exactly one of `core` and `source`"),
        };
        out.push(instance);
    }
    if fabric.external_clock.is_some() {
        ensure!(
            out.iter().all(|instance| instance.handle == Handle::Usb
                || fabric.cores[instance.name].source.is_some()
                    && instance.slot.is_none()
                    && !instance.master
                    && instance.irq.is_none()),
            "external_clock only works with usb0 and your own cores, without registers, a bus master or an interrupt"
        );
    }
    // After the others, so that recording doesn't move their addresses.
    let captured = capture::signals(fabric)?;
    if !captured.is_empty() {
        out.push(capture::instance(fabric, &captured, slots.next().unwrap())?);
    }
    ensure!(
        slots.start <= MAX_BUS_CORES,
        "at most {MAX_BUS_CORES} fabric cores can have registers, and [fabric.capture] counts as one"
    );
    for library in LIBRARY {
        ensure!(
            !matches!(
                library.handle,
                Handle::Uart(_)
                    | Handle::Spi(_)
                    | Handle::I2c(_)
                    | Handle::Usb
                    | Handle::Timer(_)
                    | Handle::Port(_)
                    | Handle::ExtInt
                    | Handle::Can
                    | Handle::Mac
            ) || out.iter().filter(|i| i.handle == library.handle).count() <= 1,
            "the processor has one of each peripheral; use a single `{}` core",
            library.name
        );
    }
    // GPTIMER0 to GPTIMER4 reach pins over GPIO1 to GPIO3's lanes.
    for (port, timers) in [(1, [0, 1]), (2, [2, 3]), (3, [4, 4])] {
        ensure!(
            !(out.iter().any(|i| i.handle == Handle::Port(port))
                && out
                    .iter()
                    .any(|i| matches!(i.handle, Handle::Timer(t) if timers.contains(&t)))),
            "`gpio{port}` shares its lanes with `gptimer{}`; use one or the other",
            timers[0]
        );
    }
    ensure!(
        out.iter().filter(|i| i.master).count() <= 1,
        "at most one fabric core can master the processor's bus"
    );
    for instance in &out {
        for (port, tap) in &instance.taps {
            let (core, pin) = tap.split_once('.').unwrap_or_default();
            let watched = out.iter().find(|i| i.name == core).with_context(|| {
                format!(
                    "fabric core {}: {port} watches {tap}, but there is no core {core}",
                    instance.name
                )
            })?;
            ensure!(
                watched
                    .inputs
                    .iter()
                    .chain(&watched.outputs)
                    .chain(&watched.inouts)
                    .any(|(p, _)| *p == pin),
                "fabric core {}: {port} watches {tap}, but core {core} has no pin {pin}",
                instance.name
            );
        }
    }
    ensure!(
        lines.start <= MAX_INTERRUPTS,
        "at most {MAX_INTERRUPTS} fabric cores can interrupt the processor"
    );
    for (setting, pins) in pad_settings(fabric) {
        for pin in pins {
            package_pin(pin).with_context(|| format!("fabric {setting}"))?;
        }
    }
    let mut modules = BTreeMap::new();
    for instance in &out {
        if let Some(other) = modules.insert(instance.module, instance.verilog) {
            ensure!(
                other == instance.verilog,
                "module {} is defined by two different sources",
                instance.module
            );
        }
    }
    Ok(out)
}
