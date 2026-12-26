//! Assertions of the project's Verilog. A circuit is built without them. To
//! prove them, `assert property (@(posedge clk) a |=> b);` is written as the
//! registers and plain assertions that the FPGA tools understand.
use super::sources::{Token, closing, is_system, tokens};
use anyhow::{Context, Result, bail};
use std::{collections::BTreeMap, fmt::Write};

/// Property operators that `concurrent` does not know.
const OPERATORS: [&str; 19] = [
    "until",
    "s_until",
    "throughout",
    "within",
    "intersect",
    "nexttime",
    "s_nexttime",
    "s_eventually",
    "eventually",
    "always",
    "s_always",
    "strong",
    "weak",
    "first_match",
    "or",
    "and",
    "not",
    "iff",
    "implies",
];

const KINDS: [&str; 4] = ["assert", "assume", "cover", "restrict"];

/// Tokens as one line of text.
fn flat(list: &[Token]) -> String {
    let mut out = String::new();
    let mut end = None;
    for &(at, word) in list {
        if end.is_some_and(|end| end != at) {
            out.push(' ');
        }
        out += word;
        end = Some(at + word.len());
    }
    out
}

/// The index after the statement at `at`.
fn statement(list: &[Token], mut at: usize) -> usize {
    if list.get(at).is_some_and(|t| t.1 == "begin") {
        let mut depth = 0;
        while at < list.len() {
            match list[at].1 {
                "begin" => depth += 1,
                "end" => depth -= 1,
                _ => (),
            }
            at += 1;
            if depth == 0 {
                break;
            }
        }
        return at;
    }
    while at < list.len() && list[at].1 != ";" {
        at = match list[at].1 {
            "(" | "[" | "{" => closing(list, at).unwrap_or(list.len()),
            _ => at,
        } + 1;
    }
    at + 1
}

/// What the properties of a module have in common.
#[derive(Default)]
struct Defaults {
    clock: Option<String>,
    disable: Option<String>,
    named: BTreeMap<String, String>,
}

/// The modules of the text that have something to prove.
pub fn provable(text: &str) -> Vec<String> {
    let list = tokens(text);
    let mut module = None;
    let mut found: Vec<String> = Vec::new();
    for (n, (_, word)) in list.iter().enumerate() {
        match *word {
            "module" | "macromodule" => {
                let skip = |t: &&Token| !["automatic", "static"].contains(&t.1);
                module = list[n + 1..].iter().find(skip).map(|t| t.1);
            }
            "endmodule" => module = None,
            "assert" | "cover" => {
                let used = list
                    .get(n + 1)
                    .is_some_and(|t| ["(", "property"].contains(&t.1));
                if let Some(name) = module.filter(|name| used && !found.iter().any(|f| f == name)) {
                    found.push(name.to_owned());
                }
            }
            _ => (),
        }
    }
    found
}

/// What the assertions are for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Assertions {
    /// A circuit has none.
    #[default]
    Build,
    /// Icarus Verilog understands plain assertions only.
    Simulate,
    Prove,
}

