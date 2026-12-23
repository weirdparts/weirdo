//! Router and timing tests on a small synthetic grid.

use super::*;
use crate::ctx::{CellIdx, Ctx, NetIdx, PortRef, Strength};
use crate::device::{Device, Loc, PipId, PortType, WireId};
use crate::id::{Id, Interner};
use crate::property::Property;
use crate::rng::DeterministicRng;
use crate::route_arch::RouteArch;
use crate::timing::{CellPortKey, TimingAnalyser, TimingCfg, format_timing_results};
use std::collections::HashSet;

const PINS_IN: [&str; 5] = ["I[0]", "I[1]", "I[2]", "I[3]", "CLK"];
const PINS_OUT: [&str; 2] = ["F", "Q"];

/// A `w` x `h` grid; each tile has `t` tracks and `b` bels. Tracks link to
/// the same track of each neighbour (vertically only where `vert(x)`), and to
/// each other inside a tile. Bel outputs drive every track of their tile and
/// every track drives every bel input. With `gnd`, each tile also has a
/// constant wire driving its tracks.
pub(super) fn grid(w: i32, h: i32, t: i32, b: i32, vert: impl Fn(i32) -> bool, gnd: bool) -> Ctx {
    let mut ids = Interner::default();
    let mut dev = Device {
        lut_k: 4,
        ..Default::default()
    };
    let track = |x: i32, y: i32, k: i32| format!("N{x}_{y}_{k}");
    let wire = |dev: &mut Device, ids: &mut Interner, name: String, x, y| {
        let (n, ty) = (ids.intern(&name), ids.intern("W"));
        dev.add_wire(n, ty, x, y)
    };
    let mut pip_n = 0;
    let mut pip = |dev: &mut Device, ids: &mut Interner, s: WireId, d: WireId, delay: f32, x, y| {
        pip_n += 1;
        let (n, ty) = (ids.intern(&format!("p{pip_n}")), ids.intern("P"));
        dev.add_pip(n, ty, s, d, delay, Loc::new(x, y, 0));
    };
    for x in 0..w {
        for y in 0..h {
            for k in 0..t {
                wire(&mut dev, &mut ids, track(x, y, k), x, y);
            }
        }
    }
    let wid =
        |dev: &Device, ids: &Interner, name: &str| dev.wire_by_name[&ids.lookup(name).unwrap()];
    for x in 0..w {
        for y in 0..h {
            for k in 0..t {
                let s = wid(&dev, &ids, &track(x, y, k));
                let mut nbrs = vec![(x - 1, y), (x + 1, y)];
                if vert(x) {
                    nbrs.extend([(x, y - 1), (x, y + 1)]);
                }
                for (nx, ny) in nbrs {
                    if nx >= 0 && nx < w && ny >= 0 && ny < h {
                        let d = wid(&dev, &ids, &track(nx, ny, k));
                        pip(&mut dev, &mut ids, s, d, 0.1, nx, ny);
                    }
                }
                for k2 in 0..t {
                    if k2 != k {
                        let d = wid(&dev, &ids, &track(x, y, k2));
                        pip(&mut dev, &mut ids, s, d, 0.05, x, y);
                    }
                }
            }
            if gnd {
                let g = wire(&mut dev, &mut ids, format!("GND{x}_{y}"), x, y);
                for k in 0..t {
                    let d = wid(&dev, &ids, &track(x, y, k));
                    pip(&mut dev, &mut ids, g, d, 0.05, x, y);
                }
            }
            for z in 0..b {
                let (bn, bt) = (ids.intern(&format!("B{x}_{y}_{z}")), ids.intern("SLICE"));
                let bel = dev.add_bel(bn, bt, Loc::new(x, y, z), false, false);
                for p in PINS_IN.iter().chain(PINS_OUT.iter()) {
                    let pw = wire(&mut dev, &mut ids, format!("P{x}_{y}_{z}_{p}"), x, y);
                    let is_out = PINS_OUT.contains(p);
                    let pin = ids.intern(p);
                    dev.add_bel_pin(
                        bel,
                        pin,
                        pw,
                        if is_out { PortType::Out } else { PortType::In },
                    );
                    for k in 0..t {
                        let tw = wid(&dev, &ids, &track(x, y, k));
                        if is_out {
                            pip(&mut dev, &mut ids, pw, tw, 0.05, x, y);
                        } else {
                            pip(&mut dev, &mut ids, tw, pw, 0.05, x, y);
                        }
                    }
                }
            }
        }
    }
    let mut ctx = Ctx::new(ids, dev);
    ctx.target_freq_mhz = 12.0;
    ctx
}

/// A slice cell, placed at `(x, y, z)` when given.
pub(super) fn cell(ctx: &mut Ctx, name: &str, at: Option<(i32, i32, i32)>) -> CellIdx {
    let (n, ty) = (ctx.id(name), ctx.id("SLICE"));
    let c = ctx.create_cell(n, ty);
    for p in PINS_IN {
        let id = ctx.id(p);
        ctx.add_port(c, id, PortType::In);
    }
    for p in PINS_OUT {
        let id = ctx.id(p);
        ctx.add_port(c, id, PortType::Out);
    }
    if let Some((x, y, z)) = at {
        let bel = ctx.dev.bel_by_location(Loc::new(x, y, z));
        ctx.bind_bel(bel, c, Strength::Placer);
    }
    c
}

pub(super) fn connect(
    ctx: &mut Ctx,
    name: &str,
    drv: (CellIdx, &str),
    sinks: &[(CellIdx, &str)],
) -> NetIdx {
    let id = ctx.id(name);
    let n = ctx.create_net(id);
    let p = ctx.id(drv.1);
    ctx.connect_port(drv.0, p, n);
    for &(c, p) in sinks {
        let p = ctx.id(p);
        ctx.connect_port(c, p, n);
    }
    n
}

fn quiet_cfg() -> Router2Cfg {
    Router2Cfg {
        timing_driven: false,
        max_iterations: Some(200),
        ..Default::default()
    }
}

/// A rule-free architecture with constant wires and silent logging.
pub(super) struct TestArch {
    pub(super) ctx: Ctx,
    gnd: Id,
    pub(super) log: std::sync::Mutex<String>,
}

