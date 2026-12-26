//! What the host and the pins do in a simulation, from comments such as
//! `// sim: send 41`.
use anyhow::{Result, anyhow, ensure};
use weird_pioc::{PROGRAM_WORDS, sfr, sim::External};

/// A variable in the shared data registers.
#[derive(Clone)]
pub(super) struct Var {
    pub name: String,
    pub address: u8,
    pub bytes: u8,
    pub list: bool,
}

pub(super) struct Step {
    pub line: usize,
    pub action: Action,
}

#[derive(Clone)]
pub(super) enum Action {
    /// Bytes for the words after the program.
    Load(Vec<u8>),
    Set(u8, Vec<u8>),
    Send(u8),
    /// Wait for a reply, and maybe for this one.
    Reply(Option<u8>),
    Check(Var, Vec<u8>),
    Wait(u64),
    Pin(usize, External),
}

/// The steps for the program in `lines` of `text`. Comments between programs
/// are about the next one.
pub(super) fn steps(
    path: &str,
    text: &str,
    (first, last): (usize, usize),
    others: &[(usize, usize)],
    vars: &[Var],
    code: usize,
    clock_hz: u32,
) -> Result<Vec<Step>> {
    // `load` puts its data after the program.
    let [low, high] = (code as u16).to_le_bytes().map(|b| b.to_string());
    let start = others.iter().map(|o| o.1).filter(|l| *l < first).max();
    let after = !others.iter().any(|o| o.0 > last);
    let mut out = Vec::new();
    for (line, text) in (1..).zip(text.lines()) {
        if line <= start.unwrap_or(0) || (line > last && !after) {
            continue;
        }
        let text = text.trim_start();
        let Some(comment) = text.strip_prefix("//").or_else(|| text.strip_prefix(';')) else {
            continue;
        };
        let Some(step) = comment.trim_start().strip_prefix("sim:") else {
            continue;
        };
        let words: Vec<&str> = step
            .split(|c: char| c.is_whitespace() || c == ',' || c == '=')
            .filter(|w| !w.is_empty())
            .map(|w| match w {
                "data.low" => &low,
                "data.high" => &high,
                w => w,
            })
            .collect();
        let actions = action(&words, vars, code, clock_hz)
            .map_err(|e| anyhow!("{path}:{line}: error: {e}"))?;
        out.extend(actions.into_iter().map(|action| Step { line, action }));
    }
    Ok(out)
}

const USE: &str =
    "expected `set NAME 1`, `send 1`, `expect 1`, `wait 10us`, `IO0 low 5us high` or `load 1 2 3`";

fn action(words: &[&str], vars: &[Var], code: usize, clock_hz: u32) -> Result<Vec<Action>> {
    let (&verb, rest) = words.split_first().ok_or_else(|| anyhow!(USE))?;
    let value = |one: &[&str]| -> Result<u8> {
        let [one] = one else {
            return Err(anyhow!("`{verb}` takes one number"));
        };
        byte(one)
    };
    Ok(vec![match verb {
        "load" => {
            ensure!(!rest.is_empty(), "`load` takes bytes");
            let bytes = rest.iter().map(|w| byte(w)).collect::<Result<Vec<_>>>()?;
            let room = (PROGRAM_WORDS - code) * 2;
            ensure!(
                bytes.len() <= room,
                "only {room} bytes fit after the program"
            );
            Action::Load(bytes)
        }
        "send" => Action::Send(value(rest)?),
        "expect" if rest.is_empty() => Action::Reply(None),
        "expect" if rest.len() == 1 && number(rest[0]).is_some() => {
            Action::Reply(Some(value(rest)?))
        }
        "set" | "expect" => {
            let (name, values) = rest
                .split_first()
                .filter(|(_, values)| !values.is_empty())
                .ok_or_else(|| anyhow!("`{verb}` takes a name and a value"))?;
            let var = var(name, vars)?;
            let bytes = var_bytes(&var, values)?;
            if verb == "set" {
                Action::Set(var.address, bytes)
            } else {
                Action::Check(var, bytes)
            }
        }
        "wait" => {
            let (clocks, rest) = time(rest, clock_hz)?;
            ensure!(rest.is_empty(), "`wait` takes one time");
            Action::Wait(clocks)
        }
        "IO0" | "IO1" => {
            let pin = usize::from(verb == "IO1");
            ensure!(!rest.is_empty(), "{verb} is `low`, `high`, `up` or `open`");
            let mut out = Vec::new();
            let mut rest = rest;
            while let Some((&level, more)) = rest.split_first() {
                out.push(Action::Pin(
                    pin,
                    match level {
                        "low" => External::Low,
                        "high" => External::High,
                        "up" => External::PullUp,
                        "open" => External::Float,
                        other => {
                            return Err(anyhow!(
                                "{verb} is `low`, `high`, `up` or `open`, not `{other}`"
                            ));
                        }
                    },
                ));
                rest = more;
                if rest
                    .first()
                    .is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit()))
                {
                    let (clocks, more) = time(rest, clock_hz)?;
                    out.push(Action::Wait(clocks));
                    rest = more;
                }
            }
            return Ok(out);
        }
        other => return Err(anyhow!("unknown step `{other}`; {USE}")),
    }])
}

