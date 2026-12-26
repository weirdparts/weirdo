//! Prove the assertions of the project's Verilog with the SAT solver of Yosys.
//!
//! [`Prover`] only plans. The CLI and the browser each run its scripts and pass
//! back the files that it asks for, until there is nothing left to run.
use super::{
    explain,
    report::{self, Location, NETLIST},
    rules::{self, Checked, Claim, MANIFEST},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};
use weird_board_config::fabric::{Bundle, Fabric, Sources, formal, formal_core, plain};

/// Clocks that a proof looks at from the start, unless the user says.
pub const CLOCKS: usize = 20;
/// How long one script may run.
pub const SECONDS: u64 = 60;
/// Time of one clock in a trace.
const PERIOD: usize = 10;
/// A cover is reached where an assertion of its opposite fails.
const COVER: &str = "module \\$cover (input A, input EN);\n  \
    \\$assert _TECHMAP_REPLACE_ (.A(!A), .EN(EN));\nendmodule\n";

/// A Yosys script to run in the prover's folder, which keeps its files.
#[derive(Serialize, Debug, PartialEq)]
pub struct Run {
    /// What it is about, for the user.
    pub title: String,
    pub script: String,
    /// Files to write first.
    pub files: BTreeMap<String, String>,
    /// Files to pass back, if the script wrote them.
    pub read: Vec<String>,
    /// Stop it after this time.
    pub seconds: u64,
}

/// What became of a [`Run`].
#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct Output {
    pub files: BTreeMap<String, String>,
    /// What Yosys printed when it stopped with an error.
    pub error: Option<String>,
    /// It took too long and was stopped.
    pub timeout: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// No input can break it.
    Proved,
    /// Nothing breaks it within `clock` clocks from the start.
    Holds,
    /// Broken at `clock`.
    Failed,
    /// Covered at `clock`.
    Reached,
    /// Not covered within `clock` clocks.
    Missed,
    Timeout,
    /// Not something that a proof can check.
    Skipped,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Check {
    pub module: String,
    pub at: Location,
    pub cover: bool,
    /// Something that a part of the module assumes about its inputs.
    pub assumption: bool,
    pub outcome: Outcome,
    pub clock: usize,
    /// The timing rule that it checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<Checked>,
    /// More about the outcome.
    #[serde(skip)]
    pub reason: String,
    /// The circuit has more than one clock, so `clock` counts moments.
    pub moments: bool,
    /// The signals that lead there, as a VCD file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<String>,
    /// Where to look in the trace, in ns.
    pub time: usize,
    /// The result in words, short enough to follow the statement.
    pub text: String,
    /// The line to print.
    pub print: String,
}

impl Check {
    pub fn good(&self) -> bool {
        !matches!(self.outcome, Outcome::Failed | Outcome::Missed)
    }

    fn describe(&mut self) {
        let clock = self.clock;
        let when = match clock {
            0 => "at the start".to_owned(),
            // More than one clock, so a step is a change of any input.
            _ if self.moments => format!("after {clock} changes of the inputs"),
            _ => format!("at clock {clock}"),
        };
        let clocks = match clock {
            1 => "1 clock".to_owned(),
            _ => format!("{clock} clocks"),
        };
        self.text = match self.outcome {
            Outcome::Proved => "proved".to_owned(),
            Outcome::Reached => format!("reached {when}"),
            Outcome::Holds => format!("holds for {clocks}, but is not proved"),
            Outcome::Failed => format!("fails {when}"),
            Outcome::Missed => format!("not reached within {clocks}"),
            Outcome::Timeout => format!("gave up after {SECONDS} seconds"),
            Outcome::Skipped => "not checked".to_owned(),
        };
        if !self.reason.is_empty() {
            write!(self.text, ": {}", self.reason).unwrap();
        }
        let kind = if self.assumption {
            "assumption"
        } else {
            "assertion"
        };
        let before = match self.outcome {
            Outcome::Proved | Outcome::Reached => String::new(),
            Outcome::Failed => format!("error: this {kind} "),
            Outcome::Missed => "error: ".to_owned(),
            _ => "warning: ".to_owned(),
        };
        let Location { path, line, .. } = &self.at;
        if let Some(rule) = &self.rule {
            let before = if self.outcome == Outcome::Failed {
                "error: "
            } else {
                &before
            };
            self.print = format!("{path}:{line}: {before}{rule}: {}", self.text);
            return;
        }
        self.print = format!("{path}:{line}: {before}{} in {}", self.text, self.module);
    }
}

/// The module that is being proved, to explain the signals in its traces.
#[derive(Serialize, Debug, PartialEq)]
pub struct Circuit {
    pub module: String,
    pub modules: Vec<report::Module>,
}

/// What is known now, and the next script if there is one.
#[derive(Serialize, Debug, Default)]
pub struct Step {
    pub circuit: Option<Circuit>,
    pub checks: Vec<Check>,
    /// Why a module could not be checked.
    pub problem: Option<String>,
    pub run: Option<Run>,
}

