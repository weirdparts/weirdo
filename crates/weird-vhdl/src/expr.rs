//! Expressions: their types, and the Verilog or the value that they stand for.
use crate::{
    Pos, Problem, Result,
    ast::{Assoc, Expr, Kind, Op},
    code::*,
    elab::{Binding, Elab, Func, Span, fail, lookup},
    library,
    types::*,
};
use std::rc::Rc;

/// What a name means.
pub enum Named {
    Value(Ex),
    Type(Ty),
    /// Functions and literals, one of which fits.
    Choices(Vec<Binding>),
    Package,
}

impl Elab<'_> {
    // Types

    pub fn int(&self, lo: i64, hi: i64) -> Ty {
        let Ty::Int(def, ..) = &self.std.integer else {
            unreachable!()
        };
        Ty::Int(def.clone(), lo, hi)
    }

    pub fn known_int(&self, value: i64) -> Ex {
        Ex::known(self.int(value, value), Value::Int(value))
    }

    pub fn boolean(&self, value: bool) -> Ex {
        Ex::known(self.std.boolean.clone(), Value::bool(value))
    }

    /// The types that a value can have, without their limits.
    pub fn guess(&mut self, e: &Expr) -> Result<Vec<Ty>> {
        Ok(match &e.kind {
            Kind::Int(_) => vec![Ty::AnyInt],
            Kind::Real(_) => vec![Ty::AnyReal],
            Kind::Physical(..) => vec![Ty::Time],
            Kind::Str(_) | Kind::Bits(_) => vec![Ty::AnyText],
            Kind::Aggregate(_) => vec![Ty::AnyGroup],
            Kind::Char(c) => {
                let mut out: Vec<Ty> = lookup(&self.scope, &format!("'{c}'"))
                    .into_iter()
                    .filter_map(|b| match b {
                        Binding::Literal(ty, _) => Some(ty),
                        _ => None,
                    })
                    .collect();
                for ty in [&self.std.logic, &self.std.bit, &self.std.character] {
                    if literal(ty, *c).is_some() && !out.iter().any(|t| t.same(ty)) {
                        out.push(ty.clone());
                    }
                }
                out
            }
            Kind::Qualified(ty, _) => vec![self.mark(ty)?],
            Kind::Unary(op, a) => {
                let types = self.guess(a)?;
                let own = self.own_operator(*op, &[a], None)?;
                match (op, own) {
                    (_, Some(func)) => vec![func.result.clone().unwrap()],
                    (Op::Truth, _) => vec![self.std.boolean.clone()],
                    (Op::Not | Op::Abs | Op::Sub, _) => types,
                    _ => types
                        .iter()
                        .filter_map(|ty| ty.array().map(|a| a.elem.clone()))
                        .collect(),
                }
            }
            Kind::Binary(op, a, b) => {
                if let Some(func) = self.own_operator(*op, &[a, b], None)? {
                    return Ok(vec![func.result.clone().unwrap()]);
                }
                self.guess_binary(*op, a, b)?
            }
            Kind::Name(_) | Kind::Select(..) | Kind::Call(..) | Kind::Attr(..) => {
                self.guess_name(e)?
            }
            Kind::Range(..) | Kind::Subtype(_) | Kind::Open | Kind::Others => Vec::new(),
        })
    }

    fn guess_binary(&mut self, op: Op, a: &Expr, b: &Expr) -> Result<Vec<Ty>> {
        use Op::*;
        Ok(match op {
            Eq | Ne | Lt | Le | Gt | Ge => vec![self.std.boolean.clone()],
            MatchEq | MatchNe | MatchLt | MatchLe | MatchGt | MatchGe => {
                let types = self.guess(a)?;
                let bit = types
                    .iter()
                    .any(|ty| ty.same(&self.std.bit) || ty.array_kind() == Some(ArrayKind::Bits));
                vec![if bit {
                    self.std.bit.clone()
                } else {
                    self.std.logic.clone()
                }]
            }
            Sll | Srl | Sla | Sra | Rol | Ror | Pow => self.guess(a)?,
            Concat => {
                let mut out: Vec<Ty> = Vec::new();
                let (ga, gb) = (self.guess(a)?, self.guess(b)?);
                for ty in ga.iter().chain(&gb) {
                    if (ty.array().is_some() || matches!(ty, Ty::AnyText))
                        && !out.iter().any(|t| t.same(ty))
                    {
                        out.push(ty.clone());
                    }
                }
                if out.iter().any(Ty::is_known) {
                    out.retain(Ty::is_known);
                }
                if out.is_empty() {
                    // Two elements make any array of them.
                    for ty in &ga {
                        if ty.is_logic() {
                            out.extend([
                                self.std.vector.clone(),
                                self.std.unsigned.clone(),
                                self.std.signed.clone(),
                            ]);
                        } else if ty.same(&self.std.character) {
                            out.push(self.std.string.clone());
                        } else if ty.same(&self.std.bit) {
                            out.push(self.std.bits.clone());
                        } else {
                            out.push(Ty::AnyGroup);
                        }
                    }
                }
                out
            }
            _ => {
                let (ga, gb) = (self.guess(a)?, self.guess(b)?);
                let mut out: Vec<Ty> = Vec::new();
                for x in &ga {
                    for y in &gb {
                        let ty = match (x, y) {
                            _ if x.fits(y) => {
                                if matches!((op, x, y), (Div, Ty::Time, Ty::Time)) {
                                    self.std.integer.clone()
                                } else if x.is_known() {
                                    x.clone()
                                } else {
                                    y.clone()
                                }
                            }
                            (Ty::Time, _) | (_, Ty::Time) => Ty::Time,
                            // `unsigned` with a number or a bit
                            (Ty::Array(_), _) => x.clone(),
                            (_, Ty::Array(_)) => y.clone(),
                            _ => continue,
                        };
                        if !out.iter().any(|t| t.same(&ty)) {
                            out.push(ty);
                        }
                    }
                }
                if out.iter().any(Ty::is_known) {
                    out.retain(Ty::is_known);
                }
                out
            }
        })
    }

    fn guess_name(&mut self, e: &Expr) -> Result<Vec<Ty>> {
        if let Kind::Call(prefix, args) = &e.kind {
            match self.named(prefix)? {
                Named::Type(ty) => return Ok(vec![ty]),
                Named::Value(value) => {
                    if let [arg] = &args[..]
                        && self.is_range(&arg.value)
                    {
                        return Ok(vec![value.ty]);
                    }
                    let mut ty = value.ty;
                    for _ in args.iter() {
                        ty = match &ty {
                            Ty::Array(a) => a.elem.clone(),
                            Ty::Line => self.std.character.clone(),
                            _ => {
                                return fail(
                                    e.pos,
                                    format!("{} is no array and no function", ty.name()),
                                );
                            }
                        };
                    }
                    return Ok(vec![ty]);
                }
                Named::Choices(list) => {
                    let mut out = Vec::new();
                    for binding in list {
                        match &binding {
                            Binding::Function(func) => {
                                if let Some(result) = &func.result {
                                    if self.accepts(func, args)? {
                                        out.push(result.clone());
                                    } else if func.params.is_empty()
                                        && let Some(array) = result.array()
                                    {
                                        out.push(array.elem.clone());
                                    }
                                }
                            }
                            Binding::Builtin(name) => {
                                out.extend(self.builtin_types(name, args)?);
                            }
                            _ => (),
                        }
                    }
                    return Ok(out);
                }
                Named::Package => return fail(e.pos, "a package is no value"),
            }
        }
        if let Kind::Attr(prefix, id, _) = &e.kind {
            return Ok(match &*id.low {
                "length" | "pos" => vec![self.std.integer.clone()],
                "event" | "stable" | "active" | "ascending" => vec![self.std.boolean.clone()],
                "image" | "simple_name" | "instance_name" | "path_name" => {
                    vec![self.std.string.clone()]
                }
                "last_event" => vec![Ty::Time],
                _ => {
                    let ty = match self.mark(prefix) {
                        Ok(ty) => ty,
                        Err(_) => self.expr(prefix, None)?.ty,
                    };
                    vec![match (&*id.low, &ty) {
                        ("left" | "right" | "high" | "low", Ty::Array(a)) => a.def.index.clone(),
                        _ => ty,
                    }]
                }
            });
        }
        Ok(match self.named(e)? {
            Named::Value(value) => vec![value.ty],
            Named::Choices(list) => {
                let mut out = Vec::new();
                for binding in list {
                    match &binding {
                        Binding::Literal(ty, _) => out.push(ty.clone()),
                        Binding::Function(func) if self.accepts(func, &[])? => {
                            out.extend(func.result.clone());
                        }
                        Binding::Builtin(name) => out.extend(self.builtin_types(name, &[])?),
                        _ => (),
                    }
                }
                out
            }
            Named::Type(ty) => {
                return fail(e.pos, format!("{} is a type, not a value", ty.name()));
            }
            Named::Package => return fail(e.pos, "a package is no value"),
        })
    }

    /// Whether the arguments fit a function's parameters.
    pub fn accepts(&mut self, func: &Rc<Func>, args: &[Assoc]) -> Result<bool> {
        let params = &func.ast.params;
        if args.len() > params.len() {
            return Ok(false);
        }
        let mut given = vec![false; params.len()];
        for (n, arg) in args.iter().enumerate() {
            let at = match arg.choices.first().map(|c| &c.kind) {
                None => n,
                Some(Kind::Name(id)) => match params.iter().position(|p| p.id.low == id.low) {
                    Some(at) => at,
                    None => return Ok(false),
                },
                Some(_) => return Ok(false),
            };
            given[at] = true;
            if matches!(arg.value.kind, Kind::Open) {
                continue;
            }
            let types = self.guess(&arg.value)?;
            if !types.iter().any(|ty| ty.fits(&func.params[at])) {
                return Ok(false);
            }
        }
        Ok(given
            .iter()
            .zip(params)
            .all(|(given, param)| *given || param.init.is_some()))
    }

    /// The project's own operator for these operands, such as `function "+"`.
    fn own_operator(
        &mut self,
        op: Op,
        args: &[&Expr],
        want: Option<&Ty>,
    ) -> Result<Option<Rc<Func>>> {
        let found = lookup(&self.scope, &format!("\"{}\"", op.text()));
        if found.is_empty() {
            return Ok(None);
        }
        let args: Vec<Assoc> = args
            .iter()
            .map(|e| Assoc {
                choices: Vec::new(),
                value: (*e).clone(),
            })
            .collect();
        for binding in found {
            if let Binding::Function(func) = binding
                && func.params.len() == args.len()
                && func.result.is_some()
                && want.is_none_or(|want| func.result.as_ref().unwrap().fits(want))
                && self.accepts(&func, &args)?
            {
                return Ok(Some(func));
            }
        }
        Ok(None)
    }

    // Names

    pub fn is_range(&mut self, e: &Expr) -> bool {
        match &e.kind {
            Kind::Range(..) | Kind::Subtype(_) => true,
            Kind::Attr(_, id, _) => matches!(&*id.low, "range" | "reverse_range"),
            Kind::Name(id) => {
                matches!(lookup(&self.scope, &id.low).first(), Some(Binding::Type(_)))
            }
            _ => false,
        }
    }

    pub fn named(&mut self, e: &Expr) -> Result<Named> {
        let bindings = |list: Vec<Binding>| -> Option<Named> {
            Some(match list.first()? {
                Binding::Type(ty) => Named::Type(ty.clone()),
                Binding::Value(value) => Named::Value(value.clone()),
                Binding::Cell(cell) => Named::Value(Ex::known(
                    match (&cell.ty, &*cell.value.borrow()) {
                        // How long the text is now.
                        (Ty::Array(a), Value::Text(text)) if a.bound.is_none() => {
                            cell.ty.with_len(text.chars().count())
                        }
                        (ty, _) => ty.clone(),
                    },
                    cell.value.borrow().clone(),
                )),
                Binding::Package(_) => Named::Package,
                Binding::Component(..) => return None,
                _ => Named::Choices(list),
            })
        };
        match &e.kind {
            Kind::Name(id) => {
                if let Some(found) = bindings(lookup(&self.scope, &id.low)) {
                    return Ok(found);
                }
                match self.package(id)? {
                    Some(_) => Ok(Named::Package),
                    None => fail(id.pos, library::hint(&id.low, &id.text)),
                }
            }
            Kind::Select(prefix, id) => {
                if let Some(scope) = self.prefix(prefix)? {
                    return match bindings(scope.here(&id.low)) {
                        Some(found) => Ok(found),
                        None => fail(id.pos, format!("this package has no `{}`", id.text)),
                    };
                }
                // `work.types`, where another name follows.
                if let Kind::Name(library) = &prefix.kind
                    && lookup(&self.scope, &library.low).is_empty()
                    && self.package(id)?.is_some()
                {
                    return Ok(Named::Package);
                }
                let value = self.expr(prefix, None)?;
                if &*id.low == "all" {
                    if matches!(value.ty, Ty::Line) && value.value().is_none() {
                        let code = self.code(&value, id.pos)?;
                        return Ok(Named::Value(Ex::code(self.std.string.clone(), code)));
                    }
                    return Ok(Named::Value(value));
                }
                Ok(Named::Value(self.field(&value, &id.low, id.pos)?))
            }
            Kind::Call(prefix, args) => match self.named(prefix)? {
                Named::Type(ty) => {
                    let [arg] = &args[..] else {
                        return fail(e.pos, "a conversion takes one value");
                    };
                    Ok(Named::Value(self.convert(&arg.value, &ty, e.pos)?))
                }
                Named::Value(value) => {
                    let mut value = value;
                    for arg in args.iter() {
                        value = self.select(value, &arg.value, prefix)?;
                    }
                    Ok(Named::Value(value))
                }
                _ => Ok(Named::Value(self.expr(e, None)?)),
            },
            _ => Ok(Named::Value(self.expr(e, None)?)),
        }
    }

    /// `value(index)` or `value(7 downto 0)`
    fn select(&mut self, value: Ex, at: &Expr, name: &Expr) -> Result<Ex> {
        let ty = match &value.ty {
            Ty::Line => Ty::Array(Rc::new(ArrayTy {
                def: match &self.std.string {
                    Ty::Array(a) => a.def.clone(),
                    _ => unreachable!(),
                },
                bound: None,
                elem: self.std.character.clone(),
            })),
            ty => ty.clone(),
        };
        let Some(array) = ty.array() else {
            return fail(at.pos, format!("{} is no array", ty.name()));
        };
        if self.is_range(at) {
            let span = self.span(at)?;
            return self.slice(&value, span, at.pos);
        }
        let index = self.expr(at, Some(&array.def.index.clone()))?;
        let index = self.fit_base(index, &array.def.index, at.pos)?;
        // A table that something looks up needs a place in the circuit.
        let value = Ex {
            ty: ty.clone(),
            ..value
        };
        let value = match (&value.v, index.value()) {
            (V::Known(known), None) if !value.ty.is_text() => {
                let name = match &name.kind {
                    Kind::Name(id) => id.text.to_string(),
                    Kind::Select(_, id) => id.text.to_string(),
                    _ => "table".to_owned(),
                };
                self.table(&name, &value.ty, known.clone(), at.pos)?
            }
            _ => value,
        };
        self.element(&value, &index, at.pos)
    }

    /// Element `index` of an array, whose index type fits.
    pub fn element(&mut self, value: &Ex, index: &Ex, pos: Pos) -> Result<Ex> {
        let Some(array) = value.ty.array() else {
            return fail(pos, format!("{} is no array", value.ty.name()));
        };
        let elem = array.elem.clone();
        let Some(bound) = array.bound else {
            if !value.ty.is_text() {
                return Err(Problem::unknown(pos, "the length isn't known here"));
            }
            if let V::Ref(place) = &value.v {
                let mut place = (**place).clone();
                place.index.push(index.clone());
                place.dims += 1;
                place.view = None;
                return Ok(Ex {
                    ty: elem,
                    v: V::Ref(Box::new(place)),
                });
            }
            let code = self.code(value, pos)?;
            let one = self.known_int(1);
            let at = self.ints(Op::Sub, index.clone(), one, pos)?;
            let at = self.index_text(&at, pos)?;
            self.module.helpers.insert(crate::stmt::CHAR);
            return Ok(Ex::code(
                elem,
                Code::one(format!("weirdo_char({}, {at})", code.text)),
            ));
        };
        if let Some(index) = index.known_int() {
            let Some(offset) = bound.offset(index) else {
                return fail(pos, format!("{index} is outside {}", value.ty.name()));
            };
            match &value.v {
                V::Known(Value::List(list)) => {
                    return Ok(Ex::known(elem, list[offset].clone()));
                }
                V::Known(Value::Text(text)) => {
                    let c = text.chars().nth(offset).unwrap_or(' ');
                    return Ok(Ex::known(elem, Value::Enum(c as u32)));
                }
                V::Group(list) => return Ok(list[offset].clone()),
                V::Code(_) if !value.ty.is_text() => {
                    let width = width(&elem, pos)?;
                    let after = (bound.len() - 1 - offset) as u64 * width;
                    return self.part(value, after, width, elem, pos);
                }
                _ => (),
            }
        }
        match &value.v {
            V::Ref(place) => {
                let mut place = (**place).clone();
                let at = self.declared(&place, bound, index, pos)?;
                place.index.push(at);
                if elem.is_bit() {
                    place.bit = true;
                    place.view = None;
                } else {
                    place.dims += 1;
                    place.view = view(&elem, self);
                }
                Ok(Ex {
                    ty: elem,
                    v: V::Ref(Box::new(place)),
                })
            }
            V::Text(_) | V::Code(_) if value.ty.is_text() => {
                let code = self.code(value, pos)?;
                let first = self.known_int(bound.left);
                let at = self.ints(Op::Sub, index.clone(), first, pos)?;
                let at = self.index_text(&at, pos)?;
                self.module.helpers.insert(crate::stmt::CHAR);
                Ok(Ex::code(
                    elem,
                    Code::one(format!("weirdo_char({}, {at})", code.text)),
                ))
            }
            _ => {
                // Shift the element to the right end.
                let width = width(&elem, pos)?;
                let code = self.code(value, pos)?;
                let first = self.known_int(bound.right);
                let steps = match bound.down {
                    true => self.ints(Op::Sub, index.clone(), first, pos)?,
                    false => self.ints(Op::Sub, first, index.clone(), pos)?,
                };
                let shift = self.ints(Op::Mul, steps, self.known_int(width as i64), pos)?;
                let shift = self.index_text(&shift, pos)?;
                Ok(Ex::code(
                    elem,
                    Code::one(format!(
                        "{width}'({} >> ({shift}))",
                        code.within(order::SHIFT)
                    )),
                ))
            }
        }
    }

    /// `width` bits of a computed value, `after` bits from its right.
    fn part(&mut self, value: &Ex, after: u64, width: u64, ty: Ty, pos: Pos) -> Result<Ex> {
        let code = self.code(value, pos)?;
        let text = match after {
            0 => format!("{width}'({})", code.text),
            _ => format!("{width}'({} >> {after})", code.within(order::SHIFT)),
        };
        Ok(Ex::code(ty, Code::one(text)))
    }

    /// An index in the numbers that the declaration of `place` uses.
    fn declared(&mut self, place: &Ref, bound: Bound, index: &Ex, pos: Pos) -> Result<Ex> {
        let Some(view) = &place.view else {
            return fail(pos, "this can't be indexed");
        };
        let index = Ex {
            ty: match &index.ty {
                Ty::Enum(def, ..) => self.int(0, def.literals.len() as i64 - 1),
                ty => ty.clone(),
            },
            v: match &index.v {
                V::Known(value) => V::Known(Value::Int(value.int())),
                v => v.clone(),
            },
        };
        if view.left.known_int() == Some(bound.left) && view.down == bound.down {
            return Ok(index);
        }
        let left = self.known_int(bound.left);
        let steps = match bound.down {
            true => self.ints(Op::Sub, left, index, pos)?,
            false => self.ints(Op::Sub, index, left, pos)?,
        };
        self.ints(
            if view.down { Op::Sub } else { Op::Add },
            view.left.clone(),
            steps,
            pos,
        )
    }

    pub fn slice(&mut self, value: &Ex, span: Span, pos: Pos) -> Result<Ex> {
        let Some(bound) = value.ty.bound() else {
            // The start of a text whose length changes.
            if span.down || !value.ty.is_text() && !matches!(value.ty, Ty::Line) {
                return Err(Problem::unknown(pos, "the length isn't known here"));
            }
            let code = self.code(value, pos)?;
            let one = self.known_int(1);
            let from = self.ints(Op::Sub, span.left.clone(), one, pos)?;
            let from = self.index_text(&from, pos)?;
            let to = self.index_text(&span.right, pos)?;
            let ty = match (span.left.known_int(), span.right.known_int()) {
                (Some(left), Some(right)) => {
                    self.std.string.with_len((right - left + 1).max(0) as usize)
                }
                _ => self.std.string.clone(),
            };
            self.module.helpers.insert(crate::stmt::PART);
            return Ok(Ex::code(
                ty,
                Code::one(format!("weirdo_part({}, {from}, {to})", code.text)),
            ));
        };
        let len = match (span.left.known_int(), span.right.known_int()) {
            (Some(left), Some(right)) => {
                let part = Bound {
                    left,
                    right,
                    down: span.down,
                };
                let len = part.len();
                if len > 0 && bound.down != span.down {
                    return fail(
                        pos,
                        format!(
                            "this goes the wrong way: use `{}`, as in {}",
                            if bound.down { "downto" } else { "to" },
                            value.ty.name()
                        ),
                    );
                }
                if len > 0 && (bound.offset(left).is_none() || bound.offset(right).is_none()) {
                    return fail(
                        pos,
                        format!(
                            "{left} {} {right} is outside {}",
                            if span.down { "downto" } else { "to" },
                            value.ty.name()
                        ),
                    );
                }
                let ty = value.ty.with_bound(part);
                match &value.v {
                    _ if len == 0 => return Ok(Ex::known(ty, Value::list(Vec::new()))),
                    V::Known(Value::List(list)) => {
                        let from = bound.offset(left).unwrap();
                        return Ok(Ex::known(ty, Value::list(list[from..from + len].to_vec())));
                    }
                    V::Known(Value::Text(text)) => {
                        let from = bound.offset(left).unwrap();
                        let text: String = text.chars().skip(from).take(len).collect();
                        return Ok(Ex::known(ty, Value::Text(text.into())));
                    }
                    V::Group(list) => {
                        let from = bound.offset(left).unwrap();
                        return Ok(Ex {
                            ty,
                            v: V::Group(Rc::new(list[from..from + len].to_vec())),
                        });
                    }
                    V::Code(_) => {
                        let elem = width(&value.ty.array().unwrap().elem, pos)?;
                        let after = bound.len() - bound.offset(left).unwrap() - len;
                        return self.part(value, after as u64 * elem, len as u64 * elem, ty, pos);
                    }
                    _ => (),
                }
                len
            }
            _ => {
                // `x(8 * i + 7 downto 8 * i)`
                let (a, b) = match span.down {
                    true => (&span.left, &span.right),
                    false => (&span.right, &span.left),
                };
                let last = self.ints(Op::Sub, a.clone(), b.clone(), pos)?;
                match last.known_int() {
                    Some(last) => (last + 1).max(0) as usize,
                    None => {
                        return Err(Problem::unknown(
                            pos,
                            "the length of this part must be known when the circuit is built",
                        ));
                    }
                }
            }
        };
        let known = span.left.known_int().is_some() && span.right.known_int().is_some();
        let ty = match (span.left.known_int(), span.right.known_int()) {
            (Some(left), Some(right)) => value.ty.with_bound(Bound {
                left,
                right,
                down: span.down,
            }),
            _ => value.ty.with_bound(match span.down {
                true => Bound {
                    left: len as i64 - 1,
                    right: 0,
                    down: true,
                },
                false => Bound {
                    left: 0,
                    right: len as i64 - 1,
                    down: false,
                },
            }),
        };
        match &value.v {
            V::Ref(place) => {
                let mut place = (**place).clone();
                let left = self.declared(&place, bound, &span.left, pos)?;
                let down = place.view.as_ref().unwrap().down;
                place.view = Some(View { left, down });
                Ok(Ex {
                    ty,
                    v: V::Ref(Box::new(place)),
                })
            }
            V::Known(known_value) if !known => {
                let value = self.table("table", &value.ty, known_value.clone(), pos)?;
                self.slice(&value, span, pos)
            }
            _ => {
                let elem = width(&value.ty.array().unwrap().elem, pos)?;
                let code = self.code(value, pos)?;
                let last = self.known_int(bound.right);
                let steps = match bound.down {
                    true => self.ints(Op::Sub, span.right, last, pos)?,
                    false => self.ints(Op::Sub, last, span.right, pos)?,
                };
                let shift = self.ints(Op::Mul, steps, self.known_int(elem as i64), pos)?;
                let shift = self.index_text(&shift, pos)?;
                Ok(Ex::code(
                    ty,
                    Code::one(format!(
                        "{}'({} >> ({shift}))",
                        len as u64 * elem,
                        code.within(order::SHIFT)
                    )),
                ))
            }
        }
    }

    pub fn field(&mut self, value: &Ex, name: &str, pos: Pos) -> Result<Ex> {
        let Ty::Record(record) = &value.ty else {
            return fail(pos, format!("{} is no record", value.ty.name()));
        };
        let Some(n) = record.fields.iter().position(|(id, _)| *id.low == *name) else {
            return fail(
                pos,
                format!("the record {} has no `{name}`", record.def.name),
            );
        };
        let (id, ty) = record.fields[n].clone();
        Ok(match &value.v {
            V::Known(known) => Ex::known(ty, known.items()[n].clone()),
            V::Group(list) => list[n].clone(),
            V::Ref(place) => {
                let mut place = (**place).clone();
                place.fields.push('_');
                place.fields.push_str(&id.text);
                place.view = view(&ty, self);
                Ex {
                    ty,
                    v: V::Ref(Box::new(place)),
                }
            }
            _ => {
                let mut after = 0;
                for (_, ty) in &record.fields[n + 1..] {
                    after += width(ty, pos)?;
                }
                let width = width(&ty, pos)?;
                return self.part(value, after, width, ty, pos);
            }
        })
    }

    // Values

    /// What a value must be here, if that is known.
    fn fold(&self, value: Ex) -> Ex {
        let V::Ref(place) = &value.v else {
            return value;
        };
        if value.ty.width() == Some(0) && value.ty.is_bits() {
            return Ex::known(value.ty, Value::list(Vec::new()));
        }
        match self.module.known.get(&place.obj.id) {
            Some(known) => match value.ty {
                Ty::Int(def, ..) => {
                    Ex::known(Ty::Int(def, known.int(), known.int()), known.clone())
                }
                ty => Ex::known(ty, known.clone()),
            },
            None => value,
        }
    }

    pub fn expr(&mut self, e: &Expr, want: Option<&Ty>) -> Result<Ex> {
        match &e.kind {
            Kind::Int(value) => {
                let Ok(number) = i64::try_from(*value) else {
                    return fail(e.pos, "this number is too large");
                };
                let ty = match want {
                    Some(Ty::Int(def, ..)) => Ty::Int(def.clone(), number, number),
                    Some(Ty::Real | Ty::AnyReal) => {
                        return fail(e.pos, format!("write {number}.0 for a real number"));
                    }
                    _ => self.int(number, number),
                };
                Ok(Ex::known(ty, Value::Int(number)))
            }
            Kind::Real(value) => Ok(Ex::known(Ty::Real, Value::Real(*value))),
            Kind::Physical(value, unit) => {
                let factor: i64 = match &*unit.low {
                    "fs" => 1,
                    "ps" => 1_000,
                    "ns" => 1_000_000,
                    "us" => 1_000_000_000,
                    "ms" => 1_000_000_000_000,
                    "sec" => 1_000_000_000_000_000,
                    "min" => 60_000_000_000_000_000,
                    _ => 3_600_000_000_000_000_000,
                };
                let time = match value.kind {
                    Kind::Int(n) => i64::try_from(n).ok().and_then(|n| n.checked_mul(factor)),
                    Kind::Real(x) => Some((x * factor as f64).round() as i64),
                    _ => None,
                };
                match time {
                    Some(time) => Ok(Ex::known(Ty::Time, Value::Time(time))),
                    None => fail(e.pos, "this time is too long"),
                }
            }
            Kind::Char(c) => self.character(*c, e, want),
            Kind::Str(text) => self.characters(text, e.pos, want, true),
            Kind::Bits(text) => self.characters(text, e.pos, want, false),
            Kind::Name(_) | Kind::Select(..) | Kind::Call(..) => {
                if let Kind::Call(prefix, args) = &e.kind {
                    let choices = match self.named(prefix)? {
                        Named::Choices(list) => list,
                        Named::Package => return fail(e.pos, "a package is no value"),
                        _ => {
                            return match self.named(e)? {
                                Named::Value(value) => Ok(self.fold(value)),
                                _ => fail(e.pos, "expected a value"),
                            };
                        }
                    };
                    return self.call(&choices, args, prefix, want);
                }
                match self.named(e)? {
                    Named::Value(value) => Ok(self.fold(value)),
                    Named::Choices(list) => {
                        for binding in &list {
                            if let Binding::Literal(ty, n) = binding
                                && want.is_none_or(|want| ty.fits(want))
                            {
                                return Ok(Ex::known(ty.clone(), Value::Enum(*n)));
                            }
                        }
                        self.call(&list, &[], e, want)
                    }
                    Named::Type(ty) => fail(e.pos, format!("{} is a type, not a value", ty.name())),
                    Named::Package => fail(e.pos, "a package is no value"),
                }
            }
            Kind::Attr(prefix, id, argument) => {
                self.attribute_value(e, prefix, id, argument.as_deref(), want)
            }
            Kind::Qualified(ty, value) => {
                let ty = self.mark(ty)?;
                let value = self.expr(value, Some(&ty))?;
                self.fit(value, &ty, e.pos)
            }
            Kind::Aggregate(list) => self.aggregate(list, e.pos, want),
            Kind::Unary(op, a) => {
                if let Some(func) = self.own_operator(*op, &[a], want)? {
                    let args = [plain_arg(a)];
                    return self.call_own(&func, &args, e.pos);
                }
                self.unary(*op, a, e.pos, want)
            }
            Kind::Binary(op, a, b) => {
                if let Some(func) = self.own_operator(*op, &[a, b], want)? {
                    let args = [plain_arg(a), plain_arg(b)];
                    return self.call_own(&func, &args, e.pos);
                }
                self.binary(*op, a, b, e.pos, want)
            }
            Kind::Range(..) | Kind::Subtype(_) => fail(e.pos, "expected a value, found a range"),
            Kind::Open => fail(e.pos, "`open` can only stand for a port"),
            Kind::Others => fail(e.pos, "`others` needs a value, as in `(others => '0')`"),
        }
    }

    /// A value that must fit `ty`.
    pub fn value(&mut self, e: &Expr, ty: &Ty) -> Result<Ex> {
        let guards = self.guards.take();
        let value = self.expr(e, Some(ty));
        self.guards = guards;
        let value = value?;
        self.check_range(&value, ty, e.pos)?;
        self.fit(value, ty, e.pos)
    }

    /// Stop the simulation if a number is outside `ty`.
    fn check_range(&mut self, value: &Ex, ty: &Ty, pos: Pos) -> Result<()> {
        let (Some(guards), Ty::Int(from, ..), Ty::Int(to, lo, hi)) =
            (self.guards.clone(), &value.ty, ty)
        else {
            return Ok(());
        };
        if !from.name.eq(&to.name) || value.known_int().is_some() {
            return Ok(());
        }
        let mut tests = Vec::new();
        for (op, limit) in [(Op::Ge, *lo), (Op::Le, *hi)] {
            let limit = Ex::known(Ty::Int(to.clone(), limit, limit), Value::Int(limit));
            let test = self.compare(op, value.clone(), limit, pos)?;
            if test.value().is_none() {
                tests.push(self.code(&test, pos)?.within(order::LESS));
            }
        }
        if tests.is_empty() {
            return Ok(());
        }
        let mut test = tests.join(" && ");
        if !guards.is_empty() {
            test = format!("!({}) || {test}", guards.join(" && "));
        }
        let shown = match (self.code(value, pos)?.text, limits(&value.ty).0) {
            (text, ..0) => format!("$signed({text})"),
            (text, _) => text,
        };
        self.module.emit(
            pos,
            format!("assert ({test}) else $fatal(1, \"%0d is outside {lo} to {hi}\", {shown});"),
        );
        Ok(())
    }

    /// The least and the greatest number that `value` can be.
    fn extremes(&self, value: &Ex) -> (i64, i64) {
        let (lo, hi) = limits(&value.ty);
        if !self.exact || value.known_int().is_some() {
            return (lo, hi);
        }
        match int_bits(lo, hi) {
            (bits, false) => (0, (1 << bits) - 1),
            (bits, true) => (-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
        }
    }

    /// Something that is true or false. VHDL-2008 takes a bit too.
    pub fn condition(&mut self, e: &Expr) -> Result<Ex> {
        let boolean = self.std.boolean.clone();
        let types = self.guess(e)?;
        if !types.iter().any(|ty| ty.fits(&boolean))
            && let Some(ty) = types.iter().find(|ty| ty.is_bit())
        {
            let value = self.expr(e, Some(&ty.clone()))?;
            return self.truth(value, e.pos);
        }
        let value = self.expr(e, Some(&boolean))?;
        if !value.ty.is_bool() {
            return fail(
                e.pos,
                format!(
                    "expected something true or false, found {}",
                    value.ty.name()
                ),
            );
        }
        Ok(value)
    }

    fn truth(&mut self, value: Ex, pos: Pos) -> Result<Ex> {
        let boolean = self.std.boolean.clone();
        if let Some(known) = value.value() {
            let one = match value.ty.enum_kind() {
                Some(EnumKind::Logic) => matches!(known, Value::Enum(3 | 7)),
                _ => known.is_true(),
            };
            return Ok(Ex::known(boolean, Value::bool(one)));
        }
        let code = self.code(&value, pos)?;
        Ok(Ex::code(
            boolean,
            Code::new(
                format!("{} === 1'b1", code.within(order::EQUAL - 1)),
                order::EQUAL,
            ),
        ))
    }

    fn character(&mut self, c: char, e: &Expr, want: Option<&Ty>) -> Result<Ex> {
        let types = self.guess(e)?;
        let fitting = types
            .iter()
            .find(|ty| want.is_some_and(|want| ty.fits(want)))
            .or(types.first());
        match fitting {
            Some(ty) => Ok(Ex::known(ty.clone(), Value::Enum(literal(ty, c).unwrap()))),
            None => fail(e.pos, format!("no type has the value '{c}'")),
        }
    }

    fn characters(&mut self, text: &str, pos: Pos, want: Option<&Ty>, quoted: bool) -> Result<Ex> {
        let ty = match want {
            Some(Ty::Line) => self.std.string.clone(),
            Some(ty) if ty.is_characters() && ty.is_known() => ty.clone(),
            Some(ty) if ty.is_known() => {
                return fail(pos, format!("expected {}, found a string", ty.name()));
            }
            _ if quoted && !text.chars().all(|c| "01".contains(c)) => self.std.string.clone(),
            _ => self.std.vector.clone(),
        };
        let len = text.chars().count();
        let full = match ty.len() {
            Some(n) if n == len => ty,
            _ => ty.with_len(len),
        };
        if full.is_text() {
            return Ok(Ex::known(full, Value::Text(text.into())));
        }
        let elem = &full.array().unwrap().elem;
        let mut out = Vec::new();
        for c in text.chars() {
            match literal(elem, c) {
                Some(n) => out.push(Value::Enum(n)),
                None => {
                    return fail(pos, format!("'{c}' is no value of {}", elem.name()));
                }
            }
        }
        Ok(Ex::known(full, Value::list(out)))
    }

    fn aggregate(&mut self, list: &[Assoc], pos: Pos, want: Option<&Ty>) -> Result<Ex> {
        match want {
            Some(ty @ Ty::Record(record)) => {
                let fields = record.fields.clone();
                let mut out: Vec<Option<Ex>> = vec![None; fields.len()];
                for (n, item) in list.iter().enumerate() {
                    let mut at = Vec::new();
                    for choice in &item.choices {
                        match &choice.kind {
                            Kind::Others => {
                                at.extend((0..fields.len()).filter(|n| out[*n].is_none()));
                            }
                            Kind::Name(id) => {
                                match fields.iter().position(|(name, _)| name.low == id.low) {
                                    Some(n) => at.push(n),
                                    None => {
                                        return fail(
                                            choice.pos,
                                            format!("{} has no `{}`", ty.name(), id.text),
                                        );
                                    }
                                }
                            }
                            _ => return fail(choice.pos, "expected the name of a field"),
                        }
                    }
                    if item.choices.is_empty() {
                        if n >= fields.len() {
                            return fail(
                                item.value.pos,
                                format!("{} has {} fields", ty.name(), fields.len()),
                            );
                        }
                        at.push(n);
                    }
                    for n in at {
                        out[n] = Some(self.value(&item.value, &fields[n].1)?);
                    }
                }
                let mut values = Vec::new();
                for (value, (id, _)) in out.into_iter().zip(&fields) {
                    match value {
                        Some(value) => values.push(value),
                        None => return fail(pos, format!("this needs a value for `{}`", id.text)),
                    }
                }
                // Keep the lengths of the values.
                let ty = Ty::Record(Rc::new(RecordTy {
                    def: record.def.clone(),
                    fields: fields
                        .iter()
                        .zip(&values)
                        .map(|((id, _), v)| (id.clone(), v.ty.clone()))
                        .collect(),
                }));
                Ok(group(ty, values))
            }
            Some(ty @ Ty::Array(array)) => {
                let elem = array.elem.clone();
                let index = array.def.index.clone();
                let mut places: Vec<(Vec<Bound>, bool, &Expr)> = Vec::new();
                let mut n = 0;
                let mut named: Option<Bound> = None;
                for item in list {
                    if item.choices.is_empty() {
                        places.push((Vec::new(), false, &item.value));
                        n += 1;
                        continue;
                    }
                    let mut at = Vec::new();
                    let mut others = false;
                    for choice in &item.choices {
                        if matches!(choice.kind, Kind::Others) {
                            others = true;
                            continue;
                        }
                        let bound = if self.is_range(choice) {
                            self.fixed(choice)?.0
                        } else {
                            let at = self.constant(choice, Some(&index))?.int();
                            Bound {
                                left: at,
                                right: at,
                                down: false,
                            }
                        };
                        let (lo, hi) = (bound.left.min(bound.right), bound.left.max(bound.right));
                        named = Some(match named {
                            Some(all) => Bound {
                                left: all.left.min(lo),
                                right: all.right.max(hi),
                                down: false,
                            },
                            None => Bound {
                                left: lo,
                                right: hi,
                                down: false,
                            },
                        });
                        at.push(bound);
                    }
                    places.push((at, others, &item.value));
                }
                let others = places.iter().any(|(_, others, _)| *others);
                let bound = match (array.bound, named) {
                    (Some(bound), _) => bound,
                    (None, _) if others => {
                        return Err(Problem::unknown(pos, "`others` needs a type with a length"));
                    }
                    (None, Some(bound)) => bound,
                    (None, None) => match ty.with_len(n).bound() {
                        // The type says where its index starts.
                        Some(b) if b.down => Bound {
                            left: 0,
                            right: n as i64 - 1,
                            down: false,
                        },
                        Some(b) => b,
                        None => unreachable!(),
                    },
                };
                let full = ty.with_bound(bound);
                let len = bound.len();
                let mut out: Vec<Option<Ex>> = vec![None; len];
                let mut next = 0;
                for (at, _, value) in places.iter().filter(|(_, others, _)| !others) {
                    if at.is_empty() {
                        // VHDL-2008 takes parts of the array too.
                        let types = self.guess(value)?;
                        let part = !types.iter().any(|t| t.fits(&elem))
                            && types.iter().any(|t| t.fits(ty));
                        if part {
                            let value = self.expr(value, Some(&open(ty)))?;
                            for n in 0..value.ty.len().unwrap_or(0) {
                                let item = self.nth(&value, n, pos)?;
                                if next < len {
                                    out[next] = Some(item);
                                }
                                next += 1;
                            }
                            continue;
                        }
                        let item = self.value(value, &elem)?;
                        if next < len {
                            out[next] = Some(item);
                        }
                        next += 1;
                        continue;
                    }
                    let item = self.value(value, &elem)?;
                    for range in at {
                        for n in 0..range.len() {
                            let index = range.index(n);
                            match bound.offset(index) {
                                Some(offset) => out[offset] = Some(item.clone()),
                                None => {
                                    return fail(
                                        value.pos,
                                        format!("{index} is outside {}", full.name()),
                                    );
                                }
                            }
                        }
                    }
                }
                if next > len {
                    return fail(
                        pos,
                        format!("this has {next} values, and {} takes {len}", full.name()),
                    );
                }
                if let Some((_, _, value)) = places.iter().find(|(_, others, _)| *others)
                    && out.iter().any(Option::is_none)
                {
                    let item = self.value(value, &elem)?;
                    for slot in &mut out {
                        slot.get_or_insert_with(|| item.clone());
                    }
                }
                let missing = out.iter().filter(|v| v.is_none()).count();
                if missing > 0 {
                    return fail(
                        pos,
                        format!(
                            "this has {} values, and {} takes {len}. Add `others`",
                            len - missing,
                            full.name()
                        ),
                    );
                }
                let mut full = full;
                if let Some(Some(first)) = out.first()
                    && let Ty::Array(a) = &full
                {
                    full = Ty::Array(Rc::new(ArrayTy {
                        def: a.def.clone(),
                        bound: a.bound,
                        elem: first.ty.clone(),
                    }));
                }
                if let Some(array) = full.array()
                    && array.elem.is_int()
                {
                    full = Ty::Array(Rc::new(ArrayTy {
                        def: array.def.clone(),
                        bound: array.bound,
                        elem: elem.clone(),
                    }));
                }
                Ok(group(full, out.into_iter().flatten().collect()))
            }
            Some(ty) if ty.is_known() => fail(
                pos,
                format!("expected {}, found a list of values", ty.name()),
            ),
            _ => fail(
                pos,
                "the type of this list isn't clear. Name it, as in `my_type'(...)`",
            ),
        }
    }

    /// Element `n` from the left.
    pub fn nth(&mut self, value: &Ex, n: usize, pos: Pos) -> Result<Ex> {
        let Some(bound) = value.ty.bound() else {
            return Err(Problem::unknown(pos, "the length isn't known here"));
        };
        let index = self.known_int(bound.index(n));
        self.element(value, &index, pos)
    }

    /// Check that `value` can go where `ty` is, and give it the limits of `ty`.
    pub fn fit(&mut self, value: Ex, ty: &Ty, pos: Pos) -> Result<Ex> {
        let value = self.fit_base(value, ty, pos)?;
        match (&value.ty, ty) {
            (Ty::Int(..), Ty::Int(def, lo, hi)) => {
                if let Some(number) = value.known_int() {
                    if number < *lo || number > *hi {
                        return fail(
                            pos,
                            format!("{number} is outside {}, from {lo} to {hi}", def.name),
                        );
                    }
                    return Ok(Ex::known(ty.clone(), Value::Int(number)));
                }
                let Ty::Int(_, from, to) = value.ty else {
                    unreachable!()
                };
                if (from, to) == (*lo, *hi) {
                    return Ok(value);
                }
                let (bits, _) = int_bits(*lo, *hi);
                let code = self.widen(&value, bits, pos)?;
                Ok(Ex::code(ty.clone(), code))
            }
            (Ty::Array(a), Ty::Array(b)) => {
                if let (Some(from), Some(to)) = (a.bound, b.bound)
                    && from.len() != to.len()
                    && !matches!(value.ty.array_kind(), Some(ArrayKind::Text))
                {
                    return fail(
                        pos,
                        format!(
                            "this has {} elements, and {} takes {}",
                            from.len(),
                            ty.name(),
                            to.len()
                        ),
                    );
                }
                if value.ty.is_text() || b.bound.is_none() {
                    return Ok(value);
                }
                // The elements keep their own type if it has a length.
                Ok(Ex {
                    ty: match a.bound {
                        Some(_) => value.ty.with_bound(b.bound.unwrap()),
                        None => ty.clone(),
                    },
                    v: value.v,
                })
            }
            _ => Ok(value),
        }
    }

    /// Check that `value` has the type of `ty`, whatever its limits.
    pub fn fit_base(&mut self, value: Ex, ty: &Ty, pos: Pos) -> Result<Ex> {
        if value.ty.same(ty) || matches!((&value.ty, ty), (Ty::Real, Ty::Real)) {
            return Ok(value);
        }
        if matches!(ty, Ty::Line) && value.ty.is_text() {
            return Ok(value);
        }
        if ty.is_text() && matches!(value.ty, Ty::Line) {
            return Ok(value);
        }
        let mut text = format!("expected {}, found {}", ty.name(), value.ty.name());
        match (&value.ty, ty) {
            (from, to) if from.is_bits() && to.is_bits() => {
                text += &format!(". Convert it with {}(...)", to.array().unwrap().def.name);
            }
            (Ty::Int(..), to) if to.is_bits() => {
                let name = match to.array_kind() {
                    Some(ArrayKind::Signed) => "to_signed(..., length)".to_owned(),
                    Some(ArrayKind::Unsigned) => "to_unsigned(..., length)".to_owned(),
                    _ => format!("{}(to_unsigned(..., length))", to.array().unwrap().def.name),
                };
                text += &format!(". Convert it with {name}");
            }
            (from, Ty::Int(..)) if from.is_number() => {
                text += ". Convert it with to_integer(...)";
            }
            (from, Ty::Int(..)) if from.array_kind() == Some(ArrayKind::Logic) => {
                text += ". Convert it with to_integer(unsigned(...))";
            }
            (from, to) if from.is_bool() && to.is_logic() => {
                text += ". Write `'1' when ... else '0'`";
            }
            _ => (),
        }
        fail(pos, text)
    }

    /// `ty(value)`
    fn convert(&mut self, value: &Expr, ty: &Ty, pos: Pos) -> Result<Ex> {
        let types = self.guess(value)?;
        // `unsigned("0101")` isn't clear to VHDL, but it is to people.
        let want = match types.iter().find(|t| t.is_known()) {
            None if matches!(ty, Ty::Real) || ty.is_int() => None,
            Some(_) => types.iter().find(|t| t.fits(ty)).cloned(),
            None => Some(open(ty)),
        };
        let from = self.expr(value, want.as_ref())?;
        match (&from.ty, ty) {
            (Ty::Int(..), Ty::Int(def, lo, hi)) => {
                let (from_lo, from_hi) = limits(&from.ty);
                let ty = Ty::Int(def.clone(), from_lo.max(*lo), from_hi.min(*hi).max(*lo));
                let renamed = Ex {
                    ty: Ty::Int(def.clone(), from_lo, from_hi),
                    v: from.v,
                };
                match renamed.known_int() {
                    Some(_) => self.fit(renamed, &Ty::Int(def.clone(), *lo, *hi), pos),
                    None if limits(&ty) == (from_lo, from_hi) => Ok(renamed),
                    None => self.fit(renamed, &ty, pos),
                }
            }
            (Ty::Real, Ty::Int(def, lo, hi)) => match from.value() {
                Some(known) => {
                    let number = known.real().round() as i64;
                    let value = Ex::known(Ty::Int(def.clone(), number, number), Value::Int(number));
                    self.fit(value, ty, pos)
                }
                None => {
                    let code = self.code(&from, pos)?;
                    let full = Ty::Int(def.clone(), i32::MIN as i64, i32::MAX as i64);
                    let value = Ex::code(
                        full,
                        Code::one(format!(
                            "32'($rtoi($floor({} + 0.5)))",
                            code.within(order::PLUS)
                        )),
                    );
                    self.fit(value, &Ty::Int(def.clone(), *lo, *hi), pos)
                }
            },
            (Ty::Int(..), Ty::Real) => match from.value() {
                Some(known) => Ok(Ex::known(Ty::Real, Value::Real(known.int() as f64))),
                None => {
                    let text = self.printed(&from, pos)?;
                    Ok(Ex::code(Ty::Real, Code::one(format!("$itor({text})"))))
                }
            },
            (Ty::Real, Ty::Real) => Ok(from),
            (Ty::Array(a), Ty::Array(b)) if related(&a.elem, &b.elem) => {
                let bound = match b.bound {
                    Some(bound) => Some(bound),
                    None => a.bound,
                };
                if let (Some(x), Some(y)) = (a.bound, b.bound)
                    && x.len() != y.len()
                {
                    return fail(
                        pos,
                        format!(
                            "this has {} elements, and {} takes {}",
                            x.len(),
                            ty.name(),
                            y.len()
                        ),
                    );
                }
                Ok(Ex {
                    ty: Ty::Array(Rc::new(ArrayTy {
                        def: b.def.clone(),
                        bound,
                        elem: match b.elem.is_bit() {
                            true => b.elem.clone(),
                            false => a.elem.clone(),
                        },
                    })),
                    v: from.v,
                })
            }
            (a, b) if a.same(b) => self.fit(from, ty, pos),
            (Ty::Int(..), to) if to.is_bits() => self.fit_base(from, ty, pos),
            (a, b) => fail(
                pos,
                format!("{} has no conversion to {}", a.name(), b.name()),
            ),
        }
    }

    // Verilog

    /// The value as Verilog with exactly the bits of its type.
    pub fn code(&mut self, value: &Ex, pos: Pos) -> Result<Code> {
        match &value.v {
            V::Known(known) => self.literal(&value.ty, known, pos),
            V::Code(code) if code.counter => {
                let bits = width(&value.ty, pos)?;
                Ok(Code::one(format!("{bits}'({})", code.text)))
            }
            V::Code(code) => Ok(code.clone()),
            V::Ref(place) => self.read(place, &value.ty, pos),
            V::Group(list) => {
                let parts = list.clone();
                self.join(&parts, pos)
            }
            V::Text(pieces) => {
                let (format, args) = printf(pieces);
                Ok(Code::one(match args.is_empty() {
                    true => format!("\"{}\"", format.replace("%%", "%")),
                    false => format!("$sformatf(\"{format}\"{args})"),
                }))
            }
        }
    }

    /// `{a, b}`
    pub fn join(&mut self, parts: &[Ex], pos: Pos) -> Result<Code> {
        let mut out: Vec<String> = Vec::new();
        let mut known = String::new();
        // Equal parts in a row, as `{8{a}}`.
        let mut last: Option<(String, usize)> = None;
        let flush = |out: &mut Vec<String>, last: &mut Option<(String, usize)>| {
            if let Some((text, count)) = last.take() {
                out.push(match count {
                    1 => text,
                    _ => format!("{{{count}{{{text}}}}}"),
                });
            }
        };
        for part in parts {
            if width(&part.ty, pos)? == 0 {
                continue;
            }
            if let Some(value) = part.value()
                && part.ty.enum_kind() != Some(EnumKind::Own)
            {
                flush(&mut out, &mut last);
                value.bits(&part.ty, &mut known);
                continue;
            }
            if !known.is_empty() {
                out.push(verilog(&std::mem::take(&mut known)));
            }
            let text = self.code(part, pos)?.text;
            match &mut last {
                Some((before, count)) if *before == text => *count += 1,
                _ => {
                    flush(&mut out, &mut last);
                    last = Some((text, 1));
                }
            }
        }
        flush(&mut out, &mut last);
        if !known.is_empty() {
            out.push(verilog(&known));
        }
        Ok(match out.len() {
            0 => return fail(pos, "this has no elements"),
            1 => Code::one(match out[0].starts_with('{') {
                true => out.remove(0),
                // Of its own size, whatever is around it.
                false => format!("{{{}}}", out.remove(0)),
            }),
            _ => Code::one(format!("{{{}}}", out.join(", "))),
        })
    }

    pub fn literal(&mut self, ty: &Ty, value: &Value, pos: Pos) -> Result<Code> {
        Ok(Code::one(match (ty, value) {
            (Ty::Enum(def, ..), Value::Enum(n)) if def.kind == EnumKind::Own => {
                self.state_name(def, *n)
            }
            (Ty::Int(_, lo, hi), Value::Int(n)) if *n >= 0 => {
                let (bits, _) = int_bits(*lo, (*hi).max(*n));
                format!("{bits}'d{n}")
            }
            (Ty::Real, value) => {
                let text = format!("{:?}", value.real());
                text
            }
            (Ty::Time, Value::Time(fs)) => format!("{}", fs / 1000),
            (_, Value::Text(text)) => quoted(text),
            _ => {
                let mut bits = String::new();
                value.bits(ty, &mut bits);
                if bits.is_empty() {
                    return fail(pos, "this has no elements");
                }
                verilog(&bits)
            }
        }))
    }

    /// A number with `bits` bits.
    pub fn widen(&mut self, value: &Ex, bits: u32, pos: Pos) -> Result<Code> {
        if let Some(number) = value.known_int() {
            if number >= 0 {
                let number = number & ((1_i64 << bits.min(62)) - 1);
                return Ok(Code::one(format!("{bits}'d{number}")));
            }
            let mut text = String::new();
            for bit in (0..bits).rev() {
                text.push(if number >> bit.min(63) & 1 == 1 {
                    '1'
                } else {
                    '0'
                });
            }
            return Ok(Code::one(verilog(&text)));
        }
        if let V::Code(code) = &value.v
            && code.counter
        {
            return Ok(Code {
                sum: code.sum.clone(),
                ..Code::one(format!("{bits}'({})", code.text))
            });
        }
        let (lo, hi) = limits(&value.ty);
        let (own, signed) = int_bits(lo, hi);
        let code = self.code(value, pos)?;
        let sum = self.sum_of(value);
        Ok(Code {
            sum,
            ..stretch(&code, own as u64, bits as u64, signed)
        })
    }

    /// A number as an index, where its size doesn't matter.
    pub fn index_text(&mut self, value: &Ex, pos: Pos) -> Result<String> {
        if let Some(number) = value.known_int() {
            return Ok(number.to_string());
        }
        if let V::Code(code) = &value.v
            && code.counter
        {
            return Ok(code.text.clone());
        }
        let code = self.code(value, pos)?;
        Ok(match limits(&value.ty).0 < 0 {
            true => format!("$signed({})", code.text),
            false => code.text,
        })
    }

    /// A number as `$display` takes it.
    pub fn printed(&mut self, value: &Ex, pos: Pos) -> Result<String> {
        self.index_text(value, pos)
    }

    pub fn sum_of(&mut self, value: &Ex) -> Option<Sum> {
        match &value.v {
            V::Known(known) => Some(Sum {
                plus: known.int(),
                ..Sum::default()
            }),
            V::Code(Code { sum: Some(sum), .. }) => Some(sum.clone()),
            V::Code(code) => Some(Sum {
                terms: [(code.text.clone(), 1)].into(),
                plus: 0,
            }),
            V::Ref(_) => {
                let text = self.quiet(value).ok()?;
                Some(Sum {
                    terms: [(text, 1)].into(),
                    plus: 0,
                })
            }
            _ => None,
        }
    }

    // Operators

    /// Numbers of the type `integer` and others like it.
    pub fn ints(&mut self, op: Op, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        let def = match (&a.ty, &b.ty) {
            (Ty::Int(x, ..), Ty::Int(y, ..)) => {
                if a.value().is_some() && b.value().is_none() {
                    y.clone()
                } else {
                    x.clone()
                }
            }
            _ => return fail(pos, "expected a whole number"),
        };
        let (x, y) = (a.known_int(), b.known_int());
        if let (Some(x), Some(y)) = (x, y) {
            let (x, y) = (x as i128, y as i128);
            let out = match op {
                Op::Add => x + y,
                Op::Sub => x - y,
                Op::Mul => x * y,
                Op::Div | Op::Mod | Op::Rem if y == 0 => return fail(pos, "this divides by 0"),
                Op::Div => x / y,
                Op::Rem => x % y,
                Op::Mod => ((x % y) + y) % y,
                Op::Pow if y < 0 => return fail(pos, "this power is below 0"),
                _ => match x.checked_pow(y as u32) {
                    Some(out) => out,
                    None => return fail(pos, "this number is too large"),
                },
            };
            let Ok(out) = i64::try_from(out) else {
                return fail(pos, "this number is too large");
            };
            return Ok(Ex::known(Ty::Int(def, out, out), Value::Int(out)));
        }
        let (al, ah) = limits(&a.ty);
        let (bl, bh) = limits(&b.ty);
        let (al, ah, bl, bh) = (al as i128, ah as i128, bl as i128, bh as i128);
        let sum = match op {
            Op::Add | Op::Sub => match (self.sum_of(&a), self.sum_of(&b)) {
                (Some(x), Some(y)) => x.add(&y, if op == Op::Add { 1 } else { -1 }),
                _ => None,
            },
            Op::Mul => match (self.sum_of(&a), self.sum_of(&b)) {
                (Some(sum), _) if y.is_some() => sum.times(y.unwrap()),
                (_, Some(sum)) if x.is_some() => sum.times(x.unwrap()),
                _ => None,
            },
            _ => None,
        };
        if let Some(sum) = &sum
            && sum.terms.is_empty()
        {
            return Ok(Ex::known(
                Ty::Int(def, sum.plus, sum.plus),
                Value::Int(sum.plus),
            ));
        }
        match (op, x, y) {
            (Op::Add | Op::Sub, _, Some(0)) => return Ok(a),
            (Op::Add, Some(0), _) => return Ok(b),
            (Op::Mul | Op::Div, _, Some(1)) => return Ok(a),
            (Op::Mul, Some(1), _) => return Ok(b),
            _ => (),
        }
        let four = |f: fn(i128, i128) -> i128| {
            let all = [f(al, bl), f(al, bh), f(ah, bl), f(ah, bh)];
            (*all.iter().min().unwrap(), *all.iter().max().unwrap())
        };
        let (lo, hi) = match op {
            Op::Add => (al + bl, ah + bh),
            Op::Sub => (al - bh, ah - bl),
            Op::Mul => four(|a, b| a.saturating_mul(b)),
            Op::Div if bl > 0 => four(|a, b| a / b),
            Op::Div => {
                let most = ah.abs().max(al.abs());
                (if al >= 0 && bl >= 0 { 0 } else { -most }, most)
            }
            Op::Mod => {
                let (lo, hi) = (if bl < 0 { bl + 1 } else { 0 }, (bh - 1).max(0));
                (lo, if al >= 0 && bl >= 0 { hi.min(ah) } else { hi })
            }
            Op::Rem => {
                let most = (bl.abs().max(bh.abs()) - 1).max(0);
                (
                    if al < 0 { (-most).max(al) } else { 0 },
                    if ah > 0 { most.min(ah) } else { 0 },
                )
            }
            _ => match x {
                // `2 ** n`
                Some(x) if x > 0 && x.count_ones() == 1 => {
                    let most = bh.clamp(0, 31) as u32;
                    (
                        1,
                        (x.checked_pow(most).unwrap_or(i64::MAX) as i128).min(i32::MAX as i128),
                    )
                }
                _ => {
                    return Err(Problem::unknown(
                        pos,
                        "a circuit only takes powers of 2, as in `2 ** n`",
                    ));
                }
            },
        };
        let limit = |n: i128| n.clamp(-(1 << 62), (1 << 62) - 1) as i64;
        let (lo, hi) = (limit(lo), limit(hi));
        let ty = Ty::Int(def, lo, hi);
        // Counters of loops work with 32 bits.
        let plain = |v: &Ex| match &v.v {
            V::Known(value) => {
                let n = value.int();
                Some(Code::new(
                    n.to_string(),
                    if n < 0 { order::UNARY } else { order::ONE },
                ))
            }
            V::Code(code) if code.counter => Some(code.clone()),
            _ => None,
        };
        let symbol = match op {
            Op::Add => ("+", order::PLUS),
            Op::Sub => ("-", order::PLUS),
            Op::Mul => ("*", order::TIMES),
            Op::Div => ("/", order::TIMES),
            Op::Mod | Op::Rem => ("%", order::TIMES),
            _ => ("<<", order::SHIFT),
        };
        if let (Some(p), Some(q)) = (plain(&a), plain(&b))
            && op != Op::Pow
            && (op != Op::Mod || al >= 0)
        {
            return Ok(Ex::code(
                ty,
                Code {
                    sum,
                    counter: true,
                    ..Code::new(
                        format!(
                            "{} {} {}",
                            p.within(symbol.1),
                            symbol.0,
                            q.within(symbol.1 - 1)
                        ),
                        symbol.1,
                    )
                },
            ));
        }
        let (bits, _) = int_bits(lo, hi);
        let code = match op {
            Op::Add | Op::Sub | Op::Mul => {
                let p = self.widen(&a, bits, pos)?;
                let q = self.widen(&b, bits, pos)?;
                Code::new(
                    format!(
                        "{} {} {}",
                        p.within(symbol.1),
                        symbol.0,
                        q.within(symbol.1 - 1)
                    ),
                    symbol.1,
                )
            }
            Op::Div | Op::Mod | Op::Rem => {
                let (low, high) = (limit(al.min(bl)), limit(ah.max(bh)));
                let (wide, signed) = int_bits(low, high);
                let p = self.widen(&a, wide, pos)?;
                let q = self.widen(&b, wide, pos)?;
                if !signed {
                    let text = format!("{} {} {}", p.within(2), symbol.0, q.within(2));
                    stretch(
                        &Code::new(text, order::TIMES),
                        wide as u64,
                        bits as u64,
                        false,
                    )
                } else {
                    let (p, q) = (
                        format!("$signed({})", p.text),
                        format!("$signed({})", q.text),
                    );
                    let text = match op {
                        Op::Mod => format!("(({p} % {q}) + {q}) % {q}"),
                        _ => format!("{p} {} {q}", symbol.0),
                    };
                    let own = Code::one(format!("$unsigned({text})"));
                    match wide.cmp(&bits) {
                        std::cmp::Ordering::Equal => own,
                        _ => stretch(&own, wide as u64, bits as u64, true),
                    }
                }
            }
            _ => {
                let one = format!("{bits}'d1");
                let base = x.unwrap();
                if base.count_ones() != 1 {
                    return fail(pos, "a circuit only takes powers of 2, as in `2 ** n`");
                }
                let step = base.trailing_zeros() as i64;
                let shift = self.ints(Op::Mul, b, self.known_int(step), pos)?;
                Code::new(
                    format!("{one} << {}", self.index_code(&shift, pos)?),
                    order::SHIFT,
                )
            }
        };
        Ok(Ex::code(ty, Code { sum, ..code }))
    }

    fn index_code(&mut self, value: &Ex, pos: Pos) -> Result<String> {
        let text = self.index_text(value, pos)?;
        let simple = text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'[' | b']' | b'\''));
        Ok(if simple { text } else { format!("({text})") })
    }

    fn unary(&mut self, op: Op, a: &Expr, pos: Pos, want: Option<&Ty>) -> Result<Ex> {
        let value = match op {
            Op::Truth => {
                let ty = self.guess(a)?.into_iter().find(Ty::is_bit);
                let value = self.expr(a, ty.as_ref())?;
                return self.truth(value, pos);
            }
            Op::Not | Op::Abs | Op::Sub => self.expr(a, want)?,
            _ => self.expr(a, None)?,
        };
        match op {
            Op::Not => {
                if value.ty.is_bool() {
                    return self.not(value, pos);
                }
                if !value.ty.is_bit() && !value.ty.is_bits() {
                    return fail(pos, format!("{} has no `not`", value.ty.name()));
                }
                if let Some(known) = value.value() {
                    let out = map_bits(&value.ty, &known, &|bit| match bit {
                        Some(true) => Some(false),
                        Some(false) => Some(true),
                        None => None,
                    });
                    return Ok(Ex::known(value.ty, out));
                }
                let code = self.code(&value, pos)?;
                Ok(Ex::code(
                    value.ty,
                    Code::new(format!("~{}", code.within(order::ONE)), order::UNARY),
                ))
            }
            Op::Sub | Op::Abs => match &value.ty {
                Ty::Int(..) => {
                    let zero = self.known_int(0);
                    if op == Op::Sub {
                        return self.ints(Op::Sub, zero, value, pos);
                    }
                    if let Some(number) = value.known_int() {
                        return Ok(self.known_int(number.abs()));
                    }
                    let (lo, hi) = limits(&value.ty);
                    if lo >= 0 {
                        return Ok(value);
                    }
                    let less = self.compare(Op::Lt, value.clone(), zero.clone(), pos)?;
                    let minus = self.ints(Op::Sub, zero, value.clone(), pos)?;
                    let ty = self.int(0, hi.max(-lo));
                    let bits = int_bits(0, hi.max(-lo)).0;
                    let (a, b) = (
                        self.widen(&minus, bits, pos)?,
                        self.widen(&value, bits, pos)?,
                    );
                    self.either(&less, a, b, ty, pos)
                }
                Ty::Real => Ok(match value.value() {
                    Some(known) if op == Op::Abs => {
                        Ex::known(Ty::Real, Value::Real(known.real().abs()))
                    }
                    Some(known) => Ex::known(Ty::Real, Value::Real(-known.real())),
                    None => {
                        let code = self.code(&value, pos)?;
                        Ex::code(
                            Ty::Real,
                            match op {
                                Op::Abs => Code::one(format!("$abs({})", code.text)),
                                _ => {
                                    Code::new(format!("-{}", code.within(order::ONE)), order::UNARY)
                                }
                            },
                        )
                    }
                }),
                Ty::Time => match value.value() {
                    Some(Value::Time(t)) => Ok(Ex::known(
                        Ty::Time,
                        Value::Time(if op == Op::Abs { t.abs() } else { -t }),
                    )),
                    _ => {
                        let code = self.code(&value, pos)?;
                        Ok(Ex::code(
                            Ty::Time,
                            Code::new(format!("-{}", code.within(order::ONE)), order::UNARY),
                        ))
                    }
                },
                ty if ty.is_number() || self.arithmetic(ty).is_some() => {
                    let signed = ty.array_kind() == Some(ArrayKind::Signed)
                        || self.arithmetic(ty) == Some(true);
                    let ty = ty.clone();
                    let len = ty.len().unwrap_or(0);
                    if let Some(known) = value.value() {
                        let Some(number) = number(&known, signed) else {
                            let all = vec![UNKNOWN; len];
                            return Ok(Ex::known(ty, Value::list(all)));
                        };
                        let out = if op == Op::Abs { number.abs() } else { -number };
                        return Ok(Ex::known(ty, from_number(out, len)));
                    }
                    let code = self.code(&value, pos)?;
                    let minus = Code::new(format!("-{}", code.within(order::ONE)), order::UNARY);
                    if op == Op::Sub {
                        return Ok(Ex::code(ty, minus));
                    }
                    if !signed {
                        return Ok(value);
                    }
                    let sign = self.nth(&value, 0, pos)?;
                    let sign = self.truth(sign, pos)?;
                    self.either(&sign, minus, code, ty, pos)
                }
                ty => fail(pos, format!("{} has no `{}`", ty.name(), op.text())),
            },
            // One bit out of all of them.
            _ => {
                if !value.ty.is_bits() {
                    return fail(
                        pos,
                        format!("`{}` of one value needs an array of bits", op.text()),
                    );
                }
                let elem = value.ty.array().unwrap().elem.clone();
                if let Some(known) = value.value() {
                    let mut out = Some(matches!(op, Op::And | Op::Nand));
                    for item in known.items() {
                        out = logic(op, out, to_bit(&elem, item));
                    }
                    if matches!(op, Op::Nand | Op::Nor | Op::Xnor) {
                        out = out.map(|b| !b);
                    }
                    return Ok(Ex::known(elem.clone(), from_bit(&elem, out)));
                }
                let code = self.code(&value, pos)?;
                let symbol = match op {
                    Op::And => "&",
                    Op::Nand => "~&",
                    Op::Or => "|",
                    Op::Nor => "~|",
                    Op::Xor => "^",
                    _ => "~^",
                };
                Ok(Ex::code(
                    elem,
                    Code::new(format!("{symbol}{}", code.within(order::ONE)), order::UNARY),
                ))
            }
        }
    }

    pub fn not(&mut self, value: Ex, pos: Pos) -> Result<Ex> {
        if let Some(known) = value.value() {
            return Ok(self.boolean(!known.is_true()));
        }
        let code = self.code(&value, pos)?;
        Ok(Ex::code(
            value.ty,
            Code::new(format!("!{}", code.within(order::ONE)), order::UNARY),
        ))
    }

    /// `condition ? a : b`
    pub fn either(&mut self, condition: &Ex, a: Code, b: Code, ty: Ty, pos: Pos) -> Result<Ex> {
        if let Some(known) = condition.value() {
            return Ok(Ex::code(ty, if known.is_true() { a } else { b }));
        }
        let condition = self.code(condition, pos)?;
        Ok(Ex::code(
            ty,
            Code::new(
                format!(
                    "{} ? {} : {}",
                    condition.within(order::EITHER),
                    a.within(order::EITHER),
                    b.within(order::CHOICE)
                ),
                order::CHOICE,
            ),
        ))
    }

    /// How a library lets plain vectors count: signed or not.
    fn arithmetic(&self, ty: &Ty) -> Option<bool> {
        if ty.array_kind() != Some(ArrayKind::Logic) {
            return None;
        }
        match lookup(&self.scope, " arithmetic").first() {
            Some(Binding::Builtin(kind)) => Some(*kind == "signed"),
            _ => None,
        }
    }

    /// The operands of a sum, comparison or logic operator.
    fn pair(&mut self, a: &Expr, b: &Expr, want: Option<&Ty>) -> Result<Option<(Ty, Ty)>> {
        let (ga, gb) = (self.guess(a)?, self.guess(b)?);
        let mut found: Vec<(Ty, Ty)> = Vec::new();
        for x in &ga {
            for y in &gb {
                if x.fits(y) {
                    let ty = if x.is_known() { x } else { y };
                    found.push((ty.clone(), ty.clone()));
                }
            }
        }
        if found.is_empty() {
            for x in &ga {
                for y in &gb {
                    found.push((x.clone(), y.clone()));
                }
            }
        }
        if let Some(want) = want
            && let Some(at) = found
                .iter()
                .position(|(x, y)| x.is_known() && (x.fits(want) || y.fits(want)))
        {
            return Ok(Some(found.swap_remove(at)));
        }
        let known = found.iter().position(|(x, y)| x.is_known() && y.is_known());
        Ok(match known {
            Some(at) => Some(found.swap_remove(at)),
            None => found.into_iter().next(),
        })
    }

    fn binary(&mut self, op: Op, a: &Expr, b: &Expr, pos: Pos, want: Option<&Ty>) -> Result<Ex> {
        use Op::*;
        if op == Concat {
            return self.concat(a, b, pos, want);
        }
        if matches!(op, Sll | Srl | Sla | Sra | Rol | Ror) {
            let value = self.expr(a, want)?;
            let count = self.expr(b, Some(&self.std.integer.clone()))?;
            return self.shift(op, value, count, pos);
        }
        let logical = matches!(op, And | Or | Nand | Nor | Xor | Xnor);
        let arithmetic = matches!(op, Add | Sub | Mul | Div | Mod | Rem | Pow);
        let want = want.filter(|_| logical || arithmetic).map(open);
        let Some((x, y)) = self.pair(a, b, want.as_ref())? else {
            // Say what is wrong with an operand, if one is.
            self.expr(a, None)?;
            self.expr(b, None)?;
            return fail(pos, format!("these values have no `{}`", op.text()));
        };
        // A bare text or list on both sides
        let settle = |ty: &Ty, other: &Ty, e: &Self| -> Option<Ty> {
            match (ty, other) {
                (Ty::AnyText, _) if want.is_some() => want.clone(),
                (Ty::AnyText, Ty::AnyText) => Some(e.std.string.clone()),
                (Ty::AnyText | Ty::AnyGroup, other) if other.is_known() => Some(open(other)),
                (ty, _) if ty.is_known() => Some(ty.clone()),
                _ => None,
            }
        };
        let (tx, ty) = (settle(&x, &y, self), settle(&y, &x, self));
        if matches!(
            (&a.kind, &b.kind),
            (_, Kind::Aggregate(_)) | (Kind::Aggregate(_), _)
        ) {
            // `(others => '0')` takes the length of the other side.
            let first = matches!(a.kind, Kind::Aggregate(_));
            let (known, list) = if first { (b, a) } else { (a, b) };
            let known = self.expr(known, if first { ty.as_ref() } else { tx.as_ref() })?;
            let list = self.expr(list, Some(&known.ty))?;
            let (a, b) = if first { (list, known) } else { (known, list) };
            return self.operate(op, a, b, pos);
        }
        let a = self.expr(a, tx.as_ref())?;
        // The right side of `and` may only make sense if the left one is true.
        if a.ty.is_bool()
            && let Some(known) = a.value()
            && matches!((op, known.is_true()), (And, false) | (Or, true))
        {
            return Ok(a);
        }
        let b = self.expr(b, ty.as_ref())?;
        self.operate(op, a, b, pos)
    }

    fn no_operator<T>(&self, op: Op, a: &Ex, b: &Ex, pos: Pos) -> Result<T> {
        let mut text = format!(
            "there is no `{}` for {} and {}",
            op.text(),
            a.ty.name(),
            b.ty.name()
        );
        let vector = |ty: &Ty| ty.array_kind() == Some(ArrayKind::Logic);
        if vector(&a.ty) || vector(&b.ty) {
            text += if a.ty.is_number() || b.ty.is_number() {
                ". Convert the std_logic_vector with unsigned(...) or signed(...)"
            } else {
                ". Use unsigned(...) or signed(...) to calculate with a std_logic_vector"
            };
        } else if a.ty.is_number() && b.ty.is_number() {
            text += ". Convert one of them, as in signed(resize(...))";
        }
        fail(pos, text)
    }

    pub fn operate(&mut self, op: Op, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        use Op::*;
        match op {
            And | Or | Nand | Nor | Xor | Xnor => self.logical(op, a, b, pos),
            Eq | Ne | Lt | Le | Gt | Ge => self.compare(op, a, b, pos),
            MatchEq | MatchNe | MatchLt | MatchLe | MatchGt | MatchGe => {
                let plain = match op {
                    MatchEq => Eq,
                    MatchNe => Ne,
                    MatchLt => Lt,
                    MatchLe => Le,
                    MatchGt => Gt,
                    _ => Ge,
                };
                let bit = match a.ty.array_kind() {
                    Some(ArrayKind::Bits) => self.std.bit.clone(),
                    _ if a.ty.same(&self.std.bit) => self.std.bit.clone(),
                    _ => self.std.logic.clone(),
                };
                let out = match self.wild(plain, &a, &b, pos)? {
                    Some(out) => out,
                    None => self.compare(plain, a, b, pos)?,
                };
                Ok(match out.value() {
                    Some(known) => {
                        let value = from_bit(&bit, Some(known.is_true()));
                        Ex::known(bit, value)
                    }
                    None => Ex { ty: bit, v: out.v },
                })
            }
            _ => self.arithmetic_of(op, a, b, pos),
        }
    }

    /// A comparison with `-` in a known side, which stands for any bit.
    pub fn wild(&mut self, op: Op, a: &Ex, b: &Ex, pos: Pos) -> Result<Option<Ex>> {
        let (known, other) = match (a.value(), b.value()) {
            (_, Some(known)) => (known, a),
            (Some(known), _) => (known, b),
            _ => return Ok(None),
        };
        let mut bits = String::new();
        let any = Value::Enum(8);
        let mut wild = false;
        for item in known.items() {
            if *item == any {
                wild = true;
                bits.push('?');
            } else {
                item.bits(&self.std.logic.clone(), &mut bits);
            }
        }
        if !wild || !matches!(op, Op::Eq | Op::Ne) {
            return Ok(None);
        }
        let code = self.code(other, pos)?;
        let mask: String = bits
            .chars()
            .map(|c| if c == '?' { '0' } else { '1' })
            .collect();
        let value = bits.replace('?', "0");
        let text = format!(
            "({} & {}) {} {}",
            code.within(order::AND),
            verilog(&mask),
            if op == Op::Eq { "==" } else { "!=" },
            verilog(&value)
        );
        Ok(Some(Ex::code(
            self.std.boolean.clone(),
            Code::new(text, order::EQUAL),
        )))
    }

    fn logical(&mut self, op: Op, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        if a.ty.is_bool() && b.ty.is_bool() {
            let (x, y) = (
                a.value().map(|v| v.is_true()),
                b.value().map(|v| v.is_true()),
            );
            match (op, x, y) {
                (_, Some(_), Some(_)) => {
                    let mut out = logic(op, x, y).unwrap();
                    if matches!(op, Op::Nand | Op::Nor | Op::Xnor) {
                        out = !out;
                    }
                    return Ok(self.boolean(out));
                }
                (Op::And, Some(true), _) | (Op::Or, Some(false), _) => return Ok(b),
                (Op::And, _, Some(true)) | (Op::Or, _, Some(false)) => return Ok(a),
                (Op::And, _, Some(false)) | (Op::Or, _, Some(true)) => return Ok(b),
                (Op::And, Some(false), _) | (Op::Or, Some(true), _) => return Ok(a),
                _ => (),
            }
            let (p, q) = (self.code(&a, pos)?, self.code(&b, pos)?);
            let (symbol, order, not) = match op {
                Op::And => ("&&", order::BOTH, false),
                Op::Nand => ("&&", order::BOTH, true),
                Op::Or => ("||", order::EITHER, false),
                Op::Nor => ("||", order::EITHER, true),
                Op::Xor => ("!=", order::EQUAL, false),
                _ => ("==", order::EQUAL, false),
            };
            // Mixed `&&` and `||` read better in parentheses.
            let part = |code: &Code| match code.order == order {
                true => code.text.clone(),
                false => code.within(order::EQUAL),
            };
            let text = format!("{} {symbol} {}", part(&p), part(&q));
            return Ok(Ex::code(
                a.ty,
                match not {
                    true => Code::new(format!("!({text})"), order::UNARY),
                    false => Code::new(text, order),
                },
            ));
        }
        let (a, b, ty) = match (&a.ty, &b.ty) {
            (x, y) if x.is_bit() && x.same(y) => {
                let ty = x.clone();
                (a, b, ty)
            }
            (x, y) if x.is_bits() && x.same(y) => {
                if x.len() != y.len() {
                    return fail(
                        pos,
                        format!(
                            "the sides of `{}` have {} and {} bits",
                            op.text(),
                            x.len().unwrap_or(0),
                            y.len().unwrap_or(0)
                        ),
                    );
                }
                let ty = x.clone();
                (a, b, ty)
            }
            (Ty::Array(x), y) if a.ty.is_bits() && x.elem.same(y) => {
                let ty = a.ty.clone();
                let b = group(ty.clone(), vec![b; ty.len().unwrap_or(0)]);
                (a, b, ty)
            }
            (x, Ty::Array(y)) if b.ty.is_bits() && y.elem.same(x) => {
                let ty = b.ty.clone();
                let a = group(ty.clone(), vec![a; ty.len().unwrap_or(0)]);
                (a, b, ty)
            }
            _ => return self.no_operator(op, &a, &b, pos),
        };
        let not = matches!(op, Op::Nand | Op::Nor | Op::Xnor);
        if let (Some(x), Some(y)) = (a.value(), b.value()) {
            let bit = |elem: &Ty, x: &Value, y: &Value| {
                let mut out = logic(op, to_bit(elem, x), to_bit(elem, y));
                if not {
                    out = out.map(|b| !b);
                }
                from_bit(elem, out)
            };
            return Ok(Ex::known(
                ty.clone(),
                match ty.array() {
                    Some(array) => Value::list(
                        x.items()
                            .iter()
                            .zip(y.items())
                            .map(|(x, y)| bit(&array.elem, x, y))
                            .collect(),
                    ),
                    None => bit(&ty, &x, &y),
                },
            ));
        }
        let (p, q) = (self.code(&a, pos)?, self.code(&b, pos)?);
        let (symbol, order) = match op {
            Op::And | Op::Nand => ("&", order::AND),
            Op::Or | Op::Nor => ("|", order::OR),
            _ => ("^", order::XOR),
        };
        let part = |code: &Code| match code.order == order {
            true => code.text.clone(),
            false => code.within(order::UNARY),
        };
        let text = format!("{} {symbol} {}", part(&p), part(&q));
        Ok(Ex::code(
            ty,
            match not {
                true => Code::new(format!("~({text})"), order::UNARY),
                false => Code::new(text, order),
            },
        ))
    }

    pub fn compare(&mut self, op: Op, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        let boolean = self.std.boolean.clone();
        let symbol = match op {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            _ => ">=",
        };
        let equality = matches!(op, Op::Eq | Op::Ne);
        let rank = if equality { order::EQUAL } else { order::LESS };
        let decide = |found: std::cmp::Ordering| match op {
            Op::Eq => found.is_eq(),
            Op::Ne => found.is_ne(),
            Op::Lt => found.is_lt(),
            Op::Le => found.is_le(),
            Op::Gt => found.is_gt(),
            _ => found.is_ge(),
        };
        let write = |p: Code, q: Code, symbol: &str| {
            Ex::code(
                boolean.clone(),
                Code::new(
                    format!("{} {symbol} {}", p.within(rank - 1), q.within(rank - 1)),
                    rank,
                ),
            )
        };
        match (&a.ty, &b.ty) {
            (Ty::Int(..), Ty::Int(..)) => {
                if let (Some(x), Some(y)) = (a.known_int(), b.known_int()) {
                    return Ok(self.boolean(decide(x.cmp(&y))));
                }
                let ((al, ah), (bl, bh)) = (self.extremes(&a), self.extremes(&b));
                // The limits of the types can decide.
                let decided = match op {
                    Op::Eq if ah < bl || bh < al => Some(false),
                    Op::Ne if ah < bl || bh < al => Some(true),
                    Op::Lt if ah < bl => Some(true),
                    Op::Lt if al >= bh => Some(false),
                    Op::Le if ah <= bl => Some(true),
                    Op::Le if al > bh => Some(false),
                    Op::Gt if al > bh => Some(true),
                    Op::Gt if ah <= bl => Some(false),
                    Op::Ge if al >= bh => Some(true),
                    Op::Ge if ah < bl => Some(false),
                    _ => None,
                };
                if let Some(decided) = decided {
                    return Ok(self.boolean(decided));
                }
                let counts = |v: &Ex| match &v.v {
                    V::Known(_) => true,
                    V::Code(code) => code.counter,
                    _ => false,
                };
                if counts(&a) && counts(&b) {
                    let side = |v: &Ex| match &v.v {
                        V::Known(value) => Code::one(value.int().to_string()),
                        V::Code(code) => code.clone(),
                        _ => unreachable!(),
                    };
                    return Ok(write(side(&a), side(&b), symbol));
                }
                let (bits, signed) = int_bits(al.min(bl), ah.max(bh));
                let mut p = self.widen(&a, bits, pos)?;
                let mut q = self.widen(&b, bits, pos)?;
                if signed && !equality {
                    p = Code::one(format!("$signed({})", p.text));
                    q = Code::one(format!("$signed({})", q.text));
                }
                Ok(write(p, q, symbol))
            }
            (Ty::Real, Ty::Real) => match (a.value(), b.value()) {
                (Some(x), Some(y)) => {
                    Ok(self.boolean(x.real().partial_cmp(&y.real()).is_some_and(decide)))
                }
                _ => {
                    let (p, q) = (self.code(&a, pos)?, self.code(&b, pos)?);
                    Ok(write(p, q, symbol))
                }
            },
            (Ty::Time, Ty::Time) => match (a.value(), b.value()) {
                (Some(x), Some(y)) => Ok(self.boolean(decide(x.int().cmp(&y.int())))),
                _ => {
                    let (p, q) = (self.code(&a, pos)?, self.code(&b, pos)?);
                    Ok(write(p, q, symbol))
                }
            },
            (x, y)
                if (x.is_text() || matches!(x, Ty::Line))
                    && (y.is_text() || matches!(y, Ty::Line)) =>
            {
                match (a.value(), b.value()) {
                    (Some(Value::Text(x)), Some(Value::Text(y))) => {
                        Ok(self.boolean(decide(x.cmp(&y))))
                    }
                    _ => {
                        let (p, q) = (self.code(&a, pos)?, self.code(&b, pos)?);
                        Ok(write(p, q, symbol))
                    }
                }
            }
            (x, y)
                if x.is_number()
                    || y.is_number()
                    || self.arithmetic(x).is_some()
                    || self.arithmetic(y).is_some() =>
            {
                let Some((a, b, signed)) = self.numbers(&a, &b, pos)? else {
                    return self.no_operator(op, &a, &b, pos);
                };
                if let (Some(x), Some(y)) = (a.value(), b.value()) {
                    let found = match (number(&x, signed), number(&y, signed)) {
                        (Some(x), Some(y)) => decide(x.cmp(&y)),
                        _ => op == Op::Ne,
                    };
                    return Ok(self.boolean(found));
                }
                let mut p = self.code(&a, pos)?;
                let mut q = self.code(&b, pos)?;
                if signed && !equality {
                    p = Code::one(format!("$signed({})", p.text));
                    q = Code::one(format!("$signed({})", q.text));
                }
                Ok(write(p, q, symbol))
            }
            (x, y) if x.same(y) => {
                if let (Some(x), Some(y)) = (a.value(), b.value()) {
                    fn order(x: &Value, y: &Value) -> std::cmp::Ordering {
                        match (x, y) {
                            (Value::List(x), Value::List(y)) => {
                                for (x, y) in x.iter().zip(y.iter()) {
                                    let found = order(x, y);
                                    if found.is_ne() {
                                        return found;
                                    }
                                }
                                x.len().cmp(&y.len())
                            }
                            _ => x.int().cmp(&y.int()),
                        }
                    }
                    return Ok(self.boolean(decide(order(&x, &y))));
                }
                if let (Some(m), Some(n)) = (x.len(), y.len())
                    && m != n
                {
                    return fail(
                        pos,
                        format!("the sides of `{}` have {m} and {n} elements", op.text()),
                    );
                }
                // Four states count where the type has them.
                let four = |ty: &Ty| -> bool {
                    fn four(ty: &Ty) -> bool {
                        match ty {
                            Ty::Array(a) => four(&a.elem),
                            Ty::Record(r) => r.fields.iter().any(|(_, ty)| four(ty)),
                            ty => ty.is_logic(),
                        }
                    }
                    four(ty)
                };
                let symbol = match op {
                    Op::Eq if four(x) => "===",
                    Op::Ne if four(x) => "!==",
                    _ => symbol,
                };
                let (p, q) = (self.code(&a, pos)?, self.code(&b, pos)?);
                Ok(write(p, q, symbol))
            }
            _ => self.no_operator(op, &a, &b, pos),
        }
    }

    /// Two operands as numbers of the same length, and whether they have a sign.
    fn numbers(&mut self, a: &Ex, b: &Ex, pos: Pos) -> Result<Option<(Ex, Ex, bool)>> {
        let signed = |e: &Self, ty: &Ty| match ty.array_kind() {
            Some(ArrayKind::Signed) => Some(true),
            Some(ArrayKind::Unsigned) => Some(false),
            _ => e.arithmetic(ty),
        };
        let (x, y) = (signed(self, &a.ty), signed(self, &b.ty));
        let (Some(m), Some(n)) = (x, y) else {
            // A number, or a bit in VHDL-2008.
            let (vector, other, sign) = match (x, y) {
                (Some(sign), _) => (a, b, sign),
                (_, Some(sign)) => (b, a, sign),
                _ => return Ok(None),
            };
            let len = vector.ty.len().unwrap_or(0);
            let other = match &other.ty {
                Ty::Int(..) => self.vector_of(other, &vector.ty, len, pos)?,
                ty if ty.is_logic() => {
                    let mut list = vec![Ex::known(ty.clone(), ZERO); len.max(1)];
                    *list.last_mut().unwrap() = other.clone();
                    group(vector.ty.clone(), list)
                }
                _ => return Ok(None),
            };
            return Ok(Some(match x {
                Some(_) => (vector.clone(), other, sign),
                None => (other, vector.clone(), sign),
            }));
        };
        if m != n || !a.ty.same(&b.ty) {
            return Ok(None);
        }
        let len = a.ty.len().unwrap_or(0).max(b.ty.len().unwrap_or(0));
        Ok(Some((
            self.resize(a, len, m, pos)?,
            self.resize(b, len, m, pos)?,
            m,
        )))
    }

    /// A number as `len` bits of `ty`.
    pub fn vector_of(&mut self, value: &Ex, ty: &Ty, len: usize, pos: Pos) -> Result<Ex> {
        let ty = ty.with_len(len);
        if len == 0 {
            return Ok(Ex::known(ty, Value::list(Vec::new())));
        }
        if let Some(number) = value.known_int() {
            let signed = ty.array_kind() == Some(ArrayKind::Signed);
            let fits = match signed {
                _ if len > 62 => true,
                true => (-(1i64 << (len - 1))..1i64 << (len - 1)).contains(&number),
                false => (0..1i64 << len).contains(&number),
            };
            if !fits {
                let warning = Problem::warning(
                    pos,
                    format!(
                        "{number} doesn't fit in {}, so its high bits are lost",
                        ty.name()
                    ),
                );
                self.warn(warning);
            }
            return Ok(Ex::known(ty, from_number(number as i128, len)));
        }
        let code = self.widen(value, len as u32, pos)?;
        Ok(Ex::code(ty, Code { sum: None, ..code }))
    }

    /// A vector with `len` bits, as `resize` of numeric_std makes it.
    pub fn resize(&mut self, value: &Ex, len: usize, signed: bool, pos: Pos) -> Result<Ex> {
        let own = value.ty.len().unwrap_or(0);
        let ty = value.ty.with_len(len);
        if own == len {
            return Ok(Ex {
                ty,
                v: value.v.clone(),
            }
            .rebound(value));
        }
        let elem = value.ty.array().unwrap().elem.clone();
        if own == 0 || len == 0 {
            return Ok(Ex::known(ty, Value::list(vec![ZERO; len])));
        }
        if let Some(known) = value.value() {
            let items = known.items();
            let mut out = Vec::new();
            if len > own {
                out.resize(len - own, if signed { items[0].clone() } else { ZERO });
                out.extend_from_slice(items);
            } else if signed {
                out.push(items[0].clone());
                out.extend_from_slice(&items[own - len + 1..]);
            } else {
                out.extend_from_slice(&items[own - len..]);
            }
            return Ok(Ex::known(ty, Value::list(out)));
        }
        if len > own {
            let code = self.code(value, pos)?;
            return Ok(Ex::code(ty, stretch(&code, own as u64, len as u64, signed)));
        }
        let bound = value.ty.bound().unwrap();
        let low = |count: usize, e: &mut Self| -> Result<Ex> {
            let span = Span {
                left: e.known_int(bound.index(own - count)),
                right: e.known_int(bound.right),
                down: bound.down,
            };
            e.slice(value, span, pos)
        };
        if !signed {
            let part = low(len, self)?;
            return Ok(Ex {
                ty,
                v: part.v.clone(),
            }
            .rebound(&part));
        }
        let sign = self.nth(value, 0, pos)?;
        if len == 1 {
            let _ = elem;
            return Ok(group(ty, vec![sign]));
        }
        let rest = low(len - 1, self)?;
        let code = self.join(&[sign, rest], pos)?;
        Ok(Ex::code(ty, code))
    }

    fn arithmetic_of(&mut self, op: Op, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        use Op::*;
        let (symbol, rank) = match op {
            Add => ("+", order::PLUS),
            Sub => ("-", order::PLUS),
            Mul => ("*", order::TIMES),
            Div => ("/", order::TIMES),
            Mod | Rem => ("%", order::TIMES),
            _ => ("**", 2),
        };
        match (&a.ty, &b.ty) {
            (Ty::Int(..), Ty::Int(..)) => return self.ints(op, a, b, pos),
            (Ty::Real, Ty::Real) | (Ty::Real, Ty::Int(..)) if op == Pow || b.ty.same(&Ty::Real) => {
                if let (Some(x), Some(y)) = (a.value(), b.value()) {
                    let (x, y) = (x.real(), y.real());
                    return Ok(Ex::known(
                        Ty::Real,
                        Value::Real(match op {
                            Add => x + y,
                            Sub => x - y,
                            Mul => x * y,
                            Div if y == 0.0 => return fail(pos, "this divides by 0"),
                            Div => x / y,
                            Pow => x.powf(y),
                            _ => return self.no_operator(op, &a, &b, pos),
                        }),
                    ));
                }
                let p = self.code(&a, pos)?;
                let q = match b.ty {
                    Ty::Int(..) => Code::one(self.printed(&b, pos)?),
                    _ => self.code(&b, pos)?,
                };
                let text = format!("{} {symbol} {}", p.within(rank), q.within(rank - 1));
                return Ok(Ex::code(Ty::Real, Code::new(text, rank)));
            }
            (Ty::Time, _) | (_, Ty::Time) => return self.times(op, a, b, pos),
            _ => (),
        }
        let widths = (a.ty.len(), b.ty.len());
        let Some((x, y, signed)) = self.numbers(&a, &b, pos)? else {
            return self.no_operator(op, &a, &b, pos);
        };
        let vector = if a.ty.array().is_some() { &a.ty } else { &b.ty };
        let len = x.ty.len().unwrap_or(0);
        // How many bits the result has.
        let bits = match op {
            Mul => widths.0.unwrap_or(len) + widths.1.unwrap_or(len),
            Div => widths.0.unwrap_or(len),
            Mod | Rem => widths.1.unwrap_or(len),
            Add | Sub => len,
            _ => return self.no_operator(op, &a, &b, pos),
        };
        let ty = vector.with_len(bits);
        if let (Some(p), Some(q)) = (x.value(), y.value()) {
            let (p, q) = (number(&p, signed), number(&q, signed));
            let out = match (p, q) {
                (Some(p), Some(q)) => match op {
                    Add => p.checked_add(q),
                    Sub => p.checked_sub(q),
                    Mul => p.checked_mul(q),
                    _ if q == 0 => return fail(pos, "this divides by 0"),
                    Div => p.checked_div(q),
                    Rem => p.checked_rem(q),
                    _ => Some(((p % q) + q) % q),
                },
                _ if len <= 126 => {
                    return Ok(Ex::known(ty, Value::list(vec![UNKNOWN; bits])));
                }
                _ => None,
            };
            if let Some(out) = out {
                return Ok(Ex::known(ty, from_number(out, bits)));
            }
        }
        if op == Mul {
            let p = self.resize(&x, bits, signed, pos)?;
            let q = self.resize(&y, bits, signed, pos)?;
            let (p, q) = (self.code(&p, pos)?, self.code(&q, pos)?);
            let text = format!("{} * {}", p.within(rank), q.within(rank - 1));
            return Ok(Ex::code(ty, Code::new(text, rank)));
        }
        let (p, q) = (self.code(&x, pos)?, self.code(&y, pos)?);
        if matches!(op, Add | Sub) {
            let text = format!("{} {symbol} {}", p.within(rank), q.within(rank - 1));
            return Ok(Ex::code(ty, Code::new(text, rank)));
        }
        let own = if signed {
            let (p, q) = (
                format!("$signed({})", p.text),
                format!("$signed({})", q.text),
            );
            Code::one(match op {
                Mod => format!("$unsigned((({p} % {q}) + {q}) % {q})"),
                _ => format!("$unsigned({p} {symbol} {q})"),
            })
        } else {
            Code::new(
                format!("{} {symbol} {}", p.within(rank), q.within(rank - 1)),
                rank,
            )
        };
        Ok(Ex::code(ty, stretch(&own, len as u64, bits as u64, signed)))
    }

    fn times(&mut self, op: Op, a: Ex, b: Ex, pos: Pos) -> Result<Ex> {
        let both = a.ty.same(&Ty::Time) && b.ty.same(&Ty::Time);
        let valid = match op {
            Op::Add | Op::Sub | Op::Mod | Op::Rem => both,
            Op::Mul => !both,
            Op::Div => a.ty.same(&Ty::Time),
            _ => false,
        };
        if !valid {
            return self.no_operator(op, &a, &b, pos);
        }
        let ty = match both && op == Op::Div {
            true => self.std.integer.clone(),
            false => Ty::Time,
        };
        if let (Some(x), Some(y)) = (a.value(), b.value()) {
            let real = matches!(x, Value::Real(_)) || matches!(y, Value::Real(_));
            let out = if real {
                match op {
                    Op::Mul => (x.real() * y.real()).round() as i64,
                    _ => (x.real() / y.real()).round() as i64,
                }
            } else {
                let (x, y) = (x.int(), y.int());
                if y == 0 && matches!(op, Op::Div | Op::Mod | Op::Rem) {
                    return fail(pos, "this divides by 0");
                }
                match op {
                    Op::Add => x + y,
                    Op::Sub => x - y,
                    Op::Mul => x.saturating_mul(y),
                    Op::Div => x / y,
                    _ => x % y,
                }
            };
            return Ok(match ty {
                Ty::Time => Ex::known(ty, Value::Time(out)),
                _ => self.known_int(out),
            });
        }
        let side = |e: &mut Self, v: &Ex| -> Result<Code> {
            match v.ty {
                Ty::Int(..) => Ok(Code::one(e.printed(v, pos)?)),
                _ => e.code(v, pos),
            }
        };
        let (p, q) = (side(self, &a)?, side(self, &b)?);
        let (symbol, rank) = match op {
            Op::Add => ("+", order::PLUS),
            Op::Sub => ("-", order::PLUS),
            Op::Mul => ("*", order::TIMES),
            Op::Div => ("/", order::TIMES),
            _ => ("%", order::TIMES),
        };
        let code = Code::new(
            format!("{} {symbol} {}", p.within(rank), q.within(rank - 1)),
            rank,
        );
        Ok(match ty {
            Ty::Time => Ex::code(ty, code),
            _ => Ex::code(ty, Code::one(format!("32'({})", code.text))),
        })
    }

    pub fn shift(&mut self, op: Op, value: Ex, count: Ex, pos: Pos) -> Result<Ex> {
        if !value.ty.is_bits() {
            return fail(pos, format!("{} has no `{}`", value.ty.name(), op.text()));
        }
        if limits(&count.ty).0 < 0 {
            if let Some(n) = count.known_int() {
                let other = match op {
                    Op::Sll => Op::Srl,
                    Op::Srl => Op::Sll,
                    Op::Sla => Op::Sra,
                    Op::Sra => Op::Sla,
                    Op::Rol => Op::Ror,
                    _ => Op::Rol,
                };
                return self.shift(other, value, self.known_int(-n), pos);
            }
            let ty = self.int(0, limits(&count.ty).1.max(0));
            let count = self.fit(count, &ty, pos)?;
            return self.shift(op, value, count, pos);
        }
        let len = value.ty.len().unwrap_or(0);
        if len == 0 || count.known_int() == Some(0) {
            return Ok(value);
        }
        // `sra` of numeric_std repeats the sign, also for `signed` only.
        let sign = op == Op::Sra && value.ty.array_kind() != Some(ArrayKind::Unsigned);
        if let (Some(known), Some(n)) = (value.value(), count.known_int()) {
            let items = known.items();
            let zero = from_bit(&value.ty.array().unwrap().elem, Some(false));
            let n = n as usize;
            let out = (0..len)
                .map(|at| match op {
                    Op::Sll => items.get(at + n).cloned().unwrap_or(zero.clone()),
                    Op::Sla => items
                        .get(at + n)
                        .cloned()
                        .unwrap_or(match value.ty.is_number() {
                            true => zero.clone(),
                            false => items[len - 1].clone(),
                        }),
                    Op::Rol => items[(at + n) % len].clone(),
                    Op::Ror => items[(at + len - n % len) % len].clone(),
                    _ if at >= n => items[at - n].clone(),
                    _ if sign => items[0].clone(),
                    _ => zero.clone(),
                })
                .collect();
            return Ok(Ex::known(value.ty, Value::list(out)));
        }
        let code = self.code(&value, pos)?;
        let mut count = count;
        if matches!(op, Op::Rol | Op::Ror) {
            if limits(&count.ty).1 >= len as i64 {
                let size = self.known_int(len as i64);
                count = self.ints(Op::Mod, count, size, pos)?;
            }
            let amount = self.index_code(&count, pos)?;
            let rest = match count.known_int() {
                Some(n) => (len as i64 - n).to_string(),
                None => format!("({len} - {amount})"),
            };
            let (one, two) = match op {
                Op::Rol => ("<<", ">>"),
                _ => (">>", "<<"),
            };
            let a = code.within(order::SHIFT);
            return Ok(Ex::code(
                value.ty,
                Code::new(
                    format!("({a} {one} {amount}) | ({a} {two} {rest})"),
                    order::OR,
                ),
            ));
        }
        let amount = self.index_code(&count, pos)?;
        let text = match op {
            Op::Sll => format!("{} << {amount}", code.within(order::SHIFT)),
            Op::Sla if value.ty.is_number() => {
                format!("{} << {amount}", code.within(order::SHIFT))
            }
            Op::Sla => return fail(pos, "Weirdo doesn't support `sla` here. Use `sll`"),
            _ if sign => format!("$unsigned($signed({}) >>> {amount})", code.text),
            _ => format!("{} >> {amount}", code.within(order::SHIFT)),
        };
        Ok(Ex::code(
            value.ty,
            Code::new(text, if sign { order::ONE } else { order::SHIFT }),
        ))
    }

    fn concat(&mut self, a: &Expr, b: &Expr, pos: Pos, want: Option<&Ty>) -> Result<Ex> {
        let mut parts = Vec::new();
        fn collect<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
            match &e.kind {
                Kind::Binary(Op::Concat, a, b) => {
                    collect(a, out);
                    collect(b, out);
                }
                _ => out.push(e),
            }
        }
        collect(a, &mut parts);
        collect(b, &mut parts);
        let mut types = Vec::new();
        for part in &parts {
            types.push(self.guess(part)?);
        }
        // The array type that takes every part, whole or as an element.
        let fits = |ty: &Ty| {
            let elem = match ty {
                Ty::Line => return false,
                Ty::Array(a) => &a.elem,
                _ => return false,
            };
            types
                .iter()
                .all(|list| list.iter().any(|t| t.fits(ty) || t.fits(elem)))
        };
        let mut options: Vec<Ty> = Vec::new();
        if let Some(want) = want {
            options.push(match want {
                Ty::Line => self.std.string.clone(),
                _ => open(want),
            });
        }
        options.extend(
            types
                .iter()
                .flatten()
                .filter(|t| t.array().is_some())
                .map(open),
        );
        options.extend([
            self.std.string.clone(),
            self.std.vector.clone(),
            self.std.bits.clone(),
        ]);
        let Some(ty) = options.into_iter().find(fits) else {
            let names: Vec<String> = types
                .iter()
                .filter_map(|list| list.first().map(Ty::name))
                .collect();
            return fail(pos, format!("`&` can't join {}", names.join(" and ")));
        };
        let elem = ty.array().unwrap().elem.clone();
        if ty.is_text() {
            let mut pieces = Vec::new();
            for part in &parts {
                let list = self.guess(part)?;
                let single =
                    list.iter().any(|t| t.fits(&elem)) && !list.iter().any(|t| t.fits(&ty));
                let value = self.expr(part, Some(if single { &elem } else { &ty }))?;
                pieces.extend(self.pieces(&value, part.pos)?);
            }
            return Ok(text_of(&self.std.string, pieces));
        }
        let mut values = Vec::new();
        for (part, list) in parts.iter().zip(&types) {
            let whole = list.iter().any(|t| t.fits(&ty));
            let value = self.expr(part, Some(if whole { &ty } else { &elem }))?;
            values.push((whole, value));
        }
        let mut len = 0;
        for (whole, value) in &values {
            len += match whole {
                true => match value.ty.len() {
                    Some(len) => len,
                    None => return Err(Problem::unknown(pos, "the length isn't known here")),
                },
                false => 1,
            };
        }
        // Elements of arrays may have more limits than the type.
        let first = values.iter().find_map(|(whole, value)| match whole {
            true => value.ty.array().map(|a| a.elem.clone()),
            false => Some(value.ty.clone()),
        });
        let array = ty.array().unwrap();
        let full = Ty::Array(Rc::new(ArrayTy {
            def: array.def.clone(),
            bound: None,
            elem: match elem.width() {
                Some(_) => elem.clone(),
                None => first.unwrap_or(elem.clone()),
            },
        }))
        .with_len(len);
        if values.iter().all(|(_, v)| v.value().is_some()) {
            let mut out = Vec::new();
            for (whole, value) in values {
                match (whole, value.value().unwrap()) {
                    (true, value) => out.extend_from_slice(value.items()),
                    (false, value) => out.push(value),
                }
            }
            return Ok(Ex::known(full, Value::list(out)));
        }
        if elem.is_bit() {
            let list: Vec<Ex> = values.into_iter().map(|(_, value)| value).collect();
            let code = self.join(&list, pos)?;
            return Ok(Ex::code(full, code));
        }
        let mut out = Vec::new();
        for (whole, value) in values {
            if !whole {
                out.push(value);
                continue;
            }
            for n in 0..value.ty.len().unwrap_or(0) {
                out.push(self.nth(&value, n, pos)?);
            }
        }
        Ok(group(full, out))
    }

    /// A text in pieces for `$display`.
    pub fn pieces(&mut self, value: &Ex, pos: Pos) -> Result<Vec<Piece>> {
        Ok(match &value.v {
            V::Text(pieces) => pieces.clone(),
            V::Known(Value::Text(text)) => vec![Piece::Text(text.to_string())],
            V::Known(Value::Enum(n)) if value.ty.enum_kind() == Some(EnumKind::Character) => {
                vec![Piece::Text(char::from_u32(*n).unwrap_or('?').to_string())]
            }
            _ if value.ty.enum_kind() == Some(EnumKind::Character) => {
                vec![Piece::Value("%c", self.code(value, pos)?.text)]
            }
            _ if value.ty.is_text() || matches!(value.ty, Ty::Line) => {
                vec![Piece::Value("%s", self.code(value, pos)?.text)]
            }
            _ => return fail(pos, format!("expected a text, found {}", value.ty.name())),
        })
    }
}

