//! Two-pass assembler for WCH WASM53B-style PIOC sources.
//!
//! Accepted syntax follows the RISC8B assembler manual: case-insensitive
//! mnemonics and symbols, `NAME EQU expr`, labels with an optional colon,
//! `ORG`, `DW`, `DB`, `INCLUDE`, `END`, `;` comments, WASM53B number forms
//! (`0x5A`, `H'5A'`, `0b101`, `B'101'`, `0d43`, `D'43'`, `43`, `'a'`) and
//! expressions evaluated right to left (`2 * 7-4` is `2 * (7 - 4)`).
//! Parentheses are also accepted. Every PIOC SFR, bit and `WAITB`/bit-transfer
//! name from WCH's include file is predefined; `INCLUDE PIOC_INC.ASM` is
//! accepted and needs no file.
//!
//! WASM53B treats any word in the first column as a label. Here a first-column
//! word is a label unless it is followed by `EQU`, is a directive, or is an
//! instruction mnemonic, so indented and unindented Rust string literals both
//! work. Write `NAME:` to use a mnemonic as a label.
//!
//! A comment `; timing: IO0 high: 250..=550 ns` is a rule that the program has
//! to keep, see [`crate::timing::rules`]. The places in it are labels.
use crate::{
    isa::{BitMove, BitOp, ByteOp, Cond, ConstOp, Dest, Instruction},
    timing::{
        Flow, Span,
        rules::{self, Limits, Rule},
    },
};
use alloc::{
    borrow::ToOwned,
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::{fmt, ops::Range};

/// Program words available to the PIOC.
pub const MAX_WORDS: usize = 2048;

/// A source location and message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Index into [`Assembly::files`]-style file names; 0 is the main source.
    pub file: usize,
    /// One-based line within that file.
    pub line: usize,
    /// Byte range of the offending text within the line.
    pub span: Range<usize>,
    /// Human-readable explanation.
    pub message: String,
}

/// Assembly failure: every error found, in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// File names; index 0 is the main source.
    pub files: Vec<String>,
    /// Source text of each file, for rendering.
    pub sources: Vec<String>,
    /// Errors.
    pub diagnostics: Vec<Diagnostic>,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, d) in self.diagnostics.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            let text = self.sources[d.file].lines().nth(d.line - 1).unwrap_or("");
            write!(
                f,
                "{}:{}:{}: {}",
                self.files[d.file],
                d.line,
                d.span.start + 1,
                d.message
            )?;
            write!(f, "\n  | {text}\n  | ")?;
            let start = text[..d.span.start.min(text.len())].chars().count();
            let width = text
                .get(d.span.clone())
                .map_or(1, |s| s.chars().count().max(1));
            for c in text.chars().take(start) {
                f.write_str(if c == '\t' { "\t" } else { " " })?;
            }
            for _ in 0..width {
                f.write_str("^")?;
            }
        }
        Ok(())
    }
}

/// What a symbol names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    /// A program address.
    Label,
    /// An `EQU` constant.
    Constant,
}

/// A user-defined symbol and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// Name as first written.
    pub name: String,
    /// Value.
    pub value: u16,
    /// Label or constant.
    pub kind: SymbolKind,
}

/// Source line of one program word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    /// File index (0 is the main source).
    pub file: usize,
    /// One-based line.
    pub line: usize,
}

/// A successfully assembled program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assembly {
    /// Program words from address 0; gaps hold `NOP`.
    pub code: Vec<u16>,
    /// User symbols in definition order.
    pub symbols: Vec<Symbol>,
    /// Source of each word, `None` for `ORG` padding.
    pub locations: Vec<Option<Location>>,
    /// File names; index 0 is the main source.
    pub files: Vec<String>,
    /// The program's own timing rules, all of which hold.
    pub timing: Vec<Timed>,
    /// The clock and the longest wait that those rules give, 48 MHz and no
    /// limit without them.
    pub limits: Limits,
}

/// A timing rule in a comment, and the times that it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timed {
    /// Where the rule is.
    pub location: Location,
    /// Each time that can pass, in clocks.
    pub times: Vec<Span>,
}

impl Assembly {
    /// Value of a user symbol, case-insensitively.
    pub fn symbol(&self, name: &str) -> Option<u16> {
        self.symbols
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .map(|s| s.value)
    }
    /// Little-endian bytes, as in WASM53B's `.BIN` output and the PIOC SRAM.
    pub fn bytes(&self) -> Vec<u8> {
        self.code.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    /// A disassembly listing with labels.
    pub fn listing(&self) -> String {
        let mut out = String::new();
        for (address, &word) in self.code.iter().enumerate() {
            for s in self
                .symbols
                .iter()
                .filter(|s| s.kind == SymbolKind::Label && usize::from(s.value) == address)
            {
                out.push_str(&format!("{}:\n", s.name));
            }
            let i = Instruction::decode(word);
            out.push_str(&format!(
                "  {address:03X}  {word:04X}  {}\n",
                i.display(Some(address as u16))
            ));
        }
        out
    }
}

/// Resolves `INCLUDE` names to (display name, source). `PIOC_INC.ASM` never reaches it.
pub type Resolver<'a> = dyn FnMut(&str, usize) -> Result<(String, String), String> + 'a;

/// Assemble a source with no `INCLUDE` files other than `PIOC_INC.ASM`.
pub fn assemble(source: &str) -> Result<Assembly, Error> {
    assemble_with("<source>", source, &mut |name, _| {
        Err(format!(
            "cannot open INCLUDE file {name}; only PIOC_INC.ASM is built in"
        ))
    })
}

/// Assemble a file and its `INCLUDE`s relative to the including file.
#[cfg(feature = "std")]
pub fn assemble_file(path: &std::path::Path) -> Result<Assembly, Error> {
    use std::path::PathBuf;
    let read =
        |p: &std::path::Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
    let source = read(path).map_err(|e| Error {
        files: vec![path.display().to_string()],
        sources: vec![String::new()],
        diagnostics: vec![Diagnostic {
            file: 0,
            line: 1,
            span: 0..0,
            message: e.to_string(),
        }],
    })?;
    let mut dirs: Vec<PathBuf> = vec![path.parent().unwrap_or(path).to_owned()];
    assemble_with(&path.display().to_string(), &source, &mut |name, from| {
        let base = dirs.get(from).cloned().unwrap_or_default();
        let full = base.join(name.replace('\\', "/"));
        let text =
            read(&full).map_err(|e| format!("cannot open INCLUDE {}: {e}", full.display()))?;
        dirs.push(full.parent().unwrap_or(&base).to_owned());
        Ok((full.display().to_string(), text))
    })
}

/// Assemble `source` (named `name` in diagnostics), resolving `INCLUDE`s with `resolve`.
pub fn assemble_with(
    name: &str,
    source: &str,
    resolve: &mut Resolver<'_>,
) -> Result<Assembly, Error> {
    let mut a = Assembler {
        files: vec![name.to_owned()],
        sources: vec![source.to_owned()],
        statements: Vec::new(),
        symbols: BTreeMap::new(),
        order: Vec::new(),
        errors: Vec::new(),
        rules: Vec::new(),
        pc: 1,
    };
    a.read(0, source, resolve, 0);
    a.finish()
}

// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Field {
    text: String,
    at: usize,
}