impl TestArch {
    pub(super) fn new(mut ctx: Ctx) -> Self {
        let gnd = ctx.id("GND");
        TestArch {
            ctx,
            gnd,
            log: Default::default(),
        }
    }
}

impl RouteArch for TestArch {
    fn ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn ctx_mut(&mut self) -> &mut Ctx {
        &mut self.ctx
    }
    fn wire_constant_value(&self, wire: WireId) -> Id {
        if self.ctx.wire_name(wire).starts_with("GND") {
            self.gnd
        } else {
            Id::NONE
        }
    }
    fn log(&self, text: &str) {
        self.log.lock().unwrap().push_str(text);
    }
}

/// Each sink's route tree, as a set of wires per net, for comparisons.
fn routing(ctx: &Ctx) -> Vec<(String, Vec<(u32, u32)>)> {
    ctx.net_list()
        .into_iter()
        .map(|n| {
            let mut w: Vec<(u32, u32)> = ctx
                .net(n)
                .wires
                .iter()
                .map(|(w, pm)| (w.0, pm.pip.0))
                .collect();
            w.sort();
            (ctx.net_name(n).to_string(), w)
        })
        .collect()
}

fn route(arch: &mut TestArch, cfg: &Router2Cfg) -> Router2Stats {
    router2(arch, cfg, &mut DeterministicRng::default()).unwrap()
}

#[test]
fn routes_point_to_point_and_fanout() {
    let mut ctx = grid(4, 4, 2, 1, |_| true, false);
    let a = cell(&mut ctx, "a", Some((0, 0, 0)));
    let b = cell(&mut ctx, "b", Some((3, 3, 0)));
    let c = cell(&mut ctx, "c", Some((3, 0, 0)));
    connect(&mut ctx, "n0", (a, "F"), &[(b, "I[0]"), (c, "I[1]")]);
    connect(&mut ctx, "n1", (b, "F"), &[(a, "I[2]")]);
    let mut arch = TestArch::new(ctx);
    let stats = route(&mut arch, &quiet_cfg());
    assert_eq!(stats.iterations, 1);
    check_routed_design(&arch).unwrap();
    let log = arch.log.lock().unwrap().clone();
    assert!(log.contains("Info:     iter=1 wires="), "{log}");
    assert!(log.contains("Routing 0 arcs."), "{log}");
}

/// Two nets along the middle row and one crossing it: the crossing net and
/// the row nets compete for the two tracks of the middle tile.
#[test]
fn congestion_negotiation() {
    let mut ctx = grid(5, 3, 2, 2, |_| true, false);
    for z in 0..2 {
        let s = cell(&mut ctx, &format!("s{z}"), Some((0, 1, z)));
        let d = cell(&mut ctx, &format!("d{z}"), Some((4, 1, z)));
        connect(&mut ctx, &format!("n{z}"), (s, "F"), &[(d, "I[0]")]);
    }
    let s = cell(&mut ctx, "vs", Some((2, 0, 0)));
    let d = cell(&mut ctx, "vd", Some((2, 2, 0)));
    connect(&mut ctx, "v", (s, "F"), &[(d, "I[0]")]);
    let mut arch = TestArch::new(ctx);
    let stats = route(&mut arch, &quiet_cfg());
    check_routed_design(&arch).unwrap();
    let ctx = &arch.ctx;
    let mut seen = HashSet::new();
    for n in ctx.net_list() {
        for w in ctx.net(n).wires.keys() {
            assert!(seen.insert(*w), "wire {} shared", ctx.wire_name(*w));
        }
    }
    assert!(
        stats.iterations > 1,
        "expected negotiation, got {} iteration(s)",
        stats.iterations
    );
}

#[test]
fn routing_is_deterministic_single_and_multithreaded() {
    let build = || {
        let mut ctx = grid(16, 16, 8, 1, |_| true, false);
        let mut rng = DeterministicRng::default();
        let mut cells = Vec::new();
        for x in 0..16 {
            for y in 0..16 {
                cells.push(cell(&mut ctx, &format!("c{x}_{y}"), Some((x, y, 0))));
            }
        }
        let mut used_inputs = HashSet::new();
        for i in 0..320 {
            let d = cells[rng.rng_n(cells.len() as i32) as usize];
            let dl = ctx.bel_location(ctx.cell(d).bel);
            let mut sinks = Vec::new();
            for _ in 0..1 + rng.rng_n(3) {
                // Mostly local nets, so most fall inside a partition.
                let (x, y) = (
                    (dl.x + rng.rng_n(7) - 3).clamp(0, 15),
                    (dl.y + rng.rng_n(7) - 3).clamp(0, 15),
                );
                let s = cells[(x * 16 + y) as usize];
                let pin = PINS_IN[rng.rng_n(4) as usize];
                if s != d && used_inputs.insert((s, pin)) {
                    sinks.push((s, pin));
                }
            }
            if !sinks.is_empty() {
                let drv = ["F", "Q"][(i % 2) as usize];
                if ctx.port_net(d, ctx.ids.lookup(drv).unwrap()).is_none() {
                    connect(&mut ctx, &format!("n{i}"), (d, drv), &sinks);
                }
            }
        }
        TestArch::new(ctx)
    };
    let mut a = build();
    assert!(a.ctx.nets.len() >= 200, "{} nets", a.ctx.nets.len());
    let mut b = build();
    let mut c = build();
    route(&mut a, &quiet_cfg());
    route(&mut b, &quiet_cfg());
    route(
        &mut c,
        &Router2Cfg {
            threads: false,
            ..quiet_cfg()
        },
    );
    check_routed_design(&a).unwrap();
    assert_eq!(routing(&a.ctx), routing(&b.ctx));
    assert_eq!(routing(&a.ctx), routing(&c.ctx));
}

