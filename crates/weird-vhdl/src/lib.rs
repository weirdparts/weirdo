//! VHDL-2008 as SystemVerilog that Icarus Verilog and Yosys read.
//!
//! Weirdo's simulator, proofs, coverage and FPGA tools all take Verilog. This
//! crate turns the entities of a project into modules with the same names,
//! ports and signals. Generics become fixed numbers, so an entity gives one
//! module for each set of generics that the design uses. Every line of the
//! result knows the line of VHDL that it came from.
mod ast;
mod calls;
mod code;
mod elab;
mod expr;
mod lex;
mod library;
mod parse;
mod run;
mod stmt;
mod types;
mod unit;

use std::{collections::BTreeMap, rc::Rc};

/// A place in the project's files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    /// Which file, in the order of their paths.
    pub file: u16,
    /// Counted from 1.
    pub line: u32,
    pub col: u16,
}

/// Something wrong with the VHDL.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub path: String,
    pub pos: Pos,
    pub text: String,
    pub warning: bool,
    /// A value wasn't known, which it may be in one round of a loop.
    pub(crate) unknown: bool,
}

type Result<T> = std::result::Result<T, Problem>;

impl Problem {
    fn error(pos: Pos, text: impl Into<String>) -> Self {
        Problem {
            path: String::new(),
            pos,
            text: text.into(),
            warning: false,
            unknown: false,
        }
    }

    fn warning(pos: Pos, text: impl Into<String>) -> Self {
        Problem {
            warning: true,
            ..Problem::error(pos, text)
        }
    }

    fn unknown(pos: Pos, text: impl Into<String>) -> Self {
        Problem {
            unknown: true,
            ..Problem::error(pos, text)
        }
    }
}

/// An entity as a Verilog module.
#[derive(Clone, Debug, PartialEq)]
pub struct Translated {
    pub module: String,
    pub entity: String,
    pub ports: Vec<String>,
    /// To translate it again.
    pub root: Root,
    /// The file with its architecture.
    pub path: String,
    pub text: String,
    /// The file and line that each line of `text` came from.
    pub lines: Vec<(String, usize)>,
}

/// What a project's VHDL turned into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    /// An entity comes after the ones that it uses.
    pub modules: Vec<Translated>,
    pub problems: Vec<Problem>,
    /// The files that the modules came from.
    pub used: Vec<String>,
    /// The module of each root, if it has no error.
    pub roots: Vec<Option<String>>,
}

/// An entity to translate, with those that it uses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Root {
    pub entity: String,
    /// Values for its generics, by name.
    pub generics: BTreeMap<String, i64>,
    /// How another entity uses it, from a [`Translated`] one.
    pub like: Option<Rc<Like>>,
}

/// The generics and the unconstrained ports that an entity got from another.
#[derive(Debug)]
pub struct Like {
    which: Option<ast::Id>,
    generics: Vec<Option<code::Ex>>,
    ports: Vec<Option<types::Ty>>,
}

impl PartialEq for Like {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// Reads a file.
pub type Read<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// How to translate.
#[derive(Clone, Copy, Default)]
pub struct Options<'a> {
    /// For the FPGA instead of a simulation.
    pub hardware: bool,
    /// What to translate. Everything if empty.
    pub roots: &'a [Root],
    /// Reads a file of the project that isn't VHDL, for memories.
    pub read: Option<&'a Read<'a>>,
}

/// Which way a port of a Verilog module goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
    Both,
}

/// Verilog modules by name, with their ports in order.
pub type Modules = BTreeMap<String, Vec<(String, Direction)>>;

/// The entities that a file declares. The file can have mistakes.
pub fn entities(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    for line in text.lines() {
        let code = line.split("--").next().unwrap_or(line);
        words.extend(
            code.split_inclusive([';', ':', '.', '(', ')', '"'])
                .flat_map(str::split_whitespace),
        );
    }
    let is = |word: &str, other: &str| word.eq_ignore_ascii_case(other);
    words
        .windows(3)
        .filter(|w| is(w[0], "entity") && is(w[2], "is"))
        .map(|w| w[1])
        .collect()
}

/// Translate VHDL `files`, by path. `modules` are the project's Verilog modules
/// with their ports, which the VHDL can use too.
pub fn translate(files: &BTreeMap<String, String>, modules: &Modules, options: Options) -> Output {
    let paths: Vec<&String> = files.keys().collect();
    let mut library = library::Files {
        read: options.read,
        ..library::Files::default()
    };
    let mut problems = Vec::new();
    let mut unread = Vec::new();
    let mut missing = false;
    for (n, text) in files.values().enumerate() {
        match parse::parse(text, n as u16, options.hardware) {
            Ok(file) => library.add(file),
            Err(problem) => unread.push(problem),
        }
    }
    let mut elab = elab::Elab::new(&library, modules, options.hardware);
    let all = options.roots.is_empty();
    let mut roots = Vec::new();
    for root in options.roots {
        let entity = library.entities.get(&*root.entity.to_ascii_lowercase());
        roots.push(entity.and_then(|entity| {
            let module = elab.root(entity, root);
            module.map_err(|problem| problems.push(problem)).ok()
        }));
        if entity.is_none() && unread.is_empty() {
            let text = format!("no file has the entity `{}`", root.entity);
            problems.push(Problem::error(Pos::default(), text));
        }
        missing |= entity.is_none();
    }
    if all {
        let mut entities: Vec<_> = library.entities.values().collect();
        entities.sort_by_key(|entity| entity.id.pos);
        // Another entity says what the generics without a value are.
        entities.retain(|e| e.generics.iter().all(|generic| generic.init.is_some()));
        for entity in entities {
            let module = elab.root(entity, &Root::default());
            problems.extend(module.err());
        }
        problems.extend(elab.check_packages());
        problems.extend(library.twice.iter().cloned());
    }
    // Files that these entities don't use can wait.
    if all || missing || !problems.is_empty() {
        problems.append(&mut unread);
    }
    problems.append(&mut elab.warnings);
    for problem in &mut problems {
        problem.path = paths
            .get(problem.pos.file as usize)
            .map(|path| path.to_string())
            .unwrap_or_default();
    }
    problems.sort_by_key(|problem| (problem.pos, problem.warning));
    problems.dedup_by(|a, b| a.pos == b.pos && a.text == b.text);
    let mut modules = std::mem::take(&mut elab.done);
    for module in &mut modules {
        for (path, _) in &mut module.lines {
            *path = paths[path.parse::<usize>().unwrap_or(0)].clone();
        }
        module.path = paths[module.path.parse::<usize>().unwrap_or(0)].clone();
    }
    let used = library.used.borrow();
    Output {
        roots,
        modules,
        problems,
        used: used.iter().map(|n| paths[*n as usize].clone()).collect(),
    }
}