/// Rewrite the assertions without moving a line. Returns the ones that weirdo
/// can't check, by line counted from 0.
pub fn assertions(path: &str, text: &mut String, mode: Assertions) -> Vec<(usize, String)> {
    let mut problems = Vec::new();
    if mode != Assertions::Prove && !is_system(path) {
        return problems;
    }
    let list = tokens(text);
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut defaults = Defaults::default();
    // Whether each open block is a `case`, where `A: assert (x);` has no label.
    let mut blocks: Vec<bool> = Vec::new();
    let mut at = 0;
    let mut count = 0;
    while at < list.len() {
        let word = |n: usize| list.get(n).map_or("", |t| t.1);
        let from = list[at].0;
        let end = match list[at].1 {
            "module" | "macromodule" | "interface" => {
                defaults = Defaults::default();
                None
            }
            "begin" => {
                blocks.push(false);
                None
            }
            "case" | "casex" | "casez" => {
                blocks.push(true);
                None
            }
            "end" | "endcase" => {
                blocks.pop();
                None
            }
            "default" if word(at + 1) == "clocking" => {
                let end = (at..list.len()).find(|&n| list[n].1 == "endclocking");
                let open = (at..at + 5).find(|&n| word(n) == "@").map(|n| n + 1);
                if let Some(close) = open.and_then(|open| closing(&list, open)) {
                    defaults.clock = Some(flat(&list[open.unwrap() + 1..close]));
                }
                end
            }
            "default" if word(at + 1) == "disable" => {
                let end = statement(&list, at) - 1;
                let list = &list[(at + 3).min(end)..end];
                let inside = list.len() > 2 && closing(list, 0) == Some(list.len() - 1);
                let list = if inside {
                    &list[1..list.len() - 1]
                } else {
                    list
                };
                defaults.disable = Some(flat(list));
                Some(end)
            }
            "property" if !KINDS.contains(&word(at.wrapping_sub(1))) => {
                let start = statement(&list, at);
                let end = (at..list.len()).find(|&n| list[n].1 == "endproperty");
                if let Some(end) = end {
                    let body = &list[start.min(end)..end];
                    let body = match body.last() {
                        Some((_, ";")) => &body[..body.len() - 1],
                        _ => body,
                    };
                    defaults.named.insert(word(at + 1).to_owned(), flat(body));
                }
                end.map(|end| if word(end + 1) == ":" { end + 2 } else { end })
            }
            kind if KINDS.contains(&kind) && word(at.wrapping_sub(1)) != "." => {
                let property = word(at + 1) == "property";
                let open = at + 1 + usize::from(property);
                let close = closing(&list, open).filter(|_| word(open) == "(");
                if let Some(close) = close {
                    // `assert (x) else $error("no");`
                    let mut end = close + 1;
                    if word(end) != ";" {
                        if word(end) != "else" {
                            end = statement(&list, end);
                        }
                        if word(end) == "else" {
                            end = statement(&list, end + 1);
                        }
                        end -= 1;
                    }
                    let end = end.min(list.len() - 1);
                    let to = list[end].0 + list[end].1.len();
                    let label = at >= 2
                        && word(at - 1) == ":"
                        && (property
                            || blocks.last() != Some(&true)
                            || word(at.wrapping_sub(3)) == ":");
                    let from = if label { list[at - 2].0 } else { from };
                    let kind = if kind == "restrict" { "assume" } else { kind };
                    let inner = flat(&list[open + 1..close]);
                    at = end;
                    let code = match mode {
                        Assertions::Build if property => String::new(),
                        Assertions::Build => ";".to_owned(),
                        Assertions::Simulate if !property => {
                            at += 1;
                            continue;
                        }
                        Assertions::Simulate if kind == "cover" => String::new(),
                        Assertions::Prove if !property => format!("{kind} ({inner});"),
                        _ => {
                            count += 1;
                            let action = match mode {
                                Assertions::Simulate => flat(&list[close + 1..=end]),
                                _ => ";".to_owned(),
                            };
                            concurrent(mode, kind, &inner, &action, &defaults, count)
                                .unwrap_or_else(|error| {
                                    let line = text[..from].matches('\n').count();
                                    problems.push((line, format!("{error:#}")));
                                    String::new()
                                })
                        }
                    };
                    edits.push((from, to, code));
                }
                None
            }
            _ => None,
        };
        if let Some(end) = end {
            let end = end.min(list.len() - 1);
            edits.push((from, list[end].0 + list[end].1.len(), String::new()));
            at = end;
        }
        at += 1;
    }
    for (from, to, mut code) in edits.into_iter().rev() {
        let lines = text[from..to].matches('\n').count();
        code.push_str(&"\n".repeat(lines));
        text.replace_range(from..to, &code);
    }
    problems
}