fn var(name: &str, vars: &[Var]) -> Result<Var> {
    if let Some(var) = vars.iter().find(|v| v.name.eq_ignore_ascii_case(name)) {
        return Ok(var.clone());
    }
    // Any register, by its number.
    let upper = name.to_ascii_uppercase();
    let digits = upper
        .strip_prefix("SFR_DATA_REG")
        .or_else(|| upper.strip_prefix('R'));
    if let Some(n @ 0..=31) = digits.and_then(|d| d.parse::<u8>().ok()) {
        return Ok(Var {
            name: name.into(),
            address: sfr::DATA_REG0 + n,
            bytes: 1,
            list: false,
        });
    }
    let names: Vec<_> = vars.iter().map(|v| v.name.as_str()).collect();
    Err(anyhow!(
        "no variable {name}. The program has {}",
        if names.is_empty() {
            "none; use R0 to R31".into()
        } else {
            names.join(", ")
        }
    ))
}

fn var_bytes(var: &Var, values: &[&str]) -> Result<Vec<u8>> {
    if var.list {
        ensure!(
            values.len() == usize::from(var.bytes),
            "{} takes {} bytes",
            var.name,
            var.bytes
        );
        return values.iter().map(|w| byte(w)).collect();
    }
    let [value] = values else {
        return Err(anyhow!("{} takes one value", var.name));
    };
    if var.bytes == 1 {
        return Ok(vec![byte(value)?]);
    }
    let number = number(value)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| anyhow!("`{value}` is not a number from 0 to 65535"))?;
    Ok(number.to_le_bytes().to_vec())
}

fn number(word: &str) -> Option<u64> {
    let digits = word.replace('_', "");
    match word {
        "true" => return Some(1),
        "false" => return Some(0),
        _ => {}
    }
    if let Some(hex) = digits.strip_prefix("0x") {
        return u64::from_str_radix(hex, 16).ok();
    }
    if let Some(binary) = digits.strip_prefix("0b") {
        return u64::from_str_radix(binary, 2).ok();
    }
    if let [b'\'', c, b'\''] = word.as_bytes() {
        return Some((*c).into());
    }
    digits.parse().ok()
}

fn byte(word: &str) -> Result<u8> {
    number(word)
        .and_then(|n| u8::try_from(n).ok())
        .ok_or_else(|| anyhow!("`{word}` is not a number from 0 to 255"))
}

/// A time such as `1.5us` or `10 clocks`, in clocks.
fn time<'a, 'b>(words: &'b [&'a str], clock_hz: u32) -> Result<(u64, &'b [&'a str])> {
    let wrong = || anyhow!("expected a time such as `10us`, `1.5 ms` or `48 clocks`");
    let (first, mut rest) = words.split_first().ok_or_else(wrong)?;
    let at = first
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '_')
        .unwrap_or(first.len());
    let (amount, mut unit) = first.split_at(at);
    if unit.is_empty() {
        (unit, rest) = rest.split_first().map(|(u, r)| (*u, r)).ok_or_else(wrong)?;
    }
    let amount: f64 = amount.replace('_', "").parse().map_err(|_| wrong())?;
    let hz = f64::from(clock_hz);
    let clocks = match unit {
        "clock" | "clocks" => amount,
        "ns" => amount * hz / 1e9,
        "us" | "µs" | "μs" => amount * hz / 1e6,
        "ms" => amount * hz / 1e3,
        "s" => amount * hz,
        _ => return Err(wrong()),
    };
    Ok((clocks.round() as u64, rest))
}
