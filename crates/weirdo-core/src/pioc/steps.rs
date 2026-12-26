//! What the host and the pins do in a simulation, from comments such as
//! `// sim: send 41`.
use anyhow::{Result, anyhow, ensure};
use std::cell::Cell;
use weird_pioc::{
    PROGRAM_WORDS,
    devices::{self, Dht22, Esc, Hx711, LedTiming, Leds, Receiver},
    sfr,
    sim::External,
};
use weird_pioc_compiler::{HostCommand, Ty};

/// A variable in the shared data registers.
#[derive(Clone)]
pub(super) struct Var {
    pub name: String,
    pub address: u8,
    pub bytes: u8,
    pub list: bool,
    /// Its type in Rust.
    pub kind: String,
    /// What it starts with. Assembly leaves it as it was.
    pub start: Vec<u8>,
    /// Whether the program may change it, not only the host.
    pub written: bool,
    /// The bytes that fit, if it is a queue, and whether the host reads them.
    pub queue: Option<(u8, bool)>,
}

/// What the steps are about.
pub(super) struct About<'a> {
    pub vars: &'a [Var],
    pub commands: &'a [HostCommand],
    /// The words of the program.
    pub code: usize,
    pub clock_hz: u32,
    /// Where the encoder is.
    pub turned: Cell<i32>,
}

/// What a command returned.
#[derive(Clone)]
pub(super) struct Returned {
    pub command: String,
    pub ty: Ty,
    /// The first register of a `u16`.
    pub address: u8,
    pub expected: Option<String>,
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
    /// Write the arguments of a command, then its number.
    Call(u8, Vec<u8>, u8),
    /// Wait until a command returns.
    Returned(Returned),
    /// Add a byte to a queue.
    Push(Var, u8),
    /// Wait for the next bytes in a queue.
    Pop(Var, Vec<u8>),
    /// Wait for a reply, and maybe for this one.
    Reply(Option<u8>),
    Check(Var, Vec<u8>),
    Wait(u64),
    Pin(usize, External),
    /// Connect a device before the program starts.
    Attach(usize, Part),
    /// Tell what a device sends in the steps after it.
    Plays(usize, Wire),
    /// Wait for the next colors of the LEDs on a pin.
    Colors(usize, Vec<[u8; 3]>),
    /// Wait for text on a pin.
    Text(usize, Vec<u8>),
    /// Wait for a throttle on a pin.
    Throttle(usize, u16),
}

#[derive(Clone)]
pub(super) enum Part {
    Leds(Leds),
    /// In degrees Celsius.
    Thermometer(f64),
    Receiver(u32, Receiver),
    Dht22(Dht22),
    Hx711(Hx711),
    Esc(Esc),
}

/// How a pin talks, for the decoders of the waves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Wire {
    Leds,
    #[serde(rename = "onewire")]
    Bus,
    Nec,
    Uart {
        baud: u32,
    },
}

/// The steps for the program in `lines` of `text`. Comments between programs
/// are about the next one.
pub(super) fn steps(
    path: &str,
    text: &str,
    (first, last): (usize, usize),
    others: &[(usize, usize)],
    about: &About,
) -> Result<Vec<Step>> {
    // `load` puts its data after the program.
    let [low, high] = (about.code as u16).to_le_bytes().map(|b| b.to_string());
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
        let words: Vec<&str> = split(step)
            .into_iter()
            .map(|w| match w {
                "data.low" => &low,
                "data.high" => &high,
                w => w,
            })
            .collect();
        let actions = action(&words, about).map_err(|e| anyhow!("{path}:{line}: error: {e}"))?;
        out.extend(actions.into_iter().map(|action| Step { line, action }));
    }
    Ok(out)
}

const USE: &str = "expected `set NAME 1`, `call name(1)`, `send 1`, `expect 1`, `wait 10us`, `IO0 low 5us high`, `IO0 leds 8` or `load 1 2 3`";

/// The words of a step. A text in quotes is one of them.
fn split(step: &str) -> Vec<&str> {
    let between = |c: char| c.is_whitespace() || matches!(c, ',' | '=' | '(' | ')' | '[' | ']');
    let mut words = Vec::new();
    let mut rest = step.trim_start_matches(between);
    while !rest.is_empty() {
        let end = if rest.starts_with('"') {
            let mut escaped = false;
            let end = rest.char_indices().skip(1).find(|(_, c)| {
                let end = *c == '"' && !escaped;
                escaped = *c == '\\' && !escaped;
                end
            });
            end.map(|(at, _)| at + 1)
        } else {
            rest.find(between)
        };
        let (word, more) = rest.split_at(end.unwrap_or(rest.len()));
        words.push(word);
        rest = more.trim_start_matches(between);
    }
    words
}

