//! `[fabric.capture]`: signals of the cores that the IDE records on the board.
//! Each one gets an output port on its module, `weird_tap_<n>`, that leads to
//! the `weird_capture` core. The IDE can also set the signals in `controls`,
//! see [`super::control`].
use super::{
    sources::{Token, closing, tokens},
    *,
};
use sha2::{Digest, Sha256};

/// Bits of a sample: the width of one memory block. The toolchain supports one
/// at the clock that USB needs. A circuit with more bits than this to record
/// leaves the choice to the IDE.
pub const CAPTURE_BITS: u32 = 18;
/// The bits of the register that chooses.
const CAPTURE_SIGNALS: usize = 32;
/// The bits of one register, and of the one that tells which ones are held.
const CONTROLS: u32 = 32;
pub const CAPTURE_SAMPLES: u32 = 512;
/// The instance that records, and the prefix of the ports it adds.
pub(super) const CAPTURE: &str = "weird_capture";
pub const TAP: &str = "weird_tap_";
/// The prefix of the ports that set a signal. Their highest bit says whether to.
pub const SET: &str = "weird_set_";

/// Whether the build added this port or wire to the project's Verilog.
pub fn added(name: &str) -> bool {
    [TAP, SET, control::RAW, control::INPUT]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// What the IDE needs to read a recording.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Recorder {
    /// The circuit answers with this number, so another circuit's recording
    /// never gets this one's names.
    pub key: u32,
    /// Clocks per second.
    pub hz: u32,
    pub samples: u32,
    /// From the lowest bit of a sample, without those that aren't chosen.
    pub signals: Vec<Recorded>,
    /// The signals that the IDE can set.
    pub controls: Vec<Recorded>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Recorded {
    /// As in `weird.toml`: `core.signal`, `core.part.signal[7:0]`.
    pub name: String,
    pub width: u32,
}

#[derive(Debug)]
pub(super) struct Signal<'a> {
    pub(super) core: &'a str,
    /// Names of the module instances inside the core's module.
    pub(super) path: Vec<&'a str>,
    pub(super) name: &'a str,
    /// Its bits, such as `[7:0]`.
    pub(super) range: &'a str,
    pub(super) width: u32,
    /// Whether the IDE sets it.
    pub(super) control: bool,
    /// The pin that it sets, if it is one that the core reads.
    pub(super) pin: Option<&'a str>,
}

fn parse(text: &str) -> Option<Signal<'_>> {
    let (path, range) = text.split_at(text.find('[').unwrap_or(text.len()));
    let width = match range.strip_prefix('[') {
        None => 1,
        Some(range) => {
            let range = range.strip_suffix(']')?;
            let (from, to) = range.split_once(':').unwrap_or((range, range));
            from.parse::<u32>().ok()?.abs_diff(to.parse().ok()?) + 1
        }
    };
    let mut names = path.split('.');
    let core = names.next()?;
    let mut path: Vec<&str> = names.collect();
    let name = path.pop()?;
    let plain = |name: &&str| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    };
    (plain(&name) && path.iter().all(plain)).then_some(Signal {
        core,
        path,
        name,
        range,
        width,
        control: false,
        pin: None,
    })
}

