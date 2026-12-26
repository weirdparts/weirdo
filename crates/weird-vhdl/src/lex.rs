//! The words of VHDL text.
use crate::{Pos, Problem, Result};
use std::rc::Rc;

/// A name. VHDL doesn't tell `Clk` from `clk`, so names compare by `low`.
#[derive(Clone, Debug)]
pub struct Id {
    pub low: Rc<str>,
    pub text: Rc<str>,
    pub pos: Pos,
}

impl Id {
    pub fn new(text: &str, pos: Pos) -> Self {
        Id {
            low: text.to_ascii_lowercase().into(),
            text: text.into(),
            pos,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    /// A name or a word of the language, in lower case.
    Word(Rc<str>),
    /// `\any text\`
    Extended(Rc<str>),
    Int(i128),
    Real(f64),
    Char(char),
    Str(Rc<str>),
    /// A bit string such as `x"3F"`, as its characters.
    Bits(Rc<str>),
    Sym(&'static str),
    End,
}

#[derive(Clone, Debug)]
pub struct Lexeme {
    pub token: Token,
    pub text: Rc<str>,
    pub pos: Pos,
}

const SYMBOLS: [&str; 36] = [
    "?/=", "?<=", "?>=", "<<", ">>", "=>", "**", ":=", "/=", ">=", "<=", "<>", "??", "?=", "?<",
    "?>", "&", "'", "(", ")", "*", "+", ",", "-", ".", "/", ":", ";", "<", "=", ">", "|", "[", "]",
    "?", "@",
];

/// Words that can't be names.
pub const RESERVED: &[&str] = &[
    "abs",
    "access",
    "after",
    "alias",
    "all",
    "and",
    "architecture",
    "array",
    "assert",
    "attribute",
    "begin",
    "block",
    "body",
    "buffer",
    "bus",
    "case",
    "component",
    "configuration",
    "constant",
    "context",
    "disconnect",
    "downto",
    "else",
    "elsif",
    "end",
    "entity",
    "exit",
    "file",
    "for",
    "force",
    "function",
    "generate",
    "generic",
    "group",
    "guarded",
    "if",
    "impure",
    "in",
    "inertial",
    "inout",
    "is",
    "label",
    "library",
    "linkage",
    "literal",
    "loop",
    "map",
    "mod",
    "nand",
    "new",
    "next",
    "nor",
    "not",
    "null",
    "of",
    "on",
    "open",
    "or",
    "others",
    "out",
    "package",
    "port",
    "postponed",
    "procedure",
    "process",
    "protected",
    "pure",
    "range",
    "record",
    "register",
    "reject",
    "release",
    "rem",
    "report",
    "return",
    "rol",
    "ror",
    "select",
    "severity",
    "signal",
    "shared",
    "sla",
    "sll",
    "sra",
    "srl",
    "subtype",
    "then",
    "to",
    "transport",
    "type",
    "unaffected",
    "units",
    "until",
    "use",
    "variable",
    "wait",
    "when",
    "while",
    "with",
    "xnor",
    "xor",
];

/// Cut `text` into words. `hardware` leaves out what is between
/// `-- synthesis translate_off` and `-- synthesis translate_on`.
pub fn lex(text: &str, file: u16, hardware: bool) -> Result<Vec<Lexeme>> {
    let bytes = text.as_bytes();
    let mut out: Vec<Lexeme> = Vec::new();
    let (mut at, mut line, mut start) = (0, 1u32, 0);
    let mut off = false;
    while at < bytes.len() {
        let pos = Pos {
            file,
            line,
            col: (at - start + 1).min(u16::MAX as usize) as u16,
        };
        let from = at;
        let fail = |text: String| Err(Problem::error(pos, text));
        let c = bytes[at];
        if c == b'\n' {
            at += 1;
            line += 1;
            start = at;
            continue;
        }
        if c.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if text[at..].starts_with("--") {
            let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
            let words: Vec<String> = text[at + 2..end]
                .split_whitespace()
                .map(str::to_ascii_lowercase)
                .collect();
            if hardware
                && words.len() >= 2
                && matches!(&*words[0], "synthesis" | "synopsys" | "pragma")
            {
                match &*words[1] {
                    "translate_off" | "synthesis_off" => off = true,
                    "translate_on" | "synthesis_on" => off = false,
                    _ => (),
                }
            }
            at = end;
            continue;
        }
        if text[at..].starts_with("/*") {
            let Some(end) = text[at + 2..].find("*/") else {
                return fail("this comment has no end".into());
            };
            let end = at + end + 4;
            for (n, _) in text[at..end].match_indices('\n') {
                line += 1;
                start = at + n + 1;
            }
            at = end;
            continue;
        }
        let name = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
        let token = if c.is_ascii_alphabetic() || c >= 0x80 {
            while at < bytes.len() && name(bytes[at]) {
                at += 1;
            }
            let word = text[from..at].to_ascii_lowercase();
            if bytes.get(at) == Some(&b'"')
                && matches!(
                    &*word,
                    "b" | "o" | "x" | "d" | "ub" | "uo" | "ux" | "sb" | "so" | "sx"
                )
            {
                let (value, end) = string(text, at, pos)?;
                at = end;
                Token::Bits(bits(&word, &value, None, pos)?)
            } else {
                Token::Word(word.into())
            }
        } else if c.is_ascii_digit() {
            let (token, end) = number(text, at, pos)?;
            at = end;
            token
        } else if c == b'"' {
            let (value, end) = string(text, at, pos)?;
            at = end;
            Token::Str(value.into())
        } else if c == b'\\' {
            let Some(end) = text[at + 1..].find('\\') else {
                return fail("this name has no end".into());
            };
            at += end + 2;
            Token::Extended(text[from..at].into())
        } else if let Some(value) = character(text, at, &out) {
            at += 2 + value.len_utf8();
            Token::Char(value)
        } else if let Some(symbol) = SYMBOLS.iter().find(|s| text[at..].starts_with(**s)) {
            at += symbol.len();
            Token::Sym(symbol)
        } else {
            let c = text[at..].chars().next().unwrap();
            return fail(format!("VHDL has no use for {c:?} here"));
        };
        if !off {
            out.push(Lexeme {
                token,
                text: text[from..at].into(),
                pos,
            });
        }
    }
    let pos = out.last().map_or(
        Pos {
            file,
            line: 1,
            col: 1,
        },
        |last| last.pos,
    );
    out.push(Lexeme {
        token: Token::End,
        text: "".into(),
        pos,
    });
    Ok(out)
}

/// `'x'`, unless the quote starts an attribute.
fn character(text: &str, at: usize, before: &[Lexeme]) -> Option<char> {
    let rest = text[at..].strip_prefix('\'')?;
    let value = rest.chars().next()?;
    if !rest[value.len_utf8()..].starts_with('\'') {
        return None;
    }
    let named = match before.last().map(|l| &l.token) {
        Some(Token::Word(word)) => !RESERVED.contains(&&**word) || &**word == "all",
        Some(Token::Extended(_) | Token::Sym(")" | "]") | Token::Str(_)) => true,
        _ => false,
    };
    // `std_logic'('1')` has a quote after a name.
    (!named || value != '(').then_some(value)
}

fn string(text: &str, at: usize, pos: Pos) -> Result<(String, usize)> {
    let mut value = String::new();
    let mut chars = text[at + 1..].char_indices().peekable();
    while let Some((n, c)) = chars.next() {
        match c {
            '"' if chars.peek().is_some_and(|(_, c)| *c == '"') => {
                chars.next();
                value.push('"');
            }
            '"' => return Ok((value, at + n + 2)),
            '\n' => break,
            c => value.push(c),
        }
    }
    Err(Problem::error(pos, "this string has no end on its line"))
}

/// The characters of a bit string: `x"3F"` is `00111111`.
fn bits(base: &str, value: &str, width: Option<usize>, pos: Pos) -> Result<Rc<str>> {
    let mut out = String::new();
    let size = match base.trim_start_matches(['u', 's']) {
        "b" => 1,
        "o" => 3,
        "x" => 4,
        _ => {
            let digits = value.replace('_', "");
            let number: u128 = digits
                .parse()
                .map_err(|_| Problem::error(pos, "write this number with digits only"))?;
            out = format!("{number:b}");
            1
        }
    };
    if out.is_empty() {
        for c in value.chars().filter(|c| *c != '_') {
            match c.to_digit(1 << size) {
                Some(digit) => out.push_str(&format!("{digit:0size$b}")),
                None if c.is_ascii_hexdigit() => {
                    return Err(Problem::error(
                        pos,
                        format!("{c} is no digit of this bit string"),
                    ));
                }
                None => out.extend(std::iter::repeat_n(c, size)),
            }
        }
    }
    if let Some(width) = width {
        let fill = match base.starts_with('s') {
            true => out.chars().next().unwrap_or('0'),
            false => '0',
        };
        if out.len() > width {
            let cut = out.len() - width;
            if out[..cut].chars().any(|c| c != fill) {
                return Err(Problem::error(
                    pos,
                    format!("this value needs more than {width} bits"),
                ));
            }
            out.drain(..cut);
        } else {
            let more: String = std::iter::repeat_n(fill, width - out.len()).collect();
            out.insert_str(0, &more);
        }
    }
    Ok(out.into())
}

fn number(text: &str, at: usize, pos: Pos) -> Result<(Token, usize)> {
    let bytes = text.as_bytes();
    let fail = |text: &str| Problem::error(pos, text);
    let digits = |from: usize, hex: bool| {
        let mut to = from;
        while to < bytes.len()
            && (bytes[to] == b'_'
                || if hex {
                    bytes[to].is_ascii_hexdigit()
                } else {
                    bytes[to].is_ascii_digit()
                })
        {
            to += 1;
        }
        to
    };
    let mut end = digits(at, false);
    let whole = text[at..end].replace('_', "");
    let exponent = |end: usize| -> Option<(i32, usize)> {
        let rest = text[end..].strip_prefix(['e', 'E'])?;
        let sign = usize::from(rest.starts_with(['+', '-']));
        let to = digits(end + 1 + sign, false);
        let value: i32 = text[end + 1 + sign..to].replace('_', "").parse().ok()?;
        Some((if rest.starts_with('-') { -value } else { value }, to))
    };
    if bytes.get(end) == Some(&b'#') {
        let base: u32 = whole.parse().map_err(|_| fail("this base is too large"))?;
        if !(2..=16).contains(&base) {
            return Err(fail("a base is from 2 to 16"));
        }
        let from = end + 1;
        end = digits(from, true);
        let mut value = 0i128;
        for c in text[from..end].chars().filter(|c| *c != '_') {
            let digit = c
                .to_digit(base)
                .ok_or_else(|| fail(&format!("{c} is no digit in base {base}")))?;
            value = value
                .checked_mul(base as i128)
                .and_then(|v| v.checked_add(digit as i128))
                .ok_or_else(|| fail("this number is too large"))?;
        }
        if bytes.get(end) != Some(&b'#') {
            return Err(fail("this number needs a # at its end"));
        }
        end += 1;
        if let Some((power, to)) = exponent(end) {
            end = to;
            let factor = (base as i128)
                .checked_pow(power.max(0) as u32)
                .ok_or_else(|| fail("this number is too large"))?;
            value = value
                .checked_mul(factor)
                .ok_or_else(|| fail("this number is too large"))?;
        }
        return Ok((Token::Int(value), end));
    }
    if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end = digits(end + 1, false);
        let mut value: f64 = text[at..end]
            .replace('_', "")
            .parse()
            .map_err(|_| fail("this number isn't valid"))?;
        if let Some((power, to)) = exponent(end) {
            end = to;
            value *= 10f64.powi(power);
        }
        return Ok((Token::Real(value), end));
    }
    // `8x"3F"`
    let letters = text[end..]
        .find(|c: char| !c.is_ascii_alphabetic())
        .map_or(text.len(), |n| end + n);
    let base = text[end..letters].to_ascii_lowercase();
    if bytes.get(letters) == Some(&b'"')
        && matches!(
            &*base,
            "b" | "o" | "x" | "d" | "ub" | "uo" | "ux" | "sb" | "so" | "sx"
        )
    {
        let width = whole.parse().map_err(|_| fail("this width is too large"))?;
        let (value, to) = string(text, letters, pos)?;
        return Ok((Token::Bits(bits(&base, &value, Some(width), pos)?), to));
    }
    let mut value: i128 = whole
        .parse()
        .map_err(|_| fail("this number is too large"))?;
    if let Some((power, to)) = exponent(end) {
        end = to;
        value = 10i128
            .checked_pow(power.max(0) as u32)
            .and_then(|factor| value.checked_mul(factor))
            .ok_or_else(|| fail("this number is too large"))?;
    }
    Ok((Token::Int(value), end))
}
