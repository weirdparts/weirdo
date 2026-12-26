//! What a program says about its own timing, and whether that is so.
//!
//! One rule is `what: allowed, allowed`:
//!
//! ```text
//! IO0 high: 250..=550 ns, 650..=950 ns
//! IO0 low: 300 ns..
//! IO0 period: 1250 +- 600 ns
//! IO0 falls -> sample: 13..=15 us
//! waits: ..=10 us
//! ```
//!
//! `sample` is a place that the program names. `waits` says how long the
//! program waits for a pin, the host or the timer at most.
use super::{Code, Event, FOREVER, Flow, Path, Span, tidy};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::ops::Range;

const PS: u128 = 1_000_000_000_000;

/// The start or the end of a time.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    Rise(u8),
    Fall(u8),
    /// A named place.
    Mark(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum What {
    Between(Place, Place),
    Waits,
    Clock,
}

/// The shortest and the longest time that is allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Allowed {
    /// In picoseconds, [`FOREVER`] without an end.
    Time(u64, u64),
    Clocks(u64, u64),
}

/// One rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    what: What,
    allowed: Vec<Allowed>,
}

/// A rule that can't be read, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unclear {
    /// The bytes that it is about.
    pub at: Range<usize>,
    /// What to write.
    pub message: String,
}

/// A rule that does not hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    /// What happens instead.
    pub message: String,
    /// How the program gets there.
    pub path: Option<Path>,
}

impl Broken {
    /// The message with the lines of the path. `line` gives those of addresses.
    pub fn with_lines(&self, line: &dyn Fn(u16) -> Option<usize>) -> String {
        let lines = self.path.as_ref().map(|path| lines(path, line));
        match lines.filter(|lines| !lines.is_empty()) {
            Some(lines) if lines.contains([',', ' ']) => {
                format!("{}. See lines {lines}", self.message)
            }
            Some(line) => format!("{}. See line {line}", self.message),
            None => self.message.clone(),
        }
    }
}

/// What the rules of a program are checked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The PIOC's clock.
    pub clock_hz: u32,
    /// The most clocks that a wait takes.
    pub wait: u64,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    /// A number in units of 10^-9.
    Number(u64),
    Word(String),
    Sign(&'static str),
}

const SIGNS: [&str; 7] = ["..=", "..", "->", "+-", "±", ":", ","];

fn tokens(text: &str) -> Result<Vec<(Token, Range<usize>)>, Unclear> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let start = at;
        if c.is_whitespace() {
            at += c.len_utf8();
        } else if c.is_ascii_digit() {
            let digits = |at: usize| {
                let len = text[at..].find(|c: char| !c.is_ascii_digit() && c != '_');
                at + len.unwrap_or(text.len() - at)
            };
            at = digits(at);
            let whole = text[start..at].chars().filter_map(|c| c.to_digit(10));
            let mut value = whole.fold(0u64, |value, digit| {
                value.saturating_mul(10).saturating_add(digit.into())
            });
            value = value.saturating_mul(1_000_000_000);
            if text[at..].starts_with('.')
                && text[at + 1..].starts_with(|c: char| c.is_ascii_digit())
            {
                let from = at + 1;
                at = digits(from);
                let mut unit = 1_000_000_000;
                for digit in text[from..at].chars().filter_map(|c| c.to_digit(10)) {
                    unit /= 10;
                    value = value.saturating_add(u64::from(digit) * unit);
                }
            }
            out.push((Token::Number(value), start..at));
        } else if c.is_alphabetic() || c == '_' {
            let len = text[at..].find(|c: char| !c.is_alphanumeric() && c != '_');
            at += len.unwrap_or(text.len() - at);
            out.push((Token::Word(text[start..at].to_string()), start..at));
        } else if let Some(sign) = SIGNS.iter().find(|sign| text[at..].starts_with(**sign)) {
            at += sign.len();
            out.push((Token::Sign(sign), start..at));
        } else {
            return Err(Unclear {
                at: at..at + c.len_utf8(),
                message: format!("`{c}` has no meaning here"),
            });
        }
    }
    Ok(out)
}

struct Reader {
    tokens: Vec<(Token, Range<usize>)>,
    at: usize,
    end: usize,
}

