//! Calls of functions, those of the libraries included, and attributes.
use crate::{
    Pos, Problem, Result,
    ast::{Assoc, Class, Expr, Id, Kind, Op},
    code::*,
    elab::{Binding, Elab, Func, Names, Span, fail},
    expr::*,
    types::*,
    unit::{Line, Return},
};
use std::rc::Rc;

/// What a function of the libraries returns, if that doesn't depend on its arguments.
enum Gives {
    Boolean,
    Bit,
    Logic,
    Integer,
    Real,
    Time,
    Text,
    Vector,
    Bits,
    Unsigned,
    Signed,
    /// The type of the first argument.
    First,
    /// A type that both arguments have.
    Both,
    Nothing,
}

fn gives(name: &str) -> Gives {
    match name {
        "rising_edge" | "falling_edge" | "is_x" | "endfile" | "std_match" => Gives::Boolean,
        "to_bit" => Gives::Bit,
        "to_stdulogic" | "and_reduce" | "or_reduce" | "xor_reduce" | "nand_reduce"
        | "nor_reduce" | "xnor_reduce" => Gives::Logic,
        "to_integer" | "conv_integer" | "find_leftmost" | "find_rightmost" => Gives::Integer,
        "now" => Gives::Time,
        "to_string" | "to_hstring" | "to_ostring" | "to_bstring" | "to_hex_string" | "justify" => {
            Gives::Text
        }
        "conv_std_logic_vector"
        | "to_stdlogicvector"
        | "to_stdulogicvector"
        | "to_slv"
        | "to_sulv"
        | "to_std_logic_vector"
        | "ext"
        | "sxt" => Gives::Vector,
        "to_bitvector" => Gives::Bits,
        "to_unsigned" | "conv_unsigned" => Gives::Unsigned,
        "to_signed" | "conv_signed" => Gives::Signed,
        "resize" | "shift_left" | "shift_right" | "rotate_left" | "rotate_right" | "to_01"
        | "to_x01" | "to_ux01" | "to_x01z" | "shl" | "shr" => Gives::First,
        "maximum" | "minimum" => Gives::Both,
        "ceil" | "floor" | "round" | "trunc" | "sqrt" | "cbrt" | "log2" | "log10" | "log"
        | "exp" | "sin" | "cos" | "tan" | "arcsin" | "arccos" | "arctan" | "sinh" | "cosh"
        | "tanh" | "realmax" | "realmin" | "sign" => Gives::Real,
        _ => Gives::Nothing,
    }
}

