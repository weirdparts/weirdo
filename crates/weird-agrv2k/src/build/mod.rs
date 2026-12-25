//! A fabric build: environment and timing-target setup, the front end,
//! device-database selection, the place-and-route escalation ladder with its
//! fallbacks and refusals, the post-route validation chain and bitgen.
//!
//! [`build`] is the library entry point; `ag32-fabric build` runs it for a
//! [`request::FabricRequest`].
//!
//! Differences from the reference Python flow, by design:
//! - nextpnr runs in-process ([`crate::pnr::run_captured`]); its attempt
//!   timeout is a cooperative deadline polled by the placers and the router.
//! - the device database is emitted once per option set and cached.
//! - no nextpnr version preflight or router2 capability probe (there is no
//!   external nextpnr), no confidence report, no flash plan or MCU build (a
//!   weirdo fabric project has neither), and no G5 graph-search diagnostic
//!   after a failed ladder.

mod devdb;
mod device;
mod emission;
mod routing;
mod synthesis;
pub use devdb::validate_devdb;
pub mod ladder;
mod partition;
pub mod project;
pub mod request;

use crate::data::Data;
use crate::env::Env;
use crate::front::{self, FrontEnv, FrontOptions, pyjson};
use crate::logic::{carry, carry_validate, mcu_endpoint};
use crate::options::Options;
use crate::pnr::{FailureKind, PnrOptions, PnrRun, run_captured};
use crate::validate::{claims, clock_validate, congestion, special_routes};
use anyhow::{Context, Result};
use ladder::{AttemptRecord, Outcome};
pub use project::Project;
pub use request::FabricRequest;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `_DEFAULT_ATTEMPT_SECONDS`.
pub const DEFAULT_ATTEMPT_SECONDS: f64 = 300.0;

