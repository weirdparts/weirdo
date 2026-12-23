//! `agrv2k.cc` lines 76-155 and the C library parsing it leans on: the
//! fail-closed CSV reader, `to_int`/`to_double`, and `strtol`/`strtod`/`sscanf`
//! equivalents for ported format strings.

use anyhow::{Context as _, Result, bail};
use std::path::Path;

/// The tiny fail-closed CSV reader: quoted fields with doubled quotes, no
/// multiline fields; every malformed quote is an error.
#[derive(Debug)]
pub struct Csv {
    lines: std::vec::IntoIter<String>,
    /// The current row's fields.
    pub fields: Vec<String>,
}

impl Csv {
    /// Open `path`; a missing file is `cannot open chipdb file`.
    pub fn open(path: impl AsRef<Path>) -> Result<Csv> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .ok()
            .with_context(|| format!("agrv2k: cannot open chipdb file '{}'", path.display()))?;
        let lines: Vec<String> = text.split_terminator('\n').map(str::to_string).collect();
        Ok(Csv {
            lines: lines.into_iter(),
            fields: Vec::new(),
        })
    }

    /// Read the next row into `fields`; `false` at end of file. An empty line
    /// is a row with no fields.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<bool> {
        let Some(mut line) = self.lines.next() else {
            return Ok(false);
        };
        if line.ends_with('\r') {
            line.pop();
        }
        self.fields.clear();
        if line.is_empty() {
            return Ok(true);
        }
        let mut cur = String::new();
        let (mut in_quotes, mut closed_quote) = (false, false);
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if in_quotes {
                if ch != '"' {
                    cur.push(ch);
                } else if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                    closed_quote = true;
                }
                continue;
            }
            if closed_quote {
                if ch != ',' {
                    bail!("agrv2k: malformed quoted CSV field");
                }
                self.fields.push(std::mem::take(&mut cur));
                closed_quote = false;
                continue;
            }
            if ch == ',' {
                self.fields.push(std::mem::take(&mut cur));
            } else if ch == '"' {
                if !cur.is_empty() {
                    bail!("agrv2k: malformed quoted CSV field");
                }
                in_quotes = true;
            } else {
                cur.push(ch);
            }
        }
        if in_quotes {
            bail!("agrv2k: unterminated quoted CSV field");
        }
        self.fields.push(cur);
        Ok(true)
    }

    /// Field `i`, or `""` past the end.
    pub fn at(&self, i: usize) -> &str {
        self.fields.get(i).map_or("", String::as_str)
    }

    /// Whether the row is exactly `expected`.
    pub fn is(&self, expected: &[&str]) -> bool {
        self.fields.len() == expected.len() && self.fields.iter().zip(expected).all(|(a, b)| a == b)
    }
}

/// `to_int`: `dflt` for an empty string, else `strtol` (base 10).
pub fn to_int(s: &str, dflt: i32) -> i32 {
    if s.is_empty() {
        dflt
    } else {
        strtol(s).0 as i32
    }
}

/// `to_double`: `dflt` for an empty string, else `strtod`.
pub fn to_double(s: &str, dflt: f64) -> f64 {
    if s.is_empty() { dflt } else { strtod(s).0 }
}

/// `atoi`.
pub fn atoi(s: &str) -> i32 {
    strtol(s).0 as i32
}

/// `atof`.
pub fn atof(s: &str) -> f64 {
    strtod(s).0
}

