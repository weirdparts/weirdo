//! Shared helpers for the `parity_agrv2k_b*` tests: emitted test device
//! databases (`devdb_fixtures.py`) and an in-process stand-in for the
//! `nextpnr --uarch agrv2k` runs the Python tests make, including the
//! `--no-pack`, `--no-place` and `--no-route` stage switches.

#![allow(dead_code)]

use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use weird_agrv2k::agrv2k::Arch;
use weird_agrv2k::env::Env;
use weird_agrv2k::json::{ImportOptions, WriteOptions, read_json, write_json};
use weird_agrv2k::place::AnalyserTiming;
use weird_agrv2k::pnr::{
    PnrOptions, assign_arch_info, print_utilisation, router2_cfg, setup_context, timing_cfg,
};
use weird_agrv2k::property::Property;
use weird_agrv2k::route::router2;

const STRICT_ENV: [&str; 6] = [
    "AGRV2K_CONDUCTION_GATE=1",
    "AGRV2K_HW_CARRY=1",
    "AGRV2K_LEDPADS=1",
    "AGRV2K_STRICT_GATE=1",
    "AGRV2K_XBAR_CONDUCT=1",
    "AGRV2K_CLEAN_SEL_GATE=1",
];

const RUNTIME_ASSETS: [&str; 21] = [
    "carry_qualified_sites.csv",
    "congestion_marginal_edges.csv",
    "clock_reach_silicon_negative.csv",
    "master_conduction.csv",
    "mcu_ahb32_corridors.csv",
    "mcu_ahb32_pip_cfg.csv",
    "mcu_ahb32_addr_corridors.csv",
    "mcu_logic_consumer_footprints.csv",
    "mcu_endpoint_capabilities.csv",
    "mcu_endpoint_capability_manifest.json",
    "mcu_hwdata_lanes.csv",
    "mcu_slave_ahb_request_control_independent_paths.csv",
    "mcu_slave_ahb_request_payload_paths.csv",
    "mcu_slave_ahb_haddr2_dynamic_paths.csv",
    "mcu_slave_ahb_haddr29_sram_base_paths.csv",
    "mcu_region_witness.csv",
    "soft_ripple_region_witness.csv",
    "pad_oe_L48_left_corridors.csv",
    "pad_input_L48_left_corridors.csv",
    "bram_tmux9_source_paths.csv",
    "bram_site_read_paths.csv",
];

/// The crate's data directory.
pub fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data")
}

pub fn chipdb() -> PathBuf {
    data().join("chipdb")
}

fn profile_env(profile: &str) -> &'static [&'static str] {
    match profile {
        "strict" => &[],
        "strict_control" => &["AGRV2K_SHARED_CONTROL_GRAPH=1"],
        "tiered" => &["AGRV2K_ROUTING_ADMISSION=tiered"],
        "strict_pcf" => &[
            "AGRV2K_PHYSICAL_IO=1",
            "AGRV2K_PADFEED_TOP=1",
            "AGRV2K_HARDEN_PADFEED=1",
            "AGRV2K_LEFT_PAD_OUT=1",
        ],
        "native_enable" => &["AGRV2K_NATIVE_ENABLE=1"],
        _ => panic!("unknown test database profile {profile}"),
    }
}

static EMIT: Mutex<()> = Mutex::new(());

/// The test database for `profile`, emitted once per target directory and
/// shared by every test binary (a directory lock serialises the emitters).
pub fn devdb(profile: &str) -> PathBuf {
    devdb_with(profile, profile_env(profile))
}

/// A test database named `profile` emitted with the strict settings plus
/// `settings` (`KEY=VALUE`).
pub fn devdb_with(profile: &str, settings: &[&str]) -> PathBuf {
    let _guard = EMIT.lock().unwrap_or_else(|e| e.into_inner());
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity-agrv2k_b-devdb");
    let out = root.join(profile);
    let done = out.join(".parity_done");
    if done.is_file() {
        return out;
    }
    std::fs::create_dir_all(&root).unwrap();
    let lock = root.join(format!("{profile}.lock"));
    let deadline = Instant::now() + Duration::from_secs(1800);
    while std::fs::create_dir(&lock).is_err() {
        if done.is_file() {
            return out;
        }
        assert!(Instant::now() < deadline, "timed out on {}", lock.display());
        std::thread::sleep(Duration::from_millis(200));
    }
    let result = std::panic::catch_unwind(|| {
        if done.is_file() {
            return;
        }
        let staging = root.join(format!("{profile}.staging"));
        let _ = std::fs::remove_dir_all(&staging);
        let mut opts = weird_agrv2k::Options::new();
        opts.set("AGRV2K_DATA", chipdb().to_string_lossy().into_owned());
        for kv in STRICT_ENV.iter().chain(settings) {
            let (k, v) = kv.split_once('=').unwrap();
            opts.set(k, v);
        }
        weird_agrv2k::emit::emit(opts, &data(), &staging)
            .unwrap_or_else(|e| panic!("emitting {profile}: {e:#}"));
        for asset in RUNTIME_ASSETS {
            let src = chipdb().join(asset);
            if src.is_file() {
                std::fs::copy(&src, staging.join(asset)).unwrap();
            }
        }
        let _ = std::fs::remove_dir_all(&out);
        std::fs::rename(&staging, &out).unwrap();
        std::fs::write(&done, "").unwrap();
    });
    let _ = std::fs::remove_dir(&lock);
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
    out
}

static VARIANTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A device database whose files are links into `base`, with `replace`
/// written in place of the named files; removed on drop.
pub struct DevdbVariant(pub PathBuf);

impl DevdbVariant {
    pub fn new(base: &Path, name: &str, replace: &[(&str, &str)]) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "parity-agrv2k_b-{name}-{}-{}",
            std::process::id(),
            VARIANTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for entry in std::fs::read_dir(base).unwrap() {
            let entry = entry.unwrap();
            let file = entry.file_name();
            if replace.iter().any(|(n, _)| file == *n) {
                continue;
            }
            std::os::unix::fs::symlink(entry.path(), dir.join(&file)).unwrap();
        }
        for (n, text) in replace {
            std::fs::write(dir.join(n), text).unwrap();
        }
        DevdbVariant(dir)
    }

    /// `base` with `file` rewritten through `edit` on its comma-split rows
    /// (header first), written back as Python's `csv.writer` does.
    pub fn edit_csv(base: &Path, file: &str, edit: impl FnOnce(&mut Vec<Vec<String>>)) -> Self {
        let text = std::fs::read_to_string(base.join(file)).unwrap();
        let mut rows: Vec<Vec<String>> = text
            .lines()
            .map(|l| l.split(',').map(str::to_string).collect())
            .collect();
        edit(&mut rows);
        let out: String = rows.iter().map(|r| r.join(",") + "\r\n").collect();
        DevdbVariant::new(base, &file.replace('.', "-"), &[(file, &out)])
    }
}

impl Drop for DevdbVariant {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Which stages a run performs, as nextpnr's `--no-pack/--no-place/--no-route`.
#[derive(Clone, Debug)]
pub struct Stages {
    pub pack: bool,
    pub place: bool,
    pub route: bool,
    pub router2: bool,
    pub seed: Option<u64>,
}

impl Stages {
    pub fn full() -> Self {
        Stages {
            pack: true,
            place: true,
            route: true,
            router2: true,
            seed: None,
        }
    }
    pub fn no_route() -> Self {
        Stages {
            route: false,
            ..Self::full()
        }
    }
    pub fn pack_only() -> Self {
        Stages {
            place: false,
            route: false,
            ..Self::full()
        }
    }
    pub fn no_pack(mut self) -> Self {
        self.pack = false;
        self
    }
    pub fn no_place(mut self) -> Self {
        self.place = false;
        self
    }
    pub fn no_route_(mut self) -> Self {
        self.route = false;
        self
    }
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }
}

/// A finished run: its log, whether it succeeded, the context and the
/// written netlist (`--write`).
pub struct Run {
    pub log: String,
    pub ok: bool,
    pub arch: Option<Arch>,
    pub written: Option<Value>,
}

impl Run {
    pub fn module(&self) -> &Value {
        &self.written.as_ref().expect("no written netlist")["modules"]["top"]
    }
    pub fn cell(&self, name: &str) -> &Value {
        let c = &self.module()["cells"][name];
        assert!(!c.is_null(), "no cell {name} in the written netlist");
        c
    }
    pub fn has(&self, text: &str) -> bool {
        self.log.contains(text)
    }
    #[track_caller]
    pub fn assert_ok(&self) {
        assert!(self.ok, "run failed:\n{}", self.tail());
    }
    #[track_caller]
    pub fn assert_fails_with(&self, text: &str) {
        assert!(
            !self.ok,
            "run succeeded, expected failure '{text}':\n{}",
            self.tail()
        );
        assert!(self.has(text), "expected '{text}' in:\n{}", self.tail());
    }
    #[track_caller]
    pub fn assert_log(&self, text: &str) {
        assert!(self.has(text), "expected '{text}' in:\n{}", self.tail());
    }
    pub fn tail(&self) -> String {
        let lines: Vec<&str> = self.log.lines().collect();
        lines[lines.len().saturating_sub(60)..].join("\n")
    }
}

