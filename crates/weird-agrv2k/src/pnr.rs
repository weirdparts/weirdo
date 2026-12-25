//! One `nextpnr-generic --uarch agrv2k` run: `common/kernel/command.cc`
//! (`setupContext`, `executeMain`) and `generic/main.cc` for the options
//! build passes, over the Rust placer, router and AGRV2K uarch.

use crate::agrv2k::Arch;
use crate::ctx::{Ctx, Strength, TimeLimitExceeded};
use crate::device::WireId;
use crate::env::Env;
use crate::id::Id;
use crate::json::{ImportOptions, WriteOptions, read_json, write_json};
use crate::place::{AnalyserTiming, PlaceArch};
use crate::property::Property;
use crate::route::{Router2Cfg, Router2Stats, router2};
use crate::route_arch::RouteArch;
use crate::timing::TimingCfg;
use anyhow::{Context as _, Result, bail};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

/// The command line options of one run.
#[derive(Clone, Debug, Default)]
pub struct PnrOptions {
    /// `-o key=value` uarch options (`chipdb=<devdb dir>`).
    pub uarch_args: Vec<(String, String)>,
    /// `--json`: the synthesised netlist.
    pub json: PathBuf,
    /// `--write`: the routed netlist.
    pub write: Option<PathBuf>,
    /// `--top`.
    pub top: Option<String>,
    /// `--freq` in MHz.
    pub freq_mhz: Option<f64>,
    /// `--seed`.
    pub seed: Option<u64>,
    /// `--placer` (`heap` or `sa`).
    pub placer: Option<String>,
    /// `--router` (only `router2`).
    pub router: Option<String>,
    /// `--placer-heap-alpha`.
    pub placer_heap_alpha: Option<f32>,
    /// `--placer-heap-beta`.
    pub placer_heap_beta: Option<f32>,
    /// `--placer-heap-critexp`.
    pub placer_heap_critexp: Option<i32>,
    /// `--placer-heap-timingweight`.
    pub placer_heap_timingweight: Option<i32>,
    /// `--no-tmdriv`.
    pub no_tmdriv: bool,
    /// `--ignore-loops`.
    pub ignore_loops: bool,
    /// `--timing-allow-fail`.
    pub timing_allow_fail: bool,
    /// `--force`.
    pub force: bool,
    /// `--pack-only`.
    pub pack_only: bool,
    /// Give router2 up after this many iterations (not a nextpnr option:
    /// nextpnr's router2 never gives up).
    pub router2_max_iter: Option<u32>,
    /// Stop before routing when the placement's predicted delays already
    /// miss a clock's target: routed delays are never shorter.
    pub place_timing_check: bool,
    /// Further settings (`--set key=value`), applied before the defaults.
    pub settings: Vec<(String, String)>,
    /// Stop with [`TimeLimitExceeded`] once this instant passes.
    pub deadline: Option<Instant>,
    /// Stop with [`crate::ctx::Cancelled`] once this is set.
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Print the log to stderr as it is written.
    pub echo: bool,
}

/// Where a run stopped, for nextpnr's `<Stage> design failed.` wrappers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Creating the context and loading the device.
    Init,
    /// Reading the netlist.
    Load,
    /// `Arch::pack`.
    Pack,
    /// `Arch::place`.
    Place,
    /// `Arch::route` and the post-route checks.
    Route,
    /// Writing the routed netlist.
    Write,
}

/// Hardware and placement refusals that affect the escalation policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Hardware,
    CarryGraph,
    CarrySeed,
    NoBels,
    RegisterInput,
    EnableCluster,
    RegionCapacity,
    PlacementLimit,
    Placement,
    Arc,
}

impl FailureKind {
    pub(crate) fn error(self, message: impl std::fmt::Display) -> anyhow::Error {
        anyhow::Error::new(Refusal(self, message.to_string()))
    }

    pub(crate) fn is_placement(self) -> bool {
        matches!(
            self,
            Self::CarrySeed
                | Self::NoBels
                | Self::EnableCluster
                | Self::PlacementLimit
                | Self::Placement
        )
    }
}

#[derive(Debug)]
struct Refusal(FailureKind, String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

impl std::error::Error for Refusal {}

/// Diagnostics used by the retry ladder independently of message wording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RouteStatus {
    pub routed: bool,
    pub no_fmax: bool,
    pub stalled: bool,
    pub placement_miss: bool,
    pub failure: Option<FailureKind>,
    pub mcu_regions: bool,
    pub unreachable_bram_pin: bool,
    pub timed_out: bool,
}

