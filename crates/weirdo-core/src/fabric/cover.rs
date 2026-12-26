//! Measure what a testbench reaches in the project's Verilog.
//!
//! [`Coverage::mark`] adds statements that note when a branch runs, without
//! moving a line. The simulation prints a mark the first time that it gets to
//! one. The notes are in arrays, which Icarus keeps out of the waves.
use super::format::{self, Kind, Token, flat, split};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    ops::Range,
};
use weird_board_config::fabric::{is_bench, is_source, is_vhdl};

/// What a line that the simulation prints for this module has in front of it.
pub const MARK: char = '\u{1}';

#[derive(Clone, Copy, Debug, PartialEq)]
enum Branch {
    /// The body of an `always` block.
    Block,
    True,
    False,
    Case,
    Loop,
}

#[derive(Debug)]
struct Point {
    branch: Branch,
    /// The point that has to run for this one to be reached.
    parent: Option<usize>,
    line: usize,
    end: usize,
    /// The condition or the label.
    text: String,
    /// The lines of its statements.
    lines: Vec<usize>,
}

/// One `always` block. Without points if it can't be measured.
#[derive(Debug)]
struct Block {
    line: usize,
    /// It checks an assertion.
    check: bool,
    points: Vec<Point>,
}

#[derive(Debug, Default)]
struct Module {
    /// The line and the token where each name is first in the module.
    names: BTreeMap<String, (usize, usize)>,
}

#[derive(Debug, Default)]
struct File {
    blocks: Vec<Block>,
    modules: Vec<Module>,
    /// Lines between `coverage_off` and `coverage_on`.
    off: Vec<Range<usize>>,
}

impl File {
    fn on(&self, line: usize) -> bool {
        !self.off.iter().any(|off| off.contains(&line))
    }
}

/// The bits that a signal had, from the left: `-` for none, `0`, `1` or `b`
/// for both.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Values {
    /// Scopes and name, such as `blinker_tb.dut.count`.
    pub path: String,
    /// Its range, such as `[3:0]`, or nothing.
    pub range: String,
    pub bits: String,
}

/// Something that the testbench doesn't test.
#[derive(Serialize, Debug, PartialEq)]
pub struct Gap {
    pub line: usize,
    pub end: usize,
    pub text: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Hit,
    /// It ran, but not in every way.
    Part,
    Missed,
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct FileReport {
    pub path: String,
    pub lines: BTreeMap<usize, State>,
    pub gaps: Vec<Gap>,
    /// Signals with bits that never changed.
    pub signals: Vec<Gap>,
    /// Blocks that can't be measured, by line.
    pub unread: Vec<usize>,
    /// Lines with a statement, and whether it ran.
    #[serde(skip)]
    statements: Vec<(usize, bool)>,
    #[serde(skip)]
    branches: Vec<(usize, usize, usize, bool)>,
}

/// How many are covered, of how many.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Count(pub usize, pub usize);

impl Count {
    fn add(&mut self, hit: bool) {
        self.0 += usize::from(hit);
        self.1 += 1;
    }
    /// Never 100 unless all are covered.
    pub fn percent(self) -> usize {
        (100 * self.0).checked_div(self.1).unwrap_or(100)
    }
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct Report {
    pub lines: Count,
    pub branches: Count,
    pub bits: Count,
    pub files: Vec<FileReport>,
}

/// What one or more simulations reach.
#[derive(Debug, Default)]
pub struct Coverage {
    files: BTreeMap<String, File>,
    /// Blocks and points that ran, by file.
    blocks: BTreeSet<(String, usize)>,
    points: BTreeSet<(String, usize, usize)>,
    /// Files with a module in a simulation.
    used: BTreeSet<String>,
    /// By file, module and name.
    signals: BTreeMap<(String, usize, String), Values>,
}

impl Coverage {
    /// Add the marks to the circuits among the files.
    pub fn mark(&mut self, files: &mut BTreeMap<String, String>) {
        for (path, text) in files {
            if !is_source(path) || is_bench(path) {
                continue;
            }
            let mut reader = Reader::new(path, text);
            reader.file();
            let Reader { file, edits, .. } = reader;
            let mut out = String::with_capacity(text.len() * 2);
            let mut from = 0;
            let mut edits = edits;
            edits.sort_by_key(|(at, _)| *at);
            for (at, edit) in edits {
                out += &text[from..at];
                out += &edit;
                from = at;
            }
            out += &text[from..];
            *text = out;
            self.files.entry(path.clone()).or_insert(file);
        }
    }