impl Reader {
    fn unclear<T>(&self, message: impl Into<String>) -> Result<T, Unclear> {
        let at = self.tokens.get(self.at);
        Err(Unclear {
            at: at.map_or(self.end..self.end, |(_, at)| at.clone()),
            message: message.into(),
        })
    }
    fn sign(&mut self, sign: &str) -> bool {
        let is = matches!(self.tokens.get(self.at), Some((Token::Sign(s), _)) if *s == sign);
        self.at += usize::from(is);
        is
    }
    fn word(&mut self) -> Option<String> {
        let Some((Token::Word(word), _)) = self.tokens.get(self.at) else {
            return None;
        };
        self.at += 1;
        Some(word.clone())
    }
    fn number(&mut self) -> Option<u64> {
        let Some((Token::Number(number), _)) = self.tokens.get(self.at) else {
            return None;
        };
        self.at += 1;
        Some(*number)
    }
    /// Picoseconds in a unit, or 0 for clocks.
    fn unit(&mut self) -> Result<Option<u64>, Unclear> {
        let Some((Token::Word(word), _)) = self.tokens.get(self.at) else {
            return Ok(None);
        };
        let unit = match word.as_str() {
            "ns" => 1_000,
            "us" | "µs" | "μs" => 1_000_000,
            "ms" => 1_000_000_000,
            "clk" | "clock" | "clocks" => 0,
            _ => return self.unclear("write the time in `ns`, `us`, `ms` or `clk`"),
        };
        self.at += 1;
        Ok(Some(unit))
    }

    fn place(&mut self) -> Result<Place, Unclear> {
        let Some(word) = self.word() else {
            return self.unclear("name a pin or a place here, such as `IO0 falls` or `sample`");
        };
        let Some(pin) = pin(&word) else {
            return Ok(Place::Mark(word));
        };
        match self.word().as_deref() {
            Some("rises") => Ok(Place::Rise(pin)),
            Some("falls") => Ok(Place::Fall(pin)),
            _ => {
                self.at -= 1;
                self.unclear(format!("write `{word} rises` or `{word} falls` here"))
            }
        }
    }

    fn what(&mut self) -> Result<What, Unclear> {
        let about = |reader: &Self| match reader.tokens.get(reader.at + 1) {
            Some((Token::Word(word), _)) => Some(word.clone()),
            _ => None,
        };
        let first = match self.tokens.get(self.at) {
            Some((Token::Word(word), _)) => word.clone(),
            _ => String::new(),
        };
        if let Some(pin) = pin(&first) {
            let (from, to) = match about(self).as_deref() {
                Some("high") => (Place::Rise(pin), Place::Fall(pin)),
                Some("low") => (Place::Fall(pin), Place::Rise(pin)),
                Some("period") => (Place::Rise(pin), Place::Rise(pin)),
                Some("rises" | "falls") => return self.way(),
                _ => {
                    self.at += 1;
                    return self.unclear(format!(
                        "write `{first} high`, `{first} low`, `{first} period` or `{first} falls -> place`"
                    ));
                }
            };
            self.at += 2;
            return Ok(What::Between(from, to));
        }
        let alone = !matches!(self.tokens.get(self.at + 1), Some((Token::Sign("->"), _)));
        match first.as_str() {
            "waits" if alone => {
                self.at += 1;
                Ok(What::Waits)
            }
            "clock" if alone => {
                self.at += 1;
                Ok(What::Clock)
            }
            _ => self.way(),
        }
    }
    fn way(&mut self) -> Result<What, Unclear> {
        let from = self.place()?;
        if !self.sign("->") {
            return self.unclear("write `from -> to`, or `IO0 high`");
        }
        Ok(What::Between(from, self.place()?))
    }

