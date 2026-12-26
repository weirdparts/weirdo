//! Processes and the statements in them.
use crate::{
    Pos, Problem, Result,
    ast::{Assoc, Class, Do, Expr, Id, Kind, Mode, Op, Sensitivity, Source, Stmt, Wave},
    code::*,
    elab::{Binding, Elab, Func, Names, fail, lookup},
    expr::*,
    types::*,
    unit::{Loop, Place, Return},
};
use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

/// The rounds of a loop that Weirdo writes one by one.
const ROUNDS: usize = 4096;

/// A clock edge in a condition, with the rest of the condition.
struct Edge {
    clock: Expr,
    rising: bool,
    rest: Option<Expr>,
}

fn and(a: Option<Expr>, b: Option<Expr>, pos: Pos) -> Option<Expr> {
    match (a, b) {
        (Some(a), Some(b)) => Some(Expr {
            pos,
            kind: Kind::Binary(Op::And, Box::new(a), Box::new(b)),
        }),
        (a, b) => a.or(b),
    }
}

/// The clock edge that a condition waits for.
fn edge(e: &Expr) -> Option<Edge> {
    match &e.kind {
        Kind::Call(name, args) => {
            let (Kind::Name(id) | Kind::Select(_, id)) = &name.kind else {
                return None;
            };
            let rising = match &*id.low {
                "rising_edge" => true,
                "falling_edge" => false,
                _ => return None,
            };
            let [arg] = &args[..] else { return None };
            Some(Edge {
                clock: arg.value.clone(),
                rising,
                rest: None,
            })
        }
        Kind::Binary(Op::And, a, b) => {
            // `clk'event and clk = '1'`
            for (event, level) in [(a, b), (b, a)] {
                if let Kind::Attr(clock, id, None) = &event.kind
                    && &*id.low == "event"
                    && let Kind::Name(clock_id) = &clock.kind
                {
                    let (first, rest) = match &level.kind {
                        Kind::Binary(Op::And, first, rest) => (&**first, Some((**rest).clone())),
                        _ => (&**level, None),
                    };
                    if let Kind::Binary(Op::Eq, x, y) = &first.kind
                        && let Kind::Name(id) = &x.kind
                        && id.low == clock_id.low
                        && let Kind::Char(c @ ('0' | '1')) = y.kind
                    {
                        return Some(Edge {
                            clock: (**clock).clone(),
                            rising: c == '1',
                            rest,
                        });
                    }
                }
            }
            if let Some(found) = edge(a) {
                return Some(Edge {
                    rest: and(found.rest, Some((**b).clone()), e.pos),
                    ..found
                });
            }
            let found = edge(b)?;
            Some(Edge {
                rest: and(Some((**a).clone()), found.rest, e.pos),
                ..found
            })
        }
        _ => None,
    }
}

/// Whether a clock edge is anywhere in these statements.
fn has_edge(list: &[Stmt]) -> bool {
    fn inside(e: &Expr) -> bool {
        match &e.kind {
            Kind::Attr(_, id, _) => &*id.low == "event",
            Kind::Call(name, args) => {
                matches!(&name.kind, Kind::Name(id) if matches!(&*id.low, "rising_edge" | "falling_edge"))
                    || args.iter().any(|a| inside(&a.value))
            }
            Kind::Binary(_, a, b) => inside(a) || inside(b),
            Kind::Unary(_, a) => inside(a),
            _ => false,
        }
    }
    list.iter().any(|stmt| match &stmt.kind {
        Do::If(arms, rest) => {
            arms.iter().any(|(c, body)| inside(c) || has_edge(body))
                || rest.as_ref().is_some_and(|body| has_edge(body))
        }
        Do::Case { arms, .. } => arms.iter().any(|arm| has_edge(&arm.body)),
        Do::For(_, _, body) => has_edge(body),
        Do::While(c, body) => c.as_ref().is_some_and(inside) || has_edge(body),
        _ => false,
    })
}

/// Whether a statement ends the round, the loop or the function it is in.
fn returns(stmt: &Stmt) -> bool {
    any(stmt, &|s| matches!(s.kind, Do::Return(_)))
}

/// Whether an `exit`, or else a `next`, in the body of a loop is for that loop.
fn leaves_loop(body: &[Stmt], loop_name: Option<&str>, exit: bool, own: bool) -> bool {
    let list = |body: &[Stmt], own| leaves_loop(body, loop_name, exit, own);
    body.iter().any(|stmt| match &stmt.kind {
        Do::Exit(label, _) | Do::Next(label, _) => {
            matches!(stmt.kind, Do::Exit(..)) == exit
                && match label {
                    Some(label) => Some(&*label.low) == loop_name,
                    None => own,
                }
        }
        Do::If(arms, rest) => {
            arms.iter().any(|(_, body)| list(body, own))
                || rest.as_ref().is_some_and(|body| list(body, own))
        }
        Do::Case { arms, .. } => arms.iter().any(|arm| list(&arm.body, own)),
        Do::For(_, _, body) | Do::While(_, body) => list(body, false),
        _ => false,
    })
}

fn any(stmt: &Stmt, test: &dyn Fn(&Stmt) -> bool) -> bool {
    let list = |body: &[Stmt]| body.iter().any(|s| any(s, test));
    test(stmt)
        || match &stmt.kind {
            Do::If(arms, rest) => {
                arms.iter().any(|(_, body)| list(body))
                    || rest.as_ref().is_some_and(|body| list(body))
            }
            Do::Case { arms, .. } => arms.iter().any(|arm| list(&arm.body)),
            Do::For(_, _, body) | Do::While(_, body) => list(body),
            _ => false,
        }
}

/// Whether every `return` is the last thing that happens.
fn returns_last(list: &[Stmt]) -> bool {
    let Some((last, before)) = list.split_last() else {
        return true;
    };
    !before.iter().any(returns)
        && match &last.kind {
            Do::If(arms, rest) => {
                arms.iter().all(|(_, body)| returns_last(body))
                    && rest.as_ref().is_none_or(|body| returns_last(body))
            }
            Do::Case { arms, .. } => arms.iter().all(|arm| returns_last(&arm.body)),
            Do::For(..) | Do::While(..) => !returns(last),
            _ => true,
        }
}