#[derive(Serialize, Deserialize, Debug)]
struct Module {
    name: String,
    /// Its name in `code`.
    top: String,
    code: Bundle,
    /// Timing rules to check instead of its assertions.
    rules: Vec<Claim>,
    params: BTreeMap<String, u32>,
}

/// An assertion or cover statement, in every instance of its module.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Statement {
    /// The `src` attribute that names it in Yosys.
    src: String,
    path: String,
    line: usize,
    cover: bool,
    /// Assumed by a part of the module, so the module has to make it true.
    assumption: bool,
    /// Checked at a clock edge, which sees the values from before it.
    clocked: bool,
    /// Which of the module's timing rules it checks.
    rule: Option<usize>,
}

/// Which signals are the clock of a design with one.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub(super) struct Clock {
    pub(super) names: BTreeSet<String>,
    pub(super) falling: bool,
    /// More than one clock, so a step is a moment instead of a whole clock.
    pub(super) many: bool,
}

#[derive(Serialize, Deserialize, Debug)]
enum Stage {
    Start,
    Read,
    Rules(Clock),
    Model(Clock),
    Assumptions(Clock, Vec<Statement>),
    Together(Clock, Vec<Statement>),
    Each {
        clock: Clock,
        statements: Vec<Statement>,
        at: usize,
        /// Not proven by themselves.
        open: Vec<usize>,
        /// Broken, so they can't help the others.
        broken: Vec<usize>,
        timeout: Vec<usize>,
    },
    Rest {
        clock: Clock,
        statements: Vec<Statement>,
        open: Vec<usize>,
        timeout: Vec<usize>,
    },
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Prover {
    clocks: usize,
    modules: Vec<Module>,
    stage: Stage,
    /// Modules of one file share its mistakes.
    problem: String,
}

impl Prover {
    /// Prove the assertions in `file`, or in every file, and the timing rules
    /// about the cores there. `file` can be `weird.toml` for only the rules.
    pub fn new(
        sources: &mut Sources,
        fabric: Option<&Fabric>,
        file: Option<&str>,
        clocks: usize,
    ) -> Result<Self> {
        ensure!(clocks > 0, "prove at least one clock");
        let manifest = sources.read(MANIFEST).unwrap_or_default();
        let mut cores = fabric.map_or_else(Vec::new, |fabric| rules::claims(fabric, &manifest));
        let files = sources.with_assertions();
        let chosen: Vec<&String> = match file {
            None => files.iter().collect(),
            Some(name) => {
                let path = plain(name);
                let named = |file: &str| {
                    // `fabric/fifo.sv` or just `fifo`.
                    let stem = file.rsplit('/').next().and_then(|n| n.split('.').next());
                    file == path || stem == Some(path.as_str())
                };
                cores.retain(|core| path == MANIFEST || named(&plain(&core.source)));
                files.iter().filter(|file| named(file)).collect()
            }
        };
        match (file, chosen.as_slice()) {
            (_, []) if !cores.is_empty() => (),
            (Some(MANIFEST), []) => {
                bail!("{MANIFEST} has no rule under [fabric.timing] that a proof can check")
            }
            (None, []) => {
                bail!("this project has no assertions. Add one, such as assert (count < 10);")
            }
            (Some(name), []) => {
                bail!("no assertions in {name}. Add one, such as assert (count < 10);")
            }
            (Some(name), [first, second, ..]) => {
                bail!("{name} could be {first} or {second}. Give its path")
            }
            _ => (),
        }
        let mut modules = Vec::new();
        for path in chosen {
            let code = formal(sources, path)?;
            for top in sources.provable(path) {
                modules.push(Module {
                    name: sources.entity(&top),
                    top,
                    code: code.clone(),
                    rules: Vec::new(),
                    params: BTreeMap::new(),
                });
            }
        }
        for core in cores {
            let fabric = fabric.context("no cores")?;
            let (code, top, params) = formal_core(sources, &core.name, &fabric.cores[&core.name])?;
            modules.push(Module {
                code,
                name: sources.entity(&top),
                top,
                rules: core.claims,
                params,
            });
        }
        if modules.is_empty() {
            // Such as VHDL that only checks its generics.
            let name = file.unwrap_or("this project");
            bail!("no assertions in {name} that depend on a signal");
        }
        modules.reverse();
        Ok(Prover {
            clocks,
            modules,
            stage: Stage::Start,
            problem: String::new(),
        })
    }

