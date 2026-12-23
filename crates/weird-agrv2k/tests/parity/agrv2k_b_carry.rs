//! Behaviour carried over from the reference engine's `test_uarch_carry_drc.py`: dedicated-carry
//! legalization, import identity checks, fixed-intent binding and terminal
//! export, on the tiered test database.

use crate::agrv2k_b_support as support;

use serde_json::{Value, json};
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::sync::OnceLock;
use support::*;
use weird_agrv2k::agrv2k::Arch;
use weird_agrv2k::json::{ImportOptions, WriteOptions, read_json, write_json};
use weird_agrv2k::place::AnalyserTiming;
use weird_agrv2k::pnr::{
    PnrOptions, assign_arch_info, print_utilisation, router2_cfg, setup_context, timing_cfg,
};
use weird_agrv2k::property::Property;
use weird_agrv2k::route::router2;

// ---------------------------------------------------------------- designs

// ---------------------------------------------------------------- runs

/// Like `support::pnr`, with the command line options given.
fn pnr_opts(design: &Value, env: weird_agrv2k::env::Env, stages: &Stages, opts: PnrOptions) -> Run {
    let devdb = devdb("tiered");
    let devdb_s = devdb.to_string_lossy().into_owned();
    let opts = PnrOptions {
        uarch_args: vec![("chipdb".into(), devdb_s.clone())],
        router: Some("router2".into()),
        top: Some("top".into()),
        ..opts
    };
    let mut slot: Option<Arch> = None;
    let result = (|| -> anyhow::Result<()> {
        let arch = slot.insert(Arch::new([("chipdb", devdb_s.as_str())], env)?);
        arch.init()?;
        setup_context(&mut arch.ctx, &opts)?;
        let key = arch.ctx.id("frontend/top");
        arch.ctx.settings.insert(key, Property::string("top"));
        read_json(
            &mut arch.ctx,
            &design.to_string(),
            &ImportOptions::default(),
        )?;
        arch.bind_imported_routing()?;
        arch.ctx.log.raw("\n");
        if stages.pack {
            arch.ua_pack()?;
            assign_arch_info(&mut arch.ctx);
            print_utilisation(arch);
        } else {
            assign_arch_info(&mut arch.ctx);
        }
        let tcfg = timing_cfg(&arch.ctx, &opts);
        if stages.place {
            let mut tmg = AnalyserTiming::new(tcfg.clone());
            weird_agrv2k::place::place(arch, &mut tmg)?;
            arch.ctx.arch_info_to_attributes();
        }
        if stages.route {
            arch.ua_pre_route()?;
            let mut cfg = router2_cfg(&arch.ctx, tcfg);
            cfg.max_iterations = Some(200);
            let mut rng = std::mem::take(&mut arch.ctx.rng);
            let r = router2(arch, &cfg, &mut rng);
            arch.ctx.rng = rng;
            r?;
            arch.ua_post_route()?;
            arch.ctx.arch_info_to_attributes();
        }
        Ok(())
    })();
    let mut lines = slot.as_ref().map(|a| a.ctx.log.lines()).unwrap_or_default();
    let mut ok = !lines.iter().any(|l| l.starts_with("ERROR:"));
    let mut written = None;
    match result {
        Ok(()) => {
            let text = write_json(&slot.as_ref().unwrap().ctx, &WriteOptions::default());
            written = Some(serde_json::from_str(&text).unwrap());
        }
        Err(e) => {
            ok = false;
            lines.push(format!("ERROR: {e:#}"));
        }
    }
    Run {
        log: lines.join("\n") + "\n",
        ok,
        arch: None,
        written,
    }
}

/// `_run`: pack only, `--no-route`, or a full route.
fn run(design: &Value, stages: Stages) -> Run {
    run_env(design, stages, &[])
}

fn run_env(design: &Value, stages: Stages, extra: &[(&str, &str)]) -> Run {
    pnr_opts(design, env(extra), &stages, PnrOptions::default())
}

/// `_run_document` with `--no-pack --no-place --no-route`.
fn import_only(document: &Value) -> Run {
    run(document, Stages::full().no_pack().no_place().no_route_())
}

/// `_run_document` with `--no-pack --no-place --router router2`.
fn import_and_route(document: &Value) -> Run {
    run(document, Stages::full().no_pack().no_place())
}

fn written(run: &Run) -> Value {
    run.written.clone().expect("no written netlist")
}

fn module_mut(document: &mut Value) -> &mut Value {
    &mut document["modules"]["top"]
}

/// `_net_for_bit`: the one net carrying `bit`.
fn net_for_bit<'a>(module: &'a mut Value, bit: &Value) -> &'a mut Value {
    let names: Vec<String> = module["netnames"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, n)| n["bits"].as_array().is_some_and(|b| b.contains(bit)))
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(names.len(), 1, "nets for bit {bit}: {names:?}");
    &mut module["netnames"][&names[0]]
}

fn routing_of(net: &mut Value) -> &mut Value {
    if net["attributes"].is_null() {
        net["attributes"] = json!({});
    }
    &mut net["attributes"]["ROUTING"]
}

fn bin(v: &Value) -> i64 {
    match v {
        Value::String(s) => i64::from_str_radix(s, 2).unwrap(),
        Value::Number(n) => n.as_i64().unwrap(),
        _ => panic!("not a number: {v}"),
    }
}

fn routed_short_chain() -> Value {
    let mut d = CarryJson::new();
    d.chain(4, "c", &[]);
    let r = run(&d.document(), Stages::full());
    r.assert_ok();
    written(&r)
}

fn slice_location(cell: &Value) -> (i64, i64, i64) {
    let bel = cell["attributes"]["NEXTPNR_BEL"].as_str().unwrap();
    let re = regex::Regex::new(r"^X(\d+)Y(\d+)_SLICE(\d+)$").unwrap();
    let m = re.captures(bel).unwrap_or_else(|| panic!("{bel}"));
    let g = |i: usize| m[i].parse().unwrap();
    (g(1), g(2), g(3))
}

fn ordered_locations(cells: &Value, names: &[String]) -> Vec<(i64, i64, i64)> {
    std::iter::once(&cells["$CARRY_SEED"])
        .chain(names.iter().map(|n| &cells[format!("{n}_CARRY")]))
        .map(slice_location)
        .collect()
}

fn carry_members_sorted(module: &Value) -> Vec<String> {
    let mut members: Vec<(i64, String)> = module["cells"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, c)| !c["attributes"]["AGRV2K_CARRY_POSITION"].is_null())
        .map(|(k, c)| (bin(&c["attributes"]["AGRV2K_CARRY_POSITION"]), k.clone()))
        .collect();
    members.sort();
    members.into_iter().map(|(_, k)| k).collect()
}

