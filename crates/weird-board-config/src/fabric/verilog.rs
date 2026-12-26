use super::*;

/// Wrapper lines for a core with `master = true`.
const MASTER_PORT: &str = include_str!("../../fabric/master_port.v");
/// The system-clock side of the port for a master core.
const MASTER_BRIDGE: &str = include_str!("../../fabric/master_bridge.v");
/// The master core's side of that port.
const MASTER_CDC: &str = include_str!("../../fabric/master_cdc.v");
/// The cores' side of the bus bridge when the cores run on the slower clock.
const BUS_CDC: &str = include_str!("../../fabric/bus_cdc.v");

/// A project file's lines in the generated Verilog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub path: String,
    /// Whether it went in `system_verilog` instead.
    pub system: bool,
    /// Its first line, counted from 1.
    pub line: usize,
    pub lines: usize,
    /// The line of the project file that it starts with.
    pub from: usize,
}

/// Verilog put together from files of the project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub verilog: String,
    /// The project's `.sv` files, which Yosys reads as SystemVerilog. Empty
    /// when it has none.
    pub system_verilog: String,
    /// Where each project file went.
    pub parts: Vec<Part>,
}

/// What the open toolchain builds: the Verilog and its pin constraints.
#[derive(Debug, PartialEq)]
pub struct Design {
    pub code: Bundle,
    /// Warnings about the project's VHDL, such as `fabric/a.vhd:3: warning: ...`.
    pub warnings: Vec<String>,
    pub pcf: String,
    /// Package pins with the weak pull-up on, as the toolchain takes them.
    pub pull_ups: String,
    /// Package pins by pad setting (`slow_slew`, `open_drain`, `low_drive`,
    /// `bus_hold`), for settings that name any.
    pub pads: BTreeMap<&'static str, Vec<String>>,
    /// The image must carry the 60 MHz USB clock.
    pub usb: bool,
    /// Fabric and system clock in megahertz.
    pub clock_mhz: u32,
    /// Rate to time the fabric at, when its cores run below `clock_mhz`.
    pub timing_mhz: Option<u32>,
    /// Maximum external clock rate for the bounded PIN21 profile.
    pub pin_clock_hz: Option<u32>,
    /// Gate enable from the qualified IO5 pad.
    pub pin_enable5: bool,
    /// IO5 clocks an independent set of registers or one split RAM port.
    pub pin_clock5: bool,
    /// Optional independent IO5 burst limit for timing and cache identity.
    pub pin_clock2_hz: Option<u32>,
    /// Seconds each place-and-route attempt may take.
    pub route_seconds: u32,
    /// Pack for size (see [`Fabric::dense`]).
    pub dense: bool,
    /// Adders use LUTs (see [`Fabric::lut_adders`]).
    pub lut_adders: bool,
    /// See [`Fabric::allow_timing_failure`].
    pub allow_timing_failure: bool,
    /// The PLL runs from the RC oscillator instead of the crystal.
    pub oscillator: bool,
    /// The bus bridge takes the processor's lanes into registers first, so
    /// only its first few stages need to sit by the lanes.
    pub registered_lanes: bool,
    /// Top-level instances whose registers run on the cores' clock (PLL
    /// output 3, `timing_mhz`) when that differs from `clock_mhz`.
    pub core_instances: Vec<String>,
    /// Instances whose registers may take this many clocks.
    pub multicycle: BTreeMap<String, u32>,
    /// Instances whose registers are not timed.
    pub false_paths: Vec<String>,
    /// Source/destination exceptions using resolved core instance names.
    pub paths: Vec<TimingPath>,
    /// Top-level input ports and their delay after the clock, ns.
    pub input_delay_ns: BTreeMap<String, f64>,
    /// Top-level output ports and their delay before the clock, ns.
    pub output_delay_ns: BTreeMap<String, f64>,
}

impl std::ops::Deref for Design {
    type Target = Bundle;
    fn deref(&self) -> &Bundle {
        &self.code
    }
}

