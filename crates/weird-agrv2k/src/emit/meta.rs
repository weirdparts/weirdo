//! Output side of `emit_uarch_db.py`: the `dev_*.csv` tables, `dev_meta.csv`
//! with the option summary and digest, the special-route and clock metadata
//! (`special_routes.emit_devdb_metadata`, `clock_resources.emit_devdb_metadata`),
//! the routing-tier sidecar (archgen step 7) and the build cache manifest
//! (`.source_sha256` / `.source_context`, `cli._devdb_fingerprint`).

use super::{Arch, Recorder, csv_row, py_float};
use crate::csv::Table;
use crate::validate::{clock_resources, special_routes};
use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};

fn write(out: &Path, name: &str, text: &str) -> Result<()> {
    let path = out.join(name);
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
}

/// The four graph tables.
pub fn write_tables(a: &Arch, out: &Path) -> Result<()> {
    let r = &a.rec;
    let mut s = String::with_capacity(r.wires.len() * 32);
    csv_row(&mut s, &["name", "type", "x", "y"]);
    for (name, ty, x, y) in &r.wires {
        csv_row(&mut s, &[name.as_str(), ty, &x.to_string(), &y.to_string()]);
    }
    write(out, "dev_wires.csv", &s)?;

    let mut s = String::new();
    csv_row(&mut s, &["name", "type", "x", "y", "z"]);
    for (name, ty, x, y, z) in &r.bels {
        csv_row(
            &mut s,
            &[
                name.as_str(),
                ty,
                &x.to_string(),
                &y.to_string(),
                &z.to_string(),
            ],
        );
    }
    write(out, "dev_bels.csv", &s)?;

    let mut s = String::new();
    csv_row(&mut s, &["bel", "pin", "wire", "dir"]);
    for (bel, pin, wire, dir) in &r.belpins {
        csv_row(&mut s, &[bel.as_str(), pin, wire, dir]);
    }
    write(out, "dev_belpins.csv", &s)?;

    let mut s = String::with_capacity(r.pips.len() * 80);
    csv_row(
        &mut s,
        &["name", "type", "src", "dst", "delay_ns", "x", "y", "z"],
    );
    for p in &r.pips {
        let (x, y, z) = match p.loc {
            Some((x, y, z)) => (x.to_string(), y.to_string(), z.to_string()),
            None => (String::new(), String::new(), String::new()),
        };
        csv_row(
            &mut s,
            &[
                p.name.as_str(),
                &p.ty,
                &p.src,
                &p.dst,
                &py_float(p.delay),
                &x,
                &y,
                &z,
            ],
        );
    }
    write(out, "dev_pips.csv", &s)
}

/// Load `dev_{wires,bels,belpins,pips}.csv` back into a [`Recorder`] (a
/// development aid: rerun the metadata over an existing graph). Delays are
/// kept as parsed floats, which round-trip through `str(float)`.
pub fn load_tables(dir: &Path) -> Result<Recorder> {
    let mut r = Recorder::default();
    let int = |s: &str| crate::py::int(s);
    for row in Table::read(&dir.join("dev_wires.csv"))?.rows() {
        r.add_wire(
            row.req("name")?,
            row.req("type")?,
            int(row.req("x")?)?,
            int(row.req("y")?)?,
        );
    }
    for row in Table::read(&dir.join("dev_bels.csv"))?.rows() {
        r.add_bel(
            row.req("name")?,
            row.req("type")?,
            int(row.req("x")?)?,
            int(row.req("y")?)?,
            int(row.req("z")?)?,
        );
    }
    for row in Table::read(&dir.join("dev_belpins.csv"))?.rows() {
        let (bel, pin, wire) = (row.req("bel")?, row.req("pin")?, row.req("wire")?);
        match row.req("dir")? {
            "in" => r.add_bel_input(bel, pin, wire),
            "out" => r.add_bel_output(bel, pin, wire),
            _ => r.add_bel_inout(bel, pin, wire),
        }
    }
    for row in Table::read(&dir.join("dev_pips.csv"))?.rows() {
        let loc = if row.req("x")?.is_empty() {
            None
        } else {
            Some((
                int(row.req("x")?)?,
                int(row.req("y")?)?,
                int(row.req("z")?)?,
            ))
        };
        r.add_pip(
            row.req("name")?,
            row.req("type")?,
            row.req("src")?,
            row.req("dst")?,
            crate::py::float(row.req("delay_ns")?)?,
            loc,
        );
    }
    if let Some(lutk) = Table::read(&dir.join("dev_meta.csv"))?
        .rows()
        .find(|row| row.s("key") == "lutk")
    {
        r.lutk = Some(int(lutk.req("value")?)?);
    }
    Ok(r)
}