/// `strtol(s, &end, 10)`: the value (saturating) and the bytes consumed, 0 if none.
pub fn strtol(s: &str) -> (i64, usize) {
    let b = s.as_bytes();
    let mut i = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    let neg = matches!(b.get(i), Some(b'-'));
    if matches!(b.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let start = i;
    let mut v: i64 = 0;
    while let Some(d) = b.get(i).filter(|c| c.is_ascii_digit()) {
        v = v.saturating_mul(10).saturating_add(i64::from(d - b'0'));
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    (if neg { -v } else { v }, i)
}

/// `strtod` for decimal input: the value and the bytes consumed, 0 if none.
pub fn strtod(s: &str) -> (f64, usize) {
    let b = s.as_bytes();
    let lead = b.iter().take_while(|c| c.is_ascii_whitespace()).count();
    let mut i = lead;
    if matches!(b.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let int_digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    i += int_digits;
    let mut frac_digits = 0;
    if b.get(i) == Some(&b'.') {
        frac_digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if int_digits + frac_digits > 0 {
            i += 1 + frac_digits;
        }
    }
    if int_digits + frac_digits == 0 {
        let rest = s[lead..]
            .trim_start_matches(['+', '-'])
            .to_ascii_lowercase();
        for word in ["infinity", "inf", "nan"] {
            if rest.starts_with(word) {
                let sign = usize::from(matches!(b.get(lead), Some(b'-' | b'+')));
                let end = lead + sign + word.len();
                return (s[lead..end].parse().unwrap_or(0.0), end);
            }
        }
        return (0.0, 0);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'-' | b'+')) {
            j += 1;
        }
        let exp_digits = b[j..].iter().take_while(|c| c.is_ascii_digit()).count();
        if exp_digits > 0 {
            i = j + exp_digits;
        }
    }
    (s[lead..i].parse().unwrap_or(0.0), i)
}

/// A cursor for porting `sscanf` format strings piece by piece. Each method
/// consumes one directive and returns `None` on a mismatch, so `sscanf(...) ==
/// N` becomes a chain of `?` that reaches the end.
#[derive(Clone, Copy, Debug)]
pub struct Scan<'a> {
    rest: &'a str,
}

impl<'a> Scan<'a> {
    /// Start scanning `s`.
    pub fn new(s: &'a str) -> Self {
        Scan { rest: s }
    }
    /// The unconsumed input.
    pub fn rest(&self) -> &'a str {
        self.rest
    }
    /// Literal text (no whitespace in it).
    pub fn lit(&mut self, text: &str) -> Option<()> {
        self.rest = self.rest.strip_prefix(text)?;
        Some(())
    }
    /// `%d`.
    pub fn int(&mut self) -> Option<i32> {
        let (v, n) = strtol(self.rest);
        if n == 0 {
            return None;
        }
        self.rest = &self.rest[n..];
        Some(v as i32)
    }
    /// `%lf`.
    pub fn float(&mut self) -> Option<f64> {
        let (v, n) = strtod(self.rest);
        if n == 0 {
            return None;
        }
        self.rest = &self.rest[n..];
        Some(v)
    }
    /// `%N[^c]`: one to `max` characters other than `stop`.
    pub fn until(&mut self, stop: char, max: usize) -> Option<&'a str> {
        let end = self
            .rest
            .char_indices()
            .take(max)
            .find(|&(_, c)| c == stop)
            .map_or_else(
                || self.rest.chars().take(max).map(char::len_utf8).sum(),
                |(i, _)| i,
            );
        if end == 0 {
            return None;
        }
        let (head, tail) = self.rest.split_at(end);
        self.rest = tail;
        Some(head)
    }
    /// `%c`: one character.
    pub fn char(&mut self) -> Option<char> {
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_number_parsing() {
        assert_eq!(strtol("  -12ab"), (-12, 5));
        assert_eq!(strtol("x"), (0, 0));
        assert_eq!(strtod("0.25e1x"), (2.5, 6));
        assert_eq!(strtod(".5"), (0.5, 2));
        assert_eq!(strtod("1e"), (1.0, 1));
        assert_eq!(to_double("", 0.05), 0.05);
        let mut s = Scan::new("X14Y8_ClkMUX3");
        assert_eq!(
            (s.lit("X"), s.int(), s.lit("Y"), s.int()),
            (Some(()), Some(14), Some(()), Some(8))
        );
        assert_eq!(
            (s.lit("_ClkMUX"), s.int(), s.char()),
            (Some(()), Some(3), None)
        );
    }
}
