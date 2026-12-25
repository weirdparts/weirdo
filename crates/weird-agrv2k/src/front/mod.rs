//! The AGRV2K build front end: Verilog through yosys and the JSON
//! passes to the netlist handed to nextpnr.
//!
//! A faithful port of the steps the reference build runs for a source-based
//! uarch project before place and route (`cli._cmd_build_once`): synthesis,
//! top presentation, PCF binding and refusals, native-enable stamping and
//! selective lowering, `qin_pack`, `pad_isolate`, `bram_pin_buffer`, and the
//! direct-D / BRAM / placer inspections. `fanout_split` runs per place-and-
//! route attempt and is exposed as [`buffers::fanout_split`].
//!
//! Every pass works on a `serde_json::Value`; [`pyjson`] writes it
//! byte-identically to the Python `json` module.

pub mod buffers;
pub mod checks;
pub mod enable;
pub(crate) mod package_outputs;
pub mod pcf;
pub mod pyjson;
pub mod qin;
pub mod synth;

use anyhow::{Context, Result, bail};
use pyjson::Style;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Maps without the `ordered` feature are sorted, and only have `remove`.
#[cfg(not(feature = "ordered"))]
trait ShiftRemove {
    fn shift_remove(&mut self, key: &str) -> Option<Value>;
}
#[cfg(not(feature = "ordered"))]
impl ShiftRemove for serde_json::Map<String, Value> {
    fn shift_remove(&mut self, key: &str) -> Option<Value> {
        self.remove(key)
    }
}

/// What one Python step would have printed and whether it rewrote its file.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// The step rewrote the netlist file (`json.dump`).
    pub written: bool,
    /// Lines the step prints on stdout.
    pub stdout: Vec<String>,
    /// Lines the step prints on stderr.
    pub stderr: Vec<String>,
}

/// The environment variables of a weirdo build that change the front end
/// (`None` when unset).
#[derive(Clone, Debug, Default)]
pub struct FrontEnv {
    /// `AGRV2K_CORE_INSTANCES`: instances whose registers run on the core clock.
    pub core_instances: Option<String>,
    /// `AGRV2K_ABC9` (`0`/`1`).
    pub abc9: Option<String>,
    /// `AGRV2K_ABC9_AREA` (`0`/`1`).
    pub abc9_area: Option<String>,
    /// `AGRV2K_CARRY_SEGMENTS` (`1`: every adder gets a carry chain).
    pub carry_segments: Option<String>,
    /// `AGRV2K_SHARED_CONTROL_ENABLE` (`0` forces data-logic enables).
    pub shared_control_enable: Option<String>,
    /// `AGRV2K_SHARED_CONTROL_ASYNC_CLEAR` (`0` drops async-clear admission).
    pub shared_control_async_clear: Option<String>,
    /// `AGRV2K_SHARED_CONTROL_SRST_RECOVERY`.
    pub shared_control_srst_recovery: Option<String>,
    /// `AGRV2K_SHARED_CONTROL_MINCE` (native default 8).
    pub shared_control_mince: Option<String>,
    /// `AGRV2K_NATIVE_ENABLE_LOCAL_QIN` (native default 1).
    pub native_enable_local_qin: Option<String>,
    /// `AGRV2K_INTERNAL_PORTS` (`--internal-ports`: no iopadmap).
    pub internal_ports: Option<String>,
    /// `AGRV2K_NO_BRAM_NARROW_WRITE`.
    pub no_bram_narrow_write: Option<String>,
    /// `AGRV2K_BRAM_BYTEEN`.
    pub bram_byteen: Option<String>,
    /// `AGRV2K_BRAM_SITE_READ_PATHS`.
    pub bram_site_read_paths: Option<String>,
    /// `AGRV2K_STRICT_MEMORY_LOWERING`.
    pub strict_memory_lowering: Option<String>,
    /// `AGRV2K_ALLOW_MEMORY_LOWERING`.
    pub allow_memory_lowering: Option<String>,
    /// `AGRV2K_ALLOW_UNCONSTRAINED_PADS`.
    pub allow_unconstrained_pads: Option<String>,
    /// `AGRV2K_VENDOR_OUT_SLICE`.
    pub vendor_out_slice: Option<String>,
    /// `AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT`.
    pub direct_d_x15y8_s12: Option<String>,
    /// `AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT`.
    pub direct_d_x14y11_s8: Option<String>,
    /// `AGRV2K_DIRECT_D_EXTRA_SITES`.
    pub direct_d_extra_sites: Option<String>,
}

