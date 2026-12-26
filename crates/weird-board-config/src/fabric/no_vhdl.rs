//! What `weird-vhdl` has, for firmware's build scripts. They only need the
//! settings of a circuit, not its code.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
pub enum Direction {
    In,
    Out,
    Both,
}

pub type Modules = BTreeMap<String, Vec<(String, Direction)>>;

#[derive(Clone, Copy, Debug, Default)]
pub struct Pos {
    pub line: u32,
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub path: String,
    pub pos: Pos,
    pub text: String,
    pub warning: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Root {
    pub entity: String,
    pub generics: BTreeMap<String, i64>,
    pub like: Option<()>,
}

pub struct Translated {
    pub module: String,
    pub entity: String,
    pub ports: Vec<String>,
    pub root: Root,
    pub path: String,
    pub text: String,
    pub lines: Vec<(String, usize)>,
}

#[derive(Default)]
pub struct Output {
    pub modules: Vec<Translated>,
    pub problems: Vec<Problem>,
    pub used: Vec<String>,
    pub roots: Vec<Option<String>>,
}

pub type Read<'a> = dyn Fn(&str) -> Option<String> + 'a;

#[allow(dead_code)]
pub struct Options<'a> {
    pub hardware: bool,
    pub roots: &'a [Root],
    pub read: Option<&'a Read<'a>>,
}

pub fn entities(_: &str) -> Vec<&str> {
    Vec::new()
}

pub fn translate(files: &BTreeMap<String, String>, _: &Modules, _: Options) -> Output {
    let problem = |path: &String| Problem {
        path: path.clone(),
        pos: Pos { line: 1 },
        text: "add the feature `vhdl` to weird-board-config".into(),
        warning: false,
    };
    Output {
        problems: files.keys().map(problem).collect(),
        ..Output::default()
    }
}
