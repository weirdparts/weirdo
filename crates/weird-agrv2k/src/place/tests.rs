use super::*;
use crate::ctx::CellIdx;
use crate::device::{Device, PortType};
use crate::id::Interner;
use crate::rng::DeterministicRng;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// `w` by `h` tiles: IO bels round the edge, `z` slices per interior tile.
fn grid_ctx(w: i32, h: i32, z: i32) -> Ctx {
    let mut ids = Interner::default();
    let mut dev = Device {
        lut_k: 4,
        ..Default::default()
    };
    let (slice, iob) = (ids.intern("SLICE"), ids.intern("GENERIC_IOB"));
    for x in 0..w {
        for y in 0..h {
            let edge = x == 0 || y == 0 || x == w - 1 || y == h - 1;
            let corner = (x == 0 || x == w - 1) && (y == 0 || y == h - 1);
            if corner {
                continue;
            }
            let (ty, nz) = if edge { (iob, 2) } else { (slice, z) };
            for k in 0..nz {
                let name = ids.intern(&format!("X{x}Y{y}Z{k}"));
                dev.add_bel(name, ty, Loc::new(x, y, k), false, false);
            }
        }
    }
    Ctx::new(ids, dev)
}

struct Netlist {
    luts: Vec<CellIdx>,
    chains: Vec<Vec<CellIdx>>,
}

/// A locally connected random netlist of `ty` cells with IO anchors, two
/// clocks, and chains of `chain_len` cells (`vertical`: one per row).
fn netlist(
    ctx: &mut Ctx,
    ty: &str,
    n: usize,
    n_io: usize,
    chains: usize,
    chain_len: i32,
    vertical: bool,
) -> Netlist {
    let mut r = DeterministicRng::default();
    r.seed(7);
    let ty = ctx.id(ty);
    let iob = ctx.id("GENERIC_IOB");
    let (i_pins, f, clk) = ([ids::I0, ids::I1, ids::I2, ids::I3], ids::F, ids::CLK);
    let (o, i) = (ctx.id("O"), ctx.id("I"));
    let mut luts = Vec::new();
    let mut outs = Vec::new();
    let mut clocks = Vec::new();
    // Clock and data inputs from IO cells.
    let mut inputs = Vec::new();
    for k in 0..n_io {
        let name = ctx.id(&format!("in{k}"));
        let c = ctx.create_cell(name, iob);
        ctx.add_port(c, o, PortType::Out);
        let net = ctx.create_net(name);
        ctx.connect_port(c, o, net);
        if k < 2 {
            clocks.push(net)
        } else {
            inputs.push(net)
        }
    }
    for k in 0..n {
        let name = ctx.id(&format!("lut{k}"));
        let c = ctx.create_cell(name, ty);
        for p in i_pins {
            ctx.add_port(c, p, PortType::In);
        }
        ctx.add_port(c, f, PortType::Out);
        ctx.add_port(c, clk, PortType::In);
        let net = ctx.create_net(name);
        ctx.connect_port(c, f, net);
        luts.push(c);
        outs.push(net);
    }
    for (k, &c) in luts.iter().enumerate() {
        for (pi, &p) in i_pins.iter().enumerate() {
            if pi > 0 && r.rng_n(4) == 0 {
                continue;
            }
            let src = if k < 8 || r.rng_n(10) == 0 {
                inputs[r.rng_n(inputs.len() as i32) as usize]
            } else {
                outs[k - 1 - r.rng_n(8.min(k as i32)) as usize]
            };
            ctx.connect_port(c, p, src);
        }
        ctx.connect_port(c, clk, clocks[k * 2 / n]);
    }
    for k in 0..n_io {
        let name = ctx.id(&format!("out{k}"));
        let c = ctx.create_cell(name, iob);
        ctx.add_port(c, i, PortType::In);
        ctx.connect_port(c, i, outs[n - 1 - k * 3]);
    }
    let mut chain_cells = Vec::new();
    for k in 0..chains {
        let root = luts[k * chain_len as usize];
        let members: Vec<CellIdx> = (0..chain_len as usize)
            .map(|j| luts[k * chain_len as usize + j])
            .collect();
        ctx.cell_mut(root).cluster = Some(root);
        for (j, &m) in members.iter().enumerate().skip(1) {
            let c = ctx.cell_mut(m);
            c.cluster = Some(root);
            if vertical {
                c.constr_y = j as i32;
            } else {
                c.constr_z = j as i32;
            }
        }
        ctx.cell_mut(root).constr_children = members[1..].to_vec();
        if !vertical {
            ctx.cell_mut(root).constr_abs_z = true;
            ctx.cell_mut(root).constr_z = 0;
            for &m in &members[1..] {
                ctx.cell_mut(m).constr_abs_z = true;
            }
        }
        chain_cells.push(members);
    }
    Netlist {
        luts,
        chains: chain_cells,
    }
}

