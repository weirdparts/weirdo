//! Runs functions whose arguments are known, to find constants.
use crate::{
    Pos, Problem, Result,
    ast::{Do, Expr, Id, Kind, Source, Stmt},
    calls::read_value,
    code::*,
    elab::{Binding, Elab, Func, Names, fail, lookup},
    types::*,
};
use std::rc::Rc;

/// What a statement leads to.
enum Flow {
    On,
    Exit(Option<Rc<str>>),
    Next(Option<Rc<str>>),
    Return(Option<Ex>),
}

enum Step {
    Index(usize),
    Part(usize, usize),
}

/// Statements before Weirdo gives up on a function.
const STEPS: usize = 30_000_000;

impl Elab<'_> {
    pub fn running(&self) -> bool {
        self.steps.is_some()
    }

    pub fn run(&mut self, func: &Rc<Func>, values: &[Ex], pos: Pos) -> Result<Ex> {
        let Some((ast, scope)) = func.body.borrow().clone() else {
            return Err(Problem::unknown(
                pos,
                format!("`{}` has no body", func.ast.id.text),
            ));
        };
        let inner = Names::inside(&scope);
        for (param, value) in ast.params.iter().zip(values) {
            inner.set(&param.id.low, Binding::Value(value.clone()));
        }
        let outer = self.steps;
        self.steps = Some(outer.unwrap_or(0));
        let result = self.inside(inner, |e| {
            let (decls, body) = ast.body.as_ref().unwrap();
            for decl in decls {
                e.declare(decl)?;
            }
            e.returning.push(func.result.clone());
            let result = e.run_all(body);
            e.returning.pop();
            result
        });
        self.steps = outer.map(|_| self.steps.unwrap_or(0));
        match result? {
            Flow::Return(Some(value)) => Ok(value),
            _ if func.result.is_none() => Ok(self.boolean(true)),
            _ => fail(pos, format!("`{}` ends without a `return`", ast.id.text)),
        }
    }

    fn run_all(&mut self, list: &[Stmt]) -> Result<Flow> {
        for stmt in list {
            match self.run_one(stmt)? {
                Flow::On => (),
                flow => return Ok(flow),
            }
        }
        Ok(Flow::On)
    }

    fn truth_of(&mut self, e: &Expr) -> Result<bool> {
        match self.condition(e)?.value() {
            Some(value) => Ok(value.is_true()),
            None => Err(Problem::unknown(e.pos, "this must be known")),
        }
    }

    fn run_one(&mut self, stmt: &Stmt) -> Result<Flow> {
        let pos = stmt.pos;
        let steps = self.steps.get_or_insert(0);
        *steps += 1;
        if *steps > STEPS {
            return fail(pos, "this takes too long to calculate. Does the loop end?");
        }
        match &stmt.kind {
            Do::Null => Ok(Flow::On),
            Do::Signal(..) | Do::Wait { .. } => {
                Err(Problem::unknown(pos, "a constant can't depend on signals"))
            }
            Do::Variable(target, source) => {
                if let Kind::Aggregate(_) = target.kind {
                    return fail(pos, "Weirdo doesn't support a list here");
                }
                let mut steps = Vec::new();
                let (cell, ty) = self.cell(target, &mut steps)?;
                let value = match source {
                    Source::When(list) => {
                        let mut found = None;
                        for (waves, condition) in list {
                            let taken = match condition {
                                Some(condition) => self.truth_of(condition)?,
                                None => true,
                            };
                            if taken {
                                found = waves.first().map(|wave| wave.value.clone());
                                break;
                            }
                        }
                        match found {
                            Some(value) => self.value(&value, &ty)?,
                            None => return Ok(Flow::On),
                        }
                    }
                    source => self.source(source, &ty, pos)?,
                };
                let Some(value) = value.value() else {
                    return Err(Problem::unknown(pos, "this value must be known"));
                };
                store(&mut cell.value.borrow_mut(), &steps, value);
                Ok(Flow::On)
            }
            Do::If(arms, rest) => {
                for (condition, body) in arms {
                    if self.truth_of(condition)? {
                        return self.run_all(body);
                    }
                }
                match rest {
                    Some(body) => self.run_all(body),
                    None => Ok(Flow::On),
                }
            }
            Do::Case { on, arms, .. } => {
                let value = self.expr(on, None)?;
                let Some(known) = value.value() else {
                    return Err(Problem::unknown(on.pos, "this must be known"));
                };
                for arm in arms {
                    if self.chosen(&value.ty, &known, &arm.choices)? {
                        return self.run_all(&arm.body);
                    }
                }
                Ok(Flow::On)
            }
            Do::For(id, range, body) => {
                let (bound, ty) = self.fixed(range)?;
                for n in 0..bound.len() {
                    let index = bound.index(n);
                    let value = match &ty {
                        Ty::Enum(..) => Ex::known(ty.clone(), Value::Enum(index as u32)),
                        _ => self.known_int(index),
                    };
                    let scope = Names::inside(&self.scope.clone());
                    scope.set(&id.low, Binding::Value(value));
                    let flow = self.inside(scope, |e| e.run_all(body))?;
                    if left(&flow, stmt.label.as_ref()) {
                        break;
                    }
                    if let Some(flow) = goes_on(flow, stmt.label.as_ref()) {
                        return Ok(flow);
                    }
                }
                Ok(Flow::On)
            }
            Do::While(condition, body) => {
                loop {
                    if let Some(condition) = condition
                        && !self.truth_of(condition)?
                    {
                        break;
                    }
                    let flow = self.run_all(body)?;
                    if left(&flow, stmt.label.as_ref()) {
                        break;
                    }
                    if let Some(flow) = goes_on(flow, stmt.label.as_ref()) {
                        return Ok(flow);
                    }
                    let steps = self.steps.get_or_insert(0);
                    *steps += 1;
                    if *steps > STEPS {
                        return fail(pos, "this takes too long to calculate. Does the loop end?");
                    }
                }
                Ok(Flow::On)
            }
            Do::Exit(label, condition) | Do::Next(label, condition) => {
                if let Some(condition) = condition
                    && !self.truth_of(condition)?
                {
                    return Ok(Flow::On);
                }
                let label = label.as_ref().map(|l| l.low.clone());
                Ok(match stmt.kind {
                    Do::Exit(..) => Flow::Exit(label),
                    _ => Flow::Next(label),
                })
            }
            Do::Return(value) => {
                let want = self.returning.last().cloned().flatten();
                Ok(Flow::Return(match (value, want) {
                    (Some(value), Some(want)) => Some(self.value(value, &want)?),
                    _ => None,
                }))
            }
            Do::Assert {
                condition,
                message,
                severity,
            } => {
                if let Some(condition) = condition
                    && self.truth_of(condition)?
                {
                    return Ok(Flow::On);
                }
                let level = match severity {
                    Some(e) => {
                        let ty = self.std.severity.clone();
                        self.constant(e, Some(&ty))?.int()
                    }
                    None if condition.is_some() => 2,
                    None => 0,
                };
                let text = match message {
                    Some(e) => {
                        let ty = self.std.string.clone();
                        match self.constant(e, Some(&ty))? {
                            Value::Text(text) => text.to_string(),
                            _ => String::new(),
                        }
                    }
                    None => "this assertion failed".into(),
                };
                match level {
                    0 => (),
                    1 => self.warn(Problem::warning(pos, text)),
                    _ => return fail(pos, text),
                }
                Ok(Flow::On)
            }
            Do::Call(e) => {
                self.run_procedure(e, pos)?;
                Ok(Flow::On)
            }
        }
    }

    /// The variable that a name means, and the way to the part of it.
    fn cell(&mut self, e: &Expr, steps: &mut Vec<Step>) -> Result<(Rc<Cell>, Ty)> {
        match &e.kind {
            Kind::Name(id) => match lookup(&self.scope, &id.low).first() {
                Some(Binding::Cell(cell)) => {
                    let ty = match &*cell.value.borrow() {
                        Value::Text(text) if cell.ty.is_text() => {
                            cell.ty.with_len(text.chars().count())
                        }
                        _ => cell.ty.clone(),
                    };
                    Ok((cell.clone(), ty))
                }
                Some(Binding::Value(_)) => Err(Problem::unknown(
                    id.pos,
                    format!("`{}` can't change here", id.text),
                )),
                _ => fail(id.pos, format!("`{}` is no variable", id.text)),
            },
            Kind::Select(inner, id) => {
                let (cell, ty) = self.cell(inner, steps)?;
                let Ty::Record(record) = &ty else {
                    return fail(id.pos, format!("{} is no record", ty.name()));
                };
                match record
                    .fields
                    .iter()
                    .position(|(name, _)| name.low == id.low)
                {
                    Some(n) => {
                        steps.push(Step::Index(n));
                        Ok((cell, record.fields[n].1.clone()))
                    }
                    None => fail(id.pos, format!("the record has no `{}`", id.text)),
                }
            }
            Kind::Call(inner, args) => {
                let (cell, mut ty) = self.cell(inner, steps)?;
                for arg in args.iter() {
                    let Some(array) = ty.array().map(|a| (a.def.index.clone(), a.elem.clone()))
                    else {
                        return fail(arg.value.pos, format!("{} is no array", ty.name()));
                    };
                    let Some(bound) = ty.bound() else {
                        return Err(Problem::unknown(e.pos, "the length isn't known here"));
                    };
                    if self.is_range(&arg.value) {
                        let (range, _) = self.fixed(&arg.value)?;
                        if range.len() == 0 {
                            steps.push(Step::Part(0, 0));
                        } else {
                            let (Some(from), Some(_)) =
                                (bound.offset(range.left), bound.offset(range.right))
                            else {
                                return fail(
                                    arg.value.pos,
                                    format!("this is outside {}", ty.name()),
                                );
                            };
                            steps.push(Step::Part(from, range.len()));
                        }
                        ty = ty.with_bound(range);
                        continue;
                    }
                    let index = self.constant(&arg.value, Some(&array.0))?.int();
                    let Some(offset) = bound.offset(index) else {
                        return fail(arg.value.pos, format!("{index} is outside {}", ty.name()));
                    };
                    steps.push(Step::Index(offset));
                    ty = array.1;
                }
                Ok((cell, ty))
            }
            _ => fail(e.pos, "expected a variable"),
        }
    }

    fn set(&mut self, e: &Expr, value: Value) -> Result<()> {
        let mut steps = Vec::new();
        let (cell, _) = self.cell(e, &mut steps)?;
        store(&mut cell.value.borrow_mut(), &steps, value);
        Ok(())
    }

    fn run_procedure(&mut self, e: &Expr, pos: Pos) -> Result<()> {
        let (name, args) = match &e.kind {
            Kind::Call(name, args) => ((**name).clone(), args.clone()),
            _ => (e.clone(), Rc::new(Vec::new())),
        };
        let Kind::Name(id) = &name.kind else {
            return fail(e.pos, "expected a procedure");
        };
        let id: Id = id.clone();
        let mut library = None;
        for binding in lookup(&self.scope, &id.low) {
            match binding {
                Binding::Function(func) if func.ast.procedure && self.accepts(&func, &args)? => {
                    return self.run_own(&func, &args, pos);
                }
                Binding::Builtin(name) => library = Some(name),
                _ => (),
            }
        }
        let arg = |n: usize| -> Result<&Expr> {
            match args.get(n) {
                Some(arg) => Ok(&arg.value),
                None => fail(pos, format!("`{}` needs {} values", id.text, n + 1)),
            }
        };
        match library {
            Some("readline") => {
                let mut steps = Vec::new();
                let (file, _) = self.cell(arg(0)?, &mut steps)?;
                let (text, at) = match &*file.value.borrow() {
                    Value::List(list) => (list[0].clone(), list[1].int() as usize),
                    _ => return fail(pos, "expected a file"),
                };
                let Value::Text(text) = text else {
                    return fail(pos, "expected a file");
                };
                let rest = &text[at.min(text.len())..];
                let (line, next) = match rest.find('\n') {
                    Some(end) => (&rest[..end], at + end + 1),
                    None => (rest, text.len()),
                };
                let line = line.trim_end_matches('\r').to_owned();
                *file.value.borrow_mut() =
                    Value::list(vec![Value::Text(text.clone()), Value::Int(next as i64)]);
                self.set(arg(1)?, Value::Text(line.into()))
            }
            Some(kind @ ("read" | "hread" | "oread" | "bread" | "hex_read" | "binary_read")) => {
                let mut steps = Vec::new();
                let (line, _) = self.cell(arg(0)?, &mut steps)?;
                let Value::Text(text) = line.value.borrow().clone() else {
                    return fail(pos, "expected a line");
                };
                let mut steps = Vec::new();
                let (cell, ty) = self.cell(arg(1)?, &mut steps)?;
                let text = text.trim_start();
                let end = match ty.enum_kind() {
                    Some(EnumKind::Logic | EnumKind::Bit | EnumKind::Character) => {
                        text.chars().next().map_or(0, char::len_utf8)
                    }
                    _ => text.find(char::is_whitespace).unwrap_or(text.len()),
                };
                let base = match kind {
                    "hread" | "hex_read" => 4,
                    "oread" => 3,
                    _ => 1,
                };
                let found = read_value(&ty, &text[..end], base);
                if let Some(good) = args.get(2) {
                    self.set(&good.value, Value::bool(found.is_some()))?;
                } else if found.is_none() {
                    return fail(
                        pos,
                        format!("\"{}\" in the file is no {}", &text[..end], ty.name()),
                    );
                }
                if let Some(found) = found {
                    store(&mut cell.value.borrow_mut(), &steps, found);
                }
                *line.value.borrow_mut() = Value::Text(text[end..].into());
                Ok(())
            }
            Some("file_close" | "write" | "writeline" | "hwrite") => Ok(()),
            _ => Err(Problem::unknown(
                pos,
                format!("a constant can't use `{}`", id.text),
            )),
        }
    }

    fn run_own(&mut self, func: &Rc<Func>, args: &[crate::ast::Assoc], pos: Pos) -> Result<()> {
        let Some((ast, scope)) = func.body.borrow().clone() else {
            return fail(pos, format!("`{}` has no body", func.ast.id.text));
        };
        let list = self.arrange(func, args, pos)?;
        let inner = Names::inside(&scope);
        let mut back = Vec::new();
        for (n, (param, arg)) in ast.params.iter().zip(list).enumerate() {
            let ty = func.params[n].clone();
            let Some(arg) = arg else {
                let Some(init) = &param.init else {
                    return fail(pos, format!("`{}` needs a value", param.id.text));
                };
                let value = self.inside(scope.clone(), |e| e.value(init, &ty))?;
                inner.set(&param.id.low, Binding::Value(value));
                continue;
            };
            if param.mode == crate::ast::Mode::In {
                let value = self.value(&arg, &ty)?;
                inner.set(&param.id.low, Binding::Value(value));
                continue;
            }
            let value = self.expr(&arg, Some(&ty))?;
            let Some(known) = value.value() else {
                return Err(Problem::unknown(arg.pos, "this value must be known"));
            };
            let cell = Rc::new(Cell {
                ty: value.ty,
                value: known.into(),
            });
            inner.set(&param.id.low, Binding::Cell(cell.clone()));
            back.push((arg, cell));
        }
        self.inside(inner, |e| {
            let (decls, body) = ast.body.as_ref().unwrap();
            for decl in decls {
                e.declare(decl)?;
            }
            e.returning.push(None);
            let result = e.run_all(body);
            e.returning.pop();
            result
        })?;
        for (arg, cell) in back {
            let value = cell.value.borrow().clone();
            self.set(&arg, value)?;
        }
        Ok(())
    }
}

