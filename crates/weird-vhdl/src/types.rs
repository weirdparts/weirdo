//! Types with their limits, and values that are known.
use crate::ast::Id;
use std::rc::Rc;

/// What the language or its libraries know about an enumeration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnumKind {
    Boolean,
    Bit,
    Logic,
    Character,
    /// One of the project.
    Own,
}

#[derive(Debug)]
pub struct EnumDef {
    pub id: u32,
    pub name: Rc<str>,
    pub kind: EnumKind,
    pub literals: Vec<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayKind {
    /// `std_logic_vector`
    Logic,
    Unsigned,
    Signed,
    Bits,
    Text,
    Own,
}

#[derive(Debug)]
pub struct ArrayDef {
    pub id: u32,
    pub name: Rc<str>,
    pub kind: ArrayKind,
    pub index: Ty,
}

#[derive(Debug)]
pub struct RecordDef {
    pub id: u32,
    pub name: Rc<str>,
}

/// The first and last index of an array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    pub left: i64,
    pub right: i64,
    pub down: bool,
}

impl Bound {
    pub fn len(self) -> usize {
        let last = if self.down {
            self.left - self.right
        } else {
            self.right - self.left
        };
        (last + 1).max(0) as usize
    }

    /// How far `index` is from the left.
    pub fn offset(self, index: i64) -> Option<usize> {
        let n = if self.down {
            self.left - index
        } else {
            index - self.left
        };
        (n >= 0 && (n as usize) < self.len()).then_some(n as usize)
    }

    pub fn index(self, offset: usize) -> i64 {
        match self.down {
            true => self.left - offset as i64,
            false => self.left + offset as i64,
        }
    }
}

#[derive(Debug)]
pub struct ArrayTy {
    pub def: Rc<ArrayDef>,
    pub bound: Option<Bound>,
    pub elem: Ty,
}

#[derive(Debug)]
pub struct RecordTy {
    pub def: Rc<RecordDef>,
    pub fields: Vec<(Id, Ty)>,
}

#[derive(Debug)]
pub struct IntDef {
    pub id: u32,
    pub name: Rc<str>,
    /// The range that its declaration gives, which can go down or be empty.
    pub range: Option<Bound>,
}

#[derive(Clone, Debug)]
pub enum Ty {
    Int(Rc<IntDef>, i64, i64),
    Real,
    Time,
    Enum(Rc<EnumDef>, u32, u32),
    Array(Rc<ArrayTy>),
    Record(Rc<RecordTy>),
    /// `std.textio.line`
    Line,
    File,
    /// The type of a number without one.
    AnyInt,
    AnyReal,
    /// `"0101"`, which fits every array of characters.
    AnyText,
    /// `(others => '0')`, which fits every array and record.
    AnyGroup,
}

/// Bits that hold the numbers from `lo` to `hi`, and whether one is a sign.
pub fn int_bits(lo: i64, hi: i64) -> (u32, bool) {
    if lo >= 0 {
        return ((64 - hi.max(0).leading_zeros()).max(1), false);
    }
    let low = 65 - (!lo).leading_zeros();
    let high = 65 - hi.max(0).leading_zeros();
    (low.max(high), true)
}

impl EnumDef {
    pub fn bits(&self) -> u32 {
        match self.kind {
            EnumKind::Boolean | EnumKind::Bit | EnumKind::Logic => 1,
            EnumKind::Character => 8,
            EnumKind::Own => (usize::BITS - (self.literals.len() - 1).leading_zeros()).max(1),
        }
    }
}

impl Ty {
    /// The bits of a value, if its limits are known and hardware can hold it.
    pub fn width(&self) -> Option<u64> {
        Some(match self {
            Ty::Int(_, lo, hi) => int_bits(*lo, *hi).0 as u64,
            Ty::Enum(def, ..) => def.bits() as u64,
            Ty::Array(a) => a.bound?.len() as u64 * a.elem.width()?,
            Ty::Record(r) => {
                let mut sum = 0;
                for (_, ty) in &r.fields {
                    sum += ty.width()?;
                }
                sum
            }
            _ => return None,
        })
    }

    pub fn enum_kind(&self) -> Option<EnumKind> {
        match self {
            Ty::Enum(def, ..) => Some(def.kind),
            _ => None,
        }
    }

