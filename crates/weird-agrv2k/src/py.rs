//! Python builtin semantics the generator depends on.

use anyhow::{Result, bail};

/// `int(text)` for base-10 text: surrounding whitespace, a sign and `_` digit separators.
pub fn int(text: &str) -> Result<i64> {
    let bytes = text.as_bytes();
    if !bytes.is_empty() && bytes.len() <= 18 && bytes.iter().all(u8::is_ascii_digit) {
        return Ok(bytes
            .iter()
            .fold(0i64, |value, &b| value * 10 + i64::from(b - b'0')));
    }
    let trimmed = text.trim_matches(|c: char| c.is_whitespace());
    let (negative, digits) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    let valid = !digits.is_empty()
        && !digits.starts_with('_')
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    if !valid {
        bail!("invalid literal for int() with base 10: {text:?}");
    }
    let value: i64 = digits.replace('_', "").parse()?;
    Ok(if negative { -value } else { value })
}

/// `float(text)`.
pub fn float(text: &str) -> Result<f64> {
    let trimmed = text.trim().replace('_', "");
    match trimmed.to_ascii_lowercase().as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => return Ok(f64::INFINITY),
        "-inf" | "-infinity" => return Ok(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => return Ok(f64::NAN),
        _ => {}
    }
    Ok(trimmed.parse()?)
}

/// `text.rstrip("0123456789")`.
pub fn strip_digits(text: &str) -> &str {
    text.trim_end_matches(|c: char| c.is_ascii_digit())
}

/// Split `RMUX12` into `("RMUX", 12)` as `family = s.rstrip(digits); int(s[len(family):])`.
pub fn family_index(text: &str) -> Result<(&str, i64)> {
    let family = strip_digits(text);
    Ok((family, int(&text[family.len()..])?))
}

/// SHA-256 hex digest.
pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for byte in digest.iter() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}
