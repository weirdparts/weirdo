//! Compiles a small Rust subset to CH32X035 PIOC (RISC8B) programs.
//!
//! This is the engine behind `#[pioc::program]`; `weirdo pioc asm file.rs`
//! uses it too. The input is the items of one module: `static` variables,
//! which live in the 32 shared data registers, `const` items and functions,
//! one of them `fn main`. The output is WASM53B assembly, assembled with
//! [`weird_pioc::asm`].
//!
//! The language, its built-ins and their costs are documented in this
//! crate's README and the [PIOC Rust reference](https://docs.weirdware.net/chips/ch32x035/pioc-language/).
use proc_macro2::Span;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use syn::{Expr, Item, spanned::Spanned};
use weird_pioc::asm::Assembly;

mod delay;
mod find;
mod generate;
pub use find::{Found, Source, programs};

/// Compiler options, from the attribute's arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// System clock in Hz, for `delay_us`/`delay_ns`/`delay_ms`. weird-hal runs
    /// the CH32X035 at 48 MHz.
    pub clock_hz: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            clock_hz: 48_000_000,
        }
    }
}

/// Type of a value in a PIOC program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    /// One register.
    U8,
    /// One register holding 0 or 1.
    Bool,
    /// Two registers, low byte first.
    U16,
    /// `[u8; N]` in consecutive registers.
    Array(u8),
    /// `u32`, for constants only.
    U32,
    /// No value.
    Unit,
    /// Never returns.
    Never,
}

impl Ty {
    /// Registers used.
    pub fn bytes(self) -> u8 {
        match self {
            Ty::U8 | Ty::Bool => 1,
            Ty::U16 => 2,
            Ty::Array(n) => n,
            Ty::U32 => 4,
            Ty::Unit | Ty::Never => 0,
        }
    }
    /// Rust spelling.
    pub fn name(self) -> String {
        match self {
            Ty::U8 => "u8".into(),
            Ty::Bool => "bool".into(),
            Ty::U16 => "u16".into(),
            Ty::Array(n) => format!("[u8; {n}]"),
            Ty::U32 => "u32".into(),
            Ty::Unit => "()".into(),
            Ty::Never => "!".into(),
        }
    }
    pub(crate) fn max(self) -> i64 {
        match self {
            Ty::Bool => 1,
            Ty::U8 | Ty::Array(_) => 0xff,
            Ty::U16 => 0xffff,
            Ty::U32 => 0xffff_ffff,
            Ty::Unit | Ty::Never => 0,
        }
    }
}

/// A `static` of the program, as the host sees it.
#[derive(Clone)]
pub struct SharedVar {
    /// Rust name.
    pub name: String,
    /// Type.
    pub ty: Ty,
    /// First data register (0..=31).
    pub index: u8,
    /// Declared `static mut`.
    pub mutable: bool,
    /// The original item, for attributes and visibility.
    pub item: syn::ItemStatic,
}

/// A compiled program.
#[derive(Clone)]
pub struct Compiled {
    /// Generated WASM53B source.
    pub asm: String,
    /// The assembled program.
    pub assembly: Assembly,
    /// Statics and their registers.
    pub vars: Vec<SharedVar>,
    /// `const` items, for the host side.
    pub consts: Vec<syn::ItemConst>,
    /// Deepest call nesting from `main` (the PIOC stack holds 6).
    pub stack_depth: usize,
    /// Data registers used by statics and the deepest frame chain.
    pub registers_used: usize,
    /// The function that each program word belongs to, and its line in the source.
    pub places: Vec<Option<(String, usize)>>,
    /// System clock the program's delays assume, in Hz.
    pub clock_hz: u32,
}

/// Parse `#[program(...)]` arguments: `clock_hz = N` and `crate = path`.
pub fn parse_args(args: proc_macro2::TokenStream) -> syn::Result<(Options, Option<syn::Path>)> {
    let mut options = Options::default();
    let mut path = None;
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("clock_hz") {
            let lit: syn::LitInt = meta.value()?.parse()?;
            options.clock_hz = lit.base10_parse()?;
            if options.clock_hz < 5_000_000 {
                return Err(meta.error("clock_hz below 5 MHz is not supported"));
            }
            Ok(())
        } else if meta.path.is_ident("crate") {
            path = Some(meta.value()?.parse()?);
            Ok(())
        } else {
            Err(meta.error("expected `clock_hz = ...` or `crate = ...`"))
        }
    });
    syn::parse::Parser::parse2(parser, args)?;
    Ok((options, path))
}

/// Compile the items of a program module.
pub fn compile(items: &[Item], options: &Options) -> syn::Result<Compiled> {
    let mut cx = Ctx::new(options.clone());
    cx.collect(items)?;
    cx.build()
}