impl FrontEnv {
    /// Pick the front-end variables out of an environment.
    pub fn from_vars(vars: impl IntoIterator<Item = (String, String)>) -> Self {
        let mut e = FrontEnv::default();
        for (k, v) in vars {
            let slot = match k.as_str() {
                "AGRV2K_CORE_INSTANCES" => &mut e.core_instances,
                "AGRV2K_ABC9" => &mut e.abc9,
                "AGRV2K_ABC9_AREA" => &mut e.abc9_area,
                "AGRV2K_CARRY_SEGMENTS" => &mut e.carry_segments,
                "AGRV2K_SHARED_CONTROL_ENABLE" => &mut e.shared_control_enable,
                "AGRV2K_SHARED_CONTROL_ASYNC_CLEAR" => &mut e.shared_control_async_clear,
                "AGRV2K_SHARED_CONTROL_SRST_RECOVERY" => &mut e.shared_control_srst_recovery,
                "AGRV2K_SHARED_CONTROL_MINCE" => &mut e.shared_control_mince,
                "AGRV2K_NATIVE_ENABLE_LOCAL_QIN" => &mut e.native_enable_local_qin,
                "AGRV2K_INTERNAL_PORTS" => &mut e.internal_ports,
                "AGRV2K_NO_BRAM_NARROW_WRITE" => &mut e.no_bram_narrow_write,
                "AGRV2K_BRAM_BYTEEN" => &mut e.bram_byteen,
                "AGRV2K_BRAM_SITE_READ_PATHS" => &mut e.bram_site_read_paths,
                "AGRV2K_STRICT_MEMORY_LOWERING" => &mut e.strict_memory_lowering,
                "AGRV2K_ALLOW_MEMORY_LOWERING" => &mut e.allow_memory_lowering,
                "AGRV2K_ALLOW_UNCONSTRAINED_PADS" => &mut e.allow_unconstrained_pads,
                "AGRV2K_VENDOR_OUT_SLICE" => &mut e.vendor_out_slice,
                "AGRV2K_DIRECT_D_X15Y8_S12_EXPERIMENT" => &mut e.direct_d_x15y8_s12,
                "AGRV2K_DIRECT_D_X14Y11_S8_EXPERIMENT" => &mut e.direct_d_x14y11_s8,
                "AGRV2K_DIRECT_D_EXTRA_SITES" => &mut e.direct_d_extra_sites,
                _ => continue,
            };
            *slot = Some(v);
        }
        e
    }

    /// The front-end variables of this process's environment.
    pub fn from_process() -> Self {
        Self::from_vars(std::env::vars())
    }
}

fn truthy(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(|s| !s.is_empty())
}

/// Inputs of one front-end run (a source-based uarch project build).
#[derive(Clone, Debug)]
pub struct FrontOptions {
    /// Verilog sources; the first names the netlist (`<stem>.json`).
    pub sources: Vec<PathBuf>,
    /// `[fabric] top` (`None`: yosys `-auto-top`).
    pub top: Option<String>,
    /// `[fabric] pcf`.
    pub pcf: Option<PathBuf>,
    /// `[project] device` (`AGRV2K_DEVICE`).
    pub device: Option<String>,
    /// The `synth/` directory (tcl scripts, techmaps, primitives).
    pub synth_dir: PathBuf,
    /// The `chipdb/` directory (`AGRV2K_DATA`).
    pub data_dir: PathBuf,
    /// Directory for the netlist and its sidecars.
    pub work_dir: PathBuf,
    /// Dedicated carry (`false`: `--no-hard-carry` or the LUT-carry fallback).
    pub hard_carry: bool,
    /// Native clock enables (`false`: `--no-native-clock-enable`).
    pub native_clock_enable: bool,
    /// `--async-clear-reset`: keep the async-clear surface without such cells.
    pub async_clear_reset: bool,
    /// `--no-async-clear-reset`.
    pub no_async_clear_reset: bool,
    /// Release-strict admission (the default for ordinary builds).
    pub release_strict: bool,
    /// `--pin X<n>Y<n>_SLICE<n>`.
    pub pin: Option<String>,
    /// `--strict-memory-lowering`.
    pub strict_memory_lowering: bool,
    /// `--allow-memory-lowering`.
    pub allow_memory_lowering: bool,
    /// `--allow-unconstrained-pads`.
    pub allow_unconstrained_pads: bool,
    /// Selective native-enable retry: the archived pre-qin snapshot to
    /// restart from (skips synthesis) ...
    pub enable_snapshot: Option<PathBuf>,
    /// ... and the stamped enable groups to lower to data logic.
    pub excluded_enable_groups: Vec<String>,
    /// Fallback stages already taken (`_fallback_stages`).
    pub fallback_stages: Vec<String>,
    /// Environment knobs.
    pub env: FrontEnv,
}

