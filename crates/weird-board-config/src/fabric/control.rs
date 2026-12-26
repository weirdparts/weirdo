//! `controls` of `[fabric.capture]`: signals that the IDE sets on the board.
//!
//! Each one gets an input port on its module, `weird_set_<n>`, with a value and
//! a bit that says whether to use it. A register takes the value at every clock
//! after everything else in its `always` block. A wire gets it instead of its
//! expression, and an input instead of what is connected to it.
use super::{
    capture::{Edits, Module, SET, Signal, instead, module},
    sources::{Token, closing, tokens},
    *,
};

/// The prefix of the wires that take the place of a pin.
pub(super) const INPUT: &str = "weird_in_";
/// The prefix of the wires with what the circuit drives.
pub(super) const RAW: &str = "weird_raw_";
/// Types that a declaration in plain Verilog can start with.
const NETS: [&str; 4] = ["wire", "tri", "wand", "wor"];

impl Signal<'_> {
    /// The name and the bits of the signal in an assignment.
    fn target(&self) -> String {
        format!("{}{}", self.name, self.range)
    }
}

/// The code of these tokens as one line.
fn flat(source: &str, list: &[Token]) -> String {
    let mut out = String::new();
    let mut end = None;
    for &(at, word) in list {
        if end.is_some_and(|end| source[end..at].contains([' ', '\n', '\t', '/'])) {
            out.push(' ');
        }
        out += word;
        end = Some(at + word.len());
    }
    out
}

/// The index after the statement at `at`.
fn statement(list: &[Token], at: usize) -> Option<usize> {
    Some(match list.get(at)?.1 {
        "begin" | "fork" => {
            let mut at = at + 1;
            if list.get(at)?.1 == ":" {
                at += 2;
            }
            while !matches!(list.get(at)?.1, "end" | "join" | "join_any" | "join_none") {
                at = statement(list, at)?;
            }
            match list.get(at + 1)?.1 {
                ":" => at + 3,
                _ => at + 1,
            }
        }
        "if" => {
            let after = statement(list, closing(list, at + 1)? + 1)?;
            match list.get(after)?.1 {
                "else" => statement(list, after + 1)?,
                _ => after,
            }
        }
        "case" | "casex" | "casez" => {
            let mut depth = 0;
            let mut at = at;
            loop {
                match list.get(at)?.1 {
                    "case" | "casex" | "casez" => depth += 1,
                    "endcase" => depth -= 1,
                    _ => (),
                }
                at += 1;
                if depth == 0 {
                    break at;
                }
            }
        }
        "for" | "while" | "repeat" | "foreach" => statement(list, closing(list, at + 1)? + 1)?,
        "unique" | "unique0" | "priority" | "forever" => statement(list, at + 1)?,
        _ => {
            let mut at = at;
            while list.get(at)?.1 != ";" {
                if matches!(list[at].1, "begin" | "end" | "endmodule") {
                    return None;
                }
                at = match list[at].1 {
                    "(" | "[" | "{" => closing(list, at)?,
                    _ => at,
                } + 1;
            }
            at + 1
        }
    })
}

/// How the statements from `from` to `to` assign `name`: `<=`, `=` or not.
fn assigned(list: &[Token], from: usize, to: usize, name: &str) -> Option<&'static str> {
    (from..to).find_map(|at| {
        let starts = at == from
            || matches!(
                list[at - 1].1,
                ";" | "begin" | "end" | "else" | ")" | ":" | "endcase"
            );
        if !starts {
            return None;
        }
        let mut next = match list[at].1 {
            "{" => {
                let close = closing(list, at)?;
                list[at..close]
                    .iter()
                    .any(|t| t.1 == name)
                    .then_some(close + 1)?
            }
            word if word == name => at + 1,
            _ => return None,
        };
        while list.get(next)?.1 == "[" {
            next = closing(list, next)? + 1;
        }
        let word = |n: usize| list.get(next + n).map_or("", |t| t.1);
        match (word(0), word(1)) {
            ("<", "=") => Some("<="),
            ("=", other) if other != "=" => Some("="),
            ("+" | "-", "+" | "-" | "=") => Some("="),
            ("*" | "/" | "&" | "|" | "^", "=") => Some("="),
            _ => None,
        }
    })
}