/// Locked routing is left alone; placer-strength routing reserves its wires.
#[test]
fn prebound_routing_and_reservations() {
    for strength in [Strength::Fixed, Strength::Placer] {
        let mut ctx = grid(3, 3, 1, 2, |_| true, false);
        let a = cell(&mut ctx, "a", Some((0, 1, 0)));
        let b = cell(&mut ctx, "b", Some((2, 1, 0)));
        let c = cell(&mut ctx, "c", Some((1, 1, 0)));
        let d = cell(&mut ctx, "d", Some((1, 0, 0)));
        connect(&mut ctx, "na", (a, "F"), &[(b, "I[0]")]);
        let nc = connect(&mut ctx, "nc", (c, "F"), &[(d, "I[1]")]);
        // nc: P1_1_0_F -> N1_1_0 -> N1_0_0 -> P1_0_0_I[1]
        let w = |ctx: &Ctx, n: &str| ctx.dev.wire_by_name[&ctx.ids.lookup(n).unwrap()];
        let pip = |ctx: &Ctx, s: &str, d: &str| {
            let (s, d) = (w(ctx, s), w(ctx, d));
            *ctx.dev
                .pips_downhill(s)
                .iter()
                .find(|&&p| ctx.dev.pip(p).dst == d)
                .unwrap()
        };
        let src = w(&ctx, "P1_1_0_F");
        ctx.bind_wire(src, nc, strength);
        for (s, d) in [
            ("P1_1_0_F", "N1_1_0"),
            ("N1_1_0", "N1_0_0"),
            ("N1_0_0", "P1_0_0_I[1]"),
        ] {
            let p = pip(&ctx, s, d);
            ctx.bind_pip(p, nc, strength);
        }
        let before: Vec<(WireId, PipId)> = ctx
            .net(nc)
            .wires
            .iter()
            .map(|(w, pm)| (*w, pm.pip))
            .collect();
        let mut arch = TestArch::new(ctx);
        route(&mut arch, &quiet_cfg());
        let ctx = &arch.ctx;
        let after: Vec<(WireId, PipId)> = ctx
            .net(nc)
            .wires
            .iter()
            .map(|(w, pm)| (*w, pm.pip))
            .collect();
        let (mut x, mut y) = (before.clone(), after);
        x.sort();
        y.sort();
        assert_eq!(x, y, "{strength:?}");
        let na = ctx.net_by_name(ctx.ids.lookup("na").unwrap()).unwrap();
        assert!(!ctx.net(na).wires.contains_key(&w(ctx, "N1_1_0")));
        // The detour goes through the top or bottom row.
        assert!(ctx.net(na).wires.len() > 6);
    }
}

/// Three nets through a two-track cut can never route: the stall detector
/// stops the negotiation.
#[test]
fn stall_detector_stops() {
    let mut ctx = grid(3, 1, 2, 3, |_| true, false);
    for z in 0..3 {
        let s = cell(&mut ctx, &format!("s{z}"), Some((0, 0, z)));
        let d = cell(&mut ctx, &format!("d{z}"), Some((2, 0, z)));
        connect(&mut ctx, &format!("n{z}"), (s, "F"), &[(d, "I[0]")]);
    }
    let mut arch = TestArch::new(ctx);
    let err = router2(
        &mut arch,
        &Router2Cfg {
            stall_iterations: Some(5),
            max_iterations: None,
            ..quiet_cfg()
        },
        &mut DeterministicRng::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("stalled"), "{err}");
}

/// Vertical links exist only in the last column, so the arc from (0,0) to
/// (0,1) must leave its bounding box.
#[test]
fn bounding_box_fallback() {
    let mut ctx = grid(10, 2, 1, 1, |x| x == 9, false);
    let a = cell(&mut ctx, "a", Some((0, 0, 0)));
    let b = cell(&mut ctx, "b", Some((0, 1, 0)));
    connect(&mut ctx, "n", (a, "F"), &[(b, "I[0]")]);
    let mut arch = TestArch::new(ctx);
    route(&mut arch, &quiet_cfg());
    check_routed_design(&arch).unwrap();
    let ctx = &arch.ctx;
    let n = ctx.net_by_name(ctx.ids.lookup("n").unwrap()).unwrap();
    let max_x = ctx
        .net(n)
        .wires
        .keys()
        .map(|w| ctx.dev.wire(*w).x)
        .max()
        .unwrap();
    assert_eq!(max_x, 9);
}

/// A constant net routes each sink back to the nearest constant wire.
#[test]
fn constant_nets() {
    let mut ctx = grid(4, 4, 2, 1, |_| true, true);
    let drv = cell(&mut ctx, "gnd_drv", Some((0, 0, 0)));
    let s1 = cell(&mut ctx, "s1", Some((3, 3, 0)));
    let s2 = cell(&mut ctx, "s2", Some((2, 0, 0)));
    let n = connect(&mut ctx, "gnd", (drv, "F"), &[(s1, "I[0]"), (s2, "I[3]")]);
    ctx.net_mut(n).constant_value = ctx.id("GND");
    let mut arch = TestArch::new(ctx);
    route(&mut arch, &quiet_cfg());
    check_routed_design(&arch).unwrap();
    let ctx = &arch.ctx;
    let roots: Vec<&str> = ctx
        .net(n)
        .wires
        .iter()
        .filter(|(_, pm)| pm.pip.is_none())
        .map(|(w, _)| ctx.wire_name(*w))
        .collect();
    assert!(roots.iter().all(|r| r.starts_with("GND")), "{roots:?}");
    assert!(
        roots.contains(&"GND3_3") && roots.contains(&"GND2_0"),
        "{roots:?}"
    );
}

// ---- timing ----

fn ff(ctx: &mut Ctx, name: &str, clk: Option<NetIdx>) -> CellIdx {
    let c = cell(ctx, name, None);
    let (n, d, q, ck) = (ctx.cell(c).name, ctx.id("I[0]"), ctx.id("Q"), ctx.id("CLK"));
    ctx.add_cell_timing_clock(n, ck);
    ctx.add_cell_timing_setup_hold(n, d, ck, 0.2, 0.1);
    ctx.add_cell_timing_clock_to_out(n, q, ck, 0.5);
    if let Some(clk) = clk {
        ctx.connect_port(c, ck, clk);
    }
    c
}