impl Ex {
    /// Keep the bounds of `from`, whose elements this still numbers.
    fn rebound(mut self, from: &Ex) -> Ex {
        if let (V::Ref(_), Some(bound)) = (&self.v, from.ty.bound()) {
            self.ty = self.ty.with_bound(bound);
        }
        self
    }
}

pub fn view(ty: &Ty, e: &Elab) -> Option<View> {
    let bound = ty.bound()?;
    Some(View {
        left: e.known_int(bound.left),
        down: bound.down,
    })
}

pub fn plain_arg(e: &Expr) -> Assoc {
    Assoc {
        choices: Vec::new(),
        value: e.clone(),
    }
}

/// The type without its length.
pub fn open(ty: &Ty) -> Ty {
    match ty {
        Ty::Array(a) => Ty::Array(Rc::new(ArrayTy {
            def: a.def.clone(),
            bound: None,
            elem: a.elem.clone(),
        })),
        _ => ty.clone(),
    }
}

/// Whether arrays of these elements convert to each other.
fn related(a: &Ty, b: &Ty) -> bool {
    a.same(b) || a.is_int() && b.is_int() || a.is_bits() && b.is_bits()
}

/// The place of a character in an enumeration.
pub fn literal(ty: &Ty, c: char) -> Option<u32> {
    let Ty::Enum(def, ..) = ty else { return None };
    match def.kind {
        EnumKind::Character => (c as u32 <= 0xff).then_some(c as u32),
        EnumKind::Logic => LOGIC.find(c.to_ascii_uppercase()).map(|n| n as u32),
        _ => {
            let text = format!("'{c}'");
            def.literals
                .iter()
                .position(|l| *l.low == *text)
                .map(|n| n as u32)
        }
    }
}