/// The next `,` or `;` that isn't in brackets.
fn separator(list: &[Token], mut at: usize) -> Option<usize> {
    while !matches!(list.get(at)?.1, "," | ";") {
        at = match list[at].1 {
            "(" | "[" | "{" => closing(list, at)?,
            _ => at,
        } + 1;
    }
    Some(at)
}

/// Where a declaration or an `assign` gives a name its value.
struct Value {
    /// The first token of the statement, and its `;`.
    statement: (usize, usize),
    name: usize,
    /// The tokens of the expression.
    value: (usize, usize),
}

/// Find `name = value` between the commas of the statement at `at`.
fn value(list: &[Token], at: usize, name: &str) -> Option<Value> {
    let mut from = at;
    let mut found = None;
    loop {
        let end = separator(list, from)?;
        let equals = (from..end).find(|&n| list[n].1 == "=");
        if let Some(equals) = equals.filter(|&n| list[n - 1].1 == name) {
            found = Some((equals - 1, (equals + 1, end)));
        }
        if list[end].1 == ";" {
            let (name, value) = found?;
            return Some(Value {
                statement: (at, end),
                name,
                value,
            });
        }
        from = end + 1;
    }
}

struct Control<'a> {
    number: usize,
    signal: &'a Signal<'a>,
    /// As in `weird.toml`.
    shown: String,
}