fn lut(ctx: &mut Ctx, name: &str, delay: f32) -> CellIdx {
    let c = cell(ctx, name, None);
    let (n, i0, i1, f) = (
        ctx.cell(c).name,
        ctx.id("I[0]"),
        ctx.id("I[1]"),
        ctx.id("F"),
    );
    ctx.add_cell_timing_delay(n, i0, f, delay);
    ctx.add_cell_timing_delay(n, i1, f, delay);
    c
}

fn clock_net(ctx: &mut Ctx, name: &str) -> NetIdx {
    let src = cell(ctx, &format!("{name}_src"), None);
    let id = ctx.id(name);
    let n = ctx.create_net(id);
    let f = ctx.id("F");
    ctx.connect_port(src, f, n);
    n
}

fn report(ctx: &Ctx, tmg: &TimingAnalyser) -> String {
    format_timing_results(
        ctx,
        &TimingCfg::default(),
        tmg.get_timing_result(),
        false,
        true,
        true,
        false,
    )
    .0
}

fn analyse(ctx: &Ctx) -> TimingAnalyser {
    let mut tmg = TimingAnalyser::new(TimingCfg::default());
    tmg.with_clock_skew = true;
    tmg.setup(ctx, false, true).unwrap();
    tmg
}

fn key(ctx: &Ctx, cell: CellIdx, port: &str) -> CellPortKey {
    CellPortKey {
        cell,
        port: ctx.ids.lookup(port).unwrap(),
    }
}

#[test]
fn timing_comb_and_registers() {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 12.0;
    let clk = clock_net(&mut ctx, "clk");
    let f1 = ff(&mut ctx, "f1", Some(clk));
    let f2 = ff(&mut ctx, "f2", Some(clk));
    let f3 = ff(&mut ctx, "f3", Some(clk));
    let l1 = lut(&mut ctx, "l1", 1.0);
    let l2 = lut(&mut ctx, "l2", 1.0);
    // f1 -> l1 -> l2 -> f2 (2.7 ns), f1 -> f3 (0.7 ns)
    connect(&mut ctx, "q1", (f1, "Q"), &[(l1, "I[0]"), (f3, "I[0]")]);
    connect(&mut ctx, "a", (l1, "F"), &[(l2, "I[1]")]);
    connect(&mut ctx, "b", (l2, "F"), &[(f2, "I[0]")]);
    let tmg = analyse(&ctx);
    let text = report(&ctx, &tmg);
    assert!(
        text.contains("Info: Max frequency for clock 'clk': 370.37 MHz (PASS at 12.00 MHz)\n"),
        "{text}"
    );
    assert!(
        text.contains("Info: Critical path report for clock 'clk' (posedge -> posedge):\n"),
        "{text}"
    );
    assert!(
        text.contains("Info:   clk-to-q  0.50  0.50 Source f1.Q\n"),
        "{text}"
    );
    assert!(
        text.contains("Info:      setup  0.20  2.70 Source f2.I[0]\n"),
        "{text}"
    );
    assert!(
        text.contains("Info: 2.70 ns logic, 0.00 ns routing\n"),
        "{text}"
    );
    assert_eq!(tmg.get_criticality(key(&ctx, f2, "I[0]")), 1.0);
    let c3 = tmg.get_criticality(key(&ctx, f3, "I[0]"));
    assert!((c3 - 0.7 / 2.7).abs() < 1e-5, "{c3}");
    let period = 1000.0 / 12.0;
    assert!((tmg.get_setup_slack(key(&ctx, f2, "I[0]")) - (period - 2.7)).abs() < 1e-3);
    // Period-relative criticality.
    let mut t2 = TimingAnalyser::new(TimingCfg {
        crit_period_fraction: 1.0,
        ..Default::default()
    });
    t2.setup(&ctx, false, false).unwrap();
    let c = t2.get_criticality(key(&ctx, f2, "I[0]"));
    assert!((c - 2.7 / period).abs() < 1e-5, "{c}");
}

#[test]
fn timing_hold_violation() {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 12.0;
    let clk = clock_net(&mut ctx, "clk");
    let f1 = cell(&mut ctx, "f1", None);
    let f2 = ff(&mut ctx, "f2", Some(clk));
    let (n, q, ck) = (ctx.cell(f1).name, ctx.id("Q"), ctx.id("CLK"));
    ctx.add_cell_timing_clock(n, ck);
    ctx.add_cell_timing_clock_to_out(n, q, ck, 0.05);
    ctx.connect_port(f1, ck, clk);
    connect(&mut ctx, "q", (f1, "Q"), &[(f2, "I[0]")]);
    let tmg = analyse(&ctx);
    assert_eq!(tmg.get_timing_result().min_delay_violations.len(), 1);
    let text = report(&ctx, &tmg);
    assert!(
        text.contains("ERROR: Hold/min time violation for clock 'posedge clk':\n"),
        "{text}"
    );
}

