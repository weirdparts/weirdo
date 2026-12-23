//! Environment switches of `agrv2k.cc` lines 1-2145 (and the few the loaders
//! read), as `Ctx` methods over the build's [`Env`](crate::env::Env).
//!
//! A C++ helper with a function-local `static` cache becomes a method here,
//! caching through `ctx.env.memo`. A switch whose C++ parse can `log_error`
//! from a `const` or router-hot path is checked once by [`validate_switches`]
//! when the architecture is created, so its accessor returns a plain value.

use super::csv::{atof, to_double};
use crate::ctx::Ctx;
use anyhow::{Result, anyhow, bail};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// Opt-in silicon calibration of the timing model (`AGRV2K_TIMING_CAL`):
/// pip scale by destination-wire family token, and the LUT->F scale.
#[derive(Clone, Debug, PartialEq)]
pub struct TimingCal {
    /// Scale by family token, searched in key order.
    pub pip: BTreeMap<String, f64>,
    /// LUT->F scale.
    pub lut: f64,
    /// Whether the variable was set.
    pub active: bool,
}

impl Default for TimingCal {
    fn default() -> Self {
        TimingCal {
            pip: BTreeMap::new(),
            lut: 1.0,
            active: false,
        }
    }
}

fn parse_timing_cal(spec: Option<&str>) -> Result<TimingCal> {
    let mut cal = TimingCal::default();
    let Some(s) = spec.filter(|s| !s.is_empty()) else {
        return Ok(cal);
    };
    for item in split_items(s) {
        let eq = item.find('=');
        let Some(eq) = eq.filter(|&eq| eq != 0 && eq + 1 < item.len()) else {
            bail!("agrv2k: AGRV2K_TIMING_CAL item '{item}' must be FAMILY=scale");
        };
        let key = &item[..eq];
        let v = to_double(&item[eq + 1..], 0.0);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-faithful
        if !(v > 0.0) {
            bail!("agrv2k: AGRV2K_TIMING_CAL scale for {key} must be > 0");
        }
        if key == "LUT" {
            cal.lut = v;
        } else {
            cal.pip.insert(key.to_string(), v);
        }
    }
    cal.active = true;
    Ok(cal)
}

fn parse_timing_family_ns(spec: Option<&str>) -> Result<BTreeMap<String, f64>> {
    let mut flat = BTreeMap::new();
    let Some(s) = spec.filter(|s| !s.is_empty()) else {
        return Ok(flat);
    };
    for item in split_items(s) {
        let Some(eq) = item.find('=').filter(|&eq| eq != 0 && eq + 1 < item.len()) else {
            bail!("agrv2k: AGRV2K_TIMING_FAMILY_NS item '{item}' must be FAMILY=ns");
        };
        let v = to_double(&item[eq + 1..], -1.0);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-faithful
        if !(v >= 0.0) {
            bail!(
                "agrv2k: AGRV2K_TIMING_FAMILY_NS delay for {} must be >= 0",
                &item[..eq]
            );
        }
        flat.insert(item[..eq].to_string(), v);
    }
    Ok(flat)
}

/// The C++ loop `while (pos < s.size()) { comma = find(',', pos) ... }`: a
/// trailing comma yields no empty last item, an inner `,,` does.
fn split_items(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < s.len() {
        let comma = s[pos..].find(',').map_or(s.len(), |i| pos + i);
        out.push(&s[pos..comma]);
        pos = comma + 1;
    }
    out
}

fn exact_bool(ctx: &Ctx, name: &str) -> Result<bool> {
    match ctx.env.get(name) {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => bail!("agrv2k: {name} must be exactly 0 or 1"),
    }
}

