//! What VHDL text says, before anything is looked up.
use crate::Pos;
pub use crate::lex::Id;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    And,
    Or,
    Nand,
    Nor,
    Xor,
    Xnor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    MatchEq,
    MatchNe,
    MatchLt,
    MatchLe,
    MatchGt,
    MatchGe,
    Sll,
    Srl,
    Sla,
    Sra,
    Rol,
    Ror,
    Add,
    Sub,
    Concat,
    Mul,
    Div,
    Mod,
    Rem,
    Pow,
    Abs,
    Not,
    Truth,
}

impl Op {
    pub fn text(self) -> &'static str {
        match self {
            Op::And => "and",
            Op::Or => "or",
            Op::Nand => "nand",
            Op::Nor => "nor",
            Op::Xor => "xor",
            Op::Xnor => "xnor",
            Op::Eq => "=",
            Op::Ne => "/=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::MatchEq => "?=",
            Op::MatchNe => "?/=",
            Op::MatchLt => "?<",
            Op::MatchLe => "?<=",
            Op::MatchGt => "?>",
            Op::MatchGe => "?>=",
            Op::Sll => "sll",
            Op::Srl => "srl",
            Op::Sla => "sla",
            Op::Sra => "sra",
            Op::Rol => "rol",
            Op::Ror => "ror",
            Op::Add => "+",
            Op::Sub => "-",
            Op::Concat => "&",
            Op::Mul => "*",
            Op::Div => "/",
            Op::Mod => "mod",
            Op::Rem => "rem",
            Op::Pow => "**",
            Op::Abs => "abs",
            Op::Not => "not",
            Op::Truth => "??",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub pos: Pos,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Int(i128),
    Real(f64),
    /// `10 ns`
    Physical(Box<Expr>, Id),
    Str(Rc<str>),
    Bits(Rc<str>),
    Char(char),
    Name(Id),
    Select(Box<Expr>, Id),
    /// A call, an index, a slice or a type conversion.
    Call(Box<Expr>, Rc<Vec<Assoc>>),
    Attr(Box<Expr>, Id, Option<Box<Expr>>),
    Qualified(Box<Expr>, Box<Expr>),
    Aggregate(Rc<Vec<Assoc>>),
    Unary(Op, Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    /// `a to b`, or `a downto b` if set.
    Range(Box<Expr>, bool, Box<Expr>),
    /// `natural range 0 to 3`
    Subtype(Box<Subtype>),
    Open,
    Others,
}

/// `a | b => value`, or only a value.
#[derive(Clone, Debug)]
pub struct Assoc {
    pub choices: Vec<Expr>,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub struct Subtype {
    pub mark: Expr,
    pub limits: Limits,
}

#[derive(Clone, Debug)]
pub enum Limits {
    None,
    Range(Box<Expr>),
    /// The ranges of an array, then what limits its elements.
    Index(Vec<Expr>, Box<Limits>),
    Record(Vec<(Id, Limits)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Constant,
    Signal,
    Variable,
    Shared,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    In,
    Out,
    Inout,
}

/// Something with a value: a signal, constant, variable, port, generic or parameter.
#[derive(Clone, Debug)]
pub struct Object {
    pub class: Class,
    pub id: Id,
    pub mode: Mode,
    pub ty: Subtype,
    pub init: Option<Expr>,
}

#[derive(Clone, Debug)]
pub enum Definition {
    Enum(Vec<Id>),
    Range(Expr),
    Array(Vec<Expr>, Subtype),
    Record(Vec<(Id, Subtype)>),
    Access(Subtype),
    File,
    /// Declared here, defined later.
    Incomplete,
}

#[derive(Debug)]
pub struct Function {
    pub id: Id,
    pub procedure: bool,
    pub impure: bool,
    pub params: Vec<Object>,
    pub result: Option<Subtype>,
    pub body: Option<(Vec<Decl>, Vec<Stmt>)>,
}

#[derive(Debug)]
pub struct Component {
    pub id: Id,
    pub generics: Vec<Object>,
    pub ports: Vec<Object>,
}

#[derive(Clone, Debug)]
pub enum Decl {
    Type(Id, Definition),
    Subtype(Id, Subtype),
    Object(Object),
    Alias(Id, Option<Subtype>, Expr),
    Function(Rc<Function>),
    Component(Rc<Component>),
    Use(Vec<Expr>),
    /// `attribute name of a, b : signal is value`
    Attribute(Id, Vec<Id>, Expr),
}

#[derive(Clone, Debug)]
pub struct Wave {
    pub value: Expr,
    pub after: Option<Expr>,
}

/// The values of an assignment, each with the condition it needs.
#[derive(Clone, Debug)]
pub enum Source {
    When(Vec<(Vec<Wave>, Option<Expr>)>),
    Select {
        on: Expr,
        matching: bool,
        arms: Vec<(Vec<Wave>, Vec<Expr>)>,
    },
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub pos: Pos,
    pub label: Option<Id>,
    pub kind: Do,
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub choices: Vec<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub enum Do {
    Signal(Expr, Source),
    Variable(Expr, Source),
    If(Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>),
    Case {
        on: Expr,
        matching: bool,
        arms: Vec<Arm>,
    },
    For(Id, Expr, Vec<Stmt>),
    While(Option<Expr>, Vec<Stmt>),
    Exit(Option<Id>, Option<Expr>),
    Next(Option<Id>, Option<Expr>),
    Return(Option<Expr>),
    Null,
    Wait {
        on: Vec<Expr>,
        until: Option<Expr>,
        time: Option<Expr>,
    },
    Assert {
        /// Nothing for `report`.
        condition: Option<Expr>,
        message: Option<Expr>,
        severity: Option<Expr>,
    },
    Call(Expr),
}

/// The names of a process's sensitivity list.
#[derive(Clone, Debug)]
pub enum Sensitivity {
    None,
    All,
    To(Vec<Expr>),
}

#[derive(Clone, Debug)]
pub enum Part {
    Process {
        to: Sensitivity,
        decls: Vec<Decl>,
        body: Vec<Stmt>,
    },
    /// An assignment, assertion or call.
    Always(Stmt),
    Instance {
        unit: Unit,
        generics: Rc<Vec<Assoc>>,
        ports: Rc<Vec<Assoc>>,
    },
    For(Id, Expr, Block),
    If(Vec<(Option<Expr>, Block)>),
    Case(Expr, Vec<(Vec<Expr>, Block)>),
    Block(Block),
}

#[derive(Clone, Debug)]
pub enum Unit {
    Component(Expr),
    Entity(Expr),
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub decls: Vec<Decl>,
    pub parts: Vec<Concurrent>,
}

#[derive(Clone, Debug)]
pub struct Concurrent {
    pub pos: Pos,
    pub label: Option<Id>,
    pub part: Part,
}

#[derive(Debug)]
pub struct Entity {
    pub id: Id,
    pub context: Vec<Expr>,
    pub generics: Vec<Object>,
    pub ports: Vec<Object>,
    pub block: Block,
}

#[derive(Debug)]
pub struct Architecture {
    pub id: Id,
    pub of: Id,
    pub context: Vec<Expr>,
    pub block: Block,
    pub end: Pos,
}

#[derive(Debug)]
pub struct Package {
    pub id: Id,
    pub context: Vec<Expr>,
    pub decls: Vec<Decl>,
}

#[derive(Debug, Default)]
pub struct File {
    pub entities: Vec<Rc<Entity>>,
    pub architectures: Vec<Rc<Architecture>>,
    pub packages: Vec<Rc<Package>>,
    pub bodies: Vec<Rc<Package>>,
    /// `context name is ... end`
    pub contexts: Vec<(Id, Vec<Expr>)>,
}
