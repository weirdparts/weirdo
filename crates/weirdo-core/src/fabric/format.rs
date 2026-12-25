//! Format Verilog and SystemVerilog.
//!
//! The formatter keeps the author's lines and only changes the space in them:
//! indentation, one space around operators, and columns where the author made
//! some. [`format()`] compares the tokens before and after, so that it can't
//! change what the code means.
use anyhow::{Result, bail, ensure};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Word,
    Number,
    Text,
    Operator,
    LineComment,
    BlockComment,
    /// `ifdef` and its like, which can be anywhere.
    Condition,
    /// Any other directive, up to the end of its line.
    Directive,
    /// A line to keep as it is.
    Raw,
}
use Kind::*;

#[derive(Clone, Debug)]
pub(super) struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    /// Its column before, and the space in front of it, now and before.
    column: usize,
    old_gap: usize,
    gap: usize,
}

impl Token<'_> {
    pub fn is(&self, text: &str) -> bool {
        self.text == text && !matches!(self.kind, Text | LineComment | BlockComment | Raw)
    }
    pub fn any(&self, texts: &[&str]) -> bool {
        texts.iter().any(|text| self.is(text))
    }
    pub fn comment(&self) -> bool {
        matches!(self.kind, LineComment | BlockComment)
    }
    fn width(&self) -> usize {
        self.text.chars().count()
    }
    /// A name that is no keyword, or a macro.
    pub fn name(&self) -> bool {
        self.kind == Word && !KEYWORDS.contains(&self.text)
    }
    /// A register that an assertion needs.
    pub fn generated(&self) -> bool {
        self.text.starts_with("weird_last_") || self.text.starts_with("weird_seq_")
    }
    /// Whether a declaration starts with this token.
    pub fn declares(&self) -> bool {
        self.kind == Word && TYPES.contains(&self.text)
    }
    /// Whether an operator after this token has a left side.
    fn value(&self) -> bool {
        self.name()
            || matches!(self.kind, Number | Text)
            || self.any(&[")", "]", "}", "this", "super", "null"])
    }
}

#[derive(Debug, Default)]
pub(super) struct Line<'a> {
    /// Counted from 1.
    number: usize,
    pub tokens: Vec<Token<'a>>,
    blank_before: bool,
    /// The column of its first token before.
    old: usize,
    indent: usize,
}

const TAB: usize = 4;

/// All words that a value can't be.
#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "always", "always_comb", "always_ff", "always_latch", "and", "assert", "assign", "assume",
    "automatic", "begin", "bind", "bit", "break", "buf", "byte", "case", "casex", "casez",
    "checker", "class", "clocking", "config", "const", "constraint", "continue", "cover",
    "covergroup", "coverpoint", "cross", "default", "defparam", "disable", "do", "else", "end",
    "endcase", "endchecker", "endclass", "endclocking", "endconfig", "endfunction", "endgenerate",
    "endgroup", "endinterface", "endmodule", "endpackage", "endprimitive", "endprogram",
    "endproperty", "endsequence", "endspecify", "endtable", "endtask", "enum", "event", "export",
    "extends", "extern", "final", "for", "force", "foreach", "forever", "fork", "function",
    "generate", "genvar", "if", "iff", "import", "initial", "inout", "input", "inside", "int",
    "integer", "interface", "join", "join_any", "join_none", "local", "localparam", "logic",
    "longint", "macromodule", "modport", "module", "nand", "negedge", "nor", "not", "or",
    "output", "package", "packed", "parameter", "posedge", "primitive", "priority", "program",
    "property", "protected", "pure", "rand", "randc", "randcase", "real", "realtime", "ref",
    "reg", "release", "repeat", "restrict", "return", "sequence", "shortint", "signed",
    "specify", "static", "string", "struct", "super", "supply0", "supply1", "table", "task",
    "this", "null", "time", "tri", "tri0", "tri1", "triand", "trior", "typedef", "union",
    "unique", "unique0", "unsigned", "var", "virtual", "void", "wait", "wand", "while", "wire",
    "with", "wor", "xnor", "xor",
];
#[rustfmt::skip]
const OPERATORS: &[&str] = &[
    "<<<=", ">>>=", "<<<", ">>>", "===", "!==", "==?", "!=?", "<->", "|->", "|=>", "->>", "<<=",
    ">>=", "&&&", "<=", ">=", "==", "!=", "&&", "||", "**", "<<", ">>", "+:", "-:", "+=", "-=",
    "*=", "/=", "%=", "&=", "|=", "^=", "++", "--", "->", "=>", "*>", "::", ":=", ":/", "~&",
    "~|", "~^", "^~", "##", "'{",
];
const DIRECTIONS: &[&str] = &["input", "output", "inout", "ref"];
#[rustfmt::skip]
const TYPES: &[&str] = &[
    "wire", "reg", "logic", "bit", "byte", "int", "integer", "shortint", "longint", "real",
    "realtime", "time", "string", "genvar", "tri", "tri0", "tri1", "triand", "trior", "wand",
    "wor", "supply0", "supply1", "signed", "unsigned", "parameter", "localparam", "const", "var",
    "rand", "randc", "static", "automatic", "event",
];
/// What starts a part of a file, and what ends it.
const PARTS: &[(&str, &str)] = &[
    ("module", "endmodule"),
    ("macromodule", "endmodule"),
    ("interface", "endinterface"),
    ("program", "endprogram"),
    ("package", "endpackage"),
    ("class", "endclass"),
    ("checker", "endchecker"),
    ("primitive", "endprimitive"),
    ("config", "endconfig"),
    ("clocking", "endclocking"),
    ("covergroup", "endgroup"),
    ("property", "endproperty"),
    ("sequence", "endsequence"),
    ("function", "endfunction"),
    ("task", "endtask"),
];
const ENDS: &[&str] = &["end", "endcase", "endgenerate", "endspecify", "endtable"];
const JOINS: &[&str] = &["join", "join_any", "join_none"];

/// The formatted text, or why the code can't be formatted, with a line.
pub fn format(text: &str) -> Result<String> {
    let mut out = once(text)?;
    // Columns can move apart when what is in front of them changes.
    for _ in 0..4 {
        let next = once(&out)?;
        if next == out {
            break;
        }
        out = next;
    }
    Ok(out)
}