// ---------------------------------------------------------------- devdb tables

struct Pip {
    name: String,
    ty: String,
    src: String,
    dst: String,
    delay: String,
}

struct Tables {
    pips: Vec<Pip>,
    belpins: HashMap<(String, String), String>,
    wires: HashMap<String, (String, String, String)>,
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let dir = devdb("tiered");
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        let pips = read("dev_pips.csv")
            .lines()
            .skip(1)
            .filter(|l| !l.is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                Pip {
                    name: f[0].into(),
                    ty: f[1].into(),
                    src: f[2].into(),
                    dst: f[3].into(),
                    delay: f[4].into(),
                }
            })
            .collect();
        let belpins = read("dev_belpins.csv")
            .lines()
            .skip(1)
            .filter(|l| !l.is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                ((f[0].to_string(), f[1].to_string()), f[2].to_string())
            })
            .collect();
        let wires = read("dev_wires.csv")
            .lines()
            .skip(1)
            .filter(|l| !l.is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split(',').collect();
                (f[0].to_string(), (f[2].into(), f[3].into(), f[1].into()))
            })
            .collect();
        Tables {
            pips,
            belpins,
            wires,
        }
    })
}

fn belpin(bel: &str, pin: &str) -> &'static str {
    &tables().belpins[&(bel.to_string(), pin.to_string())]
}

fn pip_between(src: &str, dst: &str) -> &'static Pip {
    tables()
        .pips
        .iter()
        .find(|p| p.src == src && p.dst == dst)
        .unwrap_or_else(|| panic!("no pip {src} -> {dst}"))
}

fn omuxfb_from(src: &str) -> &'static Pip {
    tables()
        .pips
        .iter()
        .find(|p| p.src == src && p.ty == "OMUXFB")
        .unwrap()
}

// ---------------------------------------------------------------- database

/// From test_uarch_carry_drc.py::test_generated_database_has_one_exact_typed_carry_resource_profile
#[test]
fn database_has_one_exact_typed_carry_resource_profile() {
    let t = tables();
    let kinds = ["CARRY", "CARRY_QFB_A", "CARRY_SEAM", "SLICE_QFB"];
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut delays: BTreeMap<&str, HashSet<&str>> = BTreeMap::new();
    for p in &t.pips {
        if let Some(k) = kinds.iter().find(|k| **k == p.ty) {
            *counts.entry(k).or_default() += 1;
            delays.entry(k).or_default().insert(&p.delay);
        }
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            ("CARRY", 1980),
            ("CARRY_QFB_A", 32),
            ("CARRY_SEAM", 2),
            ("SLICE_QFB", 2112)
        ])
    );
    assert_eq!(delays["CARRY"], HashSet::from(["0.05"]));
    assert_eq!(delays["SLICE_QFB"], HashSet::from(["0.401"]));
    let names: HashSet<&str> = t.pips.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names.len(), t.pips.len());
    let qfb: HashSet<&str> = t
        .pips
        .iter()
        .filter(|p| p.ty == "SLICE_QFB")
        .map(|p| p.name.as_str())
        .collect();
    assert!(
        !t.pips
            .iter()
            .any(|p| p.ty == "ROUTE" && qfb.contains(p.name.as_str()))
    );
    let re = regex::Regex::new(r"_CARRY(?:IN|OUT)\d{2}$").unwrap();
    assert_eq!(t.wires.keys().filter(|w| re.is_match(w)).count(), 4224);
}

/// From test_uarch_carry_drc.py::test_carry_lookahead_collapse_remains_an_admissible_lower_bound
#[test]
fn carry_lookahead_collapse_is_an_admissible_lower_bound() {
    let t = tables();
    let node = |w: &str| t.wires[w].clone();
    let local: Vec<&Pip> = t.pips.iter().filter(|p| p.ty == "CARRY").collect();
    assert!(!local.is_empty());
    for p in &local {
        assert_eq!(node(&p.src), node(&p.dst));
        assert!(p.delay.parse::<f64>().unwrap() >= 0.0);
    }
    let mut index: HashMap<(String, String, String), usize> = HashMap::new();
    let mut id = |n: (String, String, String)| {
        let len = index.len();
        *index.entry(n).or_insert(len)
    };
    let mut graph: Vec<HashMap<usize, f64>> = Vec::new();
    for p in &t.pips {
        let (s, d) = (id(node(&p.src)), id(node(&p.dst)));
        if graph.len() <= s.max(d) {
            graph.resize(s.max(d) + 1, HashMap::new());
        }
        let delay: f64 = p.delay.parse().unwrap();
        let e = graph[s].entry(d).or_insert(delay);
        *e = e.min(delay);
    }
    let shortest = |s: usize, d: usize| -> f64 {
        #[derive(PartialEq)]
        struct Item(f64, usize);
        impl Eq for Item {}
        impl PartialOrd for Item {
            fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(o))
            }
        }
        impl Ord for Item {
            fn cmp(&self, o: &Self) -> std::cmp::Ordering {
                o.0.total_cmp(&self.0)
            }
        }
        let mut dist = vec![f64::INFINITY; graph.len()];
        dist[s] = 0.0;
        let mut q = BinaryHeap::from([Item(0.0, s)]);
        while let Some(Item(v, c)) = q.pop() {
            if v != dist[c] {
                continue;
            }
            if c == d {
                return v;
            }
            for (&f, &e) in &graph[c] {
                if v + e < dist[f] {
                    dist[f] = v + e;
                    q.push(Item(v + e, f));
                }
            }
        }
        f64::INFINITY
    };
    let seams: Vec<&Pip> = t.pips.iter().filter(|p| p.ty == "CARRY_SEAM").collect();
    let pairs: HashSet<(&str, &str)> = seams
        .iter()
        .map(|p| (p.src.as_str(), p.dst.as_str()))
        .collect();
    assert_eq!(
        pairs,
        HashSet::from([
            ("X20Y12_CARRYOUT15", "X20Y11_CARRYIN00"),
            ("X20Y11_CARRYOUT15", "X20Y10_CARRYIN00"),
        ])
    );
    for p in seams {
        let est = shortest(id(node(&p.src)), id(node(&p.dst)));
        assert!(0.0 <= est && est <= p.delay.parse::<f64>().unwrap());
    }
}

// ---------------------------------------------------------------- packing