#[derive(Clone, Debug)]
struct Statement {
    file: usize,
    line: usize,
    address: u16,
    mnemonic: Field,
    operands: Vec<Field>,
}

#[derive(Clone, Debug)]
enum Value {
    Label(u16),
    Equ {
        expr: Field,
        file: usize,
        line: usize,
    },
    Resolving,
    Done(u16),
}

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    value: Value,
    kind: SymbolKind,
    file: usize,
    line: usize,
    span: Range<usize>,
}

struct Assembler {
    files: Vec<String>,
    sources: Vec<String>,
    statements: Vec<Statement>,
    symbols: BTreeMap<String, Entry>,
    order: Vec<String>,
    errors: Vec<Diagnostic>,
    rules: Vec<(Rule, Location, Range<usize>)>,
    pc: u16,
}

const DIRECTIVES: [&str; 3] = ["ORG", "INCLUDE", "END"];

fn is_symbol_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '#' | '@')
}

/// Remove a `;` comment, respecting quoted characters.
fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            ';' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

fn word_at(line: &str, from: usize) -> Option<(usize, usize)> {
    let start = from + line[from..].find(|c: char| !c.is_whitespace())?;
    let len = line[start..]
        .find(|c: char| !is_symbol_char(c))
        .unwrap_or(line.len() - start);
    (len > 0).then_some((start, start + len))
}

fn split_operands(text: &str, at: usize) -> Vec<Field> {
    let mut fields = Vec::new();
    let (mut depth, mut quoted, mut start) = (0i32, false, 0);
    let push = |s: usize, e: usize, fields: &mut Vec<Field>| {
        let part = &text[s..e];
        let lead = part.len() - part.trim_start().len();
        let trimmed = part.trim();
        if !trimmed.is_empty() {
            fields.push(Field {
                text: trimmed.to_owned(),
                at: at + s + lead,
            });
        }
    };
    for (i, c) in text.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                push(start, i, &mut fields);
                start = i + 1;
            }
            _ => {}
        }
    }
    push(start, text.len(), &mut fields);
    fields
}

fn is_mnemonic(word: &str) -> bool {
    let upper = word.to_ascii_uppercase();
    MNEMONICS.contains(&upper.as_str()) || matches!(upper.as_str(), "EQU" | "WRCODE" | "EXEC")
}

impl Assembler {
    fn here(&self) -> u16 {
        self.pc
    }

    fn error(&mut self, file: usize, line: usize, span: Range<usize>, message: impl Into<String>) {
        self.errors.push(Diagnostic {
            file,
            line,
            span,
            message: message.into(),
        });
    }

    fn define(
        &mut self,
        name: &str,
        value: Value,
        kind: SymbolKind,
        file: usize,
        line: usize,
        span: Range<usize>,
    ) {
        let key = name.to_ascii_uppercase();
        if key.len() > 20 {
            self.error(
                file,
                line,
                span.clone(),
                format!("symbol `{name}` is longer than 20 characters"),
            );
        }
        if key.starts_with(|c: char| c.is_ascii_digit()) {
            self.error(
                file,
                line,
                span,
                format!("symbol `{name}` starts with a digit"),
            );
            return;
        }
        if DIRECTIVES.contains(&key.as_str()) {
            self.error(file, line, span, format!("`{name}` is a reserved word"));
            return;
        }
        if let Some(previous) = self.symbols.get(&key) {
            let (pf, pl) = (previous.file, previous.line);
            let message = format!("`{name}` is already defined at {}:{pl}", self.files[pf]);
            self.error(file, line, span, message);
            return;
        }
        self.order.push(key.clone());
        self.symbols.insert(
            key,
            Entry {
                name: name.to_owned(),
                value,
                kind,
                file,
                line,
                span,
            },
        );
    }

    /// Read a timing rule from the comment that starts at `from`.
    fn rule(&mut self, file: usize, line: usize, raw: &str, from: usize) {
        let comment = raw[from..].trim_start_matches([';', ' ', '\t']);
        let Some((word, rest)) = comment.split_once(':') else {
            return;
        };
        if !word.trim_end().eq_ignore_ascii_case("timing") {
            return;
        }
        let rest = rest.trim();
        let at = rest.as_ptr() as usize - raw.as_ptr() as usize;
        match Rule::parse(rest) {
            Ok(rule) => {
                let place = Location { file, line };
                self.rules.push((rule, place, at..at + rest.len()));
            }
            Err(unclear) => {
                let span = at + unclear.at.start..at + unclear.at.end;
                self.error(file, line, span, unclear.message);
            }
        }
    }