    /// Add what one simulation printed after [`MARK`], and what its signals did.
    pub fn add<'a>(&mut self, marks: impl IntoIterator<Item = &'a str>, values: &[Values]) {
        let mut instances = BTreeMap::new();
        for mark in marks {
            let mut parts = mark.splitn(4, '|');
            let (Some(kind), Some(path), Some(number)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let path = path.to_owned();
            let mut numbers = number.split('.').filter_map(|n| n.parse().ok());
            let Some(number) = numbers.next() else {
                continue;
            };
            match kind {
                "b" => drop(self.blocks.insert((path, number))),
                "p" => {
                    if let Some(point) = numbers.next() {
                        self.points.insert((path, number, point));
                    }
                }
                "m" => {
                    self.used.insert(path.clone());
                    if let Some(instance) = parts.next() {
                        instances.insert(instance.to_owned(), (path, number));
                    }
                }
                _ => (),
            }
        }
        for value in values {
            let Some((instance, name)) = value.path.rsplit_once('.') else {
                continue;
            };
            let Some((path, module)) = instances.get(instance) else {
                continue;
            };
            self.signals
                .entry((path.clone(), *module, name.to_owned()))
                .and_modify(|old| old.merge(value))
                .or_insert_with(|| value.clone());
        }
    }

    pub fn report(&self) -> Report {
        let mut report = Report::default();
        for (path, file) in &self.files {
            let mut out = FileReport {
                path: path.clone(),
                ..Default::default()
            };
            for (number, block) in file.blocks.iter().enumerate() {
                if block.points.is_empty() {
                    if !block.check && self.used.contains(path) && file.on(block.line) {
                        out.unread.push(block.line);
                    }
                } else if self.blocks.contains(&(path.clone(), number)) {
                    self.block(path, file, number, &mut out, &mut report.branches);
                }
            }
            self.changes(path, file, &mut out, &mut report.bits);
            for (&line, &state) in &out.lines {
                report.lines.add(state != State::Missed);
                out.statements.push((line, state != State::Missed));
            }
            let gaps: Vec<usize> = out.gaps.iter().map(|gap| gap.line).collect();
            for line in gaps {
                out.line(line, State::Missed);
            }
            out.gaps.sort_by_key(|gap| gap.line);
            if !(out.lines.is_empty() && out.signals.is_empty() && out.unread.is_empty()) {
                report.files.push(out);
            }
        }
        report
    }

    fn block(
        &self,
        path: &str,
        file: &File,
        number: usize,
        out: &mut FileReport,
        count: &mut Count,
    ) {
        let points = &file.blocks[number].points;
        let mut hit: Vec<bool> = (0..points.len())
            .map(|point| self.points.contains(&(path.to_owned(), number, point)))
            .collect();
        for (at, point) in points.iter().enumerate().rev() {
            if let Some(parent) = point.parent.filter(|_| hit[at]) {
                hit[parent] = true;
            }
        }
        for (at, point) in points.iter().enumerate() {
            let state = if hit[at] { State::Hit } else { State::Missed };
            for &line in point.lines.iter().filter(|&&line| file.on(line)) {
                out.line(line, state);
            }
            if !file.on(point.line) {
                continue;
            }
            count.add(hit[at]);
            out.branches.push((point.line, number, at, hit[at]));
            if hit[at] || point.parent.is_some_and(|parent| !hit[parent]) {
                continue;
            }
            let text = &point.text;
            out.gaps.push(Gap {
                line: point.line,
                end: point.end,
                text: match point.branch {
                    Branch::Block => "This block never ran".into(),
                    Branch::True => format!("{text} was never true"),
                    Branch::False => format!("{text} was never false"),
                    Branch::Case => format!("{text} never came up"),
                    Branch::Loop => format!("{text} never went around"),
                },
            });
        }
    }

    fn changes(&self, path: &str, file: &File, out: &mut FileReport, count: &mut Count) {
        let mut still = Vec::new();
        let from = (path.to_owned(), 0, String::new());
        for ((_, module, name), values) in self
            .signals
            .range(from..)
            .take_while(|((other, ..), _)| other == path)
        {
            let line = file.modules.get(*module).and_then(|m| m.names.get(name));
            let Some(&(line, at)) = line.filter(|(line, _)| file.on(*line)) else {
                continue;
            };
            for bit in values.bits.chars() {
                count.add(bit == 'b');
            }
            if let Some(mut text) = values.still(name) {
                if is_vhdl(path) {
                    let brackets = text.replace('[', "(").replace(']', ")");
                    text = brackets.replace(':', " downto ");
                }
                let end = line;
                still.push((at, Gap { line, end, text }));
            }
        }
        still.sort_by_key(|(at, _)| *at);
        out.signals.extend(still.into_iter().map(|(_, gap)| gap));
    }
}

impl FileReport {
    fn line(&mut self, line: usize, state: State) {
        self.lines
            .entry(line)
            .and_modify(|old| {
                if *old != state {
                    *old = State::Part;
                }
            })
            .or_insert(state);
    }
}

impl Values {
    fn merge(&mut self, other: &Values) {
        // Instances can have different widths. The bits on the right are the same.
        let (long, short) = if other.bits.len() > self.bits.len() {
            (other, &*self)
        } else {
            (&*self, other)
        };
        let skip = long.bits.len() - short.bits.len();
        let mut bits = long.bits[..skip].to_owned();
        for (a, b) in long.bits[skip..].chars().zip(short.bits.chars()) {
            bits.push(match (a, b) {
                ('-', b) => b,
                (a, '-') => a,
                (a, b) if a == b => a,
                _ => 'b',
            });
        }
        let range = long.range.clone();
        self.bits = bits;
        self.range = range;
    }