fn linear_profile(length: usize, registered: bool, expected_cells: usize) {
    let mut d = CarryJson::new();
    d.chain_full(length, "c", &[], registered, None);
    let r = run(&d.document(), Stages::pack_only());
    r.assert_ok();
    r.assert_log(&format!(
        "carry placement: 1 chain(s), {expected_cells} cells"
    ));
    r.assert_log(&format!("({} registered)", registered as i32));
    let cells = r.module()["cells"].as_object().unwrap();
    assert!(cells.contains_key("$CARRY_SEED"));
    let profiles: HashSet<&str> = cells
        .values()
        .filter_map(|c| c["attributes"]["AGRV2K_CARRY_PROFILE"].as_str())
        .collect();
    let expected = if expected_cells <= 16 {
        "SHORT_LOCAL"
    } else if expected_cells <= 25 {
        "LEGACY_25"
    } else {
        "X20_DOWNWARD_33"
    };
    assert_eq!(profiles, HashSet::from([expected]));
}

/// From test_uarch_carry_drc.py::test_admitted_linear_profiles_pack_with_seed_and_terminal_modes
#[test]
fn admitted_linear_profiles_pack_with_seed_and_terminal_modes() {
    for (length, registered, cells) in [
        (4, false, 5),
        (4, true, 5),
        (9, false, 10),
        (24, false, 25),
        (25, false, 26),
        (32, false, 33),
    ] {
        linear_profile(length, registered, cells);
    }
}

/// From test_uarch_carry_drc.py::test_two_short_chains_are_independently_translatable_clusters
#[test]
fn two_short_chains_are_independent_clusters() {
    let mut d = CarryJson::new();
    d.chain(3, "long_name", &[]);
    d.chain(3, "a", &[]);
    let r = run(&d.document(), Stages::pack_only());
    r.assert_ok();
    r.assert_log("carry placement: 2 chain(s), 8 cells");
    assert_eq!(
        r.log
            .matches("independent relative cluster of 4 cells")
            .count(),
        2
    );
    let seeds: HashSet<&str> = r.module()["cells"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|k| k.starts_with("$CARRY_SEED_"))
        .map(String::as_str)
        .collect();
    assert_eq!(seeds, HashSet::from(["$CARRY_SEED_0", "$CARRY_SEED_1"]));
}

/// From test_uarch_carry_drc.py::test_terminal_export_counts_toward_profile_limit
#[test]
fn terminal_export_counts_toward_profile_limit() {
    for length in [7, 23, 31] {
        let mut d = CarryJson::new();
        let cells = d.chain(length, "c", &[]);
        let cout = d.port(cells.last().unwrap(), "COUT")[0].clone();
        d.external_user(&cout, "external_lut");
        let r = run(&d.document(), Stages::pack_only());
        r.assert_ok();
        r.assert_log(&format!(
            "carry placement: 1 chain(s), {} cells",
            length + 2
        ));
    }
}

/// From test_uarch_carry_drc.py::test_terminal_export_preserves_colliding_user_names
#[test]
fn terminal_export_preserves_colliding_user_names() {
    let mut d = CarryJson::new();
    let members = d.chain(4, "c", &[]);
    let carry = d.port(&members[3], "COUT")[0].clone();
    d.external_user(&carry, "c_fa_3_CARRY_EXPORT");
    for suffix in ["CIN", "COUT"] {
        d.external_user(&carry, &format!("observer_{suffix}"));
        let net = d
            .netnames
            .remove(&format!("observer_{suffix}_out"))
            .unwrap();
        d.netnames
            .insert(format!("c_fa_3_CARRY_EXPORT_1_{suffix}"), net);
    }
    let r = run(&d.document(), Stages::pack_only());
    r.assert_ok();
    let module = r.module();
    let cells = &module["cells"];
    let exporter = &cells["c_fa_3_CARRY_EXPORT_1"];
    assert!(!exporter.is_null());
    let lc = &cells["c_fa_3_CARRY_EXPORT_LC"];
    assert!(!lc.is_null());
    assert_eq!(lc["connections"]["I"][0], exporter["connections"]["F"][0]);
    for suffix in ["CIN", "COUT"] {
        let observer = &cells[format!("observer_{suffix}_LC")];
        let original = &module["netnames"][format!("c_fa_3_CARRY_EXPORT_1_{suffix}")]["bits"];
        assert_eq!(&observer["connections"]["F"], original);
        assert_ne!(&exporter["connections"][suffix], original);
    }
}

/// From test_uarch_carry_drc.py::test_terminal_export_footprint_refused_before_mutation
#[test]
fn terminal_export_footprint_refused_before_mutation() {
    for (length, first, message) in [
        (32, None, "one chain through 33 stages"),
        (4, Some("X15Y1_SLICE12"), "unavailable member"),
    ] {
        let mut d = CarryJson::new();
        let fixed: Vec<(usize, &str)> = first.map(|b| (0, b)).into_iter().collect();
        let cells = d.chain(length, "c", &fixed);
        let cout = d.port(cells.last().unwrap(), "COUT")[0].clone();
        d.external_user(&cout, "external_lut");
        let r = run(&d.document(), Stages::pack_only());
        r.assert_fails_with(message);
        assert!(!r.has("fused "));
    }
}

/// From test_uarch_carry_drc.py::test_malformed_or_unsupported_graphs_fail_in_packing
#[test]
fn malformed_or_unsupported_graphs_fail_in_packing() {
    for (mutation, message) in [
        ("cycle", "contains no chain head"),
        ("branch", "branches to multiple AG32_FA.CIN users"),
        ("merged", "through non-COUT port SUM"),
        ("external", "unsupported interior non-carry fanout"),
        ("overlength", "one chain through 33 stages"),
    ] {
        let mut d = CarryJson::new();
        let cells = d.chain(if mutation == "overlength" { 33 } else { 3 }, "c", &[]);
        match mutation {
            "cycle" => {
                let v = d.port(&cells[2], "COUT");
                d.conns(&cells[0])["CIN"] = v;
            }
            "branch" => {
                let v = d.port(&cells[0], "COUT");
                d.conns(&cells[2])["CIN"] = v;
            }
            "merged" => {
                let v = d.port(&cells[0], "SUM");
                d.conns(&cells[1])["CIN"] = v;
            }
            "external" => {
                let v = d.port(&cells[0], "COUT")[0].clone();
                d.external_user(&v, "external_lut");
            }
            _ => {}
        }
        let r = run(&d.document(), Stages::pack_only());
        r.assert_fails_with(message);
        assert!(!r.has("Routing"), "{mutation}");
        assert!(!r.has("fused "), "{mutation}");
    }
}

/// From test_uarch_carry_drc.py::test_movable_short_feedback_chain_retains_ordinary_vcc
#[test]
fn movable_short_feedback_chain_retains_ordinary_vcc() {
    for width in [8, 9, 15] {
        let mut d = CarryJson::new();
        d.feedback_registered_chain(width, "fb");
        let r = run(&d.document(), Stages::pack_only());
        r.assert_ok();
        let cells = r.module()["cells"].as_object().unwrap();
        assert!(cells.contains_key("$CARRY_VCC"), "width {width}");
        assert!(
            cells
                .values()
                .all(|c| c["attributes"]["AGRV2K_CARRY_D_DEFAULT_HIGH"].is_null())
        );
    }
}

