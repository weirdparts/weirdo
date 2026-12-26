//! Entities, and the parts of their architectures that work side by side.
use crate::{
    Direction, Like, Pos, Problem, Result, Root, Translated,
    ast::{
        self, Assoc, Block as Body, Class, Concurrent, Do, Expr, Id, Kind, Mode, Op, Part,
        Sensitivity, Source, Stmt, Unit,
    },
    calls::declared_range,
    code::*,
    elab::{Binding, Elab, Names, Scope, fail, lookup},
    expr::*,
    library,
    types::*,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
};

/// A line of Verilog, and the place in the VHDL that it is for.
#[derive(Clone, Debug)]
pub struct Line {
    pub depth: usize,
    pub text: String,
    pub pos: Pos,
}

/// The architecture, or the inside of a `generate`.
#[derive(Default)]
pub struct Block {
    pub id: usize,
    pub names: HashSet<String>,
    pub objects: Vec<(Rc<Obj>, Option<Ex>)>,
    pub declared: Vec<Line>,
    pub functions: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq)]
enum Drives {
    /// `assign`
    Wire,
    Process,
    /// The output of another module.
    Module,
}

#[derive(Clone, Debug)]
struct Driver {
    by: usize,
    kind: Drives,
    /// The first and last of its bits, from the left. All if missing.
    bits: Option<(u64, u64)>,
    /// Those bits in Verilog, such as `[3:0]`.
    part: String,
    pos: Pos,
}

/// Where a `return` leaves its value.
pub struct Return {
    pub name: String,
    pub want: Option<Ty>,
    pub found: Option<Ty>,
    pub flag: Option<String>,
}

pub struct Loop {
    pub label: Option<Rc<str>>,
    pub skip: Option<String>,
    pub exit: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Place {
    /// Side by side with others
    #[default]
    Parts,
    Process,
    Function,
}

/// The module that is being written.
#[derive(Default)]
pub struct Module {
    pub name: String,
    pub entity: String,
    root: Root,
    pub blocks: Vec<Block>,
    pub place: Place,
    /// The names of enumerations' values, by type.
    states: HashMap<u32, Vec<String>>,
    tables: HashMap<String, Ex>,
    pub functions: HashMap<String, (String, Ty)>,
    /// The functions that are being written.
    pub writing: Vec<String>,
    /// The signals that something reads, by the Verilog name.
    pub reads: Vec<BTreeMap<String, Rc<str>>>,
    drivers: BTreeMap<String, Vec<Driver>>,
    /// The parts that can let go of what they drive.
    floats: BTreeSet<usize>,
    /// What drives a signal now.
    by: usize,
    count: usize,
    pub out: Vec<Line>,
    pub depth: usize,
    pub returns: Vec<Return>,
    pub loops: Vec<Loop>,
    /// The clocks whose last value a process remembers, and in what.
    pub edges: BTreeMap<String, String>,
    /// Variables of procedures, to use them again in the next call.
    pub locals: HashMap<(usize, usize, String, String), Rc<Obj>>,
    pub inline: usize,
    /// The values that variables must have here.
    pub known: HashMap<usize, Value>,
    /// Whether to note the variables that something reads too.
    pub follow: bool,
    attributes: HashMap<String, Vec<(String, String)>>,
    /// Kept from one try to the next: arrays that something uses as a whole,
    /// and signals with more than one kind of driver.
    packed: HashSet<String>,
    /// Arrays that are one vector, because Icarus can't write to a part of an
    /// element that isn't known.
    flat: HashSet<String>,
    shared: HashSet<String>,
    /// Memories whose new elements a process can't pass on to what reads them.
    slow: HashSet<String>,
    again: bool,
    /// What a clocked process of a circuit wrote to memories until now.
    pub writes: Option<Vec<Write>>,
    /// Helpers for files that the module needs.
    pub helpers: BTreeSet<&'static str>,
}

/// A clocked process that wrote to a variable's element.
pub struct Write {
    line: usize,
    leaf: String,
    index: Ex,
    ty: Ty,
    right: String,
    /// Whether it wrote, where and what, if something reads it afterwards.
    pub passed: Option<[String; 3]>,
}

pub struct Saved {
    out: Vec<Line>,
    depth: usize,
    place: Place,
    loops: Vec<Loop>,
    known: HashMap<usize, Value>,
    returns: usize,
    writes: Option<Vec<Write>>,
}

impl Module {
    pub fn in_process(&self) -> bool {
        !self.blocks.is_empty() && self.place != Place::Parts
    }

    /// A name that nothing in the module has.
    pub fn name(&mut self, text: &str) -> String {
        let base = plain(text);
        let mut name = base.clone();
        let mut n = 1;
        while self.blocks.iter().any(|b| b.names.contains(&name)) {
            n += 1;
            name = format!("{base}_{n}");
        }
        if let Some(block) = self.blocks.last_mut() {
            block.names.insert(name.clone());
        }
        name
    }

    pub fn emit(&mut self, pos: Pos, text: impl Into<String>) {
        self.out.push(Line {
            depth: self.depth,
            text: text.into(),
            pos,
        });
    }

    /// Lines that go inside `head` and `end`.
    pub fn open(&mut self, pos: Pos, head: impl Into<String>) {
        self.emit(pos, head);
        self.depth += 1;
    }

    pub fn close(&mut self, pos: Pos, end: &str) {
        self.depth -= 1;
        self.emit(pos, end);
    }

    /// Start a function, whose lines come out of [`leave`](Self::leave).
    pub fn enter(&mut self, _name: &str) -> Saved {
        self.blocks.push(Block::default());
        Saved {
            out: std::mem::take(&mut self.out),
            depth: std::mem::replace(&mut self.depth, 0),
            place: std::mem::replace(&mut self.place, Place::Function),
            loops: std::mem::take(&mut self.loops),
            known: std::mem::take(&mut self.known),
            returns: self.returns.len(),
            writes: self.writes.take(),
        }
    }

    pub fn leave(&mut self, saved: Saved) -> (Vec<Line>, Vec<Line>) {
        let block = self.blocks.pop().unwrap();
        self.depth = saved.depth;
        self.place = saved.place;
        self.loops = saved.loops;
        self.known = saved.known;
        self.returns.truncate(saved.returns);
        self.writes = saved.writes;
        (block.declared, std::mem::replace(&mut self.out, saved.out))
    }

    /// Forget what is only known if some statements ran, or if they didn't.
    pub fn merge(&mut self, other: &HashMap<usize, Value>) {
        self.known.retain(|id, value| other.get(id) == Some(value));
    }

    fn next(&mut self) -> usize {
        self.count += 1;
        self.count
    }
}

/// Whether Verilog has a value with a `z`.
fn lets_go(text: &str) -> bool {
    text.split("'b")
        .skip(1)
        .any(|digits| digits.trim_start_matches(['0', '1', 'x']).starts_with('z'))
}

/// A part of something that Verilog declares by itself.
struct Leaf {
    /// The fields on the way, such as `_data_valid`.
    fields: String,
    dims: Vec<Bound>,
    ty: Ty,
}

fn leaves(ty: &Ty, fields: String, dims: Vec<Bound>, pos: Pos, out: &mut Vec<Leaf>) -> Result<()> {
    match ty {
        Ty::Record(record) => {
            for (id, ty) in &record.fields {
                leaves(ty, format!("{fields}_{}", id.text), dims.clone(), pos, out)?;
            }
        }
        Ty::Array(_) if ty.width() == Some(0) => (),
        Ty::Array(array) if !ty.is_bits() && !ty.is_text() => {
            let Some(bound) = array.bound else {
                return fail(pos, "this needs a length, as in `(7 downto 0)`");
            };
            let mut dims = dims;
            dims.push(bound);
            leaves(&array.elem, fields, dims, pos, out)?;
        }
        Ty::Array(array) if array.bound.is_none() && !ty.is_text() => {
            return fail(pos, "this needs a length, as in `(7 downto 0)`");
        }
        ty => out.push(Leaf {
            fields,
            dims,
            ty: ty.clone(),
        }),
    }
    Ok(())
}

fn has_record(ty: &Ty) -> bool {
    match ty {
        Ty::Record(_) => true,
        Ty::Array(a) => has_record(&a.elem),
        _ => false,
    }
}

/// The part of a start value that belongs to a leaf, one for each element.
fn leaf_values(ty: &Ty, value: &Value, fields: &str, out: &mut Vec<Value>) {
    match ty {
        Ty::Record(record) => {
            for ((id, ty), value) in record.fields.iter().zip(value.items()) {
                if let Some(rest) = fields.strip_prefix(&format!("_{}", id.text))
                    && (rest.is_empty() || rest.starts_with('_'))
                {
                    leaf_values(ty, value, rest, out);
                }
            }
        }
        Ty::Array(array) if !ty.is_bits() && !ty.is_text() => {
            for value in value.items() {
                leaf_values(&array.elem, value, fields, out);
            }
        }
        _ if fields.is_empty() => out.push(value.clone()),
        _ => (),
    }
}

/// Elements that are few enough to show in the waves.
const FEW: usize = 8;

impl Elab<'_> {
    pub fn warn(&mut self, problem: Problem) {
        if !self.warnings.contains(&problem) {
            self.warnings.push(problem);
        }
    }

    /// Look for mistakes in packages that no entity uses.
    pub fn check_packages(&mut self) -> Vec<Problem> {
        let mut names: Vec<Id> = self.files.packages.values().map(|p| p.id.clone()).collect();
        names.sort_by_key(|id| id.pos);
        names
            .iter()
            .filter_map(|id| self.package(id).err())
            .collect()
    }

    // Objects

    pub fn new_obj(&mut self, name: String, ty: Ty, class: Class, id: &Id) -> Rc<Obj> {
        Rc::new(Obj {
            id: self.id() as usize,
            name,
            ty,
            class,
            shown: id.text.clone(),
            pos: id.pos,
        })
    }

    /// All of an object.
    pub fn whole(&self, obj: &Rc<Obj>) -> Ex {
        Ex {
            ty: obj.ty.clone(),
            v: V::Ref(Box::new(Ref {
                obj: obj.clone(),
                fields: String::new(),
                index: Vec::new(),
                view: view(&obj.ty, self),
                bit: false,
                dims: 0,
            })),
        }
    }

    /// Declare a signal, constant, variable or file.
    pub fn object(&mut self, object: &ast::Object) -> Result<()> {
        let id = &object.id;
        let mut ty = self.subtype(&object.ty)?;
        if object.class == Class::File {
            return self.file(object);
        }
        let mut init = None;
        if let Some(value) = &object.init {
            let value = self.expr(value, Some(&ty))?;
            let value = self.fit(value, &ty, object.init.as_ref().unwrap().pos)?;
            if ty.width().is_none() && ty.array().is_some() {
                ty = value.ty.clone();
            }
            init = Some(value);
        } else if ty.is_text()
            && ty.bound().is_none()
            && !self.running()
            && let ast::Limits::Index(ranges, _) = &object.ty.limits
        {
            let span = self.span(&ranges[0])?;
            let len = self.ints(Op::Sub, span.right, span.left, id.pos)?;
            let len = self.index_text(&len, id.pos)?;
            self.module.helpers.insert(crate::stmt::BLANK);
            init = Some(Ex::code(
                ty.clone(),
                Code::one(format!("weirdo_blank({len} + 1)")),
            ));
        }
        if object.class == Class::Constant {
            let Some(value) = init else {
                if self.module.blocks.is_empty() {
                    // The package's body has it.
                    return Ok(());
                }
                return fail(id.pos, format!("the constant `{}` needs a value", id.text));
            };
            if value.value().is_some() {
                self.scope.set(&id.low, Binding::Value(value));
                return Ok(());
            }
            if !self.module.in_process() {
                return Err(Problem::unknown(
                    id.pos,
                    format!("the value of the constant `{}` must be known", id.text),
                ));
            }
            let place = self.local(id, value.ty.clone())?;
            self.scope.set(&id.low, Binding::Value(place.clone()));
            return self.assign(&place, &value, "=", id.pos);
        }
        if self.running() {
            let value = match init.as_ref().map(Ex::value) {
                Some(Some(value)) => value,
                Some(None) => return Err(Problem::unknown(id.pos, "this value must be known")),
                None => match ty.start() {
                    Some(value) => value,
                    None => return fail(id.pos, format!("`{}` needs a length", id.text)),
                },
            };
            let cell = Cell {
                ty,
                value: value.into(),
            };
            self.scope.set(&id.low, Binding::Cell(Rc::new(cell)));
            return Ok(());
        }
        if self.module.blocks.is_empty() {
            return fail(
                id.pos,
                "Weirdo doesn't support signals and variables in packages",
            );
        }
        if object.class == Class::Signal && self.module.in_process() {
            return fail(id.pos, "a process has variables, not signals");
        }
        if self.module.place == Place::Function || self.module.inline > 0 {
            let place = self.local(id, ty.clone())?;
            self.scope.set(&id.low, Binding::Value(place.clone()));
            let value = match init {
                Some(value) => Some(value),
                None => ty.start().map(|value| Ex::known(ty.clone(), value)),
            };
            if let Some(value) = value {
                self.assign(&place, &value, "=", id.pos)?;
            }
            return Ok(());
        }
        if let Some(value) = &init
            && value.value().is_none()
        {
            return Err(Problem::unknown(
                id.pos,
                format!("the first value of `{}` must be known", id.text),
            ));
        }
        leaves(&ty, String::new(), Vec::new(), id.pos, &mut Vec::new())?;
        let name = self.module.name(&id.text);
        let obj = self.new_obj(name, ty, object.class, id);
        self.reserve(&obj)?;
        let value = self.whole(&obj);
        self.scope.set(&id.low, Binding::Value(value));
        self.module
            .blocks
            .last_mut()
            .unwrap()
            .objects
            .push((obj, init));
        Ok(())
    }