#[test]
fn timing_two_clock_domains() {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 12.0;
    let ca = clock_net(&mut ctx, "clk_a");
    let cb = clock_net(&mut ctx, "clkb");
    ctx.net_mut(cb).clock_period = Some(10.0);
    let a1 = ff(&mut ctx, "a1", Some(ca));
    let a2 = ff(&mut ctx, "a2", Some(ca));
    let b1 = ff(&mut ctx, "b1", Some(cb));
    let b2 = ff(&mut ctx, "b2", Some(cb));
    let l = lut(&mut ctx, "l", 2.0);
    connect(&mut ctx, "qa", (a1, "Q"), &[(a2, "I[0]"), (l, "I[0]")]);
    connect(&mut ctx, "x", (l, "F"), &[(b1, "I[0]")]);
    connect(&mut ctx, "qb", (b1, "Q"), &[(b2, "I[0]")]);
    let tmg = analyse(&ctx);
    let text = report(&ctx, &tmg);
    assert!(
        text.contains("Info: Max frequency for clock 'clk_a': 1428.57 MHz (PASS at 12.00 MHz)\n"),
        "{text}"
    );
    assert!(
        text.contains("Info: Max frequency for clock  'clkb': 1428.57 MHz (PASS at 100.00 MHz)\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "Info: Critical path report for cross-domain path 'posedge clk_a' -> 'posedge clkb':\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("Info: Max delay posedge clk_a -> posedge clkb: 2.70 ns\n"),
        "{text}"
    );
    // Period-relative slack only counts same-domain pairs.
    assert_eq!(tmg.get_setup_slack(key(&ctx, b1, "I[0]")), f32::MAX);
    assert!(tmg.get_clock_delays().is_empty());
}

#[test]
fn timing_related_clocks() {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 12.0;
    let ca = clock_net(&mut ctx, "clk_a");
    let buf = lut(&mut ctx, "buf", 0.3);
    let cb = connect(&mut ctx, "clk_b", (buf, "F"), &[]);
    let i0 = ctx.id("I[0]");
    ctx.connect_port(buf, i0, ca);
    let a1 = ff(&mut ctx, "a1", Some(ca));
    let a2 = ff(&mut ctx, "a2", Some(ca));
    let b1 = ff(&mut ctx, "b1", Some(cb));
    connect(&mut ctx, "x", (a1, "Q"), &[(b1, "I[0]"), (a2, "I[0]")]);
    let tmg = analyse(&ctx);
    let (na, nb) = (
        ctx.ids.lookup("clk_a").unwrap(),
        ctx.ids.lookup("clk_b").unwrap(),
    );
    assert!((tmg.get_clock_delays().get(&(na, nb)).unwrap() - 0.3).abs() < 1e-6);
    let text = report(&ctx, &tmg);
    assert!(
        text.contains("Clock to clock delay posedge clk_a -> posedge clk_b: 0.30 ns"),
        "{text}"
    );
}

#[test]
fn timing_clock_net_attribute() {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 12.0;
    let clk = clock_net(&mut ctx, "clk");
    let f1 = ff(&mut ctx, "f1", Some(clk));
    // A hard lane: clock port unconnected, timed against `clk` by attribute.
    let h = ff(&mut ctx, "hard", None);
    let attr = ctx.id("timing_clock_net");
    ctx.cell_mut(h).attrs.insert(attr, Property::string("clk"));
    let l = lut(&mut ctx, "l", 3.0);
    connect(&mut ctx, "q", (f1, "Q"), &[(l, "I[0]")]);
    connect(&mut ctx, "x", (l, "F"), &[(h, "I[0]")]);
    let tmg = analyse(&ctx);
    let text = report(&ctx, &tmg);
    assert!(
        text.contains("Info: Max frequency for clock 'clk': 270.27 MHz (PASS at 12.00 MHz)\n"),
        "{text}"
    );
    assert_eq!(tmg.get_criticality(key(&ctx, h, "I[0]")), 1.0);
    // Without the attribute the lane is not an endpoint.
    ctx.cell_mut(h).attrs.remove(&attr);
    let tmg = analyse(&ctx);
    assert!(report(&ctx, &tmg).contains("No Fmax available"));
}

#[test]
fn timing_drives_routing() {
    let mut ctx = grid(6, 6, 4, 2, |_| true, false);
    let clk_src = cell(&mut ctx, "clk_src", Some((5, 5, 1)));
    let clk = connect(&mut ctx, "clk", (clk_src, "Q"), &[]);
    let mut prev = None;
    for (i, (x, y)) in [(0, 0), (2, 3), (5, 0), (1, 5)].into_iter().enumerate() {
        let c = cell(&mut ctx, &format!("r{i}"), Some((x, y, 0)));
        let (n, d, q, ck) = (ctx.cell(c).name, ctx.id("I[0]"), ctx.id("Q"), ctx.id("CLK"));
        ctx.add_cell_timing_clock(n, ck);
        ctx.add_cell_timing_setup_hold(n, d, ck, 0.2, 0.0);
        ctx.add_cell_timing_clock_to_out(n, q, ck, 0.5);
        ctx.connect_port(c, ck, clk);
        if let Some(p) = prev {
            connect(&mut ctx, &format!("d{i}"), (p, "Q"), &[(c, "I[0]")]);
        }
        prev = Some(c);
    }
    let mut arch = TestArch::new(ctx);
    let cfg = Router2Cfg {
        tmg_ripup: true,
        ..Default::default()
    };
    route(&mut arch, &cfg);
    check_routed_design(&arch).unwrap();
    let log = arch.log.lock().unwrap().clone();
    assert!(log.contains("tmgfail=0"), "{log}");
    assert!(log.contains("Max frequency for clock 'clk': "), "{log}");
    let r = PortRef {
        cell: arch
            .ctx
            .cell_by_name(arch.ctx.ids.lookup("r2").unwrap())
            .unwrap(),
        port: arch.ctx.ids.lookup("I[0]").unwrap(),
    };
    let n = arch.ctx.port_net(r.cell, r.port).unwrap();
    assert!(arch.net_route_delay(n, r) > 0.0);
}

/// Load the real device and route a synthetic netlist without AG32 rules.
/// `AGRV2K_TEST_DEVDB=<devdb dir> cargo test -p weird-agrv2k --release -- --ignored --nocapture devdb_speed`
#[test]
#[ignore = "needs a device database; set AGRV2K_TEST_DEVDB"]
fn devdb_speed() {
    let dir = std::env::var("AGRV2K_TEST_DEVDB").unwrap();
    let nets: usize = std::env::var("AGRV2K_NETS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(800);
    let mut ids = Interner::default();
    let t = std::time::Instant::now();
    let dev = crate::devdb::load(std::path::Path::new(&dir), &mut ids).unwrap();
    eprintln!(
        "loaded {} wires, {} pips in {:?}",
        dev.wires.len(),
        dev.pips.len(),
        t.elapsed()
    );
    let mut ctx = Ctx::new(ids, dev);
    ctx.target_freq_mhz = 50.0;
    let slice = ctx.id("GENERIC_SLICE");
    let bels: Vec<_> = (0..ctx.dev.bels.len())
        .map(|b| crate::device::BelId(b as u32))
        .filter(|&b| ctx.dev.bel(b).ty == slice)
        .collect();
    let mut rng = DeterministicRng::default();
    let mut order = bels.clone();
    rng.shuffle(&mut order);
    let mut cells = Vec::new();
    let (f, ins) = (
        ctx.id("F"),
        ["I[0]", "I[1]", "I[2]", "I[3]"].map(|p| ctx.id(p)),
    );
    for (i, &bel) in order.iter().take(nets.min(order.len())).enumerate() {
        let n = ctx.id(&format!("lut{i}"));
        let c = ctx.create_cell(n, slice);
        ctx.add_port(c, f, PortType::Out);
        for p in ins {
            ctx.add_port(c, p, PortType::In);
        }
        ctx.bind_bel(bel, c, Strength::Placer);
        ctx.add_cell_timing_delay(n, ins[0], f, 0.4);
        cells.push(c);
    }
    let mut free: Vec<(CellIdx, Id)> = cells.iter().flat_map(|&c| ins.map(|p| (c, p))).collect();
    rng.shuffle(&mut free);
    for (i, &c) in cells.iter().enumerate() {
        let fanout = 1 + rng.rng_n(3) as usize;
        let l = ctx.bel_location(ctx.cell(c).bel);
        let mut sinks = Vec::new();
        // Prefer nearby inputs, as a placer would.
        free.sort_by_cached_key(|&(s, _)| {
            let m = ctx.bel_location(ctx.cell(s).bel);
            (m.x - l.x).abs() + (m.y - l.y).abs() + rng.rng_n(4)
        });
        while sinks.len() < fanout {
            let Some(pos) = free.iter().position(|&(s, _)| s.0 > c.0) else {
                break;
            };
            sinks.push(free.remove(pos));
        }
        let n = ctx.id(&format!("net{i}"));
        let net = ctx.create_net(n);
        ctx.connect_port(c, f, net);
        for (s, p) in sinks {
            ctx.connect_port(s, p, net);
        }
    }
    let t = std::time::Instant::now();
    let stats = router2(
        &mut ctx,
        &Router2Cfg::default(),
        &mut DeterministicRng::default(),
    )
    .unwrap();
    eprintln!("{} nets: {stats:?}, total {:?}", cells.len(), t.elapsed());
}

fn capture_budget(ctx: &mut Ctx, cell: CellIdx, extra: f32, cycles: f32, clock_mhz: f32) {
    let name = ctx.cell(cell).name;
    let port = ctx.id("I[0]");
    let info = ctx
        .cell_timing
        .get_mut(&name)
        .unwrap()
        .clocking_info
        .get_mut(&port)
        .unwrap()
        .last_mut()
        .unwrap();
    let physical = info.setup.max_delay;
    info.setup += crate::delay::DelayPair::new(extra);
    info.budget = crate::delay::TimingBudget {
        setup_extra: extra,
        setup_physical: Some(physical),
        cycles,
        clock_mhz,
    };
}

#[test]
fn timing_fmax_selects_limiting_normalized_endpoint_at_every_target() {
    for target in [50.0f32, 100.0, 200.0, 500.0] {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        ctx.target_freq_mhz = f64::from(target);
        let clk = clock_net(&mut ctx, "clk");
        let source = ff(&mut ctx, "source", Some(clk));
        let ordinary = ff(&mut ctx, "ordinary", Some(clk));
        let relaxed = ff(&mut ctx, "relaxed", Some(clk));
        let short = lut(&mut ctx, "short", 6.0);
        let long = lut(&mut ctx, "long", 12.0);
        connect(
            &mut ctx,
            "q",
            (source, "Q"),
            &[(short, "I[0]"), (long, "I[0]")],
        );
        connect(&mut ctx, "short_path", (short, "F"), &[(ordinary, "I[0]")]);
        connect(&mut ctx, "long_path", (long, "F"), &[(relaxed, "I[0]")]);
        capture_budget(&mut ctx, relaxed, -1000.0 / target, 2.0, target);
        let timing = analyse(&ctx);
        let clock = ctx.net(clk).name;
        let f = *timing.get_timing_result().clock_fmax.get(&clock).unwrap();
        assert!(
            (f.achieved - 1000.0 / 6.7).abs() < 0.001,
            "target={target}, {f:?}"
        );
        assert_eq!(f.constraint, target);
        assert_eq!(
            f.achieved > target,
            timing.get_setup_slack(key(&ctx, ordinary, "I[0]")) > 0.0
        );
        let path = timing.get_timing_result().clock_paths.get(&clock).unwrap();
        assert_eq!(ctx.s(path.segments.last().unwrap().to.0), "ordinary");
    }
}

#[test]
fn timing_split_clock_fmax_reports_physical_clock_rate() {
    for core_target in [40.0f32, 80.0, 160.0] {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        ctx.target_freq_mhz = f64::from(core_target);
        let system_target = core_target / 2.0;
        let clk = clock_net(&mut ctx, "system");
        let a = ff(&mut ctx, "a", Some(clk));
        let b = ff(&mut ctx, "b", Some(clk));
        let logic = lut(&mut ctx, "logic", 2.0);
        connect(&mut ctx, "q", (a, "Q"), &[(logic, "I[0]")]);
        connect(&mut ctx, "d", (logic, "F"), &[(b, "I[0]")]);
        capture_budget(
            &mut ctx,
            b,
            1000.0 / core_target - 1000.0 / system_target,
            1.0,
            system_target,
        );
        let timing = analyse(&ctx);
        let f = *timing
            .get_timing_result()
            .clock_fmax
            .get(&ctx.net(clk).name)
            .unwrap();
        assert!((f.achieved - 1000.0 / 2.7).abs() < 0.003, "{f:?}");
        assert_eq!(f.constraint, system_target);
    }
}

#[test]
fn timing_multicycle_opposite_edge_keeps_half_cycle_budget() {
    for target in [100.0f32, 200.0] {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        ctx.target_freq_mhz = f64::from(target);
        let clk = clock_net(&mut ctx, "clk");
        let a = ff(&mut ctx, "a", Some(clk));
        let b = ff(&mut ctx, "b", Some(clk));
        let logic = lut(&mut ctx, "logic", 2.0);
        connect(&mut ctx, "q", (a, "Q"), &[(logic, "I[0]")]);
        connect(&mut ctx, "d", (logic, "F"), &[(b, "I[0]")]);
        capture_budget(&mut ctx, b, -1000.0 / target, 2.0, target);
        let name = ctx.cell(b).name;
        let port = ctx.id("I[0]");
        ctx.cell_timing
            .get_mut(&name)
            .unwrap()
            .clocking_info
            .get_mut(&port)
            .unwrap()[0]
            .edge = crate::delay::ClockEdge::Falling;
        let timing = analyse(&ctx);
        let f = *timing
            .get_timing_result()
            .clock_fmax
            .get(&ctx.net(clk).name)
            .unwrap();
        assert!((f.achieved - 1500.0 / 2.7).abs() < 0.003, "{f:?}");
    }
}

fn timing_mixed_launches(rule: &str, other_destination: bool) -> (Ctx, CellIdx) {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 200.0;
    ctx.env = crate::env::Env::from_vars([("AGRV2K_TIMING_PATHS".into(), rule.into())]);
    let clk = clock_net(&mut ctx, "clk");
    let a = ff(&mut ctx, "source_a", Some(clk));
    let b = ff(&mut ctx, "source_b", Some(clk));
    let c = ff(&mut ctx, "capture", Some(clk));
    let la = lut(&mut ctx, "a_logic", 7.0);
    let lb = lut(&mut ctx, "b_logic", 4.0);
    let mix = lut(&mut ctx, "mix", 2.0);
    connect(&mut ctx, "qa", (a, "Q"), &[(la, "I[0]")]);
    connect(&mut ctx, "qb", (b, "Q"), &[(lb, "I[0]")]);
    let na = connect(&mut ctx, "a_path", (la, "F"), &[(mix, "I[0]")]);
    connect(&mut ctx, "b_path", (lb, "F"), &[(mix, "I[1]")]);
    connect(&mut ctx, "mixed", (mix, "F"), &[(c, "I[0]")]);
    if other_destination {
        let d = ff(&mut ctx, "other", Some(clk));
        let input = ctx.id("I[0]");
        ctx.connect_port(d, input, na);
    }
    (ctx, c)
}

#[test]
fn timing_source_specific_multicycle_preserves_other_launch_into_same_input() {
    let (ctx, capture) = timing_mixed_launches(
        r#"[{"from":"source_a","to":"capture","multicycle":2}]"#,
        false,
    );
    let timing = analyse(&ctx);
    let clock = ctx.ids.lookup("clk").unwrap();
    let f = timing.get_timing_result().clock_fmax.get(&clock).unwrap();
    // source_a has 9.7 ns and two cycles. source_b still has 6.7 ns and one.
    assert!((f.achieved - 1000.0 / 6.7).abs() < 0.001, "{f:?}");
    assert!(timing.get_setup_slack(key(&ctx, capture, "I[0]")) < 0.0);
}

#[test]
fn timing_source_specific_false_path_preserves_other_launch_and_destination() {
    let rule = r#"[{"from":"source_a","to":"capture","false_path":true}]"#;
    let (ctx, _) = timing_mixed_launches(rule, false);
    let timing = analyse(&ctx);
    let clock = ctx.ids.lookup("clk").unwrap();
    assert!(
        (timing
            .get_timing_result()
            .clock_fmax
            .get(&clock)
            .unwrap()
            .achieved
            - 1000.0 / 6.7)
            .abs()
            < 0.001
    );
    let (ctx, _) = timing_mixed_launches(rule, true);
    let timing = analyse(&ctx);
    let clock = ctx.ids.lookup("clk").unwrap();
    // The same source's 7.7 ns route to 'other' remains timed.
    assert!(
        (timing
            .get_timing_result()
            .clock_fmax
            .get(&clock)
            .unwrap()
            .achieved
            - 1000.0 / 7.7)
            .abs()
            < 0.001
    );
    assert_eq!(
        ctx.s(timing
            .get_timing_result()
            .clock_paths
            .get(&clock)
            .unwrap()
            .segments
            .last()
            .unwrap()
            .to
            .0),
        "other"
    );
}

#[test]
fn timing_source_false_path_suppresses_only_matching_hold_violations() {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 100.0;
    let clk = clock_net(&mut ctx, "clk");
    let a = ff(&mut ctx, "source_a", Some(clk));
    let b = ff(&mut ctx, "source_b", Some(clk));
    let c = ff(&mut ctx, "capture", Some(clk));
    let name = ctx.cell(c).name;
    let p = ctx.id("I[1]");
    let ck = ctx.id("CLK");
    ctx.add_cell_timing_setup_hold(name, p, ck, 0.2, 0.6);
    connect(&mut ctx, "a", (a, "Q"), &[(c, "I[0]")]);
    connect(&mut ctx, "b", (b, "Q"), &[(c, "I[1]")]);
    let baseline = analyse(&ctx);
    assert_eq!(baseline.get_timing_result().min_delay_violations.len(), 1);
    ctx.env = crate::env::Env::from_vars([(
        "AGRV2K_TIMING_PATHS".into(),
        r#"[{"from":"source_a","to":"capture","false_path":true}]"#.into(),
    )]);
    let timing = analyse(&ctx);
    assert_eq!(timing.get_timing_result().min_delay_violations.len(), 1);
    ctx.env = crate::env::Env::from_vars([(
        "AGRV2K_TIMING_PATHS".into(),
        r#"[{"from":"source_b","to":"capture","false_path":true}]"#.into(),
    )]);
    assert!(
        analyse(&ctx)
            .get_timing_result()
            .min_delay_violations
            .is_empty()
    );
}

#[test]
fn timing_source_multicycle_refuses_unrelated_clocks() {
    let mut ctx = Ctx::new(Interner::default(), Device::default());
    ctx.target_freq_mhz = 100.0;
    let ca = clock_net(&mut ctx, "ca");
    let cb = clock_net(&mut ctx, "cb");
    let a = ff(&mut ctx, "source", Some(ca));
    let b = ff(&mut ctx, "capture", Some(cb));
    connect(&mut ctx, "q", (a, "Q"), &[(b, "I[0]")]);
    ctx.env = crate::env::Env::from_vars([(
        "AGRV2K_TIMING_PATHS".into(),
        r#"[{"from":"source","to":"capture","multicycle":2}]"#.into(),
    )]);
    let mut t = TimingAnalyser::new(TimingCfg::default());
    assert!(
        t.setup(&ctx, false, true)
            .unwrap_err()
            .to_string()
            .contains("shared clock")
    );
    ctx.env = crate::env::Env::from_vars([(
        "AGRV2K_TIMING_PATHS".into(),
        r#"[{"from":"source","to":"capture","false_path":true}]"#.into(),
    )]);
    assert!(analyse(&ctx).get_timing_result().xclock_paths.is_empty());
}

#[test]
fn timing_large_multicycle_budget_retains_physical_delay() {
    for target in [1.0f32, 100.0, 1000.0] {
        let mut ctx = Ctx::new(Interner::default(), Device::default());
        ctx.target_freq_mhz = f64::from(target);
        let clk = clock_net(&mut ctx, "clk");
        let a = ff(&mut ctx, "a", Some(clk));
        let b = ff(&mut ctx, "b", Some(clk));
        let logic = lut(&mut ctx, "logic", 2.0);
        connect(&mut ctx, "q", (a, "Q"), &[(logic, "I[0]")]);
        connect(&mut ctx, "d", (logic, "F"), &[(b, "I[0]")]);
        let cycles = 1_000_000_000.0;
        capture_budget(
            &mut ctx,
            b,
            -(cycles - 1.0) * 1000.0 / target,
            cycles,
            target,
        );
        let timing = analyse(&ctx);
        let f = timing
            .get_timing_result()
            .clock_fmax
            .get(&ctx.net(clk).name)
            .unwrap();
        assert!(f.achieved.is_finite());
        assert!(
            (f.achieved / (1000.0 * cycles / 2.7) - 1.0).abs() < 0.00001,
            "{f:?}"
        );
    }
}

#[test]
fn timing_shared_logical_clock_selects_worst_physical_frequency_margin() {
    for active in [false, true] {
        for system_delay in [6.0f32, 12.0] {
            for target in [0.1f32, 100.0, 200.0, 300.0] {
                let mut ctx = Ctx::new(Interner::default(), Device::default());
                ctx.target_freq_mhz = f64::from(target);
                if active {
                    // Separate the capture groups without excluding any real path.
                    ctx.env = crate::env::Env::from_vars([(
                        "AGRV2K_TIMING_PATHS".into(),
                        r#"[{"from":"unused","to":"system","false_path":true}]"#.into(),
                    )]);
                }
                let clk = clock_net(&mut ctx, "shared_clock");
                let source = ff(&mut ctx, "source", Some(clk));
                let system = ff(&mut ctx, "system", Some(clk));
                let core = ff(&mut ctx, "core", Some(clk));
                let ls = lut(&mut ctx, "system_logic", system_delay);
                let lc = lut(&mut ctx, "core_logic", 5.0);
                connect(&mut ctx, "q", (source, "Q"), &[(ls, "I[0]"), (lc, "I[0]")]);
                connect(&mut ctx, "system_d", (ls, "F"), &[(system, "I[0]")]);
                connect(&mut ctx, "core_d", (lc, "F"), &[(core, "I[0]")]);
                capture_budget(
                    &mut ctx,
                    system,
                    1000.0 / target - 1000.0 / (target / 2.0),
                    1.0,
                    target / 2.0,
                );
                capture_budget(&mut ctx, core, 0.0, 1.0, target);
                let timing = analyse(&ctx);
                let f = timing
                    .get_timing_result()
                    .clock_fmax
                    .get(&ctx.net(clk).name)
                    .unwrap();
                let (limiting, delay, rate) = if system_delay > 10.0 {
                    (system, system_delay + 0.7, target / 2.0)
                } else {
                    (core, 5.7, target)
                };
                assert!(
                    (f.achieved - 1000.0 / delay).abs() < 0.005,
                    "active={active}, system_delay={system_delay}, target={target}: {f:?}"
                );
                assert_eq!(f.constraint, rate);
                assert_eq!(
                    f.achieved > f.constraint,
                    timing.get_setup_slack(key(&ctx, limiting, "I[0]")) > 0.0
                );
                let path = timing
                    .get_timing_result()
                    .clock_paths
                    .get(&ctx.net(clk).name)
                    .unwrap();
                assert_eq!(path.segments.last().unwrap().to.0, ctx.cell(limiting).name);
            }
        }
    }
}

#[test]
fn timing_source_multicycle_requires_one_physical_rate_on_shared_logical_clock() {
    for source_rate in [100.0f32, 200.0] {
        for cycles in [1, 2, 4] {
            let mut ctx = Ctx::new(Interner::default(), Device::default());
            ctx.target_freq_mhz = 200.0;
            let clk = clock_net(&mut ctx, "shared_clock");
            let source = ff(&mut ctx, "source", Some(clk));
            let capture = ff(&mut ctx, "capture", Some(clk));
            connect(&mut ctx, "q", (source, "Q"), &[(capture, "I[0]")]);
            let q = ctx.id("Q");
            let name = ctx.cell(source).name;
            ctx.cell_timing
                .get_mut(&name)
                .unwrap()
                .clocking_info
                .get_mut(&q)
                .unwrap()[0]
                .budget
                .clock_mhz = source_rate;
            capture_budget(&mut ctx, capture, -15.0, 4.0, 200.0);
            ctx.env = crate::env::Env::from_vars([
                (
                    "AGRV2K_TIMING_PATHS".into(),
                    format!(r#"[{{"from":"source","to":"capture","multicycle":{cycles}}}]"#),
                ),
                ("AGRV2K_TIMING_MULTICYCLE".into(), "capture=4".into()),
            ]);
            let mut t = TimingAnalyser::new(TimingCfg::default());
            let result = t.setup(&ctx, false, true);
            if source_rate == 200.0 {
                result.unwrap();
            } else {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("one physical rate")
                );
            }
            // False paths do not require related physical clocks.
            ctx.env = crate::env::Env::from_vars([(
                "AGRV2K_TIMING_PATHS".into(),
                r#"[{"from":"source","to":"capture","false_path":true}]"#.into(),
            )]);
            assert!(analyse(&ctx).get_timing_result().clock_fmax.is_empty());
        }
    }
}