impl Bundle {
    /// The Verilog under the names the build request gives it.
    pub fn files(&self) -> Vec<(&'static str, &str)> {
        let mut files = vec![("top.v", self.verilog.as_str())];
        if !self.system_verilog.is_empty() {
            files.push(("top.sv", &self.system_verilog));
        }
        files
    }

    /// The project file and line that `line` of one of the [`files`](Self::files) came from.
    pub fn locate(&self, file: &str, line: usize) -> Option<(&str, usize)> {
        let part = self.parts.iter().find(|part| {
            part.system == file.ends_with(".sv")
                && (part.line..part.line + part.lines).contains(&line)
        })?;
        Some((&part.path, line - part.line + part.from))
    }

    fn add(&mut self, file: &sources::Text) {
        let system = is_system(&file.path);
        let into = if system {
            &mut self.system_verilog
        } else {
            &mut self.verilog
        };
        let first = into.lines().count() + 1;
        for (n, (path, line)) in file.lines.iter().enumerate() {
            match self.parts.last_mut() {
                Some(part) if n > 0 && part.path == *path && part.from + part.lines == *line => {
                    part.lines += 1;
                }
                _ => self.parts.push(Part {
                    path: path.clone(),
                    system,
                    line: first + n,
                    lines: 1,
                    from: *line,
                }),
            }
        }
        into.push_str(&file.text);
        // One file's choice must not reach the next.
        if file.text.contains("`default_nettype") {
            into.push_str("`default_nettype wire\n");
        }
    }
}

/// A file and the ones it uses, with assertions that the FPGA tools can prove.
pub fn formal(sources: &mut Sources, path: &str) -> Result<Bundle> {
    let mut code = Bundle::default();
    for text in sources.formal(path)? {
        code.add(&text);
    }
    Ok(code)
}

/// The same for a core, with its module and its parameters.
pub fn formal_core(
    sources: &mut Sources,
    name: &str,
    core: &Core,
) -> Result<(Bundle, String, BTreeMap<String, u32>)> {
    let source = core
        .source
        .as_deref()
        .context("not the project's own core")?;
    let path = plain(&source.to_string_lossy());
    let Some((_, root)) = core.entity(name) else {
        let module = core.module.as_deref().unwrap_or(name);
        let params = core.params.clone();
        return Ok((formal(sources, &path)?, module.to_owned(), params));
    };
    let code = sources.formal_core(&path, &root)?;
    let module = sources.module(&root).context("the core has no module")?;
    let mut bundle = Bundle::default();
    for text in code {
        bundle.add(&text);
    }
    Ok((bundle, module.name.clone(), BTreeMap::new()))
}

/// The circuit of a module of `path`, as a build reads it, and the module's
/// name there. `simulated` are the files of a testbench that uses it.
pub fn circuit(
    sources: &mut Sources,
    path: &str,
    module: &str,
    simulated: &Sources,
) -> Result<(Bundle, String)> {
    let mut code = Bundle::default();
    let root = simulated.origin(module);
    if let Some(root) = &root {
        sources.want(path, root);
    }
    for text in sources.circuit(&[path.to_owned()])? {
        code.add(&text);
    }
    let own = root.and_then(|root| Some(sources.module(&root)?.name.clone()));
    Ok((code, own.unwrap_or_else(|| module.to_owned())))
}

/// A message with the entities of the modules that VHDL became.
fn entities(message: String, files: &[&mut String]) -> String {
    let heads = files
        .iter()
        .flat_map(|file| file.split("(* entity = \"").skip(1));
    heads.fold(message, |message, head| {
        let mut names = head
            .split(['"', ' ', '(', ';'])
            .filter(|word| !word.is_empty());
        let (Some(entity), Some(module)) = (names.next(), names.nth(2)) else {
            return message;
        };
        message.replace(&format!("module {module} "), &format!("entity {entity} "))
    })
}