fn names(target: &Option<Rc<str>>, label: Option<&Id>) -> bool {
    target.is_none() || label.is_some_and(|l| Some(&l.low) == target.as_ref())
}

/// Whether a round left the loop with this label.
fn left(flow: &Flow, label: Option<&Id>) -> bool {
    matches!(flow, Flow::Exit(target) if names(target, label))
}

/// What the end of a round means for the code around the loop, if anything.
fn goes_on(flow: Flow, label: Option<&Id>) -> Option<Flow> {
    match flow {
        Flow::On => None,
        Flow::Next(target) if names(&target, label) => None,
        flow => Some(flow),
    }
}

fn store(value: &mut Value, steps: &[Step], new: Value) {
    let Some((step, rest)) = steps.split_first() else {
        *value = new;
        return;
    };
    match (value, step) {
        (Value::List(list), Step::Index(n)) => {
            store(&mut Rc::make_mut(list)[*n], rest, new);
        }
        (Value::List(list), Step::Part(from, len)) => {
            let list = Rc::make_mut(list);
            match (rest.is_empty(), new) {
                (true, new) => {
                    for (n, item) in new.items().iter().take(*len).enumerate() {
                        list[from + n] = item.clone();
                    }
                }
                (false, new) => {
                    let mut part = Value::list(list[*from..from + len].to_vec());
                    store(&mut part, rest, new);
                    for (n, item) in part.items().iter().enumerate() {
                        list[from + n] = item.clone();
                    }
                }
            }
        }
        (Value::Text(text), step) => {
            let mut chars: Vec<char> = text.chars().collect();
            match (step, new) {
                (Step::Index(n), new) => {
                    chars[*n] = char::from_u32(new.int() as u32).unwrap_or('?');
                }
                (Step::Part(from, len), Value::Text(new)) => {
                    for (n, c) in new.chars().take(*len).enumerate() {
                        chars[from + n] = c;
                    }
                }
                _ => (),
            }
            *text = chars.into_iter().collect::<String>().into();
        }
        _ => (),
    }
}