fn once(text: &str) -> Result<String> {
    let mut lines = split(text);
    space(&mut lines);
    let tabs = text.lines().filter(|line| line.starts_with('\t')).count();
    let tabs = 2 * tabs > text.lines().filter(|l| l.starts_with([' ', '\t'])).count();
    let unit = if tabs { TAB } else { unit(text) };
    indent(&mut lines, unit)?;
    align(&mut lines);
    indent(&mut lines, unit)?;
    align_comments(&mut lines);
    let out = write(&lines, tabs);
    let plain = |text: &str| -> Vec<String> {
        let tokens = split(text).into_iter().flat_map(|line| line.tokens);
        let text = |token: Token| match token.kind {
            BlockComment => token.text.split_whitespace().collect::<Vec<_>>().join(" "),
            _ => token.text.trim_end().to_owned(),
        };
        tokens.map(text).collect()
    };
    ensure!(
        plain(text) == plain(&out),
        "this code is too unusual to format"
    );
    Ok(out)
}

/// The spaces of one level: four if the code has them, or two.
fn unit(text: &str) -> usize {
    let mut levels = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with("//"))
        .map(leading)
        .filter(|&n| n > 0)
        .peekable();
    if levels.peek().is_none() {
        return 2;
    }
    let (even, odd): (Vec<_>, Vec<_>) = levels.partition(|n| n % 4 == 0);
    if even.len() > 9 * odd.len() { 4 } else { 2 }
}

/// The width of the space at the start of a line.
fn leading(line: &str) -> usize {
    let mut column = 0;
    for c in line.chars() {
        match c {
            '\t' => column = (column / TAB + 1) * TAB,
            ' ' => column += 1,
            _ => break,
        }
    }
    column
}

/// The code of some tokens on one line, with single spaces.
pub(super) fn flat(tokens: &[Token]) -> String {
    let mut out = String::new();
    for (at, token) in tokens.iter().enumerate() {
        if at > 0 && (token.old_gap > 0 || token.column < tokens[at - 1].column) {
            out.push(' ');
        }
        out += token.text;
    }
    out
}

pub(super) fn split(text: &str) -> Vec<Line<'_>> {
    let mut lines: Vec<Line> = Vec::new();
    let mut line = Line::default();
    let bytes = text.as_bytes();
    let (mut at, mut column, mut gap) = (0, 0, 0);
    let (mut newlines, mut attribute, mut table) = (0, false, false);
    let mut number = 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' => {
                if !line.tokens.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    newlines = 0;
                }
                newlines += 1;
                number += 1;
                line.blank_before = newlines > 1 && !lines.is_empty();
                (at, column, gap) = (at + 1, 0, 0);
                continue;
            }
            b'\t' => {
                let to = (column / TAB + 1) * TAB;
                (at, gap, column) = (at + 1, gap + to - column, to);
                continue;
            }
            c if c.is_ascii_whitespace() => {
                (at, gap, column) = (at + 1, gap + 1, column + 1);
                continue;
            }
            _ => (),
        }
        let rest = &text[at..];
        let row = &rest[..rest.find('\n').unwrap_or(rest.len())];
        let last = line.tokens.last();
        let (kind, length) = if table && !row.trim_start().starts_with("endtable") {
            (Raw, row.trim_end().len())
        } else {
            token(rest, row, last, attribute)
        };
        let word = &rest[..length];
        match word {
            "(*" => attribute = true,
            "*)" => attribute = false,
            "table" => table = true,
            "endtable" => table = false,
            _ => (),
        }
        if line.tokens.is_empty() {
            line.old = column;
            line.number = number;
        }
        line.tokens.push(Token {
            kind,
            text: word,
            column,
            old_gap: gap,
            gap,
        });
        at += length;
        number += word.matches('\n').count();
        gap = 0;
        column = match word.rsplit_once('\n') {
            Some((_, last)) => last.chars().count(),
            None => column + word.chars().count(),
        };
        // Lines that the author doesn't want to have formatted.
        if kind == LineComment && word.contains("verilog_format: off") {
            for row in text[at..].split_inclusive('\n').skip(1) {
                let start = row.as_ptr() as usize - text.as_ptr() as usize;
                if row.contains("verilog_format: on") {
                    break;
                }
                lines.push(std::mem::take(&mut line));
                number += 1;
                line.tokens.push(Token {
                    kind: Raw,
                    text: row.trim_end(),
                    column: 0,
                    old_gap: 0,
                    gap: 0,
                });
                at = start + row.trim_end_matches(['\r', '\n']).len();
            }
        }
    }
    if !line.tokens.is_empty() {
        lines.push(line);
    }
    lines
}