    fn allowed(&mut self) -> Result<Allowed, Unclear> {
        let start = self.at;
        let first = self.number();
        let first_unit = if first.is_some() { self.unit()? } else { None };
        let (from, to, unit, from_unit);
        if self.sign("+-") || self.sign("±") {
            let (Some(middle), Some(by)) = (first, self.number()) else {
                return self.unclear("write a number here");
            };
            unit = self.unit()?;
            from_unit = first_unit;
            (from, to) = (Some((middle, by)), None);
        } else if self.sign("..=") || self.sign("..") {
            let last = self.number();
            unit = if last.is_some() { self.unit()? } else { None };
            from_unit = first_unit;
            (from, to) = (first.map(|first| (first, 0)), last);
            if first.is_none() && last.is_none() {
                return self.unclear("write a time here, such as `250..=550 ns`");
            }
        } else {
            if first.is_none() {
                return self.unclear("write a time here, such as `250..=550 ns`");
            }
            unit = first_unit;
            from_unit = first_unit;
            (from, to) = (first.map(|first| (first, 0)), first);
        }
        let Some(last_unit) = unit.or(from_unit) else {
            return self.unclear("add `ns`, `us`, `ms` or `clk`");
        };
        let from_unit = from_unit.unwrap_or(last_unit);
        if (from_unit == 0) != (last_unit == 0) {
            self.at = start;
            return self.unclear("use times or clocks for both ends");
        }
        let scaled = |number: u64, unit: u64| {
            let value = u128::from(number) * u128::from(unit.max(1)) / 1_000_000_000;
            u64::try_from(value).unwrap_or(FOREVER)
        };
        let (min, max) = match (from, to) {
            (Some((middle, by)), None) if by > 0 => {
                let (middle, by) = (scaled(middle, from_unit), scaled(by, last_unit));
                (middle.saturating_sub(by), middle.saturating_add(by))
            }
            (from, to) => (
                from.map_or(0, |(from, _)| scaled(from, from_unit)),
                to.map_or(FOREVER, |to| scaled(to, last_unit)),
            ),
        };
        if min > max {
            self.at = start;
            return self.unclear("the first time is longer than the last one");
        }
        Ok(if last_unit == 0 {
            Allowed::Clocks(min, max)
        } else {
            Allowed::Time(min, max)
        })
    }
}

/// `IO0` or `IO1`.
fn pin(word: &str) -> Option<u8> {
    ["IO0", "IO1"]
        .iter()
        .position(|pin| pin.eq_ignore_ascii_case(word))
        .map(|pin| pin as u8)
}

impl Rule {
    /// Read a rule.
    pub fn parse(text: &str) -> Result<Self, Unclear> {
        let mut reader = Reader {
            tokens: tokens(text)?,
            at: 0,
            end: text.trim_end().len(),
        };
        let what = reader.what()?;
        if !reader.sign(":") {
            return reader.unclear("write `:` and the allowed times here");
        }
        if what == What::Clock {
            return reader.clock();
        }
        let mut allowed = vec![reader.allowed()?];
        while reader.sign(",") {
            if reader.at < reader.tokens.len() {
                allowed.push(reader.allowed()?);
            }
        }
        if reader.at < reader.tokens.len() {
            return reader.unclear("write `,` between the allowed times");
        }
        if what == What::Waits
            && (allowed.len() > 1
                || matches!(
                    allowed[0],
                    Allowed::Time(_, FOREVER) | Allowed::Clocks(_, FOREVER)
                ))
        {
            reader.at = 0;
            return reader.unclear("write the longest wait, such as `waits: ..=10 us`");
        }
        Ok(Self { what, allowed })
    }

    /// The places that the rule names.
    pub fn marks(&self) -> impl Iterator<Item = &str> {
        let places = match &self.what {
            What::Between(from, to) => vec![from, to],
            _ => Vec::new(),
        };
        places.into_iter().filter_map(|place| match place {
            Place::Mark(name) => Some(name.as_str()),
            _ => None,
        })
    }

    /// Whether it says something about the program, not about the world.
    pub fn checks(&self) -> bool {
        matches!(self.what, What::Between(..))
    }

    /// Check the rule. `marks` gives the addresses of a named place.
    ///
    /// Returns every time that can pass, in clocks.
    pub fn check(
        &self,
        flow: &Flow,
        limits: &Limits,
        marks: &dyn Fn(&str) -> Vec<u16>,
    ) -> Result<Vec<Span>, Broken> {
        let What::Between(from, to) = &self.what else {
            return Ok(Vec::new());
        };
        let broken = |message: String| {
            Err(Broken {
                message,
                path: None,
            })
        };
        let event = |place: &Place| match place {
            Place::Rise(pin) => Ok(Event::Rise(*pin)),
            Place::Fall(pin) => Ok(Event::Fall(*pin)),
            Place::Mark(name) => match marks(name) {
                places if places.is_empty() => Err(Broken {
                    message: format!("the program has no place `{name}`"),
                    path: None,
                }),
                places => Ok(Event::At(places)),
            },
        };
        let (start, end) = (event(from)?, event(to)?);
        let found = match flow.between(&start, &end) {
            Ok(found) => found,
            Err(trouble) => {
                return Err(Broken {
                    message: trouble.to_string(),
                    path: Some(Path {
                        places: vec![trouble.at()],
                        open: None,
                    }),
                });
            }
        };
        if found.is_empty() {
            return broken(format!("{} never happens", from.name()));
        }
        // A pin changes when its instruction ends, a place is where one starts.
        let pin = |place: &Place| u64::from(!matches!(place, Place::Mark(_)));
        let shift = |time: u64| match time {
            FOREVER => FOREVER,
            time => time + pin(to) - pin(from),
        };
        let allowed: Vec<Span> = self
            .allowed
            .iter()
            .map(|allowed| allowed.clocks(limits.clock_hz))
            .collect();
        let mut all = Vec::new();
        for found in &found {
            for &(min, max) in &found.times {
                let (least, most) = (shift(min), shift(max));
                let fits = |time: u64| allowed.iter().any(|(a, b)| (*a..=*b).contains(&time));
                if allowed.iter().any(|(a, b)| *a <= least && most <= *b) {
                    all.push((least, most));
                    continue;
                }
                let time = if fits(least) { max } else { min };
                let path = flow.path(&start, &end, found.from, time);
                return Err(Broken {
                    message: self.explain(from, to, shift(time), path.as_ref(), limits),
                    path,
                });
            }
        }
        if all.is_empty() {
            return broken(format!(
                "after {}, the program never gets to {}",
                from.name(),
                to.name()
            ));
        }
        tidy(&mut all);
        Ok(all)
    }