    /// Take what the last script left and plan the next.
    pub fn step(&mut self, output: Output) -> Result<Step> {
        let mut step = Step::default();
        if let (Stage::Read, Some(module), Some(netlist)) = (
            &self.stage,
            self.modules.last(),
            output.files.get("schematic.json"),
        ) {
            step.circuit = Some(Circuit {
                module: module.name.clone(),
                modules: report::modules(&module.code, &serde_json::from_str(netlist)?),
            });
        }
        let mut output = Some(output);
        while step.run.is_none() {
            let Some(module) = self.modules.last() else {
                break;
            };
            let stage = std::mem::replace(&mut self.stage, Stage::Start);
            // A rule about many clocks needs to see all of them.
            let rules = module
                .rules
                .iter()
                .map(|rule| rule.rule.clocks as usize + 2);
            let clocks = rules.fold(self.clocks, usize::max);
            let next = advance(stage, output.take().unwrap_or_default(), module, clocks);
            match next {
                Ok((stage, checks, run)) => {
                    step.checks.extend(checks);
                    step.checks.iter_mut().for_each(Check::describe);
                    match stage {
                        Some(stage) => self.stage = stage,
                        None => drop(self.modules.pop()),
                    }
                    step.run = run;
                }
                Err(error) => {
                    let problem = format!("{error:#}");
                    if problem != self.problem {
                        step.problem = Some(problem.clone());
                        self.problem = problem;
                    }
                    self.modules.pop();
                    if let Some(next) = self.modules.last() {
                        let (stage, _, run) =
                            advance(Stage::Start, Output::default(), next, self.clocks)?;
                        self.stage = stage.context("nothing to prove")?;
                        step.run = run;
                    }
                    return Ok(step);
                }
            }
        }
        Ok(step)
    }
}

type Next = (Option<Stage>, Vec<Check>, Option<Run>);

fn run(module: &Module, about: &str, script: String, read: &[&str]) -> Option<Run> {
    Some(Run {
        title: format!("{} · {about}", module.name),
        script,
        files: BTreeMap::new(),
        read: read.iter().map(|name| name.to_string()).collect(),
        seconds: SECONDS,
    })
}

fn advance(stage: Stage, output: Output, module: &Module, clocks: usize) -> Result<Next> {
    if let Some(log) = &output.error {
        match explain(&module.code, log) {
            Some(error) => bail!("{error}"),
            None => bail!("error: {}: {}", module.name, log.trim()),
        }
    }
    let file = |name: &str| -> Result<&str> {
        let text = output.files.get(name).map(String::as_str);
        text.with_context(|| format!("error: {}: Yosys wrote no {name}", module.name))
    };
    match stage {
        Stage::Start => {
            let mut script = String::from("read_verilog -formal prims.v; ");
            for (name, _) in module.code.files() {
                let system = if name.ends_with(".sv") { "-sv " } else { "" };
                write!(script, "read_verilog -formal {system}{name}; ")?;
            }
            let (name, top) = (&module.name, &module.top);
            let mut params = String::new();
            for (param, value) in &module.params {
                write!(params, " -chparam {} {value}", param.to_uppercase())?;
            }
            // A rule needs none of the assertions.
            let rules = if module.rules.is_empty() {
                ""
            } else {
                "delete t:$assert t:$cover; "
            };
            // What a part assumes about its inputs, the parts around it must do.
            write!(
                script,
                "hierarchy -check -top {top}{params}; rename -top {name}; design -save start; \
                 delete t:$assert t:$assume t:$cover t:$print; {NETLIST}; \
                 design -load start; chformal -assume2assert */* {name}/* %d; {rules}proc; \
                 flatten; delete t:$print; memory_map; opt_clean; write_rtlil read.il; \
                 write_json read.json"
            )?;
            let mut run = run(module, "Reading", script, &["read.json", "schematic.json"]).unwrap();
            run.files = module
                .code
                .files()
                .into_iter()
                .map(|(name, text)| (name.to_owned(), text.to_owned()))
                .collect();
            Ok((Some(Stage::Read), Vec::new(), Some(run)))
        }
        Stage::Read if output.timeout => bail!("error: {} is too big to prove", module.name),
        Stage::Read => {
            let clock = find_clock(&serde_json::from_str(file("read.json")?)?, &module.name);
            let sync = if clock.many {
                "clk2fflogic"
            } else {
                "async2sync"
            };
            if module.rules.is_empty() {
                let script = format!(
                    "read_rtlil read.il; {sync}; chformal -lower; opt_clean; \
                     write_rtlil model.il; write_json model.json"
                );
                let run = run(module, "Reading", script, &["model.json"]);
                return Ok((Some(Stage::Model(clock)), Vec::new(), run));
            }
            if clock.many {
                let reason = "the core has more than one clock";
                let checks = module
                    .rules
                    .iter()
                    .map(|rule| skipped(rule, module, reason));
                return Ok((None, checks.collect(), None));
            }
            // Registers get enables, which show when they keep their value.
            let script = format!(
                "read_rtlil read.il; {sync}; chformal -lower; opt_expr; opt_dff -nosdff; \
                 pmuxtree; \
                 opt_clean; write_json model.json"
            );
            let run = run(module, "Reading", script, &["model.json"]);
            Ok((Some(Stage::Rules(clock)), Vec::new(), run))
        }
        Stage::Rules(_) if output.timeout => bail!("error: {} is too big to prove", module.name),
        Stage::Rules(clock) => {
            let mut model: Value = serde_json::from_str(file("model.json")?)?;
            let problems = rules::check(&mut model, &module.name, &module.rules)?;
            let checks = module.rules.iter().zip(&problems);
            let checks = checks
                .filter(|(_, problem)| !problem.is_empty())
                .map(|(rule, problem)| skipped(rule, module, problem))
                .collect();
            let script = "read_json rules.json; opt_clean; write_rtlil model.il; \
                          write_json model.json";
            let mut run = run(module, "Reading", script.into(), &["model.json"]).unwrap();
            run.files.insert("rules.json".into(), model.to_string());
            Ok((Some(Stage::Model(clock)), checks, Some(run)))
        }
        Stage::Model(_) if output.timeout => bail!("error: {} is too big to prove", module.name),
        Stage::Model(clock) => {
            let model: Value = serde_json::from_str(file("model.json")?)?;
            let (statements, assumes) = statements(&model, module);
            if statements.is_empty() {
                // They are in code that is switched off.
                return Ok((None, Vec::new(), None));
            }
            if !assumes {
                return Ok(together(clock, statements, module, clocks));
            }
            let script = format!(
                "read_rtlil model.il; delete t:$assert t:$cover; \
                 tee -q -o log.txt sat -seq {} -set-assumes",
                steps(&clock, clocks)
            );
            let run = run(module, "Checking the assumptions", script, &["log.txt"]);
            Ok((Some(Stage::Assumptions(clock, statements)), Vec::new(), run))
        }
        Stage::Assumptions(clock, statements) => {
            if !output.timeout && file("log.txt")?.contains("no model found") {
                let at = &statements[0];
                bail!(
                    "{}:{}: error: the assumptions of {} can't all be true for {clocks} clocks, \
                     so there is nothing to prove",
                    at.path,
                    at.line,
                    module.name
                );
            }
            Ok(together(clock, statements, module, clocks))
        }
        Stage::Together(clock, statements) => {
            if !output.timeout && file("log.txt")?.contains("Induction step proven: SUCCESS!") {
                let checks = statements
                    .iter()
                    .filter(|s| !s.cover)
                    .map(|s| check(s, module, Outcome::Proved, 0))
                    .collect();
                let covers = statements.into_iter().filter(|s| s.cover).collect();
                let next = each(clock, covers, 0, [vec![], vec![], vec![]], module, clocks);
                return Ok((next.0, checks, next.2));
            }
            Ok(each(
                clock,
                statements,
                0,
                [vec![], vec![], vec![]],
                module,
                clocks,
            ))
        }
        Stage::Each {
            clock,
            statements,
            at,
            mut open,
            mut broken,
            mut timeout,
        } => {
            let statement = &statements[at];
            let mut checks = Vec::new();
            if output.timeout {
                if statement.cover {
                    checks.push(check(statement, module, Outcome::Timeout, 0));
                } else {
                    timeout.push(at);
                }
            } else {
                let log = file("log.txt")?;
                if log.contains("model found for base case: FAIL!") {
                    let outcome = if statement.cover {
                        Outcome::Reached
                    } else {
                        broken.push(at);
                        Outcome::Failed
                    };
                    let (trace, last) = trace(file("trace.vcd")?, &module.name, &clock)?;
                    let mut check = check(statement, module, outcome, last - 1);
                    if let Some(rule) = statement.rule {
                        let vcd = file("trace.vcd")?;
                        let [late, new] =
                            ["late", "new"].map(|kind| rules::at_end(vcd, kind, rule));
                        check.reason = module.rules[rule].too_soon(&late, &new);
                    }
                    check.trace = Some(trace);
                    check.moments = clock.many;
                    let from = last - 1 - usize::from(statement.clocked && last > 1);
                    check.time = from * PERIOD;
                    checks.push(check);
                } else if statement.cover {
                    checks.push(check(statement, module, Outcome::Missed, clocks));
                } else if log.contains("Induction step proven: SUCCESS!") {
                    checks.push(check(statement, module, Outcome::Proved, 0));
                } else {
                    open.push(at);
                }
            }
            let next = each(
                clock,
                statements,
                at + 1,
                [open, broken, timeout],
                module,
                clocks,
            );
            checks.extend(next.1);
            Ok((next.0, checks, next.2))
        }
        Stage::Rest {
            statements,
            open,
            timeout,
            ..
        } => {
            let proved =
                !output.timeout && file("log.txt")?.contains("Induction step proven: SUCCESS!");
            Ok((
                None,
                unproven(&statements, &open, &timeout, proved, module, clocks),
                None,
            ))
        }
    }
}

/// The steps that a proof takes for a number of clocks.
fn steps(clock: &Clock, clocks: usize) -> usize {
    if clock.many { clocks * 2 } else { clocks }
}

fn skipped(rule: &Claim, module: &Module, reason: &str) -> Check {
    Check {
        module: module.name.clone(),
        at: (&rule.at).into(),
        cover: false,
        assumption: false,
        outcome: Outcome::Skipped,
        clock: 0,
        rule: Some(rule.rule.clone()),
        reason: reason.to_owned(),
        moments: false,
        trace: None,
        time: 0,
        text: String::new(),
        print: String::new(),
    }
}

fn check(statement: &Statement, module: &Module, outcome: Outcome, clock: usize) -> Check {
    Check {
        module: module.name.clone(),
        at: Location {
            path: statement.path.clone(),
            line: statement.line,
            column: 1,
        },
        cover: statement.cover,
        assumption: statement.assumption,
        outcome,
        clock,
        rule: statement.rule.map(|rule| module.rules[rule].rule.clone()),
        reason: String::new(),
        moments: false,
        trace: None,
        time: 0,
        text: String::new(),
        print: String::new(),
    }
}

fn unproven(
    statements: &[Statement],
    open: &[usize],
    timeout: &[usize],
    proved: bool,
    module: &Module,
    clocks: usize,
) -> Vec<Check> {
    let result = |list: &[usize], outcome, clock| -> Vec<Check> {
        list.iter()
            .map(|&at| {
                let outcome = if proved { Outcome::Proved } else { outcome };
                check(&statements[at], module, outcome, clock)
            })
            .collect()
    };
    let mut checks = result(open, Outcome::Holds, clocks);
    checks.extend(result(timeout, Outcome::Timeout, 0));
    checks
}

/// Prove every assertion at once, so that each can help the others.
fn together(clock: Clock, statements: Vec<Statement>, module: &Module, clocks: usize) -> Next {
    if statements.iter().all(|s| s.cover) {
        return each(
            clock,
            statements,
            0,
            [vec![], vec![], vec![]],
            module,
            clocks,
        );
    }
    let script = format!(
        "read_rtlil model.il; delete t:$cover; {}",
        induction(&clock, clocks, "")
    );
    let run = run(module, "Proving", script, &["log.txt"]);
    (Some(Stage::Together(clock, statements)), Vec::new(), run)
}

fn induction(clock: &Clock, clocks: usize, options: &str) -> String {
    format!(
        "tee -q -o log.txt sat -tempinduct -prove-asserts -set-assumes -maxsteps {}{options}",
        steps(clock, clocks) + 1
    )
}

/// Look at one statement by itself.
fn each(
    clock: Clock,
    statements: Vec<Statement>,
    at: usize,
    [open, broken, timeout]: [Vec<usize>; 3],
    module: &Module,
    clocks: usize,
) -> Next {
    let Some(statement) = statements.get(at) else {
        if open.is_empty() && timeout.is_empty() {
            return (None, Vec::new(), None);
        }
        // Together, they failed only because of the broken ones.
        if broken.is_empty() {
            let checks = unproven(&statements, &open, &timeout, false, module, clocks);
            return (None, checks, None);
        }
        let mut script = String::from("read_rtlil model.il; delete t:$cover");
        for &at in &broken {
            write!(script, "; delete t:$assert a:src={} %i", statements[at].src).unwrap();
        }
        write!(script, "; {}", induction(&clock, clocks, "")).unwrap();
        let run = run(module, "Proving the rest", script, &["log.txt"]);
        let stage = Stage::Rest {
            clock,
            statements,
            open,
            timeout,
        };
        return (Some(stage), Vec::new(), run);
    };
    let src = &statement.src;
    let show = " -show-all -dump_vcd trace.vcd";
    let script = if statement.cover {
        format!(
            "read_rtlil model.il; delete t:$assert; delete t:$cover a:src={src} %d; \
             techmap -map cover.v t:$cover; opt_clean; {}",
            induction(&clock, clocks, &format!(" -tempinduct-baseonly{show}"))
        )
    } else {
        format!(
            "read_rtlil model.il; delete t:$cover; delete t:$assert a:src={src} %d; {}",
            induction(&clock, clocks, show)
        )
    };
    let about = format!("{}:{}", statement.path, statement.line);
    let mut run = run(module, &about, script, &["log.txt", "trace.vcd"]).unwrap();
    if statement.cover {
        run.files.insert("cover.v".into(), COVER.into());
    }
    let stage = Stage::Each {
        clock,
        statements,
        at,
        open,
        broken,
        timeout,
    };
    (Some(stage), Vec::new(), Some(run))
}

/// A parameter of a cell as a number, which Yosys writes in binary.
fn number(value: &Value) -> u64 {
    match value {
        Value::String(bits) => u64::from_str_radix(bits, 2).unwrap_or_default(),
        value => value.as_u64().unwrap_or_default(),
    }
}

pub(super) fn find_clock(design: &Value, name: &str) -> Clock {
    let module = &design["modules"][name];
    let mut edges = BTreeSet::new();
    for cell in module["cells"]
        .as_object()
        .into_iter()
        .flat_map(|c| c.values())
    {
        let (parameters, connections) = (&cell["parameters"], &cell["connections"]);
        if let (Some([bit]), polarity) = (
            connections["CLK"].as_array().map(Vec::as_slice),
            &parameters["CLK_POLARITY"],
        ) {
            edges.insert((bit.to_string(), number(polarity) != 0));
        }
        if number(&parameters["TRG_ENABLE"]) != 0 {
            let polarity = parameters["TRG_POLARITY"].as_str().unwrap_or("1");
            let bits = connections["TRG"].as_array().into_iter().flatten();
            // The last bit of a parameter belongs to the first bit of a port.
            for (bit, polarity) in bits.zip(polarity.bytes().rev()) {
                edges.insert((bit.to_string(), polarity == b'1'));
            }
        }
    }
    let Some((bit, rising)) = edges.first().cloned() else {
        return Clock::default();
    };
    let bit: Value = serde_json::from_str(&bit).unwrap_or_default();
    let nets = module["netnames"].as_object().into_iter().flatten();
    Clock {
        names: nets
            .filter(|(_, net)| {
                matches!(net["bits"].as_array().map(Vec::as_slice), Some([only]) if *only == bit)
            })
            .map(|(name, _)| name.clone())
            .collect(),
        falling: !rising,
        many: edges.len() > 1,
    }
}

/// The statements to check, and whether there are assumptions.
fn statements(model: &Value, module: &Module) -> (Vec<Statement>, bool) {
    let mut found: Vec<Statement> = Vec::new();
    let mut assumes = false;
    let cells = model["modules"][&module.name]["cells"].as_object();
    for (name, cell) in cells.into_iter().flatten() {
        let cover = match cell["type"].as_str() {
            Some("$assert") => false,
            Some("$cover") => true,
            Some("$assume") => {
                assumes = true;
                continue;
            }
            _ => continue,
        };
        let src = cell["attributes"]["src"].as_str().unwrap_or_default();
        if found.iter().any(|s| s.src == src) {
            continue;
        }
        if let Some(rule) = module.rules.iter().position(|rule| rule.src == src) {
            let at = Location::from(&module.rules[rule].at);
            found.push(Statement {
                src: src.to_owned(),
                path: at.path,
                line: at.line,
                cover: false,
                assumption: false,
                clocked: false,
                rule: Some(rule),
            });
            continue;
        }
        let place = src.split('|').next().and_then(|src| {
            let (file, rest) = src.split_once(':')?;
            let line = rest.split('.').next()?.parse().ok()?;
            module.code.locate(file, line)
        });
        let Some((path, line)) = place else { continue };
        found.push(Statement {
            src: src.to_owned(),
            path: path.to_owned(),
            line,
            cover,
            assumption: name.contains("$assume$"),
            clocked: cell["attributes"].get("trg_on_gclk").is_some(),
            rule: None,
        });
    }
    found.sort_by(|a, b| (a.cover, &a.path, a.line).cmp(&(b.cover, &b.path, b.line)));
    (found, assumes)
}

#[derive(Default)]
struct Scope {
    scopes: BTreeMap<String, Scope>,
    /// Name, width and index.
    signals: Vec<(String, usize, usize)>,
}

/// Yosys' trace as waves with a scope for each instance and a clock. Returns
/// them with the number of the last step.
fn trace(vcd: &str, module: &str, clock: &Clock) -> Result<(String, usize)> {
    let (header, body) = vcd
        .split_once("$enddefinitions $end")
        .context("Yosys wrote an empty trace")?;
    let mut ids: BTreeMap<&str, usize> = BTreeMap::new();
    let mut names = Vec::new();
    for line in header.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let ["$var", _, width, id, name, "$end"] = words[..] else {
            continue;
        };
        // The others are Yosys' own.
        let Some(name) = name.strip_prefix('\\') else {
            continue;
        };
        if name.contains("weird_seq_") || rules::own(name) {
            continue;
        }
        ids.insert(id, names.len());
        names.push((name, width.parse::<usize>()?));
    }
    // The registers' first values come under the first time stamp, twice.
    let mut steps: BTreeMap<usize, BTreeMap<usize, &str>> = BTreeMap::new();
    let mut at = 0;
    for line in body.lines() {
        if let Some(time) = line.strip_prefix('#') {
            at = time.parse().unwrap_or(at);
            continue;
        }
        let (value, id) = match line.strip_prefix('b') {
            Some(rest) => rest.split_once(' ').unwrap_or_default(),
            None if line.is_ascii() && line.len() > 1 => line.split_at(1),
            None => continue,
        };
        if let Some(&signal) = ids.get(id) {
            steps.entry(at).or_default().insert(signal, value);
        }
    }
    let mut frames: Vec<BTreeMap<usize, &str>> = steps.into_values().collect();
    // The last time stamp is only the end.
    while frames.last().is_some_and(BTreeMap::is_empty) {
        frames.pop();
    }
    let last = frames.len().max(1);