/// From test_uarch_carry_drc.py::test_variable_addend_uses_B_instead_of_feedback_only_A
#[test]
fn variable_addend_uses_b_instead_of_feedback_only_a() {
    for width in [16, 24, 31, 32] {
        let mut d = CarryJson::new();
        let members = d.feedback_registered_chain(width, "fb");
        let clock = d.admitted_clock();
        for (index, name) in members.iter().enumerate() {
            let data = d.net(&format!("addend_{index}"));
            d.conns(name)["A"] = json!([data]);
            d.cells.insert(
                format!("addend_source_{index}"),
                json!({"hide_name": 0, "type": "GENERIC_SLICE",
                    "parameters": {"K": "100", "FF_USED": "1", "INIT": "1111111111111111"},
                    "attributes": {},
                    "port_directions": {"I": "input", "CLK": "input", "Q": "output", "F": "output"},
                    "connections": {"I": ["0","0","0","0"], "CLK": [clock], "Q": [data], "F": []}}),
            );
        }
        let r = run(&d.document(), Stages::pack_only());
        r.assert_ok();
        let module = r.module();
        let marked: Vec<&Value> = module["cells"]
            .as_object()
            .unwrap()
            .values()
            .filter(|c| !c["attributes"]["AGRV2K_CARRY_D_DEFAULT_HIGH"].is_null())
            .collect();
        assert_eq!(marked.len(), width);
        for cell in marked {
            let index = bin(&cell["attributes"]["AGRV2K_CARRY_POSITION"]) - 1;
            assert_eq!(cell["connections"]["I"][0], cell["connections"]["Q"][0]);
            assert_eq!(
                cell["connections"]["I"][1],
                module["netnames"][format!("addend_{index}")]["bits"][0]
            );
            assert_eq!(
                cell["attributes"]["AGRV2K_CARRY_A_Q_FEEDBACK"],
                "LOCAL_PRESENTATION_V1"
            );
            assert_eq!(bin(&cell["parameters"]["INIT"]), 0x96E8);
        }
    }
}

// ---------------------------------------------------------------- placement

/// From test_uarch_carry_drc.py::test_short_chain_uses_an_alternate_root_when_old_template_root_is_blocked
#[test]
fn short_chain_uses_alternate_root_when_template_root_is_blocked() {
    let mut d = CarryJson::new();
    d.fixed_slice("old_root_blocker", "X15Y1_SLICE0");
    let names = d.chain(4, "c", &[]);
    let r = run(&d.document(), Stages::no_route());
    r.assert_ok();
    let loc = ordered_locations(&r.module()["cells"], &names);
    assert_ne!(loc[0], (15, 1, 0));
    assert!(loc.iter().all(|l| (l.0, l.1) == (loc[0].0, loc[0].1)));
    let zs: Vec<i64> = loc.iter().map(|l| l.2).collect();
    assert_eq!(zs, (loc[0].2..loc[0].2 + 5).collect::<Vec<_>>());
}

/// From test_uarch_carry_drc.py::test_timing_enabled_and_disabled_runs_admit_the_same_fixed_short_footprint
#[test]
fn timing_on_and_off_admit_the_same_fixed_short_footprint() {
    for (first, x, y, z) in [("X1Y1_SLICE5", 1, 1, 5), ("X15Y1_SLICE5", 15, 1, 5)] {
        let expected: Vec<(i64, i64, i64)> = (z - 1..z + 4).map(|z| (x, y, z)).collect();
        for no_tmdriv in [false, true] {
            let mut d = CarryJson::new();
            let names = d.chain(4, "c", &[(0, first)]);
            let r = pnr_opts(
                &d.document(),
                env(&[]),
                &Stages::no_route(),
                PnrOptions {
                    no_tmdriv,
                    ..PnrOptions::default()
                },
            );
            r.assert_ok();
            assert_eq!(ordered_locations(&r.module()["cells"], &names), expected);
        }
    }
}

/// From test_uarch_carry_drc.py::test_consistent_partial_fixed_short_chain_normalizes_to_one_root
#[test]
fn consistent_partial_fixed_short_chain_normalizes_to_one_root() {
    let mut d = CarryJson::new();
    let names = d.chain(4, "c", &[(0, "X15Y1_SLICE5"), (2, "X15Y1_SLICE7")]);
    let r = run(&d.document(), Stages::no_route());
    r.assert_ok();
    assert_eq!(
        ordered_locations(&r.module()["cells"], &names),
        (4..9).map(|z| (15, 1, z)).collect::<Vec<_>>()
    );
}

/// From test_uarch_carry_drc.py::test_dff_only_or_matching_fa_dff_fixed_intent_binds_whole_chain
#[test]
fn dff_only_or_matching_fixed_intent_binds_whole_chain() {
    for also_fix_fa in [false, true] {
        let mut d = CarryJson::new();
        let fixed: &[(usize, &str)] = if also_fix_fa {
            &[(3, "X15Y1_SLICE8")]
        } else {
            &[]
        };
        let names = d.chain_full(4, "c", fixed, true, Some("X15Y1_SLICE8"));
        let r = run(&d.document(), Stages::no_route());
        r.assert_ok();
        assert_eq!(
            ordered_locations(&r.module()["cells"], &names),
            (4..9).map(|z| (15, 1, z)).collect::<Vec<_>>()
        );
    }
}

/// From test_uarch_carry_drc.py::test_conflicting_fa_and_capture_dff_fixed_intent_rejects_before_mutation
#[test]
fn conflicting_fa_and_capture_dff_fixed_intent_rejects() {
    let mut d = CarryJson::new();
    d.chain_full(4, "c", &[(3, "X15Y1_SLICE8")], true, Some("X15Y1_SLICE9"));
    let r = run(&d.document(), Stages::no_route());
    r.assert_fails_with("mutually inconsistent BEL constraints");
    assert!(!r.has("fused "));
}

/// From test_uarch_carry_drc.py::test_fixed_carry_footprint_rejects_future_foreign_bel_reservation
#[test]
fn fixed_carry_footprint_rejects_foreign_fixed_cell() {
    let mut d = CarryJson::new();
    d.fixed_slice("future_fixed", "X15Y1_SLICE6");
    d.chain(4, "c", &[(0, "X15Y1_SLICE5")]);
    let r = run(&d.document(), Stages::no_route());
    r.assert_fails_with("fixed carry footprint overlaps foreign fixed cell 'future_fixed'");
    assert!(!r.has("fused "));
}