    pub fn array(&self) -> Option<&ArrayTy> {
        match self {
            Ty::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn bound(&self) -> Option<Bound> {
        self.array()?.bound
    }

    pub fn len(&self) -> Option<usize> {
        self.bound().map(Bound::len)
    }

    pub fn array_kind(&self) -> Option<ArrayKind> {
        self.array().map(|a| a.def.kind)
    }

    /// Whether the elements are single bits.
    pub fn is_bits(&self) -> bool {
        self.array().is_some_and(|a| a.elem.is_bit())
    }

    pub fn is_bit(&self) -> bool {
        matches!(
            self.enum_kind(),
            Some(EnumKind::Bit | EnumKind::Logic | EnumKind::Boolean)
        )
    }

    pub fn is_bool(&self) -> bool {
        self.enum_kind() == Some(EnumKind::Boolean)
    }

    pub fn is_logic(&self) -> bool {
        self.enum_kind() == Some(EnumKind::Logic)
    }

    pub fn is_int(&self) -> bool {
        matches!(self, Ty::Int(..) | Ty::AnyInt)
    }

    pub fn is_text(&self) -> bool {
        self.array_kind() == Some(ArrayKind::Text)
    }

    pub fn is_number(&self) -> bool {
        matches!(
            self.array_kind(),
            Some(ArrayKind::Unsigned | ArrayKind::Signed)
        )
    }

    /// Whether a value of this type is an array whose elements are characters.
    pub fn is_characters(&self) -> bool {
        match self {
            Ty::AnyText => true,
            Ty::Array(a) => match &a.elem {
                Ty::Enum(def, ..) => {
                    def.kind != EnumKind::Own
                        || def.literals.iter().any(|l| l.low.starts_with('\''))
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether both are the same type, whatever their limits.
    pub fn same(&self, other: &Ty) -> bool {
        match (self, other) {
            (Ty::Int(a, ..), Ty::Int(b, ..)) => a.id == b.id,
            (Ty::Real, Ty::Real)
            | (Ty::Time, Ty::Time)
            | (Ty::Line, Ty::Line)
            | (Ty::File, Ty::File)
            | (Ty::AnyInt, Ty::AnyInt)
            | (Ty::AnyReal, Ty::AnyReal) => true,
            (Ty::Enum(a, ..), Ty::Enum(b, ..)) => a.id == b.id,
            (Ty::Array(a), Ty::Array(b)) => a.def.id == b.def.id,
            (Ty::Record(a), Ty::Record(b)) => a.def.id == b.def.id,
            _ => false,
        }
    }

    /// Whether a value of type `self` can go where `other` is wanted.
    pub fn fits(&self, other: &Ty) -> bool {
        self.same(other)
            || match (self, other) {
                (Ty::AnyInt, Ty::Int(..)) | (Ty::Int(..), Ty::AnyInt) => true,
                (Ty::AnyReal, Ty::Real) | (Ty::Real, Ty::AnyReal) => true,
                (Ty::AnyText, other) => other.is_characters(),
                (_, Ty::AnyText) => self.is_characters(),
                (Ty::AnyGroup, Ty::Array(_) | Ty::Record(_)) => true,
                (Ty::Array(_) | Ty::Record(_), Ty::AnyGroup) => true,
                _ => false,
            }
    }

    /// Whether it says enough to give a value its type.
    pub fn is_known(&self) -> bool {
        !matches!(self, Ty::AnyInt | Ty::AnyReal | Ty::AnyText | Ty::AnyGroup)
    }

    pub fn with_bound(&self, bound: Bound) -> Ty {
        match self {
            Ty::Array(a) => Ty::Array(Rc::new(ArrayTy {
                def: a.def.clone(),
                bound: Some(bound),
                elem: a.elem.clone(),
            })),
            _ => self.clone(),
        }
    }

    pub fn with_len(&self, len: usize) -> Ty {
        let last = len as i64 - 1;
        self.with_bound(match self.array_kind() {
            Some(ArrayKind::Text) => Bound {
                left: 1,
                right: len as i64,
                down: false,
            },
            Some(ArrayKind::Own) => {
                let left = match &self.array().unwrap().def.index {
                    Ty::Int(_, lo, _) => (*lo).max(0),
                    _ => 0,
                };
                Bound {
                    left,
                    right: left + last,
                    down: false,
                }
            }
            _ => Bound {
                left: last,
                right: 0,
                down: true,
            },
        })
    }

    pub fn name(&self) -> String {
        match self {
            Ty::Int(def, ..) => def.name.to_string(),
            Ty::Real | Ty::AnyReal => "real".into(),
            Ty::Time => "time".into(),
            Ty::Enum(def, ..) => def.name.to_string(),
            Ty::Array(a) => match a.bound {
                Some(b) => format!(
                    "{}({} {} {})",
                    a.def.name,
                    b.left,
                    if b.down { "downto" } else { "to" },
                    b.right
                ),
                None => a.def.name.to_string(),
            },
            Ty::Record(r) => r.def.name.to_string(),
            Ty::Line => "line".into(),
            Ty::File => "file".into(),
            Ty::AnyInt => "integer".into(),
            Ty::AnyText => "a string".into(),
            Ty::AnyGroup => "a group".into(),
        }
    }

    /// The value that a signal starts with.
    pub fn start(&self) -> Option<Value> {
        Some(match self {
            Ty::Int(_, lo, _) => Value::Int(*lo),
            Ty::Real => Value::Real(0.0),
            Ty::Time => Value::Time(0),
            Ty::Enum(_, lo, _) => Value::Enum(*lo),
            Ty::Array(a) if self.is_text() => Value::Text(" ".repeat(a.bound?.len()).into()),
            Ty::Array(a) => Value::list(vec![a.elem.start()?; a.bound?.len()]),
            Ty::Record(r) => Value::list(
                r.fields
                    .iter()
                    .map(|(_, ty)| ty.start())
                    .collect::<Option<_>>()?,
            ),
            Ty::Line => Value::Text("".into()),
            _ => return None,
        })
    }
}

/// `UX01ZWLH-`, as `std_logic` orders them.
pub const LOGIC: &str = "UX01ZWLH-";
pub const ZERO: Value = Value::Enum(2);
pub const ONE: Value = Value::Enum(3);
pub const UNKNOWN: Value = Value::Enum(1);

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Real(f64),
    /// In femtoseconds
    Time(i64),
    /// The place of a literal in its type.
    Enum(u32),
    /// An array from its left, or the fields of a record.
    List(Rc<Vec<Value>>),
    Text(Rc<str>),
}

impl Value {
    pub fn list(values: Vec<Value>) -> Value {
        Value::List(Rc::new(values))
    }

    pub fn bool(value: bool) -> Value {
        Value::Enum(value as u32)
    }

    pub fn is_true(&self) -> bool {
        *self == Value::Enum(1)
    }

    pub fn items(&self) -> &[Value] {
        match self {
            Value::List(list) => list,
            _ => &[],
        }
    }

    pub fn int(&self) -> i64 {
        match self {
            Value::Int(n) | Value::Time(n) => *n,
            Value::Enum(n) => *n as i64,
            Value::Real(x) => *x as i64,
            _ => 0,
        }
    }

    pub fn real(&self) -> f64 {
        match self {
            Value::Real(x) => *x,
            other => other.int() as f64,
        }
    }

    /// The value as `0`, `1`, `x` and `z`, highest bit first.
    pub fn bits(&self, ty: &Ty, out: &mut String) {
        let number = |value: i64, width: u32, out: &mut String| {
            for bit in (0..width).rev() {
                out.push(if value >> bit.min(63) & 1 == 1 {
                    '1'
                } else {
                    '0'
                });
            }
        };
        match (self, ty) {
            (Value::Enum(n), Ty::Enum(def, ..)) => match def.kind {
                EnumKind::Logic => out.push(match n {
                    2 | 6 => '0',
                    3 | 7 => '1',
                    4 => 'z',
                    _ => 'x',
                }),
                _ => number(*n as i64, def.bits(), out),
            },
            (Value::Int(n), Ty::Int(_, lo, hi)) => number(*n, int_bits(*lo, *hi).0, out),
            (Value::List(list), Ty::Array(a)) => {
                for value in list.iter() {
                    value.bits(&a.elem, out);
                }
            }
            (Value::List(list), Ty::Record(r)) => {
                for (value, (_, ty)) in list.iter().zip(&r.fields) {
                    value.bits(ty, out);
                }
            }
            (Value::Text(text), _) => {
                for c in text.chars() {
                    number(c as i64, 8, out);
                }
            }
            _ => (),
        }
    }
}

/// `value` as a number, from the bits of `unsigned` or `signed`.
pub fn number(value: &Value, signed: bool) -> Option<i128> {
    let items = value.items();
    if items.len() > 126 {
        return None;
    }
    let mut out = 0i128;
    for (n, item) in items.iter().enumerate() {
        let bit = match item {
            Value::Enum(2 | 6) => 0,
            Value::Enum(3 | 7) => 1,
            _ => return None,
        };
        out = out << 1 | bit;
        if n == 0 && signed {
            out = -out;
        }
    }
    Some(out)
}

/// The bits of a number, as `std_logic`.
pub fn from_number(value: i128, len: usize) -> Value {
    Value::list(
        (0..len)
            .rev()
            .map(|bit| match value >> bit.min(127) & 1 {
                1 => ONE,
                _ => ZERO,
            })
            .collect(),
    )
}

/// Bits as Verilog: `4'b0101`, or `12'h0ff` if it is long.
pub fn verilog(bits: &str) -> String {
    let width = bits.len();
    let clear = bits.bytes().all(|b| matches!(b, b'0' | b'1'));
    if width <= 4 || !clear {
        let first = bits.as_bytes()[0];
        if width > 4 && bits.bytes().all(|b| b == first) {
            return format!("{{{width}{{1'b{}}}}}", first as char);
        }
        return format!("{width}'b{bits}");
    }
    let mut out = format!("{width}'h");
    let first = (width - 1) % 4 + 1;
    let mut from = 0;
    let mut to = first;
    while from < width {
        let digit = u8::from_str_radix(&bits[from..to], 2).unwrap_or(0);
        out.push(char::from_digit(digit as u32, 16).unwrap());
        from = to;
        to += 4;
    }
    out
}
