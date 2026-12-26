//! One stopped program: its registers, the memory read so far and the
//! questions that the IDE asks about it.
use crate::{program::Program, steps::Step, values::Value};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Registers {
    pub x: [u32; 32],
    pub pc: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    /// The project's files. The answer has the lines with code in each.
    Files(Vec<String>),
    /// A line to stop at. The answer has the line with code and its addresses.
    Breakpoint { path: String, line: u32 },
    /// The program stopped: 32 registers and the pc.
    Stopped(Vec<u32>),
    /// The program runs, so its memory changes.
    Running,
    /// The program panicked, and this is the address of what it says about it.
    Panic(u32),
    /// Words that the IDE read, or null where there is no memory.
    Memory { at: u32, words: Vec<Option<u32>> },
    /// Who called whom.
    Stack,
    /// The variables of one function in the stack.
    Variables(usize),
    /// The project's variables that exist all the time.
    Globals,
    /// Start a step.
    Step(StepKind),
    /// The step's last part is done.
    Stepped,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepKind {
    /// From the start of the program to the project's first line.
    Begin,
    Over,
    Into,
    Out,
}

pub struct Session {
    pub(crate) program: Program,
    /// The project's file for each file of the program.
    pub(crate) project: Vec<Option<String>>,
    pub(crate) registers: Option<Registers>,
    memory: BTreeMap<u32, Option<u32>>,
    want: RefCell<BTreeSet<u32>>,
    pub(crate) step: Option<Step>,
    panic: Option<u32>,
}

impl Session {
    pub fn new(program: Program) -> Self {
        Self {
            project: vec![None; program.files.len()],
            program,
            registers: None,
            memory: BTreeMap::new(),
            want: RefCell::default(),
            step: None,
            panic: None,
        }
    }

    /// The word at `at`, or a note that it is needed.
    pub(crate) fn word(&self, at: u32) -> Option<u32> {
        let bytes = [0, 1, 2, 3].map(|n| self.byte(at.wrapping_add(n)));
        let [Some(a), Some(b), Some(c), Some(d)] = bytes else {
            return None;
        };
        Some(u32::from_le_bytes([a, b, c, d]))
    }

    pub(crate) fn byte(&self, at: u32) -> Option<u8> {
        for (start, bytes) in &self.program.constant {
            if let Some(byte) = at
                .checked_sub(*start)
                .and_then(|offset| bytes.get(offset as usize))
            {
                return Some(*byte);
            }
        }
        match self.memory.get(&(at & !3)) {
            Some(word) => word.map(|w| w.to_le_bytes()[(at & 3) as usize]),
            None => {
                self.want.borrow_mut().insert(at & !3);
                None
            }
        }
    }

    /// The file and line of the panic at `at`, see `weird_link::debug::Panic`.
    fn panicked(&self, at: u32) -> Option<(String, u32)> {
        let words = [0, 1, 2].map(|n| self.word(at + 4 * n));
        let [Some(file), Some(length), Some(line)] = words else {
            return None;
        };
        let name: Option<Vec<u8>> = (0..length.min(200)).map(|n| self.byte(file + n)).collect();
        Some((String::from_utf8_lossy(&name?).into_owned(), line))
    }

    pub(crate) fn is_ours(&self, file: usize) -> bool {
        self.project.get(file).is_some_and(Option::is_some)
    }

    /// The missing memory as addresses and counts of words.
    fn wanted(&self) -> Option<Json> {
        let want = std::mem::take(&mut *self.want.borrow_mut());
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for at in want {
            match runs.last_mut() {
                Some((start, count)) if *start + 4 * *count == at => *count += 1,
                _ => runs.push((at, 1)),
            }
        }
        (!runs.is_empty()).then(|| json!({ "want": runs }))
    }

    /// `answer`, unless it needs memory first.
    fn known(&self, answer: impl FnOnce(&Self) -> Json) -> Json {
        self.want.borrow_mut().clear();
        let answer = answer(self);
        self.wanted().unwrap_or(answer)
    }

    pub fn ask(&mut self, request: &[u8]) -> Result<Json> {
        let request: Request = serde_json::from_slice(request)?;
        Ok(match request {
            Request::Files(files) => {
                self.match_files(&files);
                json!({ "lines": self.lines() })
            }
            Request::Breakpoint { path, line } => {
                let (line, at) = self
                    .breakpoint(&path, line)
                    .context("There is no code on or after this line")?;
                json!({ "line": line, "at": at })
            }
            Request::Stopped(registers) => {
                let (x, pc) = registers
                    .split_at_checked(32)
                    .context("Missing registers")?;
                self.registers = Some(Registers {
                    x: x.try_into()?,
                    pc: *pc.first().context("Missing pc")?,
                });
                self.memory.clear();
                self.panic = None;
                json!({})
            }
            Request::Panic(at) => {
                self.panic = Some(at);
                self.known(|s| {
                    let (file, line) = s.panicked(at).unwrap_or_default();
                    json!({ "file": file, "line": line })
                })
            }
            Request::Running => {
                self.registers = None;
                self.memory.clear();
                json!({})
            }
            Request::Memory { at, words } => {
                self.memory.extend(
                    words
                        .into_iter()
                        .enumerate()
                        .map(|(n, word)| (at + 4 * n as u32, word)),
                );
                json!({})
            }
            Request::Stack => self.known(|s| json!({ "stack": s.calls() })),
            Request::Variables(index) => self.known(|s| json!({ "variables": s.variables(index) })),
            Request::Globals => self.known(|s| json!({ "variables": s.globals() })),
            Request::Step(kind) => {
                self.step = None;
                self.plan(Some(kind))
            }
            Request::Stepped => self.plan(None),
        })
    }

    fn plan(&mut self, start: Option<StepKind>) -> Json {
        self.want.borrow_mut().clear();
        let (step, answer) = self.next_step(start);
        match self.wanted() {
            Some(want) => want,
            None => {
                self.step = step;
                answer
            }
        }
    }

    /// The program's files have the paths of the computer that built it.
    fn match_files(&mut self, files: &[String]) {
        self.project = self
            .program
            .files
            .iter()
            .map(|path| {
                files
                    .iter()
                    .filter(|file| {
                        path.strip_suffix(file.as_str())
                            .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
                    })
                    .max_by_key(|file| file.len())
                    .cloned()
            })
            .collect();
        // `vendor/lib/src/main.rs` ends like the project's own `src/main.rs`.
        // The project is the shortest path that has a file.
        for file in files {
            let shortest = (0..self.project.len())
                .filter(|at| self.project[*at].as_ref() == Some(file))
                .map(|at| self.program.files[at].len())
                .min();
            for at in 0..self.project.len() {
                if self.project[at].as_ref() == Some(file)
                    && Some(self.program.files[at].len()) != shortest
                {
                    self.project[at] = None;
                }
            }
        }
    }

    fn lines(&self) -> BTreeMap<&str, BTreeSet<u32>> {
        let mut out: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
        for row in &self.program.rows {
            if row.statement
                && row.line != 0
                && let Some(Some(path)) = self.project.get(row.file)
            {
                out.entry(path).or_default().insert(row.line);
            }
        }
        out
    }

    /// The stack for the IDE, with inlined functions as if they were called.
    fn calls(&self) -> Vec<Json> {
        let mut out = Vec::new();
        for frame in self.stack() {
            let positions = self.program.positions(frame.inside());
            if positions.is_empty() {
                let name = self
                    .program
                    .entry(frame.inside())
                    .and_then(|at| self.program.symbols.get(&at))
                    .map(|(_, name)| name.as_str());
                out.push(json!({ "name": name.unwrap_or("?"), "pc": frame.pc() }));
            }
            for at in positions {
                let path = self.project.get(at.file).cloned().flatten();
                out.push(json!({
                    "name": at.scopes[at.outer].name,
                    "path": path,
                    "file": self.program.files.get(at.file),
                    "line": at.line,
                    "column": at.column,
                    "pc": frame.pc(),
                }));
            }
        }
        // The functions of a panic never return, so they don't save who called
        // them. The panic says where it came from.
        if let Some((file, line)) = self.panic.and_then(|at| self.panicked(at)) {
            let row = self.program.rows.iter().find(|row| {
                let path = self.program.files.get(row.file).map_or("", String::as_str);
                let path = path.strip_suffix(file.as_str());
                row.line == line && path.is_some_and(|p| p.is_empty() || p.ends_with('/'))
            });
            let positions = row.map(|row| self.program.positions(row.at.start));
            let name =
                positions.and_then(|p| Some(p.first()?.scopes[p.first()?.outer].name.clone()));
            out.push(json!({
                "name": name.flatten().unwrap_or_else(|| "?".to_owned()),
                "path": row.and_then(|row| self.project.get(row.file)?.clone()),
                "file": file,
                "line": line,
                "pc": row.map_or(0, |row| row.at.start),
            }));
        }
        out
    }

    fn variables(&self, index: usize) -> Vec<Value> {
        let mut left = index;
        for frame in self.stack() {
            let positions = self.program.positions(frame.inside());
            match positions.get(left) {
                Some(position) => return self.locals(&frame, position),
                None => left = left.saturating_sub(positions.len().max(1)),
            }
        }
        Vec::new()
    }
}
