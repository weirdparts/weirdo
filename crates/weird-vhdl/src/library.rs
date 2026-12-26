//! The files of a project, and the packages that come with VHDL.
use crate::{
    Pos, Problem, Result,
    ast::{self, Architecture, Entity, Expr, Id, Package},
    elab::{Binding, Elab, Names, Scope, Std},
    types::*,
};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

/// Everything that a project's VHDL files declare.
#[derive(Default)]
pub struct Files<'a> {
    pub entities: HashMap<Rc<str>, Rc<Entity>>,
    pub architectures: HashMap<Rc<str>, Vec<Rc<Architecture>>>,
    pub packages: HashMap<Rc<str>, Rc<Package>>,
    pub bodies: HashMap<Rc<str>, Rc<Package>>,
    pub contexts: HashMap<Rc<str>, Vec<Expr>>,
    /// Reads a file with data for a memory.
    pub read: Option<&'a crate::Read<'a>>,
    /// The files that the translation needed.
    pub used: RefCell<BTreeSet<u16>>,
    /// Units that two files declare.
    pub twice: Vec<Problem>,
}

impl Files<'_> {
    pub fn add(&mut self, file: ast::File) {
        for entity in file.entities {
            self.note(
                &entity.id,
                "entity",
                self.entities.get(&entity.id.low).map(|e| e.id.pos),
            );
            self.entities.insert(entity.id.low.clone(), entity);
        }
        for body in file.architectures {
            self.architectures
                .entry(body.of.low.clone())
                .or_default()
                .push(body);
        }
        for package in file.packages {
            self.note(
                &package.id,
                "package",
                self.packages.get(&package.id.low).map(|e| e.id.pos),
            );
            self.packages.insert(package.id.low.clone(), package);
        }
        for body in file.bodies {
            self.bodies.insert(body.id.low.clone(), body);
        }
        for (id, list) in file.contexts {
            self.contexts.insert(id.low, list);
        }
    }

    fn note(&mut self, id: &Id, kind: &str, other: Option<Pos>) {
        if let Some(other) = other {
            self.twice.push(Problem::warning(
                other,
                format!(
                    "Weirdo uses the other {kind} `{}`, from a later file",
                    id.text
                ),
            ));
        }
    }

    pub fn using(&self, id: &Id) {
        self.used.borrow_mut().insert(id.pos.file);
    }
}

const NUMERIC: &[&str] = &[
    "to_integer",
    "to_unsigned",
    "to_signed",
    "resize",
    "shift_left",
    "shift_right",
    "rotate_left",
    "rotate_right",
    "std_match",
    "to_01",
    "find_leftmost",
    "find_rightmost",
    "is_x",
    "to_x01",
    "to_ux01",
    "to_x01z",
];
const LOGIC_1164: &[&str] = &[
    "rising_edge",
    "falling_edge",
    "to_bit",
    "to_bitvector",
    "to_stdulogic",
    "to_stdlogicvector",
    "to_stdulogicvector",
    "to_slv",
    "to_sulv",
    "to_std_logic_vector",
    "to_x01",
    "to_ux01",
    "to_x01z",
    "to_01",
    "is_x",
    "to_hstring",
    "to_ostring",
    "to_bstring",
    "to_hex_string",
];
const REAL: &[&str] = &[
    "ceil", "floor", "round", "trunc", "sqrt", "cbrt", "log2", "log10", "log", "exp", "sin", "cos",
    "tan", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "realmax", "realmin", "sign",
    "uniform",
];
const ARITH: &[&str] = &[
    "conv_integer",
    "conv_unsigned",
    "conv_signed",
    "conv_std_logic_vector",
    "ext",
    "sxt",
    "shl",
    "shr",
];
const MISC: &[&str] = &[
    "and_reduce",
    "or_reduce",
    "xor_reduce",
    "nand_reduce",
    "nor_reduce",
    "xnor_reduce",
];
const TEXT: &[&str] = &[
    "write",
    "writeline",
    "read",
    "readline",
    "hwrite",
    "hread",
    "owrite",
    "oread",
    "bwrite",
    "bread",
    "swrite",
    "endfile",
    "file_open",
    "file_close",
    "string_write",
    "binary_write",
    "binary_read",
    "hex_write",
    "hex_read",
    "justify",
    "output",
];

/// What to say about a name that nothing declares.
pub fn hint(low: &str, shown: &str) -> String {
    let package = match low {
        "std_logic" | "std_logic_vector" | "std_ulogic" | "std_ulogic_vector" => {
            Some("ieee.std_logic_1164")
        }
        "unsigned" | "signed" => Some("ieee.numeric_std"),
        "line" | "text" => Some("std.textio"),
        "stop" | "finish" => Some("std.env"),
        _ if low.starts_with("math_") || REAL.contains(&low) => Some("ieee.math_real"),
        _ if NUMERIC.contains(&low) && !LOGIC_1164.contains(&low) => Some("ieee.numeric_std"),
        _ if LOGIC_1164.contains(&low) => Some("ieee.std_logic_1164"),
        _ if ARITH.contains(&low) => Some("ieee.std_logic_arith"),
        _ if MISC.contains(&low) => Some("ieee.std_logic_misc"),
        _ if TEXT.contains(&low) => Some("std.textio"),
        _ => None,
    };
    match package {
        Some(package) => format!("`{shown}` needs `use {package}.all;` before the entity"),
        None => format!("`{shown}` isn't declared"),
    }
}