    fn read(&mut self, file: usize, source: &str, resolve: &mut Resolver<'_>, depth: usize) {
        for (index, raw) in source.lines().enumerate() {
            let line = index + 1;
            let text = strip_comment(raw);
            self.rule(file, line, raw, text.len());
            if text.trim().is_empty() {
                continue;
            }
            let column0 = !text.starts_with(char::is_whitespace);
            let Some((ws, we)) = word_at(text, 0) else {
                let start = text.len() - text.trim_start().len();
                self.error(
                    file,
                    line,
                    start..text.trim_end().len(),
                    "expected a label, instruction or directive",
                );
                continue;
            };
            let word = &text[ws..we];
            let mut rest = we;
            let mut label = None;
            let after = text[we..].trim_start();
            let next = word_at(text, we).map(|(s, e)| &text[s..e]);
            if after.starts_with(':') {
                label = Some((word, ws..we));
                rest = we + text[we..].find(':').unwrap() + 1;
            } else if next.is_some_and(|n| n.eq_ignore_ascii_case("EQU"))
                || column0
                    && !DIRECTIVES.iter().any(|d| d.eq_ignore_ascii_case(word))
                    && !is_mnemonic(word)
            {
                label = Some((word, ws..we));
            } else {
                rest = ws;
            }
            let Some((ms, me)) = word_at(text, rest) else {
                if let Some((name, span)) = label {
                    let here = self.here();
                    self.define(
                        name,
                        Value::Label(here),
                        SymbolKind::Label,
                        file,
                        line,
                        span,
                    );
                } else {
                    self.error(file, line, rest..text.len(), "expected an instruction");
                }
                continue;
            };
            let mnemonic = text[ms..me].to_ascii_uppercase();
            let operand_text = &text[me..];
            let operands = split_operands(operand_text, me);
            if mnemonic == "EQU" {
                let Some((name, span)) = label else {
                    self.error(file, line, ms..me, "EQU needs a name before it");
                    continue;
                };
                if operands.len() != 1 {
                    self.error(
                        file,
                        line,
                        ms..text.trim_end().len(),
                        "EQU takes one expression",
                    );
                    continue;
                }
                let expr = operands[0].clone();
                self.define(
                    name,
                    Value::Equ { expr, file, line },
                    SymbolKind::Constant,
                    file,
                    line,
                    span,
                );
                continue;
            }
            if let Some((name, span)) = label {
                let here = self.here();
                self.define(
                    name,
                    Value::Label(here),
                    SymbolKind::Label,
                    file,
                    line,
                    span,
                );
            }
            match mnemonic.as_str() {
                "END" => return,
                "ORG" => match operands.as_slice() {
                    [expr] => match self.eval(expr, file, line) {
                        Some(v) if usize::from(v) < MAX_WORDS => self.pc = v,
                        Some(v) => self.error(
                            file,
                            line,
                            expr.at..expr.at + expr.text.len(),
                            format!("ORG 0x{v:X} is beyond the 2048-word program space"),
                        ),
                        None => {}
                    },
                    _ => self.error(
                        file,
                        line,
                        ms..text.trim_end().len(),
                        "ORG takes one address",
                    ),
                },
                "INCLUDE" => {
                    let target = operand_text.trim();
                    let start = me + (operand_text.len() - operand_text.trim_start().len());
                    let base = target.rsplit(['\\', '/']).next().unwrap_or(target);
                    if base.eq_ignore_ascii_case("PIOC_INC.ASM") {
                        continue;
                    }
                    if depth >= 8 {
                        self.error(
                            file,
                            line,
                            start..start + target.len(),
                            "INCLUDE nests deeper than 8 levels",
                        );
                        continue;
                    }
                    match resolve(target, file) {
                        Ok((name, text)) => {
                            let index = self.files.len();
                            self.files.push(name);
                            self.sources.push(text.clone());
                            self.read(index, &text, resolve, depth + 1);
                        }
                        Err(message) => {
                            self.error(file, line, start..start + target.len(), message)
                        }
                    }
                }
                _ => {
                    let address = self.here();
                    if usize::from(address) >= MAX_WORDS {
                        self.error(file, line, ms..me, "program exceeds the PIOC's 2048 words");
                        continue;
                    }
                    self.statements.push(Statement {
                        file,
                        line,
                        address,
                        mnemonic: Field {
                            text: mnemonic,
                            at: ms,
                        },
                        operands,
                    });
                    self.pc += 1;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Expressions

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(i64),
    Sym(String),
    Op(&'static str),
    Open,
    Close,
}

const OPERATORS: [&str; 12] = ["<<", ">>", "+", "-", "*", "/", "%", "&", "|", "^", "~", "("];

fn digits(text: &str, radix: u32) -> Option<i64> {
    let text = text.replace('_', "");
    (!text.is_empty())
        .then(|| i64::from_str_radix(&text, radix).ok())
        .flatten()
}

type Tokens = Vec<(Token, Range<usize>)>;

fn tokenize(text: &str) -> Result<Tokens, (Range<usize>, String)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        // Quoted forms: 'c', H'..', B'..', D'..'.
        let radix = match c.to_ascii_uppercase() {
            'H' => Some(16),
            'B' => Some(2),
            'D' => Some(10),
            _ => None,
        };
        if c == '\'' {
            let rest = &text[i + 1..];
            let mut chars = rest.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), Some('\'')) => {
                    out.push((Token::Num(ch as i64), start..i + 2 + ch.len_utf8()));
                    i += 2 + ch.len_utf8();
                    continue;
                }
                _ => return Err((start..text.len(), "unterminated character constant".into())),
            }
        }
        if let Some(radix) = radix.filter(|_| bytes.get(i + 1) == Some(&b'\'')) {
            let Some(end) = text[i + 2..].find('\'') else {
                return Err((start..text.len(), "unterminated quoted number".into()));
            };
            let body = &text[i + 2..i + 2 + end];
            let value = digits(body, radix).ok_or_else(|| {
                (
                    start..i + 3 + end,
                    format!("invalid base-{radix} number `{body}`"),
                )
            })?;
            out.push((Token::Num(value), start..i + 3 + end));
            i += 3 + end;
            continue;
        }
        if c.is_ascii_digit() {
            let len = text[i..]
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(text.len() - i);
            let word = &text[i..i + len];
            let lower = word.to_ascii_lowercase();
            let value = if let Some(h) = lower.strip_prefix("0x") {
                digits(h, 16)
            } else if let Some(b) = lower.strip_prefix("0b") {
                digits(b, 2)
            } else if let Some(d) = lower.strip_prefix("0d") {
                digits(d, 10)
            } else {
                digits(&lower, 10)
            };
            let value =
                value.ok_or_else(|| (start..i + len, format!("invalid number `{word}`")))?;
            out.push((Token::Num(value), start..i + len));
            i += len;
            continue;
        }
        if is_symbol_char(c) {
            let len = text[i..]
                .find(|c: char| !is_symbol_char(c))
                .unwrap_or(text.len() - i);
            out.push((Token::Sym(text[i..i + len].to_owned()), start..i + len));
            i += len;
            continue;
        }
        if c == '(' {
            out.push((Token::Open, start..i + 1));
            i += 1;
            continue;
        }
        if c == ')' {
            out.push((Token::Close, start..i + 1));
            i += 1;
            continue;
        }
        if let Some(op) = OPERATORS[..11].iter().find(|op| text[i..].starts_with(*op)) {
            out.push((Token::Op(op), start..i + op.len()));
            i += op.len();
            continue;
        }
        return Err((
            start..start + c.len_utf8(),
            format!("unexpected character `{c}` in expression"),
        ));
    }
    Ok(out)
}