/// From test_uarch_carry_drc.py::test_conflicting_or_out_of_range_short_fixed_intent_fails_before_mutation
#[test]
fn conflicting_or_out_of_range_short_fixed_intent_fails() {
    let cases: [(&[(usize, &str)], &str); 3] = [
        (
            &[(0, "X15Y1_SLICE5"), (2, "X15Y2_SLICE7")],
            "mutually inconsistent BEL constraints",
        ),
        (
            &[(0, "X15Y1_SLICE0")],
            "implies an unavailable cluster root",
        ),
        (&[(0, "X15Y1_SLICE15")], "contains an unavailable member"),
    ];
    for (fixed, message) in cases {
        let mut d = CarryJson::new();
        d.chain(4, "c", fixed);
        let r = run(&d.document(), Stages::no_route());
        r.assert_fails_with(message);
        assert!(!r.has("fused "));
    }
}

/// From test_uarch_carry_drc.py::test_unknown_fixed_short_bel_rejects_bounded
#[test]
fn unknown_fixed_short_bel_rejects() {
    let mut d = CarryJson::new();
    d.chain(4, "c", &[(0, "X7Y8_SLICE4")]);
    let r = run(&d.document(), Stages::no_route());
    r.assert_fails_with("requests invalid slice BEL 'X7Y8_SLICE4'");
    assert!(!r.has("fused "));
    assert!(!r.has("Placer1"));
    assert!(r.written.is_none());
}

/// From test_uarch_carry_drc.py::test_unqualified_long_chain_translation_without_direct_seam_fails_before_routing
#[test]
fn unqualified_long_chain_translation_without_seam_fails() {
    let mut d = CarryJson::new();
    d.chain(24, "c", &[(0, "X15Y5_SLICE1")]);
    let r = run(&d.document(), Stages::no_route());
    r.assert_fails_with("has no dedicated");
    assert!(!r.has("Routing"));
}

// ---------------------------------------------------------------- routing

/// From test_uarch_carry_drc.py::test_short_chain_router2_uses_only_exact_internal_carry_links
#[test]
fn short_chain_router2_uses_only_internal_carry_links() {
    let mut d = CarryJson::new();
    d.chain(4, "c", &[]);
    let r = run(&d.document(), Stages::full());
    r.assert_ok();
    r.assert_log(
        "post-route carry audit verified 1 chain(s), 4 internal link(s), 0 Q-feedback net(s) with routed closure",
    );
}

/// From test_uarch_carry_drc.py::test_equal_shape_alternate_roots_have_equal_compiled_local_carry_delay
#[test]
fn alternate_roots_have_equal_local_carry_delay() {
    let by_name: HashMap<&str, &Pip> = tables().pips.iter().map(|p| (p.name.as_str(), p)).collect();
    for first in ["X1Y1_SLICE5", "X15Y1_SLICE5"] {
        let mut d = CarryJson::new();
        d.chain(4, "c", &[(0, first)]);
        let r = run(&d.document(), Stages::full());
        r.assert_ok();
        let mut delays = Vec::new();
        for net in r.module()["netnames"].as_object().unwrap().values() {
            for pip in routing_pips(net) {
                if let Some(p) = by_name.get(pip.as_str())
                    && p.ty == "CARRY"
                {
                    delays.push(p.delay.parse::<f64>().unwrap());
                }
            }
        }
        assert_eq!(delays, vec![0.05; 4], "{first}");
    }
}

fn terminal_cout(route: bool, seed: &str) {
    let mut d = CarryJson::new();
    let cells = d.chain(4, "c", &[]);
    d.conns(&cells[0])["CIN"] = json!([seed]);
    let cout = d.port(&cells[3], "COUT")[0].clone();
    d.external_user(&cout, "terminal_carry_flag");
    let stages = if route {
        Stages::full()
    } else {
        Stages::no_route()
    };
    let r = run_env(&d.document(), stages, &[("AGRV2K_LOCAL_OUTPUT_REACH", "1")]);
    r.assert_ok();
    r.assert_log("carry placement: 1 chain(s), 6 cells");
    assert!(!r.has("unsupported interior non-carry fanout"));
    let packed = r.module()["cells"].as_object().unwrap();
    let tail = &packed["c_fa_3_CARRY"];
    let exporter = &packed["c_fa_3_CARRY_EXPORT"];
    let consumer = &packed["terminal_carry_flag_LC"];
    assert_eq!(tail["connections"]["COUT"], exporter["connections"]["CIN"]);
    let perm = consumer["attributes"]["AGRV2K_LUT_PIN_PERM"].as_str();
    if let Some(perm) = perm {
        assert!(route);
        let mut chars: Vec<char> = perm.chars().collect();
        chars.sort();
        assert_eq!(chars, vec!['0', '1', '2', '3']);
    }
    let physical = perm.map_or(0, |p| p[..1].parse::<usize>().unwrap());
    assert_eq!(
        exporter["connections"]["F"][0],
        consumer["connections"]["I"][physical]
    );
    let unused = exporter["connections"]["COUT"].as_array().unwrap();
    assert_eq!(unused.len(), 1);
    assert_ne!(
        &exporter["connections"]["COUT"],
        &exporter["connections"]["F"]
    );
    for cell in packed.values() {
        for (port, dir) in cell["port_directions"].as_object().unwrap() {
            if dir == "input"
                && let Some(bits) = cell["connections"][port].as_array()
            {
                assert!(!bits.contains(&unused[0]));
            }
        }
    }
    assert_eq!(bin(&exporter["parameters"]["INIT"]), 0xf000);
    if route {
        r.assert_log("post-route carry audit verified 1 chain(s), 5 internal link(s)");
        weird_agrv2k::logic::carry_validate::validate_routed_carry(
            r.module(),
            &HashSet::new(),
            9,
            &weird_agrv2k::Options::new(),
        )
        .unwrap();
    }
}

/// From test_uarch_carry_drc.py::test_terminal_cout_may_feed_ordinary_logic (placed only)
#[test]
fn terminal_cout_may_feed_ordinary_logic_placed() {
    terminal_cout(false, "0");
    terminal_cout(false, "1");
}

/// From test_uarch_carry_drc.py::test_terminal_cout_may_feed_ordinary_logic (routed)
#[test]
fn terminal_cout_may_feed_ordinary_logic_routed() {
    terminal_cout(true, "0");
    terminal_cout(true, "1");
}

// ---------------------------------------------------------------- import