    let mut top = Scope::default();
    for (index, (name, width)) in names.iter().enumerate() {
        let mut parts: Vec<&str> = name.split('.').collect();
        let own = parts.pop().unwrap_or(name);
        let mut scope = &mut top;
        for part in parts {
            scope = scope.scopes.entry(part.to_owned()).or_default();
        }
        scope.signals.push((own.to_owned(), *width, index));
    }
    let mut out = format!("$timescale 1ns $end\n$scope module {module} $end\n");
    write_scope(&top, &mut out)?;
    out += "$upscope $end\n$enddefinitions $end\n";
    let clocks: Vec<usize> = (0..names.len())
        .filter(|&n| !clock.many && clock.names.contains(names[n].0))
        .collect();
    let mut shown: BTreeMap<usize, &str> = BTreeMap::new();
    for step in 0..last {
        writeln!(out, "#{}", step * PERIOD)?;
        for (&signal, &value) in frames.get(step).into_iter().flatten() {
            if !clocks.contains(&signal) && shown.insert(signal, value) != Some(value) {
                write_value(&mut out, signal, value)?;
            }
        }
        // The edge starts a step. There is none before the first.
        let level = |active: bool| if active != clock.falling { "1" } else { "0" };
        for &signal in &clocks {
            write_value(&mut out, signal, level(step > 0))?;
        }
        if step > 0 && !clocks.is_empty() {
            writeln!(out, "#{}", step * PERIOD + PERIOD / 2)?;
            for &signal in &clocks {
                write_value(&mut out, signal, level(false))?;
            }
        }
    }
    writeln!(out, "#{}", last * PERIOD)?;
    Ok((out, last))
}

