//! Device-database emitter (`emit_uarch_db.py` + `archgen.py`): build the
//! AGRV2K device graph and write the `dev_*.csv` tables the place-and-route
//! loads ([`crate::devdb`]).
//!
//! The Python runs the architecture generator against a recording `ctx`; here
//! [`Recorder`] collects the same `addWire`/`addBel`/`addBel*`/`addPip` calls
//! in the same order, and each feature module ports its `add_architecture`.

pub mod bram;
pub mod carry;
pub mod clocks;
pub mod core_logic;
pub mod device;
pub mod enables;
pub mod inputs;
pub mod mcu_ahb;
pub mod mcu_gpio;
pub mod meta;
pub mod physical_io;
pub mod registry;
pub mod routing;
pub mod shared_control_graph;

use crate::data::Data;
use crate::options::Options;
use anyhow::{Context, Result};
use indexmap::IndexMap;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// `RecordingCtx.pips` row.
#[derive(Clone, Debug, PartialEq)]
pub struct Pip {
    pub name: String,
    pub ty: String,
    pub src: String,
    pub dst: String,
    pub delay: f64,
    /// `loc`; `None` writes empty `x,y,z` fields.
    pub loc: Option<(i64, i64, i64)>,
}

/// The fake nextpnr context: records graph-building calls in order.
#[derive(Default)]
pub struct Recorder {
    /// `(name, type, x, y)`.
    pub wires: Vec<(String, String, i64, i64)>,
    /// `(name, type, x, y, z)`.
    pub bels: Vec<(String, String, i64, i64, i64)>,
    /// `(bel, pin, wire, dir)` with dir in `in`/`out`/`inout`.
    pub belpins: Vec<(String, String, String, &'static str)>,
    pub pips: Vec<Pip>,
    pub lutk: Option<i64>,
}

impl Recorder {
    pub fn add_wire(&mut self, name: impl Into<String>, ty: impl Into<String>, x: i64, y: i64) {
        self.wires.push((name.into(), ty.into(), x, y));
    }

    pub fn add_bel(
        &mut self,
        name: impl Into<String>,
        ty: impl Into<String>,
        x: i64,
        y: i64,
        z: i64,
    ) {
        self.bels.push((name.into(), ty.into(), x, y, z));
    }

    pub fn add_bel_input(
        &mut self,
        bel: impl Into<String>,
        pin: impl Into<String>,
        wire: impl Into<String>,
    ) {
        self.belpins
            .push((bel.into(), pin.into(), wire.into(), "in"));
    }

    pub fn add_bel_output(
        &mut self,
        bel: impl Into<String>,
        pin: impl Into<String>,
        wire: impl Into<String>,
    ) {
        self.belpins
            .push((bel.into(), pin.into(), wire.into(), "out"));
    }

    pub fn add_bel_inout(
        &mut self,
        bel: impl Into<String>,
        pin: impl Into<String>,
        wire: impl Into<String>,
    ) {
        self.belpins
            .push((bel.into(), pin.into(), wire.into(), "inout"));
    }

    /// `ctx.addPip(name, type, srcWire, dstWire, delay, loc)`; `delay` is the
    /// `getDelayFromNS` value (ns, carried through).
    pub fn add_pip(
        &mut self,
        name: impl Into<String>,
        ty: impl Into<String>,
        src: impl Into<String>,
        dst: impl Into<String>,
        delay: f64,
        loc: Option<(i64, i64, i64)>,
    ) {
        self.pips.push(Pip {
            name: name.into(),
            ty: ty.into(),
            src: src.into(),
            dst: dst.into(),
            delay,
            loc,
        });
    }
}

/// The routing feature's `seen_pips` set. Under the tiered admission model it
/// is a `routing_tiers.ClaimRecordingPipSet`: every membership query is
/// remembered as a claim.
#[derive(Default)]
pub struct SeenPips {
    set: HashSet<String>,
    /// `Some` once wrapped as a claim-recording set.
    pub claimed: Option<HashSet<String>>,
}

impl SeenPips {
    /// `name in seen_pip`.
    pub fn contains(&mut self, name: &str) -> bool {
        if let Some(claimed) = &mut self.claimed {
            claimed.insert(name.to_string());
        }
        self.set.contains(name)
    }

    /// Membership without recording a claim (not a Python `in`).
    pub fn peek(&self, name: &str) -> bool {
        self.set.contains(name)
    }