/// From test_uarch_carry_drc.py::test_import_accepts_only_the_exact_registered_q_feedback_resource
#[test]
fn import_accepts_the_exact_registered_q_feedback_resource() {
    let mut d = CarryJson::new();
    d.feedback_registered_chain(4, "fb");
    let r = run(&d.document(), Stages::no_route());
    r.assert_ok();
    let mut document = written(&r);
    let module = module_mut(&mut document);
    let cells: Vec<Value> = module["cells"]
        .as_object()
        .unwrap()
        .values()
        .cloned()
        .collect();
    let mut routed = 0;
    for cell in cells {
        let c = &cell["connections"];
        let (Some(cin), Some(q)) = (c["CIN"].as_array(), c["Q"].as_array()) else {
            continue;
        };
        if cin.is_empty() || q.is_empty() || c["I"][1] != q[0] {
            continue;
        }
        let bel = cell["attributes"]["NEXTPNR_BEL"].as_str().unwrap();
        let (q_wire, b_wire) = (belpin(bel, "Q"), belpin(bel, "I[1]"));
        let bridge = omuxfb_from(q_wire);
        let qfb = pip_between(&bridge.dst, b_wire);
        assert_eq!(qfb.ty, "SLICE_QFB");
        let net = net_for_bit(module, &q[0]);
        *routing_of(net) = json!(format!(
            "{q_wire};;1;{};{};1;{b_wire};{};1",
            bridge.dst, bridge.name, qfb.name
        ));
        routed += 1;
    }
    assert_eq!(routed, 4);
    let r = import_only(&document);
    r.assert_ok();
    assert!(!r.has("typed resource notification rejects"));
}

/// `_ordinary_slice_qfb_document`.
fn ordinary_slice_qfb_document(bel: &str, axis: char) -> (Value, &'static Pip, &'static Pip) {
    let q_wire = belpin(bel, "Q");
    let b_wire = belpin(bel, if axis == 'A' { "I[0]" } else { "I[1]" });
    let bridge = omuxfb_from(q_wire);
    let qfb = pip_between(&bridge.dst, b_wire);
    assert_eq!(
        qfb.ty,
        if axis == 'A' {
            "CARRY_QFB_A"
        } else {
            "SLICE_QFB"
        }
    );
    let inputs = if axis == 'A' {
        json!([10, 11, 12, 13])
    } else {
        json!([11, 10, 12, 13])
    };
    let module = json!({
        "attributes": {}, "ports": {},
        "cells": {
            "typed_mcu_bus_clock": {"hide_name": 0, "type": "MCU_BUS_CLOCK", "parameters": {},
                "attributes": {"NEXTPNR_BEL": "X10Y5_MCU_BUS_CLOCK"},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [14]}},
            "ordinary_registered_feedback": {"hide_name": 0, "type": "GENERIC_SLICE",
                "parameters": {"K": "00000000000000000000000000000100",
                    "FF_USED": "00000000000000000000000000000001", "INIT": "1001011011101000"},
                "attributes": {"NEXTPNR_BEL": bel},
                "port_directions": {"I": "input", "CLK": "input", "Q": "output", "F": "output"},
                "connections": {"I": inputs, "CLK": [14], "Q": [10], "F": []}},
        },
        "netnames": {
            "feedback": {"hide_name": 0, "bits": [10], "attributes": {"ROUTING": format!(
                "{q_wire};;1;{};{};1;{b_wire};{};1", bridge.dst, bridge.name, qfb.name)}},
            "clk": {"hide_name": 0, "bits": [14], "attributes": {}},
        },
    });
    (json!({"modules": {"top": module}}), bridge, qfb)
}

/// From test_uarch_carry_drc.py::test_import_accepts_semantically_owned_ordinary_slice_q_feedback
#[test]
fn import_accepts_owned_ordinary_slice_q_feedback() {
    let (document, _, _) = ordinary_slice_qfb_document("X2Y2_SLICE3", 'B');
    let r = import_only(&document);
    r.assert_ok();
    assert!(!r.has("typed resource notification rejects"));
}

/// From test_uarch_carry_drc.py::test_import_rejects_partial_ordinary_slice_q_feedback_path
#[test]
fn import_rejects_partial_ordinary_slice_q_feedback_path() {
    let (mut document, _, _) = ordinary_slice_qfb_document("X2Y2_SLICE3", 'B');
    let routing = &mut document["modules"]["top"]["netnames"]["feedback"]["attributes"]["ROUTING"];
    let parts: Vec<String> = routing
        .as_str()
        .unwrap()
        .split(';')
        .map(String::from)
        .collect();
    *routing = json!([&parts[..3], &parts[6..9]].concat().join(";"));
    import_and_route(&document).assert_fails_with("slice Q-feedback closure is partial");
}

/// From test_uarch_carry_drc.py::test_import_rejects_slice_q_feedback_without_a_physical_ff_owner
#[test]
fn import_rejects_slice_q_feedback_without_ff_owner() {
    let (mut document, bridge, qfb) = ordinary_slice_qfb_document("X2Y2_SLICE3", 'B');
    document["modules"]["top"]["cells"]["ordinary_registered_feedback"]["parameters"]["FF_USED"] =
        json!("0".repeat(32));
    let r = import_and_route(&document);
    assert!(!r.ok);
    assert!(
        [bridge, qfb].iter().any(|p| r.has(&format!(
            "typed resource notification rejects PIP {}",
            p.name
        ))),
        "{}",
        r.tail()
    );
}

/// From test_uarch_carry_drc.py::test_import_rejects_local_input_prefix_translated_inside_corridor
#[test]
fn import_rejects_local_input_prefix_translated_inside_corridor() {
    for axis in ['A', 'B'] {
        let (mut document, _, _) = ordinary_slice_qfb_document("X20Y11_SLICE1", axis);
        let cell = &mut document["modules"]["top"]["cells"]["ordinary_registered_feedback"];
        cell["port_directions"]["CIN"] = json!("input");
        cell["port_directions"]["COUT"] = json!("output");
        cell["connections"]["CIN"] = json!([15]);
        cell["connections"]["COUT"] = json!([16]);
        let attrs = &mut cell["attributes"];
        for (k, v) in [
            ("AGRV2K_CARRY_SCHEMA", json!(1)),
            ("AGRV2K_CARRY_PROFILE", json!("LEGACY_25")),
            ("AGRV2K_CARRY_CHAIN", json!(0)),
            ("AGRV2K_CARRY_POSITION", json!(1)),
            ("AGRV2K_CARRY_LENGTH", json!(17)),
            ("AGRV2K_CARRY_ROLE", json!("FIRST")),
            ("AGRV2K_REGISTER_INPUT_MODE", json!("CARRY_SUM_TO_FF")),
            (
                "AGRV2K_CARRY_D_DEFAULT_HIGH",
                json!("IMUX_UNSELECTED_HIGH_V1"),
            ),
        ] {
            attrs[k] = v;
        }
        if axis == 'A' {
            attrs["AGRV2K_CARRY_A_Q_FEEDBACK"] = json!("LOCAL_PRESENTATION_V1");
        }
        import_only(&document).assert_fails_with("typed resource notification rejects PIP");
    }
}