/// Check every switch whose C++ parse fails with `log_error` on a path that
/// cannot return an error here. Called by `Arch::new`.
pub fn validate_switches(ctx: &Ctx) -> Result<()> {
    if let Some(v) = ctx.env.get("AGRV2K_SOURCE_TYPED_XBAR")
        && v != "0"
        && v != "1"
    {
        bail!("agrv2k: AGRV2K_SOURCE_TYPED_XBAR must be exactly 0 or 1 when set");
    }
    parse_timing_cal(ctx.env.get("AGRV2K_TIMING_CAL"))?;
    parse_timing_family_ns(ctx.env.get("AGRV2K_TIMING_FAMILY_NS"))?;
    exact_bool(ctx, "AGRV2K_DUAL_NATIVE_CONTROL")?;
    exact_bool(ctx, "AGRV2K_MIXED_NATIVE_CONTROL")?;
    if let Some(mode) = ctx.env.get("AGRV2K_ROUTE_BOUNDS")
        && mode != "legacy"
        && mode != "directed"
    {
        bail!("agrv2k: AGRV2K_ROUTE_BOUNDS must be legacy or directed");
    }
    Ok(())
}

impl Ctx {
    /// `source_typed_xbar_enabled`: `AGRV2K_SOURCE_TYPED_XBAR`, default on.
    pub fn source_typed_xbar_enabled(&self) -> bool {
        self.env.get("AGRV2K_SOURCE_TYPED_XBAR") != Some("0")
    }

    /// `carry_wide_corridor_enabled`: `AGRV2K_CARRY_WIDE_CORRIDOR`, default on.
    pub fn carry_wide_corridor_enabled(&self) -> bool {
        self.env.get("AGRV2K_CARRY_WIDE_CORRIDOR") != Some("0")
    }

    /// `carry_native_short_cap`.
    pub fn carry_native_short_cap(&self) -> usize {
        if self.carry_wide_corridor_enabled() {
            16
        } else {
            9
        }
    }

    /// `carry_segments_enabled`: `AGRV2K_CARRY_SEGMENTS=1`.
    pub fn carry_segments_enabled(&self) -> bool {
        self.env.get("AGRV2K_CARRY_SEGMENTS") == Some("1")
    }

    /// `timing_cal`: parsed once; logs when active on first use.
    pub fn timing_cal(&self) -> Arc<TimingCal> {
        self.env.memo("AGRV2K_TIMING_CAL", || {
            let cal = parse_timing_cal(self.env.get("AGRV2K_TIMING_CAL"))
                .expect("validated at Arch::new");
            if cal.active {
                self.log.info(format!(
                    "agrv2k: silicon timing calibration active (AGRV2K_TIMING_CAL={})",
                    self.env.get("AGRV2K_TIMING_CAL").unwrap_or_default()
                ));
            }
            cal
        })
    }

    /// `timing_cal_pip_scale`.
    pub fn timing_cal_pip_scale(&self, dst_wire: &str) -> f64 {
        let cal = self.timing_cal();
        if !cal.active {
            return 1.0;
        }
        cal.pip
            .iter()
            .find(|(k, _)| dst_wire.contains(k.as_str()))
            .map_or(1.0, |(_, &v)| v)
    }

    /// `timing_family_ns`: parsed once; logs when set on first use.
    pub fn timing_family_ns(&self) -> Arc<BTreeMap<String, f64>> {
        self.env.memo("AGRV2K_TIMING_FAMILY_NS", || {
            let spec = self.env.get("AGRV2K_TIMING_FAMILY_NS");
            let flat = parse_timing_family_ns(spec).expect("validated at Arch::new");
            if spec.is_some_and(|s| !s.is_empty()) {
                self.log.info(format!(
                    "agrv2k: flat family pip delays active (AGRV2K_TIMING_FAMILY_NS={})",
                    spec.unwrap()
                ));
            }
            flat
        })
    }

