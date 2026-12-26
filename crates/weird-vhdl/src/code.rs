//! Values that the circuit computes, as Verilog. A piece of Verilog has
//! exactly the bits of its type and no sign, so that where it goes can't
//! change what it means.
use crate::{ast::Class, types::*};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

/// How strongly Verilog's operators bind, strongest first.
pub mod order {
    pub const ONE: u8 = 0;
    pub const UNARY: u8 = 1;
    pub const TIMES: u8 = 3;
    pub const PLUS: u8 = 4;
    pub const SHIFT: u8 = 5;
    pub const LESS: u8 = 6;
    pub const EQUAL: u8 = 7;
    pub const AND: u8 = 8;
    pub const XOR: u8 = 9;
    pub const OR: u8 = 10;
    pub const BOTH: u8 = 11;
    pub const EITHER: u8 = 12;
    pub const CHOICE: u8 = 13;
}

/// `sum of terms * factor + plus`, to see that two numbers have a fixed distance.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sum {
    pub terms: BTreeMap<String, i64>,
    pub plus: i64,
}

impl Sum {
    pub fn add(&self, other: &Sum, factor: i64) -> Option<Sum> {
        let mut out = self.clone();
        for (name, n) in &other.terms {
            let sum = out
                .terms
                .get(name)
                .copied()
                .unwrap_or(0)
                .checked_add(n.checked_mul(factor)?)?;
            match sum {
                0 => drop(out.terms.remove(name)),
                _ => drop(out.terms.insert(name.clone(), sum)),
            }
        }
        out.plus = out.plus.checked_add(other.plus.checked_mul(factor)?)?;
        Some(out)
    }

    pub fn times(&self, factor: i64) -> Option<Sum> {
        Sum::default().add(self, factor)
    }
}

#[derive(Clone, Debug)]
pub struct Code {
    pub text: String,
    pub order: u8,
    /// Set for a number that is a sum of others.
    pub sum: Option<Sum>,
    /// A counter of a `for` loop is in it, which has 32 bits.
    pub counter: bool,
}

impl Code {
    pub fn new(text: impl Into<String>, order: u8) -> Self {
        Code {
            text: text.into(),
            order,
            sum: None,
            counter: false,
        }
    }

    pub fn one(text: impl Into<String>) -> Self {
        Code::new(text, order::ONE)
    }

    /// In parentheses if an operator of `order` would take it apart.
    pub fn within(&self, order: u8) -> String {
        if self.order > order {
            format!("({})", self.text)
        } else {
            self.text.clone()
        }
    }

    pub fn is_name(&self) -> bool {
        self.text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
            && self
                .text
                .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
    }
}

/// Something that takes values: a signal or a variable.
#[derive(Debug)]
pub struct Obj {
    pub id: usize,
    pub name: String,
    pub ty: Ty,
    pub class: Class,
    /// Its name in the VHDL, for messages.
    pub shown: Rc<str>,
    pub pos: crate::Pos,
}

/// The first index of what a name means, in the numbers of its declaration.
#[derive(Clone, Debug)]
pub struct View {
    pub left: Ex,
    pub down: bool,
}

/// A signal, a variable or a part of one.
#[derive(Clone, Debug)]
pub struct Ref {
    pub obj: Rc<Obj>,
    /// The fields of records on the way, such as `_data_valid`.
    pub fields: String,
    /// The elements chosen on the way.
    pub index: Vec<Ex>,
    /// The type that an array has where it is declared, and the first element.
    pub view: Option<View>,
    /// The last index chooses a bit.
    pub bit: bool,
    /// How many arrays hold what the name means so far.
    pub dims: usize,
}

/// A piece of a text: its own characters, or a value with its `$display` format.
#[derive(Clone, Debug)]
pub enum Piece {
    Text(String),
    Value(&'static str, String),
}

#[derive(Clone, Debug)]
pub enum V {
    Known(Value),
    Code(Code),
    Ref(Box<Ref>),
    /// The fields of a record, or the elements of an array from its left.
    Group(Rc<Vec<Ex>>),
    Text(Vec<Piece>),
}

/// A value with its type.
#[derive(Clone, Debug)]
pub struct Ex {
    pub ty: Ty,
    pub v: V,
}

impl Ex {
    pub fn known(ty: Ty, value: Value) -> Self {
        Ex {
            ty,
            v: V::Known(value),
        }
    }

    pub fn code(ty: Ty, code: Code) -> Self {
        Ex {
            ty,
            v: V::Code(code),
        }
    }

    pub fn value(&self) -> Option<Value> {
        match &self.v {
            V::Known(value) => Some(value.clone()),
            V::Group(list) => Some(Value::list(
                list.iter().map(Ex::value).collect::<Option<_>>()?,
            )),
            _ => None,
        }
    }