pub fn limits(ty: &Ty) -> (i64, i64) {
    match ty {
        Ty::Int(_, lo, hi) => (*lo, *hi),
        Ty::Enum(_, lo, hi) => (*lo as i64, *hi as i64),
        _ => (i32::MIN as i64, i32::MAX as i64),
    }
}

pub fn width(ty: &Ty, pos: Pos) -> Result<u64> {
    match ty.width() {
        Some(width) => Ok(width),
        None if ty.array().is_some() => Err(Problem::unknown(pos, "the length isn't known here")),
        None => fail(pos, format!("a circuit can't hold a {}", ty.name())),
    }
}

/// Values as one, known if all of them are.
pub fn group(ty: Ty, values: Vec<Ex>) -> Ex {
    let known: Option<Vec<Value>> = values.iter().map(Ex::value).collect();
    match known {
        Some(_) if ty.is_text() => {
            let text = values
                .iter()
                .filter_map(|v| char::from_u32(v.value()?.int() as u32))
                .collect::<String>();
            Ex::known(ty, Value::Text(text.into()))
        }
        Some(known) => Ex::known(ty, Value::list(known)),
        None => Ex {
            ty,
            v: V::Group(Rc::new(values)),
        },
    }
}

/// `code` of `own` bits with `bits` bits.
pub fn stretch(code: &Code, own: u64, bits: u64, signed: bool) -> Code {
    match own.cmp(&bits) {
        std::cmp::Ordering::Equal => code.clone(),
        std::cmp::Ordering::Greater => Code::one(format!("{bits}'({})", code.text)),
        std::cmp::Ordering::Less if signed => Code::one(format!("{bits}'($signed({}))", code.text)),
        std::cmp::Ordering::Less => Code::one(format!("{{{}'d0, {}}}", bits - own, code.text)),
    }
}