impl RouteStatus {
    fn capture(log: &crate::log::Log) -> Self {
        use crate::log::Event;
        let mut status = Self::default();
        for event in log.events() {
            match event {
                Event::Routed => status.routed = true,
                Event::NoFmax => status.no_fmax = true,
                Event::Stalled => status.stalled = true,
                Event::McuRegions => status.mcu_regions = true,
                Event::UnreachableBramPin => status.unreachable_bram_pin = true,
                Event::PlacementMiss => status.placement_miss = true,
            }
        }
        status
    }

    /// Recover the same fields for historical attempt logs.
    pub fn from_log(log: &str) -> Self {
        Self {
            routed: log.contains("Routing complete"),
            no_fmax: log.contains("No Fmax available"),
            stalled: log.contains("router2 stalled"),
            placement_miss: log.contains(PLACEMENT_TIMING_MISS),
            failure: crate::build::ladder::historical_failure(log),
            mcu_regions: log.contains("native Region-constrained"),
            unreachable_bram_pin: crate::build::ladder::bram_pin_unreachable(log),
            timed_out: log.contains(crate::build::ladder::TIME_LIMIT_MARKER),
        }
    }

    pub fn succeeded(self, returncode: i32, require_fmax: bool) -> bool {
        returncode == 0 && self.routed && (!require_fmax || !self.no_fmax)
    }
}

#[cfg(test)]
#[test]
fn discarded_route_does_not_affect_retries() {
    use crate::log::{Event, Log};
    let log = Log::default();
    let mark = log.len();
    log.event(Event::Routed);
    log.info("first routing result");
    log.event(Event::NoFmax);
    log.info("no clock paths");
    assert!(!RouteStatus::capture(&log).succeeded(0, true));
    log.truncate(mark);
    log.event(Event::Stalled);
    log.info("second routing result");
    let status = RouteStatus::capture(&log);
    assert!(status.stalled && !status.routed && !status.no_fmax);
}

/// A run as the build sees a nextpnr process: its log and exit status.
#[derive(Debug)]
pub struct PnrRun {
    /// The log text, line by line as nextpnr prints it, with the `ERROR:`
    /// lines nextpnr prints for a fatal error.
    pub log: String,
    /// 0 on success, 1 on an error (or a non-fatal error such as a failed
    /// timing check), 124 when the deadline passed.
    pub returncode: i32,
    /// The deadline passed.
    pub timed_out: bool,
    /// Where the run ended.
    pub stage: Stage,
    /// Phase timings.
    pub report: PnrReport,
}

/// Run as [`run`] and report like the nextpnr process: never fails, the
/// error is in the log and the return code.
pub fn run_captured(opts: &PnrOptions, env: Env) -> PnrRun {
    let mut slot = None;
    let mut stage = Stage::Init;
    let mut report = PnrReport::default();
    let result = run_inner(opts, env, &mut slot, &mut stage, &mut report);
    let mut lines = slot
        .as_ref()
        .map(|a: &Arch| a.ctx.log.lines())
        .unwrap_or_default();
    if let Some(arch) = &slot {
        report.status = RouteStatus::capture(&arch.ctx.log);
    }
    drop(slot);
    let mut returncode = 0;
    let mut timed_out = false;
    match result {
        Ok(()) => {
            if lines.iter().any(|l| l.starts_with("ERROR:")) {
                returncode = 1;
            }
        }
        Err(e) if e.chain().any(|c| c.is::<TimeLimitExceeded>()) => {
            returncode = 124;
            timed_out = true;
            report.status.timed_out = true;
        }
        Err(e) => {
            returncode = 1;
            report.status.failure = e.downcast_ref::<Refusal>().map(|failure| failure.0);
            for (i, line) in format!("{e:#}").lines().enumerate() {
                lines.push(if i == 0 {
                    format!("ERROR: {line}")
                } else {
                    line.to_string()
                });
            }
            match stage {
                Stage::Load => lines.push("ERROR: Loading design failed.".into()),
                Stage::Pack => lines.push("ERROR: Packing design failed.".into()),
                _ => {}
            }
        }
    }
    let mut log = lines.join("\n");
    log.push('\n');
    PnrRun {
        log,
        returncode,
        timed_out,
        stage,
        report,
    }
}