/// Compile a source file: either the items of a program, or a file holding
/// one `#[program]` module (whose `clock_hz` argument is honoured).
/// Errors are rendered with `name:line:column`.
pub fn compile_source(name: &str, source: &str) -> Result<Compiled, String> {
    let render = |e| rendered(name, source, e);
    let file = syn::parse_file(source).map_err(render)?;
    let mut options = Options::default();
    let mut items = &file.items;
    let modules: Vec<_> = file
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Mod(m) if m.content.is_some() => Some(m),
            _ => None,
        })
        .collect();
    if let [m] = modules[..]
        && let Some(attr) = m.attrs.iter().find(|a| {
            a.path()
                .segments
                .last()
                .is_some_and(|s| s.ident == "program")
        })
    {
        if let syn::Meta::List(list) = &attr.meta {
            options = parse_args(list.tokens.clone()).map_err(render)?.0;
        }
        items = &m.content.as_ref().unwrap().1;
    }
    compile(items, &options).map_err(render)
}

/// Errors with `name:line:column` and the line that they are about.
fn rendered(name: &str, source: &str, e: syn::Error) -> String {
    e.into_iter()
        .map(|e| {
            let start = e.span().start();
            let line = source
                .lines()
                .nth(start.line.saturating_sub(1))
                .unwrap_or("");
            format!(
                "{name}:{}:{}: {e}\n  | {line}\n  | {}^",
                start.line,
                start.column + 1,
                " ".repeat(start.column)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------

pub(crate) type R<T> = syn::Result<T>;

pub(crate) fn err<T>(at: impl Spanned, message: impl std::fmt::Display) -> R<T> {
    Err(syn::Error::new(at.span(), message))
}

/// Where a named register lives.
#[derive(Clone, Debug)]
enum SymLoc {
    /// Absolute SFR address.
    Abs(u8),
    /// Offset in a function's frame.
    Frame(String, u8),
}

/// Assembly symbols, unique case-insensitively.
#[derive(Default)]
pub(crate) struct Symbols {
    used: HashSet<String>,
    defs: Vec<(String, SymLoc)>,
}

const RESERVED: &[&str] = &[
    "ORG", "DW", "DB", "END", "EQU", "INCLUDE", "A", "F", "NOP", "CLRA", "SLEEP", "WAITB", "MOV",
    "MOVA", "INC", "DEC", "AND", "IOR", "XOR", "ADD", "SUB", "RCL", "RCR", "SWAP", "JMP", "CALL",
    "RET", "BS", "BC", "BTSS", "BTSC", "JZ", "JNZ", "JC", "JNC", "CMPZ", "MOVL", "RETL",
];

impl Symbols {
    /// A fresh symbol based on `base`.
    pub(crate) fn fresh(&mut self, base: &str) -> String {
        let clean: String = base
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let clean = if clean.starts_with(|c: char| c.is_ascii_digit()) {
            format!("_{clean}")
        } else {
            clean
        };
        // WASM53B symbols have at most 20 characters.
        let mut name: String = clean.chars().take(20).collect();
        let mut n = 2;
        loop {
            let upper = name.to_ascii_uppercase();
            if !self.used.contains(&upper)
                && weird_pioc::sfr::symbol(&name).is_none()
                && !RESERVED.contains(&upper.as_str())
            {
                self.used.insert(upper);
                return name;
            }
            let suffix = format!("_{n}");
            name = clean.chars().take(20 - suffix.len()).collect::<String>() + &suffix;
            n += 1;
        }
    }
    fn define(&mut self, base: &str, loc: SymLoc) -> String {
        let name = self.fresh(base);
        self.defs.push((name.clone(), loc));
        name
    }
    pub(crate) fn frame(&mut self, function: &str, base: &str, offset: u8) -> String {
        self.define(base, SymLoc::Frame(function.into(), offset))
    }
}

pub(crate) struct Static {
    pub(crate) ty: Ty,
    pub(crate) symbol: String,
    address: u8,
    pub(crate) mutable: bool,
    init: Vec<u8>,
}

pub(crate) struct Func {
    pub(crate) item: syn::ItemFn,
    pub(crate) inline: bool,
    pub(crate) params: Vec<(String, Ty, Span)>,
    /// Parameters declared `mut`.
    pub(crate) mut_params: Vec<bool>,
    pub(crate) ret: Ty,
}

/// One line of generated assembly.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Line {
    Label(String),
    /// An instruction.
    Op(String),
    /// A conditional jump: `JZ`, `JNZ`, `JC` or `JNC`.
    Jcc(&'static str, String),
    /// An unconditional jump the peephole pass may drop.
    Jmp(String),
    /// Verbatim, from `asm!` or exact-timing code.
    Raw(String),
    Comment(String),
}

pub(crate) struct Ctx {
    pub(crate) options: Options,
    pub(crate) consts: HashMap<String, (Ty, i64)>,
    pub(crate) statics: HashMap<String, Static>,
    pub(crate) fns: HashMap<String, Func>,
    pub(crate) symbols: Symbols,
    /// Entry label of each called function.
    pub(crate) fn_labels: HashMap<String, String>,
    /// Parameter symbols and the u16 return pair of each function.
    pub(crate) abi: HashMap<String, (Vec<String>, Option<String>)>,
    static_order: Vec<String>,
    vars: Vec<SharedVar>,
    const_items: Vec<syn::ItemConst>,
}

impl Ctx {
    fn new(options: Options) -> Self {
        Self {
            options,
            consts: HashMap::new(),
            statics: HashMap::new(),
            fns: HashMap::new(),
            symbols: Symbols::default(),
            fn_labels: HashMap::new(),
            abi: HashMap::new(),
            static_order: Vec::new(),
            vars: Vec::new(),
            const_items: Vec::new(),
        }
    }

    fn collect(&mut self, items: &[Item]) -> R<()> {
        let mut used = [false; 32];
        let mut pending = Vec::new();
        // Constants first, in order, so statics and functions can use them.
        for item in items {
            match item {
                Item::Const(c) => {
                    let name = c.ident.to_string();
                    let ty = parse_ty(&c.ty)?;
                    if matches!(ty, Ty::Array(_) | Ty::Unit | Ty::Never) {
                        return err(&c.ty, "constants are u8, u16, u32 or bool");
                    }
                    let value = self.const_value(&c.expr, ty)?;
                    if self.consts.insert(name, (ty, value)).is_some() {
                        return err(&c.ident, "duplicate constant");
                    }
                    self.const_items.push(c.clone());
                }
                Item::Static(_) | Item::Fn(_) => {}
                Item::Use(u) => {
                    return err(
                        u,
                        "a PIOC program cannot see items outside its module; define constants inside it",
                    );
                }
                other => {
                    return err(
                        other,
                        "a PIOC program holds only `static`, `const` and `fn` items",
                    );
                }
            }
        }
        for item in items {
            match item {
                Item::Static(s) => {
                    let name = s.ident.to_string();
                    let ty = parse_ty(&s.ty)?;
                    if matches!(ty, Ty::U32 | Ty::Unit | Ty::Never) {
                        return err(&s.ty, "statics are u8, u16, bool or [u8; N]");
                    }
                    let mut reg = None;
                    for attr in &s.attrs {
                        if attr.path().is_ident("reg") {
                            let lit: syn::LitInt = attr.parse_args()?;
                            let n: u8 = lit.base10_parse()?;
                            if usize::from(n) + usize::from(ty.bytes()) > 32 {
                                return err(lit, "data registers are 0..=31");
                            }
                            reg = Some(n);
                        }
                    }
                    let init = self.static_init(&s.expr, ty)?;
                    let mutable = matches!(s.mutability, syn::StaticMutability::Mut(_));
                    if let Some(n) = reg {
                        for i in n..n + ty.bytes() {
                            if std::mem::replace(&mut used[usize::from(i)], true) {
                                return err(s, format!("data register {i} is already used"));
                            }
                        }
                    }
                    pending.push((name, ty, reg, init, mutable, s.clone()));
                }
                Item::Fn(f) => self.function(f)?,
                _ => {}
            }
        }
        for (name, ty, reg, init, mutable, item) in pending {
            let index = match reg {
                Some(n) => n,
                None => {
                    let n = usize::from(ty.bytes());
                    let Some(i) = (0..=32 - n.min(32)).find(|&i| used[i..i + n].iter().all(|u| !u))
                    else {
                        return err(&item, "out of data registers for statics (32 bytes)");
                    };
                    used[i..i + n].iter_mut().for_each(|u| *u = true);
                    i as u8
                }
            };
            let address = weird_pioc::sfr::DATA_REG0 + index;
            let symbol = self.symbols.define(&name, SymLoc::Abs(address));
            if self.statics.contains_key(&name) || self.consts.contains_key(&name) {
                return err(&item.ident, "duplicate name");
            }
            self.statics.insert(
                name.clone(),
                Static {
                    ty,
                    symbol,
                    address,
                    mutable,
                    init,
                },
            );
            self.static_order.push(name.clone());
            self.vars.push(SharedVar {
                name,
                ty,
                index,
                mutable,
                item,
            });
        }
        if !self.fns.contains_key("main") {
            return Err(syn::Error::new(
                Span::call_site(),
                "a PIOC program needs `fn main()`",
            ));
        }
        Ok(())
    }

    fn function(&mut self, f: &syn::ItemFn) -> R<()> {
        let name = f.sig.ident.to_string();
        if let Some(c) = &f.sig.constness {
            return err(c, "`const fn` is not supported");
        }
        if let Some(a) = &f.sig.asyncness {
            return err(a, "`async fn` is not supported");
        }
        if !f.sig.generics.params.is_empty() {
            return err(&f.sig.generics, "generic functions are not supported");
        }
        let inline = f.attrs.iter().any(|a| a.path().is_ident("inline"));
        let mut params = Vec::new();
        let mut mut_params = Vec::new();
        for input in &f.sig.inputs {
            let syn::FnArg::Typed(t) = input else {
                return err(input, "methods are not supported");
            };
            let syn::Pat::Ident(p) = &*t.pat else {
                return err(&t.pat, "parameters are plain names");
            };
            let ty = parse_ty(&t.ty)?;
            if !matches!(ty, Ty::U8 | Ty::Bool | Ty::U16) {
                return err(&t.ty, "parameters are u8, u16 or bool");
            }
            params.push((p.ident.to_string(), ty, p.ident.span()));
            mut_params.push(p.mutability.is_some());
        }
        let ret = match &f.sig.output {
            syn::ReturnType::Default => Ty::Unit,
            syn::ReturnType::Type(_, t) => parse_ty(t)?,
        };
        if matches!(ret, Ty::Array(_) | Ty::U32) {
            return err(&f.sig.output, "functions return u8, u16, bool, () or !");
        }
        if name == "main" && (!params.is_empty() || !matches!(ret, Ty::Unit | Ty::Never)) {
            return err(&f.sig, "`main` takes no parameters and returns `()` or `!`");
        }
        if self.fns.contains_key(&name) {
            return err(&f.sig.ident, "duplicate function");
        }
        self.fns.insert(
            name,
            Func {
                item: f.clone(),
                inline: inline && f.sig.ident != "main",
                params,
                mut_params,
                ret,
            },
        );
        Ok(())
    }

    pub(crate) fn static_init(&self, e: &Expr, ty: Ty) -> R<Vec<u8>> {
        match (ty, e) {
            (Ty::Array(n), Expr::Repeat(r)) => {
                let len = self.const_value(&r.len, Ty::U16)?;
                if len != i64::from(n) {
                    return err(&r.len, format!("expected {n} elements"));
                }
                let v = self.const_value(&r.expr, Ty::U8)? as u8;
                Ok(vec![v; usize::from(n)])
            }
            (Ty::Array(n), Expr::Array(a)) => {
                if a.elems.len() != usize::from(n) {
                    return err(a, format!("expected {n} elements"));
                }
                a.elems
                    .iter()
                    .map(|e| Ok(self.const_value(e, Ty::U8)? as u8))
                    .collect()
            }
            (Ty::Array(_), e) => err(e, "initialize arrays with `[v; N]` or `[a, b, ...]`"),
            (ty, e) => {
                let v = self.const_value(e, ty)?;
                Ok((0..ty.bytes()).map(|i| (v >> (8 * i)) as u8).collect())
            }
        }
    }

    /// A constant expression of type `ty`, range-checked.
    pub(crate) fn const_value(&self, e: &Expr, ty: Ty) -> R<i64> {
        let bits = match ty {
            Ty::U32 => 32,
            Ty::U16 => 16,
            _ => 8,
        };
        let Some(v) = self.const_eval(e, bits)? else {
            return err(e, "expected a constant expression");
        };
        if v < 0 || v > ty.max() {
            return err(e, format!("{v} does not fit in {}", ty.name()));
        }
        Ok(v)
    }

    /// Evaluate a constant expression; `None` if it is not constant. `bits`
    /// is the width `!` inverts within.
    pub(crate) fn const_eval(&self, e: &Expr, bits: u32) -> R<Option<i64>> {
        use syn::BinOp::*;
        let mask = if bits >= 63 {
            i64::MAX
        } else {
            (1i64 << bits) - 1
        };
        Ok(match e {
            Expr::Lit(l) => match &l.lit {
                syn::Lit::Int(i) => Some(i.base10_parse::<i64>()?),
                syn::Lit::Bool(b) => Some(i64::from(b.value)),
                syn::Lit::Byte(b) => Some(i64::from(b.value())),
                syn::Lit::Char(c) if c.value().is_ascii() => Some(c.value() as i64),
                _ => return err(l, "unsupported literal"),
            },
            Expr::Paren(p) => self.const_eval(&p.expr, bits)?,
            Expr::Group(g) => self.const_eval(&g.expr, bits)?,
            Expr::Path(p) => self.const_path(&p.path),
            Expr::Unary(u) => {
                let Some(v) = self.const_eval(&u.expr, bits)? else {
                    return Ok(None);
                };
                match u.op {
                    syn::UnOp::Not(_) if self.is_bool_const(&u.expr) => Some(v ^ 1),
                    syn::UnOp::Not(_) => Some(!v & mask),
                    syn::UnOp::Neg(_) => Some(-v),
                    _ => return err(u, "unsupported operator"),
                }
            }
            Expr::Cast(c) => {
                let ty = parse_ty(&c.ty)?;
                self.const_eval(&c.expr, 32)?.map(|v| v & ty.max())
            }
            Expr::Binary(b) => {
                let (Some(l), Some(r)) = (
                    self.const_eval(&b.left, bits)?,
                    self.const_eval(&b.right, bits)?,
                ) else {
                    return Ok(None);
                };
                Some(match b.op {
                    Add(_) => l + r,
                    Sub(_) => l - r,
                    Mul(_) => l * r,
                    Div(_) | Rem(_) if r == 0 => return err(b, "division by zero"),
                    Div(_) => l / r,
                    Rem(_) => l % r,
                    BitAnd(_) => l & r,
                    BitOr(_) => l | r,
                    BitXor(_) => l ^ r,
                    Shl(_) if (0..63).contains(&r) => l << r,
                    Shr(_) if (0..63).contains(&r) => l >> r,
                    Eq(_) => i64::from(l == r),
                    Ne(_) => i64::from(l != r),
                    Lt(_) => i64::from(l < r),
                    Le(_) => i64::from(l <= r),
                    Gt(_) => i64::from(l > r),
                    Ge(_) => i64::from(l >= r),
                    And(_) => i64::from(l != 0 && r != 0),
                    Or(_) => i64::from(l != 0 || r != 0),
                    _ => return Ok(None),
                })
            }
            _ => None,
        })
    }

    pub(crate) fn is_bool_const(&self, e: &Expr) -> bool {
        match e {
            Expr::Lit(l) => matches!(l.lit, syn::Lit::Bool(_)),
            Expr::Paren(p) => self.is_bool_const(&p.expr),
            Expr::Path(p) => p
                .path
                .get_ident()
                .and_then(|i| self.consts.get(&i.to_string()))
                .is_some_and(|c| c.0 == Ty::Bool),
            Expr::Binary(b) => matches!(
                b.op,
                syn::BinOp::Eq(_)
                    | syn::BinOp::Ne(_)
                    | syn::BinOp::Lt(_)
                    | syn::BinOp::Le(_)
                    | syn::BinOp::Gt(_)
                    | syn::BinOp::Ge(_)
                    | syn::BinOp::And(_)
                    | syn::BinOp::Or(_)
            ),
            Expr::Unary(u) => self.is_bool_const(&u.expr),
            _ => false,
        }
    }

    fn const_path(&self, path: &syn::Path) -> Option<i64> {
        let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        if let [one] = &segs[..] {
            if let Some((_, v)) = self.consts.get(one) {
                return Some(*v);
            }
            if one == "CLOCK_HZ" {
                return Some(i64::from(self.options.clock_hz));
            }
        }
        let n = segs.len();
        if n >= 2 && (segs[n - 2] == "u8" || segs[n - 2] == "u16") && segs[n - 1] == "MAX" {
            return Some(if segs[n - 2] == "u8" { 0xff } else { 0xffff });
        }
        if n >= 2 && segs[n - 1] == "MIN" {
            return Some(0);
        }
        sfr_const(&segs).map(i64::from)
    }

    fn build(mut self) -> R<Compiled> {
        self.check_recursion()?;
        // Generate main and every function it reaches.
        let mut outputs: BTreeMap<String, generate::Output> = BTreeMap::new();
        let mut queue = vec!["main".to_string()];
        let mut order = Vec::new();
        while let Some(name) = queue.pop() {
            if outputs.contains_key(&name) {
                continue;
            }
            let out = generate::function(&mut self, &name)?;
            for c in &out.calls {
                queue.push(c.clone());
            }
            order.push(name.clone());
            outputs.insert(name, out);
        }
        // Stack depth and frames: a callee's frame sits below all of its callers'.
        let depth = depth(&outputs, "main");
        if depth > weird_pioc::sim::STACK_DEPTH {
            let chain = deepest(&outputs, "main").join(" -> ");
            return Err(syn::Error::new(
                self.fns["main"].item.sig.ident.span(),
                format!(
                    "calls nest {depth} deep ({chain}); the PIOC stack holds {}. Mark helpers #[inline]",
                    weird_pioc::sim::STACK_DEPTH
                ),
            ));
        }
        let topo = topological(&outputs, "main");
        let mut base: HashMap<String, u8> = HashMap::new();
        base.insert("main".into(), 0x40);
        for f in &topo {
            let b = base[f];
            let size = outputs[f].frame;
            if u16::from(size) > u16::from(b) {
                continue;
            }
            for c in &outputs[f].calls {
                let below = b - size;
                let e = base.entry(c.clone()).or_insert(below);
                *e = (*e).min(below);
            }
        }
        let mut static_regs = [false; 64];
        for s in self.statics.values() {
            for a in s.address..s.address + s.ty.bytes() {
                static_regs[usize::from(a)] = true;
            }
        }
        let mut lowest = 0x40u8;
        for f in &topo {
            let (b, size) = (base[f], outputs[f].frame);
            let start = i32::from(b) - i32::from(size);
            let clash = start < 0x20 || (start as u8..b).any(|a| static_regs[usize::from(a)]);
            if clash {
                let statics: usize = self
                    .statics
                    .values()
                    .map(|s| usize::from(s.ty.bytes()))
                    .sum();
                let frames = 0x40 - start;
                return Err(syn::Error::new(
                    self.fns[f].item.sig.ident.span(),
                    format!(
                        "out of data registers: statics use {statics} and the locals of `{f}` and its callers need {frames}; the PIOC has 32. Use fewer locals, smaller types, or pin statics low with #[reg(n)]"
                    ),
                ));
            }
            lowest = lowest.min(start as u8);
        }
        // Emit.
        let mut asm = String::new();
        asm.push_str("; Generated by #[pioc::program] from Rust; do not edit.\n");
        asm.push_str(&format!("; Clock {} Hz.\n", self.options.clock_hz));
        for (name, loc) in &self.symbols.defs {
            let address = match loc {
                SymLoc::Abs(a) => *a,
                SymLoc::Frame(f, offset) => match (base.get(f), outputs.get(f)) {
                    (Some(b), Some(o)) => b - o.frame + offset,
                    _ => continue,
                },
            };
            asm.push_str(&format!(
                "{name:<16} EQU   SFR_DATA_REG{}\n",
                address - weird_pioc::sfr::DATA_REG0
            ));
        }
        let mut bodies = Vec::new();
        for f in &order {
            bodies.push((f, peephole(&outputs[f])));
        }
        let assemble = |far: bool| {
            let mut text = asm.clone();
            let mut places = vec![None; text.lines().count()];
            for (f, lines) in &bodies {
                for (line, row) in lines {
                    let line = render(line, far);
                    places.extend(line.lines().map(|_| Some((f.to_string(), *row))));
                    text.push_str(&line);
                }
            }
            let result = weird_pioc::asm::assemble_with("pioc", &text, &mut |name, _| {
                Err(format!("INCLUDE {name} is not available in Rust programs"))
            });
            (text, places, result)
        };
        let (mut text, mut places, mut result) = assemble(false);
        if result
            .as_ref()
            .is_err_and(|e| e.diagnostics.iter().any(|d| d.message.contains("page")))
        {
            (text, places, result) = assemble(true);
        }
        let assembly = result.map_err(|e| {
            syn::Error::new(
                Span::call_site(),
                format!("generated PIOC assembly failed to assemble:\n{e}"),
            )
        })?;
        let statics_used: usize = self
            .statics
            .values()
            .map(|s| usize::from(s.ty.bytes()))
            .sum();
        let places = assembly
            .locations
            .iter()
            .map(|at| places[at.as_ref()?.line - 1].clone())
            .collect();
        Ok(Compiled {
            asm: text,
            places,
            clock_hz: self.options.clock_hz,
            assembly,
            vars: self.vars,
            consts: self.const_items,
            stack_depth: depth,
            registers_used: statics_used + usize::from(0x40 - lowest),
        })
    }

    fn check_recursion(&self) -> R<()> {
        struct Calls<'a>(&'a HashMap<String, Func>, Vec<(String, Span)>);
        impl<'ast> syn::visit::Visit<'ast> for Calls<'_> {
            fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
                if let Expr::Path(p) = &*c.func
                    && let Some(i) = p.path.get_ident()
                    && self.0.contains_key(&i.to_string())
                {
                    self.1.push((i.to_string(), i.span()));
                }
                syn::visit::visit_expr_call(self, c);
            }
        }
        let mut graph = HashMap::new();
        for (name, f) in &self.fns {
            let mut v = Calls(&self.fns, Vec::new());
            syn::visit::Visit::visit_block(&mut v, &f.item.block);
            graph.insert(name.clone(), v.1);
        }
        fn visit(
            g: &HashMap<String, Vec<(String, Span)>>,
            n: &str,
            path: &mut Vec<String>,
            done: &mut HashSet<String>,
        ) -> R<()> {
            if done.contains(n) {
                return Ok(());
            }
            path.push(n.into());
            for (c, span) in &g[n] {
                if path.contains(c) {
                    return Err(syn::Error::new(
                        *span,
                        format!(
                            "recursion ({} -> {c}) is not possible on the PIOC: it has no data stack",
                            path.join(" -> ")
                        ),
                    ));
                }
                visit(g, c, path, done)?;
            }
            path.pop();
            done.insert(n.into());
            Ok(())
        }
        let mut done = HashSet::new();
        let mut names: Vec<_> = graph.keys().cloned().collect();
        names.sort();
        for n in names {
            visit(&graph, &n, &mut Vec::new(), &mut done)?;
        }
        Ok(())
    }
}

fn depth(outputs: &BTreeMap<String, generate::Output>, f: &str) -> usize {
    outputs[f]
        .calls
        .iter()
        .map(|c| 1 + depth(outputs, c))
        .max()
        .unwrap_or(0)
}

fn deepest(outputs: &BTreeMap<String, generate::Output>, f: &str) -> Vec<String> {
    let mut best = Vec::new();
    for c in &outputs[f].calls {
        let chain = deepest(outputs, c);
        if chain.len() > best.len() {
            best = chain;
        }
    }
    best.insert(0, f.to_string());
    best
}

fn topological(outputs: &BTreeMap<String, generate::Output>, root: &str) -> Vec<String> {
    fn post(
        outputs: &BTreeMap<String, generate::Output>,
        f: &str,
        seen: &mut BTreeSet<String>,
        out: &mut Vec<String>,
    ) {
        if !seen.insert(f.to_string()) {
            return;
        }
        for c in &outputs[f].calls {
            post(outputs, c, seen, out);
        }
        out.push(f.to_string());
    }
    let mut out = Vec::new();
    post(outputs, root, &mut BTreeSet::new(), &mut out);
    out.reverse();
    out
}

/// Drop jumps to the very next instruction.
fn peephole(generate::Output { lines, rows, .. }: &generate::Output) -> Vec<(Line, usize)> {
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        if let Line::Jmp(target) | Line::Jcc(_, target) = line {
            let next_labels = lines[i + 1..]
                .iter()
                .take_while(|l| matches!(l, Line::Label(_) | Line::Comment(_)));
            if next_labels
                .into_iter()
                .any(|l| matches!(l, Line::Label(t) if t == target))
            {
                continue;
            }
        }
        out.push((line.clone(), rows[i]));
    }
    out
}