/// From test_uarch_carry_drc.py::test_complete_routed_import_survives_no_pack_preroute_and_postroute
#[test]
fn complete_routed_import_survives_reimport_and_route() {
    let r = import_and_route(&routed_short_chain());
    r.assert_ok();
    r.assert_log("pre-route carry audit verified 1 chain(s), 4 internal link(s)");
    r.assert_log(
        "post-route carry audit verified 1 chain(s), 4 internal link(s), 0 Q-feedback net(s) with routed closure",
    );
}

/// From test_uarch_carry_drc.py::test_no_pack_import_rejects_tampered_persistent_carry_identity
#[test]
fn no_pack_import_rejects_tampered_carry_identity() {
    let base = routed_short_chain();
    for (mutation, message) in [
        ("missing", "unbound or unauthenticated member"),
        ("duplicate_position", "duplicate chain position"),
        ("wrong_role", "unbound or unauthenticated member"),
        ("wrong_profile", "unbound or unauthenticated member"),
    ] {
        let mut document = base.clone();
        let module = module_mut(&mut document);
        for net in module["netnames"].as_object_mut().unwrap().values_mut() {
            if let Some(a) = net["attributes"].as_object_mut() {
                a.remove("ROUTING");
            }
        }
        let members = carry_members_sorted(module);
        assert_eq!(members.len(), 5);
        let one = module["cells"][&members[1]]["attributes"].clone();
        let attrs = &mut module["cells"][&members[2]]["attributes"];
        match mutation {
            "missing" => {
                attrs.as_object_mut().unwrap().remove("AGRV2K_CARRY_SCHEMA");
            }
            "duplicate_position" => {
                attrs["AGRV2K_CARRY_POSITION"] = one["AGRV2K_CARRY_POSITION"].clone();
                attrs["AGRV2K_CARRY_ROLE"] = one["AGRV2K_CARRY_ROLE"].clone();
            }
            "wrong_role" => attrs["AGRV2K_CARRY_ROLE"] = json!("SEED"),
            _ => attrs["AGRV2K_CARRY_PROFILE"] = json!("FOREIGN"),
        }
        import_and_route(&document).assert_fails_with(message);
    }
}

/// From test_uarch_carry_drc.py::test_no_pack_import_rejects_carry_metadata_on_an_ordinary_cell
#[test]
fn no_pack_import_rejects_carry_metadata_on_ordinary_cell() {
    let mut document = routed_short_chain();
    let cells = module_mut(&mut document)["cells"].as_object_mut().unwrap();
    let carry = cells
        .values()
        .find(|c| !c["attributes"]["AGRV2K_CARRY_SCHEMA"].is_null())
        .unwrap()["attributes"]
        .clone();
    let ordinary = cells
        .values_mut()
        .find(|c| {
            c["connections"]["CIN"].is_null()
                && c["connections"]["COUT"].is_null()
                && c["type"] == "GENERIC_SLICE"
        })
        .unwrap();
    for key in [
        "AGRV2K_CARRY_SCHEMA",
        "AGRV2K_CARRY_PROFILE",
        "AGRV2K_CARRY_CHAIN",
        "AGRV2K_CARRY_POSITION",
        "AGRV2K_CARRY_LENGTH",
        "AGRV2K_CARRY_ROLE",
    ] {
        ordinary["attributes"][key] = carry[key].clone();
    }
    import_and_route(&document)
        .assert_fails_with("carry closure rejects metadata on non-carry cell");
}