// ---------------------------------------------------------------- tiers

const SIDECAR: &str = "routing_tier_manifest.csv";
const SIDECAR_META: &str = "routing_tier_manifest.json";
const SIDECAR_FIELDS: [&str; 13] = [
    "pip",
    "tier",
    "basis",
    "src_x",
    "src_y",
    "src_res",
    "dst_x",
    "dst_y",
    "dst_res",
    "sel_lo",
    "sel_hi",
    "support",
    "witness_positions",
];

/// `shared["routing_tier_records"]` as `(rows, meta)`: rows keyed by
/// `SIDECAR_FIELDS` with `str()`-formatted values, meta in Python insertion
/// order.
pub type TierRecords = (Vec<IndexMap<String, String>>, IndexMap<String, Value>);

fn take_tier_records(a: &mut Arch) -> Option<TierRecords> {
    a.routing.tier_records.take()
}

fn int_of(v: Option<&Value>) -> i64 {
    v.and_then(Value::as_i64).unwrap_or(0)
}

/// `json.dump(meta, indent=2, sort_keys=True)` for a flat object, plus "\n".
fn json_pretty_flat(meta: &IndexMap<String, Value>) -> String {
    let mut keys: Vec<&String> = meta.keys().collect();
    keys.sort();
    if keys.is_empty() {
        return "{}\n".into();
    }
    let mut s = String::from("{\n");
    for (i, k) in keys.iter().enumerate() {
        if i > 0 {
            s.push_str(",\n");
        }
        s.push_str("  ");
        s.push_str(&crate::validate::pyjson::dumps_sorted(&Value::String(
            (*k).clone(),
        )));
        s.push_str(": ");
        s.push_str(&crate::validate::pyjson::dumps_sorted(&meta[*k]));
    }
    s.push_str("\n}\n");
    s
}