    /// Keep the names of a record's fields free.
    fn reserve(&mut self, obj: &Rc<Obj>) -> Result<()> {
        let mut list = Vec::new();
        leaves(&obj.ty, String::new(), Vec::new(), obj.pos, &mut list)?;
        if let Some(block) = self.module.blocks.last_mut() {
            for leaf in list {
                block.names.insert(format!("{}{}", obj.name, leaf.fields));
            }
        }
        Ok(())
    }

    /// A variable of a function, or of a procedure in a process.
    pub fn local(&mut self, id: &Id, ty: Ty) -> Result<Ex> {
        if self.module.place != Place::Function {
            // The next call can have the same one.
            let key = (
                self.module.by,
                self.module.inline,
                id.low.to_string(),
                format!("{:?}", ty.name()) + &ty.width().unwrap_or(0).to_string(),
            );
            if let Some(obj) = self.module.locals.get(&key) {
                let obj = obj.clone();
                return Ok(self.whole(&obj));
            }
            let name = self.module.name(&id.text);
            let obj = self.new_obj(name, ty, Class::Variable, id);
            self.reserve(&obj)?;
            self.module.locals.insert(key, obj.clone());
            let value = self.whole(&obj);
            self.module
                .blocks
                .last_mut()
                .unwrap()
                .objects
                .push((obj, None));
            return Ok(value);
        }
        let name = self.module.name(&id.text);
        let obj = self.new_obj(name, ty, Class::Variable, id);
        self.reserve(&obj)?;
        let mut list = Vec::new();
        leaves(&obj.ty, String::new(), Vec::new(), id.pos, &mut list)?;
        for leaf in list {
            let shown = format!("{}{}", obj.name, leaf.fields);
            self.module.packed.insert(shown.clone());
            let range = declared_range(&leaf.ty, id.pos)?;
            let text = format!("{}{shown};", self.ranged(&shown, &range, &leaf));
            self.module.blocks.last_mut().unwrap().declared.push(Line {
                depth: 0,
                text,
                pos: id.pos,
            });
        }
        Ok(self.whole(&obj))
    }

    fn file(&mut self, object: &ast::Object) -> Result<()> {
        let id = &object.id;
        let name = match &object.init {
            Some(name) => Some(self.constant(name, Some(&self.std.string.clone()))?),
            None => None,
        };
        let name = match name {
            Some(Value::Text(name)) => name.to_string(),
            _ => String::new(),
        };
        if self.running() || self.module.blocks.is_empty() {
            let text = match name.is_empty() {
                true => String::new(),
                false => match self.data(&name) {
                    Some((_, text)) => text,
                    None => return fail(id.pos, format!("there is no file \"{name}\"")),
                },
            };
            let cell = Cell {
                ty: Ty::File,
                value: Value::list(vec![Value::Text(text.into()), Value::Int(0)]).into(),
            };
            self.scope.set(&id.low, Binding::Cell(Rc::new(cell)));
            return Ok(());
        }
        if self.hardware {
            return fail(id.pos, "a circuit has no files");
        }
        let shown = self.module.name(&id.text);
        let obj = self.new_obj(shown.clone(), Ty::File, Class::File, id);
        let value = self.whole(&obj);
        self.scope.set(&id.low, Binding::Value(value));
        let block = self.module.blocks.last_mut().unwrap();
        block.declared.push(Line {
            depth: 0,
            text: format!("integer {shown} = 0;"),
            pos: id.pos,
        });
        if !name.is_empty() {
            let (mode, name) = match object.mode {
                Mode::Out => ("w", name),
                _ => ("r", self.located(&name)),
            };
            let block = self.module.blocks.last_mut().unwrap();
            block.declared.push(Line {
                depth: 0,
                text: format!("initial {shown} = $fopen({}, \"{mode}\");", quoted(&name)),
                pos: id.pos,
            });
        }
        Ok(())
    }

    /// The text of a file, named from the project or from `fabric`.
    fn data(&self, name: &str) -> Option<(String, String)> {
        let read = self.files.read?;
        let name = name.trim_start_matches("./");
        [
            name,
            &format!("fabric/{name}"),
            &format!("fabric/{}", name.rsplit('/').next()?),
        ]
        .into_iter()
        .find_map(|path| Some((path.to_owned(), read(path)?)))
    }

    /// Where a simulation finds a file that it reads.
    pub fn located(&self, name: &str) -> String {
        self.data(name).map_or(name.to_owned(), |(path, _)| path)
    }

    pub fn attribute(&mut self, name: &Id, of: &[Id], value: &Expr) -> Result<()> {
        if self.module.blocks.is_empty() {
            return Ok(());
        }
        let Ok(value) = self.expr(value, None) else {
            return Ok(());
        };
        let text = match value.value() {
            Some(Value::Text(text)) => quoted(&text),
            Some(Value::Int(n)) => n.to_string(),
            Some(known) if value.ty.is_bool() => u8::from(known.is_true()).to_string(),
            _ => return Ok(()),
        };
        for id in of {
            if let Some(Binding::Value(Ex {
                v: V::Ref(place), ..
            })) = lookup(&self.scope, &id.low).first()
            {
                self.module
                    .attributes
                    .entry(place.obj.name.clone())
                    .or_default()
                    .push((name.low.to_string(), text.clone()));
            }
        }
        Ok(())
    }

