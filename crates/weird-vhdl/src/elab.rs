//! Names and types: what the declarations of a design mean.
use crate::{
    Modules, Pos, Problem, Result,
    ast::{self, Class, Decl, Definition, Expr, Id, Kind, Limits, Subtype},
    code::*,
    library::{self, Files},
    types::*,
    unit::Module,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

pub type Scope = Rc<Names>;

#[derive(Debug, Default)]
pub struct Names {
    pub own: RefCell<HashMap<Rc<str>, Vec<Binding>>>,
    pub imports: RefCell<Vec<Scope>>,
    pub parent: Option<Scope>,
}

/// A function or procedure of the project.
#[derive(Debug)]
pub struct Func {
    pub id: usize,
    pub ast: Rc<ast::Function>,
    pub params: Vec<Ty>,
    pub result: Option<Ty>,
    pub body: RefCell<Option<(Rc<ast::Function>, Scope)>>,
}

#[derive(Clone, Debug)]
pub enum Binding {
    Type(Ty),
    Value(Ex),
    Cell(Rc<Cell>),
    Literal(Ty, u32),
    Function(Rc<Func>),
    /// A function of the libraries that come with VHDL.
    Builtin(&'static str),
    Component(Rc<ast::Component>, Scope),
    Package(Scope),
}

impl Binding {
    fn overloads(&self) -> bool {
        matches!(
            self,
            Binding::Literal(..) | Binding::Function(_) | Binding::Builtin(_)
        )
    }
}

impl Names {
    pub fn inside(parent: &Scope) -> Scope {
        Rc::new(Names {
            parent: Some(parent.clone()),
            ..Names::default()
        })
    }

    pub fn add(&self, name: &str, binding: Binding) {
        self.own
            .borrow_mut()
            .entry(name.into())
            .or_default()
            .push(binding);
    }

    pub fn set(&self, name: &str, binding: Binding) {
        self.own.borrow_mut().insert(name.into(), vec![binding]);
    }

    pub fn here(&self, name: &str) -> Vec<Binding> {
        self.own.borrow().get(name).cloned().unwrap_or_default()
    }
}

/// What `name` means in `scope`: one thing, or functions and literals to choose from.
pub fn lookup(scope: &Scope, name: &str) -> Vec<Binding> {
    let mut found: Vec<Binding> = Vec::new();
    let mut at = Some(scope.clone());
    while let Some(scope) = at {
        for list in std::iter::once(scope.here(name)).chain(
            scope
                .imports
                .borrow()
                .iter()
                .map(|import| import.here(name)),
        ) {
            for binding in list {
                if !binding.overloads() {
                    if found.is_empty() {
                        return vec![binding];
                    }
                    continue;
                }
                let known = found.iter().any(|other| match (other, &binding) {
                    (Binding::Function(a), Binding::Function(b)) => Rc::ptr_eq(a, b),
                    (Binding::Builtin(a), Binding::Builtin(b)) => a == b,
                    (Binding::Literal(a, _), Binding::Literal(b, _)) => a.same(b),
                    _ => false,
                });
                if !known {
                    found.push(binding);
                }
            }
        }
        at = scope.parent.clone();
    }
    found
}

/// The types that the language itself uses.
pub struct Std {
    pub boolean: Ty,
    pub bit: Ty,
    pub logic: Ty,
    pub character: Ty,
    pub severity: Ty,
    pub integer: Ty,
    pub natural: Ty,
    pub positive: Ty,
    pub string: Ty,
    pub bits: Ty,
    pub vector: Ty,
    pub unsigned: Ty,
    pub signed: Ty,
}

/// Translates the entities of a project, one at a time.
pub struct Elab<'a> {
    pub files: &'a Files<'a>,
    pub std: Std,
    pub root: Scope,
    pub packages: RefCell<HashMap<Rc<str>, Option<Scope>>>,
    /// The project's Verilog modules.
    pub modules: &'a Modules,
    pub hardware: bool,
    pub scope: Scope,
    pub ids: u32,
    pub module: Module,
    pub done: Vec<crate::Translated>,
    /// The Verilog names of the entities that are translated, by what they depend on.
    pub names: HashMap<String, String>,
    pub warnings: Vec<Problem>,
    pub depth: usize,
    /// The statements that a function ran so far, while one does.
    pub steps: Option<usize>,
    /// What the functions that run return.
    pub returning: Vec<Option<Ty>>,
    /// The conditions for the value that a statement assigns, while a simulation
    /// checks that it is in the range of its target.
    pub guards: Option<Vec<String>>,
    /// Signals can be outside their ranges, as in a proof about them.
    pub exact: bool,
}

pub fn fail<T>(pos: Pos, text: impl Into<String>) -> Result<T> {
    Err(Problem::error(pos, text))
}

/// A range that may depend on the circuit.
pub struct Span {
    pub left: Ex,
    pub right: Ex,
    pub down: bool,
}

impl<'a> Elab<'a> {
    pub fn new(files: &'a Files<'a>, modules: &'a Modules, hardware: bool) -> Self {
        let (std, root) = library::standard();
        Elab {
            files,
            std,
            scope: root.clone(),
            root,
            packages: RefCell::default(),
            modules,
            hardware,
            ids: 1000,
            module: Module::default(),
            done: Vec::new(),
            names: HashMap::new(),
            warnings: Vec::new(),
            depth: 0,
            steps: None,
            returning: Vec::new(),
            guards: None,
            exact: false,
        }
    }

    pub fn id(&mut self) -> u32 {
        self.ids += 1;
        self.ids
    }

    /// Run `f` with names of its own.
    pub fn inside<T>(&mut self, scope: Scope, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let before = std::mem::replace(&mut self.scope, scope);
        let out = f(self);
        self.scope = before;
        out
    }

    // Packages

    /// The package `name` of the project or of the libraries.
    pub fn package(&mut self, name: &Id) -> Result<Option<Scope>> {
        if let Some(found) = self.packages.borrow().get(&name.low) {
            return match found {
                Some(scope) => Ok(Some(scope.clone())),
                None => fail(name.pos, format!("the package `{}` uses itself", name.text)),
            };
        }
        let Some(package) = self.files.packages.get(&name.low).cloned() else {
            let scope = library::package(self, &name.low);
            if let Some(scope) = &scope {
                self.packages
                    .borrow_mut()
                    .insert(name.low.clone(), Some(scope.clone()));
            }
            return Ok(scope);
        };
        self.files.using(&package.id);
        self.packages.borrow_mut().insert(name.low.clone(), None);
        let scope = Names::inside(&self.root);
        let out = self.inside(scope.clone(), |e| {
            e.context(&package.context)?;
            for decl in &package.decls {
                e.declare(decl)?;
            }
            let Some(body) = e.files.bodies.get(&name.low).cloned() else {
                return Ok(());
            };
            e.files.using(&body.id);
            e.inside(Names::inside(&scope), |e| {
                e.context(&body.context)?;
                for decl in &body.decls {
                    // The value of a constant that the package left open.
                    if let Decl::Object(object) = decl
                        && object.class == Class::Constant
                        && !scope.here(&object.id.low).is_empty()
                    {
                        let inner = std::mem::replace(&mut e.scope, scope.clone());
                        scope.own.borrow_mut().remove(&object.id.low);
                        let out = e.declare(decl);
                        e.scope = inner;
                        out?;
                        continue;
                    }
                    e.declare(decl)?;
                }
                Ok(())
            })
        });
        let found = out.as_ref().ok().map(|()| scope.clone());
        match found {
            Some(scope) => drop(
                self.packages
                    .borrow_mut()
                    .insert(name.low.clone(), Some(scope)),
            ),
            None => drop(self.packages.borrow_mut().remove(&name.low)),
        }
        out?;
        Ok(Some(scope))
    }

    /// The `use` clauses in front of a unit.
    pub fn context(&mut self, list: &[Expr]) -> Result<()> {
        for name in list {
            self.import(name)?;
        }
        Ok(())
    }

    fn import(&mut self, name: &Expr) -> Result<()> {
        // `library.package.all`, `library.package.name` or `work.context_name`
        let mut parts: Vec<&Id> = Vec::new();
        let mut at = name;
        loop {
            match &at.kind {
                Kind::Select(inner, id) => {
                    parts.push(id);
                    at = inner;
                }
                Kind::Name(id) => {
                    parts.push(id);
                    break;
                }
                _ => return fail(at.pos, "expected the name of a package"),
            }
        }
        parts.reverse();
        let last = *parts.last().unwrap();
        if let Some(list) = self.files.contexts.get(&last.low) {
            return self.context(&list.clone());
        }
        if parts.len() == 2 && &*last.low == "ieee_std_context" {
            for name in ["std_logic_1164", "numeric_std"] {
                let scope = self.package(&Id::new(name, last.pos))?.unwrap();
                self.scope.imports.borrow_mut().push(scope);
            }
            return Ok(());
        }
        // `use package.all`, for a package that is declared here.
        let skip = usize::from(parts.len() == 3 || &*last.low != "all" && parts.len() == 2);
        let Some(package) = parts.get(skip) else {
            return Ok(());
        };
        if skip == 0 && matches!(&*package.low, "work" | "ieee" | "std") {
            return Ok(());
        }
        let Some(scope) = self.package(package)? else {
            return fail(package.pos, library::missing(&package.low, &package.text));
        };
        match &*last.low {
            "all" => self.scope.imports.borrow_mut().push(scope),
            _ if parts.len() == skip + 1 => {
                self.scope.set(&package.low, Binding::Package(scope));
            }
            name => {
                let found = scope.here(name);
                if found.is_empty() {
                    return fail(
                        last.pos,
                        format!("the package `{}` has no `{}`", package.text, last.text),
                    );
                }
                for binding in found {
                    // A type comes with its literals.
                    if let Binding::Type(ty @ Ty::Enum(def, ..)) = &binding {
                        for (n, literal) in def.literals.iter().enumerate() {
                            self.scope
                                .add(&literal.low, Binding::Literal(ty.clone(), n as u32));
                        }
                    }
                    self.scope.add(name, binding);
                }
            }
        }
        Ok(())
    }

    // Declarations

    fn free(&self, id: &Id) -> Result<()> {
        if self
            .scope
            .here(&id.low)
            .iter()
            .any(|binding| !binding.overloads())
        {
            return fail(id.pos, format!("`{}` is declared twice", id.text));
        }
        Ok(())
    }

    /// Add a declaration to the scope. Signals and variables need a module.
    pub fn declare(&mut self, decl: &Decl) -> Result<()> {
        match decl {
            Decl::Type(id, definition) => self.define(id, definition),
            Decl::Subtype(id, subtype) => {
                self.free(id)?;
                let ty = self.subtype(subtype)?;
                self.scope.set(&id.low, Binding::Type(ty));
                Ok(())
            }
            Decl::Object(object) => {
                self.free(&object.id)?;
                self.object(object)
            }
            Decl::Alias(id, ty, name) => {
                self.free(id)?;
                if let Kind::Name(of) | Kind::Select(_, of) = &name.kind {
                    let scope = self.scope.clone();
                    let found = match &name.kind {
                        Kind::Name(_) => lookup(&scope, &of.low),
                        _ => Vec::new(),
                    };
                    if found
                        .iter()
                        .any(|b| b.overloads() || matches!(b, Binding::Type(_)))
                    {
                        for binding in found {
                            self.scope.add(&id.low, binding);
                        }
                        return Ok(());
                    }
                }
                if let Ok(ty) = self.mark(name) {
                    self.scope.set(&id.low, Binding::Type(ty));
                    return Ok(());
                }
                let mut value = self.expr(name, None)?;
                if let Some(ty) = ty {
                    let ty = self.subtype(ty)?;
                    value = self.fit(value, &ty, name.pos)?;
                }
                self.scope.set(&id.low, Binding::Value(value));
                Ok(())
            }
            Decl::Function(function) => self.function(function),
            Decl::Component(component) => {
                let scope = self.scope.clone();
                self.scope.set(
                    &component.id.low,
                    Binding::Component(component.clone(), scope),
                );
                Ok(())
            }
            Decl::Use(names) => {
                for name in names {
                    self.import(name)?;
                }
                Ok(())
            }
            Decl::Attribute(name, of, value) => self.attribute(name, of, value),
        }
    }

    fn function(&mut self, ast: &Rc<ast::Function>) -> Result<()> {
        let mut params = Vec::new();
        for param in &ast.params {
            params.push(self.subtype(&param.ty)?);
        }
        let result = match &ast.result {
            Some(ty) => Some(self.subtype(ty)?),
            None => None,
        };
        if ast.body.is_some() {
            let scope = self.scope.clone();
            let mut declared = scope.here(&ast.id.low);
            if let Some(parent) = &scope.parent {
                declared.extend(parent.here(&ast.id.low));
            }
            for binding in declared {
                let Binding::Function(func) = binding else {
                    continue;
                };
                let same = func.body.borrow().is_none()
                    && func.params.len() == params.len()
                    && func.params.iter().zip(&params).all(|(a, b)| a.same(b))
                    && match (&func.result, &result) {
                        (Some(a), Some(b)) => a.same(b),
                        (None, None) => true,
                        _ => false,
                    };
                if same {
                    *func.body.borrow_mut() = Some((ast.clone(), scope));
                    return Ok(());
                }
            }
        }
        let id = self.id() as usize;
        let body = ast
            .body
            .is_some()
            .then(|| (ast.clone(), self.scope.clone()));
        let func = Rc::new(Func {
            id,
            ast: ast.clone(),
            params,
            result,
            body: RefCell::new(body),
        });
        self.scope.add(&ast.id.low, Binding::Function(func));
        Ok(())
    }

    fn define(&mut self, id: &Id, definition: &Definition) -> Result<()> {
        let name = id.text.clone();
        let number = self.id();
        let ty = match definition {
            Definition::Incomplete => return Ok(()),
            Definition::Enum(literals) => {
                let def = Rc::new(EnumDef {
                    id: number,
                    name,
                    kind: EnumKind::Own,
                    literals: literals.clone(),
                });
                let ty = Ty::Enum(def, 0, literals.len() as u32 - 1);
                for (n, literal) in literals.iter().enumerate() {
                    self.scope
                        .add(&literal.low, Binding::Literal(ty.clone(), n as u32));
                }
                ty
            }
            Definition::Range(range) => {
                let span = self.span(range)?;
                match (&span.left.ty, span.left.value(), span.right.value()) {
                    (Ty::Int(..) | Ty::AnyInt, Some(a), Some(b)) => Ty::Int(
                        Rc::new(IntDef {
                            id: number,
                            name,
                            range: Some(Bound {
                                left: a.int(),
                                right: b.int(),
                                down: span.down,
                            }),
                        }),
                        a.int().min(b.int()),
                        a.int().max(b.int()),
                    ),
                    (Ty::Real | Ty::AnyReal, ..) => Ty::Real,
                    _ => return fail(range.pos, "the limits of a type must be numbers"),
                }
            }
            Definition::Array(ranges, elem) => {
                let mut ty = self.subtype(elem)?;
                for range in ranges.iter().rev() {
                    let number = self.id();
                    let open = match &range.kind {
                        Kind::Subtype(subtype) if matches!(subtype.limits, Limits::None) => {
                            Some(self.subtype(subtype)?)
                        }
                        _ => None,
                    };
                    let (index, bound) = match open {
                        Some(index) => (index, None),
                        None => {
                            let (bound, index) = self.fixed(range)?;
                            (index, Some(bound))
                        }
                    };
                    let def = Rc::new(ArrayDef {
                        id: number,
                        name: name.clone(),
                        kind: ArrayKind::Own,
                        index,
                    });
                    ty = Ty::Array(Rc::new(ArrayTy {
                        def,
                        bound,
                        elem: ty,
                    }));
                }
                ty
            }
            Definition::Record(fields) => {
                let mut list = Vec::new();
                for (id, ty) in fields {
                    list.push((id.clone(), self.subtype(ty)?));
                }
                Ty::Record(Rc::new(RecordTy {
                    def: Rc::new(RecordDef { id: number, name }),
                    fields: list,
                }))
            }
            Definition::Access(of) => match self.subtype(of)? {
                ty if ty.is_text() => Ty::Line,
                _ => return fail(id.pos, "Weirdo doesn't support access types"),
            },
            Definition::File => Ty::File,
        };
        self.free(id)?;
        self.scope.set(&id.low, Binding::Type(ty));
        Ok(())
    }

    // Types

    /// The type that a name means.
    pub fn mark(&mut self, name: &Expr) -> Result<Ty> {
        match &name.kind {
            Kind::Name(id) => {
                let found = lookup(&self.scope, &id.low);
                match found.first() {
                    Some(Binding::Type(ty)) => Ok(ty.clone()),
                    Some(_) => fail(id.pos, format!("`{}` is no type", id.text)),
                    None => fail(id.pos, library::hint(&id.low, &id.text)),
                }
            }
            Kind::Select(prefix, id) => {
                let Some(scope) = self.prefix(prefix)? else {
                    return fail(id.pos, format!("`{}` is no type", id.text));
                };
                match scope.here(&id.low).first() {
                    Some(Binding::Type(ty)) => Ok(ty.clone()),
                    _ => fail(id.pos, format!("this package has no type `{}`", id.text)),
                }
            }
            Kind::Attr(prefix, id, _) => match &*id.low {
                "subtype" => Ok(self.expr(prefix, None)?.ty),
                "base" => self.mark(prefix),
                "element" => {
                    let ty = match self.mark(prefix) {
                        Ok(ty) => ty,
                        Err(_) => self.expr(prefix, None)?.ty,
                    };
                    match ty.array() {
                        Some(array) => Ok(array.elem.clone()),
                        None => fail(id.pos, "only an array has elements"),
                    }
                }
                _ => fail(id.pos, "expected a type"),
            },
            _ => fail(name.pos, "expected a type"),
        }
    }

    /// The package that `name` means, such as `work.types`.
    pub fn prefix(&mut self, name: &Expr) -> Result<Option<Scope>> {
        match &name.kind {
            Kind::Name(id) => {
                if let Some(Binding::Package(scope)) = lookup(&self.scope, &id.low).first() {
                    return Ok(Some(scope.clone()));
                }
                if lookup(&self.scope, &id.low).is_empty() {
                    return self.package(id);
                }
                Ok(None)
            }
            Kind::Select(library, id) => match &library.kind {
                Kind::Name(name)
                    if lookup(&self.scope, &name.low).is_empty()
                        || matches!(&*name.low, "work" | "ieee" | "std") =>
                {
                    self.package(id)
                }
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    pub fn subtype(&mut self, subtype: &Subtype) -> Result<Ty> {
        let ty = self.mark(&subtype.mark)?;
        self.limit(ty, &subtype.limits, subtype.mark.pos)
    }

    fn limit(&mut self, ty: Ty, limits: &Limits, pos: Pos) -> Result<Ty> {
        match limits {
            Limits::None => Ok(ty),
            Limits::Range(range) => {
                if matches!(ty, Ty::Real | Ty::Time) {
                    return Ok(ty);
                }
                let (bound, _) = self.fixed_as(range, Some(&ty))?;
                let (lo, hi) = match bound.down {
                    true => (bound.right, bound.left),
                    false => (bound.left, bound.right),
                };
                match ty {
                    Ty::Int(def, min, max) => {
                        if lo <= hi && (lo < min || hi > max) {
                            return fail(
                                range.pos,
                                format!("a {} is from {min} to {max}", def.name),
                            );
                        }
                        let def = Rc::new(IntDef {
                            id: def.id,
                            name: def.name.clone(),
                            range: Some(bound),
                        });
                        Ok(Ty::Int(def, lo, hi.max(lo)))
                    }
                    Ty::Enum(def, ..) => Ok(Ty::Enum(def, lo as u32, hi as u32)),
                    _ => fail(pos, format!("{} has no `range`", ty.name())),
                }
            }
            Limits::Index(ranges, inner) => self.limit_array(ty, ranges, inner, pos),
            Limits::Record(fields) => {
                let Ty::Record(record) = &ty else {
                    // `vector(field(3))` reads like a record's limits.
                    if let [(id, Limits::Index(list, inner))] = &fields[..] {
                        let call = Expr {
                            pos: id.pos,
                            kind: Kind::Call(
                                Box::new(Expr {
                                    pos: id.pos,
                                    kind: Kind::Name(id.clone()),
                                }),
                                Rc::new(
                                    list.iter()
                                        .map(|value| ast::Assoc {
                                            choices: Vec::new(),
                                            value: value.clone(),
                                        })
                                        .collect(),
                                ),
                            ),
                        };
                        return self.limit_array(ty, &[call], inner, pos);
                    }
                    return fail(pos, format!("{} is no record", ty.name()));
                };
                let mut out = record.fields.clone();
                for (id, limits) in fields {
                    let Some(field) = out.iter_mut().find(|(name, _)| name.low == id.low) else {
                        return fail(id.pos, format!("the record has no `{}`", id.text));
                    };
                    field.1 = self.limit(field.1.clone(), limits, id.pos)?;
                }
                Ok(Ty::Record(Rc::new(RecordTy {
                    def: record.def.clone(),
                    fields: out,
                })))
            }
        }
    }

    fn limit_array(&mut self, ty: Ty, ranges: &[Expr], inner: &Limits, pos: Pos) -> Result<Ty> {
        let Ty::Array(array) = &ty else {
            return fail(pos, format!("{} is no array", ty.name()));
        };
        let Some((first, rest)) = ranges.split_first() else {
            return self.limit(ty, inner, pos);
        };
        let bound = match first.kind {
            Kind::Open => array.bound,
            _ => match self.fixed(first) {
                Ok((bound, _)) => Some(bound),
                // Only a text can have another length each time.
                Err(problem) if problem.unknown && ty.is_text() => None,
                Err(problem) => return Err(problem),
            },
        };
        let elem = match rest.is_empty() {
            true => self.limit(array.elem.clone(), inner, pos)?,
            false => self.limit_array(array.elem.clone(), rest, inner, pos)?,
        };
        Ok(Ty::Array(Rc::new(ArrayTy {
            def: array.def.clone(),
            bound,
            elem,
        })))
    }

    /// A range, from what stands for one: `a to b`, `x'range`, a type.
    pub fn span(&mut self, range: &Expr) -> Result<Span> {
        self.span_as(range, None)
    }

    fn span_as(&mut self, range: &Expr, want: Option<&Ty>) -> Result<Span> {
        let of = |bound: Bound, ty: &Ty| {
            let value = |n: i64| {
                let value = match ty {
                    Ty::Enum(..) => Value::Enum(n as u32),
                    _ => Value::Int(n),
                };
                Ex::known(ty.clone(), value)
            };
            Span {
                left: value(bound.left),
                right: value(bound.right),
                down: bound.down,
            }
        };
        match &range.kind {
            Kind::Range(left, down, right) => {
                let guess = match want {
                    Some(ty) => Some(ty.clone()),
                    None => {
                        let left = self.guess(left)?;
                        let right = self.guess(right)?;
                        left.iter().chain(&right).find(|ty| ty.is_known()).cloned()
                    }
                };
                Ok(Span {
                    left: self.expr(left, guess.as_ref())?,
                    right: self.expr(right, guess.as_ref())?,
                    down: *down,
                })
            }
            Kind::Attr(prefix, id, argument) if matches!(&*id.low, "range" | "reverse_range") => {
                let mut ty = match self.mark(prefix) {
                    Ok(ty) => ty,
                    Err(_) => self.expr(prefix, None)?.ty,
                };
                if let Some(argument) = argument {
                    let n = self.constant(argument, None)?.int();
                    for _ in 1..n {
                        let Some(array) = ty.array() else { break };
                        ty = array.elem.clone();
                    }
                }
                let Some(array) = ty.array() else {
                    let bound = self.limits_of(&ty, prefix.pos)?;
                    return Ok(of(bound, &ty));
                };
                let Some(mut bound) = array.bound else {
                    if ty.is_text() {
                        let first = self.known_int(1);
                        let last = self.text_limit(prefix, "right", prefix.pos)?;
                        let back = &*id.low == "reverse_range";
                        return Ok(Span {
                            left: if back { last.clone() } else { first.clone() },
                            right: if back { first } else { last },
                            down: back,
                        });
                    }
                    return fail(prefix.pos, "the length isn't known here");
                };
                if &*id.low == "reverse_range" {
                    bound = Bound {
                        left: bound.right,
                        right: bound.left,
                        down: !bound.down,
                    };
                }
                Ok(of(bound, &array.def.index.clone()))
            }
            Kind::Subtype(subtype) => {
                let ty = self.subtype(subtype)?;
                let bound = self.limits_of(&ty, range.pos)?;
                Ok(of(bound, &ty))
            }
            Kind::Name(_) | Kind::Select(..) => {
                let ty = self.mark(range)?;
                let bound = self.limits_of(&ty, range.pos)?;
                Ok(of(bound, &ty))
            }
            _ => fail(range.pos, "expected a range, such as `7 downto 0`"),
        }
    }

    fn limits_of(&self, ty: &Ty, pos: Pos) -> Result<Bound> {
        let (left, right) = match ty {
            Ty::Int(def, lo, hi) => match def.range {
                Some(range) => return Ok(range),
                None => (*lo, *hi),
            },
            Ty::Enum(_, lo, hi) => (*lo as i64, *hi as i64),
            _ => return fail(pos, format!("{} has no range", ty.name())),
        };
        Ok(Bound {
            left,
            right,
            down: false,
        })
    }

    /// A range of known numbers, and the type of its limits.
    pub fn fixed(&mut self, range: &Expr) -> Result<(Bound, Ty)> {
        self.fixed_as(range, None)
    }

    fn fixed_as(&mut self, range: &Expr, want: Option<&Ty>) -> Result<(Bound, Ty)> {
        let span = self.span_as(range, want)?;
        let (Some(left), Some(right)) = (span.left.value(), span.right.value()) else {
            return Err(Problem::unknown(
                range.pos,
                "this range must be known when the circuit is built",
            ));
        };
        let ty = match &span.left.ty {
            Ty::AnyInt => match &span.right.ty {
                Ty::AnyInt => self.std.integer.clone(),
                other => other.clone(),
            },
            // The type, without the limits of the value.
            Ty::Int(def, ..) if def.id == 0 => self.std.integer.clone(),
            other => other.clone(),
        };
        Ok((
            Bound {
                left: left.int(),
                right: right.int(),
                down: span.down,
            },
            ty,
        ))
    }

    /// A value that is known before the circuit runs.
    pub fn constant(&mut self, value: &Expr, want: Option<&Ty>) -> Result<Value> {
        let found = self.expr(value, want)?;
        match found.value() {
            Some(value) => Ok(value),
            None => Err(Problem::unknown(
                value.pos,
                "this value must be known when the circuit is built",
            )),
        }
    }
}