/// One build request: the project and the command line and environment
/// for a build.
#[derive(Clone, Debug)]
pub struct BuildRequest {
    /// The design.
    pub project: Project,
    /// `--seed`.
    pub seed: Option<u32>,
    /// `--attempt-timeout` in seconds (default 300).
    pub attempt_timeout: Option<f64>,
    /// `--no-native-clock-enable`.
    pub no_native_clock_enable: bool,
    /// `--no-hard-carry`.
    pub no_hard_carry: bool,
    /// `--cap` (default 5).
    pub cap: i64,
    /// `--maxfo` (default 2).
    pub maxfo: i64,
    /// The process environment the Python would see (`AGRV2K_*`,
    /// `AGRV2K_*`, `NPR_*`, ...).
    pub env: BTreeMap<String, String>,
    /// The data directory (`chipdb/`, `synth/`, `engine/`).
    pub data_dir: PathBuf,
    /// Directory holding the `devdb_*` databases (default
    /// the user cache).
    pub devdb_root: Option<PathBuf>,
    /// Scratch directory (the Python's `TMPDIR`).
    pub work_dir: PathBuf,
    /// `--write-routed`: copy the validated routed netlist here.
    pub write_routed: Option<PathBuf>,
    /// Print the log to stderr as it is written.
    pub echo: bool,
    /// Set by another thread to abandon the build (e.g. another seed won).
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl BuildRequest {
    /// A request with the default settings.
    pub fn new(
        project: Project,
        data_dir: impl Into<PathBuf>,
        work_dir: impl Into<PathBuf>,
    ) -> Self {
        BuildRequest {
            project,
            seed: None,
            attempt_timeout: None,
            no_native_clock_enable: false,
            no_hard_carry: false,
            cap: 5,
            maxfo: 2,
            env: BTreeMap::new(),
            data_dir: data_dir.into(),
            devdb_root: None,
            work_dir: work_dir.into(),
            write_routed: None,
            echo: false,
            cancel: None,
        }
    }
}

/// One place-and-route attempt as run.
#[derive(Clone, Debug)]
pub struct AttemptSummary {
    /// The fallback stages in effect (`[]` for the first ladder).
    pub stages: Vec<String>,
    /// 1-based index within its ladder.
    pub index: usize,
    /// Tiles cap (0: analytic placement).
    pub cap: i64,
    /// Placement seed.
    pub seed: String,
    /// `fanout_split` limit (0: off).
    pub fanout: i64,
    /// Outcome tag.
    pub outcome: Outcome,
    /// The attempt hit its time limit.
    pub timed_out: bool,
    /// Wall time.
    pub seconds: f64,
    /// The last `ERROR:` line of its log, if any.
    pub error: Option<String>,
}

/// What a build did, successful or not.
#[derive(Clone, Debug, Default)]
pub struct BuildReport {
    /// Every line the Python would print, in order.
    pub log: Vec<String>,
    /// Every place-and-route attempt.
    pub attempts: Vec<AttemptSummary>,
    /// Wall time per phase (`front`, `pnr`, `validate`, `bitgen`), summed
    /// over restarts.
    pub phases: Vec<(String, f64)>,
    /// Fallback stages taken.
    pub fallback_stages: Vec<String>,
}

impl BuildReport {
    fn add_phase(&mut self, name: &str, d: Duration) {
        match self.phases.iter_mut().find(|(n, _)| n == name) {
            Some(p) => p.1 += d.as_secs_f64(),
            None => self.phases.push((name.to_string(), d.as_secs_f64())),
        }
    }
}

/// A finished build.
#[derive(Clone, Debug)]
pub struct BuildOutput {
    /// The 99,944-byte image (written to the project's output).
    pub image: Vec<u8>,
    /// The compressed form (`<output>.comp`).
    pub compressed: Vec<u8>,
    /// Where the image was written.
    pub output: PathBuf,
    /// The validated routed netlist bitgen consumed.
    pub validated_routed: PathBuf,
    /// Where it sits on the chip, see [`crate::layout`].
    pub layout: PathBuf,
    /// The environment bitgen ran with (`to_bin.py`'s child environment).
    pub bitgen_env: BTreeMap<String, String>,
    /// The log and attempts.
    pub report: BuildReport,
}

/// A refused or failed build: the `error:` message plus everything logged.
#[derive(Debug)]
pub struct BuildFailure {
    /// The final `error:` line (without the prefix).
    pub message: String,
    /// The log and attempts up to the failure.
    pub report: BuildReport,
}

impl std::fmt::Display for BuildFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BuildFailure {}

/// The recursion state `_cmd_build_once` keeps on its argument namespace.
#[derive(Clone, Debug, Default)]
struct State {
    no_hard_carry: bool,
    no_native_clock_enable: bool,
    tile_compaction_disabled: bool,
    enable_snapshot: Option<PathBuf>,
    excluded_groups: Vec<String>,
    fallback_stages: Vec<String>,
}

enum Step {
    Done(BuildOutput),
    Restart(State),
}

struct Builder<'a> {
    req: &'a BuildRequest,
    /// `os.environ` (the request plus `apply_fabric_config`).
    osenv: BTreeMap<String, String>,
    report: BuildReport,
    run_index: usize,
    /// Keep every database used by this build alive across placement retries.
    devdb_leases: Vec<std::fs::File>,
}

type Env0 = BTreeMap<String, String>;

/// Fail the build with `error: <message>`.
struct Fail(String);

impl<'a> Builder<'a> {
    fn print(&mut self, line: impl Into<String>) {
        let line = line.into();
        if self.req.echo {
            eprintln!("{line}");
        }
        for l in line.split('\n') {
            self.report.log.push(l.to_string());
        }
    }

    fn fail(&mut self, message: impl Into<String>) -> Fail {
        let message = message.into();
        self.print(format!("error: {message}"));
        Fail(message)
    }

    fn chipdb(&self) -> PathBuf {
        self.osenv
            .get("AGRV2K_DATA")
            .map_or_else(|| self.req.data_dir.join("chipdb"), PathBuf::from)
    }

    fn data(&self) -> Data {
        let chipdb = self.chipdb();
        Data::new(&self.req.data_dir, Some(&chipdb.to_string_lossy()))
    }
}