/// What a run did.
#[derive(Clone, Debug, Default)]
pub struct PnrReport {
    /// Retained routing and timing events.
    pub status: RouteStatus,
    /// Wall time per phase in seconds, in order.
    pub phases: Vec<(&'static str, f64)>,
    /// router2's statistics.
    pub router2: Option<Router2Stats>,
}

/// Run init, pack, place and route as `nextpnr-generic --uarch agrv2k`,
/// with `env` as the process environment the uarch and nextpnr read.
/// Returns the architecture (with the routed design) and the report.
pub fn run(opts: &PnrOptions, env: Env) -> Result<(Arch, PnrReport)> {
    let mut slot = None;
    let mut stage = Stage::Init;
    let mut report = PnrReport::default();
    run_inner(opts, env, &mut slot, &mut stage, &mut report)?;
    Ok((slot.expect("a finished run has an architecture"), report))
}

fn run_inner(
    opts: &PnrOptions,
    env: Env,
    slot: &mut Option<Arch>,
    stage: &mut Stage,
    report: &mut PnrReport,
) -> Result<()> {
    let mut t = Instant::now();
    let mut lap = |report: &mut PnrReport, name: &'static str| {
        report.phases.push((name, t.elapsed().as_secs_f64()));
        t = Instant::now();
    };

    // createContext: the uarch and its device.
    let args: Vec<(&str, &str)> = opts
        .uarch_args
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let arch = slot.insert(Arch::new(args, env)?);
    arch.ctx.log.set_echo(opts.echo);
    arch.ctx.deadline = opts.deadline;
    arch.ctx.cancel = opts.cancel.clone();
    arch.init()?;
    lap(report, "init");

    setup_context(&mut arch.ctx, opts)?;

    // executeMain.
    *stage = Stage::Load;
    if let Some(top) = &opts.top {
        let key = arch.ctx.id("frontend/top");
        arch.ctx
            .settings
            .insert(key, Property::string(top.as_str()));
    }
    let text = std::fs::read_to_string(&opts.json)
        .with_context(|| format!("reading {}", opts.json.display()))?;
    read_json(&mut arch.ctx, &text, &ImportOptions::default())?;
    drop(text);
    arch.bind_imported_routing()?;
    lap(report, "load");

    // Arch::pack.
    *stage = Stage::Pack;
    arch.ctx.log.raw("\n");
    arch.ua_pack()?;
    assign_arch_info(&mut arch.ctx);
    let key = arch.ctx.id("pack");
    arch.ctx.settings.insert(key, Property::int(1, 32));
    print_utilisation(arch);
    lap(report, "pack");
    if opts.pack_only {
        return Ok(());
    }

    // Arch::place.
    *stage = Stage::Place;
    let tcfg = timing_cfg(&arch.ctx, opts);
    let mut tmg = AnalyserTiming::new(tcfg.clone());
    crate::place::place(arch, &mut tmg)?;
    lap(report, "place");
    if (opts.place_timing_check && !tcfg.allow_fail) || arch.ctx.env.is_set("AGRV2K_PLACE_REPORT") {
        let mark = arch.ctx.log.len();
        let result = crate::timing::timing_analysis(&*arch, &tcfg, false, true, false, false);
        arch.ctx.log.truncate(mark);
        if let Ok(r) = result {
            for (&clock, f) in r.clock_fmax.iter() {
                arch.ctx.log.info(format!(
                    "placement predicts {:.2} MHz for clock '{}' (target {:.2} MHz)",
                    f.achieved,
                    arch.ctx.s(clock),
                    f.constraint
                ));
            }
            for (&clock, f) in r.clock_fmax.iter() {
                if opts.place_timing_check && !tcfg.allow_fail && f.achieved < f.constraint {
                    arch.ctx.log.event(crate::log::Event::PlacementMiss);
                    bail!(
                        "{PLACEMENT_TIMING_MISS}: clock '{}' reaches {:.2} MHz with predicted delays, short of {:.2} MHz",
                        arch.ctx.s(clock),
                        f.achieved,
                        f.constraint
                    );
                }
            }
        }
    }