/// The signals to record and then those to set, checked, or none.
pub(super) fn signals(fabric: &Fabric) -> Result<Vec<Signal<'_>>> {
    let Some(capture) = &fabric.capture else {
        return Ok(Vec::new());
    };
    ensure!(
        !capture.signals.is_empty() || !capture.controls.is_empty(),
        "[fabric.capture] needs at least one signal, such as signals = [\"blinker.out\"]"
    );
    ensure!(
        fabric
            .cores
            .values()
            .any(|core| core.core.as_deref() == Some("usb0")),
        "[fabric.capture] sends its recording over USB. Add a core with core = \"usb0\"."
    );
    ensure!(
        fabric.external_clock.is_none(),
        "[fabric.capture] doesn't work with external_clock"
    );
    ensure!(
        !fabric.cores.contains_key(CAPTURE),
        "fabric core {CAPTURE}: the name is taken by [fabric.capture]"
    );
    let mut out = Vec::new();
    let controls = capture.controls.iter().map(|text| (text, true));
    for (text, control) in capture
        .signals
        .iter()
        .map(|text| (text, false))
        .chain(controls)
    {
        let mut signal = parse(text).with_context(|| {
            format!(
                "[fabric.capture] can't read {text:?}. Name a core and its signal, such as \"edges.count[7:0]\"."
            )
        })?;
        let core = fabric.cores.get(signal.core).with_context(|| {
            format!(
                "[fabric.capture] {text}: there is no core {:?}",
                signal.core
            )
        })?;
        if core.core.is_some() {
            ensure!(
                signal.path.is_empty() && signal.width == 1 && core.pins.contains_key(signal.name),
                "[fabric.capture] {text}: a library core only shows its pins"
            );
        }
        let most = if control { CONTROLS } else { CAPTURE_BITS };
        ensure!(
            signal.width <= most,
            "[fabric.capture] {} up to {most} bits, and {text} has {}",
            if control { "sets" } else { "records" },
            signal.width
        );
        signal.control = control;
        out.push(signal);
    }
    ensure!(
        capture.signals.len() <= CAPTURE_SIGNALS && capture.controls.len() <= CONTROLS as usize,
        "[fabric.capture] takes up to {CAPTURE_SIGNALS} signals and {CONTROLS} controls"
    );
    Ok(out)
}

/// The bits of all signals.
fn width(signals: &[Signal]) -> u32 {
    let recorded = signals.iter().filter(|signal| !signal.control);
    recorded.map(|signal| signal.width).sum()
}

/// What the IDE needs to know about the circuit's recorder, if it has one.
pub fn recorder(fabric: &Fabric) -> Result<Option<Recorder>> {
    let signals = signals(fabric)?;
    if signals.is_empty() {
        return Ok(None);
    }
    let named = |control: bool| {
        let capture = fabric.capture.iter();
        let names = capture.flat_map(|c| if control { &c.controls } else { &c.signals });
        let signals = signals.iter().filter(|signal| signal.control == control);
        let named = names.zip(signals).map(|(name, signal)| Recorded {
            name: name.clone(),
            width: signal.width,
        });
        named.collect()
    };
    Ok(Some(Recorder {
        key: key(fabric)?,
        hz: core_hz(fabric),
        samples: CAPTURE_SAMPLES,
        signals: named(false),
        controls: named(true),
    }))
}

/// 31 bits, a Verilog number without a size or sign to go wrong.
fn key(fabric: &Fabric) -> Result<u32> {
    let text = toml::to_string(fabric)?
        .replace("\\r", "")
        .replace('\r', "");
    let hash = Sha256::digest(text.as_bytes());
    Ok(u32::from_be_bytes(hash[..4].try_into()?) >> 1)
}

/// The `weird_capture` core.
pub(super) fn instance<'a>(
    fabric: &Fabric,
    signals: &[Signal],
    slot: usize,
) -> Result<Instance<'a>> {
    Ok(Instance {
        name: CAPTURE,
        module: CAPTURE,
        verilog: include_str!("../../fabric/capture.v"),
        inputs: Vec::new(),
        outputs: Vec::new(),
        inouts: Vec::new(),
        unused: Vec::new(),
        taps: Vec::new(),
        tied: Vec::new(),
        slot: Some(slot),
        irq: None,
        master: false,
        params: vec![
            ("WIDTH".into(), width(signals).clamp(1, CAPTURE_BITS)),
            ("KEY".into(), key(fabric)?),
        ],
        registers: 8,
        handle: Handle::Capture,
    })
}

