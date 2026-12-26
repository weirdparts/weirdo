//! `timing!`, `mark!` and `#[equal_time]`.
use super::*;
use proc_macro2::{TokenStream, TokenTree};

/// The rules in a `timing!`, one for each `;`.
pub(crate) fn read(mac: &syn::Macro) -> R<Vec<(Rule, Span)>> {
    let mut rules = Vec::new();
    let mut tokens: Vec<TokenTree> = Vec::new();
    let end = [TokenTree::from(proc_macro2::Punct::new(
        ';',
        proc_macro2::Spacing::Alone,
    ))];
    for token in mac.tokens.clone().into_iter().chain(end) {
        if !matches!(&token, TokenTree::Punct(p) if p.as_char() == ';') {
            tokens.push(token);
            continue;
        }
        if tokens.is_empty() {
            continue;
        }
        rules.push(rule(&std::mem::take(&mut tokens))?);
    }
    Ok(rules)
}

fn rule(tokens: &[TokenTree]) -> R<(Rule, Span)> {
    // The text of each token, to tell which one an error is about.
    let mut text = String::new();
    let mut starts = Vec::new();
    for token in tokens {
        starts.push(text.len());
        text.push_str(&token.to_string());
        let joint =
            matches!(token, TokenTree::Punct(p) if p.spacing() == proc_macro2::Spacing::Joint);
        if !joint {
            text.push(' ');
        }
    }
    match Rule::parse(&text) {
        Ok(rule) => {
            let all: TokenStream = tokens.iter().cloned().collect();
            Ok((rule, all.span()))
        }
        Err(unclear) => {
            let n = starts.partition_point(|start| *start <= unclear.at.start);
            let token = &tokens[n.max(1) - 1];
            Err(syn::Error::new(token.span(), unclear.message))
        }
    }
}

impl Ctx {
    /// Check every rule.
    pub(crate) fn timing(
        &self,
        assembly: &Assembly,
        places: &[Option<(String, usize)>],
        limits: &Limits,
    ) -> R<Vec<Timed>> {
        let mut done = Vec::new();
        if !self.rules.iter().any(|(rule, _)| rule.checks()) {
            return Ok(done);
        }
        let flow = Flow::new(limits.code(&assembly.code, host(&self.vars, &self.commands)));
        let marks = |name: &str| {
            let labels = self.marks.get(name).into_iter().flatten();
            labels.filter_map(|label| assembly.symbol(label)).collect()
        };
        let line = |at: u16| Some(places.get(usize::from(at))?.as_ref()?.1);
        let mut errors: Option<syn::Error> = None;
        for (rule, span) in self.rules.iter().filter(|(rule, _)| rule.checks()) {
            match rule.check(&flow, limits, &marks) {
                Ok(times) => done.push(Timed {
                    line: span.start().line,
                    times,
                }),
                Err(broken) => {
                    let mut message = broken.with_lines(&line);
                    if let Some(name) = rule.marks().find(|name| !self.marks.contains_key(*name)) {
                        message = format!("no code has `mark!({name})`");
                    }
                    let error = syn::Error::new(*span, message);
                    match &mut errors {
                        Some(errors) => errors.combine(error),
                        None => errors = Some(error),
                    }
                }
            }
        }
        errors.map_or(Ok(done), Err)
    }

    /// The clocks that the sides of each `#[equal_time]` need, if some are
    /// not equal yet.
    pub(crate) fn uneven(&self, assembly: &Assembly) -> R<Option<Vec<[u64; 2]>>> {
        if self.equals.is_empty() {
            return Ok(None);
        }
        let mut pads = self.pads.clone();
        let limits = rules::limits([], self.options.clock_hz);
        let flow = Flow::new(limits.code(&assembly.code, host(&self.vars, &self.commands)));
        let mut even = true;
        let mut unclear = None;
        'all: for (equal, pad) in self.equals.iter().zip(&mut pads) {
            let time = |from: &str, to: &str| {
                let at = |label| Event::At(assembly.symbol(label).into_iter().collect());
                let found = flow
                    .between(&at(from), &at(to))
                    .map_err(|trouble| syn::Error::new(equal.at, trouble))?;
                let mut times: Vec<_> = found.into_iter().flat_map(|found| found.times).collect();
                times.dedup();
                Ok::<_, syn::Error>(times)
            };
            let mut sides = [0; 2];
            for (side, label) in sides.iter_mut().zip(&equal.sides) {
                for (from, to) in [(&equal.start, label), (label, &equal.end)] {
                    match time(from, to)?[..] {
                        [(min, max)] if min == max => *side += min,
                        // The condition is known, so this side never runs.
                        [] => {}
                        _ => {
                            // An inner one may have to become equal first.
                            unclear.get_or_insert(syn::Error::new(
                                equal.at,
                                "`#[equal_time]` needs a condition and sides that take one time each. Give every `if` inside `#[equal_time]` too, and don't wait or leave the loop inside",
                            ));
                            continue 'all;
                        }
                    }
                }
            }
            let most = sides[0].max(sides[1]);
            for (side, pad) in sides.iter().zip(pad) {
                *pad += most - side;
                even &= *side == most;
            }
        }
        match unclear {
            Some(unclear) if even => Err(unclear),
            _ => Ok((!even).then_some(pads)),
        }
    }
}