    // Arch::route.
    *stage = Stage::Route;
    arch.ua_pre_route()?;
    let router = setting_str(&arch.ctx, "router").unwrap_or_else(|| "router1".into());
    if router != "router2" {
        bail!("only router2 is supported (got '{router}')");
    }
    let mut cfg = router2_cfg(&arch.ctx, tcfg);
    cfg.max_iterations = opts.router2_max_iter;
    let mut rng = std::mem::take(&mut arch.ctx.rng);
    let route_mark = arch.ctx.log.len();
    let mut stats = router2(arch, &cfg, &mut rng)?;
    // The endgame rip-ups converge far faster but can leave a timing-critical
    // path on a detour. If a clock or the processor lanes miss their target,
    // keep the placement and the locked pre-routes and route again without
    // them; the log then shows only that route.
    if cfg.neighbour_ripup > 0 {
        let mark = arch.ctx.log.len();
        let lanes_met = arch.check_lane_paths().is_ok();
        let clocks_met =
            crate::timing::timing_analysis(&*arch, &cfg.timing, false, true, false, false)
                .map(|r| r.clock_fmax.values().all(|f| f.achieved >= f.constraint))
                .unwrap_or(true);
        arch.ctx.log.truncate(mark);
        if !lanes_met || !clocks_met {
            arch.ctx.log.truncate(route_mark);
            arch.ctx
                .log
                .info("router2: timing missed after endgame rip-ups; routing again without them");
            for n in arch.ctx.net_list() {
                let weak: Vec<WireId> = arch
                    .ctx
                    .net(n)
                    .wires
                    .iter()
                    .filter(|(_, pm)| pm.strength == Strength::Weak)
                    .map(|(w, _)| *w)
                    .collect();
                for w in weak {
                    arch.unbind_wire(w)?;
                }
            }
            cfg.neighbour_ripup = 0;
            cfg.retry_single_wire = false;
            let retry = router2(arch, &cfg, &mut rng)?;
            stats.iterations += retry.iterations;
            stats.seconds += retry.seconds;
        }
    }
    arch.ctx.rng = rng;
    report.router2 = Some(stats);
    if let Some(path) = &opts.write {
        let layout = crate::layout::describe(arch, &cfg.timing)?;
        std::fs::write(layout_path(path), layout.to_string())?;
    }
    arch.ua_post_route()?;
    let key = arch.ctx.id("route");
    arch.ctx.settings.insert(key, Property::int(1, 32));
    arch.ctx.arch_info_to_attributes();
    lap(report, "route");

    *stage = Stage::Write;
    if let Some(path) = &opts.write {
        let out = write_json(&arch.ctx, &WriteOptions::default());
        std::fs::write(path, out).with_context(|| format!("writing {}", path.display()))?;
        lap(report, "write");
    }
    Ok(())
}

/// Where a run that writes `routed` leaves its [`crate::layout`].
pub fn layout_path(routed: &std::path::Path) -> PathBuf {
    routed.with_extension("layout.json")
}

/// The error a [`PnrOptions::place_timing_check`] miss starts with.
pub const PLACEMENT_TIMING_MISS: &str = "placement misses the timing target";