    /// Which bits never changed, if any.
    fn still(&self, name: &str) -> Option<String> {
        let bits: Vec<char> = self.bits.chars().collect();
        if bits.iter().all(|&bit| bit == 'b') {
            return None;
        }
        if bits.iter().all(|&bit| bit == '-') {
            return Some(format!("{name} never had a value"));
        }
        if bits.iter().all(|&bit| bit == bits[0]) {
            return Some(match bits[..] {
                [bit] => format!("{name} was always {bit}"),
                _ if bits[0] == '0' => format!("{name} was always 0"),
                _ => format!("{name} never changed"),
            });
        }
        if !bits.contains(&'b') {
            return Some(format!("{name} never changed"));
        }
        let range = self.range.trim_matches(['[', ']']);
        let (left, right) = range.split_once(':').unwrap_or((range, range));
        let left: i64 = left.trim().parse().unwrap_or(bits.len() as i64 - 1);
        let right: i64 = right.trim().parse().unwrap_or(0);
        let index = |at: usize| {
            left + if left < right {
                at as i64
            } else {
                -(at as i64)
            }
        };
        let mut parts = Vec::new();
        let mut at = 0;
        while at < bits.len() {
            let from = at;
            while at < bits.len() && bits[at] != 'b' {
                at += 1;
            }
            match at - from {
                0 => at += 1,
                1 => parts.push(format!("{name}[{}]", index(from))),
                _ => parts.push(format!("{name}[{}:{}]", index(from), index(at - 1))),
            }
        }
        if parts.len() > 3 {
            let count = bits.iter().filter(|&&bit| bit != 'b').count();
            return Some(format!(
                "{count} of the {} bits of {name} never changed",
                bits.len()
            ));
        }
        Some(parts.join(", ") + " never changed")
    }
}

impl Report {
    /// What isn't covered, one line for each, and then the totals.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for file in &self.files {
            for gap in file.gaps.iter().chain(&file.signals) {
                let _ = writeln!(out, "{}:{}: {}", file.path, gap.line, gap.text);
            }
            for line in &file.unread {
                let _ = writeln!(out, "{}:{line}: can't measure this block", file.path);
            }
        }
        let totals = [
            ("lines", self.lines),
            ("branches", self.branches),
            ("signal bits", self.bits),
        ]
        .iter()
        .filter(|(_, count)| count.1 > 0)
        .map(|(name, count)| format!("{name} {}% ({} of {})", count.percent(), count.0, count.1))
        .collect::<Vec<_>>();
        if totals.is_empty() {
            return out + "The testbenches run none of the project's circuits";
        }
        out + "Covered: " + &totals.join(", ")
    }

    /// The tracefile of LCOV, which other tools read.
    pub fn lcov(&self) -> String {
        let mut out = String::new();
        for file in &self.files {
            let _ = writeln!(out, "TN:\nSF:{}", file.path);
            let mut branches = Count::default();
            for &(line, block, point, hit) in &file.branches {
                branches.add(hit);
                let _ = writeln!(out, "BRDA:{line},{block},{point},{}", u8::from(hit));
            }
            let _ = writeln!(out, "BRF:{}\nBRH:{}", branches.1, branches.0);
            let mut lines = Count::default();
            for &(line, hit) in &file.statements {
                lines.add(hit);
                let _ = writeln!(out, "DA:{line},{}", u8::from(hit));
            }
            let _ = writeln!(out, "LF:{}\nLH:{}\nend_of_record", lines.1, lines.0);
        }
        out
    }
}