    fn explain(
        &self,
        from: &Place,
        to: &Place,
        time: u64,
        path: Option<&Path>,
        limits: &Limits,
    ) -> String {
        let what = match (from, to) {
            (Place::Rise(a), Place::Fall(b)) if a == b => format!("IO{a} can stay high for"),
            (Place::Fall(a), Place::Rise(b)) if a == b => format!("IO{a} can stay low for"),
            (Place::Rise(a), Place::Rise(b)) if a == b => format!("a period of IO{a} can take"),
            _ => format!("{} to {} can take", from.name(), to.name()),
        };
        if time == FOREVER {
            return match path.and_then(|path| path.open) {
                Some(_) if limits.wait == FOREVER => {
                    format!(
                        "{what} any time, as a loop or a wait on the way has no end that is known. If it waits for a pin, add a limit such as `waits: ..=10 us`"
                    )
                }
                _ => format!("{what} any time, as a loop on the way has no end that is known"),
            };
        }
        let allowed: Vec<String> = self.allowed.iter().map(Allowed::text).collect();
        format!(
            "{what} {}, but it has to be {}",
            shown(time, limits.clock_hz),
            allowed.join(" or ")
        )
    }
}

impl Reader {
    fn clock(&mut self) -> Result<Rule, Unclear> {
        let number = self.number();
        let unit = match self.word().as_deref() {
            Some("MHz") => 1_000_000,
            Some("kHz") => 1_000,
            Some("Hz") => 1,
            _ => 0,
        };
        let hz = number.map(|n| u128::from(n) * unit / 1_000_000_000);
        match hz.and_then(|hz| u32::try_from(hz).ok()) {
            Some(hz @ 1..) if self.at == self.tokens.len() => Ok(Rule {
                what: What::Clock,
                allowed: vec![Allowed::Clocks(hz.into(), hz.into())],
            }),
            _ => {
                self.at = 2;
                self.unclear("write the clock such as `clock: 48 MHz`")
            }
        }
    }
}

impl Place {
    fn name(&self) -> String {
        match self {
            Self::Rise(pin) => format!("IO{pin} rising"),
            Self::Fall(pin) => format!("IO{pin} falling"),
            Self::Mark(name) => format!("`{name}`"),
        }
    }
}

impl Allowed {
    /// The clocks that lie inside.
    fn clocks(&self, clock_hz: u32) -> Span {
        let hz = u128::from(clock_hz);
        match *self {
            Self::Clocks(min, max) => (min, max),
            Self::Time(min, max) => (
                (u128::from(min) * hz).div_ceil(PS) as u64,
                if max == FOREVER {
                    FOREVER
                } else {
                    (u128::from(max) * hz / PS) as u64
                },
            ),
        }
    }
    fn text(&self) -> String {
        let (min, max, text): (_, _, fn(u64) -> String) = match *self {
            Self::Clocks(min, max) => (min, max, clocks),
            Self::Time(min, max) => (min, max, time),
        };
        match (min, max) {
            (0, FOREVER) => "any time".into(),
            (min, FOREVER) => format!("at least {}", text(min)),
            (0, max) => format!("at most {}", text(max)),
            (min, max) if min == max => text(min),
            (min, max) => format!("{} to {}", text(min), text(max)),
        }
    }
}