impl Elab<'_> {
    // Processes

    pub fn process(
        &mut self,
        to: &Sensitivity,
        body: &[Stmt],
        label: Option<&Id>,
        pos: Pos,
    ) -> Result<()> {
        let body: Vec<Stmt> = body
            .iter()
            .filter(|s| !matches!(s.kind, Do::Null))
            .cloned()
            .collect();
        self.module.place = Place::Process;
        self.module.known.clear();
        let waits = body.iter().any(|s| self.waits(s));
        if let Some(Stmt {
            kind:
                Do::Wait {
                    on,
                    until: Some(until),
                    time: None,
                },
            ..
        }) = body.first()
            && on.is_empty()
            && !body[1..].iter().any(|s| self.waits(s))
            && let Some(found) = edge(until)
        {
            // `wait until rising_edge(clk);` at the start is a clock.
            let clock = self.clock(&found)?;
            self.module.open(pos, format!("always @({clock}) begin"));
            self.under(found.rest.as_ref(), &body[1..])?;
            self.module.close(pos, "end");
            return Ok(());
        }
        if waits {
            if self.hardware {
                return fail(
                    pos,
                    "a circuit can't wait. Use a clock, as in `if rising_edge(clk) then`",
                );
            }
            let name = match label {
                Some(label) => {
                    let name = self.module.name(&label.text);
                    format!(" : {name}")
                }
                None => String::new(),
            };
            let ends = |s: &Stmt| matches!(&s.kind, Do::Wait { on, until: None, time: None } if on.is_empty());
            let (word, body) = match body.split_last() {
                Some((last, before)) if ends(last) => ("initial", before),
                _ => ("always", &body[..]),
            };
            self.module.open(pos, format!("{word} begin{name}"));
            self.stmts(body)?;
            self.module.close(pos, "end");
            return Ok(());
        }
        if matches!(to, Sensitivity::None) {
            return fail(
                pos,
                "this process never waits. Add a list of signals, as in `process (clk)`, or a `wait`",
            );
        }
        if self.clocked(&body, pos)? {
            return Ok(());
        }
        if self.hardware && has_edge(&body) {
            return fail(
                pos,
                "Weirdo can't build this use of a clock. Write `if rising_edge(clk) then ... end if;` around everything in the process, after a reset if it has one",
            );
        }
        self.react(to, &body, pos)
    }

    /// A process that runs when a signal changes.
    fn react(&mut self, to: &Sensitivity, body: &[Stmt], pos: Pos) -> Result<()> {
        self.module.known.clear();
        let before = std::mem::take(&mut self.module.out);
        let depth = std::mem::replace(&mut self.module.depth, 1);
        self.module.reads.push(BTreeMap::new());
        let result = self.stmts(body);
        let reads = self.module.reads.pop().unwrap();
        let lines = std::mem::replace(&mut self.module.out, before);
        self.module.depth = depth;
        result?;
        let mut names: Vec<String> = Vec::new();
        if let Sensitivity::To(list) = to {
            for e in list {
                let value = self.expr(e, None)?;
                names.extend(self.signal_names(&value, e.pos)?);
            }
            let missing: Vec<String> = reads
                .iter()
                .filter(|(name, _)| !names.contains(name))
                .map(|(_, shown)| format!("`{shown}`"))
                .collect();
            if !missing.is_empty() && !has_edge(body) {
                let mut missing = missing;
                missing.dedup();
                let warning = Problem::warning(
                    pos,
                    format!(
                        "this process reads {}, which its list leaves out. A simulation then differs from the circuit. Write `process (all)`",
                        missing.join(", ")
                    ),
                );
                self.warn(warning);
            }
        } else {
            names = reads.keys().cloned().collect();
        }
        let push = |e: &mut Self| {
            for mut line in lines {
                line.depth += depth;
                e.module.out.push(line);
            }
        };
        if self.hardware {
            self.module.open(pos, "always @* begin");
            self.module.depth -= 1;
            push(self);
            self.module.emit(pos, "end");
            return Ok(());
        }
        names.sort();
        names.dedup();
        if names.is_empty() {
            self.module.open(pos, "initial begin");
            self.module.depth -= 1;
            push(self);
            self.module.emit(pos, "end");
            return Ok(());
        }
        self.module.open(pos, "always begin");
        self.module.depth -= 1;
        push(self);
        self.module.depth += 1;
        for (clock, last) in std::mem::take(&mut self.module.edges) {
            self.module.emit(pos, format!("{last} = {clock};"));
        }
        self.module.emit(pos, format!("@({});", names.join(" or ")));
        self.module.close(pos, "end");
        Ok(())
    }

    /// `posedge clk`
    fn clock(&mut self, edge: &Edge) -> Result<String> {
        let clock = self.expr(&edge.clock, None)?;
        if !clock.ty.is_bit() {
            return fail(
                edge.clock.pos,
                format!("a clock is a std_logic, and this is a {}", clock.ty.name()),
            );
        }
        let code = self.code(&clock, edge.clock.pos)?;
        let edge = if edge.rising { "posedge" } else { "negedge" };
        Ok(format!("{edge} {}", code.text))
    }

    fn under(&mut self, condition: Option<&Expr>, body: &[Stmt]) -> Result<()> {
        let Some(condition) = condition else {
            return self.stmts(body);
        };
        let value = self.condition(condition)?;
        let code = self.code(&value, condition.pos)?;
        self.module
            .open(condition.pos, format!("if ({}) begin", code.text));
        self.maybe(|e| e.stmts(body))?;
        self.module.close(condition.pos, "end");
        Ok(())
    }

    /// Write statements that may not run.
    fn maybe<T>(&mut self, write: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let before = self.module.known.clone();
        let out = write(self);
        self.module.merge(&before);
        out
    }

    /// Registers: `if rising_edge(clk)`, after a reset if there is one.
    /// Returns whether the process is of this kind.
    fn clocked(&mut self, body: &[Stmt], pos: Pos) -> Result<bool> {
        // What comes after the registers only passes their variables on.
        let count = body
            .iter()
            .take_while(|s| {
                matches!(&s.kind, Do::If(arms, None) if arms.iter().any(|(c, _)| edge(c).is_some()))
            })
            .count();
        if count == 0 || has_edge(&body[count..]) {
            return Ok(false);
        }
        for stmt in &body[..count] {
            let Do::If(arms, _) = &stmt.kind else {
                unreachable!()
            };
            let last = arms.len() - 1;
            let only = arms[..last].iter().all(|(c, _)| edge(c).is_none())
                && edge(&arms[last].0).is_some()
                && !arms.iter().any(|(_, body)| has_edge(body));
            if !only {
                return Ok(false);
            }
        }
        for stmt in &body[..count] {
            let Do::If(arms, _) = &stmt.kind else {
                unreachable!()
            };
            let (condition, inner) = arms.last().unwrap();
            let found = edge(condition).unwrap();
            let mut events = vec![self.clock(&found)?];
            let mut resets = Vec::new();
            self.module.known.clear();
            for (condition, _) in &arms[..arms.len() - 1] {
                let value = self.condition(condition)?;
                let (event, text) = self.reset(condition, &value)?;
                events.push(event);
                resets.push(text);
            }
            self.module
                .open(pos, format!("always @({}) begin", events.join(" or ")));
            self.module.writes = self.hardware.then(Vec::new);
            if resets.is_empty() {
                self.under(found.rest.as_ref(), inner)?;
            } else {
                for (n, ((_, body), text)) in arms.iter().zip(&resets).enumerate() {
                    let word = if n == 0 { "if" } else { "end else if" };
                    self.module
                        .open(arms[n].0.pos, format!("{word} ({text}) begin"));
                    self.module.known.clear();
                    self.stmts(body)?;
                    self.module.depth -= 1;
                }
                self.module.open(condition.pos, "end else begin");
                self.module.known.clear();
                self.under(found.rest.as_ref(), inner)?;
                self.module.close(condition.pos, "end");
            }
            for write in self.module.writes.take().into_iter().flatten() {
                if let Some([on, to, value]) = write.passed {
                    self.module
                        .emit(pos, format!("{on} = 1'b0; {to} = 'x; {value} = 'x;"));
                }
            }
            self.module.close(pos, "end");
        }
        let rest = &body[count..];
        if !rest.is_empty() {
            // Variables aren't signals, so the simulator has to watch them.
            let list: Vec<Stmt> = rest.to_vec();
            self.follow(&list, pos)?;
        }
        Ok(true)
    }

    /// Statements after the registers of a process: `q <= count;`
    fn follow(&mut self, body: &[Stmt], pos: Pos) -> Result<()> {
        self.module.follow = true;
        let result = self.react(&Sensitivity::All, body, pos);
        self.module.follow = false;
        result
    }

    /// The edge at which a reset begins, and its condition.
    fn reset(&mut self, e: &Expr, value: &Ex) -> Result<(String, String)> {
        let code = self.code(value, e.pos)?;
        if let Kind::Binary(Op::Eq, x, y) = &e.kind
            && let Kind::Char(c @ ('0' | '1')) = y.kind
        {
            let signal = self.expr(x, None)?;
            if let V::Ref(place) = &signal.v
                && place.index.is_empty()
            {
                let name = self.code(&signal, e.pos)?.text;
                return Ok(match c {
                    '1' => (format!("posedge {name}"), name),
                    _ => (format!("negedge {name}"), format!("!{name}")),
                });
            }
        }
        if code.is_name() {
            return Ok((format!("posedge {}", code.text), code.text));
        }
        if let Some(name) = code.text.strip_prefix('!')
            && Code::one(name).is_name()
        {
            return Ok((format!("negedge {name}"), code.text));
        }
        // Something calculated needs a wire of its own.
        let name = self.module.name("reset");
        self.module
            .blocks
            .last_mut()
            .unwrap()
            .declared
            .push(crate::unit::Line {
                depth: 0,
                text: format!("wire {name};"),
                pos: e.pos,
            });
        self.module
            .emit(e.pos, format!("assign {name} = {};", code.text));
        Ok((format!("posedge {name}"), name))
    }

    /// `rising_edge(clk)` in the middle of a process: whether the clock was
    /// different when the process last ran.
    pub fn edge_now(&mut self, clock: &Ex, rising: bool, pos: Pos) -> Result<Ex> {
        if self.hardware {
            return fail(
                pos,
                "Weirdo can't build this use of a clock. Write `if rising_edge(clk) then` around everything in the process",
            );
        }
        if !self.module.in_process() {
            return fail(pos, "a clock edge belongs in a process");
        }
        let code = self.code(clock, pos)?.text;
        let last = match self.module.edges.get(&code) {
            Some(last) => last.clone(),
            None => {
                let name = self.module.name(&format!("{code}_before"));
                self.module
                    .blocks
                    .last_mut()
                    .unwrap()
                    .declared
                    .push(crate::unit::Line {
                        depth: 0,
                        text: format!("logic {name};"),
                        pos,
                    });
                self.module.edges.insert(code.clone(), name.clone());
                name
            }
        };
        let (from, to) = if rising { (0, 1) } else { (1, 0) };
        Ok(Ex::code(
            self.std.boolean.clone(),
            Code::new(
                format!("{last} === 1'b{from} && {code} === 1'b{to}"),
                order::BOTH,
            ),
        ))
    }

    /// Whether a statement, or a procedure that it calls, waits.
    fn waits(&mut self, stmt: &Stmt) -> bool {
        let mut calls = Vec::new();
        fn collect(stmt: &Stmt, calls: &mut Vec<Expr>) -> bool {
            let mut list = |body: &[Stmt]| {
                let mut found = false;
                for s in body {
                    found |= collect(s, calls);
                }
                found
            };
            match &stmt.kind {
                Do::Wait { .. } => true,
                Do::Call(e) => {
                    calls.push(e.clone());
                    false
                }
                Do::If(arms, rest) => {
                    let mut found = false;
                    for (_, body) in arms {
                        found |= list(body);
                    }
                    if let Some(body) = rest {
                        found |= list(body);
                    }
                    found
                }
                Do::Case { arms, .. } => {
                    let mut found = false;
                    for arm in arms {
                        found |= list(&arm.body);
                    }
                    found
                }
                Do::For(_, _, body) | Do::While(_, body) => list(body),
                _ => false,
            }
        }
        if collect(stmt, &mut calls) {
            return true;
        }
        for call in calls {
            let name = match &call.kind {
                Kind::Call(name, _) => (**name).clone(),
                _ => call.clone(),
            };
            let id = match &name.kind {
                Kind::Name(id) => id.clone(),
                _ => continue,
            };
            for binding in lookup(&self.scope, &id.low) {
                if let Binding::Function(func) = binding
                    && func.ast.procedure
                    && let Some((body, scope)) = func.body.borrow().clone()
                {
                    if self.depth > 100 {
                        return false;
                    }
                    self.depth += 1;
                    let before = std::mem::replace(&mut self.scope, scope);
                    let found = body
                        .body
                        .as_ref()
                        .is_some_and(|(_, body)| body.iter().any(|s| self.waits(s)));
                    self.scope = before;
                    self.depth -= 1;
                    if found {
                        return true;
                    }
                }
            }
        }
        false
    }

    // Statements

    /// The flags that stop what follows `stmt`, if it sets any.
    fn flags(&self, stmt: &Stmt) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(Return {
            flag: Some(flag), ..
        }) = self.module.returns.last()
            && returns(stmt)
        {
            out.push(flag.clone());
        }
        // `exit` in a loop inside this statement is about that loop, unless
        // it names another one.
        fn jumps(stmt: &Stmt, inner: usize, out: &mut Vec<(Option<Rc<str>>, bool, usize)>) {
            let mut list = |body: &[Stmt], inner| {
                for s in body {
                    jumps(s, inner, out);
                }
            };
            match &stmt.kind {
                Do::Exit(label, _) => {
                    out.push((label.as_ref().map(|l| l.low.clone()), true, inner));
                }
                Do::Next(label, _) => {
                    out.push((label.as_ref().map(|l| l.low.clone()), false, inner));
                }
                Do::If(arms, rest) => {
                    for (_, body) in arms {
                        list(body, inner);
                    }
                    if let Some(body) = rest {
                        list(body, inner);
                    }
                }
                Do::Case { arms, .. } => {
                    for arm in arms {
                        list(&arm.body, inner);
                    }
                }
                Do::For(_, _, body) | Do::While(_, body) => list(body, inner + 1),
                _ => (),
            }
        }
        let mut found = Vec::new();
        jumps(stmt, 0, &mut found);
        for (label, exit, inner) in found {
            let target = match &label {
                Some(label) => self
                    .module
                    .loops
                    .iter()
                    .rev()
                    .find(|l| l.label.as_ref() == Some(label)),
                None if inner == 0 => self.module.loops.last(),
                None => None,
            };
            if let Some(target) = target {
                let flag = if exit { &target.exit } else { &target.skip };
                if let Some(flag) = flag
                    && !out.contains(flag)
                {
                    out.push(flag.clone());
                }
            }
        }
        out
    }

    pub fn stmts(&mut self, list: &[Stmt]) -> Result<()> {
        for (n, stmt) in list.iter().enumerate() {
            self.stmt(stmt)?;
            let flags = self.flags(stmt);
            if !flags.is_empty() && n + 1 < list.len() {
                let test = match &flags[..] {
                    [one] => format!("!{one}"),
                    flags => format!("!({})", flags.join(" || ")),
                };
                let pos = list[n + 1].pos;
                self.module.open(pos, format!("if ({test}) begin"));
                self.maybe(|e| e.stmts(&list[n + 1..]))?;
                self.module.close(pos, "end");
                return Ok(());
            }
        }
        Ok(())
    }

    /// The body of a function that becomes one in Verilog.
    pub fn function_body(&mut self, body: &[Stmt]) -> Result<()> {
        if !returns_last(body) {
            let id = Id::new("returned", body[0].pos);
            let ty = self.std.boolean.clone();
            let flag = self.local(&id, ty)?;
            let name = self.quiet(&flag)?;
            self.module.emit(body[0].pos, format!("{name} = 1'b0;"));
            self.module.returns.last_mut().unwrap().flag = Some(name);
        }
        self.stmts(body)
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<()> {
        let pos = stmt.pos;
        match &stmt.kind {
            Do::Null => Ok(()),
            Do::Signal(..) | Do::Variable(..) => {
                let guards = (!self.hardware).then(Vec::new);
                let before = std::mem::replace(&mut self.guards, guards);
                let out = self.assignment(stmt);
                self.guards = before;
                out
            }
            Do::If(arms, rest) => {
                let mut open = false;
                let before = self.module.known.clone();
                let mut after: Vec<HashMap<usize, Value>> = Vec::new();
                for (condition, body) in arms {
                    after.extend(
                        open.then(|| std::mem::replace(&mut self.module.known, before.clone())),
                    );
                    let value = self.condition(condition)?;
                    if let Some(known) = value.value() {
                        if !known.is_true() {
                            continue;
                        }
                        // The last branch, whatever follows.
                        if open {
                            self.module.depth -= 1;
                            self.module.open(condition.pos, "end else begin");
                            self.stmts(body)?;
                            self.module.close(pos, "end");
                            for other in &after {
                                self.module.merge(other);
                            }
                        } else {
                            self.stmts(body)?;
                        }
                        return Ok(());
                    }
                    let code = self.code(&value, condition.pos)?;
                    if open {
                        self.module.depth -= 1;
                        self.module
                            .open(condition.pos, format!("end else if ({}) begin", code.text));
                    } else {
                        self.module
                            .open(condition.pos, format!("if ({}) begin", code.text));
                        open = true;
                    }
                    self.stmts(body)?;
                }
                after.extend(open.then(|| std::mem::replace(&mut self.module.known, before)));
                match rest {
                    Some(body) if open => {
                        self.module.depth -= 1;
                        let at = body.first().map_or(pos, |s| s.pos);
                        self.module.open(at, "end else begin");
                        self.stmts(body)?;
                        self.module.close(pos, "end");
                    }
                    Some(body) => self.stmts(body)?,
                    None if open => self.module.close(pos, "end"),
                    None => (),
                }
                for other in &after {
                    self.module.merge(other);
                }
                Ok(())
            }
            Do::Case { on, matching, arms } => self.case(on, *matching, arms, pos),
            Do::For(id, range, body) => self.for_loop(stmt.label.as_ref(), id, range, body, pos),
            Do::While(condition, body) => {
                self.while_loop(stmt.label.as_ref(), condition.as_ref(), body, pos)
            }
            Do::Exit(label, condition) | Do::Next(label, condition) => {
                let exit = matches!(stmt.kind, Do::Exit(..));
                let target = match label {
                    Some(label) => self
                        .module
                        .loops
                        .iter()
                        .rev()
                        .find(|l| l.label.as_ref() == Some(&label.low)),
                    None => self.module.loops.last(),
                };
                let Some(target) = target else {
                    return fail(pos, "this isn't in a loop");
                };
                let flag = if exit { &target.exit } else { &target.skip };
                let flag = flag.clone().unwrap_or_default();
                match condition {
                    Some(condition) => {
                        let value = self.condition(condition)?;
                        match value.value() {
                            Some(known) if !known.is_true() => return Ok(()),
                            Some(_) => self.module.emit(pos, format!("{flag} = 1'b1;")),
                            None => {
                                let code = self.code(&value, condition.pos)?;
                                self.module
                                    .emit(pos, format!("if ({}) {flag} = 1'b1;", code.text));
                            }
                        }
                    }
                    None => self.module.emit(pos, format!("{flag} = 1'b1;")),
                }
                Ok(())
            }
            Do::Return(value) => {
                let Some(target) = self.module.returns.last() else {
                    return fail(pos, "a process has no `return`");
                };
                let (name, want, flag) = (
                    target.name.clone(),
                    target.want.clone(),
                    target.flag.clone(),
                );
                let found = target.found.clone();
                match (value, want) {
                    (Some(value), Some(want)) => {
                        let ty = found.clone().unwrap_or(want.clone());
                        let result = self.expr(value, Some(&ty))?;
                        let mut result = self.fit(result, &ty, value.pos)?;
                        if found.is_none() {
                            let known = ty.width().is_some() || !matches!(ty, Ty::Array(_));
                            let ty = match (known, result.ty.len()) {
                                (true, _) => ty,
                                (false, Some(len)) if !ty.is_text() => result.ty.with_len(len),
                                _ => ty,
                            };
                            if !ty.is_text() {
                                result.ty = match (&result.ty, &ty) {
                                    (Ty::Int(..), _) => result.ty,
                                    _ => ty.clone(),
                                };
                            }
                            self.module.returns.last_mut().unwrap().found = Some(ty);
                        }
                        let code = match (&result.ty, &self.module.returns.last().unwrap().found) {
                            (Ty::Int(..), Some(Ty::Int(_, lo, hi))) => {
                                let bits = int_bits(*lo, *hi).0;
                                self.widen(&result, bits, value.pos)?
                            }
                            _ => self.code(&result, value.pos)?,
                        };
                        self.module.emit(pos, format!("{name} = {};", code.text));
                    }
                    (None, None) => (),
                    (Some(_), None) => return fail(pos, "a procedure returns no value"),
                    (None, Some(_)) => return fail(pos, "this function returns a value"),
                }
                if let Some(flag) = flag {
                    self.module.emit(pos, format!("{flag} = 1'b1;"));
                }
                Ok(())
            }
            Do::Wait { on, until, time } => self.wait(on, until.as_ref(), time.as_ref(), pos),
            Do::Assert {
                condition,
                message,
                severity,
            } => self.assertion(condition.as_ref(), message.as_ref(), severity.as_ref(), pos),
            Do::Call(e) => self.call_procedure(e, pos),
        }
    }

    fn assignment(&mut self, stmt: &Stmt) -> Result<()> {
        let pos = stmt.pos;
        match &stmt.kind {
            Do::Signal(target, source) => self.signal(target, source, pos),
            Do::Variable(target, source) => {
                if let Kind::Aggregate(list) = &target.kind {
                    let mut targets = Vec::new();
                    for item in list.iter() {
                        targets.push(self.target(&item.value, false)?);
                    }
                    let ty = self.joined_type(&targets, target.pos)?;
                    let value = self.source(source, &ty, pos)?;
                    let right = self.code(&value, pos)?;
                    let mut left = Vec::new();
                    for target in &targets {
                        left.push(self.quiet(target)?);
                    }
                    self.module
                        .emit(pos, format!("{{{}}} = {};", left.join(", "), right.text));
                    return Ok(());
                }
                let known = self.module.known.clone();
                let place = self.target(target, false)?;
                self.module.known = known;
                if let Source::When(list) = source
                    && list.last().is_some_and(|(_, c)| c.is_some())
                {
                    return self.choose(target, list, pos, false);
                }
                let value = self.source(source, &place.ty, pos)?;
                self.assign(&place, &value, "=", pos)
            }
            _ => Ok(()),
        }
    }

    /// The value of an assignment without a delay.
    pub fn source(&mut self, source: &Source, ty: &Ty, pos: Pos) -> Result<Ex> {
        let one = |waves: &[Wave]| -> Result<Expr> {
            match waves.first() {
                Some(wave) => Ok(wave.value.clone()),
                None => fail(pos, "Weirdo doesn't support `unaffected` here"),
            }
        };
        match source {
            Source::When(list) => {
                let Some(((waves, condition), rest)) = list.split_first() else {
                    return fail(pos, "this needs a value");
                };
                let value = one(waves)?;
                let Some(condition) = condition else {
                    return self.value(&value, ty);
                };
                let test = self.condition(condition)?;
                if let Some(known) = test.value() {
                    return match known.is_true() {
                        true => self.value(&value, ty),
                        false => self.source(&Source::When(rest.to_vec()), ty, pos),
                    };
                }
                let guard = self.code(&test, condition.pos)?;
                self.guard(Some(guard.within(order::UNARY)));
                let a = self.value(&value, ty)?;
                self.guard(None);
                self.guard(Some(format!("!{}", guard.within(order::UNARY))));
                let b = self.source(&Source::When(rest.to_vec()), ty, pos)?;
                self.guard(None);
                let out = self.pick(&test, a, b, pos)?;
                Ok(Ex {
                    ty: ty.clone(),
                    ..out
                }
                .limited(ty))
            }
            Source::Select { on, matching, arms } => {
                self.guards = None;
                let select = self.expr(on, None)?;
                let mut out: Option<Ex> = None;
                for (waves, choices) in arms.iter().rev() {
                    let value = self.value(&one(waves)?, ty)?;
                    let Some(rest) = out else {
                        // The last choice takes everything that is left.
                        self.test(&select, choices, *matching)?;
                        out = Some(value);
                        continue;
                    };
                    out = Some(match self.test(&select, choices, *matching)? {
                        Some(test) => self.pick(&test, value, rest, pos)?.limited(ty),
                        None => value,
                    });
                }
                match out {
                    Some(out) => Ok(out),
                    None => fail(pos, "this needs a value"),
                }
            }
        }
    }

    /// Add a condition for the values that follow, or remove the last one.
    fn guard(&mut self, test: Option<String>) {
        match (&mut self.guards, test) {
            (Some(guards), Some(test)) => guards.push(test),
            (Some(guards), None) => drop(guards.pop()),
            (None, _) => (),
        }
    }

    /// Whether `value` is one of the choices. Nothing for `others`.
    fn test(&mut self, value: &Ex, choices: &[Expr], matching: bool) -> Result<Option<Ex>> {
        let mut out: Option<Ex> = None;
        for choice in choices {
            if matches!(choice.kind, Kind::Others) {
                return Ok(None);
            }
            let test = if self.is_range(choice) {
                let (bound, _) = self.fixed(choice)?;
                let (lo, hi) = (bound.left.min(bound.right), bound.left.max(bound.right));
                let number = match &value.ty {
                    Ty::Enum(def, ..) => Ex {
                        ty: self.int(0, def.literals.len() as i64 - 1),
                        v: V::Code(self.code(value, choice.pos)?),
                    },
                    _ => value.clone(),
                };
                let (lo, hi) = (self.known_int(lo), self.known_int(hi));
                let a = self.compare(Op::Ge, number.clone(), lo, choice.pos)?;
                let b = self.compare(Op::Le, number, hi, choice.pos)?;
                self.operate(Op::And, a, b, choice.pos)?
            } else {
                let known = self.constant(choice, Some(&value.ty))?;
                let known = Ex::known(value.ty.clone(), known);
                self.check_choice(&known, value, choice)?;
                match matching {
                    true => match self.wild(Op::Eq, value, &known, choice.pos)? {
                        Some(test) => test,
                        None => self.compare(Op::Eq, value.clone(), known, choice.pos)?,
                    },
                    false => self.compare(Op::Eq, value.clone(), known, choice.pos)?,
                }
            };
            out = Some(match out {
                Some(before) => self.operate(Op::Or, before, test, choice.pos)?,
                None => test,
            });
        }
        Ok(out)
    }

    fn check_choice(&mut self, choice: &Ex, value: &Ex, e: &Expr) -> Result<()> {
        if let (Some(V::Known(known)), Some(len)) = (Some(&choice.v), value.ty.len()) {
            let own = known.items().len();
            if value.ty.is_bits() && own != len {
                return fail(
                    e.pos,
                    format!("this has {own} bits, and the value has {len}"),
                );
            }
        }
        Ok(())
    }

    fn delay(&mut self, wave: &Wave) -> Result<String> {
        let Some(after) = &wave.after else {
            return Ok(String::new());
        };
        if self.hardware {
            let warning = Problem::warning(after.pos, "the circuit doesn't wait for `after`");
            self.warn(warning);
            return Ok(String::new());
        }
        let time = self.time(after)?;
        Ok(format!("#{time} "))
    }

    /// A time as Verilog takes it after `#`, in nanoseconds.
    fn time(&mut self, e: &Expr) -> Result<String> {
        let value = self.expr(e, Some(&Ty::Time))?;
        if !matches!(value.ty, Ty::Time) {
            return fail(
                e.pos,
                format!("expected a time, such as 10 ns, found {}", value.ty.name()),
            );
        }
        if let Some(known) = value.value() {
            let fs = known.int();
            return Ok(match fs % 1_000_000 {
                0 => format!("{}", fs / 1_000_000),
                _ => format!("{}", fs as f64 / 1e6),
            });
        }
        let code = self.code(&value, e.pos)?;
        Ok(format!("({} / 1000.0)", code.within(order::TIMES)))
    }

    fn signal(&mut self, target: &Expr, source: &Source, pos: Pos) -> Result<()> {
        if let Kind::Aggregate(_) = &target.kind {
            let targets = self.targets(target)?;
            let ty = self.joined_type(&targets, target.pos)?;
            let value = self.source(source, &ty, pos)?;
            // Each target takes its own part.
            let mut at = 0;
            let len = ty.len().unwrap_or(0);
            for target in &targets {
                let own = target.ty.len().unwrap_or(1);
                let part = if target.ty.array().is_some() {
                    let list = self.without(&value, at, pos)?;
                    let bound = list.ty.bound().unwrap();
                    let span = crate::elab::Span {
                        left: self.known_int(bound.left),
                        right: self.known_int(bound.index(own - 1)),
                        down: bound.down,
                    };
                    self.slice(&list, span, pos)?
                } else {
                    self.nth(&value, at, pos)?
                };
                at += own;
                self.assign(target, &part, "<=", pos)?;
            }
            debug_assert!(at == len);
            return Ok(());
        }
        let place = self.target(target, true)?;
        match source {
            Source::When(list) => {
                let simple = list
                    .iter()
                    .all(|(waves, _)| matches!(&waves[..], [w] if w.after.is_none()));
                if list.last().is_some_and(|(_, c)| c.is_some())
                    || !simple && (list.len() > 1 || self.hardware && list[0].0.is_empty())
                {
                    return self.choose(target, list, pos, true);
                }
                if simple {
                    let value = self.source(source, &place.ty, pos)?;
                    return self.assign(&place, &value, "<=", pos);
                }
                self.waves(&place, &list[0].0, pos)
            }
            Source::Select { arms, .. } => {
                let simple = arms
                    .iter()
                    .all(|(waves, _)| matches!(&waves[..], [w] if w.after.is_none()));
                if !simple {
                    return fail(pos, "Weirdo doesn't support `after` with `select`");
                }
                let value = self.source(source, &place.ty, pos)?;
                self.assign(&place, &value, "<=", pos)
            }
        }
    }

    fn waves(&mut self, place: &Ex, waves: &[Wave], pos: Pos) -> Result<()> {
        for wave in waves {
            let value = self.value(&wave.value, &place.ty)?;
            let delay = self.delay(wave)?;
            self.assign_after(place, &value, "<=", &delay, pos)?;
            if self.hardware {
                break;
            }
        }
        Ok(())
    }

    /// `x <= a when c;`, which keeps its value otherwise.
    fn choose(
        &mut self,
        target: &Expr,
        list: &[(Vec<Wave>, Option<Expr>)],
        pos: Pos,
        signal: bool,
    ) -> Result<()> {
        let place = self.target(target, signal)?;
        let mut open = false;
        let before = self.module.known.clone();
        for (waves, condition) in list {
            match condition {
                Some(condition) => {
                    let value = self.condition(condition)?;
                    let code = self.code(&value, condition.pos)?;
                    let head = match open {
                        true => {
                            self.module.depth -= 1;
                            format!("end else if ({}) begin", code.text)
                        }
                        false => format!("if ({}) begin", code.text),
                    };
                    self.module.open(condition.pos, head);
                    open = true;
                }
                None if open => {
                    self.module.depth -= 1;
                    self.module.open(pos, "end else begin");
                }
                None => (),
            }
            match signal {
                true => self.waves(&place, waves, pos)?,
                false => {
                    if let Some(wave) = waves.first() {
                        let value = self.value(&wave.value, &place.ty)?;
                        self.assign(&place, &value, "=", pos)?;
                    }
                }
            }
        }
        if open {
            self.module.close(pos, "end");
        }
        self.module.merge(&before);
        Ok(())
    }

    fn case(
        &mut self,
        on: &Expr,
        matching: bool,
        arms: &[crate::ast::Arm],
        pos: Pos,
    ) -> Result<()> {
        let value = self.expr(on, None)?;
        if let Some(known) = value.value() {
            for arm in arms {
                if self.chosen(&value.ty, &known, &arm.choices)? {
                    return self.stmts(&arm.body);
                }
            }
            return Ok(());
        }
        // Whether the choices are all of the values there are
        let mut seen: Vec<Value> = Vec::new();
        let mut others = false;
        let mut labels: Vec<Vec<String>> = Vec::new();
        for arm in arms {
            let mut list = Vec::new();
            for choice in &arm.choices {
                if matches!(choice.kind, Kind::Others) {
                    others = true;
                    list.push("default".to_owned());
                    continue;
                }
                let mut add = |e: &mut Self, known: Value| -> Result<()> {
                    if seen.contains(&known) {
                        return fail(choice.pos, "an earlier choice has this value");
                    }
                    let text = if let Ty::Int(_, lo, hi) = &value.ty {
                        let bits = int_bits(*lo, *hi).0;
                        if known.int() < *lo || known.int() > *hi {
                            return fail(
                                choice.pos,
                                format!("the value is from {lo} to {hi}, never {}", known.int()),
                            );
                        }
                        let number = Ex::known(value.ty.clone(), known.clone());
                        e.widen(&number, bits, choice.pos)?.text
                    } else if matching && value.ty.is_bits() {
                        let mut bits = String::new();
                        for item in known.items() {
                            match item {
                                Value::Enum(8) => bits.push('?'),
                                other => other.bits(&e.std.logic.clone(), &mut bits),
                            }
                        }
                        format!("{}'b{bits}", bits.len())
                    } else {
                        e.literal(&value.ty, &known, choice.pos)?.text
                    };
                    seen.push(known);
                    list.push(text);
                    Ok(())
                };
                if self.is_range(choice) {
                    let (bound, _) = self.fixed(choice)?;
                    if bound.len() > ROUNDS {
                        return fail(
                            choice.pos,
                            format!("this has more than {ROUNDS} values. Use `if`"),
                        );
                    }
                    for n in 0..bound.len() {
                        let index = bound.index(n);
                        let known = match &value.ty {
                            Ty::Enum(..) => Value::Enum(index as u32),
                            _ => Value::Int(index),
                        };
                        add(self, known)?;
                    }
                } else {
                    let known = self.constant(choice, Some(&value.ty))?;
                    let found = Ex::known(value.ty.clone(), known.clone());
                    self.check_choice(&found, &value, choice)?;
                    add(self, known)?;
                }
            }
            labels.push(list);
        }
        if !others {
            let all = match &value.ty {
                Ty::Enum(_, lo, hi) => Some((hi - lo) as u64 + 1),
                Ty::Int(_, lo, hi) => Some((hi - lo) as u64 + 1),
                _ => None,
            };
            if all != Some(seen.len() as u64) && !matching {
                let missing = match &value.ty {
                    Ty::Enum(def, ..) if def.kind == EnumKind::Own => {
                        let list: Vec<&str> = def
                            .literals
                            .iter()
                            .enumerate()
                            .filter(|(n, _)| !seen.contains(&Value::Enum(*n as u32)))
                            .map(|(_, l)| &*l.text)
                            .collect();
                        format!("add {}", list.join(", "))
                    }
                    _ => "add `when others =>`".to_owned(),
                };
                return fail(pos, format!("this `case` leaves values out: {missing}"));
            }
            // The tools don't know that nothing else can happen.
            if let Some(last) = labels.last_mut()
                && !matching
            {
                *last = vec!["default".into()];
            }
        }
        let code = match &value.ty {
            Ty::Int(_, lo, hi) => {
                let bits = int_bits(*lo, *hi).0;
                self.widen(&value, bits, pos)?
            }
            _ => self.code(&value, pos)?,
        };
        let word = if matching { "casez" } else { "case" };
        self.module.open(pos, format!("{word} ({})", code.text));
        let before = self.module.known.clone();
        let mut after: Vec<HashMap<usize, Value>> = Vec::new();
        for (arm, labels) in arms.iter().zip(labels) {
            let at = arm.choices.first().map_or(pos, |c| c.pos);
            let label = match labels.iter().any(|l| l == "default") {
                true => "default".to_owned(),
                false => labels.join(", "),
            };
            self.module.open(at, format!("{label}: begin"));
            self.stmts(&arm.body)?;
            after.push(std::mem::replace(&mut self.module.known, before.clone()));
            self.module.close(at, "end");
        }
        if let Some(last) = after.pop() {
            self.module.known = last;
        }
        for other in &after {
            self.module.merge(other);
        }
        if matching {
            self.module.merge(&before);
        }
        self.module.close(pos, "endcase");
        Ok(())
    }

    fn flag(&mut self, name: &str, pos: Pos) -> Result<String> {
        let ty = self.std.boolean.clone();
        // Loops inside each other need flags of their own.
        let id = Id::new(&format!("{name}_{}", self.module.loops.len() + 1), pos);
        let flag = self.local(&id, ty)?;
        self.quiet(&flag)
    }

    /// Get ready for the `exit` and `next` in a loop.
    fn enter_loop(&mut self, label: Option<&Id>, body: &[Stmt], pos: Pos) -> Result<()> {
        let name = label.map(|l| &*l.low);
        let exit = match leaves_loop(body, name, true, true) {
            true => Some(self.flag("done", pos)?),
            false => None,
        };
        let skip = match leaves_loop(body, name, false, true) {
            true => Some(self.flag("skip", pos)?),
            false => None,
        };
        if let Some(exit) = &exit {
            self.module.emit(pos, format!("{exit} = 1'b0;"));
        }
        self.module.loops.push(Loop {
            label: label.map(|l| l.low.clone()),
            skip,
            exit,
        });
        Ok(())
    }

    /// One round, which only happens if nothing ended the loop.
    fn round(&mut self, body: &[Stmt], pos: Pos) -> Result<()> {
        let mut stops: Vec<String> = Vec::new();
        for level in &self.module.loops {
            stops.extend(level.exit.clone());
        }
        // `next` of a loop around this one ends this one too.
        let count = self.module.loops.len();
        let named = body
            .iter()
            .any(|s| any(s, &|s| matches!(&s.kind, Do::Next(Some(_), _))));
        if named {
            for level in &self.module.loops[..count - 1] {
                stops.extend(level.skip.clone());
            }
        }
        if let Some(Return {
            flag: Some(flag), ..
        }) = self.module.returns.last()
            && body.iter().any(returns)
        {
            stops.push(flag.clone());
        }
        let mine = self.module.loops.last().unwrap();
        let relevant = body.iter().any(|s| {
            any(s, &|s| {
                matches!(s.kind, Do::Exit(..) | Do::Next(Some(_), _))
            })
        });
        let skip = mine.skip.clone();
        if !relevant {
            stops.retain(|s| {
                self.module
                    .returns
                    .last()
                    .is_some_and(|r| r.flag.as_ref() == Some(s))
            });
        }
        let guarded = !stops.is_empty();
        if guarded {
            let test = match &stops[..] {
                [one] => format!("!{one}"),
                stops => format!("!({})", stops.join(" || ")),
            };
            self.module.open(pos, format!("if ({test}) begin"));
        }
        if let Some(skip) = skip {
            self.module.emit(pos, format!("{skip} = 1'b0;"));
        }
        if guarded {
            self.maybe(|e| e.stmts(body))?;
            self.module.close(pos, "end");
            return Ok(());
        }
        self.stmts(body)
    }

    fn for_loop(
        &mut self,
        label: Option<&Id>,
        id: &Id,
        range: &Expr,
        body: &[Stmt],
        pos: Pos,
    ) -> Result<()> {
        let span = self.span(range)?;
        let known = match (span.left.value(), span.right.value()) {
            (Some(left), Some(right)) => Some(Bound {
                left: left.int(),
                right: right.int(),
                down: span.down,
            }),
            _ => None,
        };
        if known.is_some_and(|b| b.len() == 0) {
            return Ok(());
        }
        if known.is_none() && self.hardware {
            return Err(Problem::unknown(
                range.pos,
                "a circuit needs a range that is known when it is built. Use `exit when`",
            ));
        }
        self.enter_loop(label, body, pos)?;
        let numbers = matches!(span.left.ty, Ty::Int(..));
        let start = self.module.out.len();
        let depth = self.module.depth;
        let loops = self.module.loops.len();
        let mut result = Err(Problem::unknown(pos, "this loop has no numbers"));
        let before = self.module.known.clone();
        if numbers {
            self.changing(body);
            result = self.maybe(|e| e.counted(id, &span, body, pos));
        }
        if let Err(problem) = &result
            && problem.unknown
            && let Some(bound) = known
        {
            // Something in the loop needs the number in each round.
            self.module.out.truncate(start);
            self.module.depth = depth;
            self.module.loops.truncate(loops);
            self.module.known = before;
            if bound.len() > ROUNDS {
                self.module.loops.pop();
                return result;
            }
            result = Ok(());
            for n in 0..bound.len() {
                let index = bound.index(n);
                let value = match &span.left.ty {
                    ty @ Ty::Enum(..) => Ex::known(ty.clone(), Value::Enum(index as u32)),
                    _ => self.known_int(index),
                };
                let scope = Names::inside(&self.scope.clone());
                scope.set(&id.low, Binding::Value(value));
                result = self.inside(scope, |e| e.round(body, pos));
                if result.is_err() {
                    break;
                }
            }
        }
        self.module.loops.pop();
        result
    }

    /// Forget the variables that a loop changes.
    fn changing(&mut self, body: &[Stmt]) {
        let mut list = Vec::new();
        fn collect<'s>(body: &'s [Stmt], list: &mut Vec<Option<&'s Expr>>) {
            for stmt in body {
                match &stmt.kind {
                    Do::Variable(target, _) => list.push(Some(target)),
                    Do::Call(_) => list.push(None),
                    Do::If(arms, rest) => {
                        arms.iter().for_each(|(_, body)| collect(body, list));
                        if let Some(body) = rest {
                            collect(body, list);
                        }
                    }
                    Do::Case { arms, .. } => arms.iter().for_each(|arm| collect(&arm.body, list)),
                    Do::For(_, _, body) | Do::While(_, body) => collect(body, list),
                    _ => (),
                }
            }
        }
        collect(body, &mut list);
        for target in list {
            let found = match target.map(|e| &e.kind) {
                Some(Kind::Name(id)) => match lookup(&self.scope, &id.low).first() {
                    Some(Binding::Value(Ex {
                        v: V::Ref(place), ..
                    })) => Some(place.obj.id),
                    _ => None,
                },
                // Only whole variables are known.
                Some(Kind::Call(..) | Kind::Select(..)) => continue,
                _ => None,
            };
            match found {
                Some(id) => drop(self.module.known.remove(&id)),
                None => self.module.known.clear(),
            }
        }
    }

    /// A loop of Verilog with a counter.
    fn counted(
        &mut self,
        id: &Id,
        span: &crate::elab::Span,
        body: &[Stmt],
        pos: Pos,
    ) -> Result<()> {
        self.module.blocks.last_mut().unwrap();
        let name = {
            // The counter's name is only taken inside the loop.
            let base = plain(&id.text);
            let mut name = base.clone();
            let mut n = 1;
            while self.module.blocks.iter().any(|b| b.names.contains(&name)) {
                n += 1;
                name = format!("{base}_{n}");
            }
            name
        };
        let first = self.index_text(&span.left, pos)?;
        let last = self.index_text(&span.right, pos)?;
        let ((al, ah), (bl, bh)) = (limits(&span.left.ty), limits(&span.right.ty));
        let ty = self.int(al.min(bl), ah.max(bh));
        let counter = Ex::code(
            ty,
            Code {
                sum: Some(Sum {
                    terms: [(name.clone(), 1)].into(),
                    plus: 0,
                }),
                counter: true,
                ..Code::one(name.clone())
            },
        );
        let (compare, step) = if span.down { (">=", "-") } else { ("<=", "+") };
        self.module.open(
            pos,
            format!("for (int {name} = {first}; {name} {compare} {last}; {name} = {name} {step} 1) begin"),
        );
        let at = self.module.blocks.len() - 1;
        self.module.blocks[at].names.insert(name.clone());
        let scope = Names::inside(&self.scope.clone());
        scope.set(&id.low, Binding::Value(counter));
        let result = self.inside(scope, |e| e.round(body, pos));
        self.module.blocks[at].names.remove(&name);
        result?;
        self.module.close(pos, "end");
        Ok(())
    }

    fn while_loop(
        &mut self,
        label: Option<&Id>,
        condition: Option<&Expr>,
        body: &[Stmt],
        pos: Pos,
    ) -> Result<()> {
        self.enter_loop(label, body, pos)?;
        if self.hardware {
            // Every round needs hardware of its own.
            let mut result = Ok(());
            for n in 0.. {
                let more = match condition {
                    Some(condition) => self.condition(condition)?.value().map(|v| v.is_true()),
                    None => None,
                };
                if more == Some(false) {
                    break;
                }
                if more.is_none() || n == ROUNDS {
                    result = Err(Problem::unknown(
                        pos,
                        "a circuit needs a loop with a known range, such as `for i in 0 to 7 loop`",
                    ));
                    break;
                }
                self.round(body, pos)?;
            }
            self.module.loops.pop();
            return result;
        }
        self.changing(body);
        let mut tests: Vec<String> = Vec::new();
        for level in &self.module.loops {
            tests.extend(level.exit.iter().map(|flag| format!("!{flag}")));
        }
        if let Some(Return {
            flag: Some(flag), ..
        }) = self.module.returns.last()
            && body.iter().any(returns)
        {
            tests.push(format!("!{flag}"));
        }
        if let Some(condition) = condition {
            let value = self.condition(condition)?;
            let code = self.code(&value, condition.pos)?;
            tests.push(match tests.is_empty() {
                true => code.text,
                false => code.within(order::EQUAL),
            });
        }
        let head = match tests.is_empty() {
            true => "forever begin".to_owned(),
            false => format!("while ({}) begin", tests.join(" && ")),
        };
        self.module.open(pos, head);
        self.maybe(|e| e.round(body, pos))?;
        self.module.close(pos, "end");
        self.module.loops.pop();
        Ok(())
    }

    fn wait(
        &mut self,
        on: &[Expr],
        until: Option<&Expr>,
        time: Option<&Expr>,
        pos: Pos,
    ) -> Result<()> {
        if self.hardware {
            return fail(
                pos,
                "a circuit can't wait. Use a clock, as in `if rising_edge(clk) then`",
            );
        }
        if self.module.place == Place::Function {
            return fail(pos, "a function can't wait");
        }
        if on.is_empty() && until.is_none() {
            let Some(time) = time else {
                let name = "weirdo_never";
                let block = &mut self.module.blocks[0];
                if block.names.insert(name.into()) {
                    block.declared.push(crate::unit::Line {
                        depth: 0,
                        text: format!("event {name};"),
                        pos,
                    });
                }
                self.module.emit(pos, format!("@({name});"));
                return Ok(());
            };
            let text = self.time(time)?;
            if text == "0" {
                // Until the values that were just given are there
                let name = "weirdo_delta";
                let block = &mut self.module.blocks[0];
                if block.names.insert(name.into()) {
                    block.declared.push(crate::unit::Line {
                        depth: 0,
                        text: format!("logic {name} = 1'b0;"),
                        pos,
                    });
                }
                self.module
                    .emit(pos, format!("{name} <= !{name}; @({name});"));
                return Ok(());
            }
            self.module.emit(pos, format!("#{text};"));
            return Ok(());
        }
        let mut lines: Vec<String> = Vec::new();
        let found = until.filter(|_| on.is_empty()).and_then(edge);
        if let Some(found) = found {
            let clock = self.clock(&found)?;
            match &found.rest {
                Some(rest) => {
                    let value = self.condition(rest)?;
                    let code = self.code(&value, rest.pos)?;
                    lines.push(format!("do @({clock}); while (!({}));", code.text));
                }
                None => lines.push(format!("@({clock});")),
            }
        } else {
            let mut names = Vec::new();
            for e in on {
                let value = self.expr(e, None)?;
                names.extend(self.signal_names(&value, e.pos)?);
            }
            let mut test = None;
            if let Some(until) = until {
                self.module.reads.push(BTreeMap::new());
                let value = self.condition(until);
                let code = value.and_then(|value| self.code(&value, until.pos));
                let reads = self.module.reads.pop().unwrap();
                test = Some(code?.text);
                if on.is_empty() {
                    names.extend(reads.into_keys());
                }
            }
            if names.is_empty() {
                return fail(pos, "this waits for something that never changes");
            }
            let events = names.join(" or ");
            lines.push(match test {
                Some(test) => format!("do @({events}); while (!({test}));"),
                None => format!("@({events});"),
            });
        }
        match time {
            Some(time) => {
                let time = self.time(time)?;
                self.module.emit(pos, "fork");
                self.module.emit(pos, format!("  #{time};"));
                for line in lines {
                    self.module.emit(pos, format!("  {line}"));
                }
                self.module.emit(pos, "join_any");
                self.module.emit(pos, "disable fork;");
            }
            None => {
                for line in lines {
                    self.module.emit(pos, line);
                }
            }
        }
        Ok(())
    }

    fn assertion(
        &mut self,
        condition: Option<&Expr>,
        message: Option<&Expr>,
        severity: Option<&Expr>,
        pos: Pos,
    ) -> Result<()> {
        let level = match severity {
            Some(e) => {
                let ty = self.std.severity.clone();
                self.constant(e, Some(&ty))?.int()
            }
            None if condition.is_some() => 2,
            None => 0,
        };
        let test = match condition {
            Some(condition) => {
                let before = std::mem::replace(&mut self.exact, self.hardware);
                let value = self.condition(condition);
                self.exact = before;
                let value = value?;
                match value.value() {
                    Some(known) if known.is_true() => return Ok(()),
                    Some(_) => None,
                    None => Some(self.code(&value, condition.pos)?),
                }
            }
            None => None,
        };
        if self.hardware && test.is_none() {
            if self.module.place != Place::Parts || level == 0 || condition.is_none() {
                return Ok(());
            }
            // Such as a check of the generics
            let text = match message {
                Some(message) => {
                    let ty = self.std.string.clone();
                    match self.expr(message, Some(&ty))?.value() {
                        Some(Value::Text(text)) => text.to_string(),
                        _ => "this assertion failed".into(),
                    }
                }
                None => "this assertion failed".into(),
            };
            if level > 1 {
                return fail(pos, text);
            }
            self.warn(Problem::warning(pos, text));
            return Ok(());
        }
        let pieces = match message {
            Some(message) => {
                let ty = self.std.string.clone();
                let value = self.expr(message, Some(&ty))?;
                self.pieces(&value, message.pos)?
            }
            None => vec![Piece::Text(match condition {
                Some(_) => "this assertion failed".into(),
                None => String::new(),
            })],
        };
        if self.hardware && level < 2 {
            return Ok(());
        }
        let (format, args) = match self.hardware {
            // The values are in the waves.
            true => {
                let text = pieces.iter().map(|piece| match piece {
                    Piece::Text(text) => text.as_str(),
                    Piece::Value(..) => "...",
                });
                printf(&[Piece::Text(text.collect())])
            }
            false => printf(&pieces),
        };
        let show = match level {
            0 => format!("$display(\"{format}\"{args});"),
            1 => format!("$warning(\"{format}\"{args});"),
            2 => format!("$error(\"{format}\"{args});"),
            _ => format!("$fatal(1, \"{format}\"{args});"),
        };
        let text = match test {
            None => show,
            Some(test) if level >= 2 => format!("assert ({}) else {show}", test.text),
            Some(test) => format!("if (!({})) {show}", test.text),
        };
        self.module.emit(pos, text);
        Ok(())
    }

    // Procedures

    fn call_procedure(&mut self, e: &Expr, pos: Pos) -> Result<()> {
        let (name, args) = match &e.kind {
            Kind::Call(name, args) => ((**name).clone(), args.clone()),
            _ => (e.clone(), Rc::new(Vec::new())),
        };
        let id = match &name.kind {
            Kind::Name(id) | Kind::Select(_, id) => id.clone(),
            _ => return fail(e.pos, "expected a procedure"),
        };
        let bindings = match &name.kind {
            Kind::Select(prefix, id) => match self.prefix(prefix)? {
                Some(scope) => scope.here(&id.low),
                None => Vec::new(),
            },
            _ => lookup(&self.scope, &id.low),
        };
        if bindings.is_empty() {
            return fail(id.pos, crate::library::hint(&id.low, &id.text));
        }
        let mut own = Vec::new();
        let mut library = None;
        for binding in bindings {
            match binding {
                Binding::Function(func) if func.ast.procedure => own.push(func),
                Binding::Builtin(name) => library = Some(name),
                Binding::Component(..) => {
                    return fail(id.pos, format!("connect the ports of `{}`", id.text));
                }
                _ => (),
            }
        }
        for func in &own {
            if self.accepts(func, &args)? {
                return self.inline(&func.clone(), &args, pos);
            }
        }
        if let Some(library) = library {
            return self.library_procedure(library, &args, pos);
        }
        match &own[..] {
            [] => fail(id.pos, format!("`{}` is no procedure", id.text)),
            [one] => {
                // Say which argument is wrong.
                self.bind(&one.clone(), &args, pos)?;
                fail(pos, format!("these arguments don't fit `{}`", id.text))
            }
            _ => fail(
                pos,
                format!("no procedure `{}` takes these arguments", id.text),
            ),
        }
    }

    /// Write a procedure's statements where it is called.
    fn inline(&mut self, func: &Rc<Func>, args: &[Assoc], pos: Pos) -> Result<()> {
        let Some((ast, scope)) = func.body.borrow().clone() else {
            return fail(pos, format!("`{}` has no body", func.ast.id.text));
        };
        if self.depth > 100 {
            return fail(
                pos,
                format!("`{}` calls itself without an end", ast.id.text),
            );
        }
        let list = self.arrange(func, args, pos)?;
        let inner = Names::inside(&scope);
        self.module.inline += 1;
        for (n, (param, arg)) in ast.params.iter().zip(list).enumerate() {
            let ty = func.params[n].clone();
            let value = match arg {
                Some(arg) if param.mode != Mode::In || param.class == Class::Signal => {
                    let place = match self.named(&arg)? {
                        Named::Value(value) => value,
                        _ => return fail(arg.pos, "expected a signal or variable"),
                    };
                    let place = self.fit_base(place, &ty, arg.pos)?;
                    let V::Ref(inside) = &place.v else {
                        if param.mode == Mode::In {
                            inner.set(&param.id.low, Binding::Value(place));
                            continue;
                        }
                        return fail(arg.pos, "this parameter needs a signal or variable");
                    };
                    let signal = inside.obj.class == Class::Signal;
                    if signal != (param.class == Class::Signal) && param.mode != Mode::In {
                        return fail(
                            arg.pos,
                            match signal {
                                true => format!(
                                    "`{}` is a signal. Declare the parameter as `signal {} : out ...`",
                                    inside.obj.shown, param.id.text
                                ),
                                false => format!("`{}` is a variable", inside.obj.shown),
                            },
                        );
                    }
                    place
                }
                Some(arg) => {
                    let value = self.expr(&arg, Some(&ty))?;
                    let value = self.fit_loose(value, &ty, arg.pos)?;
                    self.keep(&param.id, value, &ty, pos)?
                }
                None => match &param.init {
                    Some(init) => self.inside(scope.clone(), |e| e.value(init, &ty))?,
                    None => {
                        self.module.inline -= 1;
                        return fail(
                            pos,
                            format!("`{}` needs a value for `{}`", ast.id.text, param.id.text),
                        );
                    }
                },
            };
            inner.set(&param.id.low, Binding::Value(value));
        }
        let (decls, body) = ast.body.as_ref().unwrap();
        let loops = std::mem::take(&mut self.module.loops);
        self.depth += 1;
        let result = self.inside(inner, |e| {
            for decl in decls {
                e.declare(decl)?;
            }
            e.module.returns.push(Return {
                name: String::new(),
                want: None,
                found: None,
                flag: None,
            });
            let result = e.function_body(body);
            e.module.returns.pop();
            result
        });
        self.depth -= 1;
        self.module.loops = loops;
        self.module.inline -= 1;
        result
    }

    /// The value of an argument, which must not change while the procedure runs.
    fn keep(&mut self, id: &Id, value: Ex, want: &Ty, pos: Pos) -> Result<Ex> {
        if value.value().is_some() || self.module.place == Place::Function {
            return Ok(value);
        }
        if matches!(&value.v, V::Text(_)) || value.ty.is_text() {
            // A text that is only shown
            return Ok(value);
        }
        let ty = match (&value.ty, want) {
            (Ty::Int(..), _) => value.ty.clone(),
            (ty, _) if ty.width().is_some() || !matches!(ty, Ty::Array(_)) => ty.clone(),
            _ => return Ok(value),
        };
        let place = self.local(id, ty)?;
        self.assign(&place, &value, "=", pos)?;
        Ok(place)
    }

    fn library_procedure(&mut self, name: &str, args: &[Assoc], pos: Pos) -> Result<()> {
        if matches!(name, "stop" | "finish") {
            if !self.hardware {
                self.module.emit(pos, "$finish(0);");
            }
            return Ok(());
        }
        if self.hardware {
            return fail(pos, format!("a circuit has no `{name}`"));
        }
        let arg = |n: usize| -> Result<&Expr> {
            match args.get(n) {
                Some(arg) => Ok(&arg.value),
                None => fail(pos, format!("`{name}` needs {} values", n + 1)),
            }
        };
        match name {
            "uniform" => {
                let mut seeds = Vec::new();
                for n in 0..2 {
                    let place = self.target(arg(n)?, false)?;
                    seeds.push((self.quiet(&place)?, place.ty.width().unwrap_or(31)));
                }
                let result = self.target(arg(2)?, false)?;
                let result = self.quiet(&result)?;
                self.module.helpers.insert(RANDOM);
                for ((seed, width), (n, step, less, all)) in seeds.iter().zip([
                    (53668, 40014, 12211, 2147483563_i64),
                    (52774, 40692, 3791, 2147483399),
                ]) {
                    self.module.emit(
                        pos,
                        format!(
                            "{seed} = {width}'(weirdo_seed({seed}, {n}, {step}, {less}, {all}));"
                        ),
                    );
                }
                self.module.emit(
                    pos,
                    format!("{result} = weirdo_uniform({}, {});", seeds[0].0, seeds[1].0),
                );
                Ok(())
            }
            "write" | "swrite" | "string_write" | "hwrite" | "owrite" | "bwrite" | "hex_write"
            | "binary_write" => {
                let types = self.guess(arg(1)?)?;
                let want = match types.iter().find(|t| t.is_known()) {
                    Some(ty) => ty.clone(),
                    None if types.iter().any(|t| matches!(t, Ty::AnyInt)) => {
                        self.std.integer.clone()
                    }
                    None if name == "write" || name == "swrite" || name == "string_write" => {
                        self.std.string.clone()
                    }
                    None => self.std.vector.clone(),
                };
                let value = self.expr(arg(1)?, Some(&open(&want)))?;
                let base = match name {
                    "hwrite" | "hex_write" => 4,
                    "owrite" => 3,
                    _ => 1,
                };
                let mut digits = None;
                let mut width = 0;
                let mut left = false;
                for (n, more) in args[2.min(args.len())..].iter().enumerate() {
                    let ty = self.guess(&more.value)?;
                    if ty.iter().any(|t| t.is_int()) {
                        let number = self.constant(&more.value, None)?.int();
                        match n {
                            2 => digits = Some(number),
                            _ => width = number,
                        }
                    } else if let Kind::Name(id) = &more.value.kind {
                        left = &*id.low == "left";
                    }
                }
                let mut pieces = self.shown(&value, base, digits, false, pos)?;
                if width > 0 {
                    let (format, list) = printf(&pieces);
                    let text = match list.is_empty() {
                        true => format!("\"{}\"", format.replace("%%", "%")),
                        false => format!("$sformatf(\"{format}\"{list})"),
                    };
                    let pad = if left { "-" } else { "" };
                    pieces = vec![Piece::Value(
                        "%s",
                        format!("$sformatf(\"%{pad}{width}s\", {text})"),
                    )];
                }
                if self.guess(arg(0)?)?.iter().any(|t| matches!(t, Ty::File)) {
                    let file = self.expr(arg(0)?, None)?;
                    let file = self.code(&file, pos)?.text;
                    let (format, list) = printf(&pieces);
                    self.module
                        .emit(pos, format!("$fwrite({file}, \"{format}\"{list});"));
                    return Ok(());
                }
                let line = self.target(arg(0)?, false)?;
                let line = self.code(&line, pos)?.text;
                let (format, list) = printf(&pieces);
                self.module.emit(
                    pos,
                    format!("{line} = $sformatf(\"%s{format}\", {line}{list});"),
                );
                Ok(())
            }
            "writeline" => {
                let screen = matches!(&arg(0)?.kind, Kind::Name(id) | Kind::Select(_, id) if &*id.low == "output");
                let line = self.target(arg(1)?, false)?;
                let line = self.code(&line, pos)?.text;
                if screen {
                    self.module.emit(pos, format!("$display(\"%s\", {line});"));
                } else {
                    let file = self.expr(arg(0)?, None)?;
                    let file = self.code(&file, pos)?.text;
                    self.module
                        .emit(pos, format!("$fdisplay({file}, \"%s\", {line});"));
                }
                self.module.emit(pos, format!("{line} = \"\";"));
                Ok(())
            }
            "readline" => {
                let file = self.expr(arg(0)?, None)?;
                let file = self.code(&file, pos)?.text;
                let line = self.target(arg(1)?, false)?;
                let line = self.code(&line, pos)?.text;
                self.module.helpers.insert(READ_LINE);
                self.module
                    .emit(pos, format!("{line} = weirdo_line({file});"));
                Ok(())
            }
            "read" | "hread" | "oread" | "bread" | "hex_read" | "binary_read" => {
                let line = self.target(arg(0)?, false)?;
                let line = self.code(&line, pos)?.text;
                let place = self.target(arg(1)?, false)?;
                if let Some(good) = args.get(2) {
                    let good = self.target(&good.value, false)?;
                    let code = self.code(&good, pos)?.text;
                    self.module.helpers.insert(WORD);
                    self.module
                        .emit(pos, format!("{code} = weirdo_word({line}, 1) != \"\";"));
                }
                self.module.helpers.insert(WORD);
                let word = format!("weirdo_word({line}, 1)");
                let code = self.code(&place, pos)?.text;
                let text = match (&place.ty, name) {
                    (Ty::Int(..), _) => {
                        self.module.helpers.insert(NUMBER);
                        format!("weirdo_number({word}, 10)")
                    }
                    (ty, _) if ty.is_bits() || ty.is_bit() => {
                        self.module.helpers.insert(BITS);
                        let base = match name {
                            "hread" | "hex_read" => 4,
                            "oread" => 3,
                            _ => 1,
                        };
                        let width = ty.width().unwrap_or(1);
                        if width > 1024 {
                            return fail(pos, "Weirdo reads up to 1024 bits from a file at once");
                        }
                        format!("{width}'(weirdo_bits({word}, {base}))")
                    }
                    (Ty::Real, _) => format!("{word}.atoreal()"),
                    (ty, _) => {
                        return fail(
                            pos,
                            format!("Weirdo can't read a {} from a file", ty.name()),
                        );
                    }
                };
                self.module.emit(pos, format!("{code} = {text};"));
                self.module
                    .emit(pos, format!("{line} = weirdo_word({line}, 0);"));
                Ok(())
            }
            "file_open" => {
                // The status can come first.
                let first = usize::from(
                    args.len() == 4 || self.guess(arg(1)?)?.iter().any(|t| matches!(t, Ty::File)),
                );
                let file = self.expr(arg(first)?, None)?;
                let file = self.code(&file, pos)?.text;
                let ty = self.std.string.clone();
                let path = self.expr(arg(first + 1)?, Some(&ty))?;
                let mode = match args.get(first + 2).map(|a| &a.value.kind) {
                    Some(Kind::Name(id)) if &*id.low == "write_mode" => "w",
                    Some(Kind::Name(id)) if &*id.low == "append_mode" => "a",
                    _ => "r",
                };
                let path = match path.value() {
                    Some(Value::Text(name)) if mode == "r" => quoted(&self.located(&name)),
                    _ => self.code(&path, pos)?.text,
                };
                self.module
                    .emit(pos, format!("{file} = $fopen({path}, \"{mode}\");"));
                if first == 1 {
                    let status = self.target(arg(0)?, false)?;
                    let code = self.code(&status, pos)?.text;
                    self.module
                        .emit(pos, format!("{code} = {file} == 0 ? 2'd2 : 2'd0;"));
                }
                Ok(())
            }
            "file_close" => {
                let file = self.expr(arg(0)?, None)?;
                let file = self.code(&file, pos)?.text;
                self.module.emit(pos, format!("$fclose({file});"));
                Ok(())
            }
            _ => fail(pos, format!("Weirdo doesn't support `{name}`")),
        }
    }
}