impl Assembler {
    /// Evaluate an operand. Errors are recorded; `None` means one was reported.
    fn eval(&mut self, field: &Field, file: usize, line: usize) -> Option<u16> {
        let value = self.eval_raw(field, file, line)?;
        if !(-32768..=65535).contains(&value) {
            let span = field.at..field.at + field.text.len();
            self.error(
                file,
                line,
                span,
                format!("value {value} is outside -32768..=65535"),
            );
            return None;
        }
        Some(value as i32 as u16)
    }

    fn eval_raw(&mut self, field: &Field, file: usize, line: usize) -> Option<i64> {
        let tokens = match tokenize(&field.text) {
            Ok(t) => t,
            Err((span, message)) => {
                self.error(
                    file,
                    line,
                    field.at + span.start..field.at + span.end,
                    message,
                );
                return None;
            }
        };
        let mut pos = 0;
        let end = field.at + field.text.len();
        let value = self.expr(&tokens, &mut pos, field.at, end, file, line)?;
        if let Some((_, span)) = tokens.get(pos) {
            self.error(
                file,
                line,
                field.at + span.start..end,
                "unexpected text after expression; separate operands with a comma",
            );
            return None;
        }
        Some(value)
    }

    fn expr(
        &mut self,
        t: &[(Token, Range<usize>)],
        pos: &mut usize,
        at: usize,
        end: usize,
        file: usize,
        line: usize,
    ) -> Option<i64> {
        let missing = |s: &mut Self, p: usize| {
            let start = t.get(p).map_or(end, |(_, r)| at + r.start);
            s.error(file, line, start..end.max(start + 1), "expected a value");
        };
        let Some((token, span)) = t.get(*pos).cloned() else {
            missing(self, *pos);
            return None;
        };
        *pos += 1;
        let left = match token {
            Token::Op("-") => return Some(-self.expr(t, pos, at, end, file, line)?),
            Token::Op("~") => return Some(!self.expr(t, pos, at, end, file, line)? & 0xff),
            Token::Num(n) => n,
            Token::Sym(name) => {
                i64::from(self.resolve(&name, file, line, at + span.start..at + span.end)?)
            }
            Token::Open => {
                let v = self.expr(t, pos, at, end, file, line)?;
                match t.get(*pos) {
                    Some((Token::Close, _)) => *pos += 1,
                    _ => {
                        self.error(file, line, at + span.start..end, "unclosed parenthesis");
                        return None;
                    }
                }
                v
            }
            Token::Op(_) | Token::Close => {
                self.error(
                    file,
                    line,
                    at + span.start..at + span.end,
                    "expected a value",
                );
                return None;
            }
        };
        let Some((Token::Op(op), op_span)) = t.get(*pos).cloned() else {
            return Some(left);
        };
        if op == "~" {
            self.error(
                file,
                line,
                at + op_span.start..at + op_span.end,
                "`~` takes only a right operand",
            );
            return None;
        }
        *pos += 1;
        // Right-to-left: the operator on the right binds tighter (WASM53B).
        let right = self.expr(t, pos, at, end, file, line)?;
        let span = at + op_span.start..at + op_span.end;
        Some(match op {
            "+" => left + right,
            "-" => left - right,
            "*" => left * right,
            "/" | "%" if right == 0 => {
                self.error(file, line, span, "division by zero");
                return None;
            }
            "/" => left / right,
            "%" => left % right,
            "&" => left & right,
            "|" => left | right,
            "^" => left ^ right,
            "<<" => (left << (right & 63)) & 0xff,
            _ => (left >> (right & 63)) & 0xff,
        })
    }