/// `CommandHandler::setupContext` for the supported options.
pub fn setup_context(ctx: &mut Ctx, opts: &PnrOptions) -> Result<()> {
    let set = |ctx: &mut Ctx, k: &str, v: Property| {
        let key = ctx.id(k);
        ctx.settings.insert(key, v);
    };
    for (k, v) in &opts.settings {
        set(ctx, k, Property::string(v.as_str()));
    }
    let mut seed = 0x3141592653589793u64;
    if let Some(p) = setting_str(ctx, "seed") {
        seed = p
            .parse()
            .with_context(|| format!("bad seed setting '{p}'"))?;
    }
    if let Some(s) = opts.seed {
        seed = s;
    }
    ctx.rng.seed(seed);
    if opts.ignore_loops {
        set(ctx, "timing/ignoreLoops", Property::int(1, 1));
    }
    if opts.timing_allow_fail {
        set(ctx, "timing/allowFail", Property::int(1, 1));
    }
    if let Some(p) = &opts.placer {
        if p != "heap" && p != "sa" {
            bail!("Placer algorithm '{p}' is not supported (available options: sa, heap)");
        }
        set(ctx, "placer", Property::string(p.as_str()));
    }
    if let Some(r) = &opts.router {
        if r != "router1" && r != "router2" {
            bail!("Router algorithm '{r}' is not supported (available options: router1, router2)");
        }
        set(ctx, "router", Property::string(r.as_str()));
    }
    if let Some(f) = opts.freq_mhz
        && f > 0.0
    {
        set(ctx, "target_freq", Property::string(cpp_to_string(f * 1e6)));
    }
    if opts.no_tmdriv {
        set(ctx, "timing_driven", Property::int(0, 1));
    }
    if let Some(a) = opts.placer_heap_alpha {
        set(
            ctx,
            "placerHeap/alpha",
            Property::string(cpp_to_string(f64::from(a))),
        );
    }
    if let Some(b) = opts.placer_heap_beta {
        set(
            ctx,
            "placerHeap/beta",
            Property::string(cpp_to_string(f64::from(b))),
        );
    }
    if let Some(e) = opts.placer_heap_critexp {
        set(
            ctx,
            "placerHeap/criticalityExponent",
            Property::string(e.to_string()),
        );
    }
    if let Some(w) = opts.placer_heap_timingweight {
        set(
            ctx,
            "placerHeap/timingWeight",
            Property::string(w.to_string()),
        );
    }
    let defaults: [(&str, Property); 5] = [
        ("target_freq", Property::string(cpp_to_string(12e6))),
        ("timing_driven", Property::int(1, 1)),
        ("auto_freq", Property::int(0, 1)),
        ("placer", Property::string("heap")),
        ("router", Property::string("router1")),
    ];
    for (k, v) in defaults {
        if setting_str(ctx, k).is_none() {
            set(ctx, k, v);
        }
    }
    set(ctx, "arch.name", Property::string("generic"));
    set(ctx, "arch.type", Property::string("none"));
    set(ctx, "seed", Property::int(ctx.rng.state() as i64, 64));
    for (k, v) in [
        ("placerHeap/alpha", 0.1),
        ("placerHeap/beta", 0.9),
        ("placerHeap/criticalityExponent", 2.0),
        ("placerHeap/timingWeight", 10.0),
    ] {
        if setting_str(ctx, k).is_none() {
            let s = if v == 2.0 || v == 10.0 {
                format!("{v}")
            } else {
                cpp_to_string(v)
            };
            set(ctx, k, Property::string(s));
        }
    }
    ctx.target_freq_mhz = f64::from(ctx.setting_f64("target_freq")? as f32) / 1e6;
    Ok(())
}

/// `std::to_string(double)`: six decimals.
fn cpp_to_string(v: f64) -> String {
    format!("{v:.6}")
}

/// A setting as a string, if present.
fn setting_str(ctx: &Ctx, name: &str) -> Option<String> {
    let p = ctx.find_id(name).and_then(|id| ctx.settings.get(&id))?;
    Some(if p.is_string {
        p.str.clone()
    } else {
        p.intval.to_string()
    })
}

fn setting_or<T: std::str::FromStr>(ctx: &Ctx, name: &str, default: T) -> T {
    match setting_str(ctx, name) {
        Some(s) if s == "true" => "1".parse().unwrap_or(default),
        Some(s) if s == "false" => "0".parse().unwrap_or(default),
        Some(s) => s.trim().parse().unwrap_or(default),
        None => default,
    }
}

fn setting_bool(ctx: &Ctx, name: &str, default: bool) -> bool {
    setting_or::<i64>(ctx, name, default as i64) != 0
}

/// The analyser settings nextpnr reads from settings and the environment.
pub fn timing_cfg(ctx: &Ctx, opts: &PnrOptions) -> TimingCfg {
    TimingCfg {
        crit_period_fraction: ctx
            .env
            .get("NEXTPNR_CRIT_PERIOD_FRACTION")
            .map_or(0.0, |v| crate::agrv2k::atof(v) as f32),
        ignore_loops: setting_bool(ctx, "timing/ignoreLoops", false),
        force: opts.force,
        allow_fail: setting_bool(ctx, "timing/allowFail", false),
    }
}