/// Generic rules plus: all clocked cells in a tile share one clock net.
struct ClockArch {
    ctx: Ctx,
    checks: AtomicU64,
}

impl ClockArch {
    fn new(ctx: Ctx) -> Self {
        ClockArch {
            ctx,
            checks: AtomicU64::new(0),
        }
    }
}

impl RouteArch for ClockArch {
    fn ctx(&self) -> &Ctx {
        &self.ctx
    }
    fn ctx_mut(&mut self) -> &mut Ctx {
        &mut self.ctx
    }
}

impl PlaceArch for ClockArch {
    fn is_bel_location_valid(&self, bel: BelId, _explain: bool) -> bool {
        self.checks.fetch_add(1, Relaxed);
        let ctx = &self.ctx;
        let l = ctx.bel_location(bel);
        let mut clk = None;
        for &b in ctx.dev.bels_by_tile(l.x, l.y) {
            let Some(c) = ctx.bound_bel_cell(b) else {
                continue;
            };
            let Some(n) = ctx.port_net(c, ids::CLK) else {
                continue;
            };
            if clk.is_some_and(|k| k != n) {
                return false;
            }
            clk = Some(n);
        }
        true
    }
}

/// Criticality proportional to predicted arc delay.
#[derive(Default)]
struct DelayTiming {
    crit: HashMap<(CellIdx, Id), f32>,
    updates: usize,
}

impl PlaceTiming for DelayTiming {
    fn update<A: PlaceArch + ?Sized>(&mut self, arch: &A) {
        let ctx = arch.ctx();
        self.updates += 1;
        self.crit.clear();
        let mut max = 1e-9f32;
        for &n in ctx.nets.values() {
            for (_, &u) in ctx.net(n).users.iter() {
                let d = predict_arc_delay(arch, n, u);
                max = max.max(d);
                self.crit.insert((u.cell, u.port), d);
            }
        }
        for v in self.crit.values_mut() {
            *v /= max;
        }
    }
    fn criticality(&self, user: PortRef) -> f32 {
        self.crit
            .get(&(user.cell, user.port))
            .copied()
            .unwrap_or(0.0)
    }
}

fn hpwl(ctx: &Ctx) -> i64 {
    let mut total = 0;
    for &n in ctx.nets.values() {
        let net = ctx.net(n);
        let Some(d) = net.driver else { continue };
        let l = ctx.bel_location(ctx.cell(d.cell).bel);
        let (mut x0, mut x1, mut y0, mut y1) = (l.x, l.x, l.y, l.y);
        for (_, u) in net.users.iter() {
            let l = ctx.bel_location(ctx.cell(u.cell).bel);
            x0 = x0.min(l.x);
            x1 = x1.max(l.x);
            y0 = y0.min(l.y);
            y1 = y1.max(l.y);
        }
        total += ((x1 - x0) + (y1 - y0)) as i64;
    }
    total
}

fn check_placement<A: PlaceArch>(arch: &A, nl: &Netlist) {
    let ctx = arch.ctx();
    let mut scratch = Vec::new();
    for &c in ctx.cells.values() {
        let cell = ctx.cell(c);
        assert!(cell.bel.is_some(), "{} unplaced", ctx.cell_name(c));
        assert_eq!(ctx.bound_bel_cell(cell.bel), Some(c));
        assert!(arch.is_valid_bel_for_cell_type(cell.ty, cell.bel));
        assert!(ctx.test_region(c, cell.bel));
        assert_eq!(
            common::constraints_distance(arch, c, &mut scratch),
            0,
            "{}",
            ctx.cell_name(c)
        );
    }
    assert!(check_all_bels(arch).is_empty());
    for chain in &nl.chains {
        let root = ctx.bel_location(ctx.cell(chain[0]).bel);
        for &m in &chain[1..] {
            let (l, c) = (ctx.bel_location(ctx.cell(m).bel), ctx.cell(m));
            assert_eq!((l.x, l.y), (root.x + c.constr_x, root.y + c.constr_y));
        }
    }
}