/// Where an operator of several characters, such as `|->`, is outside brackets.
fn find(list: &[Token], operator: &str) -> Option<usize> {
    let mut at = 0;
    while at < list.len() {
        if operator.char_indices().all(|(n, c)| {
            list.get(at + n) == Some(&(list[at].0 + n, &operator[n..n + c.len_utf8()]))
        }) {
            return Some(at);
        }
        at = match list[at].1 {
            "(" | "[" | "{" => closing(list, at)?,
            _ => at,
        } + 1;
    }
    None
}

/// `a ##1 b` as each expression with the clocks before it.
fn sequence(mut list: &[Token]) -> Result<Vec<(usize, String)>> {
    while list.first().is_some_and(|t| t.1 == "(")
        && closing(list, 0) == Some(list.len() - 1)
        && find(&list[1..list.len() - 1], "##").is_some()
    {
        list = &list[1..list.len() - 1];
    }
    let mut out = Vec::new();
    let mut delay = 0;
    loop {
        let end = find(list, "##").unwrap_or(list.len());
        let part = &list[..end];
        for (n, (_, word)) in part.iter().enumerate() {
            let next = part.get(n + 1).map_or("", |t| t.1);
            let repeat = *word == "[" && matches!(next, "*" | "=" | "-");
            if repeat || OPERATORS.contains(word) {
                let word = if repeat { &format!("[{next}") } else { *word };
                bail!(
                    "weirdo can't check {word} in a property yet. Use |->, |=> and delays such as ##2"
                );
            }
        }
        if !part.is_empty() {
            out.push((delay, flat(part)));
            delay = 0;
        } else if end == list.len() || !out.is_empty() {
            bail!("this property is not finished");
        }
        if end == list.len() {
            return Ok(out);
        }
        let count = list.get(end + 2).map_or("", |t| t.1);
        delay += count
            .parse::<usize>()
            .ok()
            .filter(|n| *n <= 64)
            .with_context(|| {
                format!("weirdo can't check a delay of ##{count} yet. Use a number up to 64")
            })?;
        list = &list[end + 3..];
    }
}

/// How many clocks back the property looks.
fn history(list: &[Token]) -> usize {
    let mut most = 0;
    for (n, (_, word)) in list.iter().enumerate() {
        if ["$rose", "$fell", "$stable", "$changed"].contains(word) {
            most = most.max(1);
        } else if *word == "$past" {
            let close = closing(list, n + 1).unwrap_or(n + 1);
            let count = match list[n + 1..close] {
                [.., (_, ","), (_, count)] => count.parse().unwrap_or(1),
                _ => 1,
            };
            most = most.max(count);
        }
    }
    most
}

/// `$rose(x)` and the like as registers, which Icarus Verilog needs.
/// Returns the property, the registers and their updates.
fn remember(list: &[Token], number: usize) -> Result<(String, String, String)> {
    let (mut text, mut registers, mut updates) = (String::new(), String::new(), String::new());
    let mut from = 0;
    let mut count = 0;
    while let Some(at) = (from..list.len())
        .find(|&n| ["$past", "$rose", "$fell", "$stable", "$changed"].contains(&list[n].1))
    {
        let call = list[at].1;
        let close = closing(list, at + 1).filter(|_| list.get(at + 1).is_some_and(|t| t.1 == "("));
        let close = close.context("this property is not finished")?;
        if call == "$past" {
            bail!("the simulator can't check $past. Use |=> or $stable, or run Prove");
        }
        let now = flat(&list[at + 2..close]);
        let last = format!("weird_last_{number}_{count}");
        count += 1;
        let (width, now) = match call {
            "$rose" | "$fell" => ("", format!("(({now}) & 1'b1)")),
            _ => ("[1023:0] ", format!("{{{now}}}")),
        };
        write!(registers, "reg {width}{last}; ")?;
        write!(updates, "{last} <= {now}; ")?;
        write!(
            text,
            "{} {} ",
            flat(&list[from..at]),
            match call {
                "$rose" => format!("(!{last} && {now})"),
                "$fell" => format!("({last} && !{now})"),
                "$stable" => format!("({last} == {now})"),
                _ => format!("({last} != {now})"),
            }
        )?;
        from = close + 1;
    }
    text += &flat(&list[from..]);
    Ok((text, registers, updates))
}