fn render(line: &Line, far: bool) -> String {
    match line {
        Line::Label(l) => format!("{l}:\n"),
        Line::Op(op) | Line::Raw(op) => format!("                {op}\n"),
        Line::Jmp(t) => format!("                JMP   {t}\n"),
        Line::Jcc(c, t) if far => {
            let (skip, flag) = match *c {
                "JZ" => ("BTSC", "SB_FLAG_Z"),
                "JNZ" => ("BTSS", "SB_FLAG_Z"),
                "JC" => ("BTSC", "SB_FLAG_C"),
                _ => ("BTSS", "SB_FLAG_C"),
            };
            format!("                {skip}  SFR_STATUS_REG, {flag}\n                JMP   {t}\n")
        }
        Line::Jcc(c, t) => format!("                {c:<5} {t}\n"),
        Line::Comment(c) => format!("; {c}\n"),
    }
}

pub(crate) fn parse_ty(t: &syn::Type) -> R<Ty> {
    match t {
        syn::Type::Path(p) if p.qself.is_none() => {
            match p.path.get_ident().map(|i| i.to_string()).as_deref() {
                Some("u8") => Ok(Ty::U8),
                Some("u16") => Ok(Ty::U16),
                Some("u32") => Ok(Ty::U32),
                Some("bool") => Ok(Ty::Bool),
                _ => err(t, "supported types are u8, u16, bool and [u8; N]"),
            }
        }
        syn::Type::Array(a) => {
            if parse_ty(&a.elem)? != Ty::U8 {
                return err(&a.elem, "arrays hold u8");
            }
            let Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(n),
                ..
            }) = &a.len
            else {
                return err(&a.len, "array lengths are integer literals");
            };
            let n: u8 = n.base10_parse()?;
            if n == 0 || n > 32 {
                return err(&a.len, "arrays hold 1 to 32 bytes");
            }
            Ok(Ty::Array(n))
        }
        syn::Type::Tuple(t) if t.elems.is_empty() => Ok(Ty::Unit),
        syn::Type::Never(_) => Ok(Ty::Never),
        syn::Type::Paren(p) => parse_ty(&p.elem),
        _ => err(t, "supported types are u8, u16, bool and [u8; N]"),
    }
}