/// What each signal did in a value change dump.
pub fn values(dump: &[u8]) -> Vec<Values> {
    let mut scopes: Vec<String> = Vec::new();
    let mut signals: Vec<(Values, String)> = Vec::new();
    let mut seen: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    let mut lines = dump.split(|&b| b == b'\n');
    for line in lines.by_ref() {
        let line = String::from_utf8_lossy(line);
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["$scope", _, name, ..] => scopes.push(name.to_owned()),
            ["$upscope", ..] => drop(scopes.pop()),
            ["$var", kind, width, id, name, ref range @ ..]
                if !matches!(kind, "parameter" | "real" | "event" | "integer") =>
            {
                let range = range.first().filter(|range| range.starts_with('['));
                let values = Values {
                    path: scopes.join(".") + "." + name,
                    range: range.map_or(String::new(), |range| (*range).to_owned()),
                    bits: String::new(),
                };
                let width = width.parse().unwrap_or(1);
                seen.insert(id.as_bytes().to_vec(), vec![b'-'; width]);
                signals.push((values, id.to_owned()));
            }
            ["$enddefinitions", ..] => break,
            _ => (),
        }
    }
    for line in lines {
        let (value, id) = match line {
            [b'b' | b'B', rest @ ..] => match rest.iter().position(|&b| b == b' ') {
                Some(space) => (&rest[..space], rest[space..].trim_ascii()),
                None => continue,
            },
            [b'0' | b'1' | b'x' | b'z', id @ ..] => (&line[..1], id.trim_ascii()),
            _ => continue,
        };
        let Some(bits) = seen.get_mut(id) else {
            continue;
        };
        let Some(zeros) = bits.len().checked_sub(value.len()) else {
            continue;
        };
        let fill = match value.first() {
            Some(b'0' | b'1') => b'0',
            _ => b'x',
        };
        for (at, bit) in bits.iter_mut().enumerate() {
            let now = if at < zeros { fill } else { value[at - zeros] };
            *bit = match (*bit, now) {
                (old, b'0' | b'1') if old == now => old,
                (b'-', b'0' | b'1') => now,
                (_, b'0' | b'1') => b'b',
                (old, _) => old,
            };
        }
    }
    signals
        .into_iter()
        .map(|(mut values, id)| {
            values.bits = String::from_utf8_lossy(&seen[id.as_bytes()]).into_owned();
            values
        })
        .collect()
}

/// Reads one file and collects what to insert in it.
struct Reader<'a> {
    path: String,
    text: &'a str,
    tokens: Vec<Token<'a>>,
    /// Where each line starts.
    lines: Vec<usize>,
    /// The line of the VHDL that each line comes from, or 0.
    places: Vec<usize>,
    file: File,
    edits: Vec<(usize, String)>,
    /// The points of the block that is being read, and the innermost one.
    points: Vec<Point>,
    inside: usize,
}

/// A condition of translated VHDL about as it was.
fn vhdl(text: &str) -> String {
    let mut out = String::new();
    for word in text.split(' ') {
        let start = word.trim_start_matches(['(', '!']);
        let open = &word[..word.len() - start.len()];
        let body = start.trim_end_matches([')', ',']);
        let close = &start[body.len()..];
        let body = match body.split_once('\'') {
            Some(("1", bit)) if bit.starts_with('b') => format!("'{}'", &bit[1..]),
            Some((_, bits)) => match bits.trim_start_matches('s').split_at_checked(1) {
                Some(("h", digits)) => format!("x\"{digits}\""),
                Some(("b", digits)) => format!("\"{digits}\""),
                Some(("d", digits)) => digits.to_owned(),
                _ => body.to_owned(),
            },
            None => match body {
                "===" | "==" => "=".into(),
                "!==" | "!=" => "/=".into(),
                "&&" => "and".into(),
                "||" => "or".into(),
                _ => body.to_owned(),
            },
        };
        let space = if out.is_empty() { "" } else { " " };
        write!(out, "{space}{}{body}{close}", open.replace('!', "not ")).unwrap();
    }
    out
}

impl<'a> Reader<'a> {
    fn new(path: &str, text: &'a str) -> Self {
        let mut off: Vec<Range<usize>> = Vec::new();
        for (at, line) in text.lines().enumerate() {
            let Some((_, comment)) = line.split_once("//") else {
                continue;
            };
            let open = off.last_mut().filter(|off| off.end == usize::MAX);
            match open {
                Some(open) if comment.contains("coverage_on") => open.end = at + 1,
                None if comment.contains("coverage_off") => off.push(at + 1..usize::MAX),
                _ => (),
            }
        }
        // VHDL comes as Verilog that says where each line was.
        let mut places = Vec::new();
        if text.starts_with("`line ") {
            off.push(0..1);
            let mut place = 0;
            for line in text.lines() {
                if let Some(note) = line.strip_prefix("`line ") {
                    let mut parts = note.split('"');
                    let line = parts.next().and_then(|n| n.trim().parse().ok());
                    let own = parts.next() == Some(path);
                    place = line.filter(|_| own).unwrap_or(0);
                    places.push(0);
                } else {
                    places.push(place);
                    place += usize::from(place > 0);
                }
            }
        }
        let note = |line: &format::Line| line.tokens[0].text.starts_with("`line");
        let lines = split(text).into_iter().filter(|line| !note(line));
        let tokens = lines.flat_map(|line| line.tokens);
        let starts = text.match_indices('\n').map(|(at, _)| at + 1);
        Reader {
            path: path.replace('\\', "\\\\").replace('%', "%%"),
            text,
            tokens: tokens.filter(|token| !token.comment()).collect(),
            lines: std::iter::once(0).chain(starts).collect(),
            places,
            file: File {
                off,
                ..Default::default()
            },
            edits: Vec::new(),
            points: Vec::new(),
            inside: 0,
        }
    }

    fn is(&self, at: usize, text: &str) -> bool {
        self.tokens.get(at).is_some_and(|token| token.is(text))
    }