    pub fn insert(&mut self, name: impl Into<String>) {
        self.set.insert(name.into());
    }

    pub fn len(&self) -> usize {
        self.set.len()
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    /// Wrap as `routing_tiers.ClaimRecordingPipSet(seen_pip)`.
    pub fn record_claims(&mut self) {
        self.claimed.get_or_insert_with(HashSet::new);
    }
}

/// `"X%sY%s_%s" % (x, y, res)`.
pub fn wire_name(x: impl std::fmt::Display, y: impl std::fmt::Display, res: &str) -> String {
    format!("X{x}Y{y}_{res}")
}

/// `archgen.fam`: the resource with its trailing digits removed.
pub fn fam(res: &str) -> &str {
    crate::py::strip_digits(res)
}

/// `ArchitectureContext` plus its `shared` dict: everything one feature hands
/// the next.
pub struct Arch {
    /// The environment the generator reads (`os.environ` / `options_from()`).
    pub opts: Options,
    /// `AGRV2K_DATA` (the chipdb root) and the engine directory.
    pub data: Data,
    pub dev: device::Device,
    pub rec: Recorder,
    /// Log lines the Python prints (stdout of `emit_uarch_db.py`).
    pub log: Vec<String>,

    /// `shared["wires"]`.
    pub wires: HashSet<String>,
    /// `shared["wire_count"]`.
    pub wire_count: usize,
    /// `shared["tile_types"]`: `(x, y)` as the wires.csv strings.
    pub tile_types: IndexMap<(String, String), String>,
    /// `shared["tile_resources"]`.
    pub tile_res: IndexMap<(String, String), IndexMap<String, Vec<String>>>,

    /// `shared["clock_wires"]` (core logic).
    pub clock_wires: Vec<String>,
    /// `shared["slice_bels"]`: `(x, y) -> {z: bel}` (core logic).
    pub slice_bels: IndexMap<(i64, i64), BTreeMap<i64, String>>,

    /// Physical I/O outputs (`io_inputs`, `io_outputs`, connections).
    pub io: physical_io::IoShared,
    /// Routing outputs: predicates, wire delays, BRAM tables, tier records.
    pub routing: routing::RoutingShared,
    /// `shared["seen_pips"]` / `shared["seen_pip"]`.
    pub seen_pips: SeenPips,
    /// MCU outputs (`bit_entry`, `bit_exit`, `mcu_pip_count`).
    pub mcu: mcu_ahb::McuShared,
    /// Shared-control graph outputs.
    pub control: shared_control_graph::ControlShared,
}

impl Arch {
    pub fn print(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
    }

