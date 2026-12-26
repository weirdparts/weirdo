//! Code generation for one function: an accumulator machine with
//! statically allocated registers.
//!
//! Byte values (`u8`, `bool`) are computed in `A`; `u16` values into a pair
//! of registers. Locals and temporaries live in the function's frame, which
//! `build` places below every caller's frame, so a call never clobbers its
//! caller. Conditions compile to jumps rather than values.
use crate::{Ctx, Line, R, Ty, byte, delay, err, parse_ty, static_inits};
use std::collections::BTreeSet;
use syn::{BinOp, Expr, Pat, Stmt, UnOp, spanned::Spanned};
use weird_pioc::sfr;

/// A generated function.
pub(crate) struct Output {
    pub(crate) lines: Vec<Line>,
    /// The line of the source that each is for.
    pub(crate) rows: Vec<usize>,
    /// Frame size in registers.
    pub(crate) frame: u8,
    /// Functions it `CALL`s.
    pub(crate) calls: BTreeSet<String>,
}

#[derive(Clone, Debug)]
struct Var {
    ty: Ty,
    sym: String,
    mutable: bool,
    is_static: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Dst {
    /// Byte result in `A`.
    A,
    /// `u16` result in the pair at this symbol.
    Pair(String),
    /// Discarded.
    None,
}

struct Loop {
    label: Option<String>,
    brk: String,
    cont: String,
}

struct Ret {
    label: String,
    ty: Ty,
    dst: Dst,
    main: bool,
}

/// A simple byte operand: a constant or a register.
#[derive(Clone, Debug)]
enum Opnd {
    K(u8),
    R(String),
}

/// A condition as a flag: true when `flag == value`, or a constant.
#[derive(Clone, Copy, Debug)]
enum Flag {
    F(&'static str, bool),
    Const(bool),
}
impl Flag {
    fn not(self) -> Self {
        match self {
            Flag::F(f, v) => Flag::F(f, !v),
            Flag::Const(b) => Flag::Const(!b),
        }
    }
}

const STATUS: &str = "SFR_STATUS_REG";

pub(crate) fn function(cx: &mut Ctx, name: &str) -> R<Output> {
    let f = &cx.fns[name];
    let (block, params, ret) = (f.item.block.clone(), f.params.clone(), f.ret);
    let mut_params = f.mut_params.clone();
    let is_main = name == "main";
    let row = f.item.sig.ident.span().start().line;
    let mut g = Gen {
        owner: name.to_string(),
        lines: Vec::new(),
        rows: Vec::new(),
        row,
        scopes: vec![Vec::new()],
        slots: Vec::new(),
        loops: Vec::new(),
        rets: Vec::new(),
        calls: BTreeSet::new(),
        inline_depth: 0,
        inline_of: None,
        cx,
    };
    let ret_label = if is_main {
        g.push(Line::Comment("fn main".into()));
        for (operand, value) in static_inits(g.cx) {
            g.store_const(&operand, value);
        }
        g.label("halt")
    } else {
        let entry = g.cx.fn_label(name);
        g.push(Line::Comment(format!("fn {name}")));
        g.push(Line::Label(entry));
        g.label("ret")
    };
    // Parameters and the u16 return pair occupy the start of the frame.
    let (param_syms, ret_sym) = g.cx.abi(name);
    let command = g.cx.fns[name].command;
    for (((pname, ty, _), sym), m) in params.iter().zip(&param_syms).zip(&mut_params) {
        if !command {
            g.reserve(ty.bytes());
        }
        g.bind(pname, *ty, sym.clone(), *m);
    }
    if ret_sym.is_some() && !command {
        g.reserve(2);
    }
    let dst = match ret {
        Ty::U8 | Ty::Bool => Dst::A,
        Ty::U16 => Dst::Pair(ret_sym.clone().unwrap()),
        _ => Dst::None,
    };
    g.rets.push(Ret {
        label: ret_label.clone(),
        ty: ret,
        dst: dst.clone(),
        main: is_main,
    });
    g.block(&block, ret, &dst)?;
    g.push(Line::Label(ret_label.clone()));
    if is_main {
        g.push(Line::Op("SLEEP".into()));
        g.push(Line::Jmp(ret_label));
    } else {
        g.push(Line::Op("RET".into()));
    }
    Ok(Output {
        lines: g.lines,
        rows: g.rows,
        frame: g.slots.len() as u8,
        calls: g.calls,
    })
}

impl Ctx {
    pub(crate) fn fn_label(&mut self, name: &str) -> String {
        if let Some(l) = self.fn_labels.get(name) {
            return l.clone();
        }
        let l = self.symbols.fresh(&format!("F_{name}"));
        self.fn_labels.insert(name.into(), l.clone());
        l
    }
    /// Parameter symbols (frame offsets from 0) and the u16 return pair.
    pub(crate) fn abi(&mut self, name: &str) -> (Vec<String>, Option<String>) {
        if let Some(a) = self.abi.get(name) {
            return a.clone();
        }
        let f = &self.fns[name];
        let (params, ret) = (f.params.clone(), f.ret);
        let area = self.commands.iter().find(|c| c.name == name);
        let area = area.map(|c| c.index);
        let mut offset = 0;
        let mut syms = Vec::new();
        let mut place = |base: &str, offset: u8| match area {
            Some(area) => self.symbols.shared(base, area + offset),
            None => self.symbols.frame(name, base, offset),
        };
        for (p, ty, _) in &params {
            syms.push(place(&format!("{name}_{p}"), offset));
            offset += ty.bytes();
        }
        let ret = (ret == Ty::U16).then(|| place(&format!("{name}_ret"), offset));
        let a = (syms, ret);
        self.abi.insert(name.into(), a.clone());
        a
    }
}

struct Gen<'c> {
    cx: &'c mut Ctx,
    owner: String,
    lines: Vec<Line>,
    rows: Vec<usize>,
    /// The line of the source that code is generated for.
    row: usize,
    scopes: Vec<Vec<(String, Var)>>,
    /// Frame occupancy.
    slots: Vec<bool>,
    loops: Vec<Loop>,
    rets: Vec<Ret>,
    calls: BTreeSet<String>,
    inline_depth: usize,
    /// The function whose body this is, if it is `#[inline]`.
    inline_of: Option<String>,
}

fn segs(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

fn strip(e: &Expr) -> &Expr {
    match e {
        Expr::Paren(p) => strip(&p.expr),
        Expr::Group(g) => strip(&g.expr),
        _ => e,
    }
}

fn is_byte(t: Ty) -> bool {
    matches!(t, Ty::U8 | Ty::Bool)
}

fn is_cmp(op: &BinOp) -> bool {
    matches!(
        op,
        BinOp::Eq(_) | BinOp::Ne(_) | BinOp::Lt(_) | BinOp::Le(_) | BinOp::Gt(_) | BinOp::Ge(_)
    )
}

fn is_logic(op: &BinOp) -> bool {
    matches!(op, BinOp::And(_) | BinOp::Or(_))
}

fn diverges(e: &Expr) -> bool {
    matches!(
        strip(e),
        Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) | Expr::Loop(_)
    )
}

const INTRINSICS: &[&str] = &[
    "delay_cycles",
    "delay_us",
    "delay_ns",
    "delay_ms",
    "nop",
    "sleep",
    "host::recv",
    "host::try_recv",
    "host::send",
    "host::reply",
    "host::wait_read",
    "host::interrupt",
    "host::clear_interrupt",
    "host::command_pending",
    "host::reply_pending",
    "host::config_bit",
    "host::exchange",
    "host::set_exchange",
    "sfr::read",
    "sfr::write",
    "sfr::set_bit",
    "sfr::clear_bit",
    "sfr::bit",
    "sram::read",
    "u8::from",
    "u16::from",
];

/// A compound-assignment operator's plain form.
fn base_op(op: &BinOp) -> Option<BinOp> {
    let s = proc_macro2::Span::call_site();
    use syn::token;
    Some(match op {
        BinOp::AddAssign(_) => BinOp::Add(token::Plus(s)),
        BinOp::SubAssign(_) => BinOp::Sub(token::Minus(s)),
        BinOp::MulAssign(_) => BinOp::Mul(token::Star(s)),
        BinOp::DivAssign(_) => BinOp::Div(token::Slash(s)),
        BinOp::RemAssign(_) => BinOp::Rem(token::Percent(s)),
        BinOp::BitAndAssign(_) => BinOp::BitAnd(token::And(s)),
        BinOp::BitOrAssign(_) => BinOp::BitOr(token::Or(s)),
        BinOp::BitXorAssign(_) => BinOp::BitXor(token::Caret(s)),
        BinOp::ShlAssign(_) => BinOp::Shl(token::Shl(s)),
        BinOp::ShrAssign(_) => BinOp::Shr(token::Shr(s)),
        _ => return None,
    })
}

impl Gen<'_> {
    // ----- emission and allocation -------------------------------------

    fn push(&mut self, line: Line) {
        self.lines.push(line);
        self.rows.push(self.row);
    }
    /// Generate code for another line of the source.
    fn on<T>(&mut self, at: proc_macro2::Span, generate: impl FnOnce(&mut Self) -> T) -> T {
        let before = std::mem::replace(&mut self.row, at.start().line);
        let done = generate(self);
        self.row = before;
        done
    }
    fn op(&mut self, s: impl Into<String>) {
        self.push(Line::Op(s.into()));
    }
    fn raw(&mut self, s: impl Into<String>) {
        self.push(Line::Raw(s.into()));
    }
    fn label(&mut self, base: &str) -> String {
        let owner = self.owner.clone();
        self.cx.symbols.fresh(&format!("{owner}_{base}"))
    }
    /// Start a loop at `top`.
    fn enter(&mut self, top: &str, inner: Loop) {
        self.cx
            .loops
            .push((top.into(), inner.brk.clone(), self.row));
        self.loops.push(inner);
    }
    fn place(&mut self, l: &str) {
        self.push(Line::Label(l.into()));
    }
    fn jmp(&mut self, l: &str) {
        self.push(Line::Jmp(l.into()));
    }
    fn jflag(&mut self, flag: &'static str, when: bool, l: &str) {
        let c = match (flag, when) {
            ("Z", true) => "JZ",
            ("Z", false) => "JNZ",
            ("C", true) => "JC",
            _ => "JNC",
        };
        self.push(Line::Jcc(c, l.into()));
    }

    fn reserve(&mut self, n: u8) {
        for _ in 0..n {
            self.slots.push(true);
        }
    }
    /// Allocate `n` consecutive frame registers.
    fn alloc(&mut self, n: u8, name: &str) -> String {
        let n = usize::from(n.max(1));
        let start = (0..=self.slots.len())
            .find(|&i| (i..i + n).all(|j| !self.slots.get(j).copied().unwrap_or(false)))
            .unwrap();
        if self.slots.len() < start + n {
            self.slots.resize(start + n, false);
        }
        self.slots[start..start + n]
            .iter_mut()
            .for_each(|s| *s = true);
        let owner = self.owner.clone();
        self.cx
            .symbols
            .frame(&owner, &format!("{owner}_{name}"), start as u8)
    }
    fn free(&mut self, sym: &str, n: u8) {
        let Some(offset) = self
            .cx
            .symbols
            .defs
            .iter()
            .rev()
            .find_map(|(s, l)| match l {
                crate::SymLoc::Frame(_, o) if s == sym => Some(*o),
                _ => None,
            })
        else {
            return;
        };
        for i in offset..offset + n.max(1) {
            if let Some(s) = self.slots.get_mut(usize::from(i)) {
                *s = false;
            }
        }
    }
    fn temp(&mut self) -> String {
        self.alloc(1, "t")
    }
    fn bind(&mut self, name: &str, ty: Ty, sym: String, mutable: bool) {
        self.scopes.last_mut().unwrap().push((
            name.into(),
            Var {
                ty,
                sym,
                mutable,
                is_static: false,
            },
        ));
    }
    fn push_scope(&mut self) {
        self.scopes.push(Vec::new());
    }
    fn pop_scope(&mut self, owned: &[(String, u8)]) {
        self.scopes.pop();
        for (sym, n) in owned {
            self.free(sym, *n);
        }
    }

    fn lookup(&self, name: &str) -> Option<Var> {
        for scope in self.scopes.iter().rev() {
            if let Some((_, v)) = scope.iter().rev().find(|(n, _)| n == name) {
                return Some(v.clone());
            }
        }
        self.cx.statics.get(name).map(|s| Var {
            ty: s.ty,
            sym: s.symbol.clone(),
            mutable: s.mutable,
            is_static: true,
        })
    }
    fn var_of(&self, e: &Expr) -> Option<Var> {
        match strip(e) {
            Expr::Path(p) => p.path.get_ident().and_then(|i| self.lookup(&i.to_string())),
            _ => None,
        }
    }

    fn store_const(&mut self, operand: &str, v: u8) {
        if v == 0 {
            self.op(format!("CLR   {operand}"));
        } else {
            self.op(format!("MOVL  {v}"));
            self.op(format!("MOVA  {operand}"));
        }
    }