/// The kind and the length of the token at the start of `rest`.
fn token(rest: &str, row: &str, last: Option<&Token>, attribute: bool) -> (Kind, usize) {
    let bytes = rest.as_bytes();
    let word = |text: &str| {
        let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'));
        end.unwrap_or(text.len())
    };
    let second = bytes.get(1).copied().unwrap_or_default();
    match bytes[0] {
        b'/' if second == b'/' => (LineComment, row.trim_end().len()),
        b'/' if second == b'*' => {
            let end = rest[2..].find("*/").map_or(rest.len(), |n| n + 4);
            (BlockComment, end)
        }
        b'"' => {
            let mut at = 1;
            while at < bytes.len() && bytes[at] != b'"' {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            let mut end = (at + 1).min(rest.len());
            while !rest.is_char_boundary(end) {
                end += 1;
            }
            (Text, end)
        }
        b'\\' => {
            let end = rest.find(|c: char| c.is_whitespace());
            (Word, end.unwrap_or(rest.len()))
        }
        b'`' => {
            let name = 1 + word(&rest[1..]);
            match &rest[1..name] {
                "ifdef" | "ifndef" | "elsif" => {
                    let space = row[name..].len() - row[name..].trim_start().len();
                    (Condition, name + space + word(&row[name + space..]))
                }
                "else" | "endif" => (Condition, name),
                "define" => {
                    let mut end = row.len();
                    while rest[..end].trim_end_matches('\r').ends_with('\\') && end < rest.len() {
                        let next = &rest[end + 1..];
                        end += 1 + next.find('\n').unwrap_or(next.len());
                    }
                    (Directive, rest[..end].trim_end().len())
                }
                "include"
                | "timescale"
                | "undef"
                | "default_nettype"
                | "line"
                | "pragma"
                | "celldefine"
                | "endcelldefine"
                | "resetall"
                | "unconnected_drive"
                | "nounconnected_drive"
                | "begin_keywords"
                | "end_keywords" => (Directive, row.trim_end().len()),
                _ => (Word, name.max(1)),
            }
        }
        c if c.is_ascii_digit() || c == b'\'' => {
            let digits = |text: &str| {
                let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '?'));
                end.unwrap_or(text.len())
            };
            let mut end = if c == b'\'' { 0 } else { digits(rest) };
            if end > 0 {
                let tail = &rest[end..];
                if tail.starts_with('.') && tail[1..].starts_with(|c: char| c.is_ascii_digit()) {
                    end += 1 + digits(&tail[1..]);
                }
                if rest[..end].ends_with(['e', 'E']) && rest[end..].starts_with(['+', '-']) {
                    end += 1 + digits(&rest[end + 1..]);
                }
            }
            if let Some(based) = rest[end..].strip_prefix('\'') {
                let base = based.trim_start_matches(['s', 'S']);
                let known = |letters: &str| base.starts_with(|c| letters.contains(c));
                if known("bodhBODH") || c == b'\'' && known("01xzXZ") {
                    return (Number, end + 1 + digits(based));
                }
                if end == 0 {
                    return (Operator, if based.starts_with('{') { 2 } else { 1 });
                }
            }
            (Number, end)
        }
        c if c.is_ascii_alphabetic() || c == b'_' || c == b'$' => (Word, word(rest)),
        b'(' if second == b'*' && !rest[2..].trim_start().starts_with(')') => (Operator, 2),
        b'*' if second == b')' && attribute => (Operator, 2),
        b'.' if second == b'*' && last.is_none_or(|t| !t.value()) => (Operator, 2),
        _ => {
            let found = OPERATORS.iter().find(|text| rest.starts_with(**text));
            let one = rest.chars().next().map_or(1, char::len_utf8);
            (Operator, found.map_or(one, |text| text.len()))
        }
    }
}

/// Set the space between the tokens of each line.
fn space(lines: &mut [Line]) {
    // Open brackets, with the `?` that wait for their `:`.
    let mut open: Vec<(String, usize)> = vec![(String::new(), 0)];
    let mut before: Option<Token> = None;
    // Whether the last operator has no left side.
    let mut unary = false;
    // An `enum`, `struct` or `union` waits for its braces.
    let mut members = false;
    for line in lines {
        for (i, token) in line.tokens.iter_mut().enumerate() {
            if matches!(token.kind, Condition | Directive | Raw) {
                token.gap = usize::from(i > 0);
                continue;
            }
            let keep = token.old_gap.min(1);
            if token.comment() {
                token.gap = keep.max(usize::from(token.kind == LineComment));
                continue;
            }
            let ranged = open.iter().any(|(bracket, _)| bracket == "[");
            let inner = open.last().unwrap().clone();
            let ternary = token.is(":") && inner.1 > 0;
            let previous = before.as_ref();
            token.gap = previous.map_or(0, |previous| {
                between(previous, token, &inner, ranged, unary, members, keep)
            });
            // Move on.
            let operator = token.kind == Operator;
            unary = operator
                && !token.any(&[")", "]", "}", "*)", ":", ",", ";", "(", "[", "{", "(*"])
                && (previous.is_none_or(|t| !t.value()) || token.any(&["!", "~"]))
                // `@*` is complete.
                && !previous.is_some_and(|t| t.is("@"));
            match token.text {
                "(" | "[" | "{" | "'{" | "(*" if operator => {
                    let text = match token.text {
                        "{" if members => "members",
                        text => text,
                    };
                    members &= token.text != "{";
                    open.push((text.to_owned(), 0));
                }
                ")" | "]" | "}" | "*)" if operator && open.len() > 1 => drop(open.pop()),
                "?" if operator => open.last_mut().unwrap().1 += 1,
                ":" if ternary => open.last_mut().unwrap().1 -= 1,
                ";" if operator => {
                    open.last_mut().unwrap().1 = 0;
                    members = false;
                }
                "enum" | "struct" | "union" => members = true,
                _ => (),
            }
            before = Some(token.clone());
        }
    }
}

fn between(
    previous: &Token,
    token: &Token,
    (bracket, ternaries): &(String, usize),
    ranged: bool,
    unary: bool,
    members: bool,
    keep: usize,
) -> usize {
    let is = |texts: &[&str]| token.any(texts);
    let was = |texts: &[&str]| previous.any(texts);
    if previous.text.starts_with('\\') {
        return 1;
    }
    if is(&["(*"]) || was(&["(*", "*)"]) || is(&["*)"]) {
        return if was(&["("]) { 0 } else { 1 };
    }
    if is(&[";"]) && was(&[":"]) {
        return 1;
    }
    if is(&[";", ",", ")", "]"]) || was(&["(", "[", "'{"]) {
        return 0;
    }
    if was(&["{"]) || is(&["}"]) {
        return if bracket == "members" { keep } else { 0 };
    }
    if was(&[",", ";"]) {
        return 1;
    }
    if is(&["::", "'"]) || was(&["::", "'", ".", "#", "##", "@"]) {
        return 0;
    }
    if is(&[".", ".*"]) {
        return if previous.value() { keep } else { 1 };
    }
    if is(&[":"]) {
        let block = was(&["begin", "fork"]) || previous.text.starts_with("end");
        return match (*ternaries > 0, bracket.as_str()) {
            (true, _) => 1,
            // `[7:0]` and the delays `(1:2:3)`.
            (_, "[" | "(") => keep,
            _ => usize::from(block || JOINS.contains(&previous.text)),
        };
    }
    if was(&[":"]) {
        let tight = matches!(bracket.as_str(), "[" | "(") && *ternaries == 0;
        return if tight { previous.gap.min(1) } else { 1 };
    }
    if unary && previous.kind == Operator {
        return usize::from(was(&["->", "->>", "=", "<="]));
    }
    if is(&["++", "--"]) && previous.value() {
        return 0;
    }
    // `[W-1:0]` and `2**n` stay as they are, with the same space on both sides.
    let close = |t: &Token| t.kind == Operator && !t.value() && (ranged || t.is("**"));
    if close(previous) {
        return previous.gap.min(1);
    }
    if is(&["{"]) {
        // `{4{a}}`, but `enum logic [1:0] {`.
        let repeats = bracket == "{" && previous.value();
        return if repeats && !members { 0 } else { 1 };
    }
    if is(&["("]) {
        return match previous.kind {
            Word if previous.text.starts_with('$') => 0,
            Word if previous.name() || was(&["this", "super"]) => keep,
            Operator if ranged => keep,
            _ => 1,
        };
    }
    if is(&["["]) {
        return match previous.kind {
            Word if !previous.name() => 1,
            Operator if !previous.value() => 1,
            _ => keep,
        };
    }
    if close(token) || token.text.starts_with('\'') && previous.value() {
        return keep;
    }
    1
}