    fn any(&self, at: usize, texts: &[&str]) -> bool {
        self.tokens.get(at).is_some_and(|token| token.any(texts))
    }

    /// Where a token starts and ends in the text.
    fn span(&self, at: usize) -> Range<usize> {
        let text = self.tokens[at].text;
        let start = text.as_ptr() as usize - self.text.as_ptr() as usize;
        start..start + text.len()
    }

    /// The line of a token, counted from 1.
    fn line(&self, at: usize) -> usize {
        let start = self.span(at).start;
        let line = self.lines.partition_point(|&line| line <= start);
        self.places.get(line - 1).copied().unwrap_or(line)
    }

    /// The code between two tokens as one short line.
    fn code(&self, tokens: Range<usize>) -> String {
        let mut text = flat(&self.tokens[tokens]);
        if !self.places.is_empty() {
            text = vhdl(&text);
        }
        match text.char_indices().nth(60) {
            Some((end, _)) => text[..end].trim_end().to_owned() + "…",
            None => text,
        }
    }

    /// The bracket that closes the one at `at`.
    fn closing(&self, at: usize) -> Option<usize> {
        let mut depth = 0;
        for (n, token) in self.tokens.iter().enumerate().skip(at) {
            if token.any(&["(", "[", "{", "'{", "(*"]) {
                depth += 1;
            } else if token.any(&[")", "]", "}", "*)"]) {
                depth -= 1;
                if depth == 0 {
                    return Some(n);
                }
            }
        }
        None
    }

    /// The bracket that opens the one at `at`.
    fn opening(&self, at: usize) -> Option<usize> {
        let mut depth = 0;
        for n in (0..=at).rev() {
            if self.any(n, &[")", "]", "}", "*)"]) {
                depth += 1;
            } else if self.any(n, &["(", "[", "{", "'{", "(*"]) {
                depth -= 1;
                if depth == 0 {
                    return Some(n);
                }
            }
        }
        None
    }

    fn insert(&mut self, at: usize, text: String) {
        self.edits.push((at, text));
    }

    fn file(&mut self) {
        let mut at = 0;
        let mut module: Option<Module> = None;
        while at < self.tokens.len() {
            let token = &self.tokens[at];
            let word = if token.kind == Kind::Word {
                token.text
            } else {
                ""
            };
            match word {
                "module" | "macromodule" | "interface" if module.is_none() => {
                    if self.any(at + 1, &["automatic", "static"]) {
                        at += 1;
                    }
                    module = Some(Module::default());
                    at += 1;
                }
                "endmodule" | "endinterface" => {
                    if let Some(module) = module.take() {
                        let number = self.file.modules.len();
                        let mark =
                            format!("initial $display(\"\\001m|{}|{number}|%m\"); ", self.path);
                        self.insert(self.span(at).start, mark);
                        self.file.modules.push(module);
                    }
                }
                "function" | "task" => {
                    let end = if word == "task" {
                        "endtask"
                    } else {
                        "endfunction"
                    };
                    let after = (at..self.tokens.len()).find(|&n| self.is(n, end));
                    at = after.unwrap_or(at);
                }
                "always" | "always_ff" | "always_comb" | "always_latch" if module.is_some() => {
                    at = self.always(at);
                    continue;
                }
                _ => {
                    if let Some(module) = &mut module
                        && token.name()
                        && !token.generated()
                        && !self.loose(at)
                    {
                        let name = token.text.trim_start_matches('\\').to_owned();
                        let line = self.line(at);
                        module.names.entry(name).or_insert((line, at));
                    }
                }
            }
            at += 1;
        }
    }

    /// Whether a name belongs to a loop variable, a port of another module or
    /// a value from elsewhere.
    fn loose(&self, at: usize) -> bool {
        at > 0 && self.any(at - 1, &["integer", "int", "genvar", "."])
    }

    /// Mark the block at `at`. Returns the token after it.
    fn always(&mut self, at: usize) -> usize {
        let edits = self.edits.len();
        let number = self.file.blocks.len();
        self.points.clear();
        self.inside = 0;
        let mut start = at;
        if start > 0 && self.is(start - 1, "*)") {
            start = self.opening(start - 1).unwrap_or(start);
        }
        // `if (WIDE) always ...` has no room for a declaration.
        let alone = start > 0
            && (self.any(start - 1, &["else", ":"])
                || self.is(start - 1, ")")
                    && self
                        .opening(start - 1)
                        .is_some_and(|open| open > 0 && self.any(open - 1, &["if", "for"])));
        let place = self.span(start).start;
        self.insert(place, String::new());
        let end = self.timing(at + 1).and_then(|body| {
            let end = self.body(body, Branch::Block, self.line(at), String::new())?;
            Some((body, end))
        });
        let line = self.line(at);
        let Some((_, end)) = end else {
            self.edits.truncate(edits);
            self.file.blocks.push(Block {
                line,
                check: false,
                points: Vec::new(),
            });
            return at + 1;
        };
        // These come from assertions, not from the author.
        if self.tokens[at..end].iter().any(|t| t.generated()) {
            self.edits.truncate(edits);
            self.file.blocks.push(Block {
                line,
                check: true,
                points: Vec::new(),
            });
            return end;
        }
        let path = &self.path;
        let count = self.points.len();
        let mut marks = format!(
            "{}reg weirdo_cover_{number} [0:{}]; initial $display(\"\\001b|{path}|{number}\"); ",
            if alone { "begin " } else { "" },
            count - 1
        );
        for point in 0..count {
            let _ = write!(
                marks,
                "initial begin wait (weirdo_cover_{number}[{point}]); \
                 $display(\"\\001p|{path}|{number}.{point}\"); end "
            );
        }
        self.edits[edits].1 = marks;
        if alone {
            self.insert(self.span(end - 1).end, " end ".into());
        }
        let points = std::mem::take(&mut self.points);
        self.file.blocks.push(Block {
            line,
            check: false,
            points,
        });
        end
    }