impl Control<'_> {
    /// `raw` unless the IDE has set a value. `low` is the signal's lowest bit
    /// in it.
    fn choose(&self, raw: &str, low: u32) -> String {
        let (n, width) = (self.number, self.signal.width);
        format!(
            "({SET}{n}[{width}] ? ({raw}) & ~({{{width}{{1'b1}}}} << {low}) | ({SET}{n}[{}:0] << {low}) : ({raw}))",
            width - 1
        )
    }

    /// How far the signal's lowest bit is from the lowest one of its wire.
    fn low(&self, list: &[Token], module: &Module) -> Result<u32> {
        let range = self.signal.range.trim_matches(['[', ']']);
        let last = range.rsplit(':').next().unwrap_or_default();
        let first = range.split(':').next().unwrap_or_default();
        let number = |text: &str| text.parse::<u32>().unwrap_or(0);
        let (from, to) = (number(first), number(last));
        let name = self.signal.name;
        // `[7:0] name`
        let declared = (module.ports.0..module.body.1).find_map(|at| {
            let word = |back: usize| at.checked_sub(back).map_or("", |at| list[at].1);
            (list[at].1 == name && word(1) == "]").then(|| word(2).parse::<u32>().ok())
        });
        let lowest = match declared {
            None => 0,
            Some(Some(lowest)) => lowest,
            Some(None) => bail!(
                "[fabric.capture] can't set {}. End its range with a number, such as [7:0].",
                self.shown
            ),
        };
        ensure!(
            from >= to && to >= lowest,
            "[fabric.capture] can't set {}. Its highest bit has to come first.",
            self.shown
        );
        Ok(to - lowest)
    }

    fn no_clock(&self, list: &[Token], module: &Module) -> Result<()> {
        let mut pairs = list[module.ports.0..module.body.1].windows(2);
        let clock = |two: &[Token]| {
            matches!(two[0].1, "posedge" | "negedge") && two[1].1 == self.signal.name
        };
        ensure!(
            !pairs.any(clock),
            "[fabric.capture] can't set {}, because registers change with it",
            self.shown
        );
        Ok(())
    }

    /// Change what drives the signal in its own module.
    fn hold(
        &self,
        edits: &mut Edits,
        module: &Module,
        name: &str,
        source: &str,
        system: bool,
    ) -> Result<()> {
        let signal = self.signal;
        let (n, width, shown) = (self.number, signal.width, &self.shown);
        let file = module.file;
        let all = &edits.tokens[file];
        let list = &all[..=module.body.1];
        ensure!(
            list[module.ports.0..].iter().any(|t| t.1 == signal.name),
            "[fabric.capture] {shown}: module {name} has no signal {}{}",
            signal.name,
            instead(&list[module.ports.0..], signal.name)
        );
        self.no_clock(list, module)?;
        let end = |at: usize| list[at].0 + list[at].1.len();
        let lines = |from: usize, to: usize| "\n".repeat(source[from..to].matches('\n').count());
        let mut declared = None;
        let mut at = module.body.0;
        while at < list.len() {
            let word = list[at].1;
            let starts = matches!(
                list[at.max(1) - 1].1,
                ";" | "begin"
                    | "end"
                    | "endgenerate"
                    | "generate"
                    | "endfunction"
                    | "endtask"
                    | ")"
            );
            match word {
                "function" | "task" => {
                    let last = if word == "task" {
                        "endtask"
                    } else {
                        "endfunction"
                    };
                    at = (at..list.len()).find(|&n| list[n].1 == last).unwrap_or(at);
                }
                "always" | "always_ff" | "always_comb" | "always_latch" => {
                    let mut from = at + 1;
                    let mut edges = 0;
                    if list.get(from).is_some_and(|t| t.1 == "@") {
                        let open = from + 1;
                        let close = match list.get(open).map(|t| t.1) {
                            Some("(") => closing(list, open),
                            _ => Some(open),
                        };
                        let Some(close) = close else { break };
                        let edge = |t: &&Token| matches!(t.1, "posedge" | "negedge");
                        edges = list[open..close].iter().filter(edge).count();
                        from = close + 1;
                    }
                    let Some(to) = statement(list, from) else {
                        at += 1;
                        continue;
                    };
                    if let Some(operator) = assigned(list, from, to, signal.name) {
                        // Only what comes after the reset takes the value.
                        let (from, to) = if edges < 2 {
                            (from, to)
                        } else {
                            after_reset(list, from).with_context(|| {
                                format!("[fabric.capture] can't set {shown}. Start its always block with if (reset) and else.")
                            })?
                        };
                        edits.add(file, list[from].0, "begin ".into());
                        edits.add(
                            file,
                            end(to - 1),
                            format!(
                                " if ({SET}{n}[{width}]) {} {operator} {SET}{n}[{}:0]; end ",
                                signal.target(),
                                width - 1
                            ),
                        );
                        return Ok(());
                    }
                    at = to;
                    continue;
                }
                "assign" => {
                    if let Some(found) = value(list, at + 1, signal.name) {
                        let (from, to) = (list[found.value.0].0, end(found.value.1 - 1));
                        let raw = format!("{RAW}{n}");
                        edits.add(
                            file,
                            list[at].0,
                            format!("wire [$bits({})-1:0] {raw}; ", signal.name),
                        );
                        let text = self.choose(&raw, self.low(list, module)?) + &lines(from, to);
                        edits.replace(file, from, to - from, text);
                        let text = flat(source, &list[found.value.0..found.value.1]);
                        let place = end(found.statement.1);
                        edits.add(file, place, format!(" assign {raw} = {text};"));
                        return Ok(());
                    }
                }
                _ if starts && declared.is_none() => {
                    if let Some(found) = value(list, at, signal.name)
                        && found.name > at
                    {
                        declared = Some(found);
                    }
                }
                _ => (),
            }
            at += 1;
        }
        let Some(found) = declared else {
            bail!(
                "[fabric.capture] can't set {shown}. Nothing in module {name} gives it a value. If it comes out of a part, set the signal inside that part."
            );
        };
        let (start, last) = found.statement;
        let low = self.low(list, module)?;
        let (from, to) = (list[found.value.0].0, end(found.value.1 - 1));
        let text = flat(source, &list[found.value.0..found.value.1]);
        if NETS.contains(&list[start].1) {
            // The same type as the wire.
            let raw = format!("{RAW}{n}");
            let first = (start..last)
                .find(|&n| list[n + 1].1 == "=" || list[n + 1].1 == "," || list[n + 1].1 == ";")
                .unwrap_or(found.name);
            let kind = flat(source, &list[start..first]);
            edits.add(file, list[start].0, format!("{kind} {raw}; "));
            edits.replace(
                file,
                from,
                to - from,
                self.choose(&raw, low) + &lines(from, to),
            );
            edits.add(file, end(last), format!(" assign {raw} = {text};"));
            return Ok(());
        }
        // A register that nothing changes, which is a constant to tune.
        let whole = self.choose(&text, low);
        if system {
            let from = end(found.name);
            edits.replace(file, from, to - from, lines(from, to));
            edits.add(
                file,
                end(last),
                format!(" assign {} = {whole};", signal.name),
            );
            return Ok(());
        }
        ensure!(
            list[start].1 == "reg" && (start..last).all(|n| list[n].1 != ","),
            "[fabric.capture] can't set {shown}. Declare it alone, such as reg [7:0] {} = 0;",
            signal.name
        );
        edits.replace(file, list[start].0, "reg".len(), "wire".into());
        edits.replace(file, from, to - from, whole + &lines(from, to));
        Ok(())
    }
}

