//! `[fabric.capture]`: signals of the cores that the IDE records on the board.
//! Each one gets an output port on its module, `weird_tap_<n>`, that leads to
//! the `weird_capture` core.
use super::*;
use sha2::{Digest, Sha256};

/// Bits of the signals together: the width of one memory block. The toolchain
/// supports one at the clock that USB needs.
pub const CAPTURE_BITS: u32 = 18;
pub const CAPTURE_SAMPLES: u32 = 512;
/// The instance that records, and the prefix of the ports it adds.
pub(super) const CAPTURE: &str = "weird_capture";
pub const TAP: &str = "weird_tap_";

/// What the IDE needs to read a recording.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Recorder {
    /// The circuit answers with this number, so another circuit's recording
    /// never gets this one's names.
    pub key: u32,
    /// Clocks per second.
    pub hz: u32,
    pub samples: u32,
    /// From the lowest bit of a sample.
    pub signals: Vec<Recorded>,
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
    path: Vec<&'a str>,
    name: &'a str,
    /// Its bits, such as `[7:0]`.
    range: &'a str,
    width: u32,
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
    })
}

/// The signals to record, checked, or none.
pub(super) fn signals(fabric: &Fabric) -> Result<Vec<Signal<'_>>> {
    let Some(capture) = &fabric.capture else {
        return Ok(Vec::new());
    };
    ensure!(
        !capture.signals.is_empty(),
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
    for text in &capture.signals {
        let signal = parse(text).with_context(|| {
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
        out.push(signal);
    }
    let bits: u32 = out.iter().map(|signal| signal.width).sum();
    ensure!(
        bits <= CAPTURE_BITS,
        "[fabric.capture] records up to {CAPTURE_BITS} bits, and its signals have {bits}"
    );
    Ok(out)
}

/// What the IDE needs to know about the circuit's recorder, if it has one.
pub fn recorder(fabric: &Fabric) -> Result<Option<Recorder>> {
    let signals = signals(fabric)?;
    if signals.is_empty() {
        return Ok(None);
    }
    Ok(Some(Recorder {
        key: key(fabric)?,
        hz: core_hz(fabric),
        samples: CAPTURE_SAMPLES,
        signals: fabric
            .capture
            .iter()
            .flat_map(|capture| &capture.signals)
            .zip(&signals)
            .map(|(name, signal)| Recorded {
                name: name.clone(),
                width: signal.width,
            })
            .collect(),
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
            ("WIDTH".into(), signals.iter().map(|s| s.width).sum()),
            ("KEY".into(), key(fabric)?),
        ],
        registers: 6,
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
    probes.reverse();
    connections.insert(
        CAPTURE.to_owned(),
        vec![format!(".probes({{{}}})", probes.join(", "))],
    );
    (text, connections)
}

/// A name or a punctuation character of Verilog text, and where it starts.
type Token<'a> = (usize, &'a str);

/// The text's tokens without comments and strings.
fn tokens(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
        match bytes[at] {
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                at = text[at..].find('\n').map_or(bytes.len(), |n| at + n);
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = text[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| at + n + 4);
            }
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
            }
            b'\\' => {
                while at < bytes.len() && !bytes[at].is_ascii_whitespace() {
                    at += 1;
                }
                out.push((start, &text[start..at]));
            }
            c if word(c) || c == b'`' => {
                at += 1;
                while at < bytes.len() && word(bytes[at]) {
                    at += 1;
                }
                out.push((start, &text[start..at]));
            }
            c => {
                at += 1;
                if c.is_ascii_punctuation() {
                    out.push((start, &text[start..at]));
                }
            }
        }
    }
    out
}

/// The index of the bracket that closes the one at `open`.
fn closing(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, (_, token)) in tokens.iter().enumerate().skip(open) {
        match *token {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.checked_sub(1)?,
            _ => (),
        }
        if depth == 0 {
            return Some(i);
        }
    }
    None
}

/// Skip `#(...)` at `at`.
fn after_parameters(tokens: &[Token], at: usize) -> Option<usize> {
    if tokens.get(at)?.1 != "#" {
        return Some(at);
    }
    Some(closing(tokens, at + 1)? + 1)
}

struct Module {
    /// Brackets of the port list.
    ports: (usize, usize),
    /// The semicolon after it, and `endmodule`.
    body: (usize, usize),
}

fn module(tokens: &[Token], name: &str) -> Option<Module> {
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
            ports: (open, close),
            body: (close + 1, end),
        });
    }
    None
}

/// Add the ports for the signals of cores that use `top` to their Verilog. The
/// text keeps its lines, so that messages still name the right one.
pub(super) fn tap(
    source: &str,
    top: &str,
    signals: &[(usize, &Signal)],
    text: &dyn Fn(usize) -> String,
) -> Result<String> {
    let tokens = tokens(source);
    let mut edits: Vec<(usize, String)> = Vec::new();
    for (n, signal) in signals {
        let shown = text(*n);
        let mut name = top;
        for part in signal.path.iter().map(Some).chain([None]) {
            let found = module(&tokens, name).with_context(|| {
                format!("[fabric.capture] {shown}: can't add a port to module {name}. Give it a port list in parentheses.")
            })?;
            let (open, close) = found.ports;
            let list = &tokens[open + 1..close];
            let port = format!("{TAP}{n}");
            let size = format!("[{}:0]", signal.width - 1);
            let alone =
                |edits: &[(usize, String)], at| !edits.iter().any(|(other, _)| *other == at);
            let comma = if list.is_empty() && alone(&edits, tokens[close].0) {
                ""
            } else {
                ", "
            };
            if list.is_empty()
                || list
                    .iter()
                    .any(|t| matches!(t.1, "input" | "output" | "inout"))
            {
                edits.push((tokens[close].0, format!("{comma}output wire {size} {port}")));
            } else {
                edits.push((tokens[close].0, format!("{comma}{port}")));
                edits.push((
                    tokens[found.body.0].0 + 1,
                    format!(" output wire {size} {port};"),
                ));
            }
            let body = &tokens[found.body.0..found.body.1];
            let Some(part) = part else {
                ensure!(
                    list.iter().chain(body).any(|t| t.1 == signal.name),
                    "[fabric.capture] {shown}: module {name} has no signal {}",
                    signal.name
                );
                edits.push((
                    tokens[found.body.1].0,
                    format!("assign {port} = {}{}; ", signal.name, signal.range),
                ));
                break;
            };
            // `kind #(...) part (`
            let (kind, open) = (0..body.len())
                .find_map(|at| {
                    let next = after_parameters(body, at + 1)?;
                    (body.get(next)?.1 == *part && body.get(next + 1)?.1 == "(")
                        .then_some((body[at].1, next + 1))
                })
                .with_context(|| {
                    format!("[fabric.capture] {shown}: module {name} has no part {part}")
                })?;
            let first = body.get(open + 1).map(|t| t.1);
            ensure!(
                matches!(first, Some("." | ")")),
                "[fabric.capture] {shown}: connect the ports of {part} by name, such as .clk(clk)"
            );
            let at = body[open].0 + 1;
            let text = format!(".{port}({port})");
            edits.push(match first {
                Some(")") if alone(&edits, at) => (at, text),
                Some(")") => (at, format!(", {text}")),
                _ => (at, format!("{text}, ")),
            });
            name = kind;
        }
    }
    // Text for one place goes in the order of the signals.
    edits.sort_by_key(|(at, _)| *at);
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    for (at, text) in edits {
        out.push_str(&source[last..at]);
        out.push_str(&text);
        last = at;
    }
    out.push_str(&source[last..]);
    Ok(out)
}