impl Elab<'_> {
    pub fn builtin_types(&mut self, name: &str, args: &[Assoc]) -> Result<Vec<Ty>> {
        let std = &self.std;
        Ok(vec![match gives(name) {
            Gives::Boolean => std.boolean.clone(),
            Gives::Bit => std.bit.clone(),
            Gives::Logic => std.logic.clone(),
            Gives::Integer => std.integer.clone(),
            Gives::Real => Ty::Real,
            Gives::Time => Ty::Time,
            Gives::Text => std.string.clone(),
            Gives::Vector => std.vector.clone(),
            Gives::Bits => std.bits.clone(),
            Gives::Unsigned => std.unsigned.clone(),
            Gives::Signed => std.signed.clone(),
            Gives::First => match args.first() {
                Some(arg) => return self.guess(&arg.value),
                None => return Ok(Vec::new()),
            },
            Gives::Both => {
                let mut out = Vec::new();
                for arg in args {
                    out.extend(
                        self.guess(&arg.value)?
                            .into_iter()
                            .map(|ty| match ty.array() {
                                // The largest element of one array
                                Some(a) if args.len() == 1 => a.elem.clone(),
                                _ => ty,
                            }),
                    );
                }
                if out.iter().any(Ty::is_known) {
                    out.retain(Ty::is_known);
                }
                return Ok(out);
            }
            Gives::Nothing => return Ok(Vec::new()),
        }])
    }

    /// Call the one of `choices` that fits.
    pub fn call(
        &mut self,
        choices: &[Binding],
        args: &[Assoc],
        name: &Expr,
        want: Option<&Ty>,
    ) -> Result<Ex> {
        let shown = match &name.kind {
            Kind::Name(id) | Kind::Select(_, id) => id.text.to_string(),
            _ => "this".into(),
        };
        let mut own: Vec<Rc<Func>> = Vec::new();
        let mut library = None;
        for binding in choices {
            match binding {
                Binding::Function(func) if func.result.is_some() => own.push(func.clone()),
                Binding::Builtin(name) => library = Some(*name),
                Binding::Literal(ty, _) if args.is_empty() => {
                    let want = want.map(|w| w.name()).unwrap_or_default();
                    return fail(
                        name.pos,
                        format!("expected {want}, found `{shown}`, which is a {}", ty.name()),
                    );
                }
                _ => (),
            }
        }
        let mut fitting = Vec::new();
        for func in &own {
            if self.accepts(func, args)? {
                fitting.push(func.clone());
            }
        }
        if fitting.len() > 1
            && let Some(want) = want
        {
            let better: Vec<_> = fitting
                .iter()
                .filter(|f| f.result.as_ref().unwrap().fits(want))
                .cloned()
                .collect();
            if !better.is_empty() {
                fitting = better;
            }
        }
        if let Some(func) = fitting.first() {
            return self.call_own(&func.clone(), args, name.pos);
        }
        if let Some(library) = library {
            return self.builtin(library, args, name.pos, want);
        }
        let Some(func) = own.first() else {
            return fail(
                name.pos,
                format!("`{shown}` is a procedure, which has no value"),
            );
        };
        // One function: say which argument is wrong.
        if own.len() == 1 {
            self.bind(&func.clone(), args, name.pos)?;
        }
        let mut types = Vec::new();
        for arg in args {
            types.push(self.guess(&arg.value)?.first().map_or("?".into(), Ty::name));
        }
        fail(
            name.pos,
            format!("no function `{shown}` takes ({})", types.join(", ")),
        )
    }

    /// The arguments in the order of the parameters.
    pub fn bind(&mut self, func: &Rc<Func>, args: &[Assoc], pos: Pos) -> Result<Vec<Ex>> {
        let params = func.ast.params.clone();
        let list = self.arrange(func, args, pos)?;
        let mut out = Vec::new();
        for (n, (param, arg)) in params.iter().zip(list).enumerate() {
            let ty = func.params[n].clone();
            let value = match arg {
                Some(arg) => {
                    let value = self.expr(&arg, Some(&ty))?;
                    self.fit_loose(value, &ty, arg.pos)?
                }
                None => match &param.init {
                    Some(init) => {
                        let scope = func.body.borrow().as_ref().map(|(_, scope)| scope.clone());
                        let scope = scope.unwrap_or(self.scope.clone());
                        self.inside(scope, |e| e.value(init, &ty))?
                    }
                    None => {
                        return fail(
                            pos,
                            format!(
                                "`{}` needs a value for `{}`",
                                func.ast.id.text, param.id.text
                            ),
                        );
                    }
                },
            };
            out.push(value);
        }
        Ok(out)
    }

    /// The argument for each parameter, if it has one.
    pub fn arrange(
        &mut self,
        func: &Rc<Func>,
        args: &[Assoc],
        pos: Pos,
    ) -> Result<Vec<Option<Expr>>> {
        let params = &func.ast.params;
        let mut list: Vec<Option<Expr>> = vec![None; params.len()];
        for (n, arg) in args.iter().enumerate() {
            let at = match arg.choices.first() {
                None => Some(n).filter(|n| *n < params.len()),
                Some(Expr {
                    kind: Kind::Name(id),
                    ..
                }) => params.iter().position(|p| p.id.low == id.low),
                Some(_) => None,
            };
            let Some(at) = at else {
                return fail(
                    arg.value.pos,
                    format!("`{}` has no parameter for this", func.ast.id.text),
                );
            };
            if !matches!(arg.value.kind, Kind::Open) {
                list[at] = Some(arg.value.clone());
            }
        }
        let _ = pos;
        Ok(list)
    }

    /// Like `fit`, but a number keeps its own smaller limits.
    pub fn fit_loose(&mut self, value: Ex, ty: &Ty, pos: Pos) -> Result<Ex> {
        if let (Ty::Int(_, from, to), Ty::Int(_, lo, hi)) = (&value.ty, ty)
            && from >= lo
            && to <= hi
        {
            return Ok(value);
        }
        self.fit(value, ty, pos)
    }

    pub fn call_own(&mut self, func: &Rc<Func>, args: &[Assoc], pos: Pos) -> Result<Ex> {
        let values = self.bind(func, args, pos)?;
        if self.depth > 200 {
            return fail(
                pos,
                format!("`{}` calls itself without an end", func.ast.id.text),
            );
        }
        self.depth += 1;
        let out = self.call_with(func, values, pos);
        self.depth -= 1;
        out
    }

    fn call_with(&mut self, func: &Rc<Func>, values: Vec<Ex>, pos: Pos) -> Result<Ex> {
        let known: Option<Vec<Value>> = values.iter().map(Ex::value).collect();
        if known.is_some() && (!func.ast.impure || !self.module.in_process()) {
            return self.run(func, &values, pos);
        }
        if known.is_some() {
            // It may only read files and constants.
            match self.run(func, &values, pos) {
                Err(problem) if problem.unknown => (),
                other => return other,
            }
        }
        self.write_function(func, values, pos)
    }

    /// Call a function that depends on signals, as a function in Verilog.
    fn write_function(&mut self, func: &Rc<Func>, values: Vec<Ex>, pos: Pos) -> Result<Ex> {
        let Some((ast, scope)) = func.body.borrow().clone() else {
            return fail(pos, format!("`{}` has no body", func.ast.id.text));
        };
        let mut key = format!("{}", func.id);
        let mut args = Vec::new();
        for value in &values {
            match value.value() {
                Some(known) if width(&value.ty, pos).is_err() || value.ty.array().is_none() => {
                    key += &format!(" {known:?}");
                }
                _ => {
                    key += &format!(" {:?}", shape(&value.ty));
                    args.push(self.code(value, pos)?.text);
                }
            }
        }
        // An impure function sees the signals around it.
        let at = match func.ast.impure {
            true => self.module.blocks.len() - 1 - self.module.writing.len(),
            false => 0,
        };
        key += &format!(" in {}", self.module.blocks[at].id);
        if self.module.writing.contains(&key) {
            return fail(
                pos,
                format!(
                    "`{}` calls itself, which a circuit can't do",
                    func.ast.id.text
                ),
            );
        }
        if func.ast.impure {
            // It may change the variables around it.
            self.module.known.clear();
        }
        if let Some((name, ty)) = self.module.functions.get(&key).cloned() {
            return Ok(Ex::code(ty, call_text(&name, &args)));
        }
        self.module.writing.push(key.clone());
        let name = self.module.name(&func.ast.id.text);
        self.module.blocks[at].names.insert(name.clone());
        let saved = self.module.enter(&name);
        let inner = Names::inside(&scope);
        let result = self.inside(inner, |e| {
            let mut header = Vec::new();
            for (param, value) in ast.params.iter().zip(&values) {
                if value.value().is_some()
                    && (width(&value.ty, pos).is_err() || value.ty.array().is_none())
                {
                    e.scope.set(&param.id.low, Binding::Value(value.clone()));
                    continue;
                }
                let shown = e.module.name(&param.id.text);
                let simple = value.ty.array().is_none() && !matches!(value.ty, Ty::Record(_))
                    || value.ty.is_bits()
                    || value.ty.is_text();
                let bound = if simple {
                    let obj =
                        e.new_obj(shown.clone(), value.ty.clone(), Class::Constant, &param.id);
                    let range = declared_range(&value.ty, param.id.pos)?;
                    header.push(format!("input {range}{shown}"));
                    e.whole(&obj)
                } else {
                    let bits = width(&value.ty, param.id.pos)?;
                    header.push(format!("input [{}:0] {shown}", bits - 1));
                    Ex::code(value.ty.clone(), Code::one(shown))
                };
                e.scope.set(&param.id.low, Binding::Value(bound));
            }
            for decl in &ast.body.as_ref().unwrap().0 {
                e.declare(decl)?;
            }
            e.module.returns.push(Return {
                name: name.clone(),
                want: func.result.clone(),
                found: None,
                flag: None,
            });
            e.function_body(&ast.body.as_ref().unwrap().1)?;
            let Some(ty) = e.module.returns.pop().unwrap().found else {
                return fail(pos, format!("`{}` has no `return`", ast.id.text));
            };
            Ok((header, ty))
        });
        let (locals, body) = self.module.leave(saved);
        self.module.writing.pop();
        let (header, ty) = result?;
        let range = match &ty {
            Ty::Array(_) if ty.is_text() => "string ".to_owned(),
            Ty::Real => "real ".into(),
            Ty::Time => "longint ".into(),
            Ty::Array(_) | Ty::Record(_) if !ty.is_bits() => {
                format!("[{}:0] ", width(&ty, pos)? - 1)
            }
            Ty::Array(_) => format!("[{}:0] ", width(&ty, pos)? - 1),
            _ => declared_range(&ty, pos)?.replace("logic ", ""),
        };
        let mut lines = vec![Line {
            depth: 0,
            text: format!("function automatic {range}{name}({});", header.join(", ")),
            pos: ast.id.pos,
        }];
        let indent = |line: Line| Line {
            depth: line.depth + 1,
            ..line
        };
        lines.extend(locals.into_iter().map(indent));
        lines.push(Line {
            depth: 1,
            text: "begin".into(),
            pos: ast.id.pos,
        });
        lines.extend(body.into_iter().map(indent).map(indent));
        for (depth, text) in [(1, "end"), (0, "endfunction")] {
            lines.push(Line {
                depth,
                text: text.into(),
                pos: ast.id.pos,
            });
        }
        self.module.blocks[at].functions.extend(lines);
        self.module
            .functions
            .insert(key, (name.clone(), ty.clone()));
        Ok(Ex::code(ty, call_text(&name, &args)))
    }

    /// Functions of the libraries.
    fn builtin(&mut self, name: &str, args: &[Assoc], pos: Pos, want: Option<&Ty>) -> Result<Ex> {
        let arg = |n: usize| -> Result<&Expr> {
            match args.get(n) {
                Some(arg) => Ok(&arg.value),
                None => fail(pos, format!("`{name}` needs {} values", n + 1)),
            }
        };
        let integer = self.std.integer.clone();
        match name {
            "rising_edge" | "falling_edge" => {
                let clock = self.expr(arg(0)?, None)?;
                self.edge_now(&clock, name == "rising_edge", pos)
            }
            "to_integer" | "conv_integer" => {
                let value = self.vector_arg(arg(0)?)?;
                self.integer_of(&value, pos)
            }
            "to_unsigned"
            | "to_signed"
            | "conv_unsigned"
            | "conv_signed"
            | "conv_std_logic_vector"
            | "to_slv"
            | "to_std_logic_vector"
            | "to_stdlogicvector"
            | "to_stdulogicvector"
            | "to_sulv" => {
                let ty = match name {
                    "to_unsigned" | "conv_unsigned" => self.std.unsigned.clone(),
                    "to_signed" | "conv_signed" => self.std.signed.clone(),
                    _ => self.std.vector.clone(),
                };
                let value = self.guess(arg(0)?)?;
                let value = match value.iter().find(|t| t.is_known()) {
                    None if value.iter().any(|t| matches!(t, Ty::AnyText)) => {
                        self.expr(arg(0)?, Some(&ty))?
                    }
                    _ => self.expr(arg(0)?, None)?,
                };
                if args.len() == 1 {
                    if !value.ty.is_bits() {
                        return fail(pos, format!("`{name}` needs a length"));
                    }
                    let bound = value.ty.bound().unwrap();
                    let value = Ex {
                        ty: ty.with_bound(bound),
                        v: match value.value() {
                            Some(known) => V::Known(same_bits(&value.ty, &known, &ty)),
                            None => value.v,
                        },
                    };
                    return Ok(value);
                }
                let len = self.length(arg(1)?)?;
                if value.ty.is_bits() {
                    // `conv_std_logic_vector(vector, length)`
                    let signed = value.ty.array_kind() == Some(ArrayKind::Signed);
                    let value = self.resize(&value, len, signed, pos)?;
                    return Ok(Ex {
                        ty: ty.with_bound(value.ty.bound().unwrap()),
                        v: value.v,
                    });
                }
                if value.ty.is_bit() {
                    let zero = Ex::known(self.std.logic.clone(), ZERO);
                    let mut list = vec![zero; len];
                    if let Some(last) = list.last_mut() {
                        *last = value;
                    }
                    return Ok(group(ty.with_len(len), list));
                }
                let value = self.fit_base(value, &integer, pos)?;
                if name == "to_unsigned" && value.known_int().is_some_and(|n| n < 0) {
                    return fail(pos, "to_unsigned takes no number below 0");
                }
                self.vector_of(&value, &ty, len, pos)
            }
            "resize" | "ext" | "sxt" => {
                let want = want.map(open);
                let value = self.expr(arg(0)?, want.as_ref())?;
                if !value.ty.is_bits() {
                    return fail(pos, format!("{} has no `{name}`", value.ty.name()));
                }
                let len = self.length(arg(1)?)?;
                let signed = name == "sxt" || value.ty.array_kind() == Some(ArrayKind::Signed);
                if name != "resize" && value.ty.len().unwrap_or(0) > len {
                    return self.resize(&value, len, false, pos);
                }
                self.resize(&value, len, signed, pos)
            }
            "shift_left" | "shift_right" | "rotate_left" | "rotate_right" | "shl" | "shr" => {
                let want = want.map(open);
                let value = self.expr(arg(0)?, want.as_ref())?;
                let count = self.expr(arg(1)?, Some(&integer))?;
                let count = match count.ty.is_bits() {
                    true => self.integer_of(&count, pos)?,
                    false => count,
                };
                let signed = value.ty.array_kind() == Some(ArrayKind::Signed);
                let op = match name {
                    "shift_left" | "shl" => Op::Sll,
                    "shift_right" | "shr" if signed => Op::Sra,
                    "shift_right" | "shr" => Op::Srl,
                    "rotate_left" => Op::Rol,
                    _ => Op::Ror,
                };
                self.shift(op, value, count, pos)
            }
            "std_match" => {
                let a = self.vector_arg(arg(0)?)?;
                let b = self.expr(arg(1)?, Some(&open(&a.ty)))?;
                if a.ty.len() != b.ty.len() {
                    return fail(
                        pos,
                        format!(
                            "these values have {} and {} bits",
                            a.ty.len().unwrap_or(0),
                            b.ty.len().unwrap_or(0)
                        ),
                    );
                }
                match self.wild(Op::Eq, &a, &b, pos)? {
                    Some(value) => Ok(value),
                    None => self.compare(Op::Eq, a, b, pos),
                }
            }
            "to_01" | "to_x01" | "to_ux01" | "to_x01z" | "to_bit" | "to_bitvector"
            | "to_stdulogic" => {
                let value = self.expr(arg(0)?, None)?;
                let ty = match name {
                    "to_bit" => self.std.bit.clone(),
                    "to_bitvector" => match value.ty.bound() {
                        Some(bound) => self.std.bits.with_bound(bound),
                        None => return Err(Problem::unknown(pos, "the length isn't known here")),
                    },
                    "to_stdulogic" => self.std.logic.clone(),
                    _ => value.ty.clone(),
                };
                Ok(Ex {
                    v: match value.value() {
                        Some(known) => V::Known(same_bits(&value.ty, &known, &ty)),
                        None => value.v,
                    },
                    ty,
                })
            }
            "is_x" => {
                let value = self.expr(arg(0)?, None)?;
                if self.hardware {
                    return Ok(self.boolean(false));
                }
                let code = self.code(&value, pos)?;
                Ok(Ex::code(
                    self.std.boolean.clone(),
                    Code::one(format!("$isunknown({})", code.text)),
                ))
            }
            "and_reduce" | "or_reduce" | "xor_reduce" | "nand_reduce" | "nor_reduce"
            | "xnor_reduce" => {
                let op = match name {
                    "and_reduce" => Op::And,
                    "or_reduce" => Op::Or,
                    "xor_reduce" => Op::Xor,
                    "nand_reduce" => Op::Nand,
                    "nor_reduce" => Op::Nor,
                    _ => Op::Xnor,
                };
                let expr = Expr {
                    pos,
                    kind: Kind::Unary(op, Box::new(arg(0)?.clone())),
                };
                self.expr(&expr, None)
            }
            "maximum" | "minimum" => {
                let op = if name == "maximum" { Op::Gt } else { Op::Lt };
                if args.len() == 1 {
                    let list = self.expr(arg(0)?, None)?;
                    let mut best = self.nth(&list, 0, pos)?;
                    for n in 1..list.ty.len().unwrap_or(0) {
                        let next = self.nth(&list, n, pos)?;
                        best = self.better(op, best, next, pos)?;
                    }
                    return Ok(best);
                }
                let types = self.builtin_types(name, args)?;
                let ty = match want {
                    Some(want) if types.iter().any(|t| t.fits(want)) => Some(open(want)),
                    _ => types.first().map(open),
                };
                let a = self.expr(arg(0)?, ty.as_ref())?;
                let b = self.expr(arg(1)?, ty.as_ref())?;
                self.better(op, a, b, pos)
            }
            "find_leftmost" | "find_rightmost" => {
                let list = self.expr(arg(0)?, None)?;
                let Some(array) = list.ty.array().cloned_def() else {
                    return fail(pos, "this needs an array");
                };
                let wanted = self.expr(arg(1)?, Some(&array))?;
                let len = list.ty.len().unwrap_or(0);
                let bound = list.ty.bound().unwrap();
                let mut out = self.known_int(-1);
                for n in 0..len {
                    let n = if name == "find_leftmost" {
                        len - 1 - n
                    } else {
                        n
                    };
                    let item = self.nth(&list, n, pos)?;
                    let same = self.compare(Op::Eq, item, wanted.clone(), pos)?;
                    let index = self.known_int(bound.index(n));
                    out = self.pick(&same, index, out, pos)?;
                }
                Ok(out)
            }
            "now" => Ok(Ex::code(
                Ty::Time,
                Code::one("longint'($realtime * 1000.0)"),
            )),
            "to_string" | "to_bstring" | "to_hstring" | "to_ostring" | "to_hex_string" => {
                let value = self.expr(arg(0)?, None)?;
                let digits = match args.get(1) {
                    Some(arg) if value.ty.same(&Ty::Real) => {
                        Some(self.constant(&arg.value, Some(&integer))?.int())
                    }
                    _ => None,
                };
                let base = match name {
                    "to_hstring" | "to_hex_string" => 4,
                    "to_ostring" => 3,
                    _ => 1,
                };
                let pieces = self.shown(&value, base, digits, false, pos)?;
                Ok(text_of(&self.std.string.clone(), pieces))
            }
            "justify" => self.expr(arg(0)?, None),
            "endfile" => {
                let file = self.expr(arg(0)?, None)?;
                match &file.v {
                    V::Known(value) => {
                        let done = value.items().get(1).is_none_or(|at| {
                            let text = &value.items()[0];
                            matches!(text, Value::Text(t) if at.int() as usize >= t.len())
                        });
                        Ok(self.boolean(done))
                    }
                    _ => {
                        let code = self.code(&file, pos)?;
                        // `$feof` only knows after a read.
                        self.module.helpers.insert(crate::stmt::ENDED);
                        Ok(Ex::code(
                            self.std.boolean.clone(),
                            Code::one(format!("weirdo_ended({})", code.text)),
                        ))
                    }
                }
            }
            _ => self.real_function(name, args, pos),
        }
    }

    fn better(&mut self, op: Op, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        let first = self.compare(op, a.clone(), b.clone(), pos)?;
        self.pick(&first, a, b, pos)
    }

    /// `a` if the condition is true, else `b`.
    pub fn pick(&mut self, condition: &Ex, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        if let Some(known) = condition.value() {
            return Ok(if known.is_true() { a } else { b });
        }
        if let (Ty::Int(def, ..), Ty::Int(..)) = (&a.ty, &b.ty) {
            let ((al, ah), (bl, bh)) = (limits(&a.ty), limits(&b.ty));
            let (lo, hi) = (al.min(bl), ah.max(bh));
            let bits = int_bits(lo, hi).0;
            let ty = Ty::Int(def.clone(), lo, hi);
            let (a, b) = (self.widen(&a, bits, pos)?, self.widen(&b, bits, pos)?);
            return self.either(condition, a, b, ty, pos);
        }
        let ty = a.ty.clone();
        if ty.is_text() {
            let (a, b) = (self.code(&a, pos)?, self.code(&b, pos)?);
            return self.either(condition, a, b, self.std.string.clone(), pos);
        }
        if ty.is_number() && a.ty.len() != b.ty.len() {
            let len = a.ty.len().max(b.ty.len()).unwrap_or(0);
            let signed = ty.array_kind() == Some(ArrayKind::Signed);
            let a = self.resize(&a, len, signed, pos)?;
            let b = self.resize(&b, len, signed, pos)?;
            return self.pick(condition, a, b, pos);
        }
        let (a, b) = (self.code(&a, pos)?, self.code(&b, pos)?);
        self.either(condition, a, b, ty, pos)
    }

    /// A vector, where a bare string is a `std_logic_vector`.
    fn vector_arg(&mut self, e: &Expr) -> Result<Ex> {
        let types = self.guess(e)?;
        let want = match types.iter().find(|t| t.is_known() && t.is_bits()) {
            Some(ty) => Some(open(ty)),
            None if types.iter().any(|t| matches!(t, Ty::AnyText)) => Some(self.std.vector.clone()),
            None => None,
        };
        let value = self.expr(e, want.as_ref())?;
        match value.ty.is_bits() {
            true => Ok(value),
            false => fail(
                e.pos,
                format!("expected a vector, found {}", value.ty.name()),
            ),
        }
    }

    /// The length that an argument asks for, as a number or a vector.
    fn length(&mut self, e: &Expr) -> Result<usize> {
        let value = self.expr(e, None)?;
        if let Some(len) = value.ty.len() {
            return Ok(len);
        }
        match value.known_int() {
            Some(len) if len >= 0 => Ok(len as usize),
            Some(_) => fail(e.pos, "a length can't be below 0"),
            None => Err(Problem::unknown(
                e.pos,
                "this length must be known when the circuit is built",
            )),
        }
    }

    fn integer_of(&mut self, value: &Ex, pos: Pos) -> Result<Ex> {
        let Some(len) = value.ty.len() else {
            return Err(Problem::unknown(pos, "the length isn't known here"));
        };
        let signed = value.ty.array_kind() == Some(ArrayKind::Signed);
        if len == 0 {
            return Ok(self.known_int(0));
        }
        if let Some(known) = value.value() {
            let number = number(&known, signed).unwrap_or(0);
            return match i64::try_from(number) {
                Ok(number) => Ok(self.known_int(number)),
                Err(_) => fail(pos, "this number is too large for an integer"),
            };
        }
        let bits = len.min(62) as u32;
        let ty = match signed {
            true => self.int(-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
            false => self.int(0, (1 << bits) - 1),
        };
        let code = self.code(value, pos)?;
        Ok(Ex::code(
            ty,
            Code {
                sum: None,
                ..stretch(&code, len as u64, bits as u64, signed)
            },
        ))
    }

    fn real_function(&mut self, name: &str, args: &[Assoc], pos: Pos) -> Result<Ex> {
        let mut list = Vec::new();
        for arg in args {
            let value = self.expr(&arg.value, Some(&Ty::Real))?;
            if !matches!(value.ty, Ty::Real) {
                return fail(
                    arg.value.pos,
                    format!("expected a real number, found {}", value.ty.name()),
                );
            }
            list.push(value);
        }
        let known: Option<Vec<f64>> = list.iter().map(|v| v.value().map(|v| v.real())).collect();
        let Some(known) = known else {
            let verilog = match name {
                "ceil" => "$ceil",
                "floor" => "$floor",
                "sqrt" => "$sqrt",
                "log" => "$ln",
                "log10" => "$log10",
                "exp" => "$exp",
                "sin" => "$sin",
                "cos" => "$cos",
                "tan" => "$tan",
                "arcsin" => "$asin",
                "arccos" => "$acos",
                "arctan" => "$atan",
                "sinh" => "$sinh",
                "cosh" => "$cosh",
                "tanh" => "$tanh",
                _ => {
                    return fail(
                        pos,
                        format!("`{name}` needs a value that is known when the circuit is built"),
                    );
                }
            };
            let mut texts = Vec::new();
            for value in &list {
                texts.push(self.code(value, pos)?.text);
            }
            return Ok(Ex::code(Ty::Real, call_text(verilog, &texts)));
        };
        let x = known.first().copied().unwrap_or(0.0);
        let y = known.get(1).copied();
        let out = match (name, y) {
            ("ceil", _) => x.ceil(),
            ("floor", _) => x.floor(),
            ("round", _) => x.round(),
            ("trunc", _) => x.trunc(),
            ("sqrt", _) => x.sqrt(),
            ("cbrt", _) => x.cbrt(),
            ("log2", _) => x.log2(),
            ("log10", _) => x.log10(),
            ("log", None) => x.ln(),
            ("log", Some(base)) => x.ln() / base.ln(),
            ("exp", _) => x.exp(),
            ("sin", _) => x.sin(),
            ("cos", _) => x.cos(),
            ("tan", _) => x.tan(),
            ("arcsin", _) => x.asin(),
            ("arccos", _) => x.acos(),
            ("arctan", None) => x.atan(),
            ("arctan", Some(y)) => x.atan2(y),
            ("sinh", _) => x.sinh(),
            ("cosh", _) => x.cosh(),
            ("tanh", _) => x.tanh(),
            ("realmax", Some(y)) => x.max(y),
            ("realmin", Some(y)) => x.min(y),
            ("sign", _) => match x == 0.0 {
                true => 0.0,
                false => x.signum(),
            },
            _ => return fail(pos, format!("Weirdo doesn't support `{name}` here")),
        };
        Ok(Ex::known(Ty::Real, Value::Real(out)))
    }

    /// A value as people read it, for `to_string`, `'image` and `write`.
    pub fn shown(
        &mut self,
        value: &Ex,
        base: u32,
        digits: Option<i64>,
        image: bool,
        pos: Pos,
    ) -> Result<Vec<Piece>> {
        if value.ty.is_text() || matches!(value.ty, Ty::Line) {
            return self.pieces(value, pos);
        }
        if let Some(known) = value.value() {
            let text = match (&value.ty, &known) {
                (Ty::Int(..), known) => known.int().to_string(),
                (Ty::Real, known) => match digits {
                    Some(digits) if digits > 0 => {
                        format!("{:.*}", digits as usize, known.real())
                    }
                    _ => format!("{:e}", known.real()),
                },
                (Ty::Time, known) => time_text(known.int()),
                (Ty::Enum(def, ..), Value::Enum(n)) => match def.kind {
                    EnumKind::Logic if image => {
                        format!("'{}'", LOGIC.as_bytes()[*n as usize] as char)
                    }
                    EnumKind::Logic => (LOGIC.as_bytes()[*n as usize] as char).to_string(),
                    EnumKind::Character => {
                        let c = char::from_u32(*n).unwrap_or('?');
                        match image {
                            true => format!("'{c}'"),
                            false => c.to_string(),
                        }
                    }
                    _ => {
                        let name = &def.literals[*n as usize].low;
                        match image {
                            true => name.to_string(),
                            false => name.trim_matches('\'').to_owned(),
                        }
                    }
                },
                (ty, _) if ty.is_bits() => {
                    let elem = ty.array().unwrap().elem.clone();
                    let mut chars = String::new();
                    for item in known.items() {
                        let logic = elem.is_logic();
                        chars.push(match item {
                            Value::Enum(n) if logic => LOGIC.as_bytes()[*n as usize] as char,
                            other => char::from(b'0' + other.int() as u8),
                        });
                    }
                    digits_of(&chars, base)
                }
                (ty, _) => {
                    return fail(pos, format!("Weirdo can't show a {} as text", ty.name()));
                }
            };
            return Ok(vec![Piece::Text(text)]);
        }
        Ok(match &value.ty {
            Ty::Int(..) => vec![Piece::Value("%0d", self.printed(value, pos)?)],
            Ty::Real => vec![Piece::Value(
                match digits {
                    Some(1) => "%.1f",
                    Some(2) => "%.2f",
                    Some(3) => "%.3f",
                    Some(4) => "%.4f",
                    _ => "%g",
                },
                self.code(value, pos)?.text,
            )],
            Ty::Time => {
                let code = self.code(value, pos)?;
                vec![
                    Piece::Value("%0g", format!("{} / 1000.0", code.within(order::TIMES))),
                    Piece::Text(" ns".into()),
                ]
            }
            Ty::Enum(def, ..) if matches!(def.kind, EnumKind::Own | EnumKind::Boolean) => {
                let def = def.clone();
                let code = self.code(value, pos)?;
                let mut text = String::new();
                let last = def.literals.len() - 1;
                for (n, literal) in def.literals.iter().enumerate() {
                    if n == last {
                        text += &quoted(&literal.low);
                        break;
                    }
                    let known = Value::Enum(n as u32);
                    let known = self.literal(&value.ty, &known, pos)?.text;
                    text += &format!(
                        "{} == {known} ? {} : ",
                        code.within(order::LESS),
                        quoted(&literal.low)
                    );
                }
                vec![Piece::Value("%0s", text)]
            }
            Ty::Enum(def, ..) if def.kind == EnumKind::Character => {
                vec![Piece::Value("%c", self.code(value, pos)?.text)]
            }
            Ty::Enum(..) => {
                let mut out = vec![self.upper("%b", value, pos)?];
                if image {
                    out.insert(0, Piece::Text("'".into()));
                    out.push(Piece::Text("'".into()));
                }
                out
            }
            ty if ty.is_bits() => {
                let kind = match base {
                    4 => "%h",
                    3 => "%o",
                    _ => "%b",
                };
                vec![self.upper(kind, value, pos)?]
            }
            ty => return fail(pos, format!("Weirdo can't show a {} as text", ty.name())),
        })
    }

    /// `text'length` and the like, for one whose length isn't known.
    pub fn text_limit(&mut self, text: &Expr, name: &str, pos: Pos) -> Result<Ex> {
        match name {
            "left" | "low" => return Ok(self.known_int(1)),
            "ascending" => return Ok(self.boolean(true)),
            _ => (),
        }
        let value = self.expr(text, None)?;
        if let Some(Value::Text(text)) = value.value() {
            return Ok(self.known_int(text.chars().count() as i64));
        }
        let code = self.code(&value, pos)?;
        self.module.helpers.insert(crate::stmt::LEN);
        let ty = self.int(0, i32::MAX as i64);
        Ok(Ex::code(
            ty,
            Code::one(format!("weirdo_len({})", code.text)),
        ))
    }

    /// VHDL writes digits and unknown bits in capitals.
    fn upper(&mut self, kind: &'static str, value: &Ex, pos: Pos) -> Result<Piece> {
        self.module.helpers.insert(crate::stmt::UPPER);
        let code = self.code(value, pos)?.text;
        Ok(Piece::Value(
            "%s",
            format!("weirdo_upper($sformatf(\"{kind}\", {code}))"),
        ))
    }

    pub fn attribute_value(
        &mut self,
        whole: &Expr,
        prefix: &Expr,
        id: &Id,
        argument: Option<&Expr>,
        want: Option<&Ty>,
    ) -> Result<Ex> {
        let pos = id.pos;
        let marked = self.mark(prefix);
        let index = |e: &Self, ty: &Ty, n: i64| match ty {
            Ty::Enum(..) => Ex::known(ty.clone(), Value::Enum(n as u32)),
            Ty::Int(def, ..) => Ex::known(Ty::Int(def.clone(), n, n), Value::Int(n)),
            _ => e.known_int(n),
        };
        match &*id.low {
            "length" | "left" | "right" | "high" | "low" | "ascending" => {
                let ty = match marked {
                    Ok(ty) => ty,
                    Err(_) => self.expr(prefix, None)?.ty,
                };
                let mut ty = ty;
                if let Some(argument) = argument {
                    for _ in 1..self.constant(argument, None)?.int() {
                        ty = match ty.array() {
                            Some(array) => array.elem.clone(),
                            None => break,
                        };
                    }
                }
                let (bound, of) = match &ty {
                    Ty::Array(array) => match array.bound {
                        Some(bound) => (bound, array.def.index.clone()),
                        None if ty.is_text() => return self.text_limit(prefix, &id.low, pos),
                        None => {
                            return Err(Problem::unknown(pos, "the length isn't known here"));
                        }
                    },
                    Ty::Line => return self.text_limit(prefix, &id.low, pos),
                    Ty::Int(def, lo, hi) => (
                        def.range.unwrap_or(Bound {
                            left: *lo,
                            right: *hi,
                            down: false,
                        }),
                        ty.clone(),
                    ),
                    Ty::Enum(_, lo, hi) => (
                        Bound {
                            left: *lo as i64,
                            right: *hi as i64,
                            down: false,
                        },
                        ty.clone(),
                    ),
                    _ => return fail(pos, format!("{} has no `{}`", ty.name(), id.text)),
                };
                Ok(match &*id.low {
                    "length" => self.known_int(bound.len() as i64),
                    "left" => index(self, &of, bound.left),
                    "right" => index(self, &of, bound.right),
                    "high" if bound.down => index(self, &of, bound.left),
                    "high" => index(self, &of, bound.right),
                    "low" if bound.down => index(self, &of, bound.right),
                    "low" => index(self, &of, bound.left),
                    _ => self.boolean(!bound.down),
                })
            }
            "image" => {
                // `integer'image(x)`, or `x'image` in VHDL-2019
                let value = match (&marked, argument) {
                    (Ok(ty), Some(argument)) => {
                        let value = self.expr(argument, Some(ty))?;
                        self.fit_base(value, ty, argument.pos)?
                    }
                    _ => self.expr(prefix, None)?,
                };
                let pieces = self.shown(&value, 1, None, true, pos)?;
                Ok(text_of(&self.std.string.clone(), pieces))
            }
            "pos" | "val" | "succ" | "pred" | "leftof" | "rightof" | "value" => {
                let ty = marked?;
                let Some(argument) = argument else {
                    return fail(pos, format!("`{}` needs a value", id.text));
                };
                if &*id.low == "value" {
                    let text = self.constant(argument, Some(&self.std.string.clone()))?;
                    let Value::Text(text) = text else {
                        return fail(pos, "expected a text");
                    };
                    return match read_value(&ty, text.trim(), 1) {
                        Some(value) => Ok(Ex::known(ty, value)),
                        None => fail(pos, format!("\"{text}\" is no {}", ty.name())),
                    };
                }
                let from = if &*id.low == "val" {
                    self.std.integer.clone()
                } else {
                    ty.clone()
                };
                let value = self.expr(argument, Some(&from))?;
                let value = self.fit_base(value, &from, argument.pos)?;
                // The place of the value, as a number
                let place = match &value.ty {
                    Ty::Enum(def, ..) => {
                        let last = match def.kind {
                            EnumKind::Character => 255,
                            _ => def.literals.len().max(1) as i64 - 1,
                        };
                        if def.kind == EnumKind::Logic && value.value().is_none() {
                            return fail(pos, "Weirdo can't count the values of std_logic");
                        }
                        Ex {
                            ty: self.int(0, last),
                            v: match value.value() {
                                Some(known) => V::Known(Value::Int(known.int())),
                                None => V::Code(self.code(&value, pos)?),
                            },
                        }
                    }
                    _ => value,
                };
                let step = match &*id.low {
                    "succ" | "rightof" => 1,
                    "pred" | "leftof" => -1,
                    _ => 0,
                };
                let one = self.known_int(step);
                let place = self.ints(Op::Add, place, one, pos)?;
                if &*id.low == "pos" {
                    return Ok(place);
                }
                match &ty {
                    Ty::Enum(def, lo, hi) => {
                        if let Some(n) = place.known_int() {
                            if n < *lo as i64 || n > *hi as i64 {
                                return fail(pos, format!("{} has no value here", ty.name()));
                            }
                            return Ok(Ex::known(ty.clone(), Value::Enum(n as u32)));
                        }
                        let bits = def.bits();
                        let code = self.widen(&place, bits, pos)?;
                        Ok(Ex::code(ty.clone(), Code { sum: None, ..code }))
                    }
                    _ => self.fit(place, &ty, pos),
                }
            }
            "event" => fail(
                pos,
                "Weirdo takes `'event` in a condition such as `clk'event and clk = '1'`. Use rising_edge(clk)",
            ),
            "simple_name" => Ok(Ex::known(
                self.std.string.with_len(0),
                Value::Text(match &prefix.kind {
                    Kind::Name(id) => id.low.clone(),
                    _ => "".into(),
                }),
            )),
            "instance_name" | "path_name" => {
                let text = Value::Text(self.module.entity.to_ascii_lowercase().into());
                Ok(Ex::known(self.std.string.with_len(0), text))
            }
            "range" | "reverse_range" => fail(whole.pos, "expected a value, found a range"),
            "subtype" | "base" => fail(whole.pos, "expected a value, found a type"),
            _ => {
                let _ = want;
                fail(pos, format!("Weirdo doesn't support `'{}`", id.text))
            }
        }
    }

    /// A slice of everything but the first `n` elements.
    pub fn without(&mut self, value: &Ex, n: usize, pos: Pos) -> Result<Ex> {
        let bound = value.ty.bound().unwrap();
        let span = Span {
            left: self.known_int(bound.index(n)),
            right: self.known_int(bound.right),
            down: bound.down,
        };
        self.slice(value, span, pos)
    }
}