fn clocks(n: u64) -> String {
    format!("{n} clock{}", if n == 1 { "" } else { "s" })
}

/// Picoseconds as a time with at most four digits that count.
pub(crate) fn time(ps: u64) -> String {
    let (unit, name) = match ps {
        0..1_000_000 => (1_000, "ns"),
        1_000_000..1_000_000_000 => (1_000_000, "us"),
        1_000_000_000..1_000_000_000_000 => (1_000_000_000, "ms"),
        _ => (1_000_000_000_000, "s"),
    };
    let digits = match ps / unit {
        0..10 => 3,
        10..100 => 2,
        100..1000 => 1,
        _ => 0,
    };
    let digits = if name == "ns" { 0 } else { digits };
    let text = format!("{:.digits$}", ps as f64 / unit as f64);
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    format!("{text} {name}")
}

/// Clocks as a time and as clocks.
pub fn shown(clocks: u64, clock_hz: u32) -> String {
    let ps = u128::from(clocks) * PS / u128::from(clock_hz.max(1));
    let ps = u64::try_from(ps).unwrap_or(FOREVER);
    format!("{} ({})", time(ps), self::clocks(clocks))
}

/// What a set of rules says about the world.
pub fn limits<'a>(rules: impl IntoIterator<Item = &'a Rule>, clock_hz: u32) -> Limits {
    let mut limits = Limits {
        clock_hz,
        wait: FOREVER,
    };
    let rules: Vec<_> = rules.into_iter().collect();
    for rule in &rules {
        if rule.what == What::Clock
            && let Allowed::Clocks(hz, _) = rule.allowed[0]
        {
            limits.clock_hz = hz as u32;
        }
    }
    for rule in rules {
        if rule.what == What::Waits {
            limits.wait = rule.allowed[0].clocks(limits.clock_hz).1.max(1);
        }
    }
    limits
}

impl Limits {
    /// The code to follow, with the registers that the host may change.
    pub fn code<'a>(&self, words: &'a [u16], host: u32) -> Code<'a> {
        Code {
            words,
            host,
            waits: (1, self.wait),
        }
    }
}

