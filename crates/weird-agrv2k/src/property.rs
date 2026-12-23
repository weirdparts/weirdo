//! Cell and net attribute values with nextpnr's semantics.

/// A parameter or attribute: a string, or a little-endian vector of `0`, `1`, `x`, `z`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Property {
    /// Whether this is a literal string.
    pub is_string: bool,
    /// The string, or the bits with bit 0 first.
    pub str: String,
    /// The low 64 bits of a bit vector.
    pub intval: i64,
}

impl Property {
    /// A bit vector of `width` bits holding `value`.
    pub fn int(value: i64, width: usize) -> Self {
        let str = (0..width)
            .map(|i| {
                if i < 64 && value & (1i64 << i) != 0 {
                    '1'
                } else {
                    '0'
                }
            })
            .collect();
        Property {
            is_string: false,
            str,
            intval: value,
        }
    }

    /// A literal string.
    pub fn string(value: impl Into<String>) -> Self {
        Property {
            is_string: true,
            str: value.into(),
            intval: 0xDEADBEEF,
        }
    }

    /// Parse nextpnr's JSON form: `[01xz]*` (most significant bit first) is a
    /// bit vector, one trailing space escapes a string that would read as bits.
    pub fn from_string(s: &str) -> Self {
        match s.find(|c| !matches!(c, '0' | '1' | 'x' | 'z')) {
            None => {
                let mut p = Property {
                    is_string: false,
                    str: s.chars().rev().collect(),
                    intval: 0,
                };
                p.update_intval();
                p
            }
            Some(cursor) if s[cursor..].bytes().all(|b| b == b' ') => {
                Property::string(&s[..s.len() - 1])
            }
            Some(_) => Property::string(s),
        }
    }

    /// The JSON form, the inverse of [`Property::from_string`].
    pub fn to_json_string(&self) -> String {
        if !self.is_string {
            return self.str.chars().rev().collect();
        }
        let mut state = 0;
        for c in self.str.chars() {
            if state == 0 {
                if matches!(c, '0' | '1' | 'x' | 'z') {
                } else if c == ' ' {
                    state = 1;
                } else {
                    state = 2;
                }
            } else if state == 1 && c != ' ' {
                state = 2;
            }
        }
        if state < 2 {
            format!("{} ", self.str)
        } else {
            self.str.clone()
        }
    }

    fn update_intval(&mut self) {
        self.intval = 0;
        for (i, c) in self.str.bytes().enumerate() {
            if c == b'1' && i < 64 {
                self.intval |= 1i64 << i;
            }
        }
    }

    /// The value of a bit vector; panics on a string, as nextpnr asserts.
    pub fn as_int64(&self) -> i64 {
        assert!(!self.is_string, "property is a string");
        self.intval
    }

    /// The string; panics on a bit vector, as nextpnr asserts.
    pub fn as_string(&self) -> &str {
        assert!(self.is_string, "property is not a string");
        &self.str
    }

    /// Any bit set.
    pub fn as_bool(&self) -> bool {
        if self.str.len() <= 64 {
            self.intval != 0
        } else {
            self.str.contains('1')
        }
    }

    /// Bits, least significant first.
    pub fn as_bits(&self) -> Vec<bool> {
        assert!(!self.is_string, "property is a string");
        self.str.bytes().map(|c| c == b'1').collect()
    }

    /// Width in bits.
    pub fn size(&self) -> usize {
        if self.is_string {
            8 * self.str.len()
        } else {
            self.str.len()
        }
    }

    /// Bits `offset..offset + len`, padded with zeros.
    pub fn extract(&self, offset: usize, len: usize) -> Property {
        let bytes = self.str.as_bytes();
        let mut p = Property {
            is_string: false,
            str: (offset..offset + len)
                .map(|i| bytes.get(i).map_or('0', |&b| b as char))
                .collect(),
            intval: 0,
        };
        p.update_intval();
        p
    }

    /// Whether all bits are 0 or 1.
    pub fn is_fully_def(&self) -> bool {
        !self.is_string && self.str.bytes().all(|c| c == b'0' || c == b'1')
    }
}

impl From<i64> for Property {
    fn from(value: i64) -> Self {
        Property::int(value, 32)
    }
}

impl From<&str> for Property {
    fn from(value: &str) -> Self {
        Property::string(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip() {
        for s in ["0101", "hello", "01 ", "x1z0", "", "a b"] {
            assert_eq!(Property::from_string(s).to_json_string(), s);
        }
        assert_eq!(Property::from_string("0101").as_int64(), 5);
        assert_eq!(Property::from_string("01 ").as_string(), "01");
        assert_eq!(Property::int(5, 4).to_json_string(), "0101");
    }
}
