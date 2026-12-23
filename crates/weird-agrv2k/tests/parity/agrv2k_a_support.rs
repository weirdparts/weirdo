//! Shared driver for the `parity_agrv2k_a*` tests: device databases emitted
//! from the committed data, and one in-process `nextpnr-generic --uarch
//! agrv2k` run stopped after pack, place or route.

#![allow(dead_code)]

use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use weird_agrv2k::agrv2k::Arch;
use weird_agrv2k::env::Env;
use weird_agrv2k::json::{ImportOptions, WriteOptions, read_json, write_json};
use weird_agrv2k::place::AnalyserTiming;
use weird_agrv2k::pnr::{self, PnrOptions};

/// `tests/devdb_fixtures.py` `STRICT_ENV`.
const STRICT_ENV: [&str; 6] = [
    "AGRV2K_CONDUCTION_GATE=1",
    "AGRV2K_HW_CARRY=1",
    "AGRV2K_LEDPADS=1",
    "AGRV2K_STRICT_GATE=1",
    "AGRV2K_XBAR_CONDUCT=1",
    "AGRV2K_CLEAN_SEL_GATE=1",
];

/// The pcf profiles, as `tests/devdb_fixtures.py` emits them (no device).
const PCF_ENV: [&str; 4] = [
    "AGRV2K_PHYSICAL_IO=1",
    "AGRV2K_PADFEED_TOP=1",
    "AGRV2K_HARDEN_PADFEED=1",
    "AGRV2K_LEFT_PAD_OUT=1",
];

/// `tests/devdb_fixtures.py` `RUNTIME_ASSETS`.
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

/// The `tests/devdb_fixtures.py` profiles.
fn profile_env(profile: &str) -> Vec<&'static str> {
    let mut env = STRICT_ENV.to_vec();
    match profile {
        "strict" => {}
        "strict_control" => env.push("AGRV2K_SHARED_CONTROL_GRAPH=1"),
        "tiered" => env.push("AGRV2K_ROUTING_ADMISSION=tiered"),
        "tiered_pcf" => {
            env.push("AGRV2K_ROUTING_ADMISSION=tiered");
            env.extend(PCF_ENV);
        }
        "strict_pcf" => env.extend(PCF_ENV),
        "strict_pcf_bram_site" => {
            env.extend(PCF_ENV);
            env.push("AGRV2K_BRAM_SITE_READ_PATHS=1");
        }
        "strict_pcf_bram_multi" => {
            env.extend(PCF_ENV);
            env.extend(["AGRV2K_BRAM_SITE_READ_PATHS=1", "AGRV2K_BRAM_MULTISITE=1"]);
        }
        other => panic!("unknown devdb profile {other}"),
    }
    env
}

pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The committed chipdb (`AGRV2K_DATA`).
pub fn chipdb() -> PathBuf {
    crate_dir().join("data/chipdb")
}

fn scratch_root() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity_agrv2k_a")
}

static DEVDBS: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);

/// The device database for `profile`, emitted from the committed data once
/// per test process.
pub fn devdb(profile: &str) -> PathBuf {
    let mut guard = DEVDBS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(path) = map.get(profile) {
        return path.clone();
    }
    let root = scratch_root().join("devdb");
    std::fs::create_dir_all(&root).unwrap();
    prune_dead(&root);
    let pid = std::process::id();
    let out = root.join(format!("{profile}-{pid}"));
    let staging = root.join(format!("{profile}-{pid}.emitting"));
    let _ = std::fs::remove_dir_all(&staging);
    let data = crate_dir().join("data");
    let mut opts = weird_agrv2k::Options::new();
    opts.set("AGRV2K_DATA", chipdb().to_string_lossy().into_owned());
    for kv in profile_env(profile) {
        let (k, v) = kv.split_once('=').unwrap();
        opts.set(k, v);
    }
    weird_agrv2k::emit::emit(opts, &data, &staging)
        .unwrap_or_else(|e| panic!("emitting {profile}: {e:#}"));
    for asset in RUNTIME_ASSETS {
        let src = chipdb().join(asset);
        if src.is_file() {
            std::fs::copy(&src, staging.join(asset)).unwrap();
        }
    }
    let _ = std::fs::remove_dir_all(&out);
    std::fs::rename(&staging, &out).unwrap();
    map.insert(profile.to_string(), out.clone());
    out
}