/// The environment a Python test passes to nextpnr: `AGRV2K_DATA` plus
/// `extra`.
pub fn env(extra: &[(&str, &str)]) -> Env {
    let mut vars = vec![(
        "AGRV2K_DATA".to_string(),
        chipdb().to_string_lossy().into_owned(),
    )];
    vars.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    Env::from_vars(vars)
}

/// Run `nextpnr-generic --uarch agrv2k -o chipdb=<devdb> --json <design>
/// [--router router2] --write <out>` in process.
pub fn pnr(devdb: &Path, design: &Value, env: Env, stages: &Stages) -> Run {
    let mut slot: Option<Arch> = None;
    let result = run_stages(devdb, design, env, stages, &mut slot);
    let mut lines = slot.as_ref().map(|a| a.ctx.log.lines()).unwrap_or_default();
    let mut ok = !lines.iter().any(|l| l.starts_with("ERROR:"));
    let mut written = None;
    match result {
        Ok(()) => {
            if let Some(arch) = &slot {
                let text = write_json(&arch.ctx, &WriteOptions::default());
                written = Some(serde_json::from_str(&text).unwrap());
            }
        }
        Err(e) => {
            ok = false;
            for (i, line) in format!("{e:#}").lines().enumerate() {
                lines.push(if i == 0 {
                    format!("ERROR: {line}")
                } else {
                    line.to_string()
                });
            }
        }
    }
    Run {
        log: lines.join("\n") + "\n",
        ok,
        arch: slot,
        written,
    }
}

fn run_stages(
    devdb: &Path,
    design: &Value,
    env: Env,
    stages: &Stages,
    slot: &mut Option<Arch>,
) -> anyhow::Result<()> {
    let devdb_s = devdb.to_string_lossy().into_owned();
    let opts = PnrOptions {
        uarch_args: vec![("chipdb".into(), devdb_s.clone())],
        router: stages.router2.then(|| "router2".to_string()),
        seed: stages.seed,
        top: Some("top".into()),
        ..PnrOptions::default()
    };
    let arch = slot.insert(Arch::new([("chipdb", devdb_s.as_str())], env)?);
    arch.init()?;
    setup_context(&mut arch.ctx, &opts)?;
    let key = arch.ctx.id("frontend/top");
    arch.ctx.settings.insert(key, Property::string("top"));
    read_json(
        &mut arch.ctx,
        &serde_json::to_string(design).unwrap(),
        &ImportOptions::default(),
    )?;
    arch.bind_imported_routing()?;
    arch.ctx.log.raw("\n");
    if stages.pack {
        arch.ua_pack()?;
        assign_arch_info(&mut arch.ctx);
        let key = arch.ctx.id("pack");
        arch.ctx.settings.insert(key, Property::int(1, 32));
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
        let result = router2(arch, &cfg, &mut rng);
        arch.ctx.rng = rng;
        result?;
        arch.ua_post_route()?;
        let key = arch.ctx.id("route");
        arch.ctx.settings.insert(key, Property::int(1, 32));
        arch.ctx.arch_info_to_attributes();
    }
    Ok(())
}

/// A Yosys-style module document with `cells` and `netnames`.
pub fn document(cells: Value, netnames: Value) -> Value {
    json!({"modules": {"top": {
        "attributes": {"top": 1},
        "ports": {},
        "cells": cells,
        "netnames": netnames,
    }}})
}

/// `{name: {"bits": [bit], "attributes": {}}}` for each `(name, bit)`.
pub fn nets(list: &[(&str, i64)]) -> Value {
    let mut m = serde_json::Map::new();
    for (name, bit) in list {
        m.insert(name.to_string(), json!({"bits": [bit], "attributes": {}}));
    }
    Value::Object(m)
}

/// A `ROUTING` attribute's pip names.
pub fn routing_pips(net: &Value) -> Vec<String> {
    let text = net["attributes"]["ROUTING"].as_str().unwrap_or("");
    let parts: Vec<&str> = text.split(';').collect();
    parts
        .chunks(3)
        .filter(|c| c.len() == 3 && !c[1].is_empty())
        .map(|c| c[1].to_string())
        .collect()
}

/// `CarryJson`: Yosys-shaped AG32_FA chains.
pub struct CarryJson {
    pub next_bit: i64,
    pub cells: Map<String, Value>,
    pub netnames: Map<String, Value>,
}

impl Default for CarryJson {
    fn default() -> Self {
        Self::new()
    }
}

impl CarryJson {
    pub fn new() -> Self {
        CarryJson {
            next_bit: 2,
            cells: Map::new(),
            netnames: Map::new(),
        }
    }

    pub fn net(&mut self, name: &str) -> i64 {
        let bit = self.next_bit;
        self.next_bit += 1;
        self.netnames.insert(
            name.into(),
            json!({"hide_name": 0, "bits": [bit], "attributes": {}}),
        );
        bit
    }

