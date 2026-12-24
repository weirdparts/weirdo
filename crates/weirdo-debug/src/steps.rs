//! Lines to stop at, and how to step from line to line.
//!
//! The board steps by itself while the program stays in some address ranges.
//! Each part of a step ends with a stop, and the next part starts from there.
use crate::{
    frames::{Frame, Position},
    program::{Program, Scope},
    session::{Session, StepKind},
};
use serde_json::{Value as Json, json};
use std::ops::Range;

/// Ranges that fit in one request to the board.
const RANGES: usize = 5;

/// A step that is under way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    kind: StepKind,
    /// The stack before the call of the function that the step began in.
    cfa: u32,
    /// Functions from the outermost to the one it began in, inlined in each other.
    depth: usize,
    /// Go on from the board's next stop until a line begins.
    settle: bool,
    /// Set in an async function, which returns at an `.await` and goes on later.
    task: Option<Task>,
}

/// Where a step in an async function began.
#[derive(Clone, Copy, Debug)]
struct Task {
    entry: u32,
    file: usize,
    line: u32,
}

/// How to go on, for the board's `c` request.
enum Go {
    Leave { over: bool, ranges: Vec<Range<u32>> },
    Until { address: u32, sp: u32 },
}

impl Go {
    fn answer(self) -> Json {
        let text = match self {
            Self::Until { address, sp } => format!("u{address:08x}{sp:08x}"),
            Self::Leave { over, ranges } => {
                let base = ranges.iter().map(|r| r.start).min().unwrap_or(0);
                let mut text = format!("{}{base:08x}", if over { 'o' } else { 'n' });
                for range in ranges.iter().take(RANGES) {
                    let end = (range.end - base).min(0xffff);
                    if range.start - base < 0xffff {
                        text += &format!("{:04x}{end:04x}", range.start - base);
                    }
                }
                text
            }
        };
        json!({ "go": text })
    }
}

fn same(a: &Scope, b: &Scope) -> bool {
    std::ptr::eq(a, b)
}

impl Program {
    /// Where the function's own code begins, after it saves registers.
    fn body(&self, function: &Scope) -> Option<u32> {
        let start = function.ranges.iter().map(|r| r.start).min()?;
        let mut rows = self
            .rows
            .iter()
            .filter(|row| function.contains(row.at.start) && row.statement);
        let first = rows.clone().find(|row| row.at.start == start);
        let end = rows.clone().find(|row| row.prologue_end);
        // GCC does not mark it. Its second row begins the body.
        end.or_else(|| rows.find(|row| row.at.start > start))
            .or(first)
            .map(|row| row.at.start)
    }
}

impl Session {
    /// Where to stop for a line: once in each function that has it.
    pub(crate) fn breakpoint(&self, path: &str, line: u32) -> Option<(u32, Vec<u32>)> {
        let ours = |file: usize| self.project.get(file).and_then(Option::as_deref) == Some(path);
        let rows = || {
            let rows = self.program.rows.iter();
            rows.filter(|row| row.statement && row.line >= line && ours(row.file))
        };
        let line = rows().map(|row| row.line).min()?;
        let mut found: Vec<(Vec<&Scope>, (u32, u32))> = Vec::new();
        for row in rows().filter(|row| row.line == line) {
            let positions = self.program.positions(row.at.start);
            // The function in which the line is, and all it is inlined in.
            let functions: Vec<&Scope> = positions.iter().map(|p| p.scopes[p.outer]).collect();
            // The start of a line is what it does first. The code after an
            // `.await` in the line can come before it.
            let resumes = functions.first().is_some_and(|f| f.resumes);
            let at = (if resumes { row.column } else { 0 }, row.at.start);
            let known = found.iter_mut().find(|(other, _)| {
                other.len() == functions.len()
                    && other.iter().zip(&functions).all(|(a, b)| same(a, b))
            });
            match known {
                Some((_, first)) => *first = (*first).min(at),
                None => found.push((functions, at)),
            }
        }
        let mut shown = line;
        let mut out = Vec::new();
        for (functions, (_, at)) in found {
            let mut at = at;
            if let [function] = functions[..]
                && function.ranges.iter().any(|r| r.start == at)
                && let Some(body) = self.program.body(function)
            {
                at = body;
                if let Some(row) = self.program.row(body)
                    && ours(row.file)
                    && row.line > line
                {
                    shown = row.line;
                }
            }
            out.push(at);
        }
        out.sort_unstable();
        Some((shown, out))
    }