/// What the code is inside of, from the outside in. `base` is the indentation
/// of what it belongs to.
#[derive(Clone, Debug)]
enum Frame {
    /// The code between `begin` and `end` and the like.
    Block {
        base: usize,
        end: &'static str,
        /// The line it starts in.
        line: usize,
    },
    /// `if (...)` and the like, before the statement that it is for.
    Control { base: usize, kind: Control },
    Bracket {
        base: usize,
        /// The indentation of its line before.
        old: usize,
        /// Nothing follows it in its line.
        hanging: bool,
        /// Statements in braces, and the statement that these are a part of.
        around: Option<Statement>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    If,
    /// An `if` whose statement is complete and that has an `else`.
    Then,
    Case,
    Other,
}

#[derive(Clone, Debug, Default)]
struct Statement {
    /// The indentation of its first line, now and before.
    base: usize,
    old: usize,
    /// It starts a part of the file that ends with this.
    part: Option<&'static str>,
    /// It has no `:` of a `case` label yet, and as many `?`.
    label: bool,
    ternaries: usize,
    /// Its braces have statements in them.
    braces: bool,
    /// It can be a macro that needs no semicolon.
    call: bool,
    /// It is the condition of something.
    control: Option<Control>,
    /// Words such as `extern`, after which a function has no body.
    bare: bool,
    words: usize,
}

#[derive(Clone, Default)]
struct State {
    line: usize,
    frames: Vec<Frame>,
    statement: Option<Statement>,
    /// Tokens of a name after `begin` or `end`, and whether that completes a statement.
    named: usize,
    ends: bool,
}

/// The line that a token is in.
struct Place {
    indent: usize,
    old: usize,
    first: bool,
    last: bool,
}

impl State {
    /// The indentation of a line that starts a statement with `first`.
    fn start(&self, first: Option<&Token>, unit: usize) -> usize {
        match self.frames.last() {
            Some(Frame::Control { base, kind }) => {
                let same = first.is_some_and(|t| t.any(&["begin", "fork"]));
                base + if same || *kind == Control::Then {
                    0
                } else {
                    unit
                }
            }
            Some(Frame::Block { base, .. } | Frame::Bracket { base, .. }) => base + unit,
            None => 0,
        }
    }

    /// The indentation of a statement that starts at `place`.
    fn base(&self, place: &Place) -> usize {
        match self.frames.last() {
            Some(Frame::Control { base, .. }) if !place.first => *base,
            _ => place.indent,
        }
    }

    /// A statement is complete, and with it those that it is a part of.
    fn complete(&mut self, next: Option<&Token>) {
        self.statement = None;
        while let Some(Frame::Control { kind, .. }) = self.frames.last_mut() {
            if *kind == Control::If && next.is_some_and(|t| t.is("else")) {
                *kind = Control::Then;
                return;
            }
            self.frames.pop();
        }
    }

    fn control(&mut self, base: usize, kind: Control) {
        self.statement = None;
        self.frames.push(match kind {
            Control::Case => Frame::Block {
                base,
                end: "endcase",
                line: self.line,
            },
            kind => Frame::Control { base, kind },
        });
    }

    /// Whether a statement starts with a label of a `case`.
    fn labels(&self) -> bool {
        matches!(self.frames.last(), Some(Frame::Block { end, .. }) if *end == "endcase")
    }