/// The top level's wires for the recorder, and its connections by core.
pub(super) fn wires(
    fabric: &Fabric,
    signals: &[Signal],
    instances: &[Instance],
) -> (String, BTreeMap<String, Vec<String>>) {
    let mut text = String::new();
    let mut connections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut probes = Vec::new();
    for (n, signal) in signals.iter().enumerate() {
        if signal.control && fabric.cores[signal.core].core.is_some() {
            let first = signals.iter().filter(|signal| !signal.control).count();
            probes.push(format!("{}{}", control::INPUT, n - first));
            continue;
        }
        if fabric.cores[signal.core].core.is_some() {
            let wire = format!("{}_{}", signal.core, signal.name);
            let driven = instances
                .iter()
                .any(|i| i.name == signal.core && i.outputs.iter().any(|(p, _)| *p == signal.name));
            probes.push(if driven { wire } else { format!("in_{wire}") });
            continue;
        }
        writeln!(text, "  wire [{}:0] {TAP}{n};", signal.width - 1).unwrap();
        connections
            .entry(signal.core.to_owned())
            .or_default()
            .push(format!(".{TAP}{n}({TAP}{n})"));
        probes.push(format!("{TAP}{n}"));
    }
    let controls = signals.iter().filter(|signal| signal.control).count();
    let set = probes.split_off(probes.len() - controls);
    let mut recorder = control::wires(&mut text, &signals[probes.len()..], &set);
    for (n, signal) in signals[probes.len()..].iter().enumerate() {
        if signal.pin.is_none() {
            let set = format!(".{SET}{n}({SET}{n})");
            connections
                .entry(signal.core.to_owned())
                .or_default()
                .push(set);
        }
    }
    let signals = &signals[..probes.len()];
    if signals.is_empty() {
        recorder.push(".probes(1'b0)".to_owned());
    } else if width(signals) > CAPTURE_BITS {
        recorder.push(".chosen(weird_chosen)".to_owned());
        recorder.push(format!(".probes({})", choose(&mut text, signals, &probes)));
    } else {
        probes.reverse();
        recorder.push(format!(".probes({{{}}})", probes.join(", ")));
    }
    connections.insert(CAPTURE.to_owned(), recorder);
    (text, connections)
}

/// Pack the chosen signals into one sample, the first in its lowest bits. Every
/// signal shifts those behind it up if it is chosen. They go through registers
/// first, not to slow the circuit down. More registers after every few signals
/// keep the clock fast, and the signals that come later wait as long.
fn choose(text: &mut String, signals: &[Signal], probes: &[String]) -> String {
    let top = CAPTURE_BITS - 1;
    text.push_str("  wire [31:0] weird_chosen;\n");
    let mut sample = format!("{CAPTURE_BITS}'d0");
    let last_first: Vec<_> = signals.iter().zip(probes).enumerate().rev().collect();
    for (stage, some) in last_first.chunks(4).enumerate() {
        for (n, (signal, probe)) in some {
            let width = signal.width;
            let bits = width * (stage as u32 + 1);
            let next = match stage {
                0 => (*probe).clone(),
                _ => format!("{{weird_late_{n}[{}:0], {probe}}}", bits - width - 1),
            };
            writeln!(
                text,
                "  reg [{}:0] weird_late_{n} = 0;\n  always @(posedge clk) weird_late_{n} <= {next};\n  wire [{top}:0] weird_with_{n} = weird_chosen[{n}] ? ({sample} << {width}) | weird_late_{n}[{}:{}] : {sample};",
                bits - 1,
                bits - 1,
                bits - width
            )
            .unwrap();
            sample = format!("weird_with_{n}");
        }
        writeln!(
            text,
            "  reg [{top}:0] weird_sample_{stage} = 0;\n  always @(posedge clk) weird_sample_{stage} <= {sample};"
        )
        .unwrap();
        sample = format!("weird_sample_{stage}");
    }
    sample
}