    /// The token after `@(...)` and `#...`.
    fn timing(&self, mut at: usize) -> Option<usize> {
        loop {
            if self.is(at, "@") {
                at += 1;
                at = match self.is(at, "(") {
                    true => self.closing(at)? + 1,
                    false => at + 1,
                };
                while self.is(at, ".") {
                    at += 2;
                }
            } else if self.any(at, &["#", "##"]) {
                at += 1;
                at = match self.is(at, "(") {
                    true => self.closing(at)? + 1,
                    false => at + 1,
                };
            } else {
                return Some(at);
            }
        }
    }

    /// Make a statement a point of its own. Returns the token after it.
    fn body(&mut self, at: usize, branch: Branch, line: usize, text: String) -> Option<usize> {
        let point = self.points.len();
        let parent = (branch != Branch::Block).then_some(self.inside);
        self.points.push(Point {
            branch,
            parent,
            line,
            end: line,
            text,
            lines: Vec::new(),
        });
        self.tokens.get(at)?;
        let note = self.note(point);
        // A lone `;` ends the note.
        let note = match self.is(at, ";") {
            true => note.trim_end_matches("; ").to_owned(),
            false => note,
        };
        self.insert(self.span(at).start, format!("begin {note}"));
        let outside = std::mem::replace(&mut self.inside, point);
        let after = self.statement(at)?;
        self.inside = outside;
        self.insert(self.span(after - 1).end, " end ".into());
        self.points[point].end = self.line(after - 1);
        Some(after)
    }

    fn note(&self, point: usize) -> String {
        format!("weirdo_cover_{}[{point}] = 1; ", self.file.blocks.len())
    }

    /// Read a statement. Returns the token after it, or nothing if the code is
    /// too unusual.
    fn statement(&mut self, at: usize) -> Option<usize> {
        let token = self.tokens.get(at)?;
        if token.kind != Kind::Word && !token.any(&[";", "@", "#", "##", "{", "(*", "->", "->>"]) {
            return (token.any(&["++", "--"]))
                .then(|| self.simple(at))
                .flatten();
        }
        match token.text {
            ";" => Some(at + 1),
            "(*" => self.statement(self.closing(at)? + 1),
            "@" | "#" | "##" => self.statement(self.timing(at)?),
            "begin" | "fork" => {
                let mut at = at + 1;
                if self.is(at, ":") {
                    at += 2;
                }
                while !self.any(at, &["end", "join", "join_any", "join_none"]) {
                    at = self.statement(at)?;
                }
                Some(if self.is(at + 1, ":") { at + 3 } else { at + 1 })
            }
            "unique" | "unique0" | "priority" => match self.is(at + 1, "if") {
                true => self.choice(at + 1, true),
                false => self.statement(at + 1),
            },
            "if" => self.choice(at, false),
            "case" | "casex" | "casez" => self.cases(at),
            "for" | "while" | "repeat" | "foreach" => {
                self.ran(at);
                let close = self.closing(at + 1)?;
                let text = self.code(at..close + 1);
                self.body(close + 1, Branch::Loop, self.line(at), text)
            }
            "forever" => self.statement(at + 1),
            "do" => {
                let after = self.statement(at + 1)?;
                self.is(after, "while").then(|| self.simple(after))?
            }
            "wait" if self.is(at + 1, "(") => {
                self.ran(at);
                self.statement(self.closing(at + 1)? + 1)
            }
            "assert" | "assume" | "cover" if !self.is(at + 1, "property") => {
                let open = (at..at + 4).find(|&n| self.is(n, "("))?;
                let mut after = self.closing(open)? + 1;
                if !self.is(after, "else") {
                    after = self.statement(after)?;
                }
                match self.is(after, "else") {
                    true => self.statement(after + 1),
                    false => Some(after),
                }
            }
            _ if self.is(at + 1, ":") && token.name() => self.statement(at + 2),
            _ => self.simple(at),
        }
    }