/// Build the project's fabric image.
pub fn build(req: &BuildRequest) -> Result<BuildOutput> {
    let mut osenv = req.env.clone();
    // apply_fabric_config writes these into os.environ.
    osenv.insert("AGRV2K_DEVICE".into(), req.project.device.clone());
    if let Some(s) = &req.project.sysclk {
        osenv.insert("AGRV2K_SYSCLK".into(), s.clone());
    }
    if let Some(h) = &req.project.hse {
        osenv.insert("AGRV2K_HSE".into(), h.clone());
    }
    let mut b = Builder {
        req,
        osenv,
        report: BuildReport::default(),
        run_index: 0,
        devdb_leases: Vec::new(),
    };
    let mut state = State {
        no_hard_carry: req.no_hard_carry,
        no_native_clock_enable: req.no_native_clock_enable,
        ..State::default()
    };
    loop {
        match b.build_once(&state) {
            Ok(Step::Done(mut out)) => {
                b.report.fallback_stages = state.fallback_stages.clone();
                out.report = std::mem::take(&mut b.report);
                return Ok(out);
            }
            Ok(Step::Restart(next)) => state = next,
            Err(Fail(message)) => {
                b.report.fallback_stages = state.fallback_stages.clone();
                return Err(BuildFailure {
                    message,
                    report: std::mem::take(&mut b.report),
                }
                .into());
            }
        }
    }
}

/// The environment and flags `_cmd_build_once` derives before synthesis.
struct Setup {
    env: Env0,
    auto_tile_compaction: bool,
    native_enable: bool,
    async_clear: bool,
    freq: i64,
    require_timing_path: bool,
    lines: Vec<String>,
}