    /// Where the block that `end` closes is.
    fn opener(&self, end: &str) -> Option<usize> {
        let end = if JOINS.contains(&end) { "join" } else { end };
        self.frames
            .iter()
            .rposition(|frame| matches!(frame, Frame::Block { end: other, .. } if *other == end))
    }
}

/// Set the indentation of each line.
fn indent(lines: &mut [Line], unit: usize) -> Result<()> {
    let mut state = State::default();
    // The states at each `ifdef`, and at the end of its first branch.
    let mut branches: Vec<(State, Option<State>)> = Vec::new();
    for row in 0..lines.len() {
        let (done, rest) = lines.split_at_mut(row);
        let (line, rest) = rest.split_first_mut().unwrap();
        let first = &line.tokens[0];
        state.line = line.number;
        line.indent = match first.kind {
            Raw if line.old == 0 => 0,
            Raw => state.start(None, unit),
            Condition | Directive if line.old == 0 => 0,
            _ => place(&state, first, line.old, done, rest, unit),
        };
        for (i, token) in line.tokens.iter().enumerate() {
            match token.kind {
                LineComment | BlockComment | Directive | Raw => continue,
                Condition if token.text == "`endif" => {
                    if let Some((_, Some(first))) = branches.pop() {
                        state = first;
                    }
                    continue;
                }
                Condition if token.text == "`else" || token.text.starts_with("`elsif") => {
                    if let Some((start, first)) = branches.last_mut() {
                        let end = std::mem::replace(&mut state, start.clone());
                        first.get_or_insert(end);
                    }
                    continue;
                }
                Condition => {
                    branches.push((state.clone(), None));
                    continue;
                }
                _ => (),
            }
            let code = |t: &&Token| !t.comment() && !matches!(t.kind, Condition | Directive | Raw);
            let mut here = line.tokens[i + 1..].iter().filter(code);
            let last = here.clone().next().is_none();
            let mut later = rest.iter().flat_map(|line| &line.tokens).filter(code);
            let mut next = || here.next().or_else(|| later.next());
            let next = [next(), next(), next()];
            let place = Place {
                indent: line.indent,
                old: line.old,
                first: i == 0,
                last,
            };
            let end = PARTS.iter().any(|(_, end)| token.is(end)) || token.any(ENDS);
            if end && state.statement.is_none() {
                let Some(at) = state.opener(token.text) else {
                    bail!("line {}: `{}` has nothing to end", line.number, token.text);
                };
                complete(&state.frames[at + 1..])?;
            }
            advance(&mut state, token, &place, next);
        }
    }
    complete(&state.frames)
}

/// These parts end where they are.
fn complete(frames: &[Frame]) -> Result<()> {
    for frame in frames {
        if let Frame::Block { end, line, .. } = frame {
            bail!("line {line}: this has no `{end}`");
        }
    }
    Ok(())
}

/// The indentation of a line that starts with `first`, `old` before.
fn place(
    state: &State,
    first: &Token,
    old: usize,
    done: &[Line],
    rest: &[Line],
    unit: usize,
) -> usize {
    let bracket = match state.frames.last() {
        Some(Frame::Bracket {
            base,
            hanging,
            around,
            ..
        }) => {
            if first.any(&[")", "]", "}", "*)"]) && (*hanging || around.is_some()) {
                return *base;
            }
            if *hanging && state.statement.as_ref().is_none_or(|_| around.is_none()) {
                return base + unit;
            }
            around.is_none()
        }
        _ => false,
    };
    if !bracket && state.statement.is_none() {
        if first.kind == Word
            && let Some(at) = state.opener(first.text)
            && let Frame::Block { base, .. } = state.frames[at]
        {
            return base;
        }
        // A comment goes with what it stands above.
        let mut later = rest.iter().flat_map(|line| &line.tokens);
        let about = match first.comment() {
            true => later.find(|t| !t.comment()),
            false => Some(first),
        };
        return state.start(about, unit);
    }
    // In the middle of a statement, where the author's columns count.
    let (from, before, inside) = match (&state.statement, state.frames.last()) {
        (Some(statement), _) => (statement.base, statement.old, bracket),
        (_, Some(Frame::Bracket { base, old, .. })) => (*base, *old, true),
        _ => return state.start(None, unit),
    };
    if old <= before {
        return from + if inside { unit } else { 2 * unit };
    }
    let above = done.last().unwrap();
    let mut column = above.indent;
    for (i, token) in above.tokens.iter().enumerate() {
        column += if i == 0 { 0 } else { token.gap };
        if token.column == old && !token.comment() {
            return column.max(from + 1);
        }
        column += token.width();
    }
    if old >= above.old && above.old > before {
        above.indent + old - above.old
    } else {
        from + old - before
    }
}

/// Go past one token.
fn advance(state: &mut State, token: &Token, place: &Place, next: [Option<&Token>; 3]) {
    let next_is = |texts: &[&str]| next[0].is_some_and(|t| t.any(texts));
    let named = next_is(&[":"]);
    if state.named > 0 {
        state.named -= 1;
        if state.named == 0 && std::mem::take(&mut state.ends) {
            state.complete(next[0]);
        }
        return;
    }
    let operator = token.kind == Operator;
    // Brackets.
    if operator && token.any(&["(", "[", "{", "'{", "(*"]) {
        let braces = token.is("{") && state.statement.as_ref().is_some_and(|s| s.braces);
        if state.statement.is_none() && !token.is("(*") {
            state.statement = Some(Statement {
                base: state.base(place),
                old: place.old,
                label: state.labels(),
                ..Statement::default()
            });
        }
        state.frames.push(Frame::Bracket {
            base: place.indent,
            old: place.old,
            hanging: place.last,
            around: if braces { state.statement.take() } else { None },
        });
        return;
    }
    if operator && token.any(&[")", "]", "}", "*)"]) {
        let open = state
            .frames
            .iter()
            .rposition(|frame| matches!(frame, Frame::Bracket { .. }));
        let Some(open) = open else { return };
        if let Frame::Bracket {
            around: Some(around),
            ..
        } = state.frames.swap_remove(open)
        {
            state.statement = Some(around);
            state.frames.truncate(open);
            // The braces of a `constraint` end it.
            if state.statement.as_ref().is_some_and(|s| s.words == 0) && !next_is(&[";", ","]) {
                state.complete(next[0]);
            }
            return;
        }
        state.frames.truncate(open);
        if matches!(
            state.frames.last(),
            Some(Frame::Bracket { around: None, .. })
        ) {
            return;
        }
        let Some(statement) = &state.statement else {
            return;
        };
        if let (Some(kind), ")") = (statement.control, token.text) {
            let base = statement.base;
            state.control(base, kind);
        } else if statement.call && place.last && !next_is(&[";", ".", ",", "(", "[", ")"]) {
            state.complete(next[0]);
        }
        return;
    }
    if matches!(
        state.frames.last(),
        Some(Frame::Bracket { around: None, .. })
    ) {
        return;
    }

    if operator && token.is(";") {
        match state.statement.take() {
            Some(Statement {
                part: Some(end),
                base,
                ..
            }) => state.frames.push(Frame::Block {
                base,
                end,
                line: state.line,
            }),
            _ => state.complete(next[0]),
        }
        return;
    }
    let base = state.base(place);
    if state.statement.is_none() {
        // The start of a statement.
        match token.text {
            "begin" | "fork" | "generate" | "specify" | "table" => {
                let end = match token.text {
                    "begin" => "end",
                    "fork" => "join",
                    "generate" => "endgenerate",
                    "specify" => "endspecify",
                    _ => "endtable",
                };
                let line = state.line;
                state.frames.push(Frame::Block { base, end, line });
                state.named = if named { 2 } else { 0 };
                return;
            }
            word if token.kind == Word && state.opener(word).is_some() => {
                state.frames.truncate(state.opener(word).unwrap());
                if named {
                    (state.named, state.ends) = (2, true);
                } else {
                    state.complete(next[0]);
                }
                return;
            }
            "else" => {
                match state.frames.last_mut() {
                    Some(Frame::Control { kind, .. }) if *kind == Control::Then => {
                        *kind = Control::Other;
                    }
                    _ => state.control(base, Control::Other),
                }
                return;
            }
            "initial" | "final" | "forever" | "do" | "always" | "always_comb" | "always_ff"
            | "always_latch" => {
                state.control(base, Control::Other);
                return;
            }
            "randcase" => {
                state.control(base, Control::Case);
                return;
            }
            "unique" | "unique0" | "priority" => return,
            "inside" | "matches" => return,
            _ => (),
        }
        let label = state.labels();
        if label && token.is("default") && !named {
            state.control(base, Control::Other);
            return;
        }
        state.statement = Some(Statement {
            base,
            old: place.old,
            label,
            call: token.text.starts_with('`'),
            control: match token.text {
                "if" => Some(Control::If),
                "case" | "casex" | "casez" => Some(Control::Case),
                "for" | "foreach" | "while" | "repeat" | "wait" => Some(Control::Other),
                "@" if operator && next_is(&["("]) => Some(Control::Other),
                _ => None,
            },
            bare: token.any(&["extern", "pure", "import", "export", "typedef", "assert"])
                || token.any(&["assume", "cover", "restrict", "expect", "disable", "wait"]),
            ..Statement::default()
        });
        // `@* a = b;`, `@clk a = b;`
        if token.is("@") && !next_is(&["("]) {
            state.control(base, Control::Other);
            state.named = 1;
            return;
        }
        if token.text.starts_with('`') && place.last && !next_is(&[";", ".", ",", "(", "["]) {
            state.complete(next[0]);
            return;
        }
    }
    let statement = state.statement.as_mut().unwrap();
    statement.words += 1;
    if operator {
        match token.text {
            "?" => statement.ternaries += 1,
            ":" if statement.ternaries > 0 => statement.ternaries -= 1,
            ":" if statement.label => {
                let base = statement.base;
                state.control(base, Control::Other);
            }
            "@" if statement.part.is_none() => (),
            _ => (),
        }
        return;
    }
    let part = PARTS.iter().find(|(start, _)| token.is(start));
    match part {
        // `virtual interface bus b;` and `property` in an `assert` start nothing.
        Some((start, end)) if !statement.bare && statement.part.is_none() => {
            let variable = statement.words > 1 && *start == "interface";
            let clock = *start == "clocking" && next[1].is_some_and(|t| t.is(";"));
            statement.part = (!variable && !clock).then_some(*end);
        }
        _ => (),
    }
    if token.any(&[
        "struct",
        "union",
        "constraint",
        "coverpoint",
        "cross",
        "with",
    ]) {
        statement.braces = true;
        if token.is("constraint") {
            statement.words = 0;
        }
    }
}

/// Where the columns of a line are, by token, and what kind of line it is.
fn columns(line: &Line) -> Option<(&'static str, Vec<Option<usize>>)> {
    let tokens = &line.tokens;
    let code = tokens.iter().take_while(|t| !t.comment()).count();
    let tokens = &tokens[..code];
    let first = tokens.first()?;
    if tokens
        .iter()
        .any(|t| matches!(t.kind, Condition | Directive | Raw))
    {
        return None;
    }
    // At the outer level of this line.
    let find = |from: usize, texts: &[&str], stop: &[&str]| {
        let mut depth = 0;
        for (i, token) in tokens.iter().enumerate().skip(from) {
            if depth == 0 && token.any(texts) {
                return Some(i);
            }
            if depth == 0 && token.any(stop) {
                return None;
            }
            if token.any(&["(", "[", "{", "'{", "(*"]) {
                depth += 1;
            } else if token.any(&[")", "]", "}", "*)"]) {
                depth -= 1;
            }
        }
        None
    };
    if first.is(".") {
        let open = tokens.get(2).filter(|t| t.is("("));
        return Some(("connection", vec![open.map(|_| 2)]));
    }
    let port = first.any(DIRECTIONS);
    if port || first.any(TYPES) {
        let mut at = usize::from(port);
        let mut cells = Vec::new();
        let start = at;
        while let Some(token) = tokens.get(at) {
            let user = tokens.get(at + 1).filter(|_| token.name());
            let user = user.is_some_and(|t| t.kind == Word && !t.text.starts_with('`'));
            if !token.any(TYPES) && !user {
                break;
            }
            at += 1;
        }
        cells.push((at > start && port).then_some(start));
        let range = at;
        while tokens.get(at).is_some_and(|t| t.is("[")) {
            let mut depth = 0;
            while let Some(token) = tokens.get(at) {
                at += 1;
                depth += usize::from(token.is("["));
                depth -= usize::from(token.is("]"));
                if depth == 0 {
                    break;
                }
            }
        }
        cells.push((at > range).then_some(range));
        cells.push(tokens.get(at).filter(|t| t.kind == Word).map(|_| at));
        cells.push(find(at, &["="], &[",", ";"]));
        return Some((if port { "port" } else { "declaration" }, cells));
    }
    let case = first.kind == Number || first.name() || first.any(&["default", "{"]);
    if case
        && let Some(colon) = find(0, &[":"], &["?", "=", "<=", ";"])
        && colon + 1 < tokens.len()
    {
        return Some(("case", vec![Some(colon + 1)]));
    }
    if first.name() || first.any(&["assign", "{"]) {
        let equals = find(0, &["=", "<="], &["?", ";", "("]).filter(|&at| at > 0)?;
        return Some(("assignment", vec![Some(equals)]));
    }
    None
}

/// Line up the columns of neighboring lines where the author did.
fn align(lines: &mut [Line]) {
    for row in 0..lines.len() {
        for at in 1..lines[row].tokens.len() {
            if lines[row].tokens[at].gap == 1 && lined_up(lines, row, at) {
                lines[row].tokens[at].gap = lines[row].tokens[at].old_gap;
            }
        }
    }
    let kinds: Vec<_> = lines.iter().map(columns).collect();
    let mut from = 0;
    while from < lines.len() {
        let Some((kind, _)) = &kinds[from] else {
            from += 1;
            continue;
        };
        let mut to = from + 1;
        while to < lines.len()
            && !lines[to].blank_before
            && lines[to].indent == lines[from].indent
            && kinds[to].as_ref().is_some_and(|(other, _)| other == kind)
        {
            to += 1;
        }
        let cells: Vec<&Vec<Option<usize>>> = (from..to)
            .map(|row| &kinds[row].as_ref().unwrap().1)
            .collect();
        group(&mut lines[from..to], &cells);
        from = to;
    }
}

/// Whether the author lined this token up with one above or below it.
fn lined_up(lines: &[Line], row: usize, at: usize) -> bool {
    let token = &lines[row].tokens[at];
    let near = |row: Option<usize>| {
        let line = row.and_then(|row| lines.get(row));
        line.is_some_and(|line| {
            line.tokens
                .iter()
                .skip(1)
                .any(|t| t.column == token.column && !t.comment())
        })
    };
    token.old_gap > 1 && (near(row.checked_sub(1)) || near(Some(row + 1)))
}

fn group(lines: &mut [Line], cells: &[&Vec<Option<usize>>]) {
    if lines.len() < 2 {
        return;
    }
    for column in 0..cells[0].len() {
        let rows: Vec<(usize, usize)> = cells
            .iter()
            .enumerate()
            .filter_map(|(row, cells)| cells[column].map(|at| (row, at)))
            .collect();
        let old = || rows.iter().map(|&(row, at)| lines[row].tokens[at].old_gap);
        if old().all(|gap| gap < 2) {
            for (row, at) in rows {
                let token = &mut lines[row].tokens[at];
                token.gap = token.gap.min(1);
            }
            continue;
        }
        let ends: Vec<usize> = rows
            .iter()
            .map(|&(row, at)| width(&lines[row].tokens[..at]))
            .collect();
        // Named connections can do without a space.
        let bracket = |&(row, at): &(usize, usize)| lines[row].tokens[at].is("(");
        let gap = match rows.iter().any(bracket) {
            true => old().min().unwrap_or(1).min(1),
            false => 1,
        };
        let to = ends.iter().max().map_or(0, |end| end + gap);
        for ((row, at), end) in rows.into_iter().zip(ends) {
            lines[row].tokens[at].gap = to - end;
        }
    }
}

/// The columns that these tokens take.
fn width(tokens: &[Token]) -> usize {
    let first = tokens.first().map_or(0, |token| token.gap);
    tokens.iter().map(|t| t.gap + t.width()).sum::<usize>() - first
}

fn comment<'a>(line: &Line<'a>) -> Option<Token<'a>> {
    let last = line.tokens.last();
    last.filter(|t| t.kind == LineComment).cloned()
}