fn placement(ctx: &Ctx) -> Vec<BelId> {
    ctx.cells.values().map(|&c| ctx.cell(c).bel).collect()
}

fn run(placer: &str, seed: u64, vertical: bool) -> (Ctx, Netlist, u64) {
    let mut ctx = grid_ctx(14, 14, 8);
    let nl = netlist(&mut ctx, "SLICE", 600, 24, 12, 4, vertical);
    ctx.rng.seed(seed);
    let p = ctx.id("placer");
    ctx.settings.insert(p, Property::string(placer));
    let mut arch = ClockArch::new(ctx);
    let mut tmg = DelayTiming::default();
    place(&mut arch, &mut tmg).unwrap();
    assert!(tmg.updates >= 2);
    check_placement(&arch, &nl);
    let checks = arch.checks.load(Relaxed);
    (arch.ctx, nl, checks)
}

#[test]
fn heap_places_legally_and_deterministically() {
    let (a, nl, checks) = run("heap", 1, false);
    let (b, _, _) = run("heap", 1, false);
    let (c, _, _) = run("heap", 2, false);
    assert_eq!(placement(&a), placement(&b));
    assert_ne!(placement(&a), placement(&c));
    let wl = hpwl(&a);
    eprintln!(
        "heap hpwl {wl}, {checks} validity checks, {} luts",
        nl.luts.len()
    );
    assert!(wl < 2500, "{wl}");
    assert!(a.cell(nl.luts[0]).attrs.contains_key(&ids::NEXTPNR_BEL));
}

#[test]
fn heap_places_vertical_chains() {
    let (a, _, _) = run("heap", 3, true);
    eprintln!("heap vertical hpwl {}", hpwl(&a));
}

#[test]
fn heap_without_timing_ignores_criticality() {
    struct CriticalTiming(std::cell::Cell<usize>);
    impl PlaceTiming for CriticalTiming {
        fn update<A: PlaceArch + ?Sized>(&mut self, _arch: &A) {}
        fn criticality(&self, user: PortRef) -> f32 {
            self.0.set(self.0.get() + 1);
            (user.cell.0 % 7) as f32 / 6.0
        }
    }

    let build = |timing_driven| {
        let mut ctx = grid_ctx(10, 10, 8);
        let nl = netlist(&mut ctx, "SLICE", 120, 12, 3, 4, false);
        let key = ctx.id("timing_driven");
        ctx.settings.insert(key, Property::int(timing_driven, 32));
        let key = ctx.id("placer");
        ctx.settings.insert(key, Property::string("heap"));
        (ClockArch::new(ctx), nl)
    };
    let (mut untimed, nl) = build(0);
    let mut timing = CriticalTiming(std::cell::Cell::new(0));
    place(&mut untimed, &mut timing).unwrap();
    check_placement(&untimed, &nl);
    assert_eq!(timing.0.get(), 0, "disabled placement queried criticality");

    let (mut zero_criticality, _) = build(0);
    place(&mut zero_criticality, &mut NoTiming).unwrap();
    assert_eq!(placement(&untimed.ctx), placement(&zero_criticality.ctx));

    let (mut timed, nl) = build(1);
    place(&mut timed, &mut timing).unwrap();
    check_placement(&timed, &nl);
    assert!(timing.0.get() > 0, "enabled placement ignored criticality");
}