/// Skip `#(...)` at `at`.
fn after_parameters(tokens: &[Token], at: usize) -> Option<usize> {
    if tokens.get(at)?.1 != "#" {
        return Some(at);
    }
    Some(closing(tokens, at + 1)? + 1)
}

#[derive(Clone, Copy)]
pub(super) struct Module {
    /// The file it is in.
    pub(super) file: usize,
    /// Brackets of the port list.
    pub(super) ports: (usize, usize),
    /// The semicolon after it, and `endmodule`.
    pub(super) body: (usize, usize),
}

pub(super) fn module(tokens: &[Token], name: &str) -> Option<Module> {
    let word = |at: usize| tokens.get(at).map(|t| t.1);
    for at in 0..tokens.len() {
        if !matches!(tokens[at].1, "module" | "macromodule") {
            continue;
        }
        let mut next = at + 1;
        if matches!(word(next), Some("automatic" | "static")) {
            next += 1;
        }
        if word(next) != Some(name) {
            continue;
        }
        next += 1;
        while word(next) == Some("import") {
            next += tokens[next..].iter().position(|t| t.1 == ";")? + 1;
        }
        let open = after_parameters(tokens, next)?;
        if word(open) != Some("(") {
            return None;
        }
        let close = closing(tokens, open)?;
        let end = close + tokens[close..].iter().position(|t| t.1 == "endmodule")?;
        return Some(Module {
            file: 0,
            ports: (open, close),
            body: (close + 1, end),
        });
    }
    None
}

/// Changes to the project's files. The text keeps its lines, so that messages
/// still name the right one.
pub(super) struct Edits<'a> {
    pub(super) tokens: &'a [Vec<Token<'a>>],
    /// The file, the place in it, how much to take out, and the text to add.
    list: Vec<(usize, usize, usize, String)>,
}

impl<'a> Edits<'a> {
    pub(super) fn new(tokens: &'a [Vec<Token<'a>>]) -> Self {
        Edits {
            tokens,
            list: Vec::new(),
        }
    }

    pub(super) fn add(&mut self, file: usize, at: usize, text: String) {
        self.replace(file, at, 0, text);
    }

    pub(super) fn replace(&mut self, file: usize, at: usize, length: usize, text: String) {
        self.list.push((file, at, length, text));
    }

    fn alone(&self, file: usize, at: usize) -> bool {
        !self.list.iter().any(|e| (e.0, e.1) == (file, at))
    }

    pub(super) fn module(&self, name: &str, shown: &str) -> Result<Module> {
        let mut files = self.tokens.iter().enumerate();
        let found = files.find_map(|(file, tokens)| {
            let found = module(tokens, name)?;
            Some(Module { file, ..found })
        });
        found.with_context(|| {
            format!("[fabric.capture] {shown}: can't add a port to module {name}. Give it a port list in parentheses.")
        })
    }

    /// Add a port to a module.
    pub(super) fn port(&mut self, module: &Module, kind: &str, width: u32, port: &str) {
        let Module { file, ports, body } = *module;
        let tokens = &self.tokens[file];
        let (open, close) = ports;
        let list = &tokens[open + 1..close];
        let size = format!("[{}:0]", width - 1);
        let comma = match list.is_empty() && self.alone(file, tokens[close].0) {
            true => "",
            false => ", ",
        };
        let directions = ["input", "output", "inout"];
        if list.is_empty() || list.iter().any(|t| directions.contains(&t.1)) {
            let text = format!("{comma}{kind} wire {size} {port}");
            self.add(file, tokens[close].0, text);
        } else {
            self.add(file, tokens[close].0, format!("{comma}{port}"));
            let text = format!(" {kind} wire {size} {port};");
            self.add(file, tokens[body.0].0 + 1, text);
        }
    }

    /// The module of `part` in module `name`, and the bracket that opens its
    /// connections.
    pub(super) fn part(
        &self,
        module: &Module,
        name: &str,
        part: &str,
        shown: &str,
    ) -> Result<(&'a str, usize)> {
        let tokens = &self.tokens[module.file][..module.body.1];
        // `kind #(...) part (`
        let (kind, open) = (module.body.0..module.body.1)
            .find_map(|at| {
                let next = after_parameters(tokens, at + 1)?;
                (tokens.get(next)?.1 == part && tokens.get(next + 1)?.1 == "(")
                    .then_some((tokens[at].1, next + 1))
            })
            .with_context(|| {
                let other = instead(tokens, part);
                format!("[fabric.capture] {shown}: module {name} has no part {part}{other}")
            })?;
        ensure!(
            matches!(tokens.get(open + 1).map(|t| t.1), Some("." | ")")),
            "[fabric.capture] {shown}: connect the ports of {part} by name, such as .clk(clk)"
        );
        Ok((kind, open))
    }

    /// Connect a port of the part whose connections start at `open`.
    pub(super) fn connect(&mut self, file: usize, open: usize, port: &str) {
        let tokens = &self.tokens[file];
        let at = tokens[open].0 + 1;
        let text = format!(".{port}({port})");
        let text = match tokens[open + 1].1 {
            ")" if self.alone(file, at) => text,
            ")" => format!(", {text}"),
            _ => format!("{text}, "),
        };
        self.add(file, at, text);
    }

    pub(super) fn apply(mut self, sources: &[String], files: &mut [&mut String]) {
        // Text for one place goes in the order of the signals.
        self.list.sort_by_key(|(file, at, ..)| (*file, *at));
        for (n, file) in files.iter_mut().enumerate() {
            let source = &sources[n];
            let mut last = 0;
            file.clear();
            for (_, at, length, text) in self.list.iter().filter(|(file, ..)| *file == n) {
                file.push_str(&source[last..*at]);
                file.push_str(text);
                last = *at + length;
            }
            file.push_str(&source[last..]);
        }
    }
}