/// SFR and bit constants by path, mirroring `weird_pioc::sfr`.
pub(crate) fn sfr_const(segs: &[String]) -> Option<u8> {
    use weird_pioc::sfr::*;
    let pos = segs.iter().rposition(|s| s == "sfr")?;
    let rest: Vec<&str> = segs[pos + 1..].iter().map(String::as_str).collect();
    Some(match rest[..] {
        ["INDIR_PORT"] => INDIR_PORT,
        ["INDIR_PORT2"] => INDIR_PORT2,
        ["PRG_COUNT"] => PRG_COUNT,
        ["STATUS_REG"] => STATUS_REG,
        ["INDIR_ADDR"] => INDIR_ADDR,
        ["TMR0_COUNT"] => TMR0_COUNT,
        ["TIMER_CTRL"] => TIMER_CTRL,
        ["TMR0_INIT"] => TMR0_INIT,
        ["BIT_CYCLE"] => BIT_CYCLE,
        ["INDIR_ADDR2"] => INDIR_ADDR2,
        ["PORT_DIR"] => PORT_DIR,
        ["PORT_IO"] => PORT_IO,
        ["BIT_CONFIG"] => BIT_CONFIG,
        ["SYS_CFG"] => SYS_CFG,
        ["CTRL_RD"] => CTRL_RD,
        ["CTRL_WR"] => CTRL_WR,
        ["DATA_EXCH"] => DATA_EXCH,
        ["DATA_REG0"] => DATA_REG0,
        ["status", "EN_TOUT_RST"] => status::EN_TOUT_RST,
        ["status", "STACK_USED"] => status::STACK_USED,
        ["status", "GP_BIT_Y"] => status::GP_BIT_Y,
        ["status", "FLAG_Z"] => status::FLAG_Z,
        ["status", "GP_BIT_X"] => status::GP_BIT_X,
        ["status", "FLAG_C"] => status::FLAG_C,
        ["timer", "EN_LEVEL1"] => timer::EN_LEVEL1,
        ["timer", "EN_LEVEL0"] => timer::EN_LEVEL0,
        ["timer", "TMR0_ENABLE"] => timer::TMR0_ENABLE,
        ["timer", "TMR0_OUT_EN"] => timer::TMR0_OUT_EN,
        ["timer", "TMR0_MODE"] => timer::TMR0_MODE,
        ["dir", "PU1"] => dir::PU1,
        ["dir", "PU0"] => dir::PU0,
        ["dir", "DIR1"] => dir::DIR1,
        ["dir", "DIR0"] => dir::DIR0,
        ["io", "IN_XOR"] => io::IN_XOR,
        ["io", "BIT_RX_I0"] => io::BIT_RX_I0,
        ["io", "IN1"] => io::IN1,
        ["io", "IN0"] => io::IN0,
        ["io", "XOR1"] => io::XOR1,
        ["io", "XOR0"] => io::XOR0,
        ["io", "OUT1"] => io::OUT1,
        ["io", "OUT0"] => io::OUT0,
        ["codec", "TX_EN"] => codec::TX_EN,
        ["codec", "CODE_MOD"] => codec::CODE_MOD,
        ["codec", "IN_EDGE"] => codec::IN_EDGE,
        ["codec", "CYC_TAIL"] => codec::CYC_TAIL,
        ["sys", "INT_REQ"] => sys::INT_REQ,
        ["sys", "DATA_SW_MR"] => sys::DATA_SW_MR,
        ["sys", "DATA_MW_SR"] => sys::DATA_MW_SR,
        ["sys", "MST_CFG_B4"] => sys::MST_CFG_B4,
        ["sys", "MST_IO_EN1"] => sys::MST_IO_EN1,
        ["sys", "MST_IO_EN0"] => sys::MST_IO_EN0,
        ["sys", "MST_RESET"] => sys::MST_RESET,
        ["sys", "MST_CLK_GATE"] => sys::MST_CLK_GATE,
        ["wait", "DATA_SW_MR_0"] => wait::DATA_SW_MR_0,
        ["wait", "BIT_CYC_TAIL_1"] => wait::BIT_CYC_TAIL_1,
        ["wait", "PORT_I0_FALL"] => wait::PORT_I0_FALL,
        ["wait", "PORT_I0_RISE"] => wait::PORT_I0_RISE,
        ["wait", "DATA_MW_SR_1"] => wait::DATA_MW_SR_1,
        ["wait", "PORT_XOR1_1"] => wait::PORT_XOR1_1,
        ["wait", "PORT_XOR0_0"] => wait::PORT_XOR0_0,
        ["wait", "PORT_XOR0_1"] => wait::PORT_XOR0_1,
        _ => return None,
    })
}

/// Static initializers, emitted at the start of `main`: (operand, value).
pub(crate) fn static_inits(cx: &Ctx) -> Vec<(String, u8)> {
    let mut out = Vec::new();
    for name in &cx.static_order {
        let s = &cx.statics[name];
        for (i, &v) in s.init.iter().enumerate() {
            out.push((byte(&s.symbol, i as u8), v));
        }
    }
    out
}

/// Operand for byte `i` of the variable at `symbol`.
pub(crate) fn byte(symbol: &str, i: u8) -> String {
    if i == 0 {
        symbol.to_string()
    } else {
        format!("{symbol}+{i}")
    }
}