#[test]
fn post_place_timing_detects_a_shorter_net_with_a_longer_critical_arc() {
    let mut ctx = grid_ctx(8, 8, 1);
    let ty = ctx.id("SLICE");
    let mut cells = Vec::new();
    for (name, x) in [("driver", 1), ("critical", 2), ("excepted", 6)] {
        let name = ctx.id(name);
        let cell = ctx.create_cell(name, ty);
        ctx.add_port(cell, ids::I0, PortType::In);
        ctx.add_port(cell, ids::F, PortType::Out);
        let bel = ctx.bel_by_name_str(&format!("X{x}Y3Z0"));
        ctx.bind_bel(bel, cell, Strength::Weak);
        cells.push(cell);
    }
    let name = ctx.id("data");
    let net = ctx.create_net(name);
    ctx.connect_port(cells[0], ids::F, net);
    ctx.connect_port(cells[1], ids::I0, net);
    ctx.connect_port(cells[2], ids::I0, net);
    struct CriticalOnly(CellIdx);
    impl PlaceTiming for CriticalOnly {
        fn update<A: PlaceArch + ?Sized>(&mut self, _arch: &A) {}
        fn criticality(&self, user: PortRef) -> f32 {
            if user.cell == self.0 { 1.0 } else { 0.0 }
        }
    }
    let timing = PlacementTimingCost::new(&ctx, &mut CriticalOnly(cells[1])).unwrap();
    let old_wirelength = hpwl(&ctx);
    let old_timing = timing.net_cost(&ctx, net);
    assert_eq!(old_timing, 100);
    let old = ctx.cell(cells[0]).bel;
    ctx.unbind_bel(old);
    let new = ctx.bel_by_name_str("X5Y3Z0");
    ctx.bind_bel(new, cells[0], Strength::Weak);
    assert!(hpwl(&ctx) < old_wirelength);
    assert_eq!(timing.net_cost(&ctx, net), 300);
}

#[test]
fn sa_places_legally_and_deterministically() {
    let (a, _, checks) = run("sa", 1, false);
    let (b, _, _) = run("sa", 1, false);
    assert_eq!(placement(&a), placement(&b));
    let wl = hpwl(&a);
    eprintln!("sa hpwl {wl}, {checks} validity checks");
    assert!(wl < 2500, "{wl}");
}

#[test]
fn sa_places_vertical_chains() {
    run("sa", 5, true);
}

#[test]
fn regions_are_respected() {
    for placer in ["heap", "sa"] {
        let mut ctx = grid_ctx(12, 12, 8);
        let nl = netlist(&mut ctx, "SLICE", 300, 16, 4, 4, false);
        let name = ctx.id("corner");
        let r = ctx.create_rectangular_region(name, 1, 1, 5, 5);
        for &c in &nl.luts[100..160] {
            if ctx.cell(c).cluster.is_none() {
                ctx.cell_mut(c).region = Some(r);
            }
        }
        let p = ctx.id("placer");
        ctx.settings.insert(p, Property::string(placer));
        place(&mut ctx, &mut NoTiming).unwrap();
        check_placement(&ctx, &nl);
    }
}

#[test]
fn rng_matches_nextpnr_sequence() {
    // nextpnr: DeterministicRNG with rngseed(1), first rng(100) draws.
    let mut r = DeterministicRng::default();
    r.seed(1);
    let v: Vec<i32> = (0..4).map(|_| r.rng_n(100)).collect();
    let mut s = DeterministicRng::default();
    s.seed(1);
    let mut expect = Vec::new();
    while expect.len() < 4 {
        let x = (s.rng64() & 127) as i32;
        if x < 100 {
            expect.push(x);
        }
    }
    assert_eq!(v, expect);
}

/// Place a synthetic design the size of the 8-lane build on the real AGRV2K
/// device graph with generic rules, to time the algorithms.
#[test]
#[ignore = "needs a device database; set AGRV2K_TEST_DEVDB"]
fn devdb_synthetic_timing() {
    let dir = std::env::var("AGRV2K_TEST_DEVDB").unwrap();
    let mut ids = Interner::default();
    let dev = crate::devdb::load(std::path::Path::new(&dir), &mut ids).unwrap();
    for placer in ["heap", "sa"] {
        let mut ctx = Ctx::new(ids.clone(), dev.clone());
        let nl = netlist(&mut ctx, "GENERIC_SLICE", 740, 16, 40, 9, false);
        ctx.rng.seed(1);
        let p = ctx.id("placer");
        ctx.settings.insert(p, Property::string(placer));
        let b = ctx.id("placerHeap/beta");
        ctx.settings.insert(b, Property::string("0.7"));
        let mut arch = ClockArch::new(ctx);
        let mut tmg = DelayTiming::default();
        let t = std::time::Instant::now();
        place(&mut arch, &mut tmg).unwrap();
        eprintln!(
            "{placer}: {:.2}s, hpwl {}, {} validity checks",
            t.elapsed().as_secs_f64(),
            hpwl(&arch.ctx),
            arch.checks.load(Relaxed)
        );
        check_placement(&arch, &nl);
    }
}