/// From test_uarch_carry_drc.py::test_no_pack_import_rejects_wrong_retained_profile_with_legal_seam_pips
#[test]
fn no_pack_import_rejects_translated_retained_profile() {
    let mut d = CarryJson::new();
    d.chain(24, "c", &[(0, "X20Y12_SLICE1")]);
    let r = run(&d.document(), Stages::no_route());
    r.assert_ok();
    let mut document = written(&r);
    let module = module_mut(&mut document);
    let ordered = carry_members_sorted(module);
    assert_eq!(ordered.len(), 25);
    for name in &ordered {
        assert_eq!(
            module["cells"][name]["attributes"]["AGRV2K_CARRY_PROFILE"],
            "LEGACY_25"
        );
    }
    for (position, name) in ordered.iter().enumerate() {
        let (y, z) = if position < 16 {
            (11, position)
        } else {
            (10, position - 16)
        };
        module["cells"][name]["attributes"]["NEXTPNR_BEL"] = json!(format!("X20Y{y}_SLICE{z}"));
    }
    module["cells"]["$CARRY_VCC"]["attributes"]["NEXTPNR_BEL"] = json!("X1Y1_SLICE15");
    for pair in ordered.windows(2) {
        let bel = |n: &str| {
            module["cells"][n]["attributes"]["NEXTPNR_BEL"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let source = belpin(&bel(&pair[0]), "COUT");
        let destination = belpin(&bel(&pair[1]), "CIN");
        let pip = pip_between(source, destination);
        assert!(pip.ty == "CARRY" || pip.ty == "CARRY_SEAM");
        let bit = module["cells"][&pair[0]]["connections"]["COUT"][0].clone();
        let net = net_for_bit(module, &bit);
        *routing_of(net) = json!(format!("{destination};{};1;{source};;1", pip.name));
    }
    import_and_route(&document)
        .assert_fails_with("retained carry closure rejects profile geometry");
}

fn pip_types() -> HashMap<&'static str, &'static str> {
    tables()
        .pips
        .iter()
        .map(|p| (p.name.as_str(), p.ty.as_str()))
        .collect()
}

/// From test_uarch_carry_drc.py::test_imported_internal_carry_net_rejects_extra_or_wrong_same_net_resource
#[test]
fn imported_internal_carry_net_rejects_extra_same_net_resource() {
    let base = routed_short_chain();
    for ty in ["ROUTE", "CARRY_SEAM", "SLICE_QFB"] {
        let mut document = base.clone();
        let module = module_mut(&mut document);
        let seed_bit = module["cells"]["$CARRY_SEED"]["connections"]["COUT"][0].clone();
        let net = net_for_bit(module, &seed_bit);
        let routing = routing_of(net);
        let text = routing.as_str().unwrap().to_string();
        let used: HashSet<&str> = text.split(';').collect();
        let row = tables()
            .pips
            .iter()
            .find(|p| p.ty == ty && !used.contains(p.name.as_str()))
            .unwrap();
        *routing = json!(format!("{text};{};{};1", row.dst, row.name));
        let r = import_only(&document);
        assert!(!r.ok, "{ty}");
        r.assert_log(&format!(
            "typed resource notification rejects PIP {}",
            row.name
        ));
    }
}

/// From test_uarch_carry_drc.py::test_imported_unrelated_net_cannot_claim_any_protected_native_resource
#[test]
fn imported_unrelated_net_cannot_claim_protected_carry_resource() {
    let base = routed_short_chain();
    for ty in ["CARRY", "CARRY_SEAM", "SLICE_QFB"] {
        let mut document = base.clone();
        let module = module_mut(&mut document);
        let all: HashSet<String> = module["netnames"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|n| n["attributes"]["ROUTING"].as_str())
            .flat_map(|s| s.split(';').map(String::from))
            .collect();
        let row = tables()
            .pips
            .iter()
            .find(|p| p.ty == ty && !all.contains(&p.name))
            .unwrap();
        let routing = routing_of(&mut module["netnames"]["$CARRY_VCC_NET"]);
        let text = routing.as_str().unwrap_or("").to_string();
        *routing = json!(format!("{text};{};{};1", row.dst, row.name));
        let r = import_only(&document);
        assert!(!r.ok, "{ty}");
        r.assert_log(&format!(
            "typed resource notification rejects PIP {}",
            row.name
        ));
    }
}

/// From test_uarch_carry_drc.py::test_partial_imported_internal_link_rejects_before_router2
#[test]
fn partial_imported_internal_link_rejects_before_router2() {
    let mut document = routed_short_chain();
    let module = module_mut(&mut document);
    let seed_bit = module["cells"]["$CARRY_SEED"]["connections"]["COUT"][0].clone();
    let net = net_for_bit(module, &seed_bit);
    let routing = routing_of(net);
    let parts: Vec<String> = routing
        .as_str()
        .unwrap()
        .split(';')
        .map(String::from)
        .collect();
    let types = pip_types();
    let mut retained = Vec::new();
    let mut removed = 0;
    for chunk in parts.chunks(3) {
        if types.get(chunk[1].as_str()) == Some(&"CARRY") {
            removed += 1;
        } else {
            retained.extend_from_slice(chunk);
        }
    }
    assert_eq!(removed, 1);
    *routing = json!(retained.join(";"));
    let r = import_and_route(&document);
    r.assert_fails_with("pre-route carry closure lacks its exact routed PIP");
    assert!(!r.has("Routing complete"));
}

/// From test_uarch_carry_drc.py::test_no_pack_import_rejects_ordinary_cout_consumer
#[test]
fn no_pack_import_rejects_ordinary_cout_consumer() {
    let mut d = CarryJson::new();
    let members = d.chain(4, "c", &[]);
    let cout = d.port(&members[3], "COUT")[0].clone();
    d.external_user(&cout, "external_lut");
    let r = run_env(
        &d.document(),
        Stages::no_route(),
        &[("AGRV2K_LOCAL_OUTPUT_REACH", "1")],
    );
    r.assert_ok();
    let mut document = written(&r);
    let exporter = &mut module_mut(&mut document)["cells"]["c_fa_3_CARRY_EXPORT"]["connections"];
    exporter["COUT"] = exporter["F"].clone();
    exporter["F"] = json!([]);
    import_and_route(&document).assert_fails_with("carry closure rejects ordinary COUT consumer");
}

fn feedback_prefix(axis: char, width: usize) {
    let env_vars = [
        ("AGRV2K_CARRY_WIDE_CORRIDOR", "0"),
        ("AGRV2K_MIN_INPUT_INDEG", "5"),
        ("AGRV2K_CARRY_GRAPH_PREFLIGHT", "1"),
    ];
    let mut d = CarryJson::new();
    let cells = d.feedback_registered_chain(width, "fb");
    if axis == 'A' {
        for name in &cells {
            let c = d.conns(name);
            let a = c["A"].clone();
            c["A"] = c["B"].clone();
            c["B"] = a;
        }
    }
    let r = pnr_opts(
        &d.document(),
        env(&env_vars),
        &Stages::full(),
        PnrOptions {
            freq_mhz: Some(10.0),
            placer: Some("heap".into()),
            ..PnrOptions::default()
        },
    );
    r.assert_ok();
    let mut document = written(&r);
    let module = module_mut(&mut document);
    let marked: Vec<String> = module["cells"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, c)| !c["attributes"]["AGRV2K_CARRY_D_DEFAULT_HIGH"].is_null())
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(marked.len(), width);
    let mut a_feedback = 0;
    for name in &marked {
        let attrs = &module["cells"][name]["attributes"];
        assert_eq!(
            attrs["AGRV2K_CARRY_D_DEFAULT_HIGH"],
            "IMUX_UNSELECTED_HIGH_V1"
        );
        a_feedback += !attrs["AGRV2K_CARRY_A_Q_FEEDBACK"].is_null() as usize;
    }
    assert_eq!(a_feedback, if axis == 'A' { width } else { 0 });
    assert!(module["cells"]["$CARRY_VCC"].is_null());
    weird_agrv2k::logic::carry_validate::validate_routed_carry(
        module,
        &HashSet::new(),
        9,
        &weird_agrv2k::Options::new(),
    )
    .unwrap();
    import_only(&document).assert_ok();
    let first = marked[0].clone();
    let conns = &mut module_mut(&mut document)["cells"][&first]["connections"];
    let original_d = conns["I"][3].clone();
    conns["I"][3] = conns["Q"][0].clone();
    import_only(&document).assert_fails_with("typed resource notification rejects PIP");
    let cell = &mut module_mut(&mut document)["cells"][&first];
    cell["connections"]["I"][3] = original_d;
    cell["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("AGRV2K_CARRY_D_DEFAULT_HIGH");
    let forged = import_only(&document);
    assert!(!forged.ok);
    assert!(
        forged.has("local-input")
            || forged.has("sum selector")
            || forged.has("typed resource notification rejects PIP"),
        "{}",
        forged.tail()
    );
}

/// From test_uarch_carry_drc.py::test_registered_feedback_prefix_uses_owned_local_inputs (A, 9)
#[test]
fn registered_feedback_prefix_uses_owned_local_inputs_a9() {
    feedback_prefix('A', 9);
}

/// From test_uarch_carry_drc.py::test_registered_feedback_prefix_uses_owned_local_inputs (B, 9)
#[test]
fn registered_feedback_prefix_uses_owned_local_inputs_b9() {
    feedback_prefix('B', 9);
}

/// From test_uarch_carry_drc.py::test_registered_feedback_prefix_uses_owned_local_inputs (A, 25)
#[test]
fn registered_feedback_prefix_uses_owned_local_inputs_a25() {
    feedback_prefix('A', 25);
}

/// From test_uarch_carry_drc.py::test_registered_feedback_prefix_uses_owned_local_inputs (B, 32)
#[test]
fn registered_feedback_prefix_uses_owned_local_inputs_b32() {
    feedback_prefix('B', 32);
}