/// What to say about a package that isn't there.
pub fn missing(low: &str, shown: &str) -> String {
    match low {
        "fixed_pkg" | "fixed_float_types" | "float_pkg" | "fixed_generic_pkg"
        | "float_generic_pkg" => format!("Weirdo doesn't support ieee.{low}"),
        _ => format!("no file has the package `{shown}`"),
    }
}

fn id(text: &str) -> Id {
    Id::new(text, Pos::default())
}

fn enumeration(number: u32, name: &str, kind: EnumKind, literals: &[&str]) -> Ty {
    let last = match kind {
        EnumKind::Character => 255,
        _ => literals.len() as u32 - 1,
    };
    let literals = literals
        .iter()
        .map(|text| Id {
            low: (*text).into(),
            text: (*text).into(),
            pos: Pos::default(),
        })
        .collect();
    let def = Rc::new(EnumDef {
        id: number,
        name: name.into(),
        kind,
        literals,
    });
    Ty::Enum(def, 0, last)
}

fn array(number: u32, name: &str, kind: ArrayKind, index: &Ty, elem: &Ty) -> Ty {
    Ty::Array(Rc::new(ArrayTy {
        def: Rc::new(ArrayDef {
            id: number,
            name: name.into(),
            kind,
            index: index.clone(),
        }),
        bound: None,
        elem: elem.clone(),
    }))
}

/// The package `standard`, which every file sees.
pub fn standard() -> (Std, Scope) {
    let integer = Rc::new(IntDef {
        id: 0,
        name: "integer".into(),
        range: None,
    });
    let named = |name: &str, lo: i64| {
        Ty::Int(
            Rc::new(IntDef {
                id: 0,
                name: name.into(),
                range: None,
            }),
            lo,
            i32::MAX as i64,
        )
    };
    let natural = named("natural", 0);
    let positive = named("positive", 1);
    let logic = [
        "'U'", "'X'", "'0'", "'1'", "'Z'", "'W'", "'L'", "'H'", "'-'",
    ];
    let bit = enumeration(2, "bit", EnumKind::Bit, &["'0'", "'1'"]);
    let character = enumeration(4, "character", EnumKind::Character, &[]);
    let logic = enumeration(3, "std_logic", EnumKind::Logic, &logic);
    let std = Std {
        boolean: enumeration(1, "boolean", EnumKind::Boolean, &["false", "true"]),
        severity: enumeration(
            5,
            "severity_level",
            EnumKind::Own,
            &["note", "warning", "error", "failure"],
        ),
        integer: Ty::Int(integer, i32::MIN as i64, i32::MAX as i64),
        string: array(6, "string", ArrayKind::Text, &positive, &character),
        bits: array(7, "bit_vector", ArrayKind::Bits, &natural, &bit),
        vector: array(8, "std_logic_vector", ArrayKind::Logic, &natural, &logic),
        unsigned: array(9, "unsigned", ArrayKind::Unsigned, &natural, &logic),
        signed: array(10, "signed", ArrayKind::Signed, &natural, &logic),
        natural,
        positive,
        bit,
        logic,
        character,
    };
    let root: Scope = Rc::new(Names::default());
    for (name, ty) in [
        ("boolean", &std.boolean),
        ("bit", &std.bit),
        ("character", &std.character),
        ("severity_level", &std.severity),
        ("integer", &std.integer),
        ("natural", &std.natural),
        ("positive", &std.positive),
        ("string", &std.string),
        ("bit_vector", &std.bits),
        ("real", &Ty::Real),
        ("time", &Ty::Time),
        ("delay_length", &Ty::Time),
    ] {
        root.set(name, Binding::Type(ty.clone()));
        if let Ty::Enum(def, ..) = ty {
            for (n, literal) in def.literals.iter().enumerate() {
                root.add(&literal.low, Binding::Literal(ty.clone(), n as u32));
            }
        }
    }
    for name in ["now", "to_string", "maximum", "minimum", "justify"] {
        root.add(name, Binding::Builtin(name));
    }
    for (name, code) in [
        ("nul", 0),
        ("lf", 10),
        ("cr", 13),
        ("ht", 9),
        ("esc", 27),
        ("del", 127),
    ] {
        root.add(name, Binding::Literal(std.character.clone(), code));
    }
    (std, root)
}

