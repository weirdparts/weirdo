//! Python `json` compatible serialization and the small Python-semantics
//! helpers the ported passes share (top-module selection, integer bits, CSV).

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

/// How a Python step wrote its JSON file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// `json.dump(doc, f)`: `", "` and `": "` separators, no trailing newline.
    Default,
    /// `json.dump(doc, f, indent=2)` followed by `"\n"`.
    Indent2,
    /// `json.dump(doc, f, sort_keys=True, separators=(",", ":"))` followed by `"\n"`.
    SortedCompact,
}

/// Serialize `value` exactly as CPython's `json` module does in `style`
/// (`ensure_ascii=True`).
pub fn dumps(value: &Value, style: Style) -> String {
    let mut out = String::new();
    write_value(&mut out, value, style, 0);
    if style != Style::Default {
        out.push('\n');
    }
    out
}

fn write_value(out: &mut String, value: &Value, style: Style, level: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number_repr(n)),
        Value::String(s) => write_str(out, s),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                separator(out, style, level + 1, i == 0);
                write_value(out, item, style, level + 1);
            }
            close(out, style, level);
            out.push(']');
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            if style == Style::SortedCompact {
                entries.sort_by(|a, b| a.0.cmp(b.0));
            }
            for (i, (key, item)) in entries.into_iter().enumerate() {
                separator(out, style, level + 1, i == 0);
                write_str(out, key);
                out.push_str(if style == Style::SortedCompact {
                    ":"
                } else {
                    ": "
                });
                write_value(out, item, style, level + 1);
            }
            close(out, style, level);
            out.push('}');
        }
    }
}

fn separator(out: &mut String, style: Style, level: usize, first: bool) {
    match style {
        Style::Default => {
            if !first {
                out.push_str(", ");
            }
        }
        Style::SortedCompact => {
            if !first {
                out.push(',');
            }
        }
        Style::Indent2 => {
            if !first {
                out.push(',');
            }
            out.push('\n');
            out.push_str(&" ".repeat(2 * level));
        }
    }
}

fn close(out: &mut String, style: Style, level: usize) {
    if style == Style::Indent2 {
        out.push('\n');
        out.push_str(&" ".repeat(2 * level));
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{:04x}", unit);
                }
            }
        }
    }
    out.push('"');
}

fn number_repr(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    float_repr(n.as_f64().unwrap_or(f64::NAN))
}

/// CPython `float.__repr__` as `json` emits it.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let s = format!("{:e}", f);
    let (mantissa, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if (-4..16).contains(&exp) {
        if exp >= 0 {
            let whole = exp as usize + 1;
            let mut d = digits.clone();
            while d.len() < whole {
                d.push('0');
            }
            out.push_str(&d[..whole]);
            out.push('.');
            out.push_str(if d.len() > whole { &d[whole..] } else { "0" });
        } else {
            out.push_str("0.");
            out.push_str(&"0".repeat((-exp - 1) as usize));
            out.push_str(&digits);
        }
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let _ = write!(out, "e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    out
}

/// Recursively order every object's keys, as a sorted dump and reload would.
pub fn sort_keys(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(sort_keys),
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (key, mut item) in entries {
                sort_keys(&mut item);
                map.insert(key, item);
            }
        }
        _ => {}
    }
}

/// Parse JSON text into a value (Python `json.loads`).
pub fn parse(text: &str) -> Result<Value> {
    serde_json::from_str(text).context("parse JSON")
}

/// Read and parse a JSON file.
pub fn load(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    parse(&text).with_context(|| format!("parse {}", path.display()))
}

/// Python `isinstance(v, int)` for a JSON value.
pub fn is_int(v: &Value) -> bool {
    v.is_i64() || v.is_u64()
}

/// The integer value of a JSON integer.
pub fn int_of(v: &Value) -> Option<i64> {
    v.as_i64()
}

/// Python `str(v)` for the scalar JSON values the passes compare as text.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => number_repr(n),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// `str(module.get("attributes", {}).get("top", "0")) in ("1", "0..01")`.
pub fn is_marked_top(module: &Value) -> bool {
    let value = module.get("attributes").and_then(|a| a.get("top"));
    let text = value.map(py_str).unwrap_or_else(|| "0".into());
    text == "1" || text == "00000000000000000000000000000001"
}

/// Python `len(module.get("cells", {}))`.
fn cell_count(module: &Value) -> usize {
    match module.get("cells") {
        Some(Value::Object(m)) => m.len(),
        Some(Value::Array(a)) => a.len(),
        _ => 0,
    }
}

