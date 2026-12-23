//! Engine options: the `AGRV2K_*` / `AGRV2K_*` switches the Python engine reads from its
//! environment, held explicitly so library callers never depend on process state.

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;

/// Registered options with a non-`None` default (`registry.OPTIONS`).
const DEFAULTS: &[(&str, &str)] = &[
    ("AGRV2K_STRICT_POLICY", "release-strict"),
    ("AGRV2K_EXPERIMENTAL_FEATURES", ""),
    ("AGRV2K_DEVICE", "AGRV2KL48"),
    ("AGRV2K_PART", "AG32VF303CCT6"),
    ("AGRV2K_ROUTING_ADMISSION", "release-strict"),
    ("AGRV2K_IO_PULLUP", ""),
    ("AGRV2K_IO_OPEN_DRAIN", ""),
    ("AGRV2K_DIRECT_D_SITES", ""),
    ("AGRV2K_DIRECT_D_EXTRA_SITES", ""),
    ("AGRV2K_NGCLK", "1"),
    ("AGRV2K_CLK_SEAM", "5"),
    ("AGRV2K_SYSCLK", "10"),
    ("AGRV2K_HSE", "8"),
    ("AGRV2K_MCU_XY", "10,5"),
    ("AGRV2K_EDGE_BLACKLIST", ""),
    ("AGRV2K_SOFT_PENALTY", "30"),
    ("AGRV2K_SPAN_STEP", "0.1"),
    ("AGRV2K_WIRE_TIMING_MARGIN", "1.0"),
    ("AGRV2K_CLEAN_SEL_PENALTY", "30"),
];

/// Option values keyed by their environment-variable name.
///
/// Common settings for weirdo builds: `AGRV2K_DEVICE` (`AGRV2KQ32`), `AGRV2K_PART`,
/// `AGRV2K_SYSCLK`, `AGRV2K_HSE`, `AGRV2K_TIMING_MHZ`, `AGRV2K_CORE_INSTANCES`,
/// `AGRV2K_CORE_DIVIDER`, `AGRV2K_Q32_PULLUP`, `AGRV2K_Q32_USB_DIVIDER`,
/// `AGRV2K_Q32_PLL_OSC` and the routing gates the build flow passes to bitgen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    vars: BTreeMap<String, String>,
}

impl Options {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep only the variables the engine reads (`AGRV2K_*`).
    pub fn from_vars<K: Into<String>, V: Into<String>>(
        vars: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        let mut options = Self::new();
        for (key, value) in vars {
            let key = key.into();
            if key.starts_with("AGRV2K_") || key.starts_with("AGRV2K_") {
                options.vars.insert(key, value.into());
            }
        }
        options
    }

    pub fn from_process_env() -> Self {
        Self::from_vars(std::env::vars())
    }

    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) -> &mut Self {
        self.vars.insert(name.into(), value.into());
        self
    }

    pub fn unset(&mut self, name: &str) -> &mut Self {
        self.vars.remove(name);
        self
    }

    pub fn vars(&self) -> &BTreeMap<String, String> {
        &self.vars
    }

    /// `os.environ.get(name)`.
    pub fn env(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }

    /// `os.environ.get(name, default)`.
    pub fn env_or<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.env(name).unwrap_or(default)
    }

    /// `bool(os.environ.get(name))`.
    pub fn env_set(&self, name: &str) -> bool {
        self.env(name).is_some_and(|value| !value.is_empty())
    }

    /// `EngineOptions.raw(name)`: the value, else the registered default.
    pub fn raw(&self, name: &str) -> Option<&str> {
        self.env(name).or_else(|| {
            DEFAULTS
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| *value)
        })
    }

    /// `EngineOptions.raw(name, default)` with a non-`None` default.
    pub fn raw_or<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.env(name).unwrap_or(default)
    }

    /// `EngineOptions.enabled(name)`: presence semantics, any non-empty value (even "0") is true.
    pub fn enabled(&self, name: &str) -> bool {
        self.raw(name).is_some_and(|value| !value.is_empty())
    }

    /// `EngineOptions.integer(name)`.
    pub fn integer(&self, name: &str) -> Result<i64> {
        let value = self
            .raw(name)
            .with_context(|| format!("{name} is not set"))?;
        crate::py::int(value).with_context(|| format!("{name}={value:?} is not an integer"))
    }

    /// `EngineOptions.number(name)`.
    pub fn number(&self, name: &str) -> Result<f64> {
        let value = self
            .raw(name)
            .with_context(|| format!("{name} is not set"))?;
        crate::py::float(value).with_context(|| format!("{name}={value:?} is not a number"))
    }

    /// `EngineOptions.coordinates(name)` for an `xy` (2) or `xyz` (3) option.
    pub fn coordinates(&self, name: &str, expected: usize) -> Result<Vec<i64>> {
        let value = self
            .raw(name)
            .with_context(|| format!("{name} is not set"))?;
        let parts = value
            .split(',')
            .map(crate::py::int)
            .collect::<Result<Vec<_>>>()?;
        if parts.len() != expected {
            bail!("{name} requires {expected} comma-separated integers");
        }
        Ok(parts)
    }
}