impl Builder<'_> {
    fn options(env: &Env0) -> Options {
        Options::from_vars(env.iter().map(|(k, v)| (k.clone(), v.clone())))
    }

    fn policy(&self, env: &Env0) -> std::result::Result<(), String> {
        claims::evaluate_policy(&Self::options(env), &self.chipdb())
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
    }

    /// Lines 2951-3226 of `cli.py`: everything before synthesis.
    fn setup(&self, st: &State) -> std::result::Result<Setup, String> {
        let p = &self.req.project;
        let os = &self.osenv;
        let mut lines = Vec::new();
        let mut env = os.clone();
        env.insert(
            "AGRV2K_DATA".into(),
            self.chipdb().to_string_lossy().into_owned(),
        );
        // _set_default_placement_preflight
        if !(["AGRV2K_DUAL_NATIVE_CONTROL", "AGRV2K_MIXED_NATIVE_CONTROL"]
            .iter()
            .any(|k| env.get(*k).map(String::as_str) == Some("1"))
            || env.keys().any(|k| k.starts_with("AGRV2K_REPLAY_BELS")))
        {
            env.entry("AGRV2K_CONTROL_REPARTITION".into())
                .or_insert_with(|| "1".into());
            env.entry("AGRV2K_CARRY_GRAPH_PREFLIGHT".into())
                .or_insert_with(|| "1".into());
        }
        // _set_default_tile_compaction
        let auto_tile_compaction = if env.contains_key("AGRV2K_TILE_COMPACT") {
            false
        } else if st.tile_compaction_disabled {
            env.insert("AGRV2K_TILE_COMPACT".into(), "0".into());
            false
        } else if env.keys().any(|k| k.starts_with("AGRV2K_REPLAY_BELS")) {
            false
        } else {
            env.insert("AGRV2K_TILE_COMPACT".into(), "1".into());
            true
        };
        if auto_tile_compaction {
            lines.push("[build] routing-aware tile compaction enabled; uncompacted placement remains a fallback".into());
        }
        let enable_off = os.get("AGRV2K_SHARED_CONTROL_ENABLE").map(String::as_str) == Some("0");
        let native_enable = p.uarch && !st.no_native_clock_enable && !enable_off;
        if native_enable {
            env.insert("AGRV2K_SHARED_CONTROL_GRAPH".into(), "1".into());
            env.insert("AGRV2K_SHARED_CONTROL_ENABLE".into(), "1".into());
            for (k, v) in [
                ("AGRV2K_SHARED_CONTROL_MINCE", "8"),
                ("AGRV2K_LUT_FF_BROADCAST", "1"),
                ("AGRV2K_NATIVE_ENABLE_LOCAL_QIN", "1"),
            ] {
                env.entry(k.into()).or_insert_with(|| v.into());
            }
        } else {
            env.remove("AGRV2K_SHARED_CONTROL_GRAPH");
            env.remove("AGRV2K_SHARED_CONTROL_ENABLE");
        }
        let async_clear = p.uarch
            && os
                .get("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR")
                .map(String::as_str)
                != Some("0");
        if async_clear {
            env.insert("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR".into(), "1".into());
        } else {
            env.remove("AGRV2K_SHARED_CONTROL_ASYNC_CLEAR");
        }
        let mut control = if p.uarch {
            "register data logic (--no-native-clock-enable)".to_string()
        } else {
            "register data logic".to_string()
        };
        if native_enable {
            control = "native line 0 with isolated register tiles".into();
            let mut sharing = Vec::new();
            if env.get("AGRV2K_DUAL_NATIVE_CONTROL").map(String::as_str) == Some("1") {
                sharing.push("two native groups");
            }
            if env.get("AGRV2K_MIXED_NATIVE_CONTROL").map(String::as_str) == Some("1") {
                sharing.push("ordinary/native register sharing");
            }
            if !sharing.is_empty() {
                control = format!("native enables with experimental {}", sharing.join(", "));
            }
        }
        lines.push(format!("[build] clock enables: {control}"));
        env.remove("AGRV2K_COMPACT_MAXD");
        if !p.uarch {
            return Err("only uarch (source-based native FPGA) projects are supported".into());
        }
        // Ordinary uarch builds default to release-strict admission.
        env.remove("AGRV2K_ROUTING_ADMISSION");
        let freq_arg = p.freq;
        let require_timing_path = freq_arg.is_some() || env.contains_key("AGRV2K_SYSCLK");
        // _synchronize_build_frequency
        let (requested, name) = match freq_arg {
            Some(f) => (f.to_string(), "--freq"),
            None => (
                env.get("AGRV2K_SYSCLK")
                    .cloned()
                    .unwrap_or_else(|| "10".into()),
                "AGRV2K_SYSCLK",
            ),
        };
        let numeric: f64 = requested
            .trim()
            .parse()
            .map_err(|_| format!("{name} must be an integer MHz value"))?;
        if numeric <= 0.0 {
            return Err(format!("{name} must be greater than zero"));
        }
        if numeric.fract() != 0.0 {
            return Err(format!(
                "{name} must be an integer MHz value supported by the emitted PLL"
            ));
        }
        let sysclk = numeric as i64;
        let hse: i64 = env
            .get("AGRV2K_HSE")
            .map_or(Ok(8), |h| h.trim().parse())
            .map_err(|_| "AGRV2K_HSE must be an integer MHz value".to_string())?;
        crate::pll::require_supported_ratio(sysclk, hse, &Self::options(&env))
            .map_err(|e| format!("{e:#}"))?;
        env.insert("AGRV2K_SYSCLK".into(), sysclk.to_string());
        let mut freq = sysclk;
        let timing = env
            .get("AGRV2K_TIMING_MHZ")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if !timing.is_empty() {
            freq = timing
                .parse()
                .map_err(|_| "AGRV2K_TIMING_MHZ must be an integer MHz value".to_string())?;
            if freq <= 0 {
                return Err("AGRV2K_TIMING_MHZ must be greater than zero".to_string());
            }
            if freq <= sysclk && sysclk % freq != 0 {
                return Err(format!(
                    "AGRV2K_TIMING_MHZ must divide the {sysclk} MHz PLL rate, or be a faster rate the PLL makes beside it"
                ));
            }
            if freq > sysclk {
                let mut options = Self::options(&env);
                options.set("AGRV2K_TIMING_MHZ", freq.to_string());
                crate::pll::require_supported_ratio(sysclk, hse, &options)
                    .map_err(|e| format!("{e:#}"))?;
            }
            if env
                .get("AGRV2K_CORE_INSTANCES")
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err(
                    "AGRV2K_TIMING_MHZ needs AGRV2K_CORE_INSTANCES, the instances that run at it"
                        .into(),
                );
            }
            lines.push(format!(
                "[build] clock: emitted PLL = {sysclk} MHz, timing target = {freq} MHz"
            ));
            env.insert("AGRV2K_FAST_MHZ".into(), sysclk.to_string());
            env.insert(
                "AGRV2K_CORE_DIVIDER".into(),
                (sysclk / freq).max(1).to_string(),
            );
        } else if env.get("AGRV2K_PIN_CLOCK0").map(String::as_str) == Some("1") {
            let rate = env
                .get("AGRV2K_PIN_CLOCK_HZ")
                .map(String::as_str)
                .unwrap_or("unspecified");
            lines.push(format!(
                "[build] clock: emitted processor PLL = {freq} MHz, external PIN21 core limit = {rate} Hz"
            ));
            if let Some(buffer) = env.get(crate::clockbram::pin_entry::BUFFER_OPTION) {
                lines.push(format!(
                    "[build] clock: external PIN21 physical buffer = {buffer}"
                ));
            }
            if env.get("AGRV2K_PIN_ENABLE5").is_some_and(|v| v == "1") {
                let mode = env
                    .get(crate::clockbram::enable_entry::MODE_OPTION)
                    .map(String::as_str)
                    .unwrap_or("registered");
                lines.push(format!("[build] clock: PIN5 enable mode = {mode}"));
            }
            if let Some(buffer) = env.get(crate::clockbram::enable_entry::SECOND_BUFFER_OPTION) {
                lines.push(format!(
                    "[build] clock: independent PIN5 physical buffer = {buffer}"
                ));
            }
            if let Some(second) = env.get(crate::clockbram::enable_entry::RATE_OPTION) {
                lines.push(format!(
                    "[build] clock: independent PIN5 burst limit = {second} Hz"
                ));
            }
        } else {
            lines.push(format!(
                "[build] clock: timing target and emitted PLL = {freq} MHz"
            ));
        }
        if p.leds {
            env.insert("AGRV2K_LEDPADS".into(), "1".into());
        }
        if p.mcu_bridge {
            env.insert("AGRV2K_MCU_ENTRY".into(), "1".into());
        }
        Ok(Setup {
            env,
            auto_tile_compaction,
            native_enable,
            async_clear,
            freq,
            require_timing_path,
            lines,
        })
    }

    fn build_once(&mut self, st: &State) -> std::result::Result<Step, Fail> {
        let plan = self.prepare(st)?;
        let netlist = self.synthesize(&plan, st)?;
        let device = self.configure_device(&plan, netlist)?;
        let env = match self.route(&plan, st, device)? {
            RouteResult::Restart(next) => return Ok(Step::Restart(next)),
            RouteResult::Routed(env) => env,
        };
        let validated = self.validate_routed(&plan, &env)?;
        self.emit(plan, env, validated).map(Step::Done)
    }

    fn prepare(&mut self, st: &State) -> Result<BuildPlan, Fail> {
        let req = self.req;
        let p = &req.project;
        let attempt_timeout = req.attempt_timeout.unwrap_or(DEFAULT_ATTEMPT_SECONDS);
        if !attempt_timeout.is_finite() || attempt_timeout <= 0.0 {
            return Err(self.fail("--attempt-timeout must be a finite positive number of seconds"));
        }
        let project_seed = match p.seed {
            Some(seed) => {
                Some(u32::try_from(seed).map_err(|_| self.fail(project::SEED_RANGE.to_string()))?)
            }
            None => None,
        };
        let requested_seed = req.seed.or(project_seed);
        if requested_seed.is_some()
            && (p.external || p.qualified_profile.is_some() || p.sources.is_empty() || !p.uarch)
        {
            return Err(self.fail("--seed requires a source-based native FPGA project"));
        }
        if p.external || p.qualified_profile.is_some() {
            return Err(
                self.fail("external and qualified-profile projects are not built by the Rust flow")
            );
        }
        if p.sources.is_empty() {
            return Err(self.fail("[fabric] sources is empty"));
        }
        if let Some(top) = &p.top
            && !regex::Regex::new(r"^[A-Za-z_][A-Za-z0-9_$]*$")
                .unwrap()
                .is_match(top)
        {
            return Err(self.fail("--top must be a Verilog module identifier"));
        }
        let sources = p.sources.clone();
        let base = sources[0]
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let out = p.output.clone();
        let out_comp = PathBuf::from(format!("{}.comp", out.display()));
        if let Some(parent) = out.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        self.run_index += 1;
        let tmp = req
            .work_dir
            .join(format!("agrv2k_build_{}", self.run_index));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)
            .map_err(|e| self.fail(format!("cannot create {}: {e}", tmp.display())))?;
        let synth_json = tmp.join(format!("{base}.json"));
        let routed_json = tmp.join(format!("{base}_routed.json"));

        let mut setup = match self.setup(st) {
            Ok(s) => s,
            Err(e) => return Err(self.fail(e)),
        };
        for l in std::mem::take(&mut setup.lines) {
            self.print(l);
        }
        let env = &mut setup.env;
        if let Err(e) = self.policy(env) {
            self.print(e);
            return Err(self.fail("build claim-policy preflight failed before synthesis"));
        }
        if p.uarch && !st.no_hard_carry {
            env.insert("AGRV2K_HW_CARRY".into(), "1".into());
        } else {
            env.remove("AGRV2K_HW_CARRY");
        }
        let pcf = match &p.pcf {
            Some(path) => match front::pcf::read_pcf(path) {
                Ok(pcf) if crate::emit::device::uses_large_package_pads(&p.device) => {
                    front::package_outputs::check_pins(&p.device, &pcf)
                        .map_err(|e| self.fail(e.to_string()))?;
                    (!pcf.is_empty()).then_some(pcf)
                }
                Ok(pcf) => Some(pcf),
                Err(e) => return Err(self.fail(format!("{e:#}"))),
            },
            None => None,
        };
        if let Some(pcf) = &pcf {
            env.insert("AGRV2K_PCF_JSON".into(), front::pcf::pcf_json(pcf));
            for k in [
                "AGRV2K_PHYSICAL_IO",
                "AGRV2K_LEDPADS",
                "AGRV2K_PADFEED_TOP",
                "AGRV2K_HARDEN_PADFEED",
            ] {
                env.insert(k.into(), "1".into());
            }
            if let Err(e) = self.policy(env) {
                self.print(e);
                return Err(self.fail("build claim-policy preflight failed before synthesis"));
            }
        }
        // _remove_emission_products
        for product in [
            Some(out.clone()),
            Some(out_comp.clone()),
            Some(PathBuf::from(format!("{}.policy.json", out.display()))),
            Some(PathBuf::from(format!("{}.comp.policy.json", out.display()))),
            Some(PathBuf::from(format!("{}.confidence.json", out.display()))),
            req.write_routed.clone(),
        ]
        .into_iter()
        .flatten()
        {
            match std::fs::remove_file(&product) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(self.fail(format!(
                        "cannot clear stale emission product {}: {e}",
                        product.display()
                    )));
                }
            }
        }

        Ok(BuildPlan {
            attempt_timeout,
            requested_seed,
            base,
            tmp,
            synth_json,
            routed_json,
            out,
            out_comp,
            setup,
            pcf,
        })
    }
}