    fn konst(&self, e: &Expr, bits: u32) -> R<Option<i64>> {
        // Variables shadow constants.
        if let Expr::Path(p) = strip(e)
            && let Some(i) = p.path.get_ident()
            && self.lookup(&i.to_string()).is_some()
        {
            return Ok(None);
        }
        if self.mentions_vars(e) {
            return Ok(None);
        }
        self.cx.const_eval(e, bits)
    }
    fn mentions_vars(&self, e: &Expr) -> bool {
        struct V<'a, 'b>(&'a Gen<'b>, bool);
        impl<'ast> syn::visit::Visit<'ast> for V<'_, '_> {
            fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
                if let Some(i) = p.path.get_ident()
                    && self.0.lookup(&i.to_string()).is_some()
                {
                    self.1 = true;
                }
            }
        }
        let mut v = V(self, false);
        syn::visit::Visit::visit_expr(&mut v, e);
        v.1
    }

    // ----- types ---------------------------------------------------------

    fn intrinsic(&self, func: &Expr) -> Option<String> {
        let Expr::Path(p) = strip(func) else {
            return None;
        };
        let s = segs(&p.path);
        let n = s.len();
        if n >= 2 {
            let k = format!("{}::{}", s[n - 2], s[n - 1]);
            if INTRINSICS.contains(&k.as_str()) {
                return Some(k);
            }
        }
        if n >= 1 && INTRINSICS.contains(&s[n - 1].as_str()) {
            if n == 1 && self.cx.fns.contains_key(&s[0]) {
                return None;
            }
            return Some(s[n - 1].clone());
        }
        None
    }
    fn user_fn(&self, func: &Expr) -> Option<String> {
        let Expr::Path(p) = strip(func) else {
            return None;
        };
        let name = p.path.get_ident()?.to_string();
        self.cx.fns.contains_key(&name).then_some(name)
    }
    fn pin(&self, e: &Expr) -> Option<u8> {
        let Expr::Path(p) = strip(e) else {
            return None;
        };
        match p.path.segments.last()?.ident.to_string().as_str() {
            "IO0" => Some(0),
            "IO1" => Some(1),
            _ => None,
        }
    }

    fn flexible(&self, e: &Expr) -> R<bool> {
        if let Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Int(i),
            ..
        }) = strip(e)
        {
            return Ok(i.suffix().is_empty());
        }
        if let Expr::Path(p) = strip(e)
            && let Some(i) = p.path.get_ident()
            && self.cx.consts.contains_key(&i.to_string())
        {
            return Ok(false);
        }
        if let Expr::Cast(_) = strip(e) {
            return Ok(false);
        }
        Ok(!self.cx.is_bool_const(e) && self.konst(e, 64)?.is_some())
    }

    /// Type of `e`; `hint` types unsuffixed literals.
    fn infer(&self, e: &Expr, hint: Option<Ty>) -> R<Ty> {
        if self.flexible(e)? {
            let v = self.konst(e, 64)?.unwrap_or(0);
            if let Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(i),
                ..
            }) = strip(e)
            {
                match i.suffix() {
                    "u8" => return Ok(Ty::U8),
                    "u16" => return Ok(Ty::U16),
                    "" => {}
                    s => return err(i, format!("`{s}` literals are not supported")),
                }
            }
            return Ok(match hint {
                Some(t @ (Ty::U8 | Ty::U16 | Ty::Bool | Ty::U32)) => t,
                _ if v > 0xff => Ty::U16,
                _ => Ty::U8,
            });
        }
        Ok(match strip(e) {
            Expr::Lit(l) => match &l.lit {
                syn::Lit::Bool(_) => Ty::Bool,
                syn::Lit::Int(i) => match i.suffix() {
                    "u16" => Ty::U16,
                    _ => Ty::U8,
                },
                _ => Ty::U8,
            },
            Expr::Path(p) => {
                if let Some(i) = p.path.get_ident() {
                    let name = i.to_string();
                    if let Some(v) = self.lookup(&name) {
                        return Ok(v.ty);
                    }
                    if let Some((t, _)) = self.cx.consts.get(&name) {
                        return Ok(*t);
                    }
                }
                if self.cx.const_eval(e, 64)?.is_some() {
                    return Ok(hint.unwrap_or(Ty::U8));
                }
                return err(
                    e,
                    format!("cannot find `{}` in this program", quote_path(&p.path)),
                );
            }
            Expr::Unary(u) => match u.op {
                UnOp::Not(_) => self.infer(&u.expr, hint)?,
                UnOp::Neg(_) => return err(u, "PIOC values are unsigned; use wrapping_sub"),
                _ => return err(u, "pointers are not supported"),
            },
            Expr::Binary(b) if is_cmp(&b.op) || is_logic(&b.op) => Ty::Bool,
            Expr::Binary(b) if base_op(&b.op).is_some() => Ty::Unit,
            Expr::Binary(b) if matches!(b.op, BinOp::Shl(_) | BinOp::Shr(_)) => {
                self.infer(&b.left, hint)?
            }
            Expr::Binary(b) => self.operand_types(&b.left, &b.right, hint)?,
            Expr::Cast(c) => parse_ty(&c.ty)?,
            Expr::Call(c) => {
                if let Some(f) = self.user_fn(&c.func) {
                    return Ok(self.cx.fns[&f].ret);
                }
                match self.intrinsic(&c.func).as_deref() {
                    Some("host::recv" | "host::exchange" | "sfr::read" | "u8::from") => Ty::U8,
                    Some(
                        "host::command_pending"
                        | "host::reply_pending"
                        | "host::config_bit"
                        | "sfr::bit",
                    ) => Ty::Bool,
                    Some("sram::read" | "u16::from") => Ty::U16,
                    Some("host::try_recv") => {
                        return err(c, "use `if let Some(x) = host::try_recv()` or `while let`");
                    }
                    Some(_) => Ty::Unit,
                    None => return err(&c.func, self.unknown_fn(&c.func)),
                }
            }
            Expr::MethodCall(m) => match m.method.to_string().as_str() {
                "is_high" | "is_low" if self.pin(&m.receiver).is_some() => Ty::Bool,
                "wrapping_add" | "wrapping_sub" | "wrapping_mul" => {
                    self.operand_types(&m.receiver, &m.args[0], hint)?
                }
                _ => Ty::Unit,
            },
            Expr::Index(_) => Ty::U8,
            Expr::Repeat(r) => match self.cx.const_eval(&r.len, 16)? {
                Some(n @ 1..=32) => Ty::Array(n as u8),
                _ => return err(&r.len, "arrays hold 1 to 32 bytes"),
            },
            Expr::Array(a) => match a.elems.len() {
                n @ 1..=32 => Ty::Array(n as u8),
                _ => return err(a, "arrays hold 1 to 32 bytes"),
            },
            Expr::If(i) => {
                let t = self.block_ty(&i.then_branch, hint)?;
                match (&i.else_branch, t) {
                    (Some((_, e)), Ty::Never) => self.infer(e, hint)?,
                    _ => t,
                }
            }
            Expr::Block(b) => self.block_ty(&b.block, hint)?,
            Expr::Unsafe(b) => self.block_ty(&b.block, hint)?,
            Expr::Match(m) => {
                let mut t = Ty::Never;
                for arm in &m.arms {
                    t = self.infer(&arm.body, hint)?;
                    if t != Ty::Never {
                        break;
                    }
                }
                t
            }
            Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) | Expr::Loop(_) => Ty::Never,
            _ => Ty::Unit,
        })
    }

    fn block_ty(&self, b: &syn::Block, hint: Option<Ty>) -> R<Ty> {
        // Let-bound names in the block are not visible here; tails that use
        // them are typed by the hint or default to u8.
        match b.stmts.last() {
            Some(Stmt::Expr(e, None)) => match self.infer(e, hint) {
                Ok(t) => Ok(t),
                Err(_) => Ok(hint.unwrap_or(Ty::U8)),
            },
            Some(Stmt::Expr(e, Some(_))) if diverges(e) => Ok(Ty::Never),
            _ => Ok(Ty::Unit),
        }
    }

    fn operand_types(&self, l: &Expr, r: &Expr, hint: Option<Ty>) -> R<Ty> {
        let (lf, rf) = (self.flexible(l)?, self.flexible(r)?);
        let t = match (lf, rf) {
            (false, _) => {
                let t = self.infer(l, hint)?;
                let u = self.infer(r, Some(t))?;
                if u != t && u != Ty::Never {
                    return err(
                        r,
                        format!(
                            "mismatched types: expected `{}`, found `{}`",
                            t.name(),
                            u.name()
                        ),
                    );
                }
                t
            }
            (true, false) => self.infer(r, hint)?,
            (true, true) => self.infer(l, hint)?.max_ty(self.infer(r, hint)?),
        };
        Ok(t)
    }

    fn expect(&self, e: &Expr, want: Ty) -> R<()> {
        let t = self.infer(e, Some(want))?;
        if t != want && t != Ty::Never {
            return err(
                e,
                format!(
                    "mismatched types: expected `{}`, found `{}`",
                    want.name(),
                    t.name()
                ),
            );
        }
        if let Some(v) = self.konst(e, 64)?
            && want != Ty::Bool
            && (v < 0 || v > want.max())
        {
            return err(e, format!("{v} does not fit in {}", want.name()));
        }
        Ok(())
    }

    fn unknown_fn(&self, func: &Expr) -> String {
        let name = match strip(func) {
            Expr::Path(p) => quote_path(&p.path),
            _ => "this".into(),
        };
        format!(
            "cannot find function `{name}`; PIOC programs can call their own functions and {}",
            INTRINSICS.join(", ")
        )
    }

    // ----- operands ------------------------------------------------------

    fn operand8(&mut self, e: &Expr) -> R<Option<Opnd>> {
        if let Some(v) = self.konst(e, 8)? {
            if !(0..=0xff).contains(&v) {
                return err(e, format!("{v} does not fit in u8"));
            }
            return Ok(Some(Opnd::K(v as u8)));
        }
        Ok(self.byte_place(e)?.map(Opnd::R))
    }

    /// A byte variable or constant-indexed array element.
    fn byte_place(&mut self, e: &Expr) -> R<Option<String>> {
        match strip(e) {
            Expr::Path(_) => match self.var_of(e) {
                Some(v) if is_byte(v.ty) => Ok(Some(v.sym)),
                _ => Ok(None),
            },
            Expr::Index(ix) => {
                let Some(v) = self.var_of(&ix.expr) else {
                    return err(&ix.expr, "only arrays can be indexed");
                };
                let Ty::Array(n) = v.ty else {
                    return err(&ix.expr, "only arrays can be indexed");
                };
                match self.konst(&ix.index, 8)? {
                    Some(i) if i >= i64::from(n) || i < 0 => err(
                        &ix.index,
                        format!("index {i} is out of bounds for [u8; {n}]"),
                    ),
                    Some(i) => Ok(Some(byte(&v.sym, i as u8))),
                    None => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    /// `e` in a register: its own, or a temporary (returned for freeing).
    fn in_reg(&mut self, e: &Expr) -> R<(String, Option<String>)> {
        if let Some(s) = self.byte_place(e)? {
            return Ok((s, None));
        }
        self.eval8(e)?;
        let t = self.temp();
        self.op(format!("MOVA  {t}"));
        Ok((t.clone(), Some(t)))
    }
    fn in_pair(&mut self, e: &Expr) -> R<(String, Option<String>)> {
        if let Some(v) = self.var_of(e)
            && v.ty == Ty::U16
        {
            return Ok((v.sym, None));
        }
        let t = self.alloc(2, "t");
        self.eval16(e, &t)?;
        Ok((t.clone(), Some(t)))
    }
    fn release(&mut self, t: Option<String>, n: u8) {
        if let Some(t) = t {
            self.free(&t, n);
        }
    }

    fn sfr_operand(&self, e: &Expr) -> R<String> {
        let Some(a) = self.cx.const_eval(e, 8)? else {
            return err(
                e,
                "expected a constant register address such as `sfr::TIMER_CTRL`",
            );
        };
        if !(0..0x40).contains(&a) {
            return err(e, "PIOC registers are 0x00..=0x3F");
        }
        Ok(sfr::name(a as u16).map_or_else(|| format!("0x{a:02X}"), str::to_string))
    }
    fn bit_operand(&self, e: &Expr) -> R<u8> {
        match self.cx.const_eval(e, 8)? {
            Some(b @ 0..=7) => Ok(b as u8),
            _ => err(e, "expected a constant bit number 0..=7"),
        }
    }

    // ----- byte expressions ---------------------------------------------

    /// Evaluate a `u8`/`bool` expression into `A`.
    fn eval8(&mut self, e: &Expr) -> R<()> {
        let ty = self.infer(e, Some(Ty::U8))?;
        if !is_byte(ty) && ty != Ty::Never {
            return err(e, format!("expected `u8` or `bool`, found `{}`", ty.name()));
        }
        if let Some(v) = self.konst(e, 8)? {
            if !(0..=0xff).contains(&v) {
                return err(e, format!("{v} does not fit in u8"));
            }
            self.op(format!("MOVL  {v}"));
            return Ok(());
        }
        match strip(e) {
            Expr::Path(p) => {
                let Some(v) = self.var_of(e) else {
                    return err(e, format!("cannot find `{}`", quote_path(&p.path)));
                };
                self.op(format!("MOV   {}, A", v.sym));
            }
            Expr::Index(ix) => {
                if let Some(s) = self.byte_place(e)? {
                    self.op(format!("MOV   {s}, A"));
                } else {
                    self.index_address(ix)?;
                    self.op("MOV   SFR_INDIR_PORT, A");
                }
            }
            Expr::Unary(u) => {
                self.eval8(&u.expr)?;
                let mask = if ty == Ty::Bool { 1 } else { 0xff };
                self.op(format!("XORL  {mask}"));
            }
            Expr::Cast(c) => {
                let from = self.infer(&c.expr, None)?;
                if ty == Ty::Bool && from != Ty::Bool {
                    return err(c, "cannot cast to bool; compare with `!= 0`");
                }
                match from {
                    Ty::U8 | Ty::Bool => self.eval8(&c.expr)?,
                    Ty::U16 => {
                        // The low byte.
                        if let Some(v) = self.var_of(&c.expr) {
                            self.op(format!("MOV   {}, A", v.sym));
                        } else if let Some(hi) = self.high_byte_of(&c.expr)? {
                            self.op(format!("MOV   {hi}, A"));
                        } else {
                            let (p, t) = self.in_pair(&c.expr)?;
                            self.op(format!("MOV   {p}, A"));
                            self.release(t, 2);
                        }
                    }
                    t => return err(c, format!("cannot cast `{}` to u8", t.name())),
                }
            }
            Expr::Binary(b) if is_cmp(&b.op) || is_logic(&b.op) => self.materialize(e)?,
            Expr::Binary(b) => self.binop8(&b.op, &b.left, &b.right, e)?,
            Expr::MethodCall(m) => self.method(m, &Dst::A)?,
            Expr::Call(c) => self.call(c, &Dst::A)?,
            Expr::If(_) | Expr::Match(_) | Expr::Block(_) | Expr::Unsafe(_) => {
                self.flow(e, ty, &Dst::A)?
            }
            other if diverges(other) => self.stmt_expr(other)?,
            other => return err(other, "unsupported expression in a PIOC program"),
        }
        Ok(())
    }

    /// `(x >> 8) as u8` for a u16 variable: its high register.
    fn high_byte_of(&self, e: &Expr) -> R<Option<String>> {
        if let Expr::Binary(b) = strip(e)
            && let BinOp::Shr(_) = b.op
            && self.cx.const_eval(&b.right, 8)? == Some(8)
            && let Some(v) = self.var_of(&b.left)
            && v.ty == Ty::U16
        {
            return Ok(Some(byte(&v.sym, 1)));
        }
        Ok(None)
    }

    /// `SFR_INDIR_ADDR` = address of `arr[i]`.
    fn index_address(&mut self, ix: &syn::ExprIndex) -> R<()> {
        let Some(v) = self.var_of(&ix.expr) else {
            return err(&ix.expr, "only arrays can be indexed");
        };
        if !matches!(v.ty, Ty::Array(_)) {
            return err(&ix.expr, "only arrays can be indexed");
        }
        self.expect(&ix.index, Ty::U8)?;
        self.eval8(&ix.index)?;
        self.op(format!("ADDL  {}", v.sym));
        self.op("MOVA  SFR_INDIR_ADDR");
        Ok(())
    }

    fn apply8(&mut self, op: &str, o: &Opnd) {
        match o {
            Opnd::K(k) => self.op(format!("{op}L {k}")),
            Opnd::R(r) => self.op(format!("{op:<5} {r}, A")),
        }
    }

    fn binop8(&mut self, op: &BinOp, l: &Expr, r: &Expr, whole: &Expr) -> R<()> {
        let ty = self.operand_types(l, r, Some(Ty::U8))?;
        if !is_byte(ty) {
            return err(whole, format!("expected `u8`, found `{}`", ty.name()));
        }
        let name = match op {
            BinOp::Add(_) => "ADD",
            BinOp::BitAnd(_) => "AND",
            BinOp::BitOr(_) => "IOR",
            BinOp::BitXor(_) => "XOR",
            BinOp::Sub(_) => return self.sub8(l, r),
            BinOp::Shl(_) | BinOp::Shr(_) => {
                let Some(n) = self.cx.const_eval(r, 8)? else {
                    return err(r, "shift amounts must be constant");
                };
                self.eval8(l)?;
                self.shift_a(matches!(op, BinOp::Shl(_)), n);
                return Ok(());
            }
            BinOp::Mul(_) => {
                let Some(k) = self.konst(r, 8)? else {
                    return err(r, "the PIOC has no multiplier: multiply by a constant");
                };
                self.eval8(l)?;
                self.mul_a(k as u8);
                return Ok(());
            }
            BinOp::Div(_) | BinOp::Rem(_) => {
                let k = self.konst(r, 8)?.unwrap_or(0);
                if k <= 0 || k & (k - 1) != 0 {
                    return err(
                        r,
                        "the PIOC has no divider: divide by a constant power of two",
                    );
                }
                self.eval8(l)?;
                if matches!(op, BinOp::Div(_)) {
                    self.shift_a(false, i64::from(k.trailing_zeros()));
                } else {
                    self.op(format!("ANDL  {}", k - 1));
                }
                return Ok(());
            }
            _ => return err(whole, "unsupported operator"),
        };
        if let Some(o) = self.operand8(r)? {
            self.eval8(l)?;
            self.apply8(name, &o);
        } else if let Some(o) = self.operand8(l)? {
            self.eval8(r)?;
            self.apply8(name, &o);
        } else {
            let (t, tmp) = self.in_reg(l)?;
            self.eval8(r)?;
            self.apply8(name, &Opnd::R(t));
            self.release(tmp, 1);
        }
        Ok(())
    }

    fn sub8(&mut self, l: &Expr, r: &Expr) -> R<()> {
        if let Some(Opnd::K(k)) = self.operand8(r)? {
            self.eval8(l)?;
            if k != 0 {
                self.op(format!("ADDL  {}", k.wrapping_neg()));
            }
            return Ok(());
        }
        match self.operand8(l)? {
            Some(Opnd::K(k)) => {
                self.eval8(r)?;
                self.op(format!("SUBL  {k}"));
            }
            Some(Opnd::R(s)) => {
                self.eval8(r)?;
                self.op(format!("SUB   {s}, A"));
            }
            None => {
                let (t, tmp) = self.in_reg(l)?;
                self.eval8(r)?;
                self.op(format!("SUB   {t}, A"));
                self.release(tmp, 1);
            }
        }
        Ok(())
    }

    fn shift_a(&mut self, left: bool, n: i64) {
        if n <= 0 {
            return;
        }
        if n >= 8 {
            self.op("CLRA");
            return;
        }
        let t = self.temp();
        let mut n = n;
        self.op(format!("MOVA  {t}"));
        if n >= 4 {
            self.op(format!("SWAP  {t}, A"));
            self.op(format!("ANDL  {}", if left { 0xf0 } else { 0x0f }));
            n -= 4;
            if n > 0 {
                self.op(format!("MOVA  {t}"));
            }
        }
        if n > 0 {
            if left {
                for i in 0..n {
                    if i > 0 {
                        self.op(format!("MOVA  {t}"));
                    }
                    self.op(format!("ADD   {t}, A"));
                }
            } else {
                for _ in 0..n {
                    self.op(format!("BC    {STATUS}, SB_FLAG_C"));
                    self.op(format!("RCR   {t}"));
                }
                self.op(format!("MOV   {t}, A"));
            }
        }
        self.free(&t, 1);
    }

    fn mul_a(&mut self, k: u8) {
        if k == 0 {
            self.op("CLRA");
            return;
        }
        if k.is_power_of_two() {
            self.shift_a(true, i64::from(k.trailing_zeros()));
            return;
        }
        let (x, acc) = (self.temp(), self.temp());
        self.op(format!("MOVA  {x}"));
        let top = 7 - k.leading_zeros() as i32;
        for bit in (0..top).rev() {
            self.op(format!("MOVA  {acc}"));
            self.op(format!("ADD   {acc}, A"));
            if k >> bit & 1 != 0 {
                self.op(format!("ADD   {x}, A"));
            }
        }
        self.free(&acc, 1);
        self.free(&x, 1);
    }

    /// A condition's value (0 or 1) in `A`.
    fn materialize(&mut self, e: &Expr) -> R<()> {
        if let Some((reg, bit, pol)) = self.bit_test(e)? {
            self.op("CLRA");
            self.op(format!(
                "{}  {reg}, {bit}",
                if pol { "BTSC" } else { "BTSS" }
            ));
            self.op("MOVL  1");
            return Ok(());
        }
        if let Expr::Binary(b) = strip(e)
            && is_cmp(&b.op)
        {
            match self.compare(b)? {
                Flag::Const(v) => self.op(format!("MOVL  {}", u8::from(v))),
                Flag::F(f, v) => {
                    self.op("MOVL  0");
                    let bit = if f == "Z" { "SB_FLAG_Z" } else { "SB_FLAG_C" };
                    self.op(format!(
                        "{}  {STATUS}, {bit}",
                        if v { "BTSC" } else { "BTSS" }
                    ));
                    self.op("MOVL  1");
                }
            }
            return Ok(());
        }
        let (f, end) = (self.label("f"), self.label("e"));
        self.cond(e, &f, false)?;
        self.op("MOVL  1");
        self.jmp(&end);
        self.place(&f);
        self.op("MOVL  0");
        self.place(&end);
        Ok(())
    }

    // ----- conditions ----------------------------------------------------

    /// Bit tests: `(register, bit, true)` when `e` is true exactly when the bit is set.
    fn bit_test(&mut self, e: &Expr) -> R<Option<(String, u8, bool)>> {
        let e = strip(e);
        Ok(match e {
            Expr::Unary(u) if matches!(u.op, UnOp::Not(_)) => {
                if self.infer(&u.expr, None)? != Ty::Bool {
                    return Ok(None);
                }
                self.bit_test(&u.expr)?.map(|(r, b, p)| (r, b, !p))
            }
            Expr::MethodCall(m) => match (self.pin(&m.receiver), m.method.to_string().as_str()) {
                (Some(p), "is_high") => Some(("SFR_PORT_IO".into(), sfr::io::IN0 + p, true)),
                (Some(p), "is_low") => Some(("SFR_PORT_IO".into(), sfr::io::IN0 + p, false)),
                _ => None,
            },
            Expr::Call(c) => match self.intrinsic(&c.func).as_deref() {
                Some("sfr::bit") => {
                    self.args(c, 2)?;
                    Some((
                        self.sfr_operand(&c.args[0])?,
                        self.bit_operand(&c.args[1])?,
                        true,
                    ))
                }
                Some("host::command_pending") => {
                    Some(("SFR_SYS_CFG".into(), sfr::sys::DATA_MW_SR, true))
                }
                Some("host::reply_pending") => {
                    Some(("SFR_SYS_CFG".into(), sfr::sys::DATA_SW_MR, true))
                }
                Some("host::config_bit") => {
                    Some(("SFR_SYS_CFG".into(), sfr::sys::MST_CFG_B4, true))
                }
                _ => None,
            },
            Expr::Binary(b) if matches!(b.op, BinOp::Eq(_) | BinOp::Ne(_)) => {
                let ne = matches!(b.op, BinOp::Ne(_));
                let (masked, other) = if self.konst(&b.right, 8)?.is_some() {
                    (&*b.left, &*b.right)
                } else {
                    (&*b.right, &*b.left)
                };
                let Some(cmp) = self.konst(other, 8)? else {
                    return Ok(None);
                };
                let Expr::Binary(m) = strip(masked) else {
                    return Ok(None);
                };
                if !matches!(m.op, BinOp::BitAnd(_)) {
                    return Ok(None);
                }
                let (x, k) = match (self.konst(&m.right, 8)?, self.konst(&m.left, 8)?) {
                    (Some(k), _) => (&*m.left, k),
                    (_, Some(k)) => (&*m.right, k),
                    _ => return Ok(None),
                };
                if k <= 0 || k > 0x8000 || k & (k - 1) != 0 || (cmp != 0 && cmp != k) {
                    return Ok(None);
                }
                let bit = k.trailing_zeros() as u8;
                let reg = match self.var_of(x) {
                    Some(v) if v.ty == Ty::U16 => byte(&v.sym, bit / 8),
                    _ => match self.byte_place(x)? {
                        Some(reg) if bit < 8 => reg,
                        _ => return Ok(None),
                    },
                };
                // `x & K != 0` and `x & K == K` test set; `== 0` and `!= K` test clear.
                Some((reg, bit % 8, ne == (cmp == 0)))
            }
            Expr::Path(_) => match self.var_of(e) {
                Some(v) if v.ty == Ty::Bool => Some((v.sym, 0, true)),
                _ => None,
            },
            _ => None,
        })
    }

    /// Jump to `label` when `e` evaluates to `when`; otherwise fall through.
    fn cond(&mut self, e: &Expr, label: &str, when: bool) -> R<()> {
        let e = strip(e);
        let ty = self.infer(e, Some(Ty::Bool))?;
        if ty != Ty::Bool {
            return err(e, format!("expected `bool`, found `{}`", ty.name()));
        }
        if let Some(v) = self.konst(e, 8)? {
            if (v != 0) == when {
                self.jmp(label);
            }
            return Ok(());
        }
        match e {
            Expr::Unary(u) if matches!(u.op, UnOp::Not(_)) => {
                return self.cond(&u.expr, label, !when);
            }
            Expr::Binary(b) if matches!(b.op, BinOp::And(_)) => {
                if when {
                    let skip = self.label("and");
                    self.cond(&b.left, &skip, false)?;
                    self.cond(&b.right, label, true)?;
                    self.place(&skip);
                } else {
                    self.cond(&b.left, label, false)?;
                    self.cond(&b.right, label, false)?;
                }
                return Ok(());
            }
            Expr::Binary(b) if matches!(b.op, BinOp::Or(_)) => {
                if when {
                    self.cond(&b.left, label, true)?;
                    self.cond(&b.right, label, true)?;
                } else {
                    let skip = self.label("or");
                    self.cond(&b.left, &skip, true)?;
                    self.cond(&b.right, label, false)?;
                    self.place(&skip);
                }
                return Ok(());
            }
            _ => {}
        }
        if let Some((reg, bit, pol)) = self.bit_test(e)? {
            // Skip the jump unless the bit is in the state that makes `e == when`.
            let jump_if_set = pol == when;
            self.op(format!(
                "{}  {reg}, {bit}",
                if jump_if_set { "BTSC" } else { "BTSS" }
            ));
            self.jmp(label);
            return Ok(());
        }
        if let Expr::Binary(b) = e
            && is_cmp(&b.op)
        {
            match self.compare(b)? {
                Flag::Const(v) => {
                    if v == when {
                        self.jmp(label);
                    }
                }
                Flag::F(f, v) => self.jflag(f, v == when, label),
            }
            return Ok(());
        }
        self.eval8(e)?;
        self.op("IORL  0");
        self.jflag("Z", !when, label);
        Ok(())
    }

    fn compare(&mut self, b: &syn::ExprBinary) -> R<Flag> {
        let ty = self.operand_types(&b.left, &b.right, None)?;
        let (l, r) = (&*b.left, &*b.right);
        let lt = |g: &mut Self, a: &Expr, c: &Expr| {
            if ty == Ty::U16 {
                g.lt16(a, c)
            } else {
                g.lt8(a, c)
            }
        };
        match ty {
            Ty::U8 | Ty::Bool | Ty::U16 => {}
            t => return err(b, format!("cannot compare `{}`", t.name())),
        }
        Ok(match b.op {
            BinOp::Eq(_) | BinOp::Ne(_) => {
                let z = if ty == Ty::U16 {
                    self.eq16(l, r)?
                } else {
                    self.eq8(l, r)?
                };
                if matches!(b.op, BinOp::Eq(_)) {
                    z
                } else {
                    z.not()
                }
            }
            BinOp::Lt(_) => lt(self, l, r)?,
            BinOp::Gt(_) => lt(self, r, l)?,
            BinOp::Le(_) => lt(self, r, l)?.not(),
            _ => lt(self, l, r)?.not(),
        })
    }

    fn eq8(&mut self, a: &Expr, b: &Expr) -> R<Flag> {
        let (ka, kb) = (self.operand8(a)?, self.operand8(b)?);
        match (ka, kb) {
            (Some(Opnd::K(x)), Some(Opnd::K(y))) => Ok(Flag::Const(x == y)),
            (Some(Opnd::R(s)), Some(Opnd::K(0))) | (Some(Opnd::K(0)), Some(Opnd::R(s))) => {
                self.op(format!("MOV   {s}, F"));
                Ok(Flag::F("Z", true))
            }
            (_, Some(Opnd::K(k))) => {
                self.eval8(a)?;
                self.op(format!("XORL  {k}"));
                Ok(Flag::F("Z", true))
            }
            (Some(Opnd::K(k)), _) => {
                self.eval8(b)?;
                self.op(format!("XORL  {k}"));
                Ok(Flag::F("Z", true))
            }
            (_, Some(Opnd::R(s))) => {
                self.eval8(a)?;
                self.op(format!("XOR   {s}, A"));
                Ok(Flag::F("Z", true))
            }
            _ => {
                let (t, tmp) = self.in_reg(a)?;
                self.eval8(b)?;
                self.op(format!("XOR   {t}, A"));
                self.release(tmp, 1);
                Ok(Flag::F("Z", true))
            }
        }
    }

    /// `a < b` for bytes.
    fn lt8(&mut self, a: &Expr, b: &Expr) -> R<Flag> {
        let (ka, kb) = (self.konst(a, 8)?, self.konst(b, 8)?);
        Ok(match (ka, kb) {
            (Some(x), Some(y)) => Flag::Const(x < y),
            (_, Some(0)) => Flag::Const(false),
            (_, Some(k)) => {
                // C = a > k - 1, i.e. a >= k.
                self.eval8(a)?;
                self.op(format!("CMPL  {}", k - 1));
                Flag::F("C", false)
            }
            (Some(k), _) => {
                // C = b > k.
                self.eval8(b)?;
                self.op(format!("CMPL  {k}"));
                Flag::F("C", true)
            }
            _ => {
                // A = b; SUB a: C = b > a.
                let (t, tmp) = self.in_reg(a)?;
                self.eval8(b)?;
                self.op(format!("SUB   {t}, A"));
                self.release(tmp, 1);
                Flag::F("C", true)
            }
        })
    }

    fn eq16(&mut self, a: &Expr, b: &Expr) -> R<Flag> {
        let (pa, ta) = self.in_pair(a)?;
        let ne = self.label("ne");
        if let Some(k) = self.konst(b, 16)? {
            self.op(format!("MOV   {pa}, A"));
            self.op(format!("XORL  {}", k & 0xff));
            self.jflag("Z", false, &ne);
            self.op(format!("MOV   {}, A", byte(&pa, 1)));
            self.op(format!("XORL  {}", k >> 8 & 0xff));
        } else {
            let (pb, tb) = self.in_pair(b)?;
            self.op(format!("MOV   {pa}, A"));
            self.op(format!("XOR   {pb}, A"));
            self.jflag("Z", false, &ne);
            self.op(format!("MOV   {}, A", byte(&pa, 1)));
            self.op(format!("XOR   {}, A", byte(&pb, 1)));
            self.release(tb, 2);
        }
        self.place(&ne);
        self.release(ta, 2);
        Ok(Flag::F("Z", true))
    }

    /// `a < b` for u16: compare high bytes, then low bytes if equal.
    fn lt16(&mut self, a: &Expr, b: &Expr) -> R<Flag> {
        let (pa, ta) = self.in_pair(a)?;
        let (pb, tb) = self.in_pair(b)?;
        let done = self.label("lt");
        self.op(format!("MOV   {}, A", byte(&pb, 1)));
        self.op(format!("SUB   {}, A", byte(&pa, 1)));
        self.jflag("Z", false, &done);
        self.op(format!("MOV   {pb}, A"));
        self.op(format!("SUB   {pa}, A"));
        self.place(&done);
        self.release(tb, 2);
        self.release(ta, 2);
        Ok(Flag::F("C", true))
    }

    // ----- u16 expressions -----------------------------------------------

    fn store16(&mut self, dst: &str, k: i64) {
        self.store_const(dst, (k & 0xff) as u8);
        self.store_const(&byte(dst, 1), (k >> 8 & 0xff) as u8);
    }
    fn copy16(&mut self, src: &str, dst: &str) {
        if src == dst {
            return;
        }
        self.op(format!("MOV   {src}, A"));
        self.op(format!("MOVA  {dst}"));
        self.op(format!("MOV   {}, A", byte(src, 1)));
        self.op(format!("MOVA  {}", byte(dst, 1)));
    }

    /// Evaluate a `u16` expression into the pair at `dst`.
    fn eval16(&mut self, e: &Expr, dst: &str) -> R<()> {
        let ty = self.infer(e, Some(Ty::U16))?;
        if ty != Ty::U16 && ty != Ty::Never {
            return err(e, format!("expected `u16`, found `{}`", ty.name()));
        }
        if let Some(k) = self.konst(e, 16)? {
            if !(0..=0xffff).contains(&k) {
                return err(e, format!("{k} does not fit in u16"));
            }
            self.store16(dst, k);
            return Ok(());
        }
        match strip(e) {
            Expr::Path(p) => {
                let Some(v) = self.var_of(e) else {
                    return err(e, format!("cannot find `{}`", quote_path(&p.path)));
                };
                self.copy16(&v.sym, dst);
            }
            Expr::Cast(c) => self.widen(&c.expr, dst)?,
            Expr::Unary(u) if matches!(u.op, UnOp::Not(_)) => {
                self.eval16(&u.expr, dst)?;
                for i in 0..2 {
                    self.op("MOVL  255");
                    self.op(format!("XOR   {}, F", byte(dst, i)));
                }
            }
            Expr::Binary(b) => self.binop16(&b.op, &b.left, &b.right, dst, e)?,
            Expr::MethodCall(m) => self.method(m, &Dst::Pair(dst.into()))?,
            Expr::Call(c) => self.call(c, &Dst::Pair(dst.into()))?,
            Expr::If(_) | Expr::Match(_) | Expr::Block(_) | Expr::Unsafe(_) => {
                self.flow(e, Ty::U16, &Dst::Pair(dst.into()))?
            }
            other if diverges(other) => self.stmt_expr(other)?,
            other => return err(other, "unsupported u16 expression"),
        }
        Ok(())
    }

    fn widen(&mut self, inner: &Expr, dst: &str) -> R<()> {
        match self.infer(inner, None)? {
            Ty::U8 | Ty::Bool => {
                self.eval8(inner)?;
                self.op(format!("MOVA  {dst}"));
                self.op(format!("CLR   {}", byte(dst, 1)));
            }
            Ty::U16 => self.eval16(inner, dst)?,
            t => return err(inner, format!("cannot convert `{}` to u16", t.name())),
        }
        Ok(())
    }

    fn binop16(&mut self, op: &BinOp, l: &Expr, r: &Expr, dst: &str, whole: &Expr) -> R<()> {
        match op {
            BinOp::Shl(_) | BinOp::Shr(_) => {
                let Some(n) = self.cx.const_eval(r, 8)? else {
                    return err(r, "shift amounts must be constant");
                };
                self.eval16(l, dst)?;
                self.shift16(dst, matches!(op, BinOp::Shl(_)), n);
                return Ok(());
            }
            BinOp::Mul(_) | BinOp::Div(_) | BinOp::Rem(_) => {
                let k = self.konst(r, 16)?.unwrap_or(0);
                if k <= 0 || k & (k - 1) != 0 {
                    return err(r, "u16 multiply and divide take a constant power of two");
                }
                self.eval16(l, dst)?;
                match op {
                    BinOp::Mul(_) => self.shift16(dst, true, i64::from(k.trailing_zeros())),
                    BinOp::Div(_) => self.shift16(dst, false, i64::from(k.trailing_zeros())),
                    _ => self.imm16("AND", dst, k - 1),
                }
                return Ok(());
            }
            _ => {}
        }
        let name = match op {
            BinOp::Add(_) => "ADD",
            BinOp::Sub(_) => "SUB",
            BinOp::BitAnd(_) => "AND",
            BinOp::BitOr(_) => "IOR",
            BinOp::BitXor(_) => "XOR",
            _ => return err(whole, "unsupported u16 operator"),
        };
        self.operand_types(l, r, Some(Ty::U16))?;
        if let Some(k) = self.konst(r, 16)? {
            self.eval16(l, dst)?;
            self.imm16(name, dst, k);
            return Ok(());
        }
        if name != "SUB"
            && let Some(k) = self.konst(l, 16)?
        {
            self.eval16(r, dst)?;
            self.imm16(name, dst, k);
            return Ok(());
        }
        let (rp, tr) = match self.var_of(r) {
            Some(v) if v.ty == Ty::U16 && v.sym != dst => (v.sym, None),
            _ => {
                let t = self.alloc(2, "t");
                self.eval16(r, &t)?;
                (t.clone(), Some(t))
            }
        };
        self.eval16(l, dst)?;
        let (lo, hi) = (dst.to_string(), byte(dst, 1));
        match name {
            "ADD" | "SUB" => {
                let fix = if name == "ADD" { "INC" } else { "DEC" };
                self.op(format!("MOV   {rp}, A"));
                self.op(format!("{name}   {lo}, F"));
                self.op(format!("BTSC  {STATUS}, SB_FLAG_C"));
                self.op(format!("{fix}   {hi}"));
                self.op(format!("MOV   {}, A", byte(&rp, 1)));
                self.op(format!("{name}   {hi}, F"));
            }
            _ => {
                for i in 0..2 {
                    self.op(format!("MOV   {}, A", byte(&rp, i)));
                    self.op(format!("{name:<5} {}, F", byte(dst, i)));
                }
            }
        }
        self.release(tr, 2);
        Ok(())
    }

    fn imm16(&mut self, name: &str, dst: &str, k: i64) {
        let (lo, hi) = (dst.to_string(), byte(dst, 1));
        let k = if name == "SUB" {
            (0x10000 - k) & 0xffff
        } else {
            k & 0xffff
        };
        let (kl, kh) = ((k & 0xff) as u8, (k >> 8) as u8);
        match name {
            "ADD" | "SUB" => {
                if kl != 0 {
                    self.op(format!("MOVL  {kl}"));
                    self.op(format!("ADD   {lo}, F"));
                    self.op(format!("BTSC  {STATUS}, SB_FLAG_C"));
                    self.op(format!("INC   {hi}"));
                }
                if kh != 0 {
                    self.op(format!("MOVL  {kh}"));
                    self.op(format!("ADD   {hi}, F"));
                }
            }
            _ => {
                for (reg, kb) in [(lo, kl), (hi, kh)] {
                    match (name, kb) {
                        ("AND", 0xff) | ("IOR" | "XOR", 0) => {}
                        ("AND", 0) => self.op(format!("CLR   {reg}")),
                        _ => {
                            self.op(format!("MOVL  {kb}"));
                            self.op(format!("{name:<5} {reg}, F"));
                        }
                    }
                }
            }
        }
    }

    fn shift16(&mut self, dst: &str, left: bool, n: i64) {
        let (lo, hi) = (dst.to_string(), byte(dst, 1));
        let mut n = n;
        if n >= 16 {
            self.op(format!("CLR   {lo}"));
            self.op(format!("CLR   {hi}"));
            return;
        }
        if n >= 8 {
            let (from, to) = if left { (&lo, &hi) } else { (&hi, &lo) };
            self.op(format!("MOV   {from}, A"));
            self.op(format!("MOVA  {to}"));
            self.op(format!("CLR   {from}"));
            n -= 8;
        }
        for _ in 0..n {
            self.op(format!("BC    {STATUS}, SB_FLAG_C"));
            if left {
                self.op(format!("RCL   {lo}"));
                self.op(format!("RCL   {hi}"));
            } else {
                self.op(format!("RCR   {hi}"));
                self.op(format!("RCR   {lo}"));
            }
        }
    }

    // ----- statements ----------------------------------------------------

    /// A block whose tail goes to `dst`.
    fn block(&mut self, b: &syn::Block, ty: Ty, dst: &Dst) -> R<()> {
        self.push_scope();
        let mut owned = Vec::new();
        let n = b.stmts.len();
        for (i, s) in b.stmts.iter().enumerate() {
            match s {
                Stmt::Expr(e, None) if i + 1 == n => {
                    self.on(e.span(), |g| g.value(e, ty, dst))?;
                }
                _ => self.on(s.span(), |g| g.stmt(s, &mut owned))?,
            }
        }
        self.pop_scope(&owned);
        Ok(())
    }

    fn value(&mut self, e: &Expr, ty: Ty, dst: &Dst) -> R<()> {
        if diverges(e) {
            return self.stmt_expr(e);
        }
        match dst {
            Dst::A => {
                self.expect(e, ty)?;
                self.eval8(e)
            }
            Dst::Pair(p) => {
                self.expect(e, Ty::U16)?;
                self.eval16(e, p)
            }
            Dst::None => self.stmt_expr(e),
        }
    }

    fn stmt(&mut self, s: &Stmt, owned: &mut Vec<(String, u8)>) -> R<()> {
        match s {
            Stmt::Local(l) => self.local(l, owned),
            Stmt::Expr(e, _) => self.stmt_expr(e),
            Stmt::Macro(m) => self.mac(&m.mac),
            Stmt::Item(i) => err(
                i,
                "items inside functions are not supported; move them to the module",
            ),
        }
    }

    fn local(&mut self, l: &syn::Local, owned: &mut Vec<(String, u8)>) -> R<()> {
        let (pat, annotated) = match &l.pat {
            Pat::Type(t) => (&*t.pat, Some(parse_ty(&t.ty)?)),
            p => (p, None),
        };
        let init = l.init.as_ref().map(|i| {
            if let Some((else_token, _)) = &i.diverge {
                return err(else_token, "`let ... else` is not supported");
            }
            Ok(&*i.expr)
        });
        let init = init.transpose()?;
        let (name, mutable) = match pat {
            Pat::Ident(p) => {
                if p.by_ref.is_some() || p.subpat.is_some() {
                    return err(p, "unsupported pattern");
                }
                (p.ident.to_string(), p.mutability.is_some())
            }
            Pat::Wild(_) => {
                if let Some(e) = init {
                    let ty = self.infer(e, annotated)?;
                    self.discard(e, ty)?;
                }
                return Ok(());
            }
            other => return err(other, "patterns other than names are not supported"),
        };
        let ty = match (annotated, init) {
            (Some(t), _) => t,
            (None, Some(e)) => self.infer(e, None)?,
            (None, None) => return err(pat, "give uninitialized variables a type"),
        };
        if matches!(ty, Ty::U32 | Ty::Unit | Ty::Never) {
            return err(
                pat,
                format!(
                    "variables are u8, u16, bool or [u8; N], not `{}`",
                    ty.name()
                ),
            );
        }
        let sym = self.alloc(ty.bytes(), &name);
        if let Some(e) = init {
            self.init_var(&sym, ty, e)?;
        }
        owned.push((sym.clone(), ty.bytes()));
        self.bind(&name, ty, sym, mutable);
        Ok(())
    }

    fn init_var(&mut self, sym: &str, ty: Ty, e: &Expr) -> R<()> {
        match ty {
            Ty::Array(_) => {
                let bytes = self.cx.static_init(e, ty)?;
                for (i, v) in bytes.into_iter().enumerate() {
                    self.store_const(&byte(sym, i as u8), v);
                }
            }
            Ty::U16 => {
                self.expect(e, Ty::U16)?;
                self.eval16(e, sym)?;
            }
            _ => {
                self.expect(e, ty)?;
                if self.konst(e, 8)? == Some(0) {
                    self.op(format!("CLR   {sym}"));
                } else {
                    self.eval8(e)?;
                    self.op(format!("MOVA  {sym}"));
                }
            }
        }
        Ok(())
    }

    fn discard(&mut self, e: &Expr, ty: Ty) -> R<()> {
        match ty {
            Ty::U8 | Ty::Bool => self.eval8(e),
            Ty::U16 => {
                let (_, t) = self.in_pair(e)?;
                self.release(t, 2);
                Ok(())
            }
            _ => self.stmt_expr(e),
        }
    }

    fn stmt_expr(&mut self, e: &Expr) -> R<()> {
        match e {
            Expr::Paren(p) => self.stmt_expr(&p.expr),
            Expr::Assign(a) => self.assign(&a.left, &a.right),
            Expr::Binary(b) if base_op(&b.op).is_some() => self.compound(&b.op, &b.left, &b.right),
            Expr::If(_) | Expr::Match(_) | Expr::Block(_) | Expr::Unsafe(_) => {
                self.flow(e, Ty::Unit, &Dst::None)
            }
            Expr::While(w) => self.while_loop(w),
            Expr::Loop(l) => {
                let (top, brk) = (self.label("loop"), self.label("end"));
                self.enter(
                    &top,
                    Loop {
                        label: l.label.as_ref().map(|l| l.name.ident.to_string()),
                        brk: brk.clone(),
                        cont: top.clone(),
                    },
                );
                self.place(&top);
                self.block(&l.body, Ty::Unit, &Dst::None)?;
                self.jmp(&top);
                self.place(&brk);
                self.loops.pop();
                Ok(())
            }
            Expr::ForLoop(f) => self.for_loop(f),
            Expr::Break(b) => {
                if let Some(v) = &b.expr {
                    return err(v, "`break` with a value is not supported");
                }
                let target = self.find_loop(b.label.as_ref(), b.span())?.brk.clone();
                self.jmp(&target);
                Ok(())
            }
            Expr::Continue(c) => {
                let target = self.find_loop(c.label.as_ref(), c.span())?.cont.clone();
                self.jmp(&target);
                Ok(())
            }
            Expr::Return(r) => {
                let Some(ret) = self.rets.last() else {
                    return err(r, "`return` outside a function");
                };
                let (label, ty, dst, main) = (ret.label.clone(), ret.ty, ret.dst.clone(), ret.main);
                if let Some(v) = &r.expr {
                    if main || dst == Dst::None {
                        return err(v, "this function returns no value");
                    }
                    self.value(v, ty, &dst)?;
                }
                self.jmp(&label);
                Ok(())
            }
            Expr::Call(c) => self.call(c, &Dst::None),
            Expr::MethodCall(m) => self.method(m, &Dst::None),
            Expr::Macro(m) => self.mac(&m.mac),
            other => {
                let ty = self.infer(other, None)?;
                self.discard(other, ty)
            }
        }
    }

    fn find_loop(&self, label: Option<&syn::Lifetime>, at: proc_macro2::Span) -> R<&Loop> {
        let found = match label {
            None => self.loops.last(),
            Some(l) => {
                let name = l.ident.to_string();
                self.loops
                    .iter()
                    .rev()
                    .find(|x| x.label.as_deref() == Some(&name))
            }
        };
        match found {
            Some(l) => Ok(l),
            None => err(at, "not inside a loop"),
        }
    }

    fn assign(&mut self, lhs: &Expr, rhs: &Expr) -> R<()> {
        let lhs = strip(lhs);
        // `x = x op e` becomes `x op= e` where that is shorter.
        if let Expr::Binary(b) = strip(rhs)
            && let (Some(lv), Some(rv)) = (self.var_of(lhs), self.var_of(&b.left))
            && lv.sym == rv.sym
            && is_byte(lv.ty)
        {
            let compound = match b.op {
                BinOp::Add(_) => Some(BinOp::AddAssign(Default::default())),
                BinOp::Sub(_) => Some(BinOp::SubAssign(Default::default())),
                BinOp::BitAnd(_) => Some(BinOp::BitAndAssign(Default::default())),
                BinOp::BitOr(_) => Some(BinOp::BitOrAssign(Default::default())),
                BinOp::BitXor(_) => Some(BinOp::BitXorAssign(Default::default())),
                _ => None,
            };
            if let Some(op) = compound {
                return self.compound(&op, lhs, &b.right);
            }
        }
        match lhs {
            Expr::Path(p) => {
                let Some(v) = self.var_of(lhs) else {
                    return err(lhs, format!("cannot find `{}`", quote_path(&p.path)));
                };
                self.check_mut(&v, lhs)?;
                self.init_var(&v.sym.clone(), v.ty, rhs)
            }
            Expr::Index(ix) => {
                let Some(v) = self.var_of(&ix.expr) else {
                    return err(&ix.expr, "only arrays can be indexed");
                };
                self.check_mut(&v, &ix.expr)?;
                self.expect(rhs, Ty::U8)?;
                if let Some(s) = self.byte_place(lhs)? {
                    return self.init_var(&s, Ty::U8, rhs);
                }
                let (t, tmp) = self.in_reg(rhs)?;
                self.index_address(ix)?;
                self.op(format!("MOV   {t}, A"));
                self.op("MOVA  SFR_INDIR_PORT");
                self.release(tmp, 1);
                Ok(())
            }
            other => err(other, "can only assign to variables and array elements"),
        }
    }

    fn check_mut(&self, v: &Var, at: &Expr) -> R<()> {
        if v.mutable {
            Ok(())
        } else if v.is_static {
            err(
                at,
                "cannot assign to an immutable static; declare it `static mut`",
            )
        } else {
            err(
                at,
                "cannot assign twice to an immutable variable; declare it `let mut`",
            )
        }
    }

    fn compound(&mut self, op: &BinOp, lhs: &Expr, rhs: &Expr) -> R<()> {
        let lhs = strip(lhs);
        let place = self.byte_place(lhs)?;
        if let (Some(reg), Some(v)) = (&place, self.var_of_place(lhs)) {
            self.check_mut(&v, lhs)?;
            self.expect(rhs, if v.ty == Ty::Bool { Ty::Bool } else { Ty::U8 })?;
            let k = self.konst(rhs, 8)?;
            let reg = reg.clone();
            let simple = |g: &mut Self, name: &str| -> R<()> {
                match k {
                    Some(k) => g.op(format!("MOVL  {k}")),
                    None => g.eval8(rhs)?,
                }
                g.op(format!("{name:<5} {reg}, F"));
                Ok(())
            };
            match op {
                BinOp::AddAssign(_) if k == Some(1) => self.op(format!("INC   {reg}")),
                BinOp::SubAssign(_) if k == Some(1) => self.op(format!("DEC   {reg}")),
                BinOp::AddAssign(_) | BinOp::SubAssign(_) if k == Some(0) => {}
                BinOp::AddAssign(_) => simple(self, "ADD")?,
                BinOp::SubAssign(_) => simple(self, "SUB")?,
                BinOp::BitOrAssign(_) if k.is_some_and(|k| k.count_ones() == 1) => {
                    self.op(format!("BS    {reg}, {}", k.unwrap().trailing_zeros()))
                }
                BinOp::BitAndAssign(_) if k.is_some_and(|k| k.count_ones() == 7) => self.op(
                    format!("BC    {reg}, {}", (!k.unwrap() & 0xff).trailing_zeros()),
                ),
                BinOp::BitXorAssign(_) | BinOp::BitOrAssign(_) | BinOp::BitAndAssign(_) => {
                    let name = match op {
                        BinOp::BitXorAssign(_) => "XOR",
                        BinOp::BitOrAssign(_) => "IOR",
                        _ => "AND",
                    };
                    simple(self, name)?
                }
                BinOp::ShlAssign(_) | BinOp::ShrAssign(_) if k.is_some() => {
                    let n = k.unwrap();
                    if n >= 8 {
                        self.op(format!("CLR   {reg}"));
                    } else {
                        for _ in 0..n {
                            self.op(format!("BC    {STATUS}, SB_FLAG_C"));
                            let r = if matches!(op, BinOp::ShlAssign(_)) {
                                "RCL"
                            } else {
                                "RCR"
                            };
                            self.op(format!("{r}   {reg}"));
                        }
                    }
                }
                _ => return self.desugar(op, lhs, rhs),
            }
            return Ok(());
        }
        self.desugar(op, lhs, rhs)
    }

    fn var_of_place(&self, e: &Expr) -> Option<Var> {
        match strip(e) {
            Expr::Index(ix) => self.var_of(&ix.expr),
            other => self.var_of(other),
        }
    }

    /// `x op= e` as `x = x op e`.
    fn desugar(&mut self, op: &BinOp, lhs: &Expr, rhs: &Expr) -> R<()> {
        let b = Expr::Binary(syn::ExprBinary {
            attrs: Vec::new(),
            left: Box::new(lhs.clone()),
            op: base_op(op).unwrap(),
            right: Box::new(rhs.clone()),
        });
        match self.var_of_place(lhs) {
            Some(v) if v.ty == Ty::U16 => {
                self.check_mut(&v, lhs)?;
                self.expect(rhs, Ty::U16)?;
                self.eval16(&b, &v.sym)
            }
            _ => {
                // Avoid re-entering the `x = x op e` shortcut.
                let place = lhs.clone();
                match strip(&place) {
                    Expr::Index(_) => self.assign(&place, &b),
                    _ => {
                        let Some(v) = self.var_of(&place) else {
                            return err(lhs, "can only assign to variables and array elements");
                        };
                        self.check_mut(&v, lhs)?;
                        self.eval8(&b)?;
                        self.op(format!("MOVA  {}", v.sym));
                        Ok(())
                    }
                }
            }
        }
    }

    // ----- control flow ---------------------------------------------------

    fn flow(&mut self, e: &Expr, ty: Ty, dst: &Dst) -> R<()> {
        match strip(e) {
            Expr::Block(b) => {
                if let Some(l) = &b.label {
                    return err(l, "labeled blocks are not supported");
                }
                self.block(&b.block, ty, dst)
            }
            Expr::Unsafe(b) => self.block(&b.block, ty, dst),
            Expr::If(i) => self.if_expr(i, ty, dst),
            Expr::Match(m) => self.match_expr(m, ty, dst),
            other => self.value(other, ty, dst),
        }
    }

    fn if_expr(&mut self, i: &syn::ExprIf, ty: Ty, dst: &Dst) -> R<()> {
        if *dst != Dst::None && i.else_branch.is_none() {
            return err(i, "`if` without `else` has no value");
        }
        let (other, end) = (self.label("else"), self.label("fi"));
        let equal = i.attrs.iter().find(|a| a.path().is_ident("equal_time"));
        let pads = equal.map(|attr| self.equal(attr, i.else_branch.is_some(), &other, &end));
        let mut owned = Vec::new();
        self.push_scope();
        if let Expr::Let(l) = &*i.cond {
            self.try_recv_let(l, &other, &mut owned)?;
        } else {
            self.cond(&i.cond, &other, false)?;
        }
        if let Some((_, side)) = &pads {
            self.place(side);
        }
        self.block(&i.then_branch, ty, dst)?;
        self.pop_scope(&owned);
        if let Some((pads, _)) = pads {
            self.pad(pads[0], dst, &i.cond)?;
            self.jmp(&end);
            self.place(&other);
            if let Some((_, e)) = &i.else_branch {
                self.on(e.span(), |g| g.flow(e, ty, dst))?;
            }
            self.pad(pads[1], dst, &i.cond)?;
            self.place(&end);
            return Ok(());
        }
        if let Some((_, e)) = &i.else_branch {
            if !i
                .then_branch
                .stmts
                .last()
                .is_some_and(|s| matches!(s, Stmt::Expr(e, _) if diverges(e)))
            {
                self.jmp(&end);
            }
            self.place(&other);
            self.on(e.span(), |g| g.flow(e, ty, dst))?;
        } else {
            self.place(&other);
        }
        self.place(&end);
        Ok(())
    }

    /// Start an `if` whose sides take the same time. Returns what to add to
    /// each side, and the label of the first one.
    fn equal(
        &mut self,
        attr: &syn::Attribute,
        both: bool,
        other: &str,
        end: &str,
    ) -> ([u64; 2], String) {
        let (start, side) = (self.label("if"), self.label("then"));
        self.place(&start);
        let n = self.cx.equals.len();
        self.cx.equals.push(crate::Equal {
            at: attr.span(),
            start,
            sides: [side.clone(), other.into()],
            end: end.into(),
        });
        // A side without code has a clock of its own, to tell it from the end.
        let first = [0, u64::from(!both)];
        if n == self.cx.pads.len() {
            self.cx.pads.push(first);
        }
        (self.cx.pads[n], side)
    }
    /// Wait without a change to a result in `A`.
    fn pad(&mut self, clocks: u64, dst: &Dst, at: &Expr) -> R<()> {
        if *dst == Dst::None {
            return self.delay(clocks, at);
        }
        if clocks > 32 {
            return err(
                at,
                "the sides differ by more than 32 clocks. Set a variable in each side instead of using the value of the `if`",
            );
        }
        for _ in 0..clocks / 2 {
            let l = self.label("d");
            self.raw(format!("JMP   {l}"));
            self.place(&l);
        }
        if clocks % 2 == 1 {
            self.raw("NOP");
        }
        Ok(())
    }

    /// `let Some(x) = host::try_recv()`: jump to `none` without a command,
    /// otherwise bind `x` to it.
    fn try_recv_let(
        &mut self,
        l: &syn::ExprLet,
        none: &str,
        owned: &mut Vec<(String, u8)>,
    ) -> R<()> {
        let ok = matches!(strip(&l.expr), Expr::Call(c) if self.intrinsic(&c.func).as_deref() == Some("host::try_recv"));
        if !ok {
            return err(
                l,
                "`if let`/`while let` work with `Some(x) = host::try_recv()`",
            );
        }
        let Pat::TupleStruct(ts) = &*l.pat else {
            return err(&l.pat, "expected `Some(x)`");
        };
        if ts.path.segments.last().is_none_or(|s| s.ident != "Some") || ts.elems.len() != 1 {
            return err(&l.pat, "expected `Some(x)`");
        }
        self.op("BTSS  SFR_SYS_CFG, SB_DATA_MW_SR");
        self.jmp(none);
        match &ts.elems[0] {
            Pat::Ident(p) => {
                let sym = self.alloc(1, &p.ident.to_string());
                self.op("MOV   SFR_CTRL_WR, A");
                self.op(format!("MOVA  {sym}"));
                owned.push((sym.clone(), 1));
                self.bind(&p.ident.to_string(), Ty::U8, sym, p.mutability.is_some());
            }
            Pat::Wild(_) => self.op("MOV   SFR_CTRL_WR, A"),
            other => return err(other, "expected a name or `_`"),
        }
        Ok(())
    }

    fn while_loop(&mut self, w: &syn::ExprWhile) -> R<()> {
        let (top, brk) = (self.label("while"), self.label("wend"));
        self.enter(
            &top,
            Loop {
                label: w.label.as_ref().map(|l| l.name.ident.to_string()),
                brk: brk.clone(),
                cont: top.clone(),
            },
        );
        self.place(&top);
        let mut owned = Vec::new();
        self.push_scope();
        if let Expr::Let(l) = &*w.cond {
            self.try_recv_let(l, &brk, &mut owned)?;
        } else {
            self.cond(&w.cond, &brk, false)?;
        }
        self.block(&w.body, Ty::Unit, &Dst::None)?;
        self.pop_scope(&owned);
        self.jmp(&top);
        self.place(&brk);
        self.loops.pop();
        Ok(())
    }

    fn for_loop(&mut self, f: &syn::ExprForLoop) -> R<()> {
        let Expr::Range(range) = strip(&f.expr) else {
            return err(&f.expr, "`for` loops iterate over ranges `a..b` or `a..=b`");
        };
        let (Some(start), Some(end)) = (&range.start, &range.end) else {
            return err(range, "ranges need both ends");
        };
        let inclusive = matches!(range.limits, syn::RangeLimits::Closed(_));
        let ty = self.operand_types(start, end, None)?;
        if !matches!(ty, Ty::U8 | Ty::U16) {
            return err(range, "ranges are u8 or u16");
        }
        let name = match &*f.pat {
            Pat::Ident(p) => Some(p.ident.to_string()),
            Pat::Wild(_) => None,
            other => return err(other, "expected a name or `_`"),
        };
        let label = f.label.as_ref().map(|l| l.name.ident.to_string());
        let (top, cont, brk) = (self.label("for"), self.label("next"), self.label("rof"));
        let (ks, ke) = (self.konst(start, 16)?, self.konst(end, 16)?);
        // `for _ in a..b` with constant bounds: a DECSZ counter.
        if let (None, Some(a), Some(b)) = (&name, ks, ke) {
            let count = if inclusive { b - a + 1 } else { b - a };
            if count <= 0 {
                return Ok(());
            }
            if count <= 256 {
                let t = self.temp();
                self.store_const(&t, (count & 0xff) as u8);
                if count == 256 {
                    // CLR leaves 0: DECSZ counts 256 passes.
                }
                self.enter(
                    &top,
                    Loop {
                        label,
                        brk: brk.clone(),
                        cont: cont.clone(),
                    },
                );
                self.place(&top);
                self.block(&f.body, Ty::Unit, &Dst::None)?;
                self.place(&cont);
                self.op(format!("DECSZ {t}"));
                self.jmp(&top);
                self.place(&brk);
                self.loops.pop();
                self.free(&t, 1);
                return Ok(());
            }
        }
        // `for _ in 0..n` with a u8 `n`: the same counter, skipped when n is 0.
        if let (None, Some(0), None, false, Ty::U8) = (&name, ks, ke, inclusive, ty) {
            let t = self.temp();
            self.eval8(end)?;
            self.op(format!("MOVA  {t}"));
            self.op(format!("MOV   {t}, F"));
            self.jflag("Z", true, &brk);
            self.enter(
                &top,
                Loop {
                    label,
                    brk: brk.clone(),
                    cont: cont.clone(),
                },
            );
            self.place(&top);
            self.block(&f.body, Ty::Unit, &Dst::None)?;
            self.place(&cont);
            self.op(format!("DECSZ {t}"));
            self.jmp(&top);
            self.place(&brk);
            self.loops.pop();
            self.free(&t, 1);
            return Ok(());
        }
        let i = self.alloc(ty.bytes(), name.as_deref().unwrap_or("i"));
        let hidden_i = format!("__for_{i}");
        let hidden_end = format!("__end_{i}");
        let end_sym = match ke {
            Some(_) => None,
            None => {
                let s = self.alloc(ty.bytes(), "end");
                self.init_var(&s, ty, end)?;
                Some(s)
            }
        };
        self.init_var(&i, ty, start)?;
        self.push_scope();
        self.bind(&hidden_i, ty, i.clone(), true);
        let end_expr: Expr = match (&end_sym, ke) {
            (Some(s), _) => {
                self.bind(&hidden_end, ty, s.clone(), false);
                syn::parse_str(&hidden_end).unwrap()
            }
            (None, Some(k)) => syn::parse_str(&format!("{k}")).unwrap(),
            _ => unreachable!(),
        };
        let iv: Expr = syn::parse_str(&hidden_i).unwrap();
        let mk = |op: &str| -> Expr {
            syn::parse_str(&format!(
                "{} {op} {}",
                quote_expr(&iv),
                quote_expr(&end_expr)
            ))
            .unwrap()
        };
        if inclusive {
            self.cond(&mk("<="), &brk, false)?;
        }
        self.enter(
            &top,
            Loop {
                label,
                brk: brk.clone(),
                cont: cont.clone(),
            },
        );
        self.place(&top);
        if !inclusive {
            self.cond(&mk("<"), &brk, false)?;
        }
        self.push_scope();
        if let Some(n) = &name {
            self.bind(n, ty, i.clone(), false);
        }
        self.block(&f.body, Ty::Unit, &Dst::None)?;
        self.pop_scope(&[]);
        self.place(&cont);
        if inclusive {
            self.cond(&mk("=="), &brk, true)?;
        }
        let one: Expr = syn::parse_str("1").unwrap();
        self.compound(&BinOp::AddAssign(Default::default()), &iv, &one)?;
        self.jmp(&top);
        self.place(&brk);
        self.loops.pop();
        self.pop_scope(&[]);
        if let Some(s) = end_sym {
            self.free(&s, ty.bytes());
        }
        self.free(&i, ty.bytes());
        Ok(())
    }

    fn match_expr(&mut self, m: &syn::ExprMatch, ty: Ty, dst: &Dst) -> R<()> {
        let st = self.infer(&m.expr, None)?;
        if !is_byte(st) {
            return err(&m.expr, "`match` works on u8 and bool values");
        }
        let binds = m.arms.iter().any(|a| matches!(&a.pat, Pat::Ident(p) if !self.cx.consts.contains_key(&p.ident.to_string())));
        self.eval8(&m.expr)?;
        let t = binds.then(|| self.temp());
        if let Some(t) = &t {
            self.op(format!("MOVA  {t}"));
        }
        let end = self.label("hctam");
        let mut mask: u8 = 0;
        let mut bodies = Vec::new();
        let mut default = false;
        for arm in &m.arms {
            if let Some((_, g)) = &arm.guard {
                return err(g, "match guards are not supported; test inside the arm");
            }
            let body = self.label("arm");
            let mut alts = Vec::new();
            self.patterns(&arm.pat, &mut alts)?;
            for alt in alts {
                match alt {
                    Alt::Value(k) => {
                        self.op(format!("XORL  {}", mask ^ k));
                        mask = k;
                        self.jflag("Z", true, &body);
                    }
                    Alt::Range(lo, hi) => {
                        if mask != 0 {
                            self.op(format!("XORL  {mask}"));
                            mask = 0;
                        }
                        let next = self.label("nr");
                        if lo > 0 {
                            self.op(format!("CMPL  {}", lo - 1));
                            self.jflag("C", false, &next);
                        }
                        self.op(format!("CMPL  {hi}"));
                        self.jflag("C", false, &body);
                        self.place(&next);
                    }
                    Alt::Any => {
                        self.jmp(&body);
                        default = true;
                    }
                }
            }
            let bind = match &arm.pat {
                Pat::Ident(p) if !self.cx.consts.contains_key(&p.ident.to_string()) => {
                    Some(p.ident.to_string())
                }
                _ => None,
            };
            bodies.push((body, bind, &arm.body));
            if default {
                break;
            }
        }
        if !default {
            if *dst != Dst::None {
                return err(m, "a `match` with a value needs a `_` arm");
            }
            self.jmp(&end);
        }
        for (label, bind, body) in bodies {
            self.place(&label);
            self.push_scope();
            if let (Some(n), Some(t)) = (bind, &t) {
                self.bind(&n, st, t.clone(), false);
            }
            self.on(body.span(), |g| g.flow(body, ty, dst))?;
            self.pop_scope(&[]);
            if !diverges(body) {
                self.jmp(&end);
            }
        }
        self.place(&end);
        if let Some(t) = t {
            self.free(&t, 1);
        }
        Ok(())
    }

    fn patterns(&self, p: &Pat, out: &mut Vec<Alt>) -> R<()> {
        let value = |e: &Expr| -> R<u8> {
            match self.cx.const_eval(e, 8)? {
                Some(v @ 0..=255) => Ok(v as u8),
                _ => err(e, "patterns are constants 0..=255"),
            }
        };
        match p {
            Pat::Or(o) => {
                for c in &o.cases {
                    self.patterns(c, out)?;
                }
            }
            Pat::Wild(_) => out.push(Alt::Any),
            Pat::Ident(i) => {
                if let Some((at, _)) = &i.subpat {
                    return err(
                        at,
                        "`name @ pattern` is not supported; match the pattern and use the scrutinee",
                    );
                }
                if let Some((_, v)) = self.cx.consts.get(&i.ident.to_string()) {
                    out.push(Alt::Value(*v as u8));
                } else {
                    out.push(Alt::Any);
                }
            }
            Pat::Lit(l) => out.push(Alt::Value(value(&Expr::Lit(l.clone()))?)),
            Pat::Path(pp) => out.push(Alt::Value(value(&Expr::Path(pp.clone()))?)),
            Pat::Range(r) => {
                let lo = r.start.as_ref().map(|e| value(e)).transpose()?.unwrap_or(0);
                let hi = match (&r.end, &r.limits) {
                    (None, _) => 255,
                    (Some(e), syn::RangeLimits::Closed(_)) => value(e)?,
                    (Some(e), syn::RangeLimits::HalfOpen(_)) => match value(e)? {
                        0 => return err(e, "empty range"),
                        v => v - 1,
                    },
                };
                if lo > hi {
                    return err(r, "empty range");
                }
                out.push(Alt::Range(lo, hi));
            }
            Pat::Paren(pp) => self.patterns(&pp.pat, out)?,
            other => return err(other, "unsupported pattern"),
        }
        Ok(())
    }

    // ----- calls -----------------------------------------------------------

    fn args(&self, c: &syn::ExprCall, n: usize) -> R<()> {
        if c.args.len() != n {
            return err(
                c,
                format!("expected {n} argument(s), found {}", c.args.len()),
            );
        }
        Ok(())
    }

    fn byte_result(&self, dst: &Dst, at: proc_macro2::Span) -> R<()> {
        if let Dst::Pair(_) = dst {
            return err(at, "expected `u16`, found a byte value");
        }
        Ok(())
    }

    fn call(&mut self, c: &syn::ExprCall, dst: &Dst) -> R<()> {
        if let Some(name) = self.user_fn(&c.func) {
            return self.call_user(&name, c, dst);
        }
        let Some(name) = self.intrinsic(&c.func) else {
            return err(&c.func, self.unknown_fn(&c.func));
        };
        let a = |i: usize| &c.args[i];
        match name.as_str() {
            "delay_cycles" | "delay_us" | "delay_ns" | "delay_ms" => {
                self.args(c, 1)?;
                let hz = u64::from(self.cx.options.clock_hz);
                if let Some(n) = self.cx.const_eval(a(0), 64)? {
                    if n < 0 {
                        return err(a(0), "delays are positive");
                    }
                    let n = n as u64;
                    let cycles = match name.as_str() {
                        "delay_cycles" => n,
                        "delay_us" => (n * hz + 500_000) / 1_000_000,
                        "delay_ns" => (n * hz + 500_000_000) / 1_000_000_000,
                        _ => (n * hz + 500) / 1000,
                    };
                    self.delay(cycles, a(0))?;
                } else if name == "delay_us" {
                    self.runtime_delay_us(a(0))?;
                } else {
                    return err(
                        a(0),
                        format!("`{name}` takes a constant; `delay_us` also takes a variable"),
                    );
                }
            }
            "nop" => self.op("NOP"),
            "sleep" => self.op("SLEEP"),
            "host::recv" => {
                self.byte_result(dst, c.span())?;
                self.op("WAITB WB_DATA_MW_SR_1");
                self.op("MOV   SFR_CTRL_WR, A");
            }
            "host::try_recv" => {
                return err(c, "use `if let Some(x) = host::try_recv()` or `while let`");
            }
            "host::send" | "host::reply" => {
                self.args(c, 1)?;
                self.expect(a(0), Ty::U8)?;
                self.eval8(a(0))?;
                self.op("MOVA  SFR_CTRL_RD");
                self.op("BS    SFR_SYS_CFG, SB_INT_REQ");
                if name == "host::reply" {
                    self.op("WAITB WB_DATA_SW_MR_0");
                    self.op("BC    SFR_SYS_CFG, SB_INT_REQ");
                }
            }
            "host::wait_read" => self.op("WAITB WB_DATA_SW_MR_0"),
            "host::interrupt" => self.op("BS    SFR_SYS_CFG, SB_INT_REQ"),
            "host::clear_interrupt" => self.op("BC    SFR_SYS_CFG, SB_INT_REQ"),
            "host::command_pending" | "host::reply_pending" | "host::config_bit" | "sfr::bit" => {
                self.byte_result(dst, c.span())?;
                self.materialize(&Expr::Call(c.clone()))?;
            }
            "host::exchange" => {
                self.byte_result(dst, c.span())?;
                self.op("MOV   SFR_DATA_EXCH, A");
            }
            "host::set_exchange" => {
                self.args(c, 1)?;
                self.expect(a(0), Ty::U8)?;
                self.eval8(a(0))?;
                self.op("MOVA  SFR_DATA_EXCH");
            }
            "sfr::read" => {
                self.args(c, 1)?;
                self.byte_result(dst, c.span())?;
                let r = self.sfr_operand(a(0))?;
                self.op(format!("MOV   {r}, A"));
            }
            "sfr::write" => {
                self.args(c, 2)?;
                let r = self.sfr_operand(a(0))?;
                self.expect(a(1), Ty::U8)?;
                if self.konst(a(1), 8)? == Some(0) {
                    self.op(format!("CLR   {r}"));
                } else {
                    self.eval8(a(1))?;
                    self.op(format!("MOVA  {r}"));
                }
            }
            "sfr::set_bit" | "sfr::clear_bit" => {
                self.args(c, 2)?;
                let r = self.sfr_operand(a(0))?;
                let b = self.bit_operand(a(1))?;
                let op = if name == "sfr::set_bit" { "BS" } else { "BC" };
                self.op(format!("{op:<5} {r}, {b}"));
            }
            "sram::read" => {
                self.args(c, 1)?;
                let Dst::Pair(d) = dst else {
                    if *dst == Dst::None {
                        return Ok(());
                    }
                    return err(c, "`sram::read` returns u16");
                };
                self.expect(a(0), Ty::U16)?;
                let (p, t) = self.in_pair(a(0))?;
                self.op(format!("MOV   {p}, A"));
                self.op("MOVA  SFR_INDIR_ADDR");
                self.op(format!("MOV   {}, A", byte(&p, 1)));
                self.op("RDCODE");
                self.op(format!("MOVA  {d}"));
                self.op("MOV   SFR_INDIR_ADDR, A");
                self.op(format!("MOVA  {}", byte(d, 1)));
                self.release(t, 2);
            }
            "u8::from" => {
                self.args(c, 1)?;
                self.byte_result(dst, c.span())?;
                self.eval8(a(0))?;
            }
            "u16::from" => {
                self.args(c, 1)?;
                if let Dst::Pair(d) = dst {
                    self.widen(a(0), &d.clone())?;
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn contains_call(&self, e: &Expr) -> bool {
        struct V<'a>(&'a std::collections::HashMap<String, crate::Func>, bool);
        impl<'ast> syn::visit::Visit<'ast> for V<'_> {
            fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
                if let Expr::Path(p) = &*c.func
                    && p.path
                        .get_ident()
                        .is_some_and(|i| self.0.contains_key(&i.to_string()))
                {
                    self.1 = true;
                }
                syn::visit::visit_expr_call(self, c);
            }
        }
        let mut v = V(&self.cx.fns, false);
        syn::visit::Visit::visit_expr(&mut v, e);
        v.1
    }

    fn call_user(&mut self, name: &str, c: &syn::ExprCall, dst: &Dst) -> R<()> {
        let f = &self.cx.fns[name];
        let (params, ret, inline) = (f.params.clone(), f.ret, f.inline);
        if f.command {
            return self.call_command(name, c, inline);
        }
        if c.args.len() != params.len() {
            return err(
                c,
                format!(
                    "`{name}` takes {} argument(s), found {}",
                    params.len(),
                    c.args.len()
                ),
            );
        }
        for (arg, (_, ty, _)) in c.args.iter().zip(&params) {
            self.expect(arg, *ty)?;
        }
        match (dst, ret) {
            (Dst::A, Ty::U8 | Ty::Bool | Ty::Never)
            | (Dst::Pair(_), Ty::U16 | Ty::Never)
            | (Dst::None, _) => {}
            _ => return err(c, format!("`{name}` returns `{}`", ret.name())),
        }
        if inline {
            return self.call_inline(name, c, dst);
        }
        let (syms, ret_sym) = self.cx.abi(name);
        // Arguments that call functions go through temporaries: a sibling
        // callee's frame may overlap this one's parameters.
        let staged = c.args.iter().any(|a| self.contains_call(a));
        let mut temps = Vec::new();
        for (arg, (_, ty, _)) in c.args.iter().zip(&params) {
            let target = if staged {
                let t = self.alloc(ty.bytes(), "arg");
                temps.push((t.clone(), *ty));
                t
            } else {
                syms[temps.len()].clone()
            };
            if !staged {
                temps.push((target.clone(), *ty));
            }
            self.init_var(&target, *ty, arg)?;
        }
        if staged {
            for (i, (t, ty)) in temps.iter().enumerate() {
                if *ty == Ty::U16 {
                    self.copy16(t, &syms[i]);
                } else {
                    self.op(format!("MOV   {t}, A"));
                    self.op(format!("MOVA  {}", syms[i]));
                }
            }
            for (t, ty) in &temps {
                self.free(t, ty.bytes());
            }
        }
        let label = self.cx.fn_label(name);
        self.op(format!("CALL  {label}"));
        self.calls.insert(name.into());
        if let (Dst::Pair(d), Some(r)) = (dst, ret_sym) {
            self.copy16(&r, &d.clone());
        }
        Ok(())
    }

    /// Only `host::poll` and `host::serve` do. The host wrote the arguments.
    fn call_command(&mut self, name: &str, c: &syn::ExprCall, inline: bool) -> R<()> {
        if self.owner != crate::host::SERVE && self.inline_of.as_deref() != Some(crate::host::SERVE)
        {
            return err(
                c,
                format!(
                    "only the host calls the command `{name}`. Put what both need in another function"
                ),
            );
        }
        if inline {
            let f = &self.cx.fns[name];
            let params = f.params.clone();
            let mut_params = f.mut_params.clone();
            let (syms, ret) = self.cx.abi(name);
            let bound = params.into_iter().zip(syms).zip(mut_params);
            let bound = bound.map(|(((p, ty, _), sym), m)| (p, ty, sym, m));
            let dst = ret.map_or(Dst::None, Dst::Pair);
            return self.inlined(name, bound.collect(), Vec::new(), &dst);
        }
        let label = self.cx.fn_label(name);
        self.op(format!("CALL  {label}"));
        self.calls.insert(name.into());
        Ok(())
    }

    fn call_inline(&mut self, name: &str, c: &syn::ExprCall, dst: &Dst) -> R<()> {
        if self.inline_depth > 16 {
            return err(c, "#[inline] functions nest too deeply");
        }
        let f = &self.cx.fns[name];
        let params = f.params.clone();
        let mut_params = f.mut_params.clone();
        let mut owned = Vec::new();
        let mut bound = Vec::new();
        for ((arg, (p, ty, _)), m) in c.args.iter().zip(&params).zip(&mut_params) {
            let sym = self.alloc(ty.bytes(), &format!("{name}_{p}"));
            self.init_var(&sym, *ty, arg)?;
            owned.push((sym.clone(), ty.bytes()));
            bound.push((p.clone(), *ty, sym, *m));
        }
        self.inlined(name, bound, owned, dst)
    }

    /// The body of `name`, with its parameters `bound` to registers.
    fn inlined(
        &mut self,
        name: &str,
        bound: Vec<(String, Ty, String, bool)>,
        mut owned: Vec<(String, u8)>,
        dst: &Dst,
    ) -> R<()> {
        let f = &self.cx.fns[name];
        let (ret, block) = (f.ret, f.item.block.clone());
        // The body sees only its parameters and the statics.
        let saved_scopes = std::mem::replace(&mut self.scopes, vec![Vec::new()]);
        let saved_loops = std::mem::take(&mut self.loops);
        for (p, ty, sym, m) in bound {
            self.bind(&p, ty, sym, m);
        }
        let label = self.label(&format!("{name}_x"));
        let inner = match (dst, ret) {
            (Dst::None, Ty::U16) => {
                let t = self.alloc(2, "ret");
                owned.push((t.clone(), 2));
                Dst::Pair(t)
            }
            (Dst::None, Ty::U8 | Ty::Bool) => Dst::A,
            _ => dst.clone(),
        };
        self.rets.push(Ret {
            label: label.clone(),
            ty: ret,
            dst: inner.clone(),
            main: false,
        });
        self.inline_depth += 1;
        let outer = self.inline_of.replace(name.to_owned());
        let r = self.block(&block, ret, &inner);
        self.inline_of = outer;
        self.inline_depth -= 1;
        self.rets.pop();
        self.scopes = saved_scopes;
        self.loops = saved_loops;
        r?;
        self.place(&label);
        for (s, n) in owned {
            self.free(&s, n);
        }
        Ok(())
    }

    fn method(&mut self, m: &syn::ExprMethodCall, dst: &Dst) -> R<()> {
        let method = m.method.to_string();
        if let Some(p) = self.pin(&m.receiver) {
            return self.pin_method(p, &method, m, dst);
        }
        match method.as_str() {
            "wrapping_add" | "wrapping_sub" | "wrapping_mul" => {
                if m.args.len() != 1 {
                    return err(m, "expected 1 argument");
                }
                let op = match method.as_str() {
                    "wrapping_add" => "+",
                    "wrapping_sub" => "-",
                    _ => "*",
                };
                let e: Expr = syn::parse_str(&format!(
                    "({}) {op} ({})",
                    quote_expr(&m.receiver),
                    quote_expr(&m.args[0])
                ))
                .map_err(|_| syn::Error::new(m.span(), "unsupported operands"))?;
                let e = respan(e, m.span());
                match dst {
                    Dst::A => self.eval8(&e),
                    Dst::Pair(p) => self.eval16(&e, &p.clone()),
                    Dst::None => Ok(()),
                }
            }
            _ => err(
                &m.method,
                format!(
                    "unknown method `{method}`; pins IO0/IO1 have methods, values have wrapping_add/sub/mul"
                ),
            ),
        }
    }

    fn input_with_pull_up(&self, p: u8, m: &syn::ExprMethodCall) -> R<()> {
        let pin = usize::from(p);
        if self.cx.pulled[pin] && self.cx.outputs[pin] {
            return err(
                m,
                format!(
                    "IO{p} can't be an output and have a pull-up, because only an input has one on this chip; leave out set_pull_up and put a resistor of 4.7k from the pin to 3.3 V"
                ),
            );
        }
        Ok(())
    }

    fn pin_method(&mut self, p: u8, method: &str, m: &syn::ExprMethodCall, dst: &Dst) -> R<()> {
        let want = |n: usize| -> R<()> {
            if m.args.len() != n {
                return err(m, format!("`{method}` takes {n} argument(s)"));
            }
            Ok(())
        };
        let out = sfr::io::OUT0 + p;
        match method {
            "set_output" | "set_input" => {
                want(0)?;
                if method == "set_output" {
                    self.cx.outputs[usize::from(p)] = true;
                    self.input_with_pull_up(p, m)?;
                }
                let op = if method == "set_output" { "BS" } else { "BC" };
                self.op(format!("{op:<5} SFR_PORT_DIR, SB_PORT_DIR{p}"));
            }
            "set_high" | "set_low" => {
                want(0)?;
                let op = if method == "set_high" { "BS" } else { "BC" };
                self.op(format!("{op:<5} SFR_PORT_IO, SB_PORT_OUT{p}"));
            }
            "toggle" => {
                want(0)?;
                self.op(format!("MOVL  {}", 1u8 << out));
                self.op("XOR   SFR_PORT_IO, F");
            }
            "set" => {
                want(1)?;
                self.set_output_bit(&m.args[0], p)?;
            }
            "set_pull_up" => {
                want(1)?;
                if self.konst(&m.args[0], 8)? != Some(1) {
                    return err(
                        &m.args[0],
                        "write `true`; the main processor turns the pull-up on when the program starts, and it stays on",
                    );
                }
                self.cx.pulled[usize::from(p)] = true;
                self.input_with_pull_up(p, m)?;
                self.op(format!("BS    SFR_PORT_DIR, SB_PORT_PU{p}"));
            }
            "is_high" | "is_low" => {
                want(0)?;
                self.byte_result(dst, m.span())?;
                self.materialize(&Expr::MethodCall(m.clone()))?;
            }
            "wait_high" | "wait_low" => {
                want(0)?;
                let l = self.label("wait");
                self.place(&l);
                self.raw(format!(
                    "{}  SFR_PORT_IO, SB_PORT_IN{p}",
                    if method == "wait_high" {
                        "BTSS"
                    } else {
                        "BTSC"
                    }
                ));
                self.raw(format!("JMP   {l}"));
            }
            "wait_rise" | "wait_fall" => {
                want(0)?;
                if p != 0 {
                    return err(m, "only IO0 has edge waits; use wait_high/wait_low on IO1");
                }
                let w = if method == "wait_rise" {
                    "WB_PORT_I0_RISE"
                } else {
                    "WB_PORT_I0_FALL"
                };
                self.op(format!("WAITB {w}"));
            }
            _ => {
                return err(
                    &m.method,
                    format!(
                        "unknown pin method `{method}`; pins have set_output, set_input, set_pull_up, set_high, set_low, set, toggle, is_high, is_low, wait_high, wait_low, wait_rise, wait_fall"
                    ),
                );
            }
        }
        Ok(())
    }

    /// Drive IO`p` to `value` with one write: `BP1F` copies a bit of
    /// `SFR_INDIR_ADDR` to the pin, so the edge lands on the same clock
    /// whatever the value.
    fn set_output_bit(&mut self, v: &Expr, p: u8) -> R<()> {
        self.expect(v, Ty::Bool)?;
        if let Some(k) = self.konst(v, 8)? {
            let op = if k != 0 { "BS" } else { "BC" };
            self.op(format!("{op:<5} SFR_PORT_IO, SB_PORT_OUT{p}"));
            return Ok(());
        }
        let bit = match self.bit_test(v)? {
            Some((reg, bit, pol)) => {
                self.op(format!("MOV   {reg}, A"));
                if !pol {
                    self.op(format!("XORL  {}", 1u8 << bit));
                }
                bit
            }
            None => {
                self.eval8(v)?;
                0
            }
        };
        self.op("MOVA  SFR_INDIR_ADDR");
        self.op(format!("BP1F  BO_PORT_OUT{p}, {bit}"));
        Ok(())
    }

    // ----- delays and inline assembly ------------------------------------

    fn delay(&mut self, cycles: u64, at: &Expr) -> R<()> {
        if cycles > delay::MAX {
            return err(
                at,
                format!(
                    "{cycles} clocks is too long for one delay (at most {}); loop around a shorter one",
                    delay::MAX
                ),
            );
        }
        for piece in delay::plan(cycles) {
            let counters: Vec<String> = (0..piece.counters()).map(|_| self.temp()).collect();
            match piece {
                delay::Piece::Pad(n) => {
                    for _ in 0..n / 2 {
                        let l = self.label("d");
                        self.raw(format!("JMP   {l}"));
                        self.place(&l);
                    }
                    if n % 2 == 1 {
                        self.raw("NOP");
                    }
                }
                delay::Piece::Loop1(k) => self.delay_loop(&counters[0], k, |_| {}),
                delay::Piece::Loop2(a, b) => {
                    let inner = counters[1].clone();
                    self.delay_loop(&counters[0], a, |g| g.delay_loop(&inner, b, |_| {}));
                }
                delay::Piece::Loop3(c, a, b) => {
                    let (mid, inner) = (counters[1].clone(), counters[2].clone());
                    self.delay_loop(&counters[0], c, |g| {
                        g.delay_loop(&mid, a, |g| g.delay_loop(&inner, b, |_| {}))
                    });
                }
            }
            for c in counters {
                self.free(&c, 1);
            }
        }
        Ok(())
    }

    fn delay_loop(&mut self, counter: &str, passes: u16, body: impl FnOnce(&mut Self)) {
        self.raw(format!("MOVL  {}", passes & 0xff));
        self.raw(format!("MOVA  {counter}"));
        let l = self.label("dl");
        self.place(&l);
        body(self);
        self.raw(format!("DECSZ {counter}"));
        self.raw(format!("JMP   {l}"));
    }

    /// `delay_us(n)` for a variable `n`: one clock-exact microsecond per pass.
    fn runtime_delay_us(&mut self, e: &Expr) -> R<()> {
        let per = u64::from(self.cx.options.clock_hz) / 1_000_000;
        let ty = self.infer(e, None)?;
        let (top, end) = (self.label("us"), self.label("usx"));
        match ty {
            Ty::U8 => {
                let t = self.temp();
                self.eval8(e)?;
                self.op(format!("MOVA  {t}"));
                // Skip-and-JMP rather than JZ, so long programs keep the timing.
                self.place(&top);
                self.raw(format!("MOV   {t}, F"));
                self.raw(format!("BTSC  {STATUS}, SB_FLAG_Z"));
                self.raw(format!("JMP   {end}"));
                self.delay(per - 6, e)?;
                self.raw(format!("DEC   {t}"));
                self.raw(format!("JMP   {top}"));
                self.place(&end);
                self.free(&t, 1);
            }
            Ty::U16 => {
                let t = self.alloc(2, "us");
                self.eval16(e, &t)?;
                self.place(&top);
                self.raw(format!("MOV   {t}, A"));
                self.raw(format!("IOR   {}, A", byte(&t, 1)));
                self.raw(format!("BTSC  {STATUS}, SB_FLAG_Z"));
                self.raw(format!("JMP   {end}"));
                self.delay(per - 10, e)?;
                self.raw("MOVL  1");
                self.raw(format!("SUB   {t}, F"));
                self.raw(format!("BTSC  {STATUS}, SB_FLAG_C"));
                self.raw(format!("DEC   {}", byte(&t, 1)));
                self.raw(format!("JMP   {top}"));
                self.place(&end);
                self.free(&t, 2);
            }
            t => return err(e, format!("delay_us takes u8 or u16, found `{}`", t.name())),
        }
        Ok(())
    }

    fn mac(&mut self, m: &syn::Macro) -> R<()> {
        if m.path.is_ident("mark") {
            let name: syn::Ident = m.parse_body()?;
            let label = self.label(&name.to_string());
            self.place(&label);
            let labels = self.cx.marks.entry(name.to_string()).or_default();
            labels.push(label);
            return Ok(());
        }
        if m.path.segments.last().is_none_or(|s| s.ident != "asm") {
            return err(
                &m.path,
                "the macros in PIOC programs are `asm!` and `mark!`, and `timing!` outside functions",
            );
        }
        let lits = m.parse_body_with(
            syn::punctuated::Punctuated::<syn::LitStr, syn::Token![,]>::parse_terminated,
        )?;
        for lit in lits {
            for line in lit.value().lines() {
                let text = self.substitute(line, &lit)?;
                let t = text.trim();
                if !t.is_empty() {
                    self.on(lit.span(), |g| g.raw(t));
                }
            }
        }
        Ok(())
    }

    /// Replace `{name}` (a variable's register, or a constant) and
    /// `{name.hi}` (a u16's high register) in inline assembly.
    fn substitute(&self, line: &str, lit: &syn::LitStr) -> R<String> {
        let mut out = String::new();
        let mut rest = line;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            if rest[i + 1..].starts_with('{') {
                out.push('{');
                rest = &rest[i + 2..];
                continue;
            }
            let Some(j) = rest[i..].find('}') else {
                return err(lit, "unclosed `{` in asm!");
            };
            let key = rest[i + 1..i + j].trim();
            let (name, hi) = match key.strip_suffix(".hi") {
                Some(n) => (n, true),
                None => (key, false),
            };
            if let Some(v) = self.lookup(name) {
                out.push_str(&byte(&v.sym, u8::from(hi)));
            } else if let Some((_, k)) = self.cx.consts.get(name) {
                out.push_str(&k.to_string());
            } else {
                return err(lit, format!("asm!: no variable or constant `{name}`"));
            }
            rest = &rest[i + j + 1..];
        }
        out.push_str(&rest.replace("}}", "}"));
        Ok(out)
    }
}

enum Alt {
    Value(u8),
    Range(u8, u8),
    Any,
}

impl Ty {
    fn max_ty(self, other: Ty) -> Ty {
        if self == Ty::U16 || other == Ty::U16 {
            Ty::U16
        } else {
            self
        }
    }
}

fn quote_path(p: &syn::Path) -> String {
    segs(p).join("::")
}

fn quote_expr(e: &Expr) -> String {
    quote::ToTokens::to_token_stream(e).to_string()
}

/// Give re-parsed expressions the original span, so errors point at the source.
fn respan(e: Expr, span: proc_macro2::Span) -> Expr {
    use proc_macro2::{TokenStream, TokenTree};
    fn walk(ts: TokenStream, span: proc_macro2::Span) -> TokenStream {
        ts.into_iter()
            .map(|mut t| {
                if let TokenTree::Group(g) = &t {
                    let mut ng = proc_macro2::Group::new(g.delimiter(), walk(g.stream(), span));
                    ng.set_span(span);
                    t = TokenTree::Group(ng);
                } else {
                    t.set_span(span);
                }
                t
            })
            .collect()
    }
    let tokens = walk(quote::ToTokens::to_token_stream(&e), span);
    syn::parse2(tokens).unwrap_or(e)
}