fn write_scope(scope: &Scope, out: &mut String) -> Result<()> {
    for (name, width, signal) in &scope.signals {
        let range = match width {
            1 => String::new(),
            _ => format!(" [{}:0]", width - 1),
        };
        writeln!(out, "$var wire {width} s{signal} {name}{range} $end")?;
    }
    for (name, inner) in &scope.scopes {
        writeln!(out, "$scope module {name} $end")?;
        write_scope(inner, out)?;
        *out += "$upscope $end\n";
    }
    Ok(())
}

fn write_value(out: &mut String, signal: usize, value: &str) -> Result<()> {
    match value.len() {
        1 => writeln!(out, "{value}s{signal}")?,
        _ => writeln!(out, "b{value} s{signal}")?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const COUNTER: &str = "module counter(input clk, output reg [3:0] n = 0);
  always @(posedge clk) n <= n + 1;
`ifdef FORMAL
  always @(posedge clk) assert (n < 9);
  always @(posedge clk) assert (n < 20);
  always @(posedge clk) cover (n == 3);
`endif
endmodule
";
    const BROKEN: &str = "Solving finished.\nSAT temporal induction proof finished - \
                          model found for base case: FAIL!\n";
    const PROVED: &str = "Induction step proven: SUCCESS!\n";
    const TRACE: &str = "$scope module logic $end
$var wire 1 n1 \\clk $end
$var wire 4 n2 \\n $end
$var wire 2 n3 \\part.count $end
$var wire 1 n4 $auto$1 $end
$enddefinitions $end
#0
b0000 n2
#1
b1000 n2
0n1
b01 n3
1n4
#2
b1001 n2
0n1
#3
";

    fn prover(file: Option<&str>) -> Result<Prover> {
        let files = BTreeMap::from([("fabric/counter.v".to_owned(), COUNTER.to_owned())]);
        Prover::new(&mut Sources::new(files, &|_| None), None, file, CLOCKS)
    }

    fn output(files: &[(&str, String)]) -> Output {
        Output {
            files: files
                .iter()
                .map(|(n, t)| (n.to_string(), t.clone()))
                .collect(),
            ..Output::default()
        }
    }

    /// The statements are at lines 4 to 6, each checked at the clock edge.
    fn design() -> String {
        let cell = |kind: &str, line: usize| {
            json!({"type": kind, "parameters": {}, "connections": {},
                "attributes": {"src": format!("top.v:{line}.3-{line}.9"), "trg_on_gclk": "1"}})
        };
        let register = json!({"type": "$dff", "parameters": {"CLK_POLARITY": "1"},
            "connections": {"CLK": [2]}});
        json!({"modules": {"counter": {
            "cells": {"r": register, "a": cell("$assert", 4), "b": cell("$assert", 5),
                "c": cell("$cover", 6)},
            "netnames": {"clk": {"bits": [2]}},
        }}})
        .to_string()
    }

    /// Up to the first script about the statements.
    fn read(prover: &mut Prover) -> Run {
        let run = prover.step(Output::default()).unwrap().run.unwrap();
        assert!(
            run.files
                .values()
                .any(|text| text.contains("assert (n < 9)"))
        );
        prover.step(output(&[("read.json", design())])).unwrap();
        let step = prover.step(output(&[("model.json", design())])).unwrap();
        step.run.unwrap()
    }

    #[test]
    fn each_statement_gets_a_result() {
        let mut prover = prover(None).unwrap();
        let run = read(&mut prover);
        assert!(run.script.contains("-tempinduct"), "{}", run.script);
        let log = |text: &str| ("log.txt", text.to_owned());
        let trace = || ("trace.vcd", TRACE.to_owned());

        // Not all at once, so each by itself.
        let step = prover.step(output(&[log(BROKEN)])).unwrap();
        assert_eq!(step.checks, []);
        // The browser keeps the state between two scripts as text.
        let text = serde_json::to_string(&prover).unwrap();
        let mut prover: Prover = serde_json::from_str(&text).unwrap();

        let step = prover.step(output(&[log(BROKEN), trace()])).unwrap();
        let [check] = &step.checks[..] else { panic!() };
        assert_eq!(
            check.print,
            "fabric/counter.v:4: error: this assertion fails at clock 2 in counter"
        );
        assert!(!check.good() && check.trace.is_some());
        // The edge at clock 2 sees the values from before it.
        assert_eq!(check.time, PERIOD);

        // Not proven, until the broken one no longer counts.
        assert_eq!(prover.step(output(&[log("")])).unwrap().checks, []);
        let step = prover.step(output(&[log(BROKEN), trace()])).unwrap();
        assert_eq!(step.checks[0].text, "reached at clock 2");
        assert!(step.run.unwrap().script.contains("top.v:4.3-4.9 %i"));
        let step = prover.step(output(&[log(PROVED)])).unwrap();
        assert_eq!(
            step.checks[0].print,
            "fabric/counter.v:5: proved in counter"
        );
        assert_eq!(step.run, None);
    }

    #[test]
    fn a_proof_of_everything_needs_one_script() {
        let mut prover = prover(Some("counter")).unwrap();
        read(&mut prover);
        let step = prover.step(output(&[("log.txt", PROVED.into())])).unwrap();
        let lines: Vec<usize> = step.checks.iter().map(|check| check.at.line).collect();
        assert_eq!(lines, [4, 5]);
        assert!(step.checks.iter().all(|c| c.outcome == Outcome::Proved));
        let missed = prover.step(output(&[("log.txt", String::new())])).unwrap();
        assert_eq!(
            missed.checks[0].print,
            "fabric/counter.v:6: error: not reached within 20 clocks in counter"
        );
    }

    #[test]
    fn a_slow_proof_is_no_failure() {
        let mut prover = prover(None).unwrap();
        read(&mut prover);
        let slow = || Output {
            timeout: true,
            ..Output::default()
        };
        let mut checks = Vec::new();
        loop {
            let step = prover.step(slow()).unwrap();
            checks.extend(step.checks);
            if step.run.is_none() {
                break;
            }
        }
        assert_eq!(checks.len(), 3);
        assert!(
            checks
                .iter()
                .all(|c| c.good() && c.text.starts_with("gave up"))
        );
    }

    #[test]
    fn errors_name_the_line_in_the_project() {
        let mut prover = prover(None).unwrap();
        prover.step(Output::default()).unwrap();
        let step = prover.step(Output {
            error: Some("top.v:2: ERROR: syntax error, unexpected ';'".into()),
            ..Output::default()
        });
        let step = step.unwrap();
        let problem = step.problem.unwrap();
        assert!(
            problem.starts_with("fabric/counter.v:2: error: syntax"),
            "{problem}"
        );
        assert_eq!(step.run, None);
    }

    #[test]
    fn a_file_without_assertions_is_an_error() {
        let error = prover(Some("fabric/other.v")).unwrap_err().to_string();
        assert!(
            error.starts_with("no assertions in fabric/other.v"),
            "{error}"
        );
    }

    #[test]
    fn a_trace_has_scopes_and_a_clock() {
        let clock = Clock {
            names: ["clk".to_owned()].into(),
            ..Clock::default()
        };
        let (text, steps) = trace(TRACE, "counter", &clock).unwrap();
        assert_eq!(steps, 3);
        assert!(text.contains("$scope module counter $end\n$var wire 1 s0 clk $end"));
        assert!(text.contains("$scope module part $end\n$var wire 2 s2 count [1:0] $end"));
        assert!(!text.contains("$auto"));
        // The first step is before the first edge.
        assert!(text.contains("#0\nb0000 s1\n0s0\n#10\nb1000 s1\nb01 s2\n1s0\n#15\n0s0\n#20\n"));
    }
}