    fn resolve(&mut self, name: &str, file: usize, line: usize, span: Range<usize>) -> Option<u16> {
        let key = name.to_ascii_uppercase();
        let Some(entry) = self.symbols.get_mut(&key) else {
            if let Some(v) = crate::sfr::symbol(name) {
                return Some(v);
            }
            let hint = suggest(
                &key,
                self.symbols
                    .keys()
                    .map(String::as_str)
                    .chain(crate::sfr::SYMBOLS.iter().map(|s| s.0)),
            );
            self.error(file, line, span, format!("undefined symbol `{name}`{hint}"));
            return None;
        };
        match core::mem::replace(&mut entry.value, Value::Resolving) {
            Value::Label(v) => {
                entry.value = Value::Label(v);
                Some(v)
            }
            Value::Done(v) => {
                entry.value = Value::Done(v);
                Some(v)
            }
            Value::Resolving => {
                self.error(
                    file,
                    line,
                    span,
                    format!("`{name}` is defined in terms of itself"),
                );
                None
            }
            Value::Equ {
                expr,
                file: f,
                line: l,
            } => {
                let v = self.eval(&expr, f, l);
                let entry = self.symbols.get_mut(&key).unwrap();
                entry.value = match v {
                    Some(v) => Value::Done(v),
                    None => Value::Equ {
                        expr,
                        file: f,
                        line: l,
                    },
                };
                v
            }
        }
    }
}

fn suggest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> String {
    fn distance(a: &str, b: &str) -> usize {
        let b: Vec<char> = b.chars().collect();
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, ca) in a.chars().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for j in 0..b.len() {
                let cur = row[j + 1];
                row[j + 1] = (prev + usize::from(ca != b[j]))
                    .min(row[j] + 1)
                    .min(cur + 1);
                prev = cur;
            }
        }
        row[b.len()]
    }
    candidates
        .map(|c| (distance(name, &c.to_ascii_uppercase()), c))
        .filter(|(d, c)| *d <= (c.len() / 3).max(1))
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| format!("; did you mean `{c}`?"))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Instructions

/// Every accepted mnemonic and alias.
pub const MNEMONICS: &[&str] = &[
    "NOP", "CLRA", "CLRWDT", "WDT", "SLEEP", "HALT", "SLEEPX", "WAITB", "WAITRD", "WAITWR",
    "WAITSPI", "RDCODE", "RCODE", "BCTC", "PUSHAS", "PUSH", "POPAS", "POP", "PUSHA2", "POPA2",
    "RET", "RETURN", "RETZ", "RETOK", "RETIE", "RETI", "BP1F", "BP2F", "BG1F", "BG2F", "CLR",
    "CLRF", "MOVA", "MOVAF", "MOV", "MOVF", "INC", "INCF", "DEC", "DECF", "INCSZ", "INCFSZ",
    "DECSZ", "DECFSZ", "SWAP", "SWAPF", "AND", "ANDF", "IOR", "IORF", "XOR", "XORF", "ADD", "ADDF",
    "SUB", "SUBF", "RCL", "RCLF", "RLF", "RCR", "RCRF", "RRF", "RETL", "DB", "RETLN", "RETER",
    "MOVIP", "MOVA1F", "MOVIA", "MOVA2F", "MOVA2P", "MOVA1P", "MOVL", "ANDL", "IORL", "XORL",
    "ADDL", "SUBL", "CMPLN", "CMPL", "JNZ", "JZ", "JNC", "JC", "BC", "BCF", "BS", "BSF", "BTSC",
    "BTFSC", "BTSS", "BTFSS", "JMP", "GOTO", "CALL", "CMPZ", "DW", "ORG", "INCLUDE", "END", "EQU",
];

fn byte_op(m: &str) -> Option<ByteOp> {
    Some(match m {
        "INC" | "INCF" => ByteOp::Inc,
        "DEC" | "DECF" => ByteOp::Dec,
        "INCSZ" | "INCFSZ" => ByteOp::Incsz,
        "DECSZ" | "DECFSZ" => ByteOp::Decsz,
        "SWAP" | "SWAPF" => ByteOp::Swap,
        "AND" | "ANDF" => ByteOp::And,
        "IOR" | "IORF" => ByteOp::Ior,
        "XOR" | "XORF" => ByteOp::Xor,
        "ADD" | "ADDF" => ByteOp::Add,
        "SUB" | "SUBF" => ByteOp::Sub,
        "RCL" | "RCLF" | "RLF" => ByteOp::Rcl,
        "RCR" | "RCRF" | "RRF" => ByteOp::Rcr,
        _ => return None,
    })
}

fn const_op(m: &str) -> Option<ConstOp> {
    Some(match m {
        "RETL" | "DB" => ConstOp::Retl,
        "RETLN" | "RETER" => ConstOp::Retln,
        "MOVIP" => ConstOp::Movip,
        "MOVA1F" => ConstOp::Mova1f,
        "MOVIA" => ConstOp::Movia,
        "MOVA2F" => ConstOp::Mova2f,
        "MOVA2P" => ConstOp::Mova2p,
        "MOVA1P" => ConstOp::Mova1p,
        "MOVL" => ConstOp::Movl,
        "ANDL" => ConstOp::Andl,
        "IORL" => ConstOp::Iorl,
        "XORL" => ConstOp::Xorl,
        "ADDL" => ConstOp::Addl,
        "SUBL" => ConstOp::Subl,
        "CMPLN" => ConstOp::Cmpln,
        "CMPL" => ConstOp::Cmpl,
        _ => return None,
    })
}

impl Assembler {
    fn operand(
        &mut self,
        st: &Statement,
        index: usize,
        min: i64,
        max: i64,
        what: &str,
    ) -> Option<u16> {
        let field = st.operands[index].clone();
        let value = self.eval_raw(&field, st.file, st.line)?;
        if !(min..=max).contains(&value) {
            let span = field.at..field.at + field.text.len();
            let shown = if value < 0 {
                format!("{value}")
            } else {
                format!("0x{value:X}")
            };
            self.error(
                st.file,
                st.line,
                span,
                format!("{what} {shown} is out of range {min:#X}..={max:#X}"),
            );
            return None;
        }
        Some(value as i32 as u16)
    }