/// The physical top module the passes edit: the first marked one, else
/// `"top"` when `prefer_top_key` and present, else the first largest.
pub fn top_name(modules: &Map<String, Value>, prefer_top_key: bool) -> Result<String> {
    if let Some((name, _)) = modules.iter().find(|(_, m)| is_marked_top(m)) {
        return Ok(name.clone());
    }
    if prefer_top_key && modules.contains_key("top") {
        return Ok("top".into());
    }
    first_largest(modules).ok_or_else(|| anyhow!("max() arg is an empty sequence"))
}

/// The first module with the most cells (Python `max(..., key=len(cells))`).
pub fn first_largest(modules: &Map<String, Value>) -> Option<String> {
    let mut best: Option<(&String, usize)> = None;
    for (name, module) in modules {
        let n = cell_count(module);
        if best.is_none_or(|(_, b)| n > b) {
            best = Some((name, n));
        }
    }
    best.map(|(n, _)| n.clone())
}

/// `design["modules"]` as a mutable object.
pub fn modules_mut(design: &mut Value) -> Result<&mut Map<String, Value>> {
    design
        .get_mut("modules")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow!("design has no modules object"))
}

/// `design["modules"][name]["cells"]` as a mutable object.
pub fn cells_mut<'a>(design: &'a mut Value, module: &str) -> Result<&'a mut Map<String, Value>> {
    modules_mut(design)?
        .get_mut(module)
        .and_then(|m| m.get_mut("cells"))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow!("module {module} has no cells object"))
}

/// `obj.get(key, {})` for an object-valued member, as an iterator source.
pub fn sub<'a>(v: &'a Value, key: &str) -> Option<&'a Map<String, Value>> {
    v.get(key).and_then(Value::as_object)
}

/// `cell.get("connections", {}).get(port, [])` as a slice.
pub fn conn<'a>(cell: &'a Value, port: &str) -> &'a [Value] {
    cell.get("connections")
        .and_then(|c| c.get(port))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// `cell.get("type")` as text.
pub fn cell_type(cell: &Value) -> Option<&str> {
    cell.get("type").and_then(Value::as_str)
}

/// `cell.get("port_directions", {}).get(port)` as text.
pub fn direction<'a>(cell: &'a Value, port: &str) -> Option<&'a str> {
    cell.get("port_directions")
        .and_then(|d| d.get(port))
        .and_then(Value::as_str)
}

/// `d.setdefault(key, {})` returning the object.
pub fn setdefault_obj<'a>(parent: &'a mut Value, key: &str) -> Result<&'a mut Map<String, Value>> {
    let map = parent
        .as_object_mut()
        .ok_or_else(|| anyhow!("not an object"))?;
    map.entry(key.to_string())
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| anyhow!("{key} is not an object"))
}

/// A JSON string value.
pub fn s(text: &str) -> Value {
    Value::String(text.to_string())
}

/// The four-input LUT `K` parameter yosys writes.
pub const K4: &str = "00000000000000000000000000000100";

/// One `csv.DictReader` row: absent columns are absent keys.
pub type Row = HashMap<String, String>;

/// Read a CSV file as `csv.DictReader` does (header row, quoted fields).
pub fn read_csv(path: &Path) -> Result<Vec<Row>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut records = parse_csv(&text)?.into_iter();
    let Some(header) = records.next() else {
        return Ok(Vec::new());
    };
    Ok(records
        .filter(|r| !r.is_empty())
        .map(|r| header.iter().cloned().zip(r).collect())
        .collect())
}

fn parse_csv(text: &str) -> Result<Vec<Vec<String>>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut started = false;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                quoted = true;
                started = true;
            }
            ',' => {
                row.push(std::mem::take(&mut field));
                started = true;
            }
            '\r' => {}
            '\n' => {
                if started || !field.is_empty() {
                    row.push(std::mem::take(&mut field));
                }
                rows.push(std::mem::take(&mut row));
                started = false;
            }
            _ => {
                field.push(c);
                started = true;
            }
        }
    }
    if quoted {
        bail!("unterminated quoted CSV field");
    }
    if started || !field.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_formats() {
        let v: Value = parse(r#"{"a": [1, "xé\u0001"], "b": {}, "c": [], "d": 1.5}"#).unwrap();
        assert_eq!(
            dumps(&v, Style::Default),
            "{\"a\": [1, \"x\\u00e9\\u0001\"], \"b\": {}, \"c\": [], \"d\": 1.5}"
        );
        assert_eq!(
            dumps(&v, Style::Indent2),
            "{\n  \"a\": [\n    1,\n    \"x\\u00e9\\u0001\"\n  ],\n  \"b\": {},\n  \"c\": [],\n  \"d\": 1.5\n}\n"
        );
        assert_eq!(float_repr(1e16), "1e+16");
        assert_eq!(float_repr(1e-5), "1e-05");
        assert_eq!(float_repr(0.0001), "0.0001");
        assert_eq!(float_repr(123.0), "123.0");
    }
}