/// Paths and policy fixed for one synthesis pass and all its placement attempts.
struct BuildPlan {
    attempt_timeout: f64,
    requested_seed: Option<u32>,
    base: String,
    tmp: PathBuf,
    synth_json: PathBuf,
    routed_json: PathBuf,
    out: PathBuf,
    out_comp: PathBuf,
    setup: Setup,
    pcf: Option<front::pcf::Pcf>,
}

struct Synthesized {
    fo: front::FrontOutput,
    env: Env0,
    state_after: State,
    native_enable: bool,
    async_clear: bool,
    prefer_constrained: bool,
}

struct Device {
    synthesized: Synthesized,
    devdb: PathBuf,
    top: Option<String>,
    route_seeds: Vec<String>,
    dense_partition: bool,
}

enum RouteResult {
    Restart(State),
    Routed(Env0),
}

/// Run one attempt; a panic is reported as nextpnr's abort.
fn run_attempt(opts: &PnrOptions, env: Env) -> PnrRun {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_captured(opts, env))) {
        Ok(run) => run,
        Err(panic) => {
            let msg = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "panic".into());
            PnrRun {
                log: format!(
                    "terminate called after throwing an instance of 'panic'\nassertion failure: {msg}\n"
                ),
                returncode: 134,
                timed_out: false,
                stage: crate::pnr::Stage::Init,
                report: Default::default(),
            }
        }
    }
}