    fn dest(&mut self, st: &Statement, index: usize) -> Option<Dest> {
        let Some(field) = st.operands.get(index) else {
            return Some(Dest::F);
        };
        match field.text.to_ascii_uppercase().as_str() {
            "A" | "0" | "W" => Some(Dest::A),
            "F" | "1" => Some(Dest::F),
            _ => {
                self.error(
                    st.file,
                    st.line,
                    field.at..field.at + field.text.len(),
                    "destination must be A (0) or F (1)",
                );
                None
            }
        }
    }

    fn target(&mut self, st: &Statement, index: usize, page: u16) -> Option<u16> {
        let k = self.operand(st, index, 0, 0x7ff, "jump target")?;
        // The PC bits above the encoded field are kept, so the target must
        // share both this instruction's and the next one's page.
        let mask = !(page - 1) & 0x7ff;
        let here = st.address;
        if k & mask != here & mask || k & mask != (here + 1) & mask {
            let field = &st.operands[index];
            let message = format!(
                "target 0x{k:03X} is outside this instruction's {}-word page (0x{:03X}..=0x{:03X}); use JMP",
                page,
                here & mask,
                (here & mask) + page - 1
            );
            self.error(
                st.file,
                st.line,
                field.at..field.at + field.text.len(),
                message,
            );
            return None;
        }
        Some(k & (page - 1))
    }

    fn instruction(&mut self, st: &Statement) -> Option<Instruction> {
        let m = st.mnemonic.text.as_str();
        let n = st.operands.len();
        let arity: &[usize] = match m {
            "SLEEPX" | "WAITB" | "RCODE" | "BCTC" | "CLR" | "CLRF" | "MOVA" | "MOVAF" | "JMP"
            | "GOTO" | "CALL" | "DW" | "JNZ" | "JZ" | "JNC" | "JC" => &[1],
            "BP1F" | "BP2F" | "BG1F" | "BG2F" | "BC" | "BCF" | "BS" | "BSF" | "BTSC" | "BTFSC"
            | "BTSS" | "BTFSS" | "CMPZ" => &[2],
            "MOV" | "MOVF" => &[1, 2],
            _ if byte_op(m).is_some() => &[1, 2],
            _ if const_op(m).is_some() => &[1],
            "WRCODE" | "EXEC" => {
                let span = st.mnemonic.at..st.mnemonic.at + m.len();
                self.error(
                    st.file,
                    st.line,
                    span,
                    format!("{m} is not available on the PIOC; its encoding is BCTC"),
                );
                return None;
            }
            _ if MNEMONICS.contains(&m) => &[0],
            _ => {
                let span = st.mnemonic.at..st.mnemonic.at + m.len();
                let hint = suggest(m, MNEMONICS.iter().copied());
                self.error(
                    st.file,
                    st.line,
                    span,
                    format!("unknown instruction `{m}`{hint}"),
                );
                return None;
            }
        };
        if !arity.contains(&n) {
            let span = st.mnemonic.at
                ..st.operands
                    .last()
                    .map_or(st.mnemonic.at + m.len(), |f| f.at + f.text.len());
            let want = match arity {
                [0] => "no operands".into(),
                [1] => "one operand".into(),
                [2] => "two operands".into(),
                _ => "one or two operands".to_string(),
            };
            self.error(
                st.file,
                st.line,
                span,
                format!("{m} takes {want}, found {n}"),
            );
            return None;
        }
        use Instruction as I;
        Some(match m {
            "NOP" => I::Nop,
            "CLRA" => I::Clra,
            "CLRWDT" | "WDT" => I::Clrwdt,
            "SLEEP" | "HALT" => I::Sleep,
            "SLEEPX" => match self.operand(st, 0, 0, 3, "sleep mode")? {
                0 => I::Sleep,
                k => I::Sleepx(k as u8),
            },
            "WAITB" => I::Waitb(self.operand(st, 0, 0, 7, "wait condition")? as u8),
            "WAITRD" => I::Waitb(0),
            "WAITWR" | "WAITSPI" => I::Waitb(4),
            "RDCODE" => I::Rdcode,
            "RCODE" => match self.operand(st, 0, 0, 3, "RCODE argument")? {
                0 => I::Rdcode,
                k => I::Rcode(k as u8),
            },
            "BCTC" => I::Bctc(self.operand(st, 0, 0, 3, "independent bit")? as u8),
            "PUSHAS" | "PUSH" => I::Pushas,
            "POPAS" | "POP" => I::Popas,
            "PUSHA2" => I::Pusha2,
            "POPA2" => I::Popa2,
            "RET" | "RETURN" => I::Ret,
            "RETZ" | "RETOK" => I::Retz,
            "RETIE" | "RETI" => I::Retie,
            "BP1F" | "BP2F" | "BG1F" | "BG2F" => {
                let kind = match m {
                    "BP1F" => BitMove::Bp1f,
                    "BP2F" => BitMove::Bp2f,
                    "BG1F" => BitMove::Bg1f,
                    _ => BitMove::Bg2f,
                };
                let a = self.operand(st, 0, 0, 3, "independent bit");
                let b = self.operand(st, 1, 0, 7, "bit");
                I::BitMove(kind, a? as u8, b? as u8)
            }
            "CLR" | "CLRF" => I::Clr(self.operand(st, 0, 0, 0xff, "register")? as u8),
            "MOVA" | "MOVAF" => I::Mova(self.operand(st, 0, 0, 0x1ff, "register")?),
            "MOV" | "MOVF" => {
                let f = self.operand(st, 0, 0, 0x1ff, "register");
                I::Mov(f?, self.dest(st, 1)?)
            }
            "JNZ" | "JZ" | "JNC" | "JC" => {
                let cond = match m {
                    "JNZ" => Cond::Nz,
                    "JZ" => Cond::Z,
                    "JNC" => Cond::Nc,
                    _ => Cond::C,
                };
                I::Jump(cond, self.target(st, 0, 0x400)?)
            }
            "BC" | "BCF" | "BS" | "BSF" | "BTSC" | "BTFSC" | "BTSS" | "BTFSS" => {
                let op = match m {
                    "BC" | "BCF" => BitOp::Bc,
                    "BS" | "BSF" => BitOp::Bs,
                    "BTSC" | "BTFSC" => BitOp::Btsc,
                    _ => BitOp::Btss,
                };
                let f = self.operand(st, 0, 0, 0xff, "register");
                let b = self.operand(st, 1, 0, 7, "bit");
                I::Bit(op, f? as u8, b? as u8)
            }
            "JMP" | "GOTO" => I::Jmp(self.operand(st, 0, 0, 0x7ff, "jump target")?),
            "CALL" => I::Call(self.operand(st, 0, 0, 0x7ff, "call target")?),
            "CMPZ" => {
                let k7 = self.operand(st, 0, 0, 0x7f, "CMPZ constant");
                let k = self.target(st, 1, 0x100);
                I::Cmpz(k7? as u8, k? as u8)
            }
            "DW" => I::Data(self.operand(st, 0, -32768, 0xffff, "word")?),
            _ => {
                if let Some(op) = byte_op(m) {
                    let f = self.operand(st, 0, 0, 0xff, "register");
                    I::Byte(op, f? as u8, self.dest(st, 1)?)
                } else {
                    let op = const_op(m).unwrap();
                    let (min, max) = match op {
                        ConstOp::Movip | ConstOp::Movia => (0, 0xff),
                        _ => (-128, 0xff),
                    };
                    let what = if matches!(op, ConstOp::Movip | ConstOp::Movia) {
                        "address (the PIOC has 256 data addresses)"
                    } else {
                        "constant"
                    };
                    I::Const(op, self.operand(st, 0, min, max, what)? as u8)
                }
            }
        })
    }