/// The lines of a path, such as `12, 14 to 17, 8 x (18, 19), 20`.
pub fn lines(path: &Path, line: &dyn Fn(u16) -> Option<usize>) -> String {
    let mut own: Vec<usize> = Vec::new();
    for at in path.places.iter().filter_map(|at| line(*at)) {
        if own.last() != Some(&at) {
            own.push(at);
        }
    }
    let mut out: Vec<String> = Vec::new();
    let (mut at, mut done) = (0, 0);
    while at < own.len() {
        let rest = &own[at..];
        let turns = (2..=rest.len() / 2).find_map(|len| {
            let turns = rest.chunks(len).take_while(|turn| *turn == &rest[..len]);
            let count = turns.count();
            (count > 1).then_some((len, count))
        });
        let Some((len, count)) = turns else {
            at += 1;
            continue;
        };
        runs(&own[done..at], &mut out);
        let mut turn = Vec::new();
        runs(&rest[..len], &mut turn);
        out.push(format!("{count} x ({})", turn.join(", ")));
        at += len * count;
        done = at;
    }
    runs(&own[done..], &mut out);
    if out.len() > 12 {
        out.truncate(12);
        out.push("...".into());
    }
    out.join(", ")
}
fn runs(lines: &[usize], out: &mut Vec<String>) {
    for run in lines.chunk_by(|a, b| *b == a + 1) {
        out.push(match run {
            [one] => format!("{one}"),
            [one, two] => format!("{one}, {two}"),
            [first, .., last] => format!("{first} to {last}"),
            [] => continue,
        });
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use crate::asm::assemble;

    fn check(rule: &str, others: &[&str], source: &str) -> Result<Vec<Span>, String> {
        let program = assemble(source).unwrap();
        let rule = Rule::parse(rule).unwrap();
        let others: Vec<_> = others.iter().map(|r| Rule::parse(r).unwrap()).collect();
        let limits = limits(&others, 48_000_000);
        let flow = Flow::new(limits.code(&program.code, 0));
        let marks = |name: &str| program.symbol(name).into_iter().collect();
        rule.check(&flow, &limits, &marks).map_err(|broken| {
            let line = |at: u16| Some(program.locations[usize::from(at)]?.line);
            let path = broken.path.map(|path| lines(&path, &line));
            format!("{} [{}]", broken.message, path.unwrap_or_default())
        })
    }
    fn unclear(rule: &str) -> String {
        let error = Rule::parse(rule).unwrap_err();
        format!("{}: {}", &rule[error.at], error.message)
    }

    const BIT: &str = "
        BS SFR_PORT_DIR, SB_PORT_DIR0
    LOOP: BS SFR_PORT_IO, SB_PORT_OUT0
        RCL SFR_DATA_REG0, F
        JC LONG
        BC SFR_PORT_IO, SB_PORT_OUT0
        JMP LOOP
    LONG: MOVL 10
        MOVA SFR_DATA_REG1
    WAIT: DECSZ SFR_DATA_REG1, F
        JMP WAIT
    DONE: BC SFR_PORT_IO, SB_PORT_OUT0
        JMP LOOP";

    #[test]
    fn times_have_to_fit_one_range() {
        assert_eq!(
            check("IO0 high: 60..=70 ns, 700..=750 ns", &[], BIT),
            Ok(vec![(3, 3), (35, 35)])
        );
        assert_eq!(
            check("IO0 high: ..=100 ns, 0.7 us +- 10 ns", &[], BIT),
            Err("IO0 can stay high for 729 ns (35 clocks), but it has to be at most 100 ns or 690 ns to 710 ns [3 to 5, 8, 9, 9 x (10, 11), 10, 12]".into())
        );
        assert_eq!(
            check("IO0 high: 3 clk, 35 clk", &[], BIT),
            Ok(vec![(3, 3), (35, 35)])
        );
        assert_eq!(
            check("IO0 high: 60..=70ns", &["clock: 24 MHz"], BIT).unwrap_err(),
            "IO0 can stay high for 125 ns (3 clocks), but it has to be 60 ns to 70 ns [3 to 6]"
        );
    }

    #[test]
    fn places_and_edges_start_and_end_a_time() {
        assert_eq!(
            check("IO0 rises -> DONE: 34 clk", &[], BIT),
            Ok(vec![(34, 34)])
        );
        assert_eq!(check("LOOP -> DONE: 35 clk", &[], BIT), Ok(vec![(35, 35)]));
        assert_eq!(
            check("DONE -> IO0 falls: 1 clk", &[], BIT),
            Ok(vec![(1, 1)])
        );
        assert_eq!(
            check("IO0 period: ..=2 us", &[], BIT),
            Ok(vec![(6, 6), (38, 38)])
        );
        assert!(
            check("DONE -> nowhere: 1 clk", &[], BIT)
                .unwrap_err()
                .contains("no place `nowhere`")
        );
        assert!(
            check("IO1 low: 1 clk", &[], BIT)
                .unwrap_err()
                .starts_with("IO1 falling never happens")
        );
    }

    #[test]
    fn waits_need_a_limit() {
        let wait = "
            BS SFR_PORT_DIR, SB_PORT_DIR0
        LOOP: BS SFR_PORT_IO, SB_PORT_OUT0
            WAITB WB_DATA_MW_SR_1
            BC SFR_PORT_IO, SB_PORT_OUT0
            JMP LOOP";
        assert_eq!(
            check("IO0 high: ..=1 ms", &[], wait).unwrap_err(),
            "IO0 can stay high for any time, as a loop or a wait on the way has no end that is known. If it waits for a pin, add a limit such as `waits: ..=10 us` [3 to 5]"
        );
        assert_eq!(
            check("IO0 high: ..=1 ms", &["waits: ..=10 us"], wait),
            Ok(vec![(2, 481)])
        );
        assert_eq!(check("IO0 high: 0 ns..", &[], wait).err(), None::<String>);
    }

    #[test]
    fn says_what_is_not_clear() {
        assert!(unclear("IO0 up: 1 us").starts_with("up: write `IO0 high`"));
        assert!(unclear("IO0 high 1 us").starts_with("1: write `:`"));
        assert!(unclear("IO0 high: 1").starts_with(": add `ns`"));
        assert!(unclear("IO0 high: 1 s").starts_with("s: write the time in"));
        assert!(unclear("IO0 high: 5..=1 us").starts_with("5: the first time is longer"));
        assert!(unclear("IO0 high: 1 clk..=1 us").contains("both ends"));
        assert!(unclear("a: 5 us").contains("from -> to"));
        assert!(unclear("waits: 5 us..").contains("the longest wait"));
        assert!(unclear("clock: 48").contains("48 MHz"));
        assert!(unclear("IO0 high: 1 us 2 us").contains("write `,`"));
        assert!(unclear("IO0 high; 1 us").contains("no meaning"));
    }
}