/// What a name is called in Verilog, where VHDL's `output` needs another one
/// and capitals matter.
pub(super) fn instead(tokens: &[Token], name: &str) -> String {
    let close = |token: &&Token| token.1.trim_end_matches('_').eq_ignore_ascii_case(name);
    let found = tokens.iter().find(close);
    found.map_or(String::new(), |token| format!(". Use {}", token.1))
}

/// Lead the signals out of the modules of `files`. `signals` has each one's
/// number and the module of its core.
pub(super) fn tap(
    files: &mut [&mut String],
    signals: &[(usize, &str, &Signal)],
    text: &dyn Fn(usize) -> String,
) -> Result<()> {
    if signals.is_empty() {
        return Ok(());
    }
    let sources: Vec<String> = files.iter().map(|file| file.to_string()).collect();
    let tokens: Vec<_> = sources.iter().map(|source| tokens(source)).collect();
    let mut edits = Edits::new(&tokens);
    for (n, top, signal) in signals {
        let shown = text(*n);
        let port = format!("{TAP}{n}");
        let mut name = *top;
        for part in &signal.path {
            let found = edits.module(name, &shown)?;
            edits.port(&found, "output", signal.width, &port);
            let (kind, open) = edits.part(&found, name, part, &shown)?;
            edits.connect(found.file, open, &port);
            name = kind;
        }
        let found = edits.module(name, &shown)?;
        edits.port(&found, "output", signal.width, &port);
        let own = &tokens[found.file];
        ensure!(
            own[found.ports.0..found.body.1]
                .iter()
                .any(|t| t.1 == signal.name),
            "[fabric.capture] {shown}: module {name} has no signal {}{}",
            signal.name,
            instead(&own[found.ports.0..found.body.1], signal.name)
        );
        edits.add(
            found.file,
            own[found.body.1].0,
            format!("assign {port} = {}{}; ", signal.name, signal.range),
        );
    }
    edits.apply(&sources, files);
    Ok(())
}