    fn finish(mut self) -> Result<Assembly, Error> {
        let statements = core::mem::take(&mut self.statements);
        let end = statements
            .iter()
            .map(|s| usize::from(s.address) + 1)
            .max()
            .unwrap_or(0);
        let mut code = vec![0u16; end];
        let mut locations: Vec<Option<Location>> = vec![None; end];
        for st in &statements {
            let Some(i) = self.instruction(st) else {
                continue;
            };
            let a = usize::from(st.address);
            if let Some(previous) = locations[a] {
                let message = format!(
                    "address 0x{a:03X} was already assembled at {}:{}",
                    self.files[previous.file], previous.line
                );
                self.error(
                    st.file,
                    st.line,
                    st.mnemonic.at..st.mnemonic.at + st.mnemonic.text.len(),
                    message,
                );
                continue;
            }
            code[a] = i.encode().expect("operands were range-checked");
            locations[a] = Some(Location {
                file: st.file,
                line: st.line,
            });
        }
        if code.first().is_some_and(|w| *w != 0) {
            let at = statements.iter().find(|s| s.address == 0).unwrap();
            let span = at.mnemonic.at..at.mnemonic.at + at.mnemonic.text.len();
            self.error(at.file, at.line, span, "the PIOC never executes word 0; leave it 0 (code starts at address 1 unless ORG says otherwise)");
        }
        // Resolve unused constants too, so every EQU is checked.
        let mut symbols = Vec::new();
        for key in core::mem::take(&mut self.order) {
            let entry = self.symbols[&key].clone();
            let value = self.resolve(&entry.name, entry.file, entry.line, entry.span.clone());
            if let (Some(value), Some(builtin)) = (value, crate::sfr::symbol(&entry.name))
                && value != builtin
            {
                {
                    let message = format!(
                        "`{}` redefines the predefined value 0x{builtin:X}",
                        entry.name
                    );
                    self.error(entry.file, entry.line, entry.span.clone(), message);
                }
            }
            if let Some(value) = value {
                symbols.push(Symbol {
                    name: entry.name,
                    value,
                    kind: entry.kind,
                });
            }
        }
        let mut timing = Vec::new();
        let limits = rules::limits(self.rules.iter().map(|(rule, ..)| rule), 48_000_000);
        if self.errors.is_empty() && self.rules.iter().any(|(rule, ..)| rule.checks()) {
            let rules = core::mem::take(&mut self.rules);
            let flow = Flow::new(limits.code(&code, 0));
            let marks = |name: &str| {
                let label = symbols
                    .iter()
                    .find(|s| s.kind == SymbolKind::Label && s.name.eq_ignore_ascii_case(name));
                label.map(|s| s.value).into_iter().collect()
            };
            let line = |at: u16| {
                let location = locations.get(usize::from(at)).copied().flatten()?;
                (location.file == 0).then_some(location.line)
            };
            for (rule, location, span) in rules.into_iter().filter(|(rule, ..)| rule.checks()) {
                match rule.check(&flow, &limits, &marks) {
                    Ok(times) => timing.push(Timed { location, times }),
                    Err(broken) => {
                        let message = broken.with_lines(&line);
                        self.error(location.file, location.line, span, message);
                    }
                }
            }
        }
        if !self.errors.is_empty() {
            let mut diagnostics = self.errors;
            diagnostics.sort_by_key(|d| (d.file, d.line, d.span.start));
            diagnostics.dedup();
            return Err(Error {
                files: self.files,
                sources: self.sources,
                diagnostics,
            });
        }
        Ok(Assembly {
            code,
            symbols,
            locations,
            files: self.files,
            timing,
            limits,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::string::ToString;

    fn words(source: &str) -> Vec<u16> {
        match assemble(source) {
            Ok(a) => a.code,
            Err(e) => panic!("{e}"),
        }
    }

    fn error(source: &str) -> String {
        assemble(source).unwrap_err().to_string()
    }

    #[test]
    fn wasm53b_statement_forms() {
        let code = words(
            "; header\nVAR EQU SFR_DATA_REG0\n\tORG 0\n\tDW 0\n\tDW 0\nSTART:\tNOP\nLOOP\tBTSS SFR_SYS_CFG,SB_DATA_MW_SR\n\tJMP LOOP\n\tMOV SFR_CTRL_WR,A\n\tMOVA VAR\n\tCMPZ 0x41,START\n\tJNC LOOP\n\tEND\n\tNOP\n",
        );
        assert_eq!(
            code,
            [0, 0, 0, 0x5d1c, 0x6003, 0x021e, 0x1020, 0xc102, 0x3803]
        );
    }

    #[test]
    fn number_forms_and_right_to_left_expressions() {
        let code = words(
            " MOVL 0b01101001\n MOVL B'01101001'\n MOVL 0x5A\n MOVL H'5a'\n MOVL 0d43\n MOVL D'43'\n MOVL 'a'\n MOVL 2 * 7-4\n DW -0b11010110 & 'c' ^ 0xff\n MOVL ~0\n MOVL 1 << 8\n ADDL 0xFF & 0 - 3\n MOVL (2 * 7) - 4\n",
        );
        assert_eq!(
            code,
            [
                0, 0x2869, 0x2869, 0x285a, 0x285a, 0x282b, 0x282b, 0x2861, 0x2806, 0xff6c, 0x28ff,
                0x2800, 0x2cfd, 0x280a
            ]
        );
    }

    #[test]
    fn aliases_destinations_and_redefinitions() {
        let code = words(
            " INCF SFR_DATA_REG1,0\n DECFSZ SFR_DATA_REG1\n RLF SFR_DATA_REG2,A\n BSF SFR_PORT_IO,0\n GOTO 5\n RETURN\n DB 7\n WAITWR\n HALT\nSFR_SYS_CFG EQU 0x1C\n",
        );
        assert_eq!(
            code,
            [
                0, 0x0421, 0x1721, 0x0e22, 0x480b, 0x6005, 0x0030, 0x2007, 0x0014, 0x000c
            ]
        );
    }

    #[test]
    fn forward_and_chained_constants() {
        let code = words(" MOVL B\nA_ EQU 3\nB EQU A_ + 1\n");
        assert_eq!(code, [0, 0x2804]);
        assert!(error("X EQU Y\nY EQU X\n MOVL X\n").contains("in terms of itself"));
    }

    #[test]
    fn errors_point_at_the_operand() {
        let e = error(" NOP\n BS SFR_PORT_IO, 8\n");
        assert!(e.contains("<source>:2:18: bit 0x8 is out of range"), "{e}");
        assert!(e.contains("\n  |                  ^"), "{e}");
        let e = error(" MOVLW 3\n");
        assert!(
            e.contains("unknown instruction `MOVLW`; did you mean `MOVL`?"),
            "{e}"
        );
        let e = error(" JMP NOWHERE\n");
        assert!(e.contains("undefined symbol `NOWHERE`"), "{e}");
        let e = error(" MOVL SFR_SYS_CGF\n");
        assert!(e.contains("did you mean `SFR_SYS_CFG`?"), "{e}");
        assert!(error(" JMP 0x800\n").contains("out of range"));
        assert!(error(" MOVIP 0x123\n").contains("256 data addresses"));
        assert!(error(" WRCODE\n").contains("not available on the PIOC"));
        assert!(error(" NOP 1\n").contains("takes no operands"));
        assert!(error("SFR_SYS_CFG EQU 3\n").contains("redefines"));
        assert!(error("X: NOP\nX: NOP\n").contains("already defined"));
        assert!(error(" ORG 1\n NOP\n ORG 1\n NOP\n").contains("already assembled"));
    }

    #[test]
    fn word_zero_stays_reserved() {
        assert!(error(" ORG 0\n JMP 0\n").contains("never executes word 0"));
        assert_eq!(words(" ORG 0\n DW 0\n NOP\n"), [0, 0]);
    }

    #[test]
    fn conditional_jumps_stay_in_their_page() {
        assert!(
            error(" JZ FAR\n ORG 0x400\nFAR: NOP\n")
                .contains("outside this instruction's 1024-word page")
        );
        assert!(error(" CMPZ 1, FAR\n ORG 0x100\nFAR: NOP\n").contains("256-word page"));
        // An instruction on the last word of a page cannot reach either page.
        assert!(error(" ORG 0xFF\n CMPZ 1, 0xFE\n").contains("page"));
    }

    #[test]
    fn mnemonics_in_the_first_column_and_labels_named_like_them() {
        assert_eq!(
            words("NOP\nRET\nRETURN: MOVL 1\n JMP RETURN\n"),
            [0, 0, 0x30, 0x2801, 0x6003]
        );
    }

    #[test]
    fn listing_and_symbols() {
        let a = assemble("START: MOVL 1\n JMP START\nK EQU 9\n").unwrap();
        assert_eq!(a.symbol("start"), Some(1));
        assert_eq!(a.symbol("K"), Some(9));
        assert_eq!(a.bytes(), [0, 0, 1, 0x28, 1, 0x60]);
        assert!(
            a.listing()
                .contains("START:\n  001  2801  MOVL 0x01\n  002  6001  JMP 0x001")
        );
    }

    #[test]
    fn include_of_the_wch_header_is_builtin() {
        assert_eq!(
            words("INCLUDE\t\tPIOC_INC.ASM\n CLR SFR_DATA_REG31\n"),
            [0, 0x013f]
        );
        assert!(error("INCLUDE other.asm\n").contains("cannot open INCLUDE"));
    }
}