trait Elements {
    fn cloned_def(self) -> Option<Ty>;
}

impl Elements for Option<&ArrayTy> {
    fn cloned_def(self) -> Option<Ty> {
        self.map(|a| a.elem.clone())
    }
}

fn call_text(name: &str, args: &[String]) -> Code {
    Code::one(match args.is_empty() {
        // Verilog functions have an input.
        true => format!("{name}(1'b0)"),
        false => format!("{name}({})", args.join(", ")),
    })
}

/// What a function's Verilog depends on in the type of an argument.
fn shape(ty: &Ty) -> String {
    match ty {
        Ty::Int(_, lo, hi) => format!("{lo}..{hi}"),
        Ty::Array(a) => format!("{:?}{}", a.bound, shape(&a.elem)),
        Ty::Record(r) => r.fields.iter().map(|(_, ty)| shape(ty)).collect(),
        _ => ty.name(),
    }
}

/// `logic [7:0] ` for something of type `ty`.
pub fn declared_range(ty: &Ty, pos: Pos) -> Result<String> {
    Ok(match ty {
        Ty::Real => "real ".into(),
        Ty::Time => "longint ".into(),
        Ty::Line => "string ".into(),
        Ty::File => "integer ".into(),
        ty if ty.is_text() => "string ".into(),
        Ty::Array(_) => {
            let bound = ty
                .bound()
                .ok_or(Problem::unknown(pos, "this needs a length"))?;
            if bound.len() == 0 {
                return fail(pos, "this has no elements");
            }
            format!("logic [{}:{}] ", bound.left, bound.right)
        }
        ty => match width(ty, pos)? {
            1 if ty.is_bit() => "logic ".into(),
            bits => format!("logic [{}:0] ", bits - 1),
        },
    })
}