    /// Note the line of a statement.
    fn ran(&mut self, at: usize) {
        let line = self.line(at);
        self.points[self.inside].lines.push(line);
    }

    /// Read up to the `;`.
    fn simple(&mut self, from: usize) -> Option<usize> {
        let mut at = from;
        while !self.is(at, ";") {
            let token = self.tokens.get(at)?;
            if matches!(token.kind, Kind::Condition | Kind::Directive | Kind::Raw)
                || token.any(&["begin", "end", "else", "if", "case", "endcase", "endmodule"])
            {
                return None;
            }
            at = match token.any(&["(", "[", "{", "'{"]) {
                true => self.closing(at)? + 1,
                false => at + 1,
            };
        }
        if !self.tokens[from].declares() {
            self.ran(from);
        }
        Some(at + 1)
    }

    fn choice(&mut self, at: usize, complete: bool) -> Option<usize> {
        self.ran(at);
        let line = self.line(at);
        let close = self.closing(at + 1)?;
        let text = self.code(at..close + 1);
        let after = self.body(close + 1, Branch::True, line, text.clone())?;
        if !self.is(after, "else") {
            if !complete {
                let point = self.points.len();
                self.points.push(Point {
                    branch: Branch::False,
                    parent: Some(self.inside),
                    line,
                    end: line,
                    text,
                    lines: Vec::new(),
                });
                let note = self.note(point);
                self.insert(self.span(after - 1).end, format!(" else begin {note}end "));
            }
            return Some(after);
        }
        let line = self.line(after);
        if !self.is(after + 1, "if") {
            return self.body(after + 1, Branch::False, line, text);
        }
        // The next `if` has marks for both ways, which tell that this one was false.
        let point = self.points.len();
        self.points.push(Point {
            branch: Branch::False,
            parent: Some(self.inside),
            line,
            end: line,
            text,
            lines: Vec::new(),
        });
        let outside = std::mem::replace(&mut self.inside, point);
        let after = self.choice(after + 1, complete)?;
        self.inside = outside;
        self.points[point].end = self.line(after - 1);
        Some(after)
    }