/// A netlist document and how its file was last written.
#[derive(Clone, Debug)]
pub struct Netlist {
    /// The document.
    pub value: Value,
    /// Style of the last Python writer; `None` keeps yosys's own bytes.
    pub style: Option<Style>,
}

impl Netlist {
    /// Write the netlist to `path` as the Python flow would have left it.
    pub fn write(&self, path: &Path, yosys_bytes: &[u8]) -> Result<()> {
        match self.style {
            None => std::fs::write(path, yosys_bytes),
            Some(style) => std::fs::write(path, pyjson::dumps(&self.value, style)),
        }
        .with_context(|| format!("write {}", path.display()))
    }
}

/// Result of a front-end run: the place-and-route netlist plus everything
/// the rest of the flow decides from it.
#[derive(Clone, Debug)]
pub struct FrontOutput {
    /// Path of the written netlist (`<work_dir>/<stem>.json`).
    pub path: PathBuf,
    /// The netlist (the pristine `.prefo` input of every attempt).
    pub netlist: Netlist,
    /// Native clock enables in effect (graph and mapping).
    pub native_enable: bool,
    /// Async-clear admission in effect (`AGRV2K_SHARED_CONTROL_ASYNC_CLEAR=1`).
    pub async_clear: bool,
    /// Fallback stages taken, including any added here.
    pub fallback_stages: Vec<String>,
    /// Memories lowered to flip-flops (fanout-buffered placement first).
    pub logic_memory_lowered: bool,
    /// The PCF (`AGRV2K_PCF_JSON` is [`pcf::pcf_json`] of it).
    pub pcf: Option<pcf::Pcf>,
    /// Required `AGRV2K_VENDOR_OUT_SLICE`.
    pub vendor_out_slice: Option<String>,
    /// `AGRV2K_BRAM_SITE_READ_PATHS=1` auto-enabled.
    pub bram_site_read_paths: bool,
    /// `AGRV2K_BRAM_BYTEEN=1` in effect for qin.
    pub bram_byteen: bool,
    /// `AGRV2K_BRAM_NARROW_WRITE=1` for the packer.
    pub bram_narrow_write: bool,
    /// A BRAM Port B output is consumed (`_portb` graph, split-first ladder).
    pub live_portb: bool,
    /// Admitted direct-D sites (`AGRV2K_DIRECT_D_SITES`), if any.
    pub direct_d_sites: Option<Vec<String>>,
    /// GPIO4 request corridor in use.
    pub gpio4_request: bool,
    /// HeAP placement first.
    pub heap_first: bool,
    /// Archived pre-qin native-enable snapshot for a selective retry.
    pub enable_snapshot: Option<PathBuf>,
    /// Messages the Python flow prints.
    pub log: Vec<String>,
}

/// The `synth_pads.tcl` environment for `opts` (native enables on or off).
pub fn synth_vars(opts: &FrontOptions, native: bool) -> BTreeMap<String, String> {
    let env = &opts.env;
    let mut vars = BTreeMap::new();
    let pass = [
        ("AGRV2K_CORE_INSTANCES", &env.core_instances),
        ("AGRV2K_ABC9", &env.abc9),
        ("AGRV2K_ABC9_AREA", &env.abc9_area),
        ("AGRV2K_CARRY_SEGMENTS", &env.carry_segments),
        (
            "AGRV2K_SHARED_CONTROL_SRST_RECOVERY",
            &env.shared_control_srst_recovery,
        ),
        ("AGRV2K_SHARED_CONTROL_MINCE", &env.shared_control_mince),
        ("AGRV2K_INTERNAL_PORTS", &env.internal_ports),
    ];
    for (k, v) in pass {
        if let Some(v) = v {
            vars.insert(k.to_string(), v.clone());
        }
    }
    if native {
        vars.insert("AGRV2K_SHARED_CONTROL_ENABLE".into(), "1".into());
        vars.entry("AGRV2K_SHARED_CONTROL_MINCE".into())
            .or_insert_with(|| "8".into());
    }
    if opts.hard_carry {
        vars.insert("AGRV2K_HW_CARRY".into(), "1".into());
    }
    vars
}