/// Bits of one type as those of another, such as `bit` as `std_logic`.
pub fn same_bits(from: &Ty, value: &Value, to: &Ty) -> Value {
    match (from, to) {
        (Ty::Array(a), Ty::Array(b)) => Value::list(
            value
                .items()
                .iter()
                .map(|v| same_bits(&a.elem, v, &b.elem))
                .collect(),
        ),
        _ if from.same(to) => match to_bit(from, value) {
            Some(bit) => from_bit(to, Some(bit)),
            None => value.clone(),
        },
        _ => from_bit(to, to_bit(from, value)),
    }
}

/// Bits in base 8 or 16.
fn digits_of(bits: &str, base: u32) -> String {
    if base == 1 || bits.is_empty() {
        return bits.to_owned();
    }
    let base = base as usize;
    let fill = (base - bits.len() % base) % base;
    let first = bits.chars().next().unwrap();
    let fill: String =
        std::iter::repeat_n(if "01".contains(first) { '0' } else { first }, fill).collect();
    let all = fill + bits;
    all.as_bytes()
        .chunks(base)
        .map(|digit| {
            let digit = std::str::from_utf8(digit).unwrap();
            match u32::from_str_radix(digit, 2) {
                Ok(n) => char::from_digit(n, 16).unwrap().to_ascii_uppercase(),
                Err(_) if digit.bytes().all(|b| b == digit.as_bytes()[0]) => {
                    digit.chars().next().unwrap()
                }
                Err(_) => 'X',
            }
        })
        .collect()
}