/// archgen step 7: settle tier-2 records against later features' claims and
/// write the sidecar.
pub fn finalize_tiers(a: &mut Arch) -> Result<()> {
    let Some((rows, mut meta)) = take_tier_records(a) else {
        return Ok(());
    };
    let empty = HashSet::new();
    let claimed = a.seen_pips.claimed.as_ref().unwrap_or(&empty);
    let kept: Vec<_> = rows
        .iter()
        .filter(|r| !claimed.contains(&r["pip"]))
        .collect();
    let reclaimed = (rows.len() - kept.len()) as i64;
    let w = int_of(meta.get("tier_1_witnessed")) + reclaimed;
    meta.insert("tier_1_witnessed".into(), w.into());
    meta.insert("tier_2_admitted".into(), (kept.len() as i64).into());
    meta.insert("tier_2_reclaimed_by_a_later_block".into(), reclaimed.into());
    let model = match meta.get("admission_model") {
        Some(Value::String(s)) => s.to_uppercase(),
        Some(v) => crate::validate::pyjson::py_str(Some(v)).to_uppercase(),
        None => "NONE".into(),
    };
    a.print(format!(
        "AGRV2K arch: {model} admission -> {} witnessed (tier 1), {} encoding-certain (tier 2, recorded), {} encoding-ambiguous refused (tier 3: {} at the clean-sel prune + {} at the gate)",
        w,
        kept.len(),
        int_of(meta.get("tier_3_refused")),
        int_of(meta.get("tier_3_refused_at_clean_sel_prune")),
        int_of(meta.get("tier_3_refused_at_admission_gate")),
    ));
    let Some(dir) = a
        .opts
        .env("AGRV2K_TIER_SIDECAR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
    else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    let mut s = String::new();
    csv_row(&mut s, &SIDECAR_FIELDS);
    for row in &kept {
        let fields: Vec<&str> = SIDECAR_FIELDS
            .iter()
            .map(|f| row.get(*f).map_or("", String::as_str))
            .collect();
        csv_row(&mut s, &fields);
    }
    write(&dir, SIDECAR, &s)?;
    write(&dir, SIDECAR_META, &json_pretty_flat(&meta))?;
    a.print(format!(
        "AGRV2K arch: recorded {} tier-2 edge(s) in {SIDECAR}",
        kept.len()
    ));
    Ok(())
}

// ---------------------------------------------------------------- metadata

/// Re-encode a checked-in catalog CSV with `csv.DictWriter` (same columns).
fn rewrite_csv(path: &Path) -> Result<String> {
    let table = Table::read(path)?;
    let mut s = String::new();
    csv_row(&mut s, &table.header);
    for row in table.rows() {
        let fields: Vec<&str> = table.header.iter().map(|h| row.s(h)).collect();
        csv_row(&mut s, &fields);
    }
    Ok(s)
}

fn kv_csv(rows: &[(&str, String)]) -> String {
    let mut s = String::new();
    csv_row(&mut s, &["key", "value"]);
    for (k, v) in rows {
        csv_row(&mut s, &[*k, v.as_str()]);
    }
    s
}

/// `special_routes.emit_devdb_metadata`; returns `(class, enabled, catalog_sha256)`.
fn special_route_metadata(a: &Arch, out: &Path) -> Result<(String, String, String)> {
    let chipdb = &a.data.chipdb;
    let catalog = special_routes::load_catalog(chipdb)?;
    let marker = a.opts.env("AGRV2K_SHARED_CONTROL_GRAPH").unwrap_or("0");
    if marker != "0" && marker != "1" {
        bail!("AGRV2K_SHARED_CONTROL_GRAPH must be 0 or 1 (got '{marker}')");
    }
    let enabled = special_routes::expected_enabled(&a.opts);
    // _devdb_pips: the written dev_pips.csv is the graph identity.
    let raw = std::fs::read(out.join("dev_pips.csv")).context("reading dev_pips.csv")?;
    let graph_pips_sha256 = crate::py::sha256_hex(&raw);
    let mut names = HashSet::with_capacity(a.rec.pips.len());
    for p in &a.rec.pips {
        if p.name.is_empty()
            || p.src.is_empty()
            || p.dst.is_empty()
            || !names.insert(p.name.as_str())
        {
            bail!("uarch special-route graph has duplicate/empty PIP identity");
        }
        if p.name.len() != p.src.len() + 1 + p.dst.len()
            || !p.name.starts_with(&p.src)
            || !p.name.ends_with(&p.dst)
            || p.name.as_bytes()[p.src.len()] != b'.'
        {
            bail!("uarch special-route named PIP endpoint drift at {}", p.name);
        }
    }
    let catalog_edges: Vec<&(String, String)> =
        catalog.lanes.iter().flat_map(|l| &l.edges).collect();
    if enabled {
        let graph: HashSet<(&str, &str)> = a
            .rec
            .pips
            .iter()
            .map(|p| (p.src.as_str(), p.dst.as_str()))
            .collect();
        let mut missing: Vec<_> = catalog_edges
            .iter()
            .filter(|(s, d)| !graph.contains(&(s.as_str(), d.as_str())))
            .collect();
        missing.sort();
        if let Some((s, d)) = missing.first() {
            bail!("L48_LEFT_OUTPUT physical-I/O graph lacks catalog PIP {s} -> {d}");
        }
    }
    let wires: HashSet<&String> = catalog_edges.iter().flat_map(|(s, d)| [s, d]).collect();
    write(
        out,
        "dev_special_routes.csv",
        &rewrite_csv(&chipdb.join("special_routes_l48_left_output.csv"))?,
    )?;
    let enabled_s = if enabled { "1" } else { "0" }.to_string();
    let rows = [
        ("schema", "1".to_string()),
        ("class", "L48_LEFT_OUTPUT".into()),
        ("version", "1".into()),
        ("device", "AGRV2KL48".into()),
        ("package", "L48".into()),
        ("profile", "physical-io".into()),
        ("enabled", enabled_s.clone()),
        ("pip_count", catalog_edges.len().to_string()),
        ("wire_count", wires.len().to_string()),
        ("catalog_sha256", catalog.digest.clone()),
        ("graph_pip_count", a.rec.pips.len().to_string()),
        ("graph_pips_sha256", graph_pips_sha256),
        ("shared_control_graph", marker.to_string()),
    ];
    write(out, "dev_special_route_meta.csv", &kv_csv(&rows))?;
    Ok(("L48_LEFT_OUTPUT".into(), enabled_s, catalog.digest))
}

const ENTRY_TYPE: &str = "GCLK0_ENTRY";
const SLICE_LEAF_TYPE: &str = "GCLK0_SLICE_LEAF";
const BRAM_ROOT_TYPE: &str = "GCLK0_BRAM_ROOT";
const BRAM_BRANCH_TYPE: &str = "GCLK0_BRAM_BRANCH";
const WIRE_TYPE: &str = "GCLK0_SPINE";

fn clock_reject(reason: &str) -> anyhow::Error {
    anyhow::anyhow!("GCLK0 resources: {reason}")
}

/// `clock_resources._graph_topology`: `(topology_sha256, typed edge counts)`.
fn clock_topology(
    r: &Recorder,
    sites: clock_resources::BramSites,
) -> Result<(String, BTreeMap<&'static str, usize>)> {
    use clock_resources::{BRAM_BRANCH_EDGES, BRAM_ROOT_EDGE, SPINE};
    let wires: Vec<(&str, &str)> = r
        .wires
        .iter()
        .filter(|(name, kind, _, _)| kind == WIRE_TYPE || name == SPINE)
        .map(|(n, k, _, _)| (n.as_str(), k.as_str()))
        .collect();
    let clock_types = [
        ENTRY_TYPE,
        SLICE_LEAF_TYPE,
        BRAM_ROOT_TYPE,
        BRAM_BRANCH_TYPE,
    ];
    let pips: Vec<(&str, &str, &str)> = r
        .pips
        .iter()
        .filter(|p| clock_types.contains(&p.ty.as_str()) || p.ty.starts_with("GCLK0_"))
        .map(|p| (p.ty.as_str(), p.src.as_str(), p.dst.as_str()))
        .collect();
    if wires != [(SPINE, WIRE_TYPE)] {
        return Err(clock_reject(
            "generated graph must contain exactly one typed GCLK0 spine",
        ));
    }
    let mut typed: BTreeMap<&'static str, Vec<(&str, &str)>> =
        clock_types.iter().map(|t| (*t, Vec::new())).collect();
    for (kind, src, dst) in &pips {
        let Some(list) = clock_types
            .iter()
            .find(|t| *t == kind)
            .and_then(|t| typed.get_mut(t))
        else {
            return Err(clock_reject(&format!(
                "generated graph contains unsupported clock PIP type {kind}"
            )));
        };
        list.push((src, dst));
    }
    if typed[ENTRY_TYPE].len() != 46 {
        return Err(clock_reject(
            "generated graph must contain exactly 46 GCLK0 entries",
        ));
    }
    if typed[SLICE_LEAF_TYPE].len() != 2112 {
        return Err(clock_reject(
            "generated graph must contain exactly 2,112 slice leaves",
        ));
    }
    if typed[BRAM_ROOT_TYPE] != [BRAM_ROOT_EDGE] {
        return Err(clock_reject("generated graph has wrong GCLK0 BRAM root"));
    }
    let branches: HashSet<(&str, &str)> = typed[BRAM_BRANCH_TYPE].iter().copied().collect();
    let expected_owned: Vec<(String, String)> = if sites != clock_resources::BramSites::Y4 {
        sites
            .rows()
            .iter()
            .copied()
            .flat_map(clock_resources::bram_site_branches)
            .collect()
    } else {
        BRAM_BRANCH_EDGES
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    let expected: HashSet<(&str, &str)> = expected_owned
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    if branches != expected || typed[BRAM_BRANCH_TYPE].len() != expected_owned.len() {
        return Err(clock_reject(
            "generated graph has wrong GCLK0 BRAM branches",
        ));
    }
    if typed[ENTRY_TYPE].iter().any(|(_, d)| *d != SPINE) {
        return Err(clock_reject(
            "a GCLK0 entry does not terminate at the spine",
        ));
    }
    if typed[ENTRY_TYPE].iter().collect::<HashSet<_>>().len() != 46 {
        return Err(clock_reject(
            "generated graph contains duplicate GCLK0 entries",
        ));
    }
    let leaf = regex::Regex::new(r"^X(\d+)Y(\d+)_ClkMUX(\d{2})$").unwrap();
    let mut leaves = HashSet::new();
    let mut tile_sites: BTreeMap<(i64, i64), HashSet<i64>> = BTreeMap::new();
    for (src, dst) in &typed[SLICE_LEAF_TYPE] {
        let caps = leaf.captures(dst);
        let ok = *src == SPINE
            && caps
                .as_ref()
                .is_some_and(|c| c[3].parse::<i64>().is_ok_and(|z| z < 16));
        if !ok {
            return Err(clock_reject(&format!(
                "generated graph contains malformed slice leaf {src} -> {dst}"
            )));
        }
        if !leaves.insert(*dst) {
            return Err(clock_reject(&format!(
                "generated graph contains duplicate slice leaf {dst}"
            )));
        }
        let c = caps.unwrap();
        tile_sites
            .entry((c[1].parse()?, c[2].parse()?))
            .or_default()
            .insert(c[3].parse()?);
    }
    if tile_sites.len() != 132 || tile_sites.values().any(|s| s.len() != 16) {
        return Err(clock_reject(
            "slice leaves are not exact 132-by-16 tile/site coverage",
        ));
    }
    let mut records: Vec<[&str; 4]> = vec![["wire", WIRE_TYPE, SPINE, ""]];
    records.extend(pips.iter().map(|(k, s, d)| ["pip", k, s, d]));
    records.sort();
    let canonical: String = records.iter().map(|r| r.join("\t") + "\n").collect();
    let counts = typed.iter().map(|(k, v)| (*k, v.len())).collect();
    Ok((crate::py::sha256_hex(canonical.as_bytes()), counts))
}

/// `clock_resources.emit_devdb_metadata`; returns `(class, source_catalog_sha256, topology_sha256)`.
fn clock_metadata(a: &Arch, out: &Path) -> Result<(String, String, String)> {
    let chipdb = &a.data.chipdb;
    let pin0 =
        crate::validate::clock_resources::pin_clock0_enabled(a.opts.env("AGRV2K_PIN_CLOCK0"))?;
    let catalog = clock_resources::load_source_catalog_for(chipdb, pin0)?;
    let (topology, counts) = clock_topology(&a.rec, clock_resources::BramSites::options(&a.opts))?;
    if topology != clock_resources::BramSites::options(&a.opts).digest() {
        return Err(clock_reject(
            "generated graph topology is not the reviewed N5.7A authority",
        ));
    }
    write(
        out,
        "dev_clock_sources.csv",
        &rewrite_csv(&chipdb.join(if pin0 {
            clock_resources::PIN0_SOURCE_CATALOG_NAME
        } else {
            "clock_source_profiles_l48.csv"
        }))?,
    )?;
    let rows = [
        ("schema", "1".to_string()),
        ("class", "GCLK0".into()),
        ("version", "1".into()),
        ("device", "AGRV2KL48".into()),
        ("package", "L48".into()),
        ("spine", "GCLK0".into()),
        ("wire_type", WIRE_TYPE.into()),
        ("entry_type", ENTRY_TYPE.into()),
        ("slice_leaf_type", SLICE_LEAF_TYPE.into()),
        ("bram_root_type", BRAM_ROOT_TYPE.into()),
        ("bram_branch_type", BRAM_BRANCH_TYPE.into()),
        ("source_count", catalog.profiles.len().to_string()),
        (
            "admitted_source_count",
            catalog
                .profiles
                .iter()
                .filter(|p| p.admitted)
                .count()
                .to_string(),
        ),
        ("entry_count", counts[ENTRY_TYPE].to_string()),
        ("slice_leaf_count", counts[SLICE_LEAF_TYPE].to_string()),
        ("bram_root_count", counts[BRAM_ROOT_TYPE].to_string()),
        ("bram_branch_count", counts[BRAM_BRANCH_TYPE].to_string()),
        ("source_catalog_sha256", catalog.digest.clone()),
        ("topology_sha256", topology.clone()),
    ];
    write(out, "dev_clock_meta.csv", &kv_csv(&rows))?;
    Ok(("GCLK0".into(), catalog.digest, topology))
}

/// Special-route and clock metadata, then `dev_meta.csv`. Returns the
/// `agrv2k_env` summary.
pub fn write_metadata(a: &mut Arch, out: &Path) -> Result<String> {
    let (sr_class, sr_enabled, sr_digest) = special_route_metadata(a, out)?;
    let (clock_class, clock_digest, topology) = clock_metadata(a, out)?;
    let env_summary = super::registry::env_summary(&a.opts);
    let r = &a.rec;
    let rows = [
        ("lutk", r.lutk.map_or(String::new(), |k| k.to_string())),
        ("n_wires", r.wires.len().to_string()),
        ("n_bels", r.bels.len().to_string()),
        ("n_belpins", r.belpins.len().to_string()),
        ("n_pips", r.pips.len().to_string()),
        ("agrv2k_env", env_summary.clone()),
        (
            "agrv2k_env_sha256",
            super::registry::digest(&a.opts, "arch"),
        ),
        ("special_route_class", sr_class),
        ("special_route_enabled", sr_enabled),
        ("special_route_catalog_sha256", sr_digest),
        ("clock_class", clock_class),
        ("clock_source_catalog_sha256", clock_digest),
        ("clock_topology_sha256", topology),
    ];
    write(out, "dev_meta.csv", &kv_csv(&rows))?;
    Ok(env_summary)
}

// ---------------------------------------------------------------- cache manifest

/// Runtime-only tables the C++ packer reads from the devdb (`cli.runtime_assets`).
pub const RUNTIME_ASSETS: [&str; 19] = [
    "carry_qualified_sites.csv",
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
    "congestion_marginal_edges.csv",
];

/// Environment names `cli` leaves out of the cache context.
const IGNORED_CACHE_ENV: [&str; 13] = [
    "AGRV2K_DEVDB",
    "AGRV2K_OSS",
    "AGRV2K_UARCH_NEXTPNR",
    "AGRV2K_UARCH_NEXTPNR_RUNTIME",
    "AGRV2K_BASELINE",
    "AGRV2K_PCF_JSON",
    "AGRV2K_PIN",
    "AGRV2K_PIN_CELLS",
    "AGRV2K_SYSCLK",
    "AGRV2K_HSE",
    "AGRV2K_SRAM_STUB",
    "AGRV2K_BRAM_TMUX9_SOURCE_PROFILE",
    "AGRV2K_HW_CARRY",
];

/// `cli`'s `emit_context`: the emit `--env` list, the build environment's
/// `AGRV2K_*` items (in the build's order) except the ignored ones, the
/// shared-control graph flags, the runtime-asset digests and the blacklist
/// file digest.
pub fn emit_context(
    emit_env: &[String],
    env: &[(String, String)],
    native_enable: bool,
    async_clear: bool,
    chipdb: &Path,
) -> Result<Vec<String>> {
    let mut lines: Vec<String> = emit_env.to_vec();
    for (k, v) in env {
        if k.starts_with("AGRV2K_") && !IGNORED_CACHE_ENV.contains(&k.as_str()) {
            lines.push(format!("{k}={v}"));
        }
    }
    lines.push(format!(
        "AGRV2K_SHARED_CONTROL_GRAPH={}",
        native_enable as i32
    ));
    lines.push(format!(
        "AGRV2K_SHARED_CONTROL_ASYNC_CLEAR={}",
        async_clear as i32
    ));
    for asset in RUNTIME_ASSETS {
        let path = chipdb.join(asset);
        if path.exists() {
            lines.push(format!(
                "{asset}_SHA256={}",
                crate::py::sha256_hex(&std::fs::read(&path)?)
            ));
        }
    }
    if let Some((_, file)) = env
        .iter()
        .rev()
        .find(|(k, _)| k == "AGRV2K_EDGE_BLACKLIST_FILE")
        && !file.is_empty()
    {
        let raw = std::fs::read(file)
            .with_context(|| format!("cannot read AGRV2K_EDGE_BLACKLIST_FILE {file}"))?;
        lines.push(format!(
            "AGRV2K_EDGE_BLACKLIST_FILE_SHA256={}",
            crate::py::sha256_hex(&raw)
        ));
    }
    Ok(lines)
}

/// `os.path.abspath` (lexical).
fn abspath(p: &Path) -> PathBuf {
    let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// `os.path.relpath(path, start)` for absolute normalized paths.
fn relpath(path: &Path, start: &Path) -> String {
    let p: Vec<_> = path.components().collect();
    let s: Vec<_> = start.components().collect();
    let common = p.iter().zip(&s).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".into(); s.len() - common];
    parts.extend(
        p[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

/// `os.walk` file list (symlinked directories are listed but not entered).
fn walk(root: &Path, files: &mut Vec<(PathBuf, bool)>, skip_pycache: bool) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let is_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
        if is_dir {
            let link = entry.file_type().is_ok_and(|t| t.is_symlink());
            if !link && !(skip_pycache && name == "__pycache__") {
                walk(&path, files, skip_pycache);
            }
        } else {
            files.push((path, false));
        }
    }
}

/// The device database's cache key: every file of the engine data and the
/// chipdb (by path relative to `engine` and content), and the emit context.
pub fn fingerprint(engine: &Path, chipdb: &Path, emit_context: &[String]) -> Result<String> {
    use sha2::{Digest, Sha256};
    let engine_root = abspath(engine);
    let mut files = Vec::new();
    walk(&engine_root, &mut files, true);
    walk(&abspath(chipdb), &mut files, false);
    let mut sorted: Vec<(String, PathBuf)> = files
        .into_iter()
        .map(|(p, _)| abspath(&p))
        .map(|p| (p.to_string_lossy().into_owned(), p))
        .collect();
    sorted.sort();
    sorted.dedup();
    let mut digest = Sha256::new();
    for (_, path) in &sorted {
        digest.update(relpath(path, &engine_root).as_bytes());
        digest.update(b"\0");
        digest.update(std::fs::read(path).with_context(|| format!("reading {}", path.display()))?);
    }
    let mut ctx = emit_context.to_vec();
    ctx.sort();
    let json = crate::validate::pyjson::dumps_sorted(&Value::Array(
        ctx.into_iter().map(Value::String).collect(),
    ));
    digest.update(json.as_bytes());
    Ok(digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// What `cli` does after a successful emit: copy the runtime assets into the
/// devdb and write `.source_sha256` / `.source_context`. Returns the
/// fingerprint.
pub fn write_manifest(
    out: &Path,
    engine: &Path,
    chipdb: &Path,
    emit_context: &[String],
) -> Result<String> {
    let fp = fingerprint(engine, chipdb, emit_context)?;
    for asset in RUNTIME_ASSETS {
        let src = chipdb.join(asset);
        if src.exists() {
            std::fs::copy(&src, out.join(asset)).with_context(|| format!("copying {asset}"))?;
        }
    }
    write(out, ".source_sha256", &format!("{fp}\n"))?;
    write(out, ".source_context", &(emit_context.join("\n") + "\n"))?;
    Ok(fp)
}

/// An [`Arch`] with no graph yet (development aids).
pub fn bare_arch(opts: crate::options::Options, data_root: &Path) -> Result<Arch> {
    let chipdb = opts.raw("AGRV2K_DATA").map(str::to_string);
    let data = crate::data::Data::new(data_root, chipdb.as_deref());
    let dev = super::device::Device::get(
        opts.raw("AGRV2K_DEVICE").unwrap_or("AGRV2KL48"),
        &data.chipdb,
    )?;
    Ok(Arch {
        opts,
        data,
        dev,
        rec: Recorder::default(),
        log: Vec::new(),
        wires: Default::default(),
        wire_count: 0,
        tile_types: Default::default(),
        tile_res: Default::default(),
        clock_wires: Vec::new(),
        slice_bels: Default::default(),
        io: Default::default(),
        routing: Default::default(),
        seen_pips: Default::default(),
        mcu: Default::default(),
        control: Default::default(),
    })
}

/// Development aid: rewrite the tables and metadata of an existing devdb
/// `tables` (its `dev_{wires,bels,belpins,pips}.csv`) into `out` under `opts`.
pub fn remeta(
    opts: crate::options::Options,
    data_root: &Path,
    tables: &Path,
    out: &Path,
) -> Result<String> {
    std::fs::create_dir_all(out)?;
    let mut a = bare_arch(opts, data_root)?;
    a.rec = load_tables(tables)?;
    write_tables(&a, out)?;
    write_metadata(&mut a, out)
}