/// The statement after `else` in a block that starts with a reset.
fn after_reset(list: &[Token], mut at: usize) -> Option<(usize, usize)> {
    if list[at].1 == "begin" {
        at += if list.get(at + 1)?.1 == ":" { 3 } else { 1 };
    }
    if list.get(at)?.1 != "if" {
        return None;
    }
    let after = statement(list, closing(list, at + 1)? + 1)?;
    (list.get(after)?.1 == "else").then_some(())?;
    Some((after + 1, statement(list, after + 1)?))
}

/// Whether the module has an input of this name.
fn is_input(list: &[Token], module: &Module, name: &str) -> bool {
    let mut direction = "";
    for (_, word) in &list[module.ports.0..module.body.1] {
        match *word {
            "input" | "output" | "inout" => direction = word,
            ";" => direction = "",
            word if word == name && direction == "input" => return true,
            _ => (),
        }
    }
    false
}

/// Whether the control is an input of its core's own module.
pub(super) fn outside(files: &[&mut String], top: &str, signal: &Signal) -> bool {
    signal.path.is_empty()
        && files.iter().any(|file| {
            let list = tokens(file);
            module(&list, top).is_some_and(|module| is_input(&list, &module, signal.name))
        })
}

/// Lead the values of the IDE into the modules of `files`. `signals` has each
/// one's number and the module of its core.
pub(super) fn set(
    files: &mut [&mut String],
    system: &[bool],
    signals: &[(usize, &str, &Signal)],
    text: &dyn Fn(usize) -> String,
) -> Result<()> {
    for &(number, top, signal) in signals {
        let shown = text(number);
        if signal.pin.is_some() {
            continue;
        }
        let sources: Vec<String> = files.iter().map(|file| file.to_string()).collect();
        let tokens: Vec<_> = sources.iter().map(|source| tokens(source)).collect();
        let mut edits = Edits::new(&tokens);
        let port = format!("{SET}{number}");
        let control = Control {
            number,
            signal,
            shown,
        };
        let shown = &control.shown;
        let mut name = top;
        let mut done = false;
        for (at, part) in signal.path.iter().enumerate() {
            let found = edits.module(name, shown)?;
            edits.port(&found, "input", signal.width + 1, &port);
            let (kind, open) = edits.part(&found, name, part, shown)?;
            let inner = edits.module(kind, shown)?;
            let inputs = &tokens[inner.file];
            if at + 1 == signal.path.len() && is_input(inputs, &inner, signal.name) {
                control.no_clock(inputs, &inner)?;
                control.connection(&mut edits, &found, open, &sources[found.file], part)?;
                done = true;
                break;
            }
            edits.connect(found.file, open, &port);
            name = kind;
        }
        if !done {
            let found = edits.module(name, shown)?;
            edits.port(&found, "input", signal.width + 1, &port);
            let file = found.file;
            control.hold(&mut edits, &found, name, &sources[file], system[file])?;
        }
        edits.apply(&sources, files);
    }
    Ok(())
}