    /// `timing_pip_ns`: a flat family delay, else the devdb delay scaled.
    pub fn timing_pip_ns(&self, dst_wire: &str, devdb_ns: f64) -> f64 {
        if let Some((_, &v)) = self
            .timing_family_ns()
            .iter()
            .find(|(k, _)| dst_wire.contains(k.as_str()))
        {
            return v;
        }
        devdb_ns * self.timing_cal_pip_scale(dst_wire)
    }

    /// `system_clock_setup_ns`: the difference of the `AGRV2K_TIMING_MHZ`
    /// and `AGRV2K_FAST_MHZ` periods (negative when the cores' clock is the
    /// faster one), 0 unless both are positive.
    pub fn system_clock_setup_ns(&self) -> f64 {
        let (Some(fast), Some(core)) = (
            self.env.get("AGRV2K_FAST_MHZ"),
            self.env.get("AGRV2K_TIMING_MHZ"),
        ) else {
            return 0.0;
        };
        if atof(fast) <= 0.0 || atof(core) <= 0.0 {
            return 0.0;
        }
        1000.0 / atof(core) - 1000.0 / atof(fast)
    }

    /// `shared_control_enable_admitted`: `AGRV2K_SHARED_CONTROL_ENABLE` set.
    pub fn shared_control_enable_admitted(&self) -> bool {
        self.env.is_set("AGRV2K_SHARED_CONTROL_ENABLE")
    }

    /// `async_clear_admitted`: `AGRV2K_SHARED_CONTROL_ASYNC_CLEAR` set.
    pub fn async_clear_admitted(&self) -> bool {
        self.env.is_set("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR")
    }

    /// `dual_native_control_enabled`: `AGRV2K_DUAL_NATIVE_CONTROL=1`.
    pub fn dual_native_control_enabled(&self) -> bool {
        exact_bool(self, "AGRV2K_DUAL_NATIVE_CONTROL").expect("validated at Arch::new")
    }

    /// `mixed_native_control_enabled`: `AGRV2K_MIXED_NATIVE_CONTROL=1`.
    pub fn mixed_native_control_enabled(&self) -> bool {
        exact_bool(self, "AGRV2K_MIXED_NATIVE_CONTROL").expect("validated at Arch::new")
    }

    /// The experimental direct-D site switches of `qualified_direct_d_site`:
    /// `(AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT, AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT)`.
    pub fn direct_d_site_experiments(&self) -> (bool, bool) {
        (
            self.env.is_set("AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT"),
            self.env.is_set("AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT"),
        )
    }

    /// `AGRV2K_DIRECT_D_EXTRA_SITES`, `;`-separated bel names, parsed once.
    pub fn direct_d_extra_sites(&self) -> Arc<HashSet<String>> {
        self.env.memo("AGRV2K_DIRECT_D_EXTRA_SITES", || {
            self.env
                .get("AGRV2K_DIRECT_D_EXTRA_SITES")
                .map(|raw| {
                    raw.split(';')
                        .filter(|t| !t.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// `AgrvImpl::congestion_marginal_penalty_ns`: `AGRV2K_CONGESTION_PENALTY_NS`, default 0.
    pub fn congestion_marginal_penalty_ns(&self) -> Result<f64> {
        match self.env.get("AGRV2K_CONGESTION_PENALTY_NS") {
            None | Some("") => Ok(0.0),
            Some(e) => {
                let v = to_double(e, -1.0);
                if v < 0.0 {
                    return Err(anyhow!("agrv2k: AGRV2K_CONGESTION_PENALTY_NS must be >= 0"));
                }
                Ok(v)
            }
        }
    }

    /// `AGRV2K_ROUTE_BOUNDS`: `directed` (the default) or `legacy`.
    /// Directed boxes cover sinks such as the MCU read-data pseudo sinks,
    /// whose only entry lies outside the endpoints' box; legacy boxes make
    /// every such arc exhaust its bounded search before an unbounded retry.
    pub fn route_bounds_directed(&self) -> bool {
        self.env.get("AGRV2K_ROUTE_BOUNDS") != Some("legacy")
    }
}