/// Remove databases and scratch left by test processes that have exited
/// (each process emits its own, so concurrent runs never share one).
fn prune_dead(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let stem = name.split('.').next().unwrap_or_default();
        let Some(pid) = stem.rsplit('-').next().and_then(|p| p.parse::<u32>().ok()) else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// A fresh scratch directory for one test.
pub fn scratch(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = scratch_root().join("work").join(format!(
        "{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// How far the run goes (`--pack-only`, `--no-route`, full).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Pack,
    Place,
    Route,
}

/// One nextpnr invocation.
#[derive(Clone, Debug)]
pub struct Invocation {
    pub stop: Stop,
    /// `--no-pack`.
    pub no_pack: bool,
    pub seed: Option<u64>,
    pub placer: Option<&'static str>,
    pub router: Option<&'static str>,
    pub ignore_loops: bool,
}

impl Invocation {
    pub fn pack_only() -> Self {
        Invocation {
            stop: Stop::Pack,
            no_pack: false,
            seed: None,
            placer: None,
            router: None,
            ignore_loops: false,
        }
    }

    pub fn no_route() -> Self {
        Invocation {
            stop: Stop::Place,
            ..Self::pack_only()
        }
    }

    pub fn route() -> Self {
        Invocation {
            stop: Stop::Route,
            router: Some("router2"),
            ..Self::pack_only()
        }
    }

    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    pub fn heap(mut self) -> Self {
        self.placer = Some("heap");
        self
    }

    pub fn no_pack(mut self) -> Self {
        self.no_pack = true;
        self
    }

    pub fn ignore_loops(mut self) -> Self {
        self.ignore_loops = true;
        self
    }
}

/// What a run left behind: success, the log (with `ERROR:` lines) and the
/// written netlist (only on success, as nextpnr writes it last).
#[derive(Debug)]
pub struct Outcome {
    pub ok: bool,
    pub log: String,
    pub json: Option<Value>,
}

impl Outcome {
    pub fn top(&self) -> &Value {
        &self
            .json
            .as_ref()
            .unwrap_or_else(|| panic!("no netlist written:\n{}", self.tail()))["modules"]["top"]
    }

    pub fn cells(&self) -> &Map<String, Value> {
        self.top()["cells"].as_object().unwrap()
    }

    pub fn cell(&self, name: &str) -> &Value {
        self.cells()
            .get(name)
            .unwrap_or_else(|| panic!("no cell {name}"))
    }

    pub fn has(&self, text: &str) -> bool {
        self.log.contains(text)
    }

    /// The end of the log, for assertion messages.
    pub fn tail(&self) -> String {
        let start = self.log.len().saturating_sub(6000);
        let start = (start..self.log.len())
            .find(|&i| self.log.is_char_boundary(i))
            .unwrap_or(0);
        self.log[start..].to_string()
    }

    #[track_caller]
    pub fn assert_ok(&self) {
        assert!(self.ok, "run failed:\n{}", self.tail());
        assert!(self.json.is_some());
    }

    #[track_caller]
    pub fn assert_failed_with(&self, text: &str) {
        assert!(!self.ok, "run unexpectedly succeeded:\n{}", self.tail());
        assert!(self.json.is_none());
        assert!(self.has(text), "missing {text:?}:\n{}", self.tail());
    }
}

pub fn vars(env: &[(&str, &str)]) -> Env {
    Env::from_vars(env.iter().map(|(k, v)| (k.to_string(), v.to_string())))
}

/// At most four runs at once per test process: each holds a whole device.
struct Slot;

static SLOTS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

impl Slot {
    fn take() -> Slot {
        let mut n = SLOTS.0.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= 4 {
            n = SLOTS.1.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        Slot
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *SLOTS.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        SLOTS.1.notify_one();
    }
}

/// Run `design` on `devdb` with exactly the environment `env`.
pub fn run(devdb: &Path, design: &Value, env: &[(&str, &str)], how: &Invocation) -> Outcome {
    let _slot = Slot::take();
    let dir = scratch("run");
    let source = dir.join("input.json");
    std::fs::write(&source, serde_json::to_vec(design).unwrap()).unwrap();
    let output = dir.join("output.json");
    let opts = PnrOptions {
        uarch_args: vec![("chipdb".into(), devdb.to_string_lossy().into_owned())],
        json: source.clone(),
        write: Some(output.clone()),
        top: Some("top".into()),
        seed: how.seed,
        placer: how.placer.map(str::to_string),
        router: how.router.map(str::to_string),
        ignore_loops: how.ignore_loops,
        pack_only: how.stop == Stop::Pack,
        ..PnrOptions::default()
    };
    let outcome = if how.stop == Stop::Route && !how.no_pack {
        let r = pnr::run_captured(&opts, vars(env));
        let json = (r.returncode == 0)
            .then(|| std::fs::read(&output).ok())
            .flatten()
            .map(|b| serde_json::from_slice(&b).unwrap());
        Outcome {
            ok: r.returncode == 0,
            log: r.log,
            json,
        }
    } else {
        drive(&opts, how, vars(env))
    };
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

/// `executeMain` for `--pack-only`, `--no-route` and `--no-pack`.
fn drive(opts: &PnrOptions, how: &Invocation, env: Env) -> Outcome {
    let args: Vec<(&str, &str)> = opts
        .uarch_args
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut arch = match Arch::new(args, env) {
        Ok(a) => a,
        Err(e) => {
            return Outcome {
                ok: false,
                log: format!("ERROR: {e:#}\n"),
                json: None,
            };
        }
    };
    let result = (|| -> anyhow::Result<()> {
        arch.init()?;
        pnr::setup_context(&mut arch.ctx, opts)?;
        let key = arch.ctx.id("frontend/top");
        arch.ctx
            .settings
            .insert(key, weird_agrv2k::property::Property::string("top"));
        let text = std::fs::read_to_string(&opts.json)?;
        read_json(&mut arch.ctx, &text, &ImportOptions::default())?;
        if !how.no_pack {
            arch.ua_pack()?;
        }
        pnr::assign_arch_info(&mut arch.ctx);
        pnr::print_utilisation(&arch);
        if how.stop != Stop::Pack {
            let mut tmg = AnalyserTiming::new(pnr::timing_cfg(&arch.ctx, opts));
            weird_agrv2k::place::place(&mut arch, &mut tmg)?;
        }
        Ok(())
    })();
    let mut log = arch.ctx.log.lines().join("\n");
    log.push('\n');
    let failed = log.lines().any(|l| l.starts_with("ERROR:"));
    match result {
        Ok(()) if !failed => {
            let text = write_json(&arch.ctx, &WriteOptions::default());
            Outcome {
                ok: true,
                log,
                json: Some(serde_json::from_str(&text).unwrap()),
            }
        }
        Ok(()) => Outcome {
            ok: false,
            log,
            json: None,
        },
        Err(e) => {
            for (i, line) in format!("{e:#}").lines().enumerate() {
                if i == 0 {
                    log.push_str("ERROR: ");
                }
                log.push_str(line);
                log.push('\n');
            }
            Outcome {
                ok: false,
                log,
                json: None,
            }
        }
    }
}

/// A Yosys-JSON document with one `top` module.
pub fn document(cells: Value, netnames: Value) -> Value {
    json!({
        "creator": "parity_agrv2k_a",
        "modules": {"top": {
            "attributes": {"top": 1},
            "ports": {},
            "cells": cells,
            "netnames": netnames,
        }},
    })
}

/// `format(value, "0{width}b")`.
pub fn bin(value: u64, width: usize) -> String {
    format!("{value:0width$b}")
}

/// A binary-string parameter as a number (`int(x, 2)`).
pub fn int2(v: &Value) -> u64 {
    match v {
        Value::String(s) => u64::from_str_radix(s, 2).unwrap_or_else(|_| panic!("not binary: {s}")),
        Value::Number(n) => n.as_u64().unwrap(),
        other => panic!("not a binary parameter: {other}"),
    }
}

/// `cell["connections"][port]` as a list.
pub fn conn<'a>(cell: &'a Value, port: &str) -> &'a [Value] {
    cell["connections"]
        .get(port)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub fn attr<'a>(cell: &'a Value, name: &str) -> Option<&'a Value> {
    cell["attributes"].get(name)
}

pub fn param(cell: &Value, name: &str) -> u64 {
    int2(&cell["parameters"][name])
}

/// Read a CSV with a header into maps.
pub fn csv_rows(path: &Path) -> Vec<HashMap<String, String>> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines = text.lines();
    let header: Vec<String> = split_csv(lines.next().unwrap());
    lines
        .filter(|l| !l.is_empty())
        .map(|l| header.iter().cloned().zip(split_csv(l)).collect())
        .collect()
}

/// One CSV record (quoted fields with doubled quotes).
pub fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.trim_end_matches('\r').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    out.push(field);
    out
}