impl Control<'_> {
    /// Change what is connected to an input of a part.
    fn connection(
        &self,
        edits: &mut Edits,
        module: &Module,
        open: usize,
        source: &str,
        part: &str,
    ) -> Result<()> {
        let signal = self.signal;
        let shown = &self.shown;
        let list = &edits.tokens[module.file];
        let close = closing(list, open).context("unbalanced brackets")?;
        let found = (open..close).find(|&n| list[n].1 == "." && list[n + 1].1 == signal.name);
        let port = found.with_context(|| {
            format!("[fabric.capture] can't set {shown}. Nothing is connected to it in {part}.")
        })? + 1;
        ensure!(
            signal.range.is_empty() || signal.range.ends_with(":0]"),
            "[fabric.capture] can't set {shown}. Its range has to end with 0."
        );
        let end = list[port].0 + list[port].1.len();
        // `.name` alone connects the signal of that name.
        let (at, length, raw, lines) = match list[port + 1].1 {
            "(" => {
                let last = closing(list, port + 1).context("unbalanced brackets")?;
                ensure!(
                    last > port + 2,
                    "[fabric.capture] can't set {shown}. Nothing is connected to it in {part}."
                );
                let raw = flat(source, &list[port + 2..last]);
                let to = list[last].0 + 1;
                (end, to - end, raw, source[end..to].matches('\n').count())
            }
            _ => (end, 0, signal.name.to_owned(), 0),
        };
        let (n, width) = (self.number, signal.width);
        let value = format!(
            "({SET}{n}[{width}] ? {SET}{n}[{}:0] : {raw}){}",
            width - 1,
            "\n".repeat(lines)
        );
        edits.replace(module.file, at, length, value);
        Ok(())
    }
}

/// The registers of the values, one for each control, and the connections of
/// the recorder that sets them. `now` has the wires that show the signals.
pub(super) fn wires(text: &mut String, signals: &[Signal], now: &[String]) -> Vec<String> {
    if signals.is_empty() {
        return vec![".held(32'd0), .seen(32'd0)".into()];
    }
    text.push_str(
        "  wire [4:0] weird_control;\n  wire weird_free, weird_put;\n  wire [31:0] weird_value;\n  reg [31:0] weird_seen = 0;\n",
    );
    let mut seen = "32'd0".to_owned();
    let mut held = Vec::new();
    for (n, (signal, now)) in signals.iter().zip(now).enumerate() {
        let width = signal.width;
        writeln!(
            text,
            "  reg [{width}:0] {SET}{n} = 0;\n  always @(posedge clk) if (weird_control == 5'd{n}) begin\n    if (weird_put) {SET}{n} <= {{1'b1, weird_value[{}:0]}};\n    if (weird_free) {SET}{n} <= 0;\n  end",
            width - 1
        )
        .unwrap();
        held.push(format!("{SET}{n}[{width}]"));
        seen = format!("weird_control == 5'd{n} ? {now} : {seen}");
    }
    for (n, signal) in signals.iter().enumerate() {
        if let Some(pin) = signal.pin {
            let pin = format!("in_{}_{pin}", signal.core);
            writeln!(
                text,
                "  wire {INPUT}{n} = {SET}{n}[1] ? {SET}{n}[0] : {pin};"
            )
            .unwrap();
        }
    }
    held.reverse();
    writeln!(text, "  always @(posedge clk) weird_seen <= {seen};").unwrap();
    vec![
        ".control(weird_control), .free(weird_free), .set(weird_put)".into(),
        ".value_to_set(weird_value), .seen(weird_seen)".into(),
        format!(".held({{{}}})", held.join(", ")),
    ]
}
