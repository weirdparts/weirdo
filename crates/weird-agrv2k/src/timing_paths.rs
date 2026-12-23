//! Source/destination register groups for timing exceptions.

use crate::{
    ctx::{CellIdx, Ctx},
    id::ids,
};
use anyhow::{Result, ensure};
use std::collections::BTreeSet;

/// A timing exception between two register-name prefixes.
#[derive(Clone, Debug)]
pub struct Rule {
    /// Launch register prefix.
    pub from: String,
    /// Capture register prefix.
    pub to: String,
    /// Capture cycles, mutually exclusive with `false_path`.
    pub multicycle: Option<u32>,
    /// Exclude only this launch/capture pair, including hold checks.
    pub false_path: bool,
}

/// Validate the wire representation before synthesis or timing analysis.
pub fn parse(spec: &str) -> Result<Vec<Rule>> {
    let value: serde_json::Value = serde_json::from_str(spec)?;
    let entries = value
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("timing paths must be an array"))?;
    let mut rules = Vec::new();
    for item in entries {
        let fields = item
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("timing path must be an object"))?;
        ensure!(
            fields
                .keys()
                .all(|k| ["from", "to", "multicycle", "false_path"].contains(&k.as_str())),
            "unknown timing path field"
        );
        let string = |key: &str| -> Result<String> {
            Ok(item[key]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("timing path {key} must be a string"))?
                .to_string())
        };
        let multicycle =
            match fields.get("multicycle") {
                None => None,
                Some(n) => Some(n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(
                    || anyhow::anyhow!("timing path multicycle must be a positive integer"),
                )?),
            };
        let false_path = match fields.get("false_path") {
            None => false,
            Some(b) => b
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("timing path false_path must be a boolean"))?,
        };
        rules.push(Rule {
            from: string("from")?,
            to: string("to")?,
            multicycle,
            false_path,
        });
    }
    let mut pairs = BTreeSet::new();
    for rule in &rules {
        ensure!(
            pairs.insert((rule.from.clone(), rule.to.clone())),
            "duplicate timing path pair"
        );
        ensure!(
            !rule.from.trim().is_empty() && !rule.to.trim().is_empty(),
            "timing path requires nonempty from/to register prefixes"
        );
        ensure!(
            rule.false_path != rule.multicycle.is_some(),
            "timing path requires exactly one of multicycle or false_path"
        );
        ensure!(
            rule.multicycle.is_none_or(|n| n >= 1),
            "timing path multicycle must be at least 1"
        );
    }
    Ok(rules)
}

fn under(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|s| s.is_empty() || s.starts_with('.') || s.starts_with('['))
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Profile {
    rules: Vec<Rule>,
    prefixes: Vec<String>,
    destination_cycles: Vec<(String, f32)>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PairBudget {
    pub false_path: bool,
    pub extra_cycles: f32,
    pub multicycle: bool,
}

impl Profile {
    pub fn from_context(ctx: &Ctx) -> Result<Self> {
        let rules = parse(ctx.env.get("AGRV2K_TIMING_PATHS").unwrap_or("[]"))?;
        let destination_cycles: Vec<_> = ctx
            .env
            .get("AGRV2K_TIMING_MULTICYCLE")
            .unwrap_or("")
            .split(',')
            .filter_map(|s| {
                let (name, cycles) = s.split_once('=')?;
                Some((name.trim().to_string(), cycles.trim().parse::<f32>().ok()?))
            })
            .collect();
        let prefixes: BTreeSet<_> = rules
            .iter()
            .flat_map(|r| [r.from.clone(), r.to.clone()])
            .chain(destination_cycles.iter().map(|(n, _)| n.clone()))
            .collect();
        Ok(Self {
            rules,
            prefixes: prefixes.into_iter().collect(),
            destination_cycles,
        })
    }

    pub fn active(&self) -> bool {
        !self.rules.is_empty()
    }

    pub fn group(&self, ctx: &Ctx, cell: CellIdx) -> usize {
        if !self.active() {
            return 0;
        }
        let q = ctx.port_net(cell, ids::Q).map(|n| ctx.net_name(n));
        self.prefixes
            .iter()
            .enumerate()
            .filter(|(_, p)| q.is_some_and(|q| under(q, p)) || under(ctx.cell_name(cell), p))
            .max_by_key(|(_, p)| p.len())
            .map_or(0, |(i, _)| i + 1)
    }

    /// False path and extra capture cycles beyond destination-wide exceptions.
    pub fn pair(&self, launch: usize, capture: usize) -> PairBudget {
        let Some(from) = launch.checked_sub(1).and_then(|i| self.prefixes.get(i)) else {
            return PairBudget::default();
        };
        let Some(to) = capture.checked_sub(1).and_then(|i| self.prefixes.get(i)) else {
            return PairBudget::default();
        };
        let base = self
            .destination_cycles
            .iter()
            .filter(|(p, _)| under(to, p))
            .map(|(_, n)| *n)
            .fold(1.0f32, f32::max);
        let mut cycles = base;
        let mut untimed = false;
        let mut multicycle = false;
        for r in &self.rules {
            if under(from, &r.from) && under(to, &r.to) {
                untimed |= r.false_path;
                multicycle |= r.multicycle.is_some();
                cycles = cycles.max(r.multicycle.unwrap_or(1) as f32);
            }
        }
        PairBudget {
            false_path: untimed,
            extra_cycles: cycles - base,
            multicycle,
        }
    }
}
