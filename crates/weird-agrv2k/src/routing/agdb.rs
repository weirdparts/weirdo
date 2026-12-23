//! AGDB containers (`chipdb_schema.py`): `AGDB\0`, u16 schema, u32 length, zlib-compressed JSON
//! with tuples tagged `["T", ...]` and frozensets tagged `["F", ...]`.

use super::inflate::zlib_decompress;
use anyhow::{Context, Result, bail};
use std::path::Path;

/// A decoded AGDB value.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Int(i64),
    Float(f64),
    Str(String),
    Bool(bool),
    Null,
    Tuple(Vec<V>),
    Set(Vec<V>),
}

impl V {
    pub fn int(&self) -> Result<i64> {
        match self {
            V::Int(v) => Ok(*v),
            V::Bool(b) => Ok(i64::from(*b)),
            _ => bail!("AGDB value is not an integer: {self:?}"),
        }
    }

    pub fn str(&self) -> Result<&str> {
        match self {
            V::Str(s) => Ok(s),
            _ => bail!("AGDB value is not a string: {self:?}"),
        }
    }

    pub fn items(&self) -> Result<&[V]> {
        match self {
            V::Tuple(v) | V::Set(v) => Ok(v),
            _ => bail!("AGDB value is not a sequence: {self:?}"),
        }
    }
}

/// Read and decompress an AGDB file, returning the JSON payload text.
pub fn payload(path: &Path) -> Result<Vec<u8>> {
    let data = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    if data.len() < 11 || &data[..5] != b"AGDB\x00" {
        bail!("not an AGDB file");
    }
    let schema = u16::from_be_bytes([data[5], data[6]]);
    let length = u32::from_be_bytes([data[7], data[8], data[9], data[10]]) as usize;
    if schema != 1 {
        bail!("unsupported AGDB schema {schema}");
    }
    if length > 512 * 1024 * 1024 {
        bail!("AGDB uncompressed length exceeds safety limit");
    }
    zlib_decompress(&data[11..], length)
}

/// A cursor over the AGDB JSON payload.
pub struct Parser<'a> {
    pub s: &'a [u8],
    pub i: usize,
}

impl<'a> Parser<'a> {
    pub fn new(s: &'a [u8]) -> Self {
        Parser { s, i: 0 }
    }

    #[inline]
    pub fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }

    #[inline]
    pub fn peek(&mut self) -> u8 {
        self.ws();
        if self.i < self.s.len() {
            self.s[self.i]
        } else {
            0
        }
    }

    #[inline]
    pub fn expect(&mut self, c: u8) -> Result<()> {
        if self.peek() != c {
            bail!(
                "invalid AGDB JSON payload at byte {}: expected {:?}",
                self.i,
                c as char
            );
        }
        self.i += 1;
        Ok(())
    }

    /// Consume `,` and return true, or return false before `]`/`}`.
    #[inline]
    pub fn comma(&mut self) -> Result<bool> {
        match self.peek() {
            b',' => {
                self.i += 1;
                Ok(true)
            }
            b']' | b'}' => Ok(false),
            _ => bail!("invalid AGDB JSON payload at byte {}", self.i),
        }
    }

    pub fn string(&mut self) -> Result<String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let start = self.i;
            while self.i < self.s.len() && self.s[self.i] != b'"' && self.s[self.i] != b'\\' {
                self.i += 1;
            }
            out.push_str(std::str::from_utf8(&self.s[start..self.i])?);
            if self.i >= self.s.len() {
                bail!("invalid AGDB JSON payload: unterminated string");
            }
            if self.s[self.i] == b'"' {
                self.i += 1;
                return Ok(out);
            }
            self.i += 1;
            let c = self.s[self.i];
            self.i += 1;
            match c {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{8}'),
                b'f' => out.push('\u{c}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let code =
                        u32::from_str_radix(std::str::from_utf8(&self.s[self.i..self.i + 4])?, 16)?;
                    self.i += 4;
                    let ch = if (0xD800..0xDC00).contains(&code)
                        && self.s.get(self.i..self.i + 2) == Some(b"\\u")
                    {
                        let low = u32::from_str_radix(
                            std::str::from_utf8(&self.s[self.i + 2..self.i + 6])?,
                            16,
                        )?;
                        self.i += 6;
                        char::from_u32(0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00))
                    } else {
                        char::from_u32(code)
                    };
                    out.push(ch.unwrap_or('\u{fffd}'));
                }
                _ => bail!("invalid AGDB JSON escape"),
            }
        }
    }

    /// A bare string without escapes, borrowed (fast path).
    #[inline]
    pub fn raw_str(&mut self) -> Result<&'a [u8]> {
        self.expect(b'"')?;
        let start = self.i;
        while self.i < self.s.len() && self.s[self.i] != b'"' {
            if self.s[self.i] == b'\\' {
                bail!("unexpected escape in AGDB identifier");
            }
            self.i += 1;
        }
        let out = &self.s[start..self.i];
        self.i += 1;
        Ok(out)
    }

    #[inline]
    pub fn int(&mut self) -> Result<i64> {
        self.ws();
        let negative = self.s.get(self.i) == Some(&b'-');
        if negative {
            self.i += 1;
        }
        let start = self.i;
        let mut value: i64 = 0;
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
            value = value * 10 + i64::from(self.s[self.i] - b'0');
            self.i += 1;
        }
        if self.i == start || matches!(self.s.get(self.i), Some(b'.' | b'e' | b'E')) {
            bail!("invalid AGDB integer at byte {}", self.i);
        }
        Ok(if negative { -value } else { value })
    }

    pub fn value(&mut self) -> Result<V> {
        match self.peek() {
            b'"' => Ok(V::Str(self.string()?)),
            b'[' => {
                self.i += 1;
                let tag = self.raw_str()?;
                let mut items = Vec::new();
                while self.comma()? {
                    items.push(self.value()?);
                }
                self.expect(b']')?;
                match tag {
                    b"T" => Ok(V::Tuple(items)),
                    b"F" => Ok(V::Set(items)),
                    _ => bail!("invalid tagged AGDB sequence"),
                }
            }
            b't' => self.word(b"true", V::Bool(true)),
            b'f' => self.word(b"false", V::Bool(false)),
            b'n' => self.word(b"null", V::Null),
            _ => {
                let start = self.i;
                while self.i < self.s.len()
                    && matches!(
                        self.s[self.i],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.i += 1;
                }
                let text = std::str::from_utf8(&self.s[start..self.i])?;
                if let Ok(v) = text.parse::<i64>() {
                    Ok(V::Int(v))
                } else {
                    Ok(V::Float(text.parse().with_context(|| {
                        format!("invalid AGDB number {text:?}")
                    })?))
                }
            }
        }
    }

    fn word(&mut self, word: &[u8], value: V) -> Result<V> {
        if self.s[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(value)
        } else {
            bail!("invalid AGDB JSON payload")
        }
    }

    /// Skip any JSON value.
    pub fn skip(&mut self) -> Result<()> {
        match self.peek() {
            b'"' => {
                self.string()?;
            }
            b'[' | b'{' => {
                let mut depth = 0usize;
                let mut in_string = false;
                while self.i < self.s.len() {
                    let c = self.s[self.i];
                    self.i += 1;
                    if in_string {
                        if c == b'\\' {
                            self.i += 1;
                        } else if c == b'"' {
                            in_string = false;
                        }
                        continue;
                    }
                    match c {
                        b'"' => in_string = true,
                        b'[' | b'{' => depth += 1,
                        b']' | b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                return Ok(());
                            }
                        }
                        _ => {}
                    }
                }
                bail!("invalid AGDB JSON payload");
            }
            _ => {
                while self.i < self.s.len() && !matches!(self.s[self.i], b',' | b']' | b'}') {
                    self.i += 1;
                }
            }
        }
        Ok(())
    }
}