/// `Router2Cfg(ctx)` with the `NPR_*` option overrides.
pub fn router2_cfg(ctx: &Ctx, timing: TimingCfg) -> Router2Cfg {
    let mut cfg = Router2Cfg {
        bb_margin_x: setting_or(ctx, "router2/bbMargin/x", 3),
        bb_margin_y: setting_or(ctx, "router2/bbMargin/y", 3),
        ipin_cost_adder: setting_or(ctx, "router2/ipinCostAdder", 0.0),
        bias_cost_factor: setting_or(ctx, "router2/biasCostFactor", 0.25),
        timing_driven: setting_bool(ctx, "timing_driven", true),
        tmg_ripup: setting_bool(ctx, "router/tmg_ripup", false),
        perf_profile: setting_bool(ctx, "router2/perfProfile", false),
        neighbour_ripup: setting_or(ctx, "router2/neighbourRipup", 300),
        full_ripup_after: setting_or(ctx, "router2/fullRipupAfter", 8),
        full_ripup_max_users: setting_or(ctx, "router2/fullRipupMaxUsers", 8),
        forced_ripup_max_crit: setting_or(ctx, "router2/forcedRipupMaxCrit", 0.8),
        stall_iterations: Some(setting_or(ctx, "router2/stallIterations", 200)).filter(|&n| n > 0),
        timing,
        ..Router2Cfg::default()
    };
    if setting_bool(ctx, "router2/alt-weights", false) {
        cfg = cfg.alt_weights();
    } else {
        cfg.init_curr_cong_weight = setting_or(ctx, "router2/initCurrCongWeight", 0.5);
        cfg.hist_cong_weight = setting_or(ctx, "router2/histCongWeight", 1.0);
        cfg.curr_cong_mult = setting_or(ctx, "router2/currCongWeightMult", 2.0);
        cfg.estimate_weight = setting_or(ctx, "router2/estimateWeight", 1.25);
    }
    let env_f = |k: &str, v: &mut f32| {
        if let Some(e) = ctx.env.get(k) {
            *v = crate::agrv2k::atof(e) as f32;
        }
    };
    env_f("NPR_INIT", &mut cfg.init_curr_cong_weight);
    env_f("NPR_HIST", &mut cfg.hist_cong_weight);
    env_f("NPR_MULT", &mut cfg.curr_cong_mult);
    env_f("NPR_EST", &mut cfg.estimate_weight);
    env_f("NPR_CRITMIN", &mut cfg.crit_floor);
    let env_n = |k: &str, v: &mut u32| {
        if let Some(e) = ctx.env.get(k) {
            *v = crate::agrv2k::atof(e) as u32;
        }
    };
    env_f("NPR_FORCED_MAX_CRIT", &mut cfg.forced_ripup_max_crit);
    if ctx.env.get("NPR_TMG_RIPUP") == Some("1") {
        cfg.tmg_ripup = true;
    }
    env_n("NPR_NEIGHBOUR_RIPUP", &mut cfg.neighbour_ripup);
    env_n("NPR_FULL_RIPUP_AFTER", &mut cfg.full_ripup_after);
    cfg.retry_single_wire = cfg.timing_driven
        && cfg.neighbour_ripup > 0
        && ctx.env.get("AGRV2K_TILE_COMPACT_TIMING") == Some("1")
        && ctx.env.get("AGRV2K_TILE_COMPACT") == Some("1")
        && ctx.env.get("NPR_FORCED_MAX_CRIT").is_none()
        && !ctx
            .find_id("router2/forcedRipupMaxCrit")
            .is_some_and(|key| ctx.settings.contains_key(&key));
    if ctx.env.get("NPR_THREADS") == Some("0") {
        cfg.threads = false;
    }
    cfg
}

/// Generic `assignArchInfo`: a port without a bel pin rule maps to itself.
pub fn assign_arch_info(ctx: &mut Ctx) {
    for c in ctx.cell_list() {
        let ports: Vec<Id> = ctx.cell(c).ports.keys().copied().collect();
        let cell = ctx.cell_mut(c);
        for p in ports {
            if !cell.bel_pins.contains_key(&p) {
                cell.bel_pins.insert(p, vec![p]);
            }
        }
    }
}

/// `print_utilisation`.
pub fn print_utilisation(arch: &Arch) {
    let ctx = &arch.ctx;
    let mut used: BTreeMap<Id, i32> = BTreeMap::new();
    for &c in ctx.cells.values() {
        *used
            .entry(arch.bel_bucket_for_cell_type(ctx.cell(c).ty))
            .or_default() += 1;
    }
    let mut available: BTreeMap<Id, i32> = BTreeMap::new();
    for (i, b) in ctx.dev.bels.iter().enumerate() {
        if !b.hidden {
            *available
                .entry(arch.bel_bucket_for_bel(crate::device::BelId(i as u32)))
                .or_default() += 1;
        }
    }
    let mut text = String::from("\nInfo: Device utilisation:\n");
    for (ty, n) in available {
        let u = used.get(&ty).copied().unwrap_or(0);
        text += &format!(
            "Info: \t{:>20}: {u:>7}/{n:>7} {:>5}%\n",
            ctx.s(ty),
            100 * u / n
        );
    }
    text += "\n";
    arch.log(&text);
}