    /// The innermost of the project's functions at `pc`.
    fn ours(&self, pc: u32) -> Option<Position<'_>> {
        let mut positions = self.program.positions(pc).into_iter();
        positions.find(|p| self.is_ours(p.file))
    }

    /// The code of the same line in the same function. Code from elsewhere
    /// that the compiler put there belongs to it.
    fn line(&self, position: &Position, kind: StepKind) -> Vec<Range<u32>> {
        let mut out: Vec<Range<u32>> = Vec::new();
        let root = position.scopes[0];
        for row in &self.program.rows {
            if !root.contains(row.at.start) {
                continue;
            }
            let positions = self.program.positions(row.at.start);
            let found = positions
                .iter()
                .position(|p| same(p.scopes[p.outer], position.scopes[position.outer]));
            let Some(index) = found else { continue };
            let inner_is_ours = positions[..index].iter().any(|p| self.is_ours(p.file));
            if kind == StepKind::Into && inner_is_ours {
                continue;
            }
            let at = &positions[index];
            if at.line == 0 || (at.line == position.line && at.file == position.file) {
                match out.last_mut() {
                    Some(last) if last.end == row.at.start => last.end = row.at.end,
                    _ => out.push(row.at.clone()),
                }
            }
        }
        out
    }

    /// The ranges, with the one at `pc` first.
    fn leave(&self, pc: u32, over: bool, mut ranges: Vec<Range<u32>>) -> Go {
        ranges.sort_by_key(|r| (!r.contains(&pc), r.start.abs_diff(pc)));
        if !ranges.first().is_some_and(|r| r.contains(&pc)) {
            ranges.insert(0, pc..pc + 2);
        }
        ranges.truncate(RANGES);
        Go::Leave { over, ranges }
    }

    /// Run from the runtime's startup code to the project's first line.
    fn begin(&self, stack: &[Frame]) -> Option<Go> {
        // Rust's `main` starts the board itself, so it waits for that.
        if stack.iter().any(|f| self.ours(f.inside()).is_some()) {
            return None;
        }
        let setup = self.program.functions.iter().find(|f| {
            f.name.as_deref() == Some("setup")
                && self.ours(f.ranges[0].start).is_some_and(|p| p.outer == 0)
        })?;
        Some(Go::Until {
            address: self.program.body(setup)?,
            sp: 0,
        })
    }

    /// Plan the first part of a step, or the next one after a stop.
    pub(crate) fn next_step(&self, start: Option<StepKind>) -> (Option<Step>, Json) {
        let done = || (None, json!({ "done": true }));
        let stack = self.stack();
        let Some(frame) = stack.first() else {
            return done();
        };
        let step = match (start, self.step) {
            (Some(kind), _) => Step {
                kind,
                cfa: frame.cfa,
                depth: self.ours(frame.pc()).map_or(0, |at| {
                    let functions = at.scopes.iter().filter(|scope| scope.name.is_some());
                    functions.count()
                }),
                settle: false,
                task: self.task(frame.pc()),
            },
            (None, Some(step)) => step,
            (None, None) => return done(),
        };
        let go = |step: Step, go: Go| (Some(step), go.answer());
        let pc = frame.pc();
        let position = self.ours(pc);

        if start.is_some() {
            if step.kind == StepKind::Begin
                && let Some(to) = self.begin(&stack)
            {
                return go(step, to);
            }
            return match (&position, step.kind) {
                (Some(position), StepKind::Out) if position.outer > 0 => {
                    let ranges = position.scopes[position.outer].ranges.clone();
                    go(step, self.leave(pc, true, ranges))
                }
                (_, StepKind::Out) => match stack.get(1) {
                    Some(caller) => go(step, self.back_to(frame, caller)),
                    None => done(),
                },
                (Some(position), kind) => {
                    let ranges = self.line(position, kind);
                    go(step, self.leave(pc, kind != StepKind::Into, ranges))
                }
                (None, _) => self.outside(step, &stack),
            };
        }
        if let Some(task) = step.task
            && step.kind != StepKind::Out
        {
            let inside = self.program.entry(pc) == Some(task.entry);
            if !inside && frame.cfa > step.cfa {
                // It waits for something. Others run until it goes on.
                let address = task.entry;
                return go(step, Go::Until { address, sp: 0 });
            }
            let ranges = self.waits(task);
            if inside && ranges.iter().any(|r| r.contains(&pc)) {
                let cfa = frame.cfa;
                return go(Step { cfa, ..step }, self.leave(pc, true, ranges));
            }
        }
        let Some(position) = position else {
            return self.outside(step, &stack);
        };
        let row = self.program.row(pc);
        let begins = row.is_some_and(|row| row.statement && row.line != 0 && row.at.start == pc);
        let function = position.scopes[0];
        if position.outer == 0
            && function.ranges.iter().any(|r| r.start == pc)
            && let Some(body) = self.program.body(function)
            && body != pc
        {
            // Show a called function when it has its arguments.
            return go(
                step,
                Go::Until {
                    address: body,
                    sp: 0,
                },
            );
        }
        // Back in the caller, the rest of its line is still to come.
        let returned = frame.cfa > step.cfa;
        if begins || (returned && !step.settle) || step.kind == StepKind::Out {
            // A step over a line shows the line, not a function inlined in it.
            let inner = if step.kind == StepKind::Into || returned || step.depth == 0 {
                0
            } else {
                let positions = self.program.positions(pc);
                let depth = positions.len().saturating_sub(step.depth);
                depth.min(positions.len() - 1)
            };
            return (None, json!({ "done": true, "index": inner }));
        }
        let ranges = match row {
            Some(row) => vec![row.at.clone()],
            None => vec![],
        };
        go(step, self.leave(pc, step.kind != StepKind::Into, ranges))
    }

    fn task(&self, pc: u32) -> Option<Task> {
        let position = self.ours(pc)?;
        position.scopes[0].resumes.then_some(Task {
            entry: self.program.entry(pc)?,
            file: position.file,
            line: position.line,
        })
    }

    /// The code that finds out where an async function was and whether its line
    /// can go on.
    fn waits(&self, task: Task) -> Vec<Range<u32>> {
        let start = self.program.row(task.entry).map_or(0, |row| row.line);
        let Some(function) = self.program.function(task.entry) else {
            return Vec::new();
        };
        let rows = self.program.rows.iter().filter(|row| {
            function.contains(row.at.start)
                && (!self.is_ours(row.file)
                    || (row.file == task.file && [0, start, task.line].contains(&row.line)))
        });
        let mut out: Vec<Range<u32>> = Vec::new();
        for row in rows {
            match out.last_mut() {
                Some(last) if last.end == row.at.start => last.end = row.at.end,
                _ => out.push(row.at.clone()),
            }
        }
        out
    }

    fn back_to(&self, frame: &Frame, caller: &Frame) -> Go {
        Go::Until {
            address: caller.pc(),
            sp: frame.cfa,
        }
    }

    /// The program is in code that is not the project's. Go to where it is.
    fn outside(&self, step: Step, stack: &[Frame]) -> (Option<Step>, Json) {
        let step = Step {
            settle: true,
            ..step
        };
        let ours = |frame: &&Frame| self.ours(frame.inside()).is_some();
        let next = match stack.iter().skip(1).find(ours) {
            // Back to the project's function that called this.
            Some(caller) => Go::Until {
                address: caller.pc(),
                sp: caller.registers.x[crate::frames::SP],
            },
            // The code that calls `loop` again and again.
            None => {
                let pc = stack[0].pc();
                match (self.program.code(pc), stack.get(1)) {
                    (Some(ranges), _) => self.leave(pc, false, ranges),
                    (None, Some(caller)) => self.back_to(&stack[0], caller),
                    (None, None) => return (None, json!({ "done": true })),
                }
            }
        };
        (Some(step), next.answer())
    }
}