/// Walk the envelope `{"datasets":{name:[[key,value],...]},"metadata":...,"schema":1}` and call
/// `record(dataset, parser)` positioned at each `[key,value]` record (after its `[`); the callback
/// must consume `key , value` and leave the parser before the closing `]`.
pub fn walk(
    payload: &[u8],
    expected: &[&str],
    mut record: impl FnMut(&str, &mut Parser) -> Result<()>,
) -> Result<()> {
    let mut p = Parser::new(payload);
    p.expect(b'{')?;
    let mut seen: Vec<String> = Vec::new();
    let mut schema_ok = false;
    let mut has_datasets = false;
    loop {
        if p.peek() == b'}' {
            break;
        }
        let key = p.string()?;
        p.expect(b':')?;
        match key.as_str() {
            "datasets" => {
                has_datasets = true;
                p.expect(b'{')?;
                if p.peek() != b'}' {
                    loop {
                        let name = p.string()?;
                        p.expect(b':')?;
                        p.expect(b'[')?;
                        if p.peek() != b']' {
                            loop {
                                p.expect(b'[')?;
                                record(&name, &mut p)?;
                                p.expect(b']')?;
                                if !p.comma()? {
                                    break;
                                }
                            }
                        }
                        p.expect(b']')?;
                        seen.push(name);
                        if !p.comma()? {
                            break;
                        }
                    }
                }
                p.expect(b'}')?;
            }
            "schema" => {
                schema_ok = p.int()? == 1;
            }
            _ => p.skip()?,
        }
        if !p.comma()? {
            break;
        }
    }
    p.expect(b'}')?;
    if !schema_ok || !has_datasets {
        bail!("invalid AGDB envelope");
    }
    let mut got = seen.clone();
    got.sort();
    let mut want: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
    want.sort();
    if got != want {
        bail!("AGDB datasets {got:?}; expected {want:?}");
    }
    Ok(())
}

/// Generic load: every dataset as `(key, value)` records in file order. Callers building maps
/// refuse duplicate keys (`duplicate AGDB key in <name>`).
pub fn load(path: &Path, expected: &[&str]) -> Result<Vec<(String, Vec<(V, V)>)>> {
    let raw = payload(path)?;
    let mut out: Vec<(String, Vec<(V, V)>)> = Vec::new();
    walk(&raw, expected, |name, p| {
        if out.last().map(|(n, _)| n.as_str()) != Some(name) {
            out.push((name.to_string(), Vec::new()));
        }
        let key = p.value()?;
        p.expect(b',')?;
        let value = p.value()?;
        out.last_mut().unwrap().1.push((key, value));
        Ok(())
    })?;
    Ok(out)
}