fn concurrent(
    mode: Assertions,
    kind: &str,
    text: &str,
    action: &str,
    defaults: &Defaults,
    number: usize,
) -> Result<String> {
    let text = defaults.named.get(text).map_or(text, String::as_str);
    let all = tokens(text);
    let mut list = &all[..];
    let mut clock = defaults.clock.clone();
    let mut disable = defaults.disable.clone();
    if let [(_, "@"), (_, "("), ..] = list {
        let close = closing(list, 1).context("this property is not finished")?;
        clock = Some(flat(&list[2..close]));
        list = &list[close + 1..];
    }
    if let [(_, "disable"), (_, "iff"), (_, "("), ..] = list {
        let close = closing(list, 2).context("this property is not finished")?;
        disable = Some(flat(&list[3..close]));
        list = &list[close + 1..];
    }
    let clock = clock.context("this property needs a clock, such as @(posedge clk)")?;

    let past = history(list);
    let (plain, memory, updates) = if mode == Assertions::Simulate {
        remember(list, number)?
    } else {
        (flat(list), String::new(), String::new())
    };
    let all = tokens(&plain);
    let list = &all[..];

    let mut registers = 0;
    let mut code = String::new();
    // Whether the property got this far, at this clock.
    let mut matched: Option<String> = None;
    let mut wait = |matched: &mut Option<String>, clocks: usize, code: &mut String| {
        for _ in 0..clocks {
            let register = format!("weird_seq_{number}_{registers}");
            registers += 1;
            let now = matched.as_deref().unwrap_or("1'b1");
            write!(code, "{register} <= {now}; ").unwrap();
            *matched = Some(register);
        }
    };
    let and = |matched: &Option<String>, part: &str| {
        Some(match matched {
            Some(before) => format!("{before} && ({part})"),
            None => format!("({part})"),
        })
    };
    // There is no value before the first clock.
    wait(&mut matched, past, &mut code);
    let implication = find(list, "|->")
        .map(|at| (at, 0))
        .or_else(|| find(list, "|=>").map(|at| (at, 1)));
    let checked = match implication {
        Some((at, extra)) => {
            for (delay, part) in sequence(&list[..at])? {
                wait(&mut matched, delay, &mut code);
                matched = and(&matched, &part);
            }
            wait(&mut matched, extra, &mut code);
            &list[at + 3..]
        }
        None => list,
    };
    let parts = sequence(checked)?;
    let last = parts.len() - 1;
    for (n, (delay, part)) in parts.into_iter().enumerate() {
        wait(&mut matched, delay, &mut code);
        if kind != "cover" || n == last {
            match &matched {
                Some(matched) => write!(code, "if ({matched}) {kind} ({part}){action} ")?,
                None => write!(code, "{kind} ({part}){action} ")?,
            }
        }
        matched = and(&matched, &part);
    }
    let names: Vec<String> = (0..registers)
        .map(|n| format!("weird_seq_{number}_{n}"))
        .collect();
    let mut out = memory;
    if !names.is_empty() {
        write!(out, "reg {} = 0; ", names.join(" = 0, "))?;
    }
    write!(out, "always @({clock}) ")?;
    if !updates.is_empty() {
        write!(out, "begin {updates}")?;
    }
    match disable {
        Some(disable) => {
            write!(out, "if ({disable}) begin ")?;
            for name in &names {
                write!(out, "{name} <= 0; ")?;
            }
            write!(out, "end else begin {code}end")?;
        }
        None => write!(out, "begin {code}end")?,
    }
    if !updates.is_empty() {
        out += " end";
    }
    Ok(out)
}