/// A package of the libraries `ieee` and `std`.
pub fn package(e: &mut Elab, name: &str) -> Option<Scope> {
    let scope: Scope = Rc::new(Names::default());
    let functions = |list: &[&'static str]| {
        for name in list {
            scope.add(name, Binding::Builtin(name));
        }
    };
    let types = |list: &[(&str, &Ty)]| {
        for (name, ty) in list {
            scope.set(name, Binding::Type((*ty).clone()));
        }
    };
    let std = &e.std;
    match name {
        "std_logic_1164" => {
            types(&[
                ("std_logic", &std.logic),
                ("std_ulogic", &std.logic),
                ("x01", &std.logic),
                ("ux01", &std.logic),
                ("x01z", &std.logic),
                ("std_logic_vector", &std.vector),
                ("std_ulogic_vector", &std.vector),
            ]);
            functions(LOGIC_1164);
        }
        "numeric_std" | "numeric_bit" => {
            types(&[
                ("unsigned", &std.unsigned),
                ("signed", &std.signed),
                ("u_unsigned", &std.unsigned),
                ("u_signed", &std.signed),
                ("unresolved_unsigned", &std.unsigned),
                ("unresolved_signed", &std.signed),
            ]);
            functions(NUMERIC);
        }
        "numeric_std_unsigned" | "std_logic_unsigned" => {
            functions(NUMERIC);
            functions(ARITH);
            scope.add("to_stdlogicvector", Binding::Builtin("to_stdlogicvector"));
            scope.add(" arithmetic", Binding::Builtin("unsigned"));
        }
        "numeric_std_signed" | "std_logic_signed" => {
            functions(NUMERIC);
            functions(ARITH);
            scope.add("to_stdlogicvector", Binding::Builtin("to_stdlogicvector"));
            scope.add(" arithmetic", Binding::Builtin("signed"));
        }
        "std_logic_arith" => {
            types(&[("unsigned", &std.unsigned), ("signed", &std.signed)]);
            functions(ARITH);
        }
        "std_logic_misc" => functions(MISC),
        "math_real" => {
            functions(REAL);
            use std::f64::consts::*;
            for (name, value) in [
                ("math_pi", PI),
                ("math_2_pi", 2.0 * PI),
                ("math_1_over_pi", FRAC_1_PI),
                ("math_pi_over_2", FRAC_PI_2),
                ("math_pi_over_3", FRAC_PI_3),
                ("math_pi_over_4", FRAC_PI_4),
                ("math_e", E),
                ("math_1_over_e", 1.0 / E),
                ("math_log_of_2", LN_2),
                ("math_log_of_10", LN_10),
                ("math_sqrt_2", SQRT_2),
                ("math_1_over_sqrt_2", FRAC_1_SQRT_2),
                ("math_deg_to_rad", PI / 180.0),
                ("math_rad_to_deg", 180.0 / PI),
            ] {
                scope.set(
                    name,
                    Binding::Value(crate::code::Ex::known(Ty::Real, Value::Real(value))),
                );
            }
        }
        "textio" | "std_logic_textio" => {
            types(&[("line", &Ty::Line), ("text", &Ty::File)]);
            let side = enumeration(20, "side", EnumKind::Own, &["right", "left"]);
            let kind = enumeration(
                21,
                "file_open_kind",
                EnumKind::Own,
                &["read_mode", "write_mode", "append_mode"],
            );
            let status = enumeration(
                22,
                "file_open_status",
                EnumKind::Own,
                &["open_ok", "status_error", "name_error", "mode_error"],
            );
            for (name, ty) in [
                ("side", side),
                ("file_open_kind", kind),
                ("file_open_status", status),
            ] {
                if let Ty::Enum(def, ..) = &ty {
                    for (n, literal) in def.literals.iter().enumerate() {
                        scope.add(&literal.low, Binding::Literal(ty.clone(), n as u32));
                    }
                }
                scope.set(name, Binding::Type(ty));
            }
            functions(TEXT);
        }
        "env" => functions(&["stop", "finish"]),
        "standard" => return Some(e.root.clone()),
        _ => return None,
    }
    let _ = id;
    Some(scope)
}

/// The project's entities, with their files.
pub fn entity(
    e: &Elab,
    name: &str,
    which: Option<&Id>,
) -> Result<Option<(Rc<Entity>, Rc<Architecture>)>> {
    let Some(entity) = e.files.entities.get(name) else {
        return Ok(None);
    };
    let list = e.files.architectures.get(name);
    let found = match which {
        Some(id) => match list
            .into_iter()
            .flatten()
            .rfind(|body| body.id.low == id.low)
        {
            Some(body) => Some(body),
            None => {
                return crate::elab::fail(
                    id.pos,
                    format!("`{}` has no architecture `{}`", entity.id.text, id.text),
                );
            }
        },
        None => list.and_then(|list| list.last()),
    };
    match found {
        Some(body) => {
            e.files.using(&entity.id);
            e.files.using(&body.id);
            Ok(Some((entity.clone(), body.clone())))
        }
        None => crate::elab::fail(
            entity.id.pos,
            format!("the entity `{}` has no architecture", entity.id.text),
        ),
    }
}