/// The same for the comments behind the code.
fn align_comments(lines: &mut [Line]) {
    let mut from = 0;
    while from < lines.len() {
        // The rows with their code's width, or none if the comment above goes on.
        let mut rows: Vec<(usize, Option<usize>, Token)> = Vec::new();
        for (row, line) in lines.iter().enumerate().skip(from) {
            let Some(token) = comment(line).filter(|_| rows.is_empty() || !line.blank_before)
            else {
                break;
            };
            let code = &line.tokens[..line.tokens.len() - 1];
            let above = rows.last().map(|(_, _, token)| token.column);
            if code.is_empty() && above != Some(token.column) {
                break;
            }
            let end = (!code.is_empty()).then(|| line.indent + width(code));
            rows.push((row, end, token));
        }
        from += rows.len().max(1);
        let gaps = || rows.iter().filter(|r| r.1.is_some()).map(|r| r.2.old_gap);
        let Some(least) = gaps().min().map(|gap| gap.clamp(1, 2)) else {
            continue;
        };
        let wide = gaps().count() > 1 && gaps().any(|gap| gap > 2);
        let widest = rows.iter().filter_map(|row| row.1).max().unwrap();
        let mut column = 0;
        for (row, end, token) in rows {
            if let Some(end) = end {
                column = if wide {
                    widest + least
                } else {
                    end + token.old_gap.clamp(1, 2)
                };
                lines[row].tokens.last_mut().unwrap().gap = column - end;
            } else {
                lines[row].indent = column;
            }
        }
    }
}