/// The bytes of a text such as `"Hi\n"`.
fn text(word: &str) -> Result<Vec<u8>> {
    let own = word.strip_prefix('"').and_then(|w| w.strip_suffix('"'));
    let own = own.ok_or_else(|| anyhow!("put the text in quotes, such as `\"Hello\"`"))?;
    let mut out = Vec::new();
    let mut chars = own.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend(c.encode_utf8(&mut [0; 4]).bytes());
            continue;
        }
        out.push(match chars.next() {
            Some('n') => b'\n',
            Some('r') => b'\r',
            Some('t') => b'\t',
            Some('0') => 0,
            Some(c @ ('\\' | '"')) => c as u8,
            Some('x') => {
                let digits: String = chars.by_ref().take(2).collect();
                u8::from_str_radix(&digits, 16)
                    .map_err(|_| anyhow!("`\\x` takes two hexadecimal digits"))?
            }
            _ => {
                return Err(anyhow!(
                    "use `\\n`, `\\r`, `\\t`, `\\0`, `\\x41`, `\\\\` or `\\\"`"
                ));
            }
        });
    }
    ensure!(!out.is_empty(), "the text is empty");
    Ok(out)
}

/// A color such as `#ff8000`, as red, green and blue.
fn color(word: &str) -> Result<[u8; 3]> {
    let digits = word.strip_prefix('#').filter(|d| d.len() == 6);
    let number = digits.and_then(|d| u32::from_str_radix(d, 16).ok());
    let [_, red, green, blue] = number
        .ok_or_else(|| anyhow!("`{word}` is not a color such as `#ff8000`"))?
        .to_be_bytes();
    Ok([red, green, blue])
}

/// A device or a level on a pin.
fn on_pin(pin: usize, words: &[&str], clock_hz: u32) -> Result<Vec<Action>> {
    let verb = ["IO0", "IO1"][pin];
    let whole = |word: &str| number(word).and_then(|n| u32::try_from(n).ok());
    let baud = |word: &str| {
        let baud = whole(word).filter(|b| (50..=clock_hz / 4).contains(b));
        baud.ok_or_else(|| anyhow!("`{word}` is not a baud rate such as 115200"))
    };
    let play = |wire, pulses: devices::Pulses| {
        let mut out = vec![Action::Plays(pin, wire)];
        for (level, clocks) in pulses {
            let level = if level { External::High } else { External::Low };
            out.extend([Action::Pin(pin, level), Action::Wait(clocks)]);
        }
        out
    };
    Ok(match words {
        ["leds", rest @ ..] => {
            let (count, chip) = match rest {
                [] => ("1", ""),
                [count] => (*count, ""),
                [count, chip] => (*count, *chip),
                _ => return Err(anyhow!("`{verb} leds` takes a number and a kind of LED")),
            };
            let count = whole(count).filter(|n| (1..=2000).contains(n));
            let count = count.ok_or_else(|| anyhow!("{verb} can have 1 to 2000 LEDs"))?;
            let timing = match chip.to_ascii_lowercase().as_str() {
                "" => LedTiming::ANY,
                "ws2812b" => LedTiming::WS2812B,
                "ws2812b-v5" => LedTiming::WS2812B_V5,
                "sk6812" => LedTiming::SK6812,
                _ => {
                    return Err(anyhow!(
                        "`{chip}` is not one of `ws2812b`, `ws2812b-v5` and `sk6812`"
                    ));
                }
            };
            let leds = Leds::new(pin, count as usize, timing, clock_hz);
            vec![Action::Attach(pin, Part::Leds(leds))]
        }
        ["ds18b20", celsius] => {
            let celsius = celsius.parse().ok().filter(|c| (-55.0..=125.0).contains(c));
            let celsius = celsius.ok_or_else(|| anyhow!("a DS18B20 measures -55 to 125 °C"))?;
            vec![Action::Attach(pin, Part::Thermometer(celsius))]
        }
        ["dht22", celsius, percent] => {
            let [celsius, percent] = [celsius, percent].map(|n| n.parse::<f64>().ok());
            let range = |n: Option<f64>, min, max| n.filter(|n| (min..=max).contains(n));
            let (Some(celsius), Some(percent)) =
                (range(celsius, -40.0, 125.0), range(percent, 0.0, 100.0))
            else {
                return Err(anyhow!("a DHT22 measures -40 to 125 °C and 0 to 100 %"));
            };
            let own = Dht22::new(pin, celsius, percent, clock_hz);
            vec![Action::Attach(pin, Part::Dht22(own))]
        }
        ["dht22", ..] => {
            return Err(anyhow!(
                "write a temperature and a humidity, `{verb} dht22 21.5 40`"
            ));
        }
        ["hx711", value] => {
            let value = signed(value).filter(|n| (-0x80_0000..=0x7f_ffff).contains(n));
            let value = value.ok_or_else(|| anyhow!("an HX711 measures -8388608 to 8388607"))?;
            let own = Hx711::new(pin, value, clock_hz);
            vec![Action::Attach(pin, Part::Hx711(own))]
        }
        ["hx711", ..] => return Err(anyhow!("write what it measures, `{verb} hx711 1000`")),
        [name @ ("dshot150" | "dshot300" | "dshot600" | "dshot1200")] => {
            let kilobits = whole(&name["dshot".len()..]).unwrap_or(600);
            let own = Esc::new(pin, kilobits, clock_hz);
            vec![Action::Attach(pin, Part::Esc(own))]
        }
        ["ds18b20", ..] => return Err(anyhow!("write its temperature, `{verb} ds18b20 21.5`")),
        ["uart", rate] => {
            let baud = baud(rate)?;
            vec![Action::Attach(
                pin,
                Part::Receiver(baud, Receiver::new(pin, baud, clock_hz)),
            )]
        }
        ["uart", rate, message] => {
            let baud = baud(rate)?;
            play(
                Wire::Uart { baud },
                devices::serial(&text(message)?, baud, clock_hz),
            )
        }
        ["uart", ..] => return Err(anyhow!("write a baud rate, `{verb} uart 9600 \"Hello\"`")),
        ["nec", "repeat"] => play(Wire::Nec, devices::nec(None, clock_hz)),
        ["nec", address, command] => {
            let address = number(address).and_then(|n| u16::try_from(n).ok());
            let address = address.ok_or_else(|| anyhow!("the address is 0 to 65535"))?;
            play(
                Wire::Nec,
                devices::nec(Some((address, byte(command)?)), clock_hz),
            )
        }
        ["nec", ..] => {
            return Err(anyhow!(
                "write an address and a command, `{verb} nec 0 0x45`"
            ));
        }
        _ => {
            ensure!(!words.is_empty(), "{verb} is `low`, `high`, `up` or `open`");
            let mut out = Vec::new();
            let mut rest = words;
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
                                "{verb} is `low`, `high`, `up` or `open`, or has `leds`, `ds18b20`, `dht22`, `hx711`, `dshot600`, `uart` or `nec`, not `{other}`"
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
            out
        }
    })
}