pub const ENDED: &str = "function automatic weirdo_ended(input integer file);
  integer c;
  c = $fgetc(file);
  if (c != -1) c = $ungetc(c, file);
  weirdo_ended = c == -1;
endfunction";
pub const UPPER: &str = "function automatic string weirdo_upper(input string text);
  integer n;
  reg [7:0] c;
  weirdo_upper = \"\";
  for (n = 0; n < text.len(); n = n + 1) begin
    c = text[n];
    if (c >= \"a\" && c <= \"z\") c = c - 8'd32;
    weirdo_upper = $sformatf(\"%s%c\", weirdo_upper, c);
  end
endfunction";
pub const BLANK: &str = "function automatic string weirdo_blank(input integer count);
  integer n;
  weirdo_blank = \"\";
  for (n = 0; n < count; n = n + 1) weirdo_blank = $sformatf(\"%s \", weirdo_blank);
endfunction";
pub const LEN: &str = "function automatic [30:0] weirdo_len(input string text);
  weirdo_len = text.len();
endfunction";
pub const CHAR: &str = "function automatic [7:0] weirdo_char(input string text, input integer at);
  weirdo_char = text[at];
endfunction";
pub const PART: &str = "function automatic string weirdo_part(input string text, input integer from, input integer to);
  integer n;
  weirdo_part = \"\";
  for (n = from; n < to; n = n + 1) weirdo_part = $sformatf(\"%s%c\", weirdo_part, text[n]);
endfunction";
pub const PUT: &str = "function automatic string weirdo_put(input string text, input integer from, input string part);
  integer n;
  string all;
  all = text;
  for (n = 0; n < part.len(); n = n + 1) all[from + n] = part[n];
  weirdo_put = all;
endfunction";
const RANDOM: &str = "function automatic integer weirdo_seed(input integer seed, input integer n, input integer step, input integer less, input integer all);
  weirdo_seed = step * (seed % n) - (seed / n) * less;
  if (weirdo_seed < 0) weirdo_seed = weirdo_seed + all;
endfunction
function automatic real weirdo_uniform(input integer a, input integer b);
  integer z;
  z = a - b;
  if (z < 1) z = z + 2147483562;
  weirdo_uniform = $itor(z) * 4.656613e-10;
endfunction";
const READ_LINE: &str = "function automatic string weirdo_line(input integer file);
  integer c;
  weirdo_line = \"\";
  c = $fgetc(file);
  while (c != -1 && c != 10) begin
    if (c != 13) weirdo_line = $sformatf(\"%s%c\", weirdo_line, c);
    c = $fgetc(file);
  end
endfunction";
const WORD: &str = "function automatic string weirdo_word(input string line, input integer first);
  integer from, to, n;
  from = 0;
  while (from < line.len() && (line[from] == \" \" || line[from] == \"\\t\")) from = from + 1;
  to = from;
  while (to < line.len() && line[to] != \" \" && line[to] != \"\\t\") to = to + 1;
  weirdo_word = \"\";
  if (first == 0) begin
    from = to;
    to = line.len();
  end
  for (n = from; n < to; n = n + 1) weirdo_word = $sformatf(\"%s%c\", weirdo_word, line[n]);
endfunction";
const NUMBER: &str = "function automatic integer weirdo_number(input string text, input integer base);
  integer n;
  weirdo_number = 0;
  for (n = 0; n < text.len(); n = n + 1)
    if (text[n] >= \"0\" && text[n] <= \"9\") weirdo_number = weirdo_number * base + (text[n] - \"0\");
  if (text.len() > 0 && text[0] == \"-\") weirdo_number = -weirdo_number;
endfunction";
const BITS: &str = "function automatic [1023:0] weirdo_bits(input string text, input integer size);
  integer n;
  reg [7:0] c;
  reg [3:0] digit;
  weirdo_bits = 0;
  for (n = 0; n < text.len(); n = n + 1) begin
    c = text[n];
    if (c != \"_\" && c != \"'\") begin
      if (c >= \"0\" && c <= \"9\") digit = c - \"0\";
      else if (size == 4 && c >= \"a\" && c <= \"f\") digit = c - \"a\" + 10;
      else if (size == 4 && c >= \"A\" && c <= \"F\") digit = c - \"A\" + 10;
      else if (c == \"Z\" || c == \"z\") digit = 4'bzzzz;
      else digit = 4'bxxxx;
      weirdo_bits = (weirdo_bits << size) | 0;
      if (size == 4) weirdo_bits[3:0] = digit;
      else if (size == 3) weirdo_bits[2:0] = digit[2:0];
      else weirdo_bits[0] = digit[0];
    end
  end
endfunction";

impl Ex {
    /// A number that is known to be within `ty`, as one of its own size.
    fn limited(self, ty: &Ty) -> Ex {
        match (&self.v, ty) {
            (V::Code(_), Ty::Int(_, lo, hi)) => {
                // `pick` made it as wide as its values.
                let _ = (lo, hi);
                self
            }
            _ => self,
        }
    }
}