pub fn design(fabric: &Fabric) -> Result<Design> {
    let mut instances = instances(fabric)?;
    let (mut texts, modules, warnings) = fabric.texts()?;
    for instance in &mut instances {
        // Generics made a module of its own, which has their values.
        if let Some(module) = modules.get(instance.name) {
            instance.module = &module.name;
            instance.params.clear();
        }
    }
    let usb = instances.iter().any(|i| i.handle == Handle::Usb);
    if fabric.external_clock.is_some() {
        // The USB core only keeps the PLL running, which a pin clock leaves on.
        instances.retain(|i| i.handle != Handle::Usb);
        ensure!(
            !instances.is_empty(),
            "[fabric] external_clock needs a core of your own"
        );
    }
    let bus: Vec<_> = instances
        .iter()
        .filter_map(|i| i.slot.map(|slot| (slot, i)))
        .collect();
    let system_mhz = clock_hz(fabric) / 1_000_000;
    ensure!(
        (bus.is_empty() && !instances.iter().any(|i| i.master)) || system_mhz <= BUS_MAX_MHZ,
        "[fabric] clock_mhz = {system_mhz}: cores the processor reaches over its bus (registers or `master = true`) work up to {BUS_MAX_MHZ} MHz"
    );
    let split = fabric.external_clock.is_none() && core_hz(fabric) != clock_hz(fabric);
    let mut verilog = String::new();
    let mut seen = BTreeSet::new();
    for instance in &instances {
        let own = fabric
            .cores
            .get(instance.name)
            .is_some_and(|core| core.source.is_some());
        if !own && seen.insert(instance.module) {
            writeln!(verilog, "{}", instance.verilog.trim_end())?;
        }
    }
    let mut captured = capture::signals(fabric)?;
    let first = captured.iter().filter(|signal| !signal.control).count();
    let system: Vec<bool> = texts.iter().map(|file| is_system(&file.path)).collect();
    let mut files: Vec<&mut String> = texts.iter_mut().map(|file| &mut file.text).collect();
    // The wires that take the place of a pin.
    let mut pins = BTreeMap::new();
    for (n, signal) in captured[first..].iter_mut().enumerate() {
        let Some(instance) = instances.iter().find(|i| i.name == signal.core) else {
            continue;
        };
        let own = fabric.cores[signal.core].source.is_some();
        if own && !control::outside(&files, instance.module, signal) {
            continue;
        }
        // The circuit reads an inout as `sda_in`.
        let inout = if own {
            signal.name.strip_suffix("_in")
        } else {
            Some(signal.name)
        };
        // VHDL doesn't tell capitals from small letters.
        let inputs = instance
            .inputs
            .iter()
            .map(|(port, _)| (*port, Some(signal.name)));
        let inouts = instance.inouts.iter().map(|(port, _)| (*port, inout));
        signal.pin = inputs
            .chain(inouts)
            .find(|(port, name)| name.is_some_and(|name| port.eq_ignore_ascii_case(name)))
            .map(|(port, _)| port);
        let pin = signal.pin.with_context(|| {
            let why = match own {
                true if signal.name.eq_ignore_ascii_case("clk")
                    || signal.name.starts_with("bus_") =>
                {
                    "It comes from the processor."
                }
                true => "It isn't connected to a pin.",
                false => "Only pins that a library core reads can be set.",
            };
            format!(
                "[fabric.capture] can't set {}.{}. {why}",
                signal.core, signal.name
            )
        })?;
        pins.insert(format!("in_{}_{pin}", signal.core), n);
    }
    let tapped: Vec<_> = captured
        .iter()
        .enumerate()
        .filter(|(_, signal)| fabric.cores[signal.core].source.is_some())
        .filter_map(|(n, signal)| {
            let instance = instances.iter().find(|i| i.name == signal.core)?;
            Some((n, instance.module, signal))
        })
        .collect();
    let shown = |n: usize| {
        let capture = fabric.capture.as_ref().unwrap();
        capture
            .signals
            .iter()
            .chain(&capture.controls)
            .nth(n)
            .unwrap()
            .clone()
    };
    let set: Vec<_> = tapped
        .iter()
        .filter(|(_, _, signal)| signal.control)
        .map(|&(n, module, signal)| (n - first, module, signal))
        .collect();
    let led = control::set(&mut files, &system, &set, &|n| shown(first + n))
        .and_then(|()| capture::tap(&mut files, &tapped, &shown));
    led.map_err(|error| anyhow::anyhow!(entities(format!("{error:#}"), &files)))?;
    let mut code = Bundle {
        verilog,
        ..Bundle::default()
    };
    for file in &texts {
        code.add(file);
    }
    let Bundle {
        mut verilog,
        system_verilog,
        parts,
    } = code;
    // With core_mhz unlike the system clock the cores run on PLL output 3, a
    // second global clock line; the build tags their registers. Requests
    // cross between the clocks through handshakes that hold their data.
    let mut core_instances: Vec<String> = Vec::new();
    if split {
        core_instances.extend(instances.iter().map(|i| format!("core_{}", i.name)));
        if !bus.is_empty() {
            writeln!(verilog, "{}", BUS_CDC.trim_end())?;
            core_instances.push("weird_bus_cdc".into());
        }
        if instances.iter().any(|i| i.master) {
            core_instances.push("weird_master_cdc".into());
        }
    }
    if instances.iter().any(|i| i.master) {
        writeln!(verilog, "{}", MASTER_CDC.trim_end())?;
    }
    if !bus.is_empty() {
        writeln!(
            verilog,
            "{}",
            include_str!("../../fabric/ahb_port.v").trim_end()
        )?;
    }
    let mut ports = Vec::new();
    let pin_clock5 = fabric
        .external_clock
        .as_ref()
        .is_some_and(|c| c.second.is_some());
    if fabric.external_clock.is_some() {
        ports.push("input wire pin_clock".to_owned());
        if fabric
            .external_clock
            .as_ref()
            .is_some_and(|clock| clock.enable.is_some())
        {
            ports.push("input wire pin_clock_enable".to_owned());
        } else if pin_clock5 {
            ports.push("input wire pin_clock2".to_owned());
        }
    } else if bus.is_empty() {
        ports.push("input wire clk".to_owned());
    }
    let mut pcf = String::new();
    if fabric.external_clock.is_some() {
        writeln!(pcf, "set_io pin_clock PIN_21")?;
        if fabric
            .external_clock
            .as_ref()
            .is_some_and(|clock| clock.enable.is_some())
        {
            writeln!(pcf, "set_io pin_clock_enable PIN_5")?;
        } else if pin_clock5 {
            writeln!(pcf, "set_io pin_clock2 PIN_5")?;
        }
    }
    for instance in &instances {
        for (direction, list) in [
            ("input", &instance.inputs),
            ("output", &instance.outputs),
            ("inout", &instance.inouts),
        ] {
            for (port, pin) in list {
                ports.push(format!("{direction} wire {}_{port}", instance.name));
                writeln!(pcf, "set_io {}_{port} PIN_{pin}", instance.name)?;
            }
        }
    }
    writeln!(
        verilog,
        "(* top *) module top(\n  {}\n);",
        ports.join(",\n  ")
    )?;
    if fabric.external_clock.is_some() {
        let enable = if fabric
            .external_clock
            .as_ref()
            .is_some_and(|clock| clock.enable.is_some())
        {
            ".ENA(pin_clock_enable), "
        } else {
            ""
        };
        writeln!(
            verilog,
            "  wire clk;\n  AG32_PIN_CLKBUF0 external_clock_buffer(.I(pin_clock), {enable}.CLK(clk));"
        )?;
        if pin_clock5 {
            writeln!(
                verilog,
                "  wire clk2;\n  (* keep *) AG32_PIN_CLKBUF1 second_clock_buffer(.I(pin_clock2), .CLK(clk2));"
            )?;
        }
    }
    if !bus.is_empty() {
        // Up to WAITLESS_BUS_HZ a transfer takes one data phase: the address
        // phase is registered, the write lands and the read is answered in the
        // data phase that follows. The processor's side of these paths is not
        // in the fabric's timing analysis, and at 72 MHz reads and writes
        // already failed on the board, so faster designs add wait states: the
        // read is registered and the write lands a clock later, and HREADYOUT
        // rises a clock after that. Read data reaches the processor later than
        // HREADYOUT does, so raising both on one edge failed whenever the
        // period fell between the two delays (112 to 136 MHz on one image).
        // The lanes' processor side is outside the timing analysis, and one
        // build latched the address a transfer late, so the request is taken
        // from registered copies of the lanes a clock after its address phase.
        let waited = split || clock_hz(fabric) > WAITLESS_BUS_HZ;
        verilog.push_str(if waited {
            include_str!("../../fabric/ahb_waited.v")
        } else {
            include_str!("../../fabric/ahb_direct.v")
        });
        verilog.push_str(include_str!("../../fabric/ahb_slave.v"));
        // With split clocks the request is taken at the system clock, beside
        // the processor's lanes, and handed to the cores' clock through a
        // toggle and two resynchronizing registers each way (bus_cdc.v).
        // HREADYOUT rises once the answer is back, three system clocks after
        // the read data settles.
        verilog.push_str(if split {
            include_str!("../../fabric/bus_split.v")
        } else if waited {
            include_str!("../../fabric/bus_waited.v")
        } else {
            include_str!("../../fabric/bus_direct.v")
        });
        for (_, instance) in &bus {
            writeln!(verilog, "  wire [31:0] rdata_{};", instance.name)?;
        }
        verilog.push_str(if waited {
            "  assign bus_mux ="
        } else {
            "  assign hrdata ="
        });
        for (index, instance) in &bus {
            write!(
                verilog,
                " bus_core == 3'd{index} ? rdata_{} :",
                instance.name
            )?;
        }
        verilog.push_str(" 32'd0;\n");
    }
    // Every input pad goes through one LUT. The toolchain has a special shape
    // for a pad that feeds a register directly, and placement can break it.
    for instance in &instances {
        for (port, _) in instance.inputs.iter().chain(&instance.inouts) {
            let name = format!("{}_{port}", instance.name);
            writeln!(
                verilog,
                "  wire in_{name};\n  (* keep *) LUT #(.K(4), .INIT(16'haaaa)) buffer_{name}(.I({{3'b000, {name}}}), .Q(in_{name}));"
            )?;
        }
        // A bidirectional pin is driven only while its core enables it.
        for (port, _) in &instance.inouts {
            let name = format!("{}_{port}", instance.name);
            writeln!(
                verilog,
                "  wire out_{name}, oe_{name};\n  assign {name} = oe_{name} ? out_{name} : 1'bz;"
            )?;
        }
    }
    if instances.iter().any(|i| i.master) {
        verilog.push_str(MASTER_PORT);
        verilog.push_str(MASTER_BRIDGE);
    }
    // Interrupt lines 0 to 3, in name order: machine interrupts 16 to 19.
    for instance in &instances {
        let Some(line) = instance.irq else { continue };
        writeln!(
            verilog,
            "  wire irq_{0};\n  MCU_IRQ{line} interrupt_{line}(.DOUT(irq_{0}));",
            instance.name
        )?;
    }
    let (wires, mut taps) = capture::wires(fabric, &captured, &instances);
    if !captured.is_empty() {
        verilog.push_str(&wires);
    }
    for instance in &instances {
        let mut connections = vec![".clk(clk)".to_owned()];
        connections.extend(taps.remove(instance.name).unwrap_or_default());
        if pin_clock5 {
            connections.push(".clk2(clk2)".to_owned());
        }
        if instance.master {
            for port in [
                "haddr", "htrans", "hwrite", "hsize", "hburst", "hwdata", "hrdata", "hready",
                "hresp",
            ] {
                connections.push(format!(".m_{port}(mc_{port})"));
            }
        }
        if let Some(index) = instance.slot {
            connections.push(format!(".bus_we(bus_write & (bus_core == 3'd{index}))"));
            connections.push(format!(
                ".bus_addr(bus_addr[{}:0])",
                address_bits(instance.registers) - 1
            ));
            connections.push(".bus_wdata(wdata)".into());
            connections.push(format!(".bus_rdata(rdata_{})", instance.name));
        }
        let input = |port: &str| {
            let wire = format!("in_{}_{port}", instance.name);
            match pins.get(&wire) {
                Some(n) => format!("{}{n}", control::INPUT),
                None => wire,
            }
        };
        for (port, _) in &instance.inputs {
            connections.push(format!(".{port}({})", input(port)));
        }
        for (port, _) in &instance.outputs {
            connections.push(format!(".{port}({}_{port})", instance.name));
        }
        for (port, _) in &instance.inouts {
            let name = format!("{}_{port}", instance.name);
            connections.push(format!(
                ".{port}_in({}), .{port}_out(out_{name}), .{port}_oe(oe_{name})",
                input(port)
            ));
        }
        for port in &instance.unused {
            connections.push(format!(".{port}_in(1'b0), .{port}_out(), .{port}_oe()"));
        }
        for (port, tap) in &instance.taps {
            let (core, pin) = tap.split_once('.').unwrap_or_default();
            let driven = instances
                .iter()
                .any(|i| i.name == core && i.outputs.iter().any(|(p, _)| *p == pin));
            let wire = format!("{core}_{pin}");
            connections.push(if driven {
                format!(".{port}({wire})")
            } else {
                format!(".{port}(in_{wire})")
            });
        }
        for port in &instance.tied {
            connections.push(format!(".{port}(1'b0)"));
        }
        if instance.irq.is_some() {
            connections.push(format!(".irq(irq_{})", instance.name));
        }
        let params = if instance.params.is_empty() {
            String::new()
        } else {
            format!(
                " #({})",
                instance
                    .params
                    .iter()
                    .map(|(name, value)| format!(".{name}({value})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let mut connections = connections.join(", ");
        // VHDL doesn't tell capitals from small letters.
        for port in modules.get(instance.name).iter().flat_map(|m| &m.ports) {
            let name = format!(".{}(", port.to_ascii_lowercase());
            connections = connections.replace(&name, &format!(".{port}("));
        }
        writeln!(
            verilog,
            "  {}{params} core_{}({connections});",
            instance.module, instance.name,
        )?;
    }
    verilog.push_str("endmodule\n");
    let mut exceptions = timing(fabric, &pcf)?;
    for instance in instances.iter().filter(|i| i.module == "weird_pwm") {
        for register in PWM_MULTICYCLE {
            exceptions
                .multicycle
                .entry(format!("core_{}.{register}", instance.name))
                .or_insert(2);
        }
    }
    let package = |pins: &[String]| -> Result<Vec<String>> {
        let pins: BTreeSet<u32> = pins
            .iter()
            .map(|pin| package_pin(pin))
            .collect::<Result<_>>()?;
        Ok(pins.iter().map(|pin| format!("PIN_{pin}")).collect())
    };
    let mut pads = BTreeMap::new();
    for (setting, pins) in pad_settings(fabric).into_iter().skip(1) {
        if !pins.is_empty() {
            pads.insert(setting, package(pins)?);
        }
    }
    Ok(Design {
        warnings,
        usb,
        clock_mhz: clock_hz(fabric) / 1_000_000,
        timing_mhz: split.then(|| core_hz(fabric) / 1_000_000),
        pin_clock_hz: fabric.external_clock.as_ref().map(|clock| clock.max_hz),
        pin_clock5,
        pin_clock2_hz: fabric
            .external_clock
            .as_ref()
            .and_then(|clock| clock.second_max_hz),
        pin_enable5: fabric
            .external_clock
            .as_ref()
            .is_some_and(|clock| clock.enable.is_some()),
        route_seconds: fabric.route_seconds.unwrap_or(120).max(1),
        dense: fabric.dense,
        lut_adders: fabric.lut_adders,
        allow_timing_failure: fabric.allow_timing_failure,
        oscillator: fabric.pll_input == Some(PllInput::Oscillator),
        registered_lanes: !bus.is_empty() && (split || clock_hz(fabric) > WAITLESS_BUS_HZ)
            || instances.iter().any(|i| i.master),
        core_instances,
        multicycle: exceptions.multicycle,
        false_paths: exceptions.false_paths,
        paths: exceptions.paths,
        input_delay_ns: exceptions.input_delay_ns,
        output_delay_ns: exceptions.output_delay_ns,
        code: Bundle {
            verilog,
            system_verilog,
            parts,
        },
        pcf,
        pull_ups: package(&fabric.pull_ups)?.join(","),
        pads,
    })
}