    fn cases(&mut self, at: usize) -> Option<usize> {
        self.ran(at);
        let close = self.closing(at + 1)?;
        let case = self.code(at..close + 1);
        let mut at = close + 1;
        if self.any(at, &["inside", "matches"]) {
            at += 1;
        }
        while !self.is(at, "endcase") {
            let from = at;
            while !(self.is(at, ":") || self.is(from, "default") && at > from) {
                let token = self.tokens.get(at)?;
                if matches!(token.kind, Kind::Condition | Kind::Directive | Kind::Raw)
                    || token.any(&[";", "begin", "end", "endcase"])
                {
                    return None;
                }
                at = match token.any(&["(", "[", "{", "'{"]) {
                    true => self.closing(at)? + 1,
                    false => at + 1,
                };
            }
            let label = self.code(from..at);
            if self.is(at, ":") {
                at += 1;
            }
            // `default: ;` is there for values that can't be.
            at = if self.is(from, "default") && self.is(at, ";") {
                at + 1
            } else {
                let text = match self.places.is_empty() {
                    true => format!("{label} in {case}"),
                    // The names of the choices are gone.
                    false => "this choice".to_owned(),
                };
                self.body(at, Branch::Case, self.line(from), text)?
            };
        }
        Some(at + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COUNTER: &str = "\
module counter #(parameter MAX = 9) (
  input clk, input reset, input [1:0] mode,
  output reg [3:0] count = 0
);
  integer i;
  always @(posedge clk)
    if (reset) count <= 0;
    else if (mode == 3) begin
      if (count == MAX) count <= 0;
      else count <= count + 1;
    end
  reg [1:0] next;
  always @* begin
    next = mode;
    case (mode)
      2'd0, 2'd1: next = 2;
      2'd2:
        next = 3;
      default: ;
    endcase
  end
endmodule
";

    fn marked(path: &str, text: &str) -> (Coverage, String) {
        let mut files = BTreeMap::from([(path.to_owned(), text.to_owned())]);
        let mut coverage = Coverage::default();
        coverage.mark(&mut files);
        (coverage, files.remove(path).unwrap())
    }

    fn gaps(report: &Report) -> Vec<(usize, &str)> {
        let gaps = report.files.iter().flat_map(|file| &file.gaps);
        gaps.map(|gap| (gap.line, gap.text.as_str())).collect()
    }

    #[test]
    fn marks_keep_every_line() {
        let (_, text) = marked("fabric/counter.v", COUNTER);
        let (old, new) = (COUNTER.lines(), text.lines());
        assert_eq!(old.clone().count(), new.clone().count());
        for (old, new) in old.zip(new) {
            let mut rest = new;
            for token in old.split_whitespace() {
                let at = rest
                    .find(token)
                    .unwrap_or_else(|| panic!("no {token} in {new}"));
                rest = &rest[at + token.len()..];
            }
        }
        assert!(text.contains(
            "if (reset) begin weirdo_cover_0[1] = 1; count <= 0; end \n    else if (mode == 3) begin"
        ));
    }

    #[test]
    fn a_report_names_the_first_thing_that_never_ran() {
        let (mut coverage, _) = marked("fabric/counter.v", COUNTER);
        let file = "fabric/counter.v";
        let mark = |mark: &str| mark.replace('@', file);
        let marks = [
            "m|@|0|tb.dut",
            "b|@|0",
            "b|@|1",
            "p|@|0.0",
            "p|@|0.1",
            "p|@|1.0",
            "p|@|1.1",
        ];
        let marks: Vec<String> = marks.iter().map(|m| mark(m)).collect();
        let values = [
            ("tb.dut.count", "[3:0]", "00bb"),
            ("tb.dut.reset", "", "b"),
            ("tb.dut.mode", "[1:0]", "00"),
        ]
        .map(|(path, range, bits)| Values {
            path: path.into(),
            range: range.into(),
            bits: bits.into(),
        });
        coverage.add(marks.iter().map(String::as_str), &values);
        let report = coverage.report();
        assert_eq!(
            gaps(&report),
            [
                (8, "if (reset) was never false"),
                (17, "2'd2 in case (mode) never came up"),
            ]
        );
        let signals: Vec<_> = report.files[0].signals.iter().map(|s| &s.text).collect();
        assert_eq!(signals, ["mode was always 0", "count[3:2] never changed"]);
        assert_eq!(report.bits, Count(3, 7));
        assert_eq!(report.branches, Count(4, 10));
        assert_eq!(report.files[0].lines[&9], State::Missed);
        assert_eq!(report.files[0].lines[&7], State::Hit);
        assert!(
            report
                .lcov()
                .contains("SF:fabric/counter.v\nBRDA:6,0,0,1\n")
        );
    }

    #[test]
    fn a_nested_branch_tells_that_the_outer_one_ran() {
        let (mut coverage, _) = marked("fabric/counter.v", COUNTER);
        // Only `else count <= count + 1` has a mark of its own here.
        coverage.add(["b|fabric/counter.v|0", "p|fabric/counter.v|0.5"], &[]);
        let report = coverage.report();
        assert_eq!(
            gaps(&report),
            [
                (7, "if (reset) was never true"),
                (8, "if (mode == 3) was never false"),
                (9, "if (count == MAX) was never true"),
            ]
        );
    }

    #[test]
    fn blocks_that_are_not_in_the_simulation_do_not_count() {
        let (coverage, _) = marked("fabric/counter.v", COUNTER);
        assert_eq!(coverage.report(), Report::default());
    }

    #[test]
    fn a_generated_block_without_begin_gets_one() {
        let code =
            "module m(input c);\n  if (1) always @(posedge c) $display;\n  else ;\nendmodule\n";
        let (_, text) = marked("fabric/m.v", code);
        assert!(text.contains("if (1) begin reg weirdo_cover_0 [0:0];"));
        assert!(text.contains("$display; end  end \n"), "{text}");
    }

    #[test]
    fn unusual_code_stays_as_it_is() {
        let code = "module m(input c, a, output reg q);\n  always @(posedge c)\n`ifdef X\n    if (a)\n`endif\n    q <= a;\nendmodule\n";
        let (mut coverage, text) = marked("fabric/m.v", code);
        assert!(!text.contains("weirdo_cover"));
        coverage.add(["m|fabric/m.v|0|tb.dut"], &[]);
        assert_eq!(coverage.report().files[0].unread, [2]);
    }

    #[test]
    fn comments_turn_coverage_off() {
        let code = "module m(input c, a, output reg q);\n  always @(posedge c) begin\n    q <= a;\n    // coverage_off\n    if (a) $fatal;\n    // coverage_on\n  end\nendmodule\n";
        let (mut coverage, _) = marked("fabric/m.v", code);
        coverage.add(["b|fabric/m.v|0", "p|fabric/m.v|0.0"], &[]);
        let report = coverage.report();
        assert_eq!(gaps(&report), []);
        assert_eq!(report.branches, Count(1, 1));
    }

    #[test]
    fn a_dump_tells_which_bits_changed() {
        let dump = "$timescale 1ns $end\n$scope module tb $end\n$var reg 4 ! count [3:0] $end\n$var wire 1 \" up $end\n$var integer 32 # i $end\n$scope module dut $end\n$var wire 4 ! count [3:0] $end\n$upscope $end\n$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\nbx !\n0\"\n$end\n#5\nb0 !\n#6\nb101 !\n1\"\n";
        let values = values(dump.as_bytes());
        let found: Vec<_> = values
            .iter()
            .map(|v| (v.path.as_str(), v.bits.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("tb.count", "0b0b"),
                ("tb.up", "b"),
                ("tb.dut.count", "0b0b")
            ]
        );
        assert_eq!(
            values[0].still("count").unwrap(),
            "count[3], count[1] never changed"
        );
    }
}
