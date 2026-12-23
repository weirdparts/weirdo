//! Arbitrary-width integers for BRAM parameters (`bram._param_int`): INIT_VAL is 9216 bits.

use anyhow::{Result, bail};
use serde_json::Value;

/// A non-negative magnitude in little-endian 64-bit limbs plus a sign.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PInt {
    pub negative: bool,
    pub limbs: Vec<u64>,
}

impl PInt {
    pub fn from_i64(value: i64) -> PInt {
        let mut out = PInt {
            negative: value < 0,
            limbs: vec![value.unsigned_abs()],
        };
        out.trim();
        out
    }

    fn trim(&mut self) {
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
        if self.limbs.is_empty() {
            self.negative = false;
        }
    }

    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    /// `(value >> k) & 1` for a non-negative value.
    pub fn bit(&self, k: usize) -> bool {
        self.limbs
            .get(k / 64)
            .is_some_and(|limb| limb >> (k % 64) & 1 != 0)
    }

    /// The value when it fits an `i64`.
    pub fn as_i64(&self) -> Option<i64> {
        match self.limbs.len() {
            0 => Some(0),
            1 => {
                let magnitude = self.limbs[0];
                if self.negative {
                    (magnitude <= 1 << 63).then(|| (magnitude as i128).wrapping_neg() as i64)
                } else {
                    i64::try_from(magnitude).ok()
                }
            }
            _ => None,
        }
    }

    fn mul_add(&mut self, base: u64, digit: u64) {
        let mut carry = digit as u128;
        for limb in self.limbs.iter_mut() {
            let value = (*limb as u128) * (base as u128) + carry;
            *limb = value as u64;
            carry = value >> 64;
        }
        if carry != 0 {
            self.limbs.push(carry as u64);
        }
    }
}

/// `int(text, base)` for base 2, 8, 10, 16, or 0 (prefix-detected).
pub fn py_int(text: &str, base: u32) -> Result<PInt> {
    let original = text;
    let text = text.trim();
    let (negative, mut body) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let lower = body.to_ascii_lowercase();
    let mut base = base;
    let prefixed = |p: &str| lower.starts_with(p);
    if base == 0 {
        if prefixed("0x") {
            base = 16;
            body = &body[2..];
        } else if prefixed("0o") {
            base = 8;
            body = &body[2..];
        } else if prefixed("0b") {
            base = 2;
            body = &body[2..];
        } else {
            base = 10;
            let digits = body.replace('_', "");
            if digits.len() > 1 && digits.starts_with('0') && digits.bytes().any(|b| b != b'0') {
                bail!("invalid literal for int() with base 0: {original:?}");
            }
        }
        if body.starts_with('_') && base != 10 {
            body = &body[1..];
        }
    } else if (base == 16 && prefixed("0x"))
        || (base == 8 && prefixed("0o"))
        || (base == 2 && prefixed("0b"))
    {
        body = &body[2..];
        if body.starts_with('_') {
            body = &body[1..];
        }
    }
    if body.is_empty() || body.starts_with('_') || body.ends_with('_') || body.contains("__") {
        bail!("invalid literal for int() with base {base}: {original:?}");
    }
    let mut out = PInt::default();
    for c in body.chars() {
        if c == '_' {
            continue;
        }
        let Some(digit) = c.to_digit(base) else {
            bail!("invalid literal for int() with base {base}: {original:?}");
        };
        out.mul_add(base as u64, digit as u64);
    }
    out.negative = negative;
    out.trim();
    Ok(out)
}

/// `bram._param_int(params, key, default)`.
pub fn param_int(params: Option<&Value>, key: &str) -> Result<Option<PInt>> {
    let Some(value) = params.and_then(|params| params.get(key)) else {
        return Ok(None);
    };
    match value {
        Value::Null => Ok(None),
        Value::Number(number) => match number.as_i64() {
            Some(value) => Ok(Some(PInt::from_i64(value))),
            None => bail!("BRAM parameter {key} is not an integer"),
        },
        Value::Bool(flag) => Ok(Some(PInt::from_i64(*flag as i64))),
        other => {
            let mut text = match other {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            if text.chars().any(|c| "xzXZ".contains(c))
                && text.chars().all(|c| "01xzXZ".contains(c))
            {
                text = text
                    .chars()
                    .map(|c| if "xzXZ".contains(c) { '0' } else { c })
                    .collect();
            }
            if text.to_lowercase().starts_with("0x") {
                return py_int(&text, 16).map(Some);
            }
            if text.chars().all(|c| c == '0' || c == '1') && text.chars().count() > 2 {
                return py_int(&text, 2).map(Some);
            }
            match py_int(&text, 0) {
                Ok(value) => Ok(Some(value)),
                Err(_) => py_int(&text, 2).map(Some),
            }
        }
    }
}

/// `_param_int(params, key, default)` as an `i64`; values beyond `i64` read as `None`.
pub fn param_i64(params: Option<&Value>, key: &str, default: i64) -> Result<Option<i64>> {
    Ok(match param_int(params, key)? {
        None => Some(default),
        Some(value) => value.as_i64(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_int_semantics() {
        let v = |s: &str| {
            param_int(Some(&serde_json::json!({"k": s})), "k")
                .unwrap()
                .unwrap()
                .as_i64()
        };
        assert_eq!(v("10"), Some(10));
        assert_eq!(v("010"), Some(2));
        assert_eq!(v("01"), Some(1));
        assert_eq!(v("0x1F"), Some(31));
        assert_eq!(v("00000000000000000000000000001111"), Some(15));
        assert_eq!(v("1x"), Some(10));
        assert_eq!(v("7"), Some(7));
        assert!(param_int(Some(&serde_json::json!({"k": "08"})), "k").is_err());
    }
}
