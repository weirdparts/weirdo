//! Python semantics over parsed routed-JSON values (`dict.get`, `str()`, `int(text, base)`,
//! `json.dumps(sort_keys=True)`).

use serde_json::{Map, Value};
use std::sync::LazyLock;

static EMPTY_MAP: LazyLock<Map<String, Value>> = LazyLock::new(Map::new);
static EMPTY_LIST: Vec<Value> = Vec::new();

/// `value.get(key, {})` for an object value; a non-object reads as empty.
pub fn obj<'a>(value: &'a Value, key: &str) -> &'a Map<String, Value> {
    value
        .get(key)
        .and_then(Value::as_object)
        .unwrap_or(&EMPTY_MAP)
}

/// `value.get(key) or {}`.
pub fn obj_of(value: Option<&Value>) -> &Map<String, Value> {
    value.and_then(Value::as_object).unwrap_or(&EMPTY_MAP)
}

/// `value.get(key, [])` for a list value; a non-list reads as empty.
pub fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&EMPTY_LIST)
}

pub fn list_of(value: Option<&Value>) -> &[Value] {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&EMPTY_LIST)
}

pub fn attrs(cell: &Value) -> &Map<String, Value> {
    obj(cell, "attributes")
}

pub fn params(cell: &Value) -> &Map<String, Value> {
    obj(cell, "parameters")
}

pub fn connections(cell: &Value) -> &Map<String, Value> {
    obj(cell, "connections")
}

pub fn cell_type(cell: &Value) -> Option<&str> {
    cell.get("type").and_then(Value::as_str)
}

/// Python truthiness.
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// `isinstance(value, int) and not isinstance(value, bool)`.
pub fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// `str(value)`.
pub fn py_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => i.to_string(),
            (_, Some(u)) => u.to_string(),
            _ => float_repr(n.as_f64().unwrap_or(0.0)),
        },
        other => py_repr(other),
    }
}

/// `repr(value)` for diagnostics.
pub fn py_repr(value: &Value) -> String {
    match value {
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(py_repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("'{}': {}", k, py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => py_str(other),
    }
}

/// `repr(text)` of a Python str.
pub fn repr_str(text: &str) -> String {
    py_repr(&Value::String(text.to_string()))
}

/// `repr(value)` of an optional value (`None` when absent).
pub fn repr_opt(value: Option<&Value>) -> String {
    value.map(py_repr).unwrap_or_else(|| "None".into())
}

fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let abs = value.abs();
    if abs != 0.0 && !(1e-4..1e16).contains(&abs) {
        let text = format!("{value:e}");
        let (mantissa, exponent) = text.split_once('e').unwrap();
        let exponent: i32 = exponent.parse().unwrap();
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", exponent.abs());
    }
    let text = format!("{value}");
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

/// `int(text, base)` for base 2, 8, 10 or 16, or 0 (prefix-selected).
pub fn int_base(text: &str, base: u32) -> Option<i128> {
    let trimmed = text.trim();
    let (negative, rest) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    let lower = rest.to_ascii_lowercase();
    let prefixed = |p: &str| lower.starts_with(p);
    let (radix, digits, had_prefix) = match base {
        0 if prefixed("0x") => (16, &rest[2..], true),
        0 if prefixed("0o") => (8, &rest[2..], true),
        0 if prefixed("0b") => (2, &rest[2..], true),
        0 => (10, rest, false),
        16 if prefixed("0x") => (16, &rest[2..], true),
        8 if prefixed("0o") => (8, &rest[2..], true),
        2 if prefixed("0b") => (2, &rest[2..], true),
        b => (b, rest, false),
    };
    let digits = if had_prefix {
        digits.strip_prefix('_').unwrap_or(digits)
    } else {
        digits
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
    {
        return None;
    }
    let clean: String = digits.chars().filter(|&c| c != '_').collect();
    if !clean.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    if base == 0
        && radix == 10
        && clean.len() > 1
        && clean.starts_with('0')
        && clean.chars().any(|c| c != '0')
    {
        return None;
    }
    let value = i128::from_str_radix(&clean, radix).ok()?;
    Some(if negative { -value } else { value })
}

/// `int(str(value), 2)`.
pub fn int2(value: &Value) -> Option<i128> {
    int_base(&py_str(value), 2)
}

/// A hashable signal-bit identity (`int` or `str` list element).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BitKey {
    Int(i64),
    Str(String),
    Other(String),
}

impl BitKey {
    pub fn of(value: &Value) -> BitKey {
        match value {
            Value::Number(n) if n.as_i64().is_some() => BitKey::Int(n.as_i64().unwrap()),
            Value::String(s) => BitKey::Str(s.clone()),
            other => BitKey::Other(other.to_string()),
        }
    }
}

/// `json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True)`.
pub fn json_dumps_sorted(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => out.push_str(&i.to_string()),
            (_, Some(u)) => out.push_str(&u.to_string()),
            _ => out.push_str(&float_repr(n.as_f64().unwrap_or(0.0))),
        },
        Value::String(s) => json_string(s, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                json_dumps_sorted(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                json_string(key, out);
                out.push(':');
                json_dumps_sorted(&map[key], out);
            }
            out.push('}');
        }
    }
}

fn json_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_int_parsing() {
        assert_eq!(int_base("0101", 2), Some(5));
        assert_eq!(int_base("0b_11", 2), Some(3));
        assert_eq!(int_base("0x1F", 0), Some(31));
        assert_eq!(int_base("010", 0), None);
        assert_eq!(int_base("000", 0), Some(0));
        assert_eq!(int_base("1x", 2), None);
        assert_eq!(int_base(" 1_0 ", 2), Some(2));
    }
}