/// Turn an encoder on both pins.
fn turn(words: &[&str], about: &About) -> Result<Vec<Action>> {
    let wrong = || anyhow!("write the steps and the time of each, `turn 20 100us`");
    let (count, rest) = words.split_first().ok_or_else(wrong)?;
    let count = signed(count).filter(|n| (1..=10_000).contains(&n.abs()));
    let count = count.ok_or_else(|| anyhow!("an encoder turns by 1 to 10000 steps"))?;
    let (clocks, rest) = time(rest, about.clock_hz)?;
    ensure!(rest.is_empty(), wrong());
    let mut out = Vec::new();
    for _ in 0..count.abs() {
        about.turned.set(about.turned.get() + count.signum());
        let levels = devices::quadrature(about.turned.get());
        for (pin, level) in levels.iter().enumerate() {
            let level = if *level {
                External::High
            } else {
                External::Low
            };
            out.push(Action::Pin(pin, level));
        }
        out.push(Action::Wait(clocks));
    }
    Ok(out)
}

/// The bytes of arguments or for a queue. A text is all of its bytes.
fn bytes(words: &[&str]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for word in words {
        if word.starts_with('"') {
            out.extend(text(word)?);
        } else {
            out.push(byte(word)?);
        }
    }
    Ok(out)
}