pub fn to_bit(ty: &Ty, value: &Value) -> Option<bool> {
    match (ty.enum_kind(), value) {
        (Some(EnumKind::Logic), Value::Enum(2 | 6)) => Some(false),
        (Some(EnumKind::Logic), Value::Enum(3 | 7)) => Some(true),
        (Some(EnumKind::Logic), _) => None,
        (_, value) => Some(value.is_true()),
    }
}

pub fn from_bit(ty: &Ty, bit: Option<bool>) -> Value {
    match (ty.enum_kind(), bit) {
        (Some(EnumKind::Logic), Some(false)) => ZERO,
        (Some(EnumKind::Logic), Some(true)) => ONE,
        (Some(EnumKind::Logic), None) => UNKNOWN,
        (_, bit) => Value::bool(bit == Some(true)),
    }
}

fn map_bits(ty: &Ty, value: &Value, f: &dyn Fn(Option<bool>) -> Option<bool>) -> Value {
    match (ty, value) {
        (Ty::Array(a), Value::List(list)) => {
            Value::list(list.iter().map(|v| map_bits(&a.elem, v, f)).collect())
        }
        _ => from_bit(ty, f(to_bit(ty, value))),
    }
}

/// `and`, `or` and `xor`. The caller inverts for `nand` and the others.
fn logic(op: Op, a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match op {
        Op::And | Op::Nand => match (a, b) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        },
        Op::Or | Op::Nor => match (a, b) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        },
        _ => Some(a? != b?),
    }
}

/// A text as Verilog writes it.
pub fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\015"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A text of pieces, known if they all are.
pub fn text_of(ty: &Ty, pieces: Vec<Piece>) -> Ex {
    if pieces.iter().all(|p| matches!(p, Piece::Text(_))) {
        let text: String = pieces
            .iter()
            .map(|p| match p {
                Piece::Text(text) => text.as_str(),
                Piece::Value(..) => "",
            })
            .collect();
        return Ex::known(ty.with_len(text.chars().count()), Value::Text(text.into()));
    }
    Ex {
        ty: ty.clone(),
        v: V::Text(pieces),
    }
}

/// The format of the pieces, and `, a, b` for their values.
pub fn printf(pieces: &[Piece]) -> (String, String) {
    let mut format = String::new();
    let mut args = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(text) => {
                let text = quoted(text);
                format.push_str(&text[1..text.len() - 1].replace('%', "%%"));
            }
            Piece::Value(kind, text) => {
                format.push_str(kind);
                args.push_str(", ");
                args.push_str(text);
            }
        }
    }
    (format, args)
}