pub fn time_text(fs: i64) -> String {
    match fs % 1_000_000 {
        0 => format!("{} ns", fs / 1_000_000),
        _ => format!("{} ns", fs as f64 / 1e6),
    }
}

/// A value that a text says, for files and `'value`.
pub fn read_value(ty: &Ty, text: &str, base: u32) -> Option<Value> {
    match ty {
        Ty::Int(..) => Some(Value::Int(text.replace('_', "").parse().ok()?)),
        Ty::Real => Some(Value::Real(text.parse().ok()?)),
        Ty::Enum(def, ..) => {
            let low = text.to_ascii_lowercase();
            if let Some(n) = def.literals.iter().position(|l| *l.low == *low) {
                return Some(Value::Enum(n as u32));
            }
            literal(ty, text.trim_matches('\'').chars().next()?).map(Value::Enum)
        }
        Ty::Array(a) if ty.is_bits() => {
            let mut bits = String::new();
            for c in text.chars().filter(|c| *c != '_') {
                if base == 1 {
                    bits.push(c);
                    continue;
                }
                match c.to_digit(1 << base) {
                    Some(n) => bits.push_str(&format!("{n:0size$b}", size = base as usize)),
                    None => bits.extend(std::iter::repeat_n(c, base as usize)),
                }
            }
            let len = a.bound?.len();
            if bits.len() < len {
                return None;
            }
            // A hex digit can say more bits than there are.
            let bits = &bits[bits.len() - len..];
            bits.chars()
                .map(|c| literal(&a.elem, c).map(Value::Enum))
                .collect::<Option<Vec<_>>>()
                .map(Value::list)
        }
        _ => None,
    }
}