    pub fn known_int(&self) -> Option<i64> {
        match &self.v {
            V::Known(value) => Some(value.int()),
            _ => None,
        }
    }
}

/// A variable of a function that runs while Weirdo translates.
#[derive(Debug)]
pub struct Cell {
    pub ty: Ty,
    pub value: RefCell<Value>,
}

/// Words that Verilog doesn't take as names.
const TAKEN: &[&str] = &[
    "accept_on",
    "alias",
    "always",
    "always_comb",
    "always_ff",
    "always_latch",
    "and",
    "assert",
    "assign",
    "assume",
    "automatic",
    "before",
    "begin",
    "bind",
    "bins",
    "binsof",
    "bit",
    "break",
    "buf",
    "bufif0",
    "bufif1",
    "byte",
    "case",
    "casex",
    "casez",
    "cell",
    "chandle",
    "checker",
    "class",
    "clocking",
    "cmos",
    "config",
    "const",
    "constraint",
    "context",
    "continue",
    "cover",
    "covergroup",
    "coverpoint",
    "cross",
    "deassign",
    "default",
    "defparam",
    "design",
    "disable",
    "dist",
    "do",
    "edge",
    "else",
    "end",
    "endcase",
    "endchecker",
    "endclass",
    "endclocking",
    "endconfig",
    "endfunction",
    "endgenerate",
    "endgroup",
    "endinterface",
    "endmodule",
    "endpackage",
    "endprimitive",
    "endprogram",
    "endproperty",
    "endsequence",
    "endspecify",
    "endtable",
    "endtask",
    "enum",
    "event",
    "eventually",
    "expect",
    "export",
    "extends",
    "extern",
    "final",
    "first_match",
    "for",
    "force",
    "foreach",
    "forever",
    "fork",
    "forkjoin",
    "function",
    "generate",
    "genvar",
    "global",
    "highz0",
    "highz1",
    "if",
    "iff",
    "ifnone",
    "ignore_bins",
    "illegal_bins",
    "implements",
    "implies",
    "import",
    "incdir",
    "include",
    "initial",
    "inout",
    "input",
    "inside",
    "instance",
    "int",
    "integer",
    "interconnect",
    "interface",
    "intersect",
    "join",
    "join_any",
    "join_none",
    "large",
    "let",
    "liblist",
    "library",
    "local",
    "localparam",
    "logic",
    "longint",
    "macromodule",
    "matches",
    "medium",
    "modport",
    "module",
    "nand",
    "negedge",
    "nettype",
    "new",
    "nexttime",
    "nmos",
    "nor",
    "noshowcancelled",
    "not",
    "notif0",
    "notif1",
    "null",
    "or",
    "output",
    "package",
    "packed",
    "parameter",
    "pmos",
    "posedge",
    "primitive",
    "priority",
    "program",
    "property",
    "protected",
    "pull0",
    "pull1",
    "pulldown",
    "pullup",
    "pulsestyle_ondetect",
    "pulsestyle_onevent",
    "pure",
    "rand",
    "randc",
    "randcase",
    "randsequence",
    "rcmos",
    "real",
    "realtime",
    "ref",
    "reg",
    "reject_on",
    "release",
    "repeat",
    "restrict",
    "return",
    "rnmos",
    "rpmos",
    "rtran",
    "rtranif0",
    "rtranif1",
    "s_always",
    "s_eventually",
    "s_nexttime",
    "s_until",
    "s_until_with",
    "scalared",
    "sequence",
    "shortint",
    "shortreal",
    "showcancelled",
    "signed",
    "small",
    "soft",
    "solve",
    "specify",
    "specparam",
    "static",
    "string",
    "strong",
    "strong0",
    "strong1",
    "struct",
    "super",
    "supply0",
    "supply1",
    "sync_accept_on",
    "sync_reject_on",
    "table",
    "tagged",
    "task",
    "this",
    "throughout",
    "time",
    "timeprecision",
    "timeunit",
    "tran",
    "tranif0",
    "tranif1",
    "tri",
    "tri0",
    "tri1",
    "triand",
    "trior",
    "trireg",
    "type",
    "typedef",
    "union",
    "unique",
    "unique0",
    "unsigned",
    "until",
    "until_with",
    "untyped",
    "use",
    "uwire",
    "var",
    "vectored",
    "virtual",
    "void",
    "wait",
    "wait_order",
    "wand",
    "weak",
    "weak0",
    "weak1",
    "while",
    "wildcard",
    "wire",
    "with",
    "within",
    "wor",
    "xnor",
    "xor",
];

/// `name` as Verilog takes it.
pub fn plain(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.starts_with('\\') {
        out = out.trim_matches('_').to_owned();
    }
    if !out.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        out.insert(0, '_');
    }
    if TAKEN.contains(&&*out) {
        out.push('_');
    }
    out
}