    pub fn admitted_clock(&mut self) -> i64 {
        let name = "typed_mcu_bus_clock";
        if let Some(c) = self.cells.get(name) {
            return c["connections"]["CLK"][0].as_i64().unwrap();
        }
        let bit = self.net(name);
        self.cells.insert(
            name.into(),
            json!({"hide_name": 0, "type": "MCU_BUS_CLOCK", "parameters": {}, "attributes": {},
                "port_directions": {"CLK": "output"}, "connections": {"CLK": [bit]}}),
        );
        bit
    }

    pub fn chain(&mut self, length: usize, name: &str, fixed: &[(usize, &str)]) -> Vec<String> {
        self.chain_full(length, name, fixed, false, None)
    }

    pub fn chain_full(
        &mut self,
        length: usize,
        name: &str,
        fixed: &[(usize, &str)],
        registered: bool,
        dff_bel: Option<&str>,
    ) -> Vec<String> {
        let fixed: HashMap<usize, &str> = fixed.iter().copied().collect();
        let mut carry = json!("0");
        let mut cells = Vec::new();
        for index in 0..length {
            let cout = self.net(&format!("{name}_cout_{index}"));
            let summ = self.net(&format!("{name}_sum_{index}"));
            let attrs = match fixed.get(&index) {
                Some(bel) => json!({"BEL": bel}),
                None => json!({}),
            };
            let cell_name = format!("{name}_fa_{index}");
            self.cells.insert(
                cell_name.clone(),
                json!({"hide_name": 0, "type": "AG32_FA", "parameters": {}, "attributes": attrs,
                    "port_directions": {"A": "input", "B": "input", "CIN": "input",
                        "COUT": "output", "SUM": "output"},
                    "connections": {"A": ["0"], "B": ["1"], "CIN": [carry],
                        "COUT": [cout], "SUM": [summ]}}),
            );
            cells.push(cell_name);
            carry = json!(cout);
        }
        if registered {
            let clock = self.admitted_clock();
            let q = self.net(&format!("{name}_registered_q"));
            let d = self.cells[cells.last().unwrap()]["connections"]["SUM"].clone();
            let attrs = match dff_bel {
                Some(bel) => json!({"BEL": bel}),
                None => json!({}),
            };
            self.cells.insert(
                format!("{name}_terminal_ff"),
                json!({"hide_name": 0, "type": "DFF", "parameters": {}, "attributes": attrs,
                    "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
                    "connections": {"CLK": [clock], "D": d, "Q": [q]}}),
            );
        }
        cells
    }

    pub fn fixed_slice(&mut self, name: &str, bel: &str) {
        let out = self.net(&format!("{name}_out"));
        self.cells.insert(
            name.into(),
            json!({"hide_name": 0, "type": "LUT", "parameters": {"INIT": "0000000000001010"},
                "attributes": {"BEL": bel}, "port_directions": {"I": "input", "Q": "output"},
                "connections": {"I": ["0", "0", "0", "0"], "Q": [out]}}),
        );
    }

    pub fn feedback_registered_chain(&mut self, length: usize, name: &str) -> Vec<String> {
        let cells = self.chain(length, name, &[]);
        let clock = self.admitted_clock();
        for (index, cell_name) in cells.iter().enumerate() {
            let q = self.net(&format!("{name}_q_{index}"));
            self.conns(cell_name)["B"] = json!([q]);
            let d = self.cells[cell_name]["connections"]["SUM"].clone();
            self.cells.insert(
                format!("{name}_ff_{index}"),
                json!({"hide_name": 0, "type": "DFF", "parameters": {}, "attributes": {},
                    "port_directions": {"CLK": "input", "D": "input", "Q": "output"},
                    "connections": {"CLK": [clock], "D": d, "Q": [q]}}),
            );
        }
        cells
    }

    pub fn external_user(&mut self, bit: &Value, name: &str) {
        let out = self.net(&format!("{name}_out"));
        self.cells.insert(
            name.into(),
            json!({"hide_name": 0, "type": "LUT", "parameters": {"INIT": "0000000000001010"},
                "attributes": {}, "port_directions": {"I": "input", "Q": "output"},
                "connections": {"I": [bit, "0", "0", "0"], "Q": [out]}}),
        );
    }

    pub fn conns(&mut self, cell: &str) -> &mut Value {
        &mut self.cells[cell]["connections"]
    }

    pub fn port(&self, cell: &str, port: &str) -> Value {
        self.cells[cell]["connections"][port].clone()
    }

    pub fn document(&self) -> Value {
        json!({"creator": "compiled carry DRC fixture", "modules": {"top": {
            "attributes": {"top": "00000000000000000000000000000001"},
            "ports": {}, "cells": self.cells, "netnames": self.netnames}}})
    }
}