/// With `AG32_FABRIC_REPLAY_DIR` set, keep each attempt's netlist and a meta
/// file `agrv2k-pnr --meta` replays.
fn write_replay(
    stem: &Path,
    cmd: &[String],
    devdb: &str,
    env: &Env0,
    netlist: &Path,
) -> Result<()> {
    let mut command: Vec<String> = cmd.to_vec();
    command.push("--place-timing-check".into());
    if let Some(i) = command.iter().position(|a| a == "-o") {
        command[i + 1] = format!("chipdb={devdb}");
    }
    // Scratch is removed when the CLI finishes. The adaptive input belongs
    // in the replay itself, rather than pointing at that transient file.
    let mut replay_env = env.clone();
    let feedback = if let Some(path) = replay_env.remove("AGRV2K_ROUTING_HEAT") {
        match std::fs::read(&path) {
            Ok(bytes) => Some(serde_json::from_slice::<Value>(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        }
    } else {
        None
    };
    let mut meta = serde_json::json!({"command": command, "environment": replay_env});
    if let Some(feedback) = feedback {
        meta["routing_feedback"] = feedback;
    }
    std::fs::create_dir_all(stem.parent().unwrap_or(stem))?;
    std::fs::copy(netlist, stem.with_extension("json"))?;
    std::fs::write(stem.with_extension("meta.json"), meta.to_string())?;
    Ok(())
}

/// `_default_carry_fallback_allowed`.
fn default_carry_fallback_allowed(p: &Project, st: &State) -> bool {
    p.uarch && !p.hard_carry && !st.no_hard_carry
}

/// `_restart_with_lut_carry` plus the fallback stage.
fn restart_with_lut_carry(st: &State, stage: &str) -> State {
    let mut next = st.clone();
    next.no_hard_carry = true;
    next.enable_snapshot = None;
    next.excluded_groups.clear();
    next.fallback_stages.push(stage.into());
    next
}

/// `_validate_carry_document`.
fn validate_carry(
    document: &Value,
    phase: &str,
    data: &Data,
    osenv: &Env0,
    options: &Options,
) -> Result<()> {
    let Some(module) = document
        .get("modules")
        .and_then(|m| m.get("top"))
        .filter(|m| m.is_object())
    else {
        anyhow::bail!("carry route: {phase} requires exact modules['top']");
    };
    let sites = carry::load_qualified_sites(data)?;
    let wide = osenv
        .get("AGRV2K_CARRY_WIDE_CORRIDOR")
        .map_or("1", String::as_str)
        != "0";
    let cap = if !sites.is_empty() && wide { 16 } else { 9 };
    carry_validate::validate_routed_carry(module, &sites, cap, options)
}

/// The last `n` characters, as `text[-n:]`.
fn tail(text: &str, n: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(n)).collect()
}

/// Python's `%g`.
fn py_g(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e16 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Read a corpus-style request directory's `env` file (`KEY=VALUE` lines).
pub fn read_env_file(path: &Path) -> Result<BTreeMap<String, String>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(text
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect())
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    #[test]
    fn replay_keeps_the_actual_feedback_after_scratch_cleanup() {
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = Temp(std::env::temp_dir().join(format!(
            "agrv2k-feedback-capture-{}-{stamp}",
            std::process::id()
        )));
        let scratch = root.0.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let input = scratch.join("feedback.json");
        let netlist = scratch.join("top.json");
        std::fs::write(&netlist, "{\"modules\":{}}").unwrap();
        let original = serde_json::json!({"schema":2,"nets":[["hot",2.0]]});
        std::fs::write(&input, original.to_string()).unwrap();
        let env = Env0::from([
            (
                "AGRV2K_ROUTING_HEAT".into(),
                input.to_string_lossy().into_owned(),
            ),
            ("NPR_EXAMPLE".into(), "preserved".into()),
        ]);
        let command = vec!["agrv2k-pnr".into(), "-o".into(), "old".into()];
        let stem = root.0.join("replay/attempt");
        write_replay(&stem, &command, "/db", &env, &netlist).unwrap();
        // Later router history and CLI cleanup must not change the replay.
        std::fs::write(&input, "{}").unwrap();
        std::fs::remove_dir_all(&scratch).unwrap();
        let meta: Value =
            serde_json::from_slice(&std::fs::read(stem.with_extension("meta.json")).unwrap())
                .unwrap();
        assert_eq!(meta["routing_feedback"], original);
        assert!(meta["environment"].get("AGRV2K_ROUTING_HEAT").is_none());
        assert_eq!(meta["environment"]["NPR_EXAMPLE"], "preserved");
        assert_eq!(meta["command"][2], "chipdb=/db");
        assert_eq!(
            std::fs::read_to_string(stem.with_extension("json")).unwrap(),
            "{\"modules\":{}}"
        );

        let cold_netlist = root.0.join("cold.json");
        std::fs::write(&cold_netlist, "{}").unwrap();
        let cold = root.0.join("replay/cold");
        write_replay(&cold, &command, "/db", &env, &cold_netlist).unwrap();
        let meta: Value =
            serde_json::from_slice(&std::fs::read(cold.with_extension("meta.json")).unwrap())
                .unwrap();
        assert!(meta.get("routing_feedback").is_none());
        assert!(meta["environment"].get("AGRV2K_ROUTING_HEAT").is_none());
    }
}