/// Run the front end: synthesize and apply every pre-place-and-route pass.
pub fn run_front(opts: &FrontOptions) -> Result<FrontOutput> {
    let env = &opts.env;
    let mut native = opts.native_clock_enable && env.shared_control_enable.as_deref() != Some("0");
    let mut stages = opts.fallback_stages.clone();
    let mut log = Vec::new();
    loop {
        let stem = opts
            .sources
            .first()
            .and_then(|p| p.file_stem())
            .context("no Verilog source")?;
        let path = opts
            .work_dir
            .join(format!("{}.json", stem.to_string_lossy()));
        let snapshot = if native {
            opts.enable_snapshot.as_deref()
        } else {
            None
        };
        let vars = synth_vars(opts, native);
        let local_qin = env
            .native_enable_local_qin
            .clone()
            .or_else(|| native.then(|| "1".into()));
        let mut async_clear =
            !opts.no_async_clear_reset && env.shared_control_async_clear.as_deref() != Some("0");

        let mut top = opts.top.clone();
        if let Some(snap) = snapshot {
            if !snap.is_file() {
                bail!("native-enable selective fallback lost its pre-qin snapshot");
            }
            std::fs::copy(snap, &path)?;
            log.push(
                "[build] native clock-enable selective retry: restored pre-qin synthesis snapshot"
                    .into(),
            );
        } else {
            synth::run_yosys(&opts.synth_dir, &opts.sources, top.as_deref(), &path, &vars)?;
        }
        let yosys_bytes = std::fs::read(&path)?;
        let mut doc = Netlist {
            value: pyjson::parse(std::str::from_utf8(&yosys_bytes)?)?,
            style: None,
        };

        if let Some(name) = checks::present_top_module(&mut doc.value, top.as_deref())
            && name != "top"
        {
            doc.style = Some(Style::Indent2);
            log.push(format!(
                "[build] top module {} presented as modules['top']",
                pcf::py_repr(&name)
            ));
            top = Some("top".into());
        }
        if let Some(port) = checks::clock_on_pin(&doc.value) {
            bail!(
                "ERROR: a clock can't drive the pin {port} directly. Drive it from a register that toggles.\nerror: synth failed"
            );
        }
        if opts.release_strict
            && let Some(device) = opts.device.as_deref()
            && crate::emit::device::uses_large_package_pads(device)
            && opts.pcf.is_none()
        {
            let (_, module) = checks::physical_top_module(&doc.value, "pad-free synthesis")?;
            checks::require_pad_free(module, device)?;
        }
        if async_clear
            && env.shared_control_async_clear.is_none()
            && !opts.async_clear_reset
            && !checks::uses_async_clear(&doc.value)?
        {
            async_clear = false;
        }

        let mut logic_memory_lowered = stages.iter().any(|s| s == "logic_memory_data_enable");
        let sidecar = PathBuf::from(format!("{}.leftover_mem.json", path.display()));
        if snapshot.is_none() && sidecar.exists() {
            let names = pyjson::load(&sidecar).with_context(|| {
                format!(
                    "could not read memory-lowering sidecar {}",
                    sidecar.display()
                )
            })?;
            let names: Vec<String> = names
                .as_array()
                .into_iter()
                .flatten()
                .map(pyjson::py_str)
                .collect();
            if !names.is_empty() {
                logic_memory_lowered = true;
                log.push(format!(
                    "AGRV2K WARNING: {} memory cell(s) did NOT map to the ALTA_BRAM9K block RAM and were lowered to \
                     individual flip-flops + LUT address decoding by memory_map: {} -- small memories may prefer logic; \
                     incompatible block-RAM shapes also use this path. This consumes one flip-flop per stored bit plus \
                     decoding logic.",
                    names.len(),
                    names.join(", ")
                ));
                let strict = opts.strict_memory_lowering || truthy(&env.strict_memory_lowering);
                let allowed = opts.allow_memory_lowering || truthy(&env.allow_memory_lowering);
                if strict && !allowed {
                    bail!(
                        "memory cell(s) silently lowered off the ALTA_BRAM9K block RAM path -- pass \
                         --allow-memory-lowering (or set AGRV2K_ALLOW_MEMORY_LOWERING) to acknowledge and continue, \
                         or fix the source (add `(* ram_style = \"block\" *)` or restructure the read to be clocked)."
                    );
                }
                // Dense area mapping needs the native enable to avoid a mux LUT
                // for every memory bit. Let the normal shared-control packer
                // prove tile legality and retain its selective lowering fallback.
                if native && env.abc9_area.as_deref() != Some("1") {
                    log.push("[build] logic memory: using register data-logic enables".into());
                    native = false;
                    stages.push("logic_memory_data_enable".into());
                    continue;
                }
                if native {
                    log.push(
                        "[build] logic memory: retaining native enables for area mapping".into(),
                    );
                }
            }
        }

        let mut out_pcf = None;
        let mut vendor_out_slice = env.vendor_out_slice.clone();
        if let Some(pcf_path) = &opts.pcf {
            let pcf = pcf::read_pcf(pcf_path)?;
            let mut sorted: Vec<(String, String)> =
                pcf.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            sorted.sort();
            let r = pcf::pcf_bind(
                &mut doc.value,
                &sorted,
                &opts.data_dir,
                opts.device.as_deref(),
            )?;
            if opts.release_strict
                && let Some(device) = opts.device.as_deref()
                && crate::emit::device::uses_large_package_pads(device)
            {
                let (_, module) =
                    checks::physical_top_module(&doc.value, "package output synthesis")?;
                package_outputs::check_module(module, device, &pcf, false)?;
            }
            doc.style = Some(Style::Default);
            log.extend(r.stderr);
            log.extend(r.stdout);
            let unconstrained = pcf::unconstrained_pads(&doc.value, &pcf)?;
            if !unconstrained.is_empty()
                && !opts.allow_unconstrained_pads
                && env.allow_unconstrained_pads.as_deref() != Some("1")
            {
                let n = unconstrained.len();
                bail!(
                    "{n} top-level output port{} a pad with no pin constraint: {}\nhint: add one line per port to {}, \
                     e.g. `set_io {} PIN_10`. An unconstrained pad is placed wherever the placer likes, including an \
                     input-only pad bel for a signal that has to drive, which fails late in place&route as \"bel '...' \
                     has no pin 'I'\" with no mention of the port. Pass --allow-unconstrained-pads to place them anyway.",
                    if n == 1 { " reaches" } else { "s reach" },
                    unconstrained.join(", "),
                    pcf_path.display(),
                    unconstrained[0]
                );
            }
            let output_pcf = pcf::output_constraints(&doc.value, &pcf)?;
            if let Some(line) =
                pcf::shared_pad_corridor_conflicts(&output_pcf, &opts.data_dir, Some(&doc.value))?
                    .into_iter()
                    .next()
            {
                bail!("{line}");
            }
            let hard = pcf::typed_hard_output_pins(&doc.value, &output_pcf)?;
            if let Some(auto) = pcf::qualified_pad_vendor_out(&output_pcf, &opts.data_dir, &hard)? {
                if let Some(selected) = env.vendor_out_slice.as_deref().filter(|s| !s.is_empty())
                    && selected != auto
                {
                    bail!(
                        "output-capable PCF pad composition requires AGRV2K_VENDOR_OUT_SLICE={auto}, but the \
                         environment selected {selected}"
                    );
                }
                log.push(format!(
                    "[build] qualified output-pad presentation: vendor F/Q slice {auto}"
                ));
                vendor_out_slice = Some(auto);
            }
            out_pcf = Some(pcf);
        }

        let mut enable_snapshot = None;
        if native {
            if snapshot.is_none() {
                enable::stamp_enable_groups(&mut doc.value)
                    .map_err(|e| anyhow::anyhow!("cannot stamp native-enable groups: {e}"))?;
                pyjson::sort_keys(&mut doc.value);
                doc.style = Some(Style::SortedCompact);
                let snap = PathBuf::from(format!("{}.preqin-native-enable", path.display()));
                std::fs::write(&snap, pyjson::dumps(&doc.value, Style::SortedCompact))?;
                enable_snapshot = Some(snap);
            } else {
                enable_snapshot = snapshot.map(Path::to_path_buf);
            }
            if !opts.excluded_enable_groups.is_empty() {
                let mut archived = pyjson::load(
                    snapshot.context("native-enable selective fallback has no pre-qin snapshot")?,
                )?;
                let changed =
                    enable::lower_enable_group_ids(&mut archived, &opts.excluded_enable_groups)
                        .map_err(|e| {
                            anyhow::anyhow!("native-enable selective fallback rejected: {e}")
                        })?;
                let wanted: BTreeSet<&String> = opts.excluded_enable_groups.iter().collect();
                if changed.keys().collect::<BTreeSet<_>>() != wanted
                    || changed.values().any(|c| *c == 0)
                {
                    bail!("native-enable selective fallback did not lower every requested group");
                }
                pyjson::sort_keys(&mut archived);
                doc = Netlist {
                    value: archived,
                    style: Some(Style::SortedCompact),
                };
                log.push(format!(
                    "[build] native clock-enable selective retry: lowered {} infeasible group(s)",
                    changed.len()
                ));
            }
        }

        let mut bram_site_read_paths = false;
        let mut bram_byteen = env.bram_byteen.clone();
        if !opts.release_strict {
            let auto = checks::bram_auto_features(&doc.value);
            if auto.reads && env.bram_site_read_paths.is_none() {
                bram_site_read_paths = true;
            }
            if auto.byteen && env.bram_byteen.is_none() {
                bram_byteen = Some("1".into());
            }
        }
        let bram_narrow_write = !truthy(&env.no_bram_narrow_write)
            && checks::bram_auto_features(&doc.value).narrow_write;

        let qin_env = qin::QinEnv {
            native_enable_local_qin: local_qin,
            shared_control_enable: native.then(|| "1".into()),
            shared_control_async_clear: async_clear.then(|| "1".into()),
            no_bram_narrow_write: env.no_bram_narrow_write.clone(),
            pcf_json: out_pcf.as_ref().map(pcf::pcf_json),
            data: Some(opts.data_dir.clone()),
            bram_byteen: bram_byteen.clone(),
        };
        for r in [
            buffers::discard_unused_bus_buffers(&mut doc.value)?,
            qin::qin_pack(&mut doc.value, &qin_env)?,
            buffers::isolate_pad_drivers(&mut doc.value, opts.device.as_deref())?,
            buffers::bram_pin_buffer(&mut doc.value)?,
        ] {
            if r.written {
                doc.style = Some(Style::Default);
            }
            log.extend(r.stdout);
        }
        if let Some(bel) = &opts.pin {
            let name = checks::pin_uarch_single_slice(&mut doc.value, bel)?;
            doc.style = Some(Style::Default);
            log.push(format!("[build] pinned {name} -> {bel}"));
        }
        let live_portb = checks::has_live_bram_portb(&doc.value);
        let dd_env = checks::DirectDEnv {
            x15y8_s12: truthy(&env.direct_d_x15y8_s12),
            x14y11_s8: truthy(&env.direct_d_x14y11_s8),
            extra_sites: env.direct_d_extra_sites.clone().unwrap_or_default(),
        };
        let direct_d = checks::admits_direct_d(&doc.value, &dd_env, None).map_err(|e| {
            anyhow::anyhow!("{e}\nerror: direct-D admission failed before device-database emission")
        })?;
        let direct_d_sites = if direct_d {
            Some(checks::direct_d_bels(&doc.value, None)?)
        } else {
            None
        };
        let gpio4_request = checks::uses_gpio4_request(&doc.value, &opts.sources);
        let heap_first = checks::uarch_prefers_heap(&doc.value);
        doc.write(&path, &yosys_bytes)?;
        return Ok(FrontOutput {
            path,
            netlist: doc,
            native_enable: native,
            async_clear,
            fallback_stages: stages,
            logic_memory_lowered,
            pcf: out_pcf,
            vendor_out_slice,
            bram_site_read_paths,
            bram_byteen: truthy(&bram_byteen),
            bram_narrow_write,
            live_portb,
            direct_d_sites,
            gpio4_request,
            heap_first,
            enable_snapshot,
            log,
        });
    }
}