/// Call a command. A number after its arguments is what it has to return.
fn call(words: &[&str], commands: &[HostCommand]) -> Result<Vec<Action>> {
    let (name, mut rest) = words
        .split_first()
        .ok_or_else(|| anyhow!("`call` takes a command, such as `call start(1)`"))?;
    let command = commands.iter().find(|c| c.name == *name).ok_or_else(|| {
        let names: Vec<_> = commands.iter().map(|c| c.name.as_str()).collect();
        anyhow!(
            "no command {name}. The program has {}",
            if names.is_empty() {
                "none; put `#[command]` before a function".into()
            } else {
                names.join(", ")
            }
        )
    })?;
    let mut arguments = Vec::new();
    for (argument, ty) in &command.arguments {
        let count = if let Ty::Array(n) = ty { *n } else { 1 };
        let missing = || anyhow!("{name} needs `{argument}`, a {}", ty.name());
        let (own, after) = rest.split_at_checked(count.into()).ok_or_else(missing)?;
        let one = || number(own[0]).ok_or_else(missing);
        match ty {
            Ty::U16 => {
                let value = u16::try_from(one()?).map_err(|_| missing())?;
                arguments.extend(value.to_le_bytes());
            }
            _ => {
                for word in own {
                    arguments.push(byte(word)?);
                }
            }
        }
        rest = after;
    }
    let expected = match rest {
        [] => None,
        [value] if command.returns != Ty::Unit => {
            let value = number(value).ok_or_else(|| anyhow!("`{value}` is not a number"))?;
            Some(match command.returns {
                Ty::Bool => (value != 0).to_string(),
                _ => value.to_string(),
            })
        }
        _ => {
            return Err(anyhow!(
                "{name} takes {} arguments",
                command.arguments.len()
            ));
        }
    };
    let address = sfr::DATA_REG0 + command.index;
    let returned = Returned {
        command: command.name.clone(),
        ty: command.returns,
        address: address + command.bytes(),
        expected,
    };
    Ok(vec![
        Action::Call(address, arguments, command.number),
        Action::Returned(returned),
    ])
}

fn action(words: &[&str], about: &About) -> Result<Vec<Action>> {
    let About {
        vars,
        commands,
        code,
        clock_hz,
        ..
    } = *about;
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
            let mut bytes = Vec::new();
            for word in rest {
                if word.starts_with('#') {
                    let [red, green, blue] = color(word)?;
                    bytes.extend([green, red, blue]);
                } else {
                    bytes.push(byte(word)?);
                }
            }
            let room = (PROGRAM_WORDS - code) * 2;
            ensure!(
                bytes.len() <= room,
                "only {room} bytes fit after the program"
            );
            Action::Load(bytes)
        }
        "send" => Action::Send(value(rest)?),
        "call" => return call(rest, commands),
        "turn" => return turn(rest, about),
        "push" => {
            let (name, values) = rest
                .split_first()
                .filter(|(_, values)| !values.is_empty())
                .ok_or_else(|| anyhow!("`push` takes a queue and bytes"))?;
            let var = var(name, vars)?;
            ensure!(
                matches!(var.queue, Some((_, false))),
                "{name} is not a queue that the program empties with `pop`"
            );
            let each = bytes(values)?.into_iter();
            return Ok(each.map(|byte| Action::Push(var.clone(), byte)).collect());
        }
        "expect" if rest.is_empty() => Action::Reply(None),
        "expect" if rest.len() == 1 && number(rest[0]).is_some() => {
            Action::Reply(Some(value(rest)?))
        }
        "expect" if matches!(rest, ["IO0" | "IO1", ..]) => {
            let pin = usize::from(rest[0] == "IO1");
            match rest[1..] {
                [word] if word.starts_with('"') => Action::Text(pin, text(word)?),
                [] => return Err(anyhow!("expect colors or a text on {}", rest[0])),
                [word] if number(word).is_some() => {
                    let throttle = number(word).filter(|n| *n < 2048);
                    let throttle = throttle.ok_or_else(|| anyhow!("a throttle is 0 to 2047"))?;
                    Action::Throttle(pin, throttle as u16)
                }
                ref colors => {
                    Action::Colors(pin, colors.iter().map(|w| color(w)).collect::<Result<_>>()?)
                }
            }
        }
        "set" | "expect" => {
            let (name, values) = rest
                .split_first()
                .filter(|(_, values)| !values.is_empty())
                .ok_or_else(|| anyhow!("`{verb}` takes a name and a value"))?;
            let var = var(name, vars)?;
            if let Some((_, to_host)) = var.queue {
                ensure!(verb == "expect", "{name} is a queue. Use `push {name} 1`");
                ensure!(to_host, "the program empties {name}. Use `push {name} 1`");
                return Ok(vec![Action::Pop(var, bytes(values)?)]);
            }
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
        "IO0" | "IO1" => return on_pin(usize::from(verb == "IO1"), rest, clock_hz),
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
            kind: "u8".into(),
            start: Vec::new(),
            written: true,
            queue: None,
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

fn signed(word: &str) -> Option<i32> {
    word.replace('_', "").parse().ok()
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