    /// The Verilog name of a value of an enumeration.
    pub fn state_name(&mut self, def: &Rc<EnumDef>, n: u32) -> String {
        if let Some(names) = self.module.states.get(&def.id) {
            return names[n as usize].clone();
        }
        // The waves would list the names as signals.
        if self.module.blocks.is_empty() || !self.hardware {
            return format!("{}'d{n}", def.bits());
        }
        let bits = def.bits();
        // Names go in the module itself, where all of it can see them.
        let mut names = Vec::new();
        for literal in &def.literals {
            let base = match literal.text.strip_prefix('\'') {
                Some(c) => format!("{}_{}", def.name, c.trim_end_matches('\'')),
                None => literal.text.to_string(),
            };
            let name = self.module.name(&base);
            self.module.blocks[0].names.insert(name.clone());
            names.push(name);
        }
        let list: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(n, name)| format!("{name} = {bits}'d{n}"))
            .collect();
        let range = match bits {
            1 => String::new(),
            _ => format!("[{}:0] ", bits - 1),
        };
        let pos = def.literals.first().map(|l| l.pos).unwrap_or_default();
        let pos = if pos.line == 0 { Pos::default() } else { pos };
        self.module.blocks[0].declared.push(Line {
            depth: 0,
            text: format!("localparam {range}{};", list.join(", ")),
            pos,
        });
        self.module.states.insert(def.id, names.clone());
        names[n as usize].clone()
    }

    /// A place in the circuit for known values that something looks up.
    pub fn table(&mut self, name: &str, ty: &Ty, value: Value, pos: Pos) -> Result<Ex> {
        if self.module.blocks.is_empty() || self.running() {
            return Err(Problem::unknown(
                pos,
                "this index must be known when the circuit is built",
            ));
        }
        let mut bits = String::new();
        value.bits(ty, &mut bits);
        let key = format!("{:?} {bits}", ty.name());
        if let Some(found) = self.module.tables.get(&key) {
            return Ok(found.clone());
        }
        let name = self.module.name(name);
        self.module.blocks[0].names.insert(name.clone());
        let id = Id::new(&name, pos);
        let obj = self.new_obj(name, ty.clone(), Class::Constant, &id);
        let place = self.whole(&obj);
        self.module.blocks[0]
            .objects
            .push((obj, Some(Ex::known(ty.clone(), value))));
        self.module.tables.insert(key, place.clone());
        Ok(place)
    }

    // Reading and writing

    /// Whether the array `leaf` is one piece that can be used as a whole.
    fn is_packed(&self, leaf: &str) -> bool {
        self.module.packed.contains(leaf)
    }

    /// `logic [0:3][7:0] ` from `logic [7:0] `
    fn ranged(&self, name: &str, range: &str, leaf: &Leaf) -> String {
        if self.module.flat.contains(name) {
            let count: usize = leaf.dims.iter().map(|d| d.len()).product();
            let bits = leaf.ty.width().unwrap_or(1) * count as u64;
            return format!("logic [{}:0] ", bits - 1);
        }
        with_dims(range, &leaf.dims)
    }

    /// The part of a vector with all the elements that `place` means.
    fn flattened(&mut self, place: &Ref, ty: &Ty, pos: Pos) -> Result<String> {
        let mut list = Vec::new();
        leaves(&place.obj.ty, String::new(), Vec::new(), pos, &mut list)?;
        let leaf = list
            .into_iter()
            .find(|leaf| leaf.fields == place.fields)
            .unwrap();
        let count: u64 = leaf.dims.iter().map(|d| d.len() as u64).product();
        let total = leaf.ty.width().unwrap_or(1) * count;
        let mut size = total;
        let mut plus = 0;
        let mut terms = Vec::new();
        let mut index = place.index.iter();
        let own = leaf.ty.bound().filter(|_| leaf.ty.is_bits());
        for bound in leaf.dims.iter().copied().chain(own) {
            let step = size / (bound.len() as u64).max(1);
            let (at, done) = match index.next() {
                Some(at) => (at.clone(), false),
                None => match (&place.view, ty.len()) {
                    (Some(view), Some(len)) => {
                        // Down to its last element, from the right
                        let last = self.known_int(len as i64 - 1);
                        let op = if view.down { Op::Sub } else { Op::Add };
                        size = step * len as u64;
                        (self.ints(op, view.left.clone(), last, pos)?, true)
                    }
                    _ => break,
                },
            };
            if !done {
                size = step;
            }
            // How many elements are to the right of this one
            let (sign, first) = match bound.down {
                true => (1, -bound.right),
                false => (-1, bound.right),
            };
            plus += first * step as i64;
            match at.known_int() {
                Some(at) => plus += sign * at * step as i64,
                None => terms.push((sign * step as i64, self.index_text(&at, pos)?)),
            }
            if done {
                break;
            }
        }
        if size == total {
            return Ok(String::new());
        }
        if terms.is_empty() {
            return Ok(match size {
                1 => format!("[{plus}]"),
                _ => format!("[{}:{plus}]", plus + size as i64 - 1),
            });
        }
        let mut text = plus.to_string();
        for (step, index) in terms {
            let sign = if step < 0 { "-" } else { "+" };
            text += &format!(" {sign} {} * ({index})", step.abs());
        }
        Ok(match size {
            1 => format!("[{text}]"),
            _ => format!("[{text} +: {size}]"),
        })
    }

    fn pack(&mut self, leaf: &str) {
        if !self.module.packed.contains(leaf) {
            self.module.packed.insert(leaf.to_owned());
            self.module.again = true;
        }
    }

    /// The Verilog for the value of a signal or variable.
    pub fn read(&mut self, place: &Ref, ty: &Ty, pos: Pos) -> Result<Code> {
        self.place(place, ty, pos, None)
    }

    /// Like `code`, without a note that something reads the signal.
    pub fn quiet(&mut self, value: &Ex) -> Result<String> {
        self.module.reads.push(BTreeMap::new());
        let out = self.code(value, Pos::default());
        self.module.reads.pop();
        Ok(out?.text)
    }

    /// The Verilog for a place that takes a value.
    fn written(&mut self, value: &Ex, kind: &Drives, pos: Pos) -> Result<Code> {
        let V::Ref(place) = &value.v else {
            return fail(pos, "this can't take a value");
        };
        self.place(&place.clone(), &value.ty, pos, Some(kind.clone()))
    }

    fn place(&mut self, place: &Ref, ty: &Ty, pos: Pos, write: Option<Drives>) -> Result<Code> {
        let split = match ty {
            Ty::Record(_) => true,
            Ty::Array(array) if !ty.is_bits() && !ty.is_text() => {
                let view = place.view.as_ref().unwrap();
                let declared = view.left.known_int();
                has_record(&array.elem) || declared.is_none() || !self.is_all(place, ty)
            }
            _ => false,
        };
        if split {
            let whole = Ex {
                ty: ty.clone(),
                v: V::Ref(Box::new(place.clone())),
            };
            let mut parts = Vec::new();
            match ty {
                Ty::Record(record) => {
                    for (id, _) in &record.fields {
                        parts.push(self.field(&whole, &id.low, pos)?);
                    }
                }
                _ => {
                    for n in 0..ty.len().unwrap_or(0) {
                        parts.push(self.nth(&whole, n, pos)?);
                    }
                }
            }
            let mut texts = Vec::new();
            for part in &parts {
                let V::Ref(inner) = &part.v else {
                    unreachable!()
                };
                if part.ty.width() == Some(0) {
                    continue;
                }
                texts.push(self.place(inner, &part.ty, pos, write.clone())?.text);
            }
            return Ok(Code::one(match texts.len() {
                0 => return fail(pos, "this has no elements"),
                1 => texts.remove(0),
                _ => format!("{{{}}}", texts.join(", ")),
            }));
        }
        if write.is_some() {
            self.module.known.remove(&place.obj.id);
        }
        let leaf = format!("{}{}", place.obj.name, place.fields);
        if !ty.is_bits() && ty.array().is_some() && !ty.is_text() {
            self.pack(&leaf);
        }
        if write.is_some() && !self.hardware && place.dims > 0 {
            let open = place.index[..place.dims]
                .iter()
                .position(|index| index.value().is_none());
            let count =
                place.index.len() + usize::from(place.view.is_some() && !self.is_all(place, ty));
            let mut list = Vec::new();
            leaves(&place.obj.ty, String::new(), Vec::new(), pos, &mut list)?;
            let few = list.iter().any(|own| {
                own.fields == place.fields
                    && own.dims.iter().map(|d| d.len()).product::<usize>() <= FEW
            });
            if open.is_some_and(|at| at + 1 < count)
                && (few || self.is_packed(&leaf))
                && !self.module.flat.contains(&leaf)
            {
                self.module.flat.insert(leaf.clone());
                self.module.again = true;
            }
        }
        let flat = self.module.flat.contains(&leaf);
        let mut text = leaf.clone();
        if flat {
            text += &self.flattened(place, ty, pos)?;
        }
        let mut list = Vec::new();
        if ty.enum_kind() == Some(EnumKind::Character) {
            leaves(&place.obj.ty, String::new(), Vec::new(), pos, &mut list)?;
        }
        let whole = list
            .iter()
            .find(|own| own.fields == place.fields && own.ty.is_text());
        for (n, index) in place.index.iter().enumerate().filter(|_| !flat) {
            // Verilog counts the characters of a text from 0.
            let index = match whole {
                Some(own) if n == own.dims.len() => {
                    let first = own.ty.bound().map_or(1, |bound| bound.left);
                    let first = self.known_int(first);
                    self.ints(Op::Sub, index.clone(), first, pos)?
                }
                _ => index.clone(),
            };
            text += &format!("[{}]", self.index_text(&index, pos)?);
        }
        if let Some(view) = &place.view
            && ty.is_text()
            && !self.is_all(place, ty)
            && write.is_none()
        {
            let len = self.known_int(ty.len().unwrap_or(0) as i64);
            let first = self.first(place);
            let from = self.ints(Op::Sub, view.left.clone(), first, pos)?;
            let to = self.ints(Op::Add, from.clone(), len, pos)?;
            let (from, to) = (self.index_text(&from, pos)?, self.index_text(&to, pos)?);
            self.module.helpers.insert(crate::stmt::PART);
            text = format!("weirdo_part({text}, {from}, {to})");
        }
        if let (Some(view), Some(len)) = (&place.view, ty.len())
            && ty.is_bits()
            && !flat
        {
            if len == 0 {
                return fail(pos, "this has no elements");
            }
            if !self.is_all(place, ty) {
                let last = len as i64 - 1;
                let step = self.known_int(last);
                match (view.left.known_int(), view.down) {
                    (Some(left), true) => {
                        text += &format!("[{left}:{}]", left - last);
                    }
                    (Some(left), false) => {
                        text += &format!("[{left}:{}]", left + last);
                    }
                    (None, true) => {
                        let right = self.ints(Op::Sub, view.left.clone(), step, pos)?;
                        text += &format!("[{} +: {len}]", self.index_text(&right, pos)?);
                    }
                    (None, false) => {
                        text += &format!("[{} +: {len}]", self.index_text(&view.left, pos)?);
                    }
                }
            }
        }
        let reading = write.is_none();
        if place.obj.class == Class::Signal || self.module.follow && write.is_none() {
            match write {
                None => {
                    if let Some(reads) = self.module.reads.last_mut() {
                        reads.insert(leaf.clone(), place.obj.shown.clone());
                    }
                }
                Some(kind) => {
                    let bits = self.reach(place, ty);
                    let by = self.module.by;
                    let drivers = self.module.drivers.entry(leaf.clone()).or_default();
                    let part = match bits {
                        Some(_) => text[leaf.len()..].to_owned(),
                        None => String::new(),
                    };
                    let known = drivers
                        .iter()
                        .any(|d| d.by == by && d.kind == kind && d.bits == bits);
                    if !known {
                        drivers.push(Driver {
                            by,
                            kind: kind.clone(),
                            bits,
                            part,
                            pos,
                        });
                    }
                    if kind == Drives::Process && self.module.shared.contains(&leaf) {
                        let shadow = format!("{leaf}_from_{by}");
                        text = format!("{shadow}{}", &text[leaf.len()..]);
                    }
                }
            }
        }
        if reading && place.dims == 1 && !place.index.is_empty() {
            let first = format!("{leaf}[{}]", self.index_text(&place.index[0], pos)?);
            if let Some(rest) = text.strip_prefix(&first) {
                text = self.passed(&leaf, &place.index[0], text.clone(), rest, pos)?;
            }
        }
        Ok(Code::one(text))
    }

    /// The text of an element that the process may have written just before.
    /// Yosys makes a memory of this, but only registers of a memory that
    /// changes at once.
    fn passed(
        &mut self,
        leaf: &str,
        index: &Ex,
        text: String,
        rest: &str,
        pos: Pos,
    ) -> Result<String> {
        if self.module.slow.contains(leaf) || self.is_packed(leaf) {
            return Ok(text);
        }
        let Some(mut writes) = self.module.writes.take() else {
            return Ok(text);
        };
        let mut out = text;
        let at = self.index_text(index, pos)?;
        for write in writes.iter_mut().filter(|w| w.leaf == leaf) {
            if !self.module.loops.is_empty() {
                self.module.slow.insert(leaf.to_owned());
                self.module.again = true;
                break;
            }
            if write.passed.is_none() {
                let index = self.index_text(&write.index, pos)?;
                let mut names = Vec::new();
                for (name, ty) in [
                    ("written", self.std.boolean.clone()),
                    ("place", write.index.ty.clone()),
                    ("value", write.ty.clone()),
                ] {
                    let name = self.module.name(&format!("{leaf}_{name}"));
                    let obj = self.new_obj(name, ty, Class::Variable, &Id::new(leaf, pos));
                    self.reserve(&obj)?;
                    names.push(obj.name.clone());
                    self.module
                        .blocks
                        .last_mut()
                        .unwrap()
                        .objects
                        .push((obj, None));
                }
                let names: [String; 3] = names.try_into().unwrap();
                let [on, to, value] = &names;
                self.module.out[write.line].text = format!(
                    "{leaf}[{index}] <= {right}; {on} = 1'b1; {to} = {index}; {value} = {right};",
                    right = write.right
                );
                write.passed = Some(names);
            }
            let [on, to, value] = write.passed.as_ref().unwrap();
            out = format!("({on} && {to} == {at} ? {value}{rest} : {out})");
        }
        self.module.writes = Some(writes);
        Ok(out)
    }

    /// Note that a process gave an element of a memory a value.
    fn note_write(&mut self, place: &Ref, ty: &Ty, left: &str, right: String) {
        if self.module.writes.is_none() {
            return;
        }
        let leaf = format!("{}{}", place.obj.name, place.fields);
        if place.dims == 0 || self.module.slow.contains(&leaf) {
            return;
        }
        let mut list = Vec::new();
        let found = leaves(
            &place.obj.ty,
            String::new(),
            Vec::new(),
            Pos::default(),
            &mut list,
        );
        let few = list.iter().any(|own| {
            own.fields == place.fields && own.dims.iter().map(|d| d.len()).product::<usize>() <= FEW
        });
        if found.is_err() || few && place.obj.class != Class::Shared {
            return;
        }
        let whole = place.dims == 1
            && place.index.len() == 1
            && left.ends_with(']')
            && (place.view.is_none() || self.is_all(place, ty));
        if whole && self.module.loops.is_empty() {
            let write = Write {
                line: self.module.out.len(),
                leaf,
                index: place.index[0].clone(),
                ty: ty.clone(),
                right,
                passed: None,
            };
            self.module.writes.as_mut().unwrap().push(write);
        } else {
            let mut writes = self.module.writes.iter().flatten();
            self.module.again |= writes.any(|w| w.leaf == leaf && w.passed.is_some());
            self.module.slow.insert(leaf);
        }
    }

    /// Which bits of its leaf a place has, if its indices are known.
    fn reach(&self, place: &Ref, ty: &Ty) -> Option<(u64, u64)> {
        let mut list = Vec::new();
        leaves(
            &place.obj.ty,
            String::new(),
            Vec::new(),
            Pos::default(),
            &mut list,
        )
        .ok()?;
        let leaf = list.into_iter().find(|leaf| leaf.fields == place.fields)?;
        let mut size = leaf.ty.width()? * leaf.dims.iter().map(|d| d.len() as u64).product::<u64>();
        let mut from = 0;
        let mut index = place.index.iter();
        for bound in leaf.dims.iter().copied().chain(leaf.ty.bound()) {
            let step = size / (bound.len() as u64).max(1);
            let at = match index.next() {
                Some(index) => index.known_int()?,
                None => {
                    if let (Some(view), Some(len)) = (&place.view, ty.len()) {
                        let left = bound.offset(view.left.known_int()?)? as u64;
                        from += left * step;
                        size = step * len as u64;
                    }
                    break;
                }
            };
            from += bound.offset(at)? as u64 * step;
            size = step;
        }
        Some((from, from + size - 1))
    }

    /// Whether `place` is all of what is declared there.
    fn is_all(&self, place: &Ref, ty: &Ty) -> bool {
        let Some(view) = &place.view else { return true };
        if ty.is_text() && ty.bound().is_none() {
            return true;
        }
        let Some(declared) =
            Self::own(&place.obj.ty, &place.fields, place.dims).and_then(Ty::bound)
        else {
            return false;
        };
        view.left.known_int() == Some(declared.left)
            && view.down == declared.down
            && ty.len() == Some(declared.len())
    }

    /// The index of a text's first character.
    fn first(&self, place: &Ref) -> Ex {
        let bound = Self::own(&place.obj.ty, &place.fields, place.dims).and_then(Ty::bound);
        self.known_int(bound.map_or(1, |bound| bound.left))
    }

    /// The array's own type, below the elements chosen so far.
    fn own<'t>(ty: &'t Ty, fields: &str, dims: usize) -> Option<&'t Ty> {
        match ty {
            Ty::Record(record) => record.fields.iter().find_map(|(id, ty)| {
                let rest = fields.strip_prefix(&format!("_{}", id.text))?;
                (rest.is_empty() || rest.starts_with('_'))
                    .then(|| Self::own(ty, rest, dims))
                    .flatten()
            }),
            Ty::Array(a) if dims > 0 => Self::own(&a.elem, fields, dims - 1),
            Ty::Array(a) if !fields.is_empty() => Self::own(&a.elem, fields, 0),
            ty => fields.is_empty().then_some(ty),
        }
    }

    /// Give `target` a value. `how` is `=`, `<=` or `assign`.
    pub fn assign(&mut self, target: &Ex, value: &Ex, how: &str, pos: Pos) -> Result<()> {
        self.assign_after(target, value, how, "", pos)
    }

    pub fn assign_after(
        &mut self,
        target: &Ex,
        value: &Ex,
        how: &str,
        delay: &str,
        pos: Pos,
    ) -> Result<()> {
        if target.ty.width() == Some(0) {
            return Ok(());
        }
        // One field after the other, unless the value reads what changes first.
        let parts = matches!(target.ty, Ty::Record(_))
            && (how != "=" || value.value().is_some())
            && !matches!(value.v, V::Code(_));
        if parts {
            let Ty::Record(record) = target.ty.clone() else {
                unreachable!()
            };
            for (id, _) in &record.fields {
                let to = self.field(target, &id.low, pos)?;
                let from = self.field(value, &id.low, pos)?;
                self.assign_after(&to, &from, how, delay, pos)?;
            }
            return Ok(());
        }
        if let V::Ref(place) = &target.v
            && place.obj.class == Class::Constant
        {
            return fail(pos, format!("`{}` can't change here", place.obj.shown));
        }
        if let V::Ref(place) = &target.v
            && let Some(view) = &place.view
            && target.ty.is_text()
            && !self.is_all(place, &target.ty)
        {
            let first = self.first(place);
            let from = self.ints(Op::Sub, view.left.clone(), first, pos)?;
            let from = self.index_text(&from, pos)?;
            let mut whole = (**place).clone();
            whole.view = None;
            let all = self.place(&whole, &self.std.string.clone(), pos, Some(Drives::Process))?;
            let value = self.code(value, pos)?;
            self.module.helpers.insert(crate::stmt::PUT);
            self.module.emit(
                pos,
                format!(
                    "{0} {how} weirdo_put({0}, {from}, {1});",
                    all.text, value.text
                ),
            );
            return Ok(());
        }
        let kind = match how {
            "assign" => Drives::Wire,
            _ => Drives::Process,
        };
        let right = match (&target.ty, &value.ty) {
            // A smaller target cuts the number by itself.
            (Ty::Int(_, lo, hi), Ty::Int(..)) => {
                let bits = int_bits(*lo, *hi).0;
                self.widen(value, bits, pos)?
            }
            _ => self.code(value, pos)?,
        };
        let left = self.written(target, &kind, pos)?;
        if let V::Ref(place) = &target.v
            && how == "="
            && place.obj.class == Class::Variable
            && place.index.is_empty()
            && place.fields.is_empty()
            && matches!(target.ty, Ty::Int(..) | Ty::Enum(..))
            && let Some(value) = value.value()
        {
            self.module.known.insert(place.obj.id, value);
        }
        if how != "assign" {
            if how == "="
                && let V::Ref(place) = &target.v
            {
                self.note_write(place, &target.ty, &left.text, right.text.clone());
            }
            self.module
                .emit(pos, format!("{} {how} {delay}{};", left.text, right.text));
        } else {
            self.module
                .emit(pos, format!("assign {} = {};", left.text, right.text));
        }
        Ok(())
    }

    /// The names of the signals that `value` is made of.
    pub fn signal_names(&mut self, value: &Ex, pos: Pos) -> Result<Vec<String>> {
        self.module.reads.push(BTreeMap::new());
        let out = self.code(value, pos);
        let reads = self.module.reads.pop().unwrap();
        out?;
        Ok(reads.into_keys().collect())
    }

    // Entities

    /// Translate an entity by itself.
    pub fn root(&mut self, entity: &Rc<ast::Entity>, root: &Root) -> Result<String> {
        let pos = entity.id.pos;
        if let Some(like) = &root.like {
            let (generics, ports) = (like.generics.clone(), like.ports.clone());
            return Ok(self
                .entity(entity, like.which.as_ref(), generics, ports, pos)?
                .0);
        }
        let generics = &root.generics;
        for name in generics.keys() {
            let mut own = entity.generics.iter();
            if !own.any(|generic| generic.id.low.eq_ignore_ascii_case(name)) {
                let entity = &entity.id.text;
                return fail(pos, format!("`{entity}` has no generic `{name}`"));
            }
        }
        let mut values = Vec::new();
        for generic in &entity.generics {
            let mut given = generics.iter();
            let given = given.find(|(name, _)| generic.id.low.eq_ignore_ascii_case(name));
            values.push(match given {
                Some((_, &value)) => {
                    let ty = self.subtype(&generic.ty);
                    Some(match ty.is_ok_and(|ty| ty.is_bool()) {
                        true => {
                            Ex::known(self.std.boolean.clone(), Value::Enum((value != 0).into()))
                        }
                        false => self.known_int(value),
                    })
                }
                None => None,
            });
        }
        let ports = vec![None; entity.ports.len()];
        Ok(self.entity(entity, None, values, ports, pos)?.0)
    }

    /// Translate an entity with these generics, and for ports with these
    /// types. Returns the module's name and the types of its ports.
    fn entity(
        &mut self,
        entity: &Rc<ast::Entity>,
        which: Option<&Id>,
        generics: Vec<Option<Ex>>,
        hints: Vec<Option<Ty>>,
        pos: Pos,
    ) -> Result<(String, Vec<Ty>)> {
        let Some((_, body)) = library::entity(self, &entity.id.low, which)? else {
            unreachable!()
        };
        if self.depth > 100 {
            return fail(pos, format!("`{}` contains itself", entity.id.text));
        }
        let root = Root {
            entity: entity.id.text.to_string(),
            like: Some(Rc::new(Like {
                which: which.cloned(),
                generics: generics.clone(),
                ports: hints.clone(),
            })),
            ..Root::default()
        };
        let saved = std::mem::take(&mut self.module);
        let scope = Names::inside(&self.root);
        let started = self.inside(scope.clone(), |e| {
            e.context(&entity.context)?;
            let mut key = format!("{} {}", entity.id.low, body.id.low);
            let mut suffix = String::new();
            let mut plain = true;
            for (generic, value) in entity.generics.iter().zip(&generics) {
                let ty = e.subtype(&generic.ty)?;
                let own = match &generic.init {
                    Some(init) => Some(e.value(init, &ty)?),
                    None => None,
                };
                let value = match value {
                    Some(value) => e.fit(value.clone(), &ty, pos)?,
                    None => match own.clone() {
                        Some(own) => own,
                        None => {
                            return fail(
                                pos,
                                format!(
                                    "`{}` needs a value for the generic `{}`",
                                    entity.id.text, generic.id.text
                                ),
                            );
                        }
                    },
                };
                let Some(known) = value.value() else {
                    return Err(Problem::unknown(
                        pos,
                        format!("the generic `{}` must be known", generic.id.text),
                    ));
                };
                key += &format!(" {known:?}");
                if own.as_ref().and_then(Ex::value) != Some(known.clone()) {
                    plain &= own.is_none();
                    suffix += &format!("_{}", generic.id.text);
                    match known {
                        Value::Int(n) if n >= 0 => suffix += &n.to_string(),
                        Value::Enum(n) if value.ty.is_bool() => suffix += &n.to_string(),
                        _ => (),
                    }
                }
                e.scope.set(&generic.id.low, Binding::Value(value));
            }
            let mut ports = Vec::new();
            for (port, hint) in entity.ports.iter().zip(&hints) {
                let mut ty = e.subtype(&port.ty)?;
                if ty.width().is_none() && ty.array().is_some() {
                    if let Some(hint) = hint {
                        ty = hint.clone();
                    } else if let Some(init) = &port.init {
                        ty = e.value(init, &ty)?.ty;
                    }
                    key += &format!(" {:?}", ty.name());
                    key += &ty.width().unwrap_or(0).to_string();
                }
                ports.push(ty);
            }
            Ok((key, suffix, plain, ports))
        });
        let (key, suffix, plain, ports) = match started {
            Ok(started) => started,
            Err(problem) => {
                self.module = saved;
                return Err(problem);
            }
        };
        if let Some(name) = self.names.get(&key) {
            self.module = saved;
            return Ok((name.clone(), ports));
        }
        let base = crate::code::plain(&entity.id.text);
        let taken = |name: &str, e: &Self| e.names.values().any(|n| n == name);
        let mut name = base.clone();
        if !plain || taken(&name, self) {
            name = format!("{base}{suffix}");
            let mut n = 1;
            while taken(&name, self) || name == base {
                n += 1;
                name = format!("{base}{suffix}_{n}");
            }
        }
        self.names.insert(key.clone(), name.clone());
        self.depth += 1;
        let mut packed = HashSet::new();
        let mut shared = HashSet::new();
        let mut flat = HashSet::new();
        let mut slow = HashSet::new();
        let mut result = Ok(());
        for _ in 0..12 {
            self.module = Module {
                name: name.clone(),
                entity: entity.id.text.to_string(),
                root: root.clone(),
                blocks: vec![Block::default()],
                packed: std::mem::take(&mut packed),
                shared: std::mem::take(&mut shared),
                flat: std::mem::take(&mut flat),
                slow: std::mem::take(&mut slow),
                ..Module::default()
            };
            let inner = Names::inside(&scope);
            result = self.inside(inner, |e| e.architecture(entity, &body, &ports));
            if result.is_err() || !self.module.again {
                break;
            }
            packed = std::mem::take(&mut self.module.packed);
            shared = std::mem::take(&mut self.module.shared);
            flat = std::mem::take(&mut self.module.flat);
            slow = std::mem::take(&mut self.module.slow);
        }
        self.depth -= 1;
        self.module = saved;
        if let Err(problem) = result {
            self.names.remove(&key);
            return Err(problem);
        }
        Ok((name, ports))
    }

    fn architecture(
        &mut self,
        entity: &Rc<ast::Entity>,
        body: &Rc<ast::Architecture>,
        types: &[Ty],
    ) -> Result<()> {
        let mut ports = Vec::new();
        for (port, ty) in entity.ports.iter().zip(types) {
            let init = match &port.init {
                Some(init) if port.mode != Mode::In => Some(self.value(init, ty)?),
                _ => None,
            };
            let name = self.module.name(&port.id.text);
            let obj = self.new_obj(name, ty.clone(), Class::Signal, &port.id);
            self.reserve(&obj)?;
            let mut list = Vec::new();
            leaves(ty, String::new(), Vec::new(), port.id.pos, &mut list)?;
            for leaf in list {
                let shown = format!("{}{}", obj.name, leaf.fields);
                self.module.packed.insert(shown.clone());
                if port.mode == Mode::Inout {
                    // The other side of the port drives it too.
                    self.module.drivers.entry(shown).or_default().push(Driver {
                        by: 0,
                        kind: Drives::Module,
                        bits: None,
                        part: String::new(),
                        pos: port.id.pos,
                    });
                }
            }
            let value = self.whole(&obj);
            self.scope.set(&port.id.low, Binding::Value(value));
            ports.push((port, obj, init));
        }
        for decl in &entity.block.decls {
            self.declare(decl)?;
        }
        let inner = Names::inside(&self.scope.clone());
        inner
            .imports
            .borrow_mut()
            .extend(self.scope.imports.borrow().iter().cloned());
        self.inside(inner, |e| {
            e.context(&body.context)?;
            for decl in &body.block.decls {
                e.declare(decl)?;
            }
            e.parts(&entity.block.parts)?;
            e.parts(&body.block.parts)
        })?;
        let block = self.module.blocks.pop().unwrap();
        let mut lines = Vec::new();
        self.header(&ports, entity, &mut lines)?;
        self.module.depth = 1;
        let parts = std::mem::take(&mut self.module.out);
        let mut inside = self.declarations(block)?;
        inside.extend(parts);
        for line in &mut inside {
            line.depth += 1;
        }
        lines.extend(inside);
        lines.push(Line {
            depth: 0,
            text: "endmodule".into(),
            pos: body.end,
        });
        if self.module.again {
            return Ok(());
        }
        let mut text = String::new();
        let mut places = Vec::new();
        let mut last = entity.id.pos;
        for line in lines {
            // What the libraries declare has no place of its own.
            let pos = if line.pos.line == 0 { last } else { line.pos };
            last = pos;
            for part in line.text.split('\n') {
                text += &"  ".repeat(line.depth);
                text += part;
                text.push('\n');
                places.push((pos.file.to_string(), pos.line as usize));
            }
        }
        self.done.push(Translated {
            module: self.module.name.clone(),
            entity: entity.id.text.to_string(),
            ports: ports.iter().map(|(_, obj, _)| obj.name.clone()).collect(),
            root: self.module.root.clone(),
            path: body.id.pos.file.to_string(),
            text,
            lines: places,
        });
        Ok(())
    }

    fn header(
        &mut self,
        ports: &[(&ast::Object, Rc<Obj>, Option<Ex>)],
        entity: &ast::Entity,
        out: &mut Vec<Line>,
    ) -> Result<()> {
        let mut list = Vec::new();
        for (port, obj, init) in ports {
            let mut leaf_list = Vec::new();
            leaves(
                &obj.ty,
                String::new(),
                Vec::new(),
                port.id.pos,
                &mut leaf_list,
            )?;
            for leaf in leaf_list {
                let name = format!("{}{}", obj.name, leaf.fields);
                let range = declared_range(&leaf.ty, port.id.pos)?;
                let wire = self.wire(&name, port.mode)?;
                let direction = match port.mode {
                    Mode::In => "input",
                    Mode::Out => "output",
                    Mode::Inout => "inout",
                };
                let range = self.ranged(&name, &range, &leaf);
                let mut text = match wire {
                    true => format!("{direction} {}{name}", range.replace("logic ", "wire ")),
                    false => format!("{direction} {range}{name}"),
                };
                if !wire && let Some(value) = self.start(obj, init.as_ref(), &leaf)? {
                    text += &format!(" = {value}");
                }
                list.push((
                    text,
                    port.id.pos,
                    name,
                    range,
                    leaf,
                    obj.clone(),
                    init.clone(),
                ));
            }
        }
        let mut head = format!("module {}", self.module.name);
        if self.hardware && self.module.name != self.module.entity {
            // For what the tools say about it.
            head = format!("(* entity = \"{}\" *) {head}", self.module.entity);
        }
        if list.is_empty() {
            out.push(Line {
                depth: 0,
                text: format!("{head};"),
                pos: entity.id.pos,
            });
        } else {
            out.push(Line {
                depth: 0,
                text: format!("{head} ("),
                pos: entity.id.pos,
            });
            let last = list.len() - 1;
            for (n, (text, pos, ..)) in list.iter().enumerate() {
                out.push(Line {
                    depth: 1,
                    text: format!("{text}{}", if n == last { "" } else { "," }),
                    pos: *pos,
                });
            }
            out.push(Line {
                depth: 0,
                text: ");".into(),
                pos: entity.ports.last().map_or(entity.id.pos, |p| p.id.pos),
            });
        }
        if !self.hardware {
            out.push(Line {
                depth: 1,
                text: "timeunit 1ns; timeprecision 1ps;".into(),
                pos: entity.id.pos,
            });
        }
        for (_, pos, name, range, leaf, obj, init) in &list {
            for line in self.shadows(name, range, leaf, obj, init.as_ref(), *pos)? {
                out.push(Line { depth: 1, ..line });
            }
        }
        Ok(())
    }

    /// Whether Verilog declares a signal as a `wire`. Asks for another try if
    /// its drivers don't go together.
    fn wire(&mut self, leaf: &str, mode: Mode) -> Result<bool> {
        let drivers = self.module.drivers.get(leaf).cloned().unwrap_or_default();
        let processes: BTreeSet<usize> = drivers
            .iter()
            .filter(|d| d.kind == Drives::Process)
            .map(|d| d.by)
            .collect();
        let others = drivers.iter().any(|d| d.kind != Drives::Process);
        if self.hardware {
            // Two parts can't drive the same bits, unless one lets go of them.
            for (n, a) in drivers.iter().enumerate() {
                for b in &drivers[n + 1..] {
                    if a.by == b.by || a.kind == Drives::Module || b.kind == Drives::Module {
                        continue;
                    }
                    let processes = a.kind == Drives::Process && b.kind == Drives::Process;
                    let same = match (a.bits, b.bits) {
                        (Some(a), Some(b)) => a.0 <= b.1 && b.0 <= a.1,
                        _ => processes,
                    };
                    let float = [a, b].iter().any(|d| self.module.floats.contains(&d.by));
                    if same && (processes || !float) {
                        let what = if processes { "processes" } else { "places" };
                        return fail(
                            b.pos,
                            format!(
                                "`{leaf}` gets values from two {what}, here and in line {}",
                                a.pos.line
                            ),
                        );
                    }
                }
            }
        }
        let mixed = !processes.is_empty() && others || !self.hardware && processes.len() > 1;
        if mixed && !self.module.shared.contains(leaf) {
            self.module.shared.insert(leaf.to_owned());
            self.module.again = true;
        }
        if let (Mode::In, Some(driver)) = (mode, drivers.first()) {
            let text = format!("`{leaf}` is an input, which can't get a value here");
            return fail(driver.pos, text);
        }
        if mode == Mode::In || mode == Mode::Inout {
            return Ok(true);
        }
        Ok(processes.is_empty() && others || mixed || self.module.shared.contains(leaf))
    }

    /// What the processes that share a signal write to.
    fn shadows(
        &mut self,
        name: &str,
        range: &str,
        leaf: &Leaf,
        obj: &Rc<Obj>,
        init: Option<&Ex>,
        pos: Pos,
    ) -> Result<Vec<Line>> {
        let mut out = Vec::new();
        let drivers = self.module.drivers.get(name).cloned().unwrap_or_default();
        if !self.module.shared.contains(name) {
            return Ok(out);
        }
        let mut done = BTreeSet::new();
        for driver in drivers.iter().filter(|d| d.kind == Drives::Process) {
            if !done.insert(driver.by) {
                continue;
            }
            // It starts with the signal's first value where it drives it, and
            // leaves the other bits alone.
            let bits = (leaf.ty.width().unwrap_or(1)
                * leaf.dims.iter().map(|d| d.len() as u64).product::<u64>())
                as usize;
            let mut start = if self.hardware { "x" } else { "z" }.repeat(bits);
            let value = match init {
                Some(init) => init.value(),
                None => obj.ty.start(),
            };
            if let Some(value) = value {
                let mut list = Vec::new();
                leaf_values(&obj.ty, &value, &leaf.fields, &mut list);
                let mut text = String::new();
                for value in &list {
                    value.bits(&leaf.ty, &mut text);
                }
                let mut chars: Vec<char> = start.chars().collect();
                for own in drivers.iter().filter(|d| d.by == driver.by) {
                    for (n, c) in text.chars().enumerate() {
                        let inside = own
                            .bits
                            .is_none_or(|(from, to)| (from..=to).contains(&(n as u64)));
                        if inside && n < chars.len() {
                            chars[n] = c;
                        }
                    }
                }
                start = chars.into_iter().collect();
            }
            let shadow = format!("{name}_from_{}", driver.by);
            let mine = || {
                drivers
                    .iter()
                    .filter(|d| d.by == driver.by && d.kind == Drives::Process)
            };
            let mut texts = vec![match start.bytes().all(|b| matches!(b, b'x' | b'z')) {
                true if self.hardware => format!("{range}{shadow};"),
                _ => format!("{range}{shadow} = {};", verilog(&start)),
            }];
            if mine().any(|d| d.bits.is_none()) {
                texts.push(format!("assign {name} = {shadow};"));
            } else {
                for own in mine() {
                    let (from, to) = own.bits.unwrap();
                    let inside = mine().any(|d| {
                        d.bits
                            .is_some_and(|b| b != (from, to) && b.0 <= from && to <= b.1)
                    });
                    if !inside {
                        texts.push(format!("assign {name}{0} = {shadow}{0};", own.part));
                    }
                }
            }
            for text in texts {
                out.push(Line {
                    depth: 0,
                    text,
                    pos,
                });
            }
        }
        Ok(out)
    }

    /// The parts of a vector that nothing drives, with their first values.
    fn gaps(
        &self,
        name: &str,
        obj: &Rc<Obj>,
        init: Option<&Ex>,
        leaf: &Leaf,
    ) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let (Some(drivers), Some(bound)) = (self.module.drivers.get(name), leaf.ty.bound()) else {
            return out;
        };
        let value = match init {
            Some(init) => init.value(),
            None => obj.ty.start(),
        };
        let Some(value) = value.filter(|_| leaf.dims.is_empty() && leaf.ty.is_bits()) else {
            return out;
        };
        let mut list = Vec::new();
        leaf_values(&obj.ty, &value, &leaf.fields, &mut list);
        let mut text = String::new();
        for value in &list {
            value.bits(&leaf.ty, &mut text);
        }
        let driven = |n: usize| {
            drivers
                .iter()
                .any(|d| d.bits.is_none_or(|(a, b)| (a..=b).contains(&(n as u64))))
        };
        let mut n = 0;
        while n < text.len() {
            let start = n;
            while n < text.len() && !driven(n) {
                n += 1;
            }
            let part = &text[start..n];
            if part.bytes().any(|b| matches!(b, b'0' | b'1')) {
                let (left, right) = (bound.index(start), bound.index(n - 1));
                out.push((format!("[{left}:{right}]"), verilog(part)));
            }
            n = n.max(start + 1);
        }
        out
    }

    /// What a leaf starts with, if that isn't unknown.
    fn start(&mut self, obj: &Rc<Obj>, init: Option<&Ex>, leaf: &Leaf) -> Result<Option<String>> {
        let value = match init {
            Some(init) => init.value(),
            None => obj.ty.start(),
        };
        let Some(value) = value else { return Ok(None) };
        let mut list = Vec::new();
        leaf_values(&obj.ty, &value, &leaf.fields, &mut list);
        if leaf.dims.is_empty()
            && let Some(value) = list.first()
        {
            match (&leaf.ty, value) {
                (Ty::Real | Ty::Time | Ty::Line, _) | (_, Value::Text(_)) => {
                    return Ok(Some(self.literal(&leaf.ty, value, obj.pos)?.text));
                }
                (Ty::Enum(def, ..), Value::Enum(_)) if def.kind == EnumKind::Own => {
                    return Ok(Some(self.literal(&leaf.ty, value, obj.pos)?.text));
                }
                (Ty::Int(..), Value::Int(_)) => {
                    return Ok(Some(self.literal(&leaf.ty, value, obj.pos)?.text));
                }
                _ => (),
            }
        }
        let mut bits = String::new();
        for value in &list {
            value.bits(&leaf.ty, &mut bits);
        }
        if bits.is_empty() || bits.bytes().all(|b| b == b'x') {
            return Ok(None);
        }
        Ok(Some(verilog(&bits)))
    }

    /// The declarations of a block, with everything that it turned out to need.
    fn declarations(&mut self, block: Block) -> Result<Vec<Line>> {
        let mut out = block.declared;
        let mut more = Vec::new();
        for (obj, init) in &block.objects {
            let mut list = Vec::new();
            leaves(&obj.ty, String::new(), Vec::new(), obj.pos, &mut list)?;
            for leaf in list {
                let name = format!("{}{}", obj.name, leaf.fields);
                let range = declared_range(&leaf.ty, obj.pos)?;
                let mut wire = match obj.class {
                    Class::Signal => self.wire(&name, Mode::Out)?,
                    _ => false,
                };
                let count: usize = leaf.dims.iter().map(|d| d.len()).product();
                let memory = !leaf.dims.is_empty()
                    && !self.is_packed(&name)
                    && !self.module.flat.contains(&name)
                    && (count > FEW
                        || self.hardware && obj.class == Class::Shared
                        || leaf.ty.width().is_none()
                        || leaf.ty.is_text())
                    && !wire;
                let mut attributes = String::new();
                if let Some(list) = self.module.attributes.get(&obj.name) {
                    let list: Vec<String> =
                        list.iter().map(|(n, v)| format!("{n} = {v}")).collect();
                    attributes = format!("(* {} *) ", list.join(", "));
                }
                let mut line = |text: String| Line {
                    depth: 0,
                    text: format!("{}{text}", std::mem::take(&mut attributes)),
                    pos: obj.pos,
                };
                if memory {
                    let dims: String = leaf
                        .dims
                        .iter()
                        .map(|d| format!(" [{}:{}]", d.left.min(d.right), d.left.max(d.right)))
                        .collect();
                    out.push(line(format!("{range}{name}{dims};")));
                    self.fill(obj, init.as_ref(), &leaf, &name, &mut more)?;
                    continue;
                }
                let start = self.start(obj, init.as_ref(), &leaf)?;
                let range = self.ranged(&name, &range, &leaf);
                if obj.class == Class::Signal
                    && let Some(start) = &start
                {
                    // What nothing drives keeps its first value.
                    let gaps = self.gaps(&name, obj, init.as_ref(), &leaf);
                    if !gaps.is_empty()
                        && !wire
                        && self.hardware
                        && self.module.shared.insert(name.clone())
                    {
                        self.module.again = true;
                    }
                    for (part, value) in gaps.into_iter().filter(|_| wire) {
                        more.push(Line {
                            depth: 0,
                            text: format!("assign {name}{part} = {value};"),
                            pos: obj.pos,
                        });
                    }
                    let alone = !self.module.drivers.contains_key(&name);
                    if alone && self.hardware {
                        let range = range.replace("logic ", "wire ");
                        out.push(line(format!("{range}{name} = {start};")));
                        continue;
                    }
                }
                if obj.class == Class::Constant {
                    wire = true;
                }
                out.push(line(match (wire, start) {
                    (true, Some(start)) if obj.class == Class::Constant => {
                        format!("{}{name} = {start};", range.replace("logic ", "wire "))
                    }
                    (true, _) => format!("{}{name};", range.replace("logic ", "wire ")),
                    (false, Some(start)) => format!("{range}{name} = {start};"),
                    (false, None) => format!("{range}{name};"),
                }));
                if obj.class == Class::Signal {
                    more.extend(self.shadows(&name, &range, &leaf, obj, init.as_ref(), obj.pos)?);
                }
            }
        }
        // Another block can have signals with the same names.
        for (obj, _) in &block.objects {
            let mut list = Vec::new();
            leaves(&obj.ty, String::new(), Vec::new(), obj.pos, &mut list)?;
            for leaf in list {
                let name = format!("{}{}", obj.name, leaf.fields);
                self.module.drivers.remove(&name);
            }
        }
        for helper in std::mem::take(&mut self.module.helpers) {
            for text in helper.lines() {
                out.push(Line {
                    depth: 0,
                    text: text.into(),
                    pos: Pos::default(),
                });
            }
        }
        out.extend(more);
        out.extend(block.functions);
        // Names come before what uses them.
        out.sort_by_key(|line| !line.text.starts_with("localparam "));
        Ok(out)
    }

    /// The first values of a memory.
    fn fill(
        &mut self,
        obj: &Rc<Obj>,
        init: Option<&Ex>,
        leaf: &Leaf,
        name: &str,
        out: &mut Vec<Line>,
    ) -> Result<()> {
        let value = match init {
            Some(init) => init.value(),
            None => obj.ty.start(),
        };
        let Some(value) = value else { return Ok(()) };
        let mut list = Vec::new();
        leaf_values(&obj.ty, &value, &leaf.fields, &mut list);
        let mut texts = Vec::new();
        for value in &list {
            let mut bits = String::new();
            value.bits(&leaf.ty, &mut bits);
            texts.push(match leaf.ty.width().filter(|_| !leaf.ty.is_text()) {
                Some(_) if bits.bytes().all(|b| b == b'x') => String::new(),
                Some(_) => verilog(&bits),
                None => self.literal(&leaf.ty, value, obj.pos)?.text,
            });
        }
        if texts.iter().all(String::is_empty) {
            return Ok(());
        }
        let mut push = |depth: usize, text: String| {
            out.push(Line {
                depth,
                text,
                pos: obj.pos,
            });
        };
        push(0, "initial begin".into());
        if let [dim] = &leaf.dims[..]
            && texts.iter().all(|text| *text == texts[0])
        {
            let (lo, hi) = (dim.left.min(dim.right), dim.left.max(dim.right));
            push(
                1,
                format!(
                    "for (int i = {lo}; i <= {hi}; i = i + 1) {name}[i] = {};",
                    texts[0]
                ),
            );
        } else {
            for (n, text) in texts.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
                let mut rest = n;
                let mut index = String::new();
                for dim in leaf.dims.iter().rev() {
                    index = format!("[{}]{index}", dim.index(rest % dim.len()));
                    rest /= dim.len();
                }
                push(1, format!("{name}{index} = {text};"));
            }
        }
        push(0, "end".into());
        Ok(())
    }

    // Parts that work side by side

    fn parts(&mut self, list: &[Concurrent]) -> Result<()> {
        for part in list {
            self.module.place = Place::Parts;
            let by = self.module.next();
            self.module.by = by;
            let from = self.module.out.len();
            self.concurrent(part)?;
            if self.module.out[from..]
                .iter()
                .any(|line| lets_go(&line.text))
            {
                self.module.floats.insert(by);
            }
        }
        Ok(())
    }

    fn concurrent(&mut self, part: &Concurrent) -> Result<()> {
        let pos = part.pos;
        match &part.part {
            Part::Process { to, decls, body } => {
                self.module.place = Place::Process;
                self.module.edges.clear();
                let scope = Names::inside(&self.scope.clone());
                let out = self.inside(scope, |e| {
                    for decl in decls {
                        e.declare(decl)?;
                    }
                    e.process(to, body, part.label.as_ref(), pos)
                });
                self.module.place = Place::Parts;
                out
            }
            Part::Always(stmt) => self.always(stmt),
            Part::Instance {
                unit,
                generics,
                ports,
            } => self.instance(unit, generics, ports, part.label.as_ref(), pos),
            Part::Block(block) => self.block(block, part.label.as_ref(), "block", None, pos),
            Part::For(id, range, block) => {
                let (bound, ty) = self.fixed(range)?;
                for n in 0..bound.len() {
                    let index = bound.index(n);
                    let value = match &ty {
                        Ty::Enum(..) => Ex::known(ty.clone(), Value::Enum(index as u32)),
                        _ => self.known_int(index),
                    };
                    let name = match index < 0 {
                        true => format!("m{}", -index),
                        false => index.to_string(),
                    };
                    self.block(block, part.label.as_ref(), &name, Some((id, value)), pos)?;
                }
                Ok(())
            }
            Part::If(arms) => {
                for (condition, block) in arms {
                    let taken = match condition {
                        Some(condition) => {
                            let value = self.condition(condition)?;
                            match value.value() {
                                Some(value) => value.is_true(),
                                None => {
                                    return fail(
                                        condition.pos,
                                        "`generate` needs a condition that is known when the circuit is built",
                                    );
                                }
                            }
                        }
                        None => true,
                    };
                    if taken {
                        return self.block(block, part.label.as_ref(), "", None, pos);
                    }
                }
                Ok(())
            }
            Part::Case(on, arms) => {
                let value = self.expr(on, None)?;
                let Some(known) = value.value() else {
                    return fail(on.pos, "`generate` needs a value that is known");
                };
                for (choices, block) in arms {
                    if self.chosen(&value.ty, &known, choices)? {
                        return self.block(block, part.label.as_ref(), "", None, pos);
                    }
                }
                Ok(())
            }
        }
    }

    /// Whether one of the `choices` is `value`.
    pub fn chosen(&mut self, ty: &Ty, value: &Value, choices: &[Expr]) -> Result<bool> {
        for choice in choices {
            if matches!(choice.kind, Kind::Others) {
                return Ok(true);
            }
            if self.is_range(choice) {
                let (bound, _) = self.fixed(choice)?;
                if bound.offset(value.int()).is_some() {
                    return Ok(true);
                }
                continue;
            }
            if self.constant(choice, Some(ty))? == *value {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The inside of a `generate` or `block`, with names of its own.
    fn block(
        &mut self,
        block: &Body,
        label: Option<&Id>,
        name: &str,
        index: Option<(&Id, Ex)>,
        pos: Pos,
    ) -> Result<()> {
        let label = label.map_or("generated".to_owned(), |id| id.text.to_string());
        let shown = match name {
            "" | "block" => label,
            name => format!("{label}_{name}"),
        };
        let shown = self.module.name(&shown);
        let scope = Names::inside(&self.scope.clone());
        if let Some((id, value)) = index {
            scope.set(&id.low, Binding::Value(value));
        }
        let id = self.module.next();
        self.module.blocks.push(Block {
            id,
            ..Block::default()
        });
        let before = std::mem::take(&mut self.module.out);
        let depth = std::mem::replace(&mut self.module.depth, 0);
        let result = self.inside(scope, |e| {
            for decl in &block.decls {
                e.declare(decl)?;
            }
            e.parts(&block.parts)
        });
        let own = self.module.blocks.pop().unwrap();
        let parts = std::mem::replace(&mut self.module.out, before);
        self.module.depth = depth;
        result?;
        let mut inside = self.declarations(own)?;
        inside.extend(parts);
        if self.hardware {
            // Yosys only takes `logic [3:0][7:0]` outside such a block.
            let mut lifted = Vec::new();
            inside.retain(|line| match nested(&line.text) {
                Some(name) => {
                    lifted.push((name.to_owned(), line.clone()));
                    false
                }
                None => true,
            });
            for (name, mut line) in lifted {
                let new = format!("\\{shown}.{} ", name.trim_start_matches('\\').trim_end());
                line.text = rename(&line.text, &name, &new);
                for other in &mut inside {
                    other.text = rename(&other.text, &name, &new);
                }
                self.module.blocks.last_mut().unwrap().declared.push(line);
            }
        }
        self.module.open(pos, format!("if (1) begin : {shown}"));
        for line in inside {
            let depth = self.module.depth;
            self.module.out.push(Line {
                depth: line.depth + depth,
                ..line
            });
        }
        self.module.close(pos, "end");
        Ok(())
    }

    /// An assignment, assertion or call outside a process.
    fn always(&mut self, stmt: &Stmt) -> Result<()> {
        let pos = stmt.pos;
        match &stmt.kind {
            Do::Signal(target, source) => {
                let delayed = match source {
                    Source::When(list) => list
                        .iter()
                        .any(|(waves, _)| waves.len() != 1 || waves[0].after.is_some()),
                    Source::Select { arms, .. } => arms
                        .iter()
                        .any(|(waves, _)| waves.len() != 1 || waves[0].after.is_some()),
                };
                let open = matches!(source, Source::When(list) if list.last().is_some_and(|l| l.1.is_some()));
                let ignored = self.hardware && !open && !delayed_empty(source);
                if (delayed && !ignored) || open {
                    return self.process(&Sensitivity::All, std::slice::from_ref(stmt), None, pos);
                }
                if let Kind::Aggregate(_) = &target.kind {
                    let targets = self.targets(target)?;
                    let ty = self.joined_type(&targets, target.pos)?;
                    let value = self.source(source, &ty, pos)?;
                    let right = self.code(&value, pos)?;
                    let mut left = Vec::new();
                    for target in &targets {
                        left.push(self.written(target, &Drives::Wire, pos)?.text);
                    }
                    self.module.emit(
                        pos,
                        format!("assign {{{}}} = {};", left.join(", "), right.text),
                    );
                    return Ok(());
                }
                let target = self.target(target, true)?;
                let value = self.source(source, &target.ty, pos)?;
                self.assign(&target, &value, "assign", pos)
            }
            Do::Call(_) => {
                self.module.place = Place::Process;
                self.module.edges.clear();
                let out = self.process(&Sensitivity::All, std::slice::from_ref(stmt), None, pos);
                self.module.place = Place::Parts;
                out
            }
            Do::Assert {
                condition: Some(condition),
                ..
            } => {
                let value = self.condition(condition)?;
                if value.value().is_some_and(|v| v.is_true()) {
                    return Ok(());
                }
                self.module.place = Place::Process;
                let out = self.process(&Sensitivity::All, std::slice::from_ref(stmt), None, pos);
                self.module.place = Place::Parts;
                out
            }
            _ => fail(pos, "this belongs in a process"),
        }
    }

    // Instances

    fn instance(
        &mut self,
        unit: &Unit,
        generics: &[Assoc],
        ports: &[Assoc],
        label: Option<&Id>,
        pos: Pos,
    ) -> Result<()> {
        let (Unit::Component(name) | Unit::Entity(name)) = unit;
        let mut which = None;
        let id = match &name.kind {
            Kind::Name(id) | Kind::Select(_, id) => id.clone(),
            // `entity work.fifo(rtl)`
            Kind::Call(inner, args) => match (&inner.kind, &args[..]) {
                (Kind::Name(id) | Kind::Select(_, id), [arg]) => {
                    if let Kind::Name(id) = &arg.value.kind {
                        which = Some(id.clone());
                    }
                    id.clone()
                }
                _ => return fail(name.pos, "expected an entity"),
            },
            _ => return fail(name.pos, "expected an entity"),
        };
        let component = lookup(&self.scope, &id.low)
            .into_iter()
            .find_map(|b| match b {
                Binding::Component(component, scope) => Some((component, scope)),
                _ => None,
            });
        let component = match (unit, component) {
            (Unit::Component(_), None) => match &name.kind {
                Kind::Select(prefix, _) => match self.prefix(prefix)? {
                    Some(scope) => scope.here(&id.low).into_iter().find_map(|b| match b {
                        Binding::Component(component, scope) => Some((component, scope)),
                        _ => None,
                    }),
                    None => None,
                },
                _ => None,
            },
            (Unit::Component(_), found) => found,
            (Unit::Entity(_), _) => None,
        };
        let shown = match label {
            Some(label) => label.text.to_string(),
            None => format!("{}_1", id.text),
        };
        if let Some(entity) = self.files.entities.get(&id.low).cloned() {
            if matches!(unit, Unit::Component(_)) && component.is_none() {
                return fail(
                    name.pos,
                    format!(
                        "`{0}` has no component declaration. Write `entity work.{0}`",
                        id.text
                    ),
                );
            }
            return self.entity_instance(
                &entity,
                which.as_ref(),
                component,
                (generics, ports),
                &shown,
                pos,
            );
        }
        let modules = self.modules;
        let mut modules = modules.iter();
        let Some((module, own)) = modules.find(|(name, _)| name.eq_ignore_ascii_case(&id.low))
        else {
            return fail(
                name.pos,
                format!(
                    "no file has the entity `{}`, or a Verilog module with this name",
                    id.text
                ),
            );
        };
        let Some((component, scope)) = component else {
            return self.verilog_instance(module, own, generics, ports, &shown, pos);
        };
        // A Verilog module, whose ports the component describes.
        let mut settings = Vec::new();
        let inner = Names::inside(&scope);
        let values = self.generic_values(&component.generics, generics, &inner)?;
        for (generic, value) in component.generics.iter().zip(values) {
            let Some(value) = value else { continue };
            let text = match (&value.ty, value.value()) {
                (_, Some(Value::Text(text))) => quoted(&text),
                (Ty::Int(..), Some(Value::Int(n))) => n.to_string(),
                (Ty::Time, _) => return fail(pos, "a Verilog parameter can't be a time"),
                _ => self.code(&value, pos)?.text,
            };
            settings.push(format!(".{}({text})", generic.id.text));
        }
        let mut types = Vec::new();
        for port in &component.ports {
            types.push(self.inside(inner.clone(), |e| e.subtype(&port.ty))?);
        }
        let (lists, types) = self.connections(&component.ports, types, ports, pos)?;
        self.write_instance(
            module,
            &settings,
            &component.ports,
            &types,
            lists,
            &shown,
            &inner,
            pos,
        )
    }

    /// A Verilog module that no component describes. Its ports take the bits of
    /// whatever they are connected to.
    fn verilog_instance(
        &mut self,
        module: &str,
        own: &[(String, Direction)],
        generics: &[Assoc],
        ports: &[Assoc],
        shown: &str,
        pos: Pos,
    ) -> Result<()> {
        let mut settings = Vec::new();
        for item in generics {
            let Some(Expr {
                kind: Kind::Name(id),
                ..
            }) = item.choices.first()
            else {
                return fail(item.value.pos, "name the parameter, such as `WIDTH => 8`");
            };
            let value = self.expr(&item.value, None)?;
            let text = match value.value() {
                Some(Value::Text(text)) => quoted(&text),
                Some(Value::Int(n)) => n.to_string(),
                Some(_) => self.code(&value, item.value.pos)?.text,
                None => {
                    return fail(
                        item.value.pos,
                        "a parameter must be known when the circuit is built",
                    );
                }
            };
            settings.push(format!(".{}({text})", id.text));
        }
        let mut given: Vec<Option<&Expr>> = vec![None; own.len()];
        for (n, item) in ports.iter().enumerate() {
            let (at, pos) = match item.choices.first() {
                None => (Some(n).filter(|n| *n < own.len()), item.value.pos),
                Some(formal) => match &formal.kind {
                    Kind::Name(id) => {
                        // `\in\ => button`, as `in` alone is a word of VHDL.
                        let id = id.low.trim_matches('\\');
                        let same = |(name, _): &(String, _)| name.eq_ignore_ascii_case(id);
                        (own.iter().position(same), formal.pos)
                    }
                    _ => return fail(formal.pos, "expected the name of a port"),
                },
            };
            let Some(at) = at else {
                let names: Vec<&str> = own.iter().map(|(name, _)| name.as_str()).collect();
                return fail(
                    pos,
                    format!("the ports of {module} are {}", names.join(", ")),
                );
            };
            given[at] = Some(&item.value).filter(|value| !matches!(value.kind, Kind::Open));
        }
        let mut list = Vec::new();
        for ((name, direction), actual) in own.iter().zip(given) {
            let text = match (direction, actual) {
                (Direction::In, None) => {
                    return fail(pos, format!("the input `{name}` isn't connected"));
                }
                (_, None) => String::new(),
                (Direction::In, Some(actual)) => {
                    let logic = self.std.logic.clone();
                    let bit = self.guess(actual)?.iter().any(|ty| ty.fits(&logic));
                    let value = self.expr(actual, bit.then_some(&logic))?;
                    self.code(&value, actual.pos)?.text
                }
                (_, Some(actual)) => {
                    let place = self.target(actual, true)?;
                    self.written(&place, &Drives::Module, actual.pos)?.text
                }
            };
            list.push(format!(".{name}({text})"));
        }
        let shown = self.module.name(shown);
        let settings = match settings.is_empty() {
            true => String::new(),
            false => format!("#({}) ", settings.join(", ")),
        };
        let text = format!("{module} {settings}{shown} ({});", list.join(", "));
        self.module.emit(pos, text);
        Ok(())
    }

    /// The generics' values, in the scope of what declares them.
    fn generic_values(
        &mut self,
        declared: &[ast::Object],
        given: &[Assoc],
        inner: &Scope,
    ) -> Result<Vec<Option<Ex>>> {
        let mut out: Vec<Option<Ex>> = vec![None; declared.len()];
        let mut exprs: Vec<Option<&Expr>> = vec![None; declared.len()];
        for (n, item) in given.iter().enumerate() {
            let at = match item.choices.first() {
                None => Some(n).filter(|n| *n < declared.len()),
                Some(Expr {
                    kind: Kind::Name(id),
                    ..
                }) => declared.iter().position(|g| g.id.low == id.low),
                Some(_) => None,
            };
            let Some(at) = at else {
                let pos = item.choices.first().map_or(item.value.pos, |c| c.pos);
                return fail(pos, "there is no such generic");
            };
            if !matches!(item.value.kind, Kind::Open) {
                exprs[at] = Some(&item.value);
            }
        }
        for (n, generic) in declared.iter().enumerate() {
            let ty = self.inside(inner.clone(), |e| e.subtype(&generic.ty))?;
            let value = match exprs[n] {
                Some(expr) => {
                    let value = self.value(expr, &ty)?;
                    if value.value().is_none() {
                        return Err(Problem::unknown(
                            expr.pos,
                            "a generic must be known when the circuit is built",
                        ));
                    }
                    Some(value)
                }
                None => match &generic.init {
                    Some(init) => Some(self.inside(inner.clone(), |e| e.value(init, &ty))?),
                    None => None,
                },
            };
            if let Some(value) = &value {
                inner.set(&generic.id.low, Binding::Value(value.clone()));
            }
            out[n] = value;
        }
        Ok(out)
    }

    fn entity_instance(
        &mut self,
        entity: &Rc<ast::Entity>,
        which: Option<&Id>,
        component: Option<(Rc<ast::Component>, Scope)>,
        (generics, ports): (&[Assoc], &[Assoc]),
        shown: &str,
        pos: Pos,
    ) -> Result<()> {
        let inner = Names::inside(&self.root);
        self.inside(inner.clone(), |e| e.context(&entity.context))?;
        let values = match &component {
            Some((component, scope)) => {
                let scope = Names::inside(scope);
                let values = self.generic_values(&component.generics, generics, &scope)?;
                let mut out = Vec::new();
                for generic in &entity.generics {
                    let at = component
                        .generics
                        .iter()
                        .position(|g| g.id.low == generic.id.low);
                    let value = at.and_then(|at| values[at].clone());
                    let ty = self.inside(inner.clone(), |e| e.subtype(&generic.ty))?;
                    let value = match (value, &generic.init) {
                        (Some(value), _) => Some(value),
                        (None, Some(init)) => {
                            Some(self.inside(inner.clone(), |e| e.value(init, &ty))?)
                        }
                        (None, None) => None,
                    };
                    if let Some(value) = &value {
                        inner.set(&generic.id.low, Binding::Value(value.clone()));
                    }
                    out.push(value);
                }
                out
            }
            None => self.generic_values(&entity.generics, generics, &inner)?,
        };
        let mut types = Vec::new();
        for port in &entity.ports {
            types.push(self.inside(inner.clone(), |e| e.subtype(&port.ty))?);
        }
        let (lists, types) = self.connections(&entity.ports, types, ports, pos)?;
        let hints = types.iter().cloned().map(Some).collect();
        let (module, types) = self.entity(entity, which, values, hints, pos)?;
        self.write_instance(
            &module,
            &[],
            &entity.ports,
            &types,
            lists,
            shown,
            &inner,
            pos,
        )
    }

    /// What each port is connected to: the parts of it, with their values.
    #[allow(clippy::type_complexity)]
    fn connections<'e>(
        &mut self,
        ports: &[ast::Object],
        mut types: Vec<Ty>,
        given: &'e [Assoc],
        pos: Pos,
    ) -> Result<(Vec<Vec<(Option<&'e Expr>, &'e Expr)>>, Vec<Ty>)> {
        let mut lists: Vec<Vec<(Option<&Expr>, &Expr)>> = vec![Vec::new(); ports.len()];
        for (n, item) in given.iter().enumerate() {
            let Some(mut formal) = item.choices.first() else {
                if n >= ports.len() {
                    return fail(
                        item.value.pos,
                        format!("there are only {} ports", ports.len()),
                    );
                }
                lists[n].push((None, &item.value));
                continue;
            };
            // `std_logic_vector(q) => count`
            if let Kind::Call(name, args) = &formal.kind
                && let [arg] = &args[..]
                && self.mark(name).is_ok()
            {
                formal = &arg.value;
            }
            let mut base = formal;
            while let Kind::Call(inner, _) | Kind::Select(inner, _) = &base.kind {
                base = inner;
            }
            let Kind::Name(id) = &base.kind else {
                return fail(formal.pos, "expected the name of a port");
            };
            let Some(at) = ports.iter().position(|p| p.id.low == id.low) else {
                return fail(formal.pos, format!("there is no port `{}`", id.text));
            };
            let part = (!std::ptr::eq(base, formal)).then_some(formal);
            lists[at].push((part, &item.value));
        }
        for ((port, ty), list) in ports.iter().zip(&mut types).zip(&lists) {
            let connected = list
                .iter()
                .any(|(_, value)| !matches!(value.kind, Kind::Open));
            if port.mode == Mode::In && !connected && port.init.is_none() {
                return fail(pos, format!("the input `{}` isn't connected", port.id.text));
            }
            // The signal says how long the port is.
            if ty.width().is_none()
                && ty.array().is_some()
                && let [(None, value)] = &list[..]
                && connected
            {
                let value = self.expr(value, Some(&open(ty)))?;
                *ty = self.fit(value, ty, pos)?.ty;
            }
        }
        Ok((lists, types))
    }

    #[allow(clippy::too_many_arguments)]
    fn write_instance(
        &mut self,
        module: &str,
        settings: &[String],
        ports: &[ast::Object],
        types: &[Ty],
        lists: Vec<Vec<(Option<&Expr>, &Expr)>>,
        shown: &str,
        inner: &Scope,
        pos: Pos,
    ) -> Result<()> {
        let mut out: Vec<(String, Pos)> = Vec::new();
        for ((port, ty), list) in ports.iter().zip(types).zip(lists) {
            let mut value = None;
            for (part, actual) in &list {
                if matches!(actual.kind, Kind::Open) {
                    continue;
                }
                if part.is_none() {
                    value = Some(self.actual(actual, port, ty)?);
                }
            }
            if value.is_none() && list.iter().any(|(part, _)| part.is_some()) {
                value = Some(self.pieces_of_port(port, ty, &list, pos)?);
            }
            if value.is_none()
                && port.mode == Mode::In
                && let Some(init) = &port.init
            {
                value = Some(self.inside(inner.clone(), |e| e.value(init, ty))?);
            }
            let name = crate::code::plain(&port.id.text);
            let at = list.first().map_or(pos, |(_, actual)| actual.pos);
            let mut names = Vec::new();
            leaves(ty, String::new(), Vec::new(), port.id.pos, &mut names)?;
            let Some(value) = value else {
                for leaf in names {
                    out.push((format!(".{name}{}()", leaf.fields), at));
                }
                continue;
            };
            let write = port.mode != Mode::In;
            for leaf in names {
                let mut parts = Vec::new();
                self.leaf_parts(&value, &leaf.fields, pos, &mut parts)?;
                let text = if write {
                    let mut texts = Vec::new();
                    for part in &parts {
                        texts.push(self.written(part, &Drives::Module, at)?.text);
                    }
                    match texts.len() {
                        1 => texts.remove(0),
                        _ => format!("{{{}}}", texts.join(", ")),
                    }
                } else {
                    match &parts[..] {
                        [one] => match (&leaf.ty, &one.ty) {
                            (Ty::Int(_, lo, hi), Ty::Int(..)) => {
                                self.widen(one, int_bits(*lo, *hi).0, at)?.text
                            }
                            _ => self.code(one, at)?.text,
                        },
                        parts => self.join(parts, at)?.text,
                    }
                };
                out.push((format!(".{name}{}({text})", leaf.fields), at));
            }
        }
        let shown = self.module.name(shown);
        let settings = match settings.is_empty() {
            true => String::new(),
            false => format!("#({}) ", settings.join(", ")),
        };
        if out.is_empty() {
            self.module
                .emit(pos, format!("{module} {settings}{shown} ();"));
            return Ok(());
        }
        self.module
            .open(pos, format!("{module} {settings}{shown} ("));
        let last = out.len() - 1;
        for (n, (text, at)) in out.into_iter().enumerate() {
            self.module
                .emit(at, format!("{text}{}", if n == last { "" } else { "," }));
        }
        self.module.close(pos, ");");
        Ok(())
    }

    /// What a port is connected to, as a value or a place for one.
    fn actual(&mut self, actual: &Expr, port: &ast::Object, ty: &Ty) -> Result<Ex> {
        if port.mode == Mode::In {
            return self.value(actual, ty);
        }
        // `q => std_logic_vector(count)`
        if let Kind::Call(name, args) = &actual.kind
            && let [arg] = &args[..]
            && let Ok(to) = self.mark(name)
        {
            let place = self.target(&arg.value, true)?;
            let bound = place.ty.bound();
            let place = Ex {
                ty: bound.map_or(to.clone(), |bound| to.with_bound(bound)),
                v: place.v,
            };
            return self.fit(place, ty, actual.pos);
        }
        let place = self.target(actual, true)?;
        let fitted = self.fit_base(place.clone(), ty, actual.pos)?;
        if let (Some(a), Some(b)) = (fitted.ty.width(), ty.width())
            && a != b
        {
            return fail(
                actual.pos,
                format!(
                    "the port `{}` is a {}, and this is a {}",
                    port.id.text,
                    ty.name(),
                    fitted.ty.name()
                ),
            );
        }
        Ok(place)
    }

    /// A port that is connected in parts, such as `d(3 downto 0) => a`.
    fn pieces_of_port(
        &mut self,
        port: &ast::Object,
        ty: &Ty,
        list: &[(Option<&Expr>, &Expr)],
        pos: Pos,
    ) -> Result<Ex> {
        let mut out: Vec<Option<Ex>> = match ty {
            Ty::Record(record) => vec![None; record.fields.len()],
            _ => vec![None; ty.len().unwrap_or(0)],
        };
        for (part, actual) in list {
            let Some(part) = part else { continue };
            match &part.kind {
                Kind::Select(_, id) => {
                    let Ty::Record(record) = ty else {
                        return fail(part.pos, format!("{} is no record", ty.name()));
                    };
                    let Some(n) = record
                        .fields
                        .iter()
                        .position(|(name, _)| name.low == id.low)
                    else {
                        return fail(part.pos, format!("the record has no `{}`", id.text));
                    };
                    let ty = record.fields[n].1.clone();
                    out[n] = Some(self.actual(actual, port, &ty)?);
                }
                Kind::Call(_, args) => {
                    let (Some(array), [arg]) = (ty.array(), &args[..]) else {
                        return fail(part.pos, "expected a part of the port");
                    };
                    let bound = array.bound.unwrap();
                    if self.is_range(&arg.value) {
                        let (range, _) = self.fixed(&arg.value)?;
                        let value = self.actual(actual, port, &ty.with_bound(range))?;
                        for n in 0..range.len() {
                            let item = self.nth(&value, n, actual.pos)?;
                            match bound.offset(range.index(n)) {
                                Some(at) => out[at] = Some(item),
                                None => return fail(part.pos, "this is outside the port"),
                            }
                        }
                    } else {
                        let index = array.def.index.clone();
                        let at = self.constant(&arg.value, Some(&index))?.int();
                        let elem = array.elem.clone();
                        let value = self.actual(actual, port, &elem)?;
                        match bound.offset(at) {
                            Some(at) => out[at] = Some(value),
                            None => return fail(part.pos, "this is outside the port"),
                        }
                    }
                }
                _ => return fail(part.pos, "expected a part of the port"),
            }
        }
        if out.iter().any(Option::is_none) {
            return fail(
                pos,
                format!("a part of the port `{}` isn't connected", port.id.text),
            );
        }
        Ok(Ex {
            ty: ty.clone(),
            v: V::Group(Rc::new(out.into_iter().flatten().collect())),
        })
    }

    /// The parts of `value` that belong to a leaf, from the left.
    fn leaf_parts(&mut self, value: &Ex, fields: &str, pos: Pos, out: &mut Vec<Ex>) -> Result<()> {
        match value.ty.clone() {
            Ty::Record(record) => {
                for (id, _) in &record.fields {
                    if let Some(rest) = fields.strip_prefix(&format!("_{}", id.text))
                        && (rest.is_empty() || rest.starts_with('_'))
                    {
                        let part = self.field(value, &id.low, pos)?;
                        self.leaf_parts(&part, rest, pos, out)?;
                    }
                }
            }
            Ty::Array(_) if !fields.is_empty() || matches!(value.v, V::Group(_)) => {
                for n in 0..value.ty.len().unwrap_or(0) {
                    let part = self.nth(value, n, pos)?;
                    self.leaf_parts(&part, fields, pos, out)?;
                }
            }
            _ => out.push(value.clone()),
        }
        Ok(())
    }

    /// The place that an expression names, for a value.
    pub fn target(&mut self, e: &Expr, signal: bool) -> Result<Ex> {
        let value = match self.named(e)? {
            Named::Value(value) => value,
            _ => return fail(e.pos, "this can't take a value"),
        };
        if value.ty.len() == Some(0) {
            return Ok(value);
        }
        let V::Ref(place) = &value.v else {
            return fail(e.pos, "this is a constant, which can't change");
        };
        self.module.known.remove(&place.obj.id);
        match (place.obj.class, signal) {
            (Class::Signal, false) => fail(
                e.pos,
                format!("`{}` is a signal. Use `<=`", place.obj.shown),
            ),
            (Class::Variable | Class::Shared, true) => fail(
                e.pos,
                format!("`{}` is a variable. Use `:=`", place.obj.shown),
            ),
            (Class::Constant, _) => fail(e.pos, format!("`{}` can't change here", place.obj.shown)),
            _ => Ok(value),
        }
    }

    /// The places of `(a, b) <= ...`.
    pub fn targets(&mut self, e: &Expr) -> Result<Vec<Ex>> {
        let Kind::Aggregate(list) = &e.kind else {
            return Ok(vec![self.target(e, true)?]);
        };
        let mut out = Vec::new();
        for item in list.iter() {
            if !item.choices.is_empty() {
                return fail(item.value.pos, "Weirdo doesn't support names in this list");
            }
            let value = match self.named(&item.value)? {
                Named::Value(value) => value,
                _ => return fail(item.value.pos, "this can't take a value"),
            };
            if !matches!(value.v, V::Ref(_)) {
                return fail(item.value.pos, "this can't take a value");
            }
            out.push(value);
        }
        Ok(out)
    }

    /// The type of a value for several places together.
    pub fn joined_type(&mut self, targets: &[Ex], pos: Pos) -> Result<Ty> {
        let mut len = 0;
        let mut array = None;
        for target in targets {
            match target.ty.len() {
                Some(n) if target.ty.is_bits() => {
                    len += n;
                    array = Some(open(&target.ty));
                }
                _ if target.ty.is_bit() => len += 1,
                _ => return fail(pos, "this list takes only bits"),
            }
        }
        Ok(array.unwrap_or(self.std.vector.clone()).with_len(len))
    }
}

/// The name that a line declares, if it has more than one dimension.
fn nested(line: &str) -> Option<&str> {
    let mut rest = line;
    if let Some(attributes) = rest.strip_prefix("(* ") {
        rest = attributes.split_once(" *) ")?.1;
    }
    rest = rest
        .strip_prefix("logic ")
        .or_else(|| rest.strip_prefix("wire "))?;
    let mut count = 0;
    while let Some(range) = rest.strip_prefix('[') {
        rest = range.split_once(']')?.1;
        count += 1;
    }
    let end = match rest.starts_with('\\') {
        true => rest.find(' ')?,
        false => rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?,
    };
    (count > 1).then_some(&rest[..end])
}

/// Give a name in a line of Verilog another one.
fn rename(line: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '"' => {
                let mut escaped = false;
                let end = rest[1..].find(|c| {
                    let end = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    end
                });
                end.map_or(rest.len(), |end| end + 2)
            }
            '\\' => rest.find(' ').unwrap_or(rest.len()),
            c if c.is_ascii_alphanumeric() || c == '_' || c == '$' => rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
                .unwrap_or(rest.len()),
            c => c.len_utf8(),
        };
        let (word, after) = rest.split_at(len);
        let mine = word == from && !out.ends_with('.') && !out.ends_with('\'');
        out += if mine { to } else { word };
        rest = match mine {
            true => after.strip_prefix(' ').unwrap_or(after),
            false => after,
        };
    }
    out
}

fn delayed_empty(source: &Source) -> bool {
    match source {
        Source::When(list) => list.iter().any(|(waves, _)| waves.is_empty()),
        Source::Select { arms, .. } => arms.iter().any(|(waves, _)| waves.is_empty()),
    }
}

/// `logic [0:3][7:0] ` from `logic [7:0] `
pub fn with_dims(range: &str, dims: &[Bound]) -> String {
    if dims.is_empty() {
        return range.to_owned();
    }
    let dims: String = dims
        .iter()
        .map(|d| format!("[{}:{}]", d.left, d.right))
        .collect();
    match range.split_once(' ') {
        Some((kind, rest)) => format!("{kind} {dims}{}", if rest.is_empty() { " " } else { rest }),
        None => range.to_owned(),
    }
}
