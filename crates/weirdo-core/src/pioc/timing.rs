//! How long the lines and loops of a program take, for the editor.
use serde::Serialize;
use std::{collections::BTreeMap, ops::RangeInclusive};
use weird_pioc::{
    asm::Assembly,
    timing::{FOREVER, Flow, Span, rules::Limits},
};
use weird_pioc_compiler::Compiled;

/// What to know about a program beside its code.
pub(super) struct Timing {
    limits: Limits,
    /// The registers that the host can change.
    host: u32,
    /// The line of each word.
    lines: Vec<Option<usize>>,
    /// The addresses of each loop, and its line. Assembly has only jumps.
    loops: Option<Vec<(RangeInclusive<u16>, usize)>>,
    rules: Vec<(usize, Vec<Span>)>,
    /// The generated assembly of each word, after its labels.
    words: Vec<Word>,
    /// The data registers in use, and how deep calls go.
    used: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Serialize)]
struct Word {
    /// The line in Rust.
    line: Option<usize>,
    labels: Vec<String>,
    text: String,
}

/// Fewest and most clocks, without the most if there is no end.
type Clock = (u64, Option<u64>);

#[derive(Debug, Serialize)]
pub(super) struct Clocks {
    /// The clocks of each line, each time that the program gets there.
    clocks: BTreeMap<usize, Vec<Clock>>,
    /// The clocks of one turn of each loop.
    turns: BTreeMap<usize, Vec<Clock>>,
    /// What the rules of the program are about.
    rules: BTreeMap<usize, Vec<Clock>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    words: Vec<Word>,
    #[serde(skip_serializing_if = "Option::is_none")]
    registers: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack: Option<usize>,
}

impl Timing {
    pub fn rust(c: &Compiled) -> Self {
        let line = |at: &Option<(String, usize)>| at.as_ref().map(|at| at.1);
        let lines: Vec<_> = c.places.iter().map(line).collect();
        Self {
            limits: c.limits,
            host: c.host(),
            loops: Some(
                c.loops
                    .iter()
                    .filter(|(at, _)| !at.is_empty())
                    .map(|(at, line)| (at.start..=at.end - 1, *line))
                    .collect(),
            ),
            rules: c.timing.iter().map(|t| (t.line, t.times.clone())).collect(),
            words: words(&c.asm, &c.assembly, &lines),
            lines,
            used: Some((c.registers_used, c.stack_depth)),
        }
    }

    /// `row` is the line in the file of one in the source.
    pub fn assembly(assembly: &Assembly, row: &dyn Fn(usize) -> usize) -> Self {
        let lines = assembly.locations.iter().map(|at| {
            let at = at.filter(|at| at.file == 0)?;
            Some(row(at.line))
        });
        let rules = assembly.timing.iter().filter(|t| t.location.file == 0);
        Self {
            limits: assembly.limits,
            host: 0,
            lines: lines.collect(),
            loops: None,
            rules: rules
                .map(|t| (row(t.location.line), t.times.clone()))
                .collect(),
            words: Vec::new(),
            used: None,
        }
    }

    pub fn clocks(&self, code: &[u16]) -> Clocks {
        let flow = Flow::new(self.limits.code(code, self.host));
        let known = flow.trouble().is_none();
        let mut turns: BTreeMap<usize, Vec<Span>> = BTreeMap::new();
        let loops = self.loops.clone().unwrap_or_else(|| {
            let own = flow.loops().into_iter();
            own.filter_map(|(top, last)| Some((top..=last, (*self.lines.get(usize::from(last))?)?)))
                .collect()
        });
        for (places, line) in loops.iter().filter(|_| known) {
            let inside = |at: u16| places.contains(&at);
            if let Ok(times) = flow.turn(*places.start(), &inside) {
                let all = turns.entry(*line).or_default();
                all.extend(times);
                all.sort_unstable();
                all.dedup();
            }
        }
        turns.retain(|_, times| !times.is_empty());
        let clocks = if known {
            flow.lines(&self.lines)
        } else {
            BTreeMap::new()
        };
        let mut rules: BTreeMap<usize, Vec<Clock>> = BTreeMap::new();
        for (line, times) in &self.rules {
            rules.entry(*line).or_default().extend(shown(times));
        }
        let all = |of: BTreeMap<usize, Vec<Span>>| {
            let each = of.into_iter().map(|(line, times)| (line, shown(&times)));
            each.collect()
        };
        Clocks {
            clocks: all(clocks),
            turns: all(turns),
            rules,
            words: self.words.clone(),
            registers: self.used.map(|used| used.0),
            stack: self.used.map(|used| used.1),
        }
    }
}

fn shown(times: &[Span]) -> Vec<Clock> {
    let end = |time: u64| (time != FOREVER).then_some(time);
    let each = times.iter().map(|(min, max)| (*min, end(*max)));
    // JavaScript has no number for a path without an end.
    each.map(|(min, max)| (if min == FOREVER { 0 } else { min }, max))
        .collect()
}

/// The generated line of each word, from address 1.
fn words(asm: &str, assembly: &Assembly, lines: &[Option<usize>]) -> Vec<Word> {
    let source: Vec<&str> = asm.lines().collect();
    let mut last = 0;
    let mut out = Vec::new();
    for (at, line) in assembly.locations.iter().zip(lines) {
        let Some(at) = at else { continue };
        let before = source.get(last..at.line - 1).unwrap_or_default();
        let labels = before.iter().filter_map(|text| {
            let label = text.trim().strip_suffix(':')?;
            (!label.starts_with(';')).then(|| label.to_owned())
        });
        let text = source.get(at.line - 1).unwrap_or(&"");
        out.push(Word {
            line: *line,
            labels: labels.collect(),
            text: text.split_whitespace().collect::<Vec<_>>().join(" "),
        });
        last = at.line;
    }
    out
}