fn write(lines: &[Line], tabs: bool) -> String {
    let mut out = String::new();
    for line in lines {
        if line.blank_before {
            out.push('\n');
        }
        let raw = line.tokens[0].kind == Raw && line.tokens[0].column == 0;
        let indent = if raw { 0 } else { line.indent };
        if tabs {
            out.push_str(&"\t".repeat(indent / TAB));
            out.push_str(&" ".repeat(indent % TAB));
        } else {
            out.push_str(&" ".repeat(indent));
        }
        let mut column = indent;
        for (i, token) in line.tokens.iter().enumerate() {
            let gap = if i == 0 { 0 } else { token.gap };
            out.push_str(&" ".repeat(gap));
            column += gap;
            if token.kind == BlockComment {
                // Its other lines move along.
                for (n, row) in token.text.lines().enumerate() {
                    if n > 0 {
                        out.push('\n');
                        let old = leading(row) + column;
                        if !row.trim().is_empty() {
                            out.push_str(&" ".repeat(old.saturating_sub(token.column)));
                        }
                    }
                    out.push_str(if n > 0 { row.trim() } else { row.trim_end() });
                }
            } else if token.kind == Directive {
                let rows: Vec<&str> = token.text.lines().map(str::trim_end).collect();
                out.push_str(&rows.join("\n"));
            } else {
                out.push_str(token.text);
            }
            column += token.width();
        }
        out.push('\n');
    }
    out
}

pub fn is_formatted(path: &str) -> bool {
    [".v", ".sv", ".vh", ".svh"]
        .iter()
        .any(|end| path.ends_with(end))
}