    /// `W(x, y, res) in wireset`.
    pub fn has(&self, x: impl std::fmt::Display, y: impl std::fmt::Display, res: &str) -> bool {
        self.wires.contains(&wire_name(x, y, res))
    }
}

/// What [`emit`] wrote.
pub struct Emitted {
    pub lutk: Option<i64>,
    pub wires: usize,
    pub bels: usize,
    pub belpins: usize,
    pub pips: usize,
    pub env_summary: String,
    /// The generator's log lines.
    pub log: Vec<String>,
}

/// Build the graph (`archgen.build`) under `opts` and return it.
///
/// `data_root` is the data directory (holding `chipdb/` and `engine/`);
/// `AGRV2K_DATA` in `opts`, when set, overrides the chipdb root.
pub fn build(opts: Options, data_root: &Path) -> Result<Arch> {
    let chipdb = opts.raw("AGRV2K_DATA").map(str::to_string);
    let data = Data::new(data_root, chipdb.as_deref());
    let dev = device::Device::get(
        opts.raw("AGRV2K_DEVICE").unwrap_or("AGRV2KL48"),
        &data.chipdb,
    )?;
    let mut a = Arch {
        opts,
        data,
        dev,
        rec: Recorder::default(),
        log: Vec::new(),
        wires: HashSet::new(),
        wire_count: 0,
        tile_types: IndexMap::new(),
        tile_res: IndexMap::new(),
        clock_wires: Vec::new(),
        slice_bels: IndexMap::new(),
        io: Default::default(),
        routing: Default::default(),
        seen_pips: SeenPips::default(),
        mcu: Default::default(),
        control: Default::default(),
    };
    let (name, count, user) = (
        a.dev.name.clone(),
        a.dev.package_pin_count,
        a.dev.user_pin_count,
    );
    a.print(format!(
        "AGRV2K arch: DEVICE={name} ({count}-pin package, {user} bonded user IO pins) [AGRV2K_DEVICE]"
    ));
    if a.dev.bond_map.is_empty() {
        a.print(
            "AGRV2K arch: note -- selected package has no PIN_n->IOTILE bond map; physical package IO cannot be exposed",
        );
    }

    // ---- 1. wires ----
    let table = crate::csv::Table::read(&a.data.chipdb.join("wires.csv"))?;
    for r in table.rows() {
        let (x, y, res, tt) = (r.req("x")?, r.req("y")?, r.req("resource")?, r.req("tile")?);
        let name = wire_name(x, y, res);
        if a.wires.contains(&name) {
            continue;
        }
        let family = fam(res).to_string();
        a.rec.add_wire(
            name.clone(),
            family.clone(),
            crate::py::int(x)?,
            crate::py::int(y)?,
        );
        a.wires.insert(name);
        a.wire_count += 1;
        let key = (x.to_string(), y.to_string());
        a.tile_types.insert(key.clone(), tt.to_string());
        a.tile_res
            .entry(key)
            .or_default()
            .entry(family)
            .or_default()
            .push(res.to_string());
    }
    let n = a.wire_count;
    a.print(format!("AGRV2K arch: added {n} wires"));
    a.rec.lutk = Some(4);

    // ---- 2..6. features, in archgen order ----
    // AGRV2K_EMIT_STOP_AFTER=<step> ends the build after that step (a
    // development aid: every table is append-only, so the partial output is
    // a prefix of the full one).
    let stop = a
        .opts
        .env("AGRV2K_EMIT_STOP_AFTER")
        .unwrap_or("")
        .to_string();
    let steps: [(&str, fn(&mut Arch) -> Result<usize>); 9] = [
        ("core_logic", core_logic::add_architecture),
        ("carry", carry::add_architecture),
        ("physical_io", physical_io::add_architecture),
        ("clocks", clocks::add_architecture),
        ("routing", routing::add_architecture),
        (
            "shared_control_graph",
            shared_control_graph::add_architecture,
        ),
        ("mcu_ahb", mcu_ahb::add_architecture),
        ("bram", bram::add_architecture),
        ("mcu_bels", mcu_ahb::add_bels),
    ];
    for (name, step) in steps {
        step(&mut a)?;
        if stop == name {
            return Ok(a);
        }
    }

    clocks::reserve_pin_entry(&mut a)?;

    // ---- 7. routing-tier disclosure ----
    meta::finalize_tiers(&mut a)?;
    Ok(a)
}

/// `emit_uarch_db.main`: build the graph and write the `dev_*.csv` tables and
/// metadata into `out`.
pub fn emit(opts: Options, data_root: &Path, out: &Path) -> Result<Emitted> {
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let mut opts = opts;
    // routing_tiers.SIDECAR_ENV: where the tier sidecar goes. Not part of the
    // option fingerprint (it names an output).
    opts.set(
        "AGRV2K_TIER_SIDECAR",
        std::path::absolute(out)?.to_string_lossy().into_owned(),
    );
    let mut a = build(opts, data_root)?;
    // Python iterates a string set for some MCU-edge rows, so their order is
    // not reproducible there; keep ours deterministic.
    meta::write_tables(&a, out)?;
    let env_summary = if a.opts.env_set("AGRV2K_EMIT_STOP_AFTER") {
        String::new()
    } else {
        meta::write_metadata(&mut a, out)?
    };
    Ok(Emitted {
        lutk: a.rec.lutk,
        wires: a.rec.wires.len(),
        bels: a.rec.bels.len(),
        belpins: a.rec.belpins.len(),
        pips: a.rec.pips.len(),
        env_summary,
        log: std::mem::take(&mut a.log),
    })
}

/// Python `csv.writer` (excel dialect) field quoting.
pub fn csv_field(out: &mut String, field: &str) {
    if field.contains([',', '"', '\r', '\n']) {
        out.push('"');
        out.push_str(&field.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(field);
    }
}

/// Write one `csv.writer` row (CRLF-terminated).
pub fn csv_row<S: AsRef<str>>(out: &mut String, fields: &[S]) {
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        csv_field(out, f.as_ref());
    }
    out.push_str("\r\n");
}

/// `str(float)`.
pub fn py_float(v: f64) -> String {
    crate::validate::pyjson::float_repr(v)
}

pub(crate) fn chipdb_file(a: &Arch, name: &str) -> PathBuf {
    a.data.chipdb.join(name)
}