/// The files among these that change, with their new text, and what to say.
/// `check` only looks for them.
pub fn files(
    files: &BTreeMap<String, String>,
    check: bool,
) -> Result<(BTreeMap<String, String>, String)> {
    let mut changes = BTreeMap::new();
    let mut problems = Vec::new();
    for (path, text) in files {
        ensure!(is_formatted(path), "{path}: not a Verilog file");
        match format(text) {
            Ok(new) if new != *text => drop(changes.insert(path.clone(), new)),
            Ok(_) => (),
            Err(error) => problems.push(format!("{path}: {error}")),
        }
    }
    ensure!(problems.is_empty(), "{}", problems.join("\n"));
    let names: Vec<&str> = changes.keys().map(String::as_str).collect();
    let names = names.join("\n");
    if check {
        ensure!(changes.is_empty(), "not formatted:\n{names}");
    }
    let message = match changes.len() {
        0 => "All Verilog is formatted already.".to_owned(),
        _ => format!("Formatted:\n{names}"),
    };
    Ok((changes, message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(text: &str, formatted: &str) {
        assert_eq!(format(text).unwrap(), formatted);
        assert_eq!(format(formatted).unwrap(), formatted);
    }

    #[test]
    fn statements_are_indented_by_what_they_are_in() {
        check(
            "module a#(parameter W=8)(input clk,rst_n,
output reg [W-1:0]q);


always@(posedge clk or negedge rst_n)
if(!rst_n)
q<=0;
else if(q[0]) begin
unique casez(q)
8'b1???:q<=1;
{2'd1,x}:begin q<=2; end
default:
q<=~q;
endcase
end else
q<=q+1;
generate for(genvar i=0;i<W;i++)begin:g
sub#(.N(i))s(
.a(q[i]),
.b(-q[i])
);
end:g endgenerate
endmodule",
            "module a #(parameter W = 8) (input clk, rst_n,
  output reg [W-1:0] q);

  always @(posedge clk or negedge rst_n)
    if (!rst_n)
      q <= 0;
    else if (q[0]) begin
      unique casez (q)
        8'b1???: q <= 1;
        {2'd1, x}: begin q <= 2; end
        default:
          q <= ~q;
      endcase
    end else
      q <= q + 1;
  generate for (genvar i = 0; i < W; i++) begin : g
    sub #(.N(i)) s(
      .a(q[i]),
      .b(-q[i])
    );
  end : g endgenerate
endmodule
",
        );
    }

    #[test]
    fn columns_stay_columns() {
        // The author made some, which the longer name moves.
        check(
            "module a (
  input wire       clk,
  input wire [7:0] data,
  output       reg  much_longer = 1
);
  assign a    = 1; // one
  assign bbbbbb = a ? 1 :
                  b ? 2 : 3;   // two
                               // and more
  wire c = 1;
  wire [3:0] d = 2;
endmodule
",
            "module a (
  input  wire       clk,
  input  wire [7:0] data,
  output reg        much_longer = 1
);
  assign a      = 1; // one
  assign bbbbbb = a ? 1 :
                  b ? 2 : 3;  // two
                              // and more
  wire c = 1;
  wire [3:0] d = 2;
endmodule
",
        );
    }

    #[test]
    fn operators_get_space_and_signs_do_not() {
        for (text, formatted) in [
            ("assign a=b?-c:~|d&&!e;", "assign a = b ? -c : ~|d && !e;"),
            (
                "assign a = b[ 7 : 4 ]+b[W-1:0]*2**3;",
                "assign a = b[7 : 4] + b[W-1:0] * 2**3;",
            ),
            (
                "assign a={ {(W){1'b0}},8 'hff };",
                "assign a = {{(W){1'b0}}, 8 'hff};",
            ),
            (
                "assign a = 8'(b)+pkg :: C-$signed (d.e);",
                "assign a = 8'(b) + pkg::C - $signed(d.e);",
            ),
            ("always@* a=1.5e-3;", "always @* a = 1.5e-3;"),
            ("always@(*)a<=#1 b;", "always @(*) a <= #1 b;"),
            ("(*keep*)reg a=0 ;", "(* keep *) reg a = 0;"),
            ("wire \\a+b ,c;", "wire \\a+b , c;"),
            (
                "assert property(@(posedge clk)a|->##[1:$]!b);",
                "assert property (@(posedge clk) a |-> ##[1:$] !b);",
            ),
            ("import p::*;", "import p::*;"),
            (
                "typedef enum logic[1:0]{A,B}t;",
                "typedef enum logic [1:0] {A, B} t;",
            ),
            (
                "initial $display(\"a  =%d\",a);",
                "initial $display(\"a  =%d\", a);",
            ),
        ] {
            check(text, &(formatted.to_owned() + "\n"));
        }
    }

    #[test]
    fn directives_and_marked_code_stay_as_they_are() {
        check(
            "`define ADD(a,b) \\
      (a+b)
module a;
`ifdef B
initial begin
`else
initial begin:other
`endif
`uvm_info(\"x\",y)
b=1;
end
// verilog_format: off
 wire   x ;
// verilog_format: on
 wire   y ;
endmodule
",
            "`define ADD(a,b) \\
      (a+b)
module a;
`ifdef B
  initial begin
`else
  initial begin : other
`endif
    `uvm_info(\"x\", y)
    b = 1;
  end
  // verilog_format: off
 wire   x ;
  // verilog_format: on
  wire y;
endmodule
",
        );
    }

    #[test]
    fn the_indentation_is_the_authors() {
        check(
            "module a;\n    reg b;\n    initial\n  b=1;\nendmodule\n",
            "module a;\n  reg b;\n  initial\n    b = 1;\nendmodule\n",
        );
        check(
            "module a;\n    reg b;\n    initial\nb=1;\nendmodule\n",
            "module a;\n    reg b;\n    initial\n        b = 1;\nendmodule\n",
        );
        check(
            "module a;\n\treg b;\n\tinitial\nb=1;\nendmodule\n",
            "module a;\n\treg b;\n\tinitial\n\t\tb = 1;\nendmodule\n",
        );
    }

    #[test]
    fn code_without_an_end_is_refused() {
        for (text, reason) in [
            (
                "module a;\ninitial begin\na = 1;\nendmodule",
                "line 2: this has no `end`",
            ),
            ("module a;\n", "line 1: this has no `endmodule`"),
            (
                "module a;\nend\nendmodule",
                "line 2: `end` has nothing to end",
            ),
        ] {
            assert_eq!(format(text).unwrap_err().to_string(), reason);
        }
    }

    #[test]
    fn the_blocks_are_formatted() {
        for block in super::super::blocks::BLOCKS {
            assert_eq!(format(block.text).unwrap(), block.text, "{}", block.name);
        }
    }
}
