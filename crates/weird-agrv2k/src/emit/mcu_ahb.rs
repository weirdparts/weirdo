//! `features/mcu_ahb.py` `add_architecture` and `add_bels`: the MCU edge,
//! AHB corridors and the MCU boundary bels.

use super::routing::EdgeRow;
use super::{Arch, fam, wire_name};
use crate::csv::Table;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

/// What the MCU features put in `shared` (`bit_entry`, `bit_exit`,
/// `mcu_pip_count`).
#[derive(Default)]
pub struct McuShared {
    /// bit -> fabric-entry wire the MCU drives (bel output).
    pub bit_entry: IndexMap<i64, String>,
    /// bit -> fabric-exit wire that feeds the MCU (bel input).
    pub bit_exit: IndexMap<i64, String>,
    pub mcu_pip_count: usize,
}

static DST_XY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^X(\d+)Y(\d+)_").unwrap());
static HRDATA_GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^mcu_slave_ahb_hrdata\d+_\d+_paths\.csv$").unwrap());
static HRDATA_LANE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^slave_ahb_hrdata\[(\d+)\]$").unwrap());

/// `re.match(r"X(\d+)Y(\d+)_", wire)` -> `(x, y)`.
pub(super) fn dst_xy(wire: &str) -> Option<(i64, i64)> {
    let c = DST_XY.captures(wire)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// `wire.rsplit("_", 1)[-1]`.
pub(super) fn last_part(wire: &str) -> &str {
    wire.rsplit('_').next().unwrap_or(wire)
}

/// `", ".join(repr(s))` inside `[...]`: a Python list of strings.
pub(super) fn py_str_list<S: AsRef<str>>(items: &[S]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|s| crate::logic::pyval::repr_str(s.as_ref()))
        .collect();
    format!("[{}]", parts.join(", "))
}

pub(super) fn table(a: &Arch, name: &str) -> Result<Option<Rc<Table>>> {
    let path = a.data.chipdb.join(name);
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(a.data.table(&path)?))
}

/// Per-call state of `add_architecture` (`_ban_skipped`, `n_mpip`).
struct St {
    ban_skipped: Vec<String>,
    n_mpip: usize,
}

impl St {
    /// `_add_pip`: refuse a banned hop, else record it. The caller marks the
    /// name seen either way.
    fn add_pip(
        &mut self,
        a: &mut Arch,
        name: &str,
        ty: &str,
        src: &str,
        dst: &str,
        delay: f64,
        loc: (i64, i64, i64),
    ) {
        if a.routing.is_blacklisted_wires(src, dst) {
            self.ban_skipped.push(name.to_string());
            return;
        }
        a.rec.add_pip(name, ty, src, dst, delay, Some(loc));
    }

    /// The common `src_wire,dst_wire` hop body: returns false for a skipped
    /// row (endpoint absent or unparseable destination).
    fn path_hop(&mut self, a: &mut Arch, src: &str, dst: &str, ty: &str) -> bool {
        let dm = dst_xy(dst);
        if !a.wires.contains(src) || !a.wires.contains(dst) || dm.is_none() {
            return false;
        }
        let (x, y) = dm.unwrap();
        let nm = format!("{src}.{dst}");
        if !a.seen_pips.contains(&nm) {
            let delay = a.routing.wire_delay(last_part(src));
            self.add_pip(a, &nm, ty, src, dst, delay, (x, y, 0));
            a.seen_pips.insert(nm);
            self.n_mpip += 1;
        }
        true
    }

    /// The `(src, edge)`, `(edge, sink)` lane body located at the edge tile.
    fn lane_hops(&mut self, a: &mut Arch, src: &str, edge: &str, sink: &str, loc: (i64, i64)) {
        for (s, d) in [(src, edge), (edge, sink)] {
            let nm = format!("{s}.{d}");
            if !a.seen_pips.contains(&nm) {
                let delay = a.routing.wire_delay(last_part(s));
                self.add_pip(a, &nm, "MCUEDGE", s, d, delay, (loc.0, loc.1, 0));
                a.seen_pips.insert(nm);
                self.n_mpip += 1;
            }
        }
    }

    /// An entry lane with an optional zero-config `next_res` hop. Returns the
    /// entry wire, or `None` for a skipped row.
    fn entry_lane(&mut self, a: &mut Arch, r: &crate::csv::Row) -> Result<Option<String>> {
        let (ex, ey, eres) = (r.req("entry_x")?, r.req("entry_y")?, r.req("entry_res")?);
        let entry = wire_name(ex, ey, eres);
        if !a.wires.contains(&entry) {
            return Ok(None);
        }
        let next_res = r.s("next_res");
        if !next_res.is_empty() {
            let next = wire_name(ex, ey, next_res);
            if !a.wires.contains(&next) {
                return Ok(None);
            }
            let nm = format!("{entry}.{next}");
            if !a.seen_pips.contains(&nm) {
                let delay = a.routing.wire_delay(eres);
                let loc = (crate::py::int(ex)?, crate::py::int(ey)?, 0);
                self.add_pip(a, &nm, "MCUEDGE", &entry, &next, delay, loc);
                a.seen_pips.insert(nm);
                self.n_mpip += 1;
            }
        }
        Ok(Some(entry))
    }
}

/// Load a `src_wire,dst_wire` path table, optionally skipping `_alta_slice`
/// logical arcs. Returns `(loaded, skipped)`, or `None` if the file is absent.
fn simple_paths(
    a: &mut Arch,
    st: &mut St,
    name: &str,
    ty: &str,
    skip_slice: bool,
) -> Result<Option<(usize, usize)>> {
    let Some(t) = table(a, name)? else {
        return Ok(None);
    };
    let (mut n, mut skip) = (0, 0);
    for r in t.rows() {
        let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
        if skip_slice && (src.contains("_alta_slice") || dst.contains("_alta_slice")) {
            continue;
        }
        if st.path_hop(a, src, dst, ty) {
            n += 1;
        } else {
            skip += 1;
        }
    }
    Ok(Some((n, skip)))
}

pub fn add_architecture(a: &mut Arch) -> Result<usize> {
    let mut st = St {
        ban_skipped: Vec::new(),
        n_mpip: 0,
    };
    let mut bit_entry: IndexMap<i64, String> = IndexMap::new();
    let mut bit_exit: IndexMap<i64, String> = IndexMap::new();

    // ---- 5. MCU-edge routing pips ----
    let mut m_skip = 0;
    if let Some(t) = table(a, "pips_mcuedge_routing.csv")? {
        for r in t.rows() {
            let row = EdgeRow {
                src_res: r.req("src_res")?,
                src_x: r.req("src_x")?,
                src_y: r.req("src_y")?,
                dst_res: r.req("dst_res")?,
                dst_x: r.req("dst_x")?,
                dst_y: r.req("dst_y")?,
            };
            if a.routing.outside_bram_corridor(&row) {
                m_skip += 1;
                continue;
            }
            if a.routing.edge_blacklist_nonempty() && a.routing.is_blacklisted(&row) {
                m_skip += 1;
                continue;
            }
            if r.get("bit").unwrap_or("").trim().is_empty() {
                bail!(
                    "pips_mcuedge_routing.csv: row {} -> {} has no `bit`; defaulting it to 0 aliases unrelated MCU-edge signals onto GPIO bit 0, last row winning",
                    row.src_res,
                    row.dst_res
                );
            }
            let bit = crate::py::int(r.req("bit")?)?;
            let s_is_mcu = row.src_res.starts_with("alta_rv");
            let t_is_mcu = row.dst_res.starts_with("alta_rv");
            let s = wire_name(row.src_x, row.src_y, row.src_res);
            let t_ = wire_name(row.dst_x, row.dst_y, row.dst_res);
            if s_is_mcu {
                if !a.wires.contains(&t_) {
                    bail!(
                        "pips_mcuedge_routing.csv: MCU-edge entry wire {t_} for bit {bit} is not in wires.csv; dropping it silently changes the MCU bel type for that bit"
                    );
                }
                bit_entry.insert(bit, t_);
                continue;
            }
            if t_is_mcu {
                if !a.wires.contains(&s) {
                    bail!(
                        "pips_mcuedge_routing.csv: MCU-edge exit wire {s} for bit {bit} is not in wires.csv; dropping it silently changes the MCU bel type for that bit"
                    );
                }
                bit_exit.insert(bit, s);
                continue;
            }
            if !a.wires.contains(&s) || !a.wires.contains(&t_) {
                m_skip += 1;
                continue;
            }
            let nm = format!("{s}.{t_}");
            if a.seen_pips.contains(&nm) {
                continue;
            }
            let delay = a.routing.wire_delay(row.src_res);
            let loc = (crate::py::int(row.dst_x)?, crate::py::int(row.dst_y)?, 0);
            st.add_pip(a, &nm, "MCUEDGE", &s, &t_, delay, loc);
            a.seen_pips.insert(nm);
            st.n_mpip += 1;
        }
        let both: BTreeSet<i64> = bit_entry
            .keys()
            .filter(|b| bit_exit.contains_key(*b))
            .copied()
            .collect();
        let bits: Vec<String> = both.iter().map(|b| b.to_string()).collect();
        a.print(format!(
            "AGRV2K arch: added {} MCU-edge pips ({m_skip} skipped); bits=[{}]",
            st.n_mpip,
            bits.join(", ")
        ));
    }

    // hrdata lanes, then the response controls: src -> edge -> sink.
    for (name, label) in [
        (
            "mcu_hrdata_lanes.csv",
            "AGRV2K arch: loaded {n}/32 exact AHB hrdata lane(s) ({skip} skipped)",
        ),
        (
            "mcu_ahb_response_controls.csv",
            "AGRV2K arch: loaded {n}/2 exact AHB response control lane(s) ({skip} skipped)",
        ),
    ] {
        if let Some(t) = table(a, name)? {
            let (mut n, mut skip) = (0, 0);
            for r in t.rows() {
                let bit = crate::py::int(r.req("bel_bit")?)?;
                let src = wire_name(r.req("src_x")?, r.req("src_y")?, r.req("src_res")?);
                let edge = wire_name(r.req("edge_x")?, r.req("edge_y")?, r.req("edge_res")?);
                let sink = wire_name(0, 5, r.req("sink_res")?);
                if !a.wires.contains(&src) || !a.wires.contains(&edge) || !a.wires.contains(&sink) {
                    skip += 1;
                    continue;
                }
                let loc = (
                    crate::py::int(r.req("edge_x")?)?,
                    crate::py::int(r.req("edge_y")?)?,
                );
                st.lane_hops(a, &src, &edge, &sink, loc);
                bit_exit.insert(bit, sink);
                n += 1;
            }
            a.print(
                label
                    .replace("{n}", &n.to_string())
                    .replace("{skip}", &skip.to_string()),
            );
        }
    }

    // hwdata lanes, then request controls: entry roots.
    for (name, label) in [
        (
            "mcu_hwdata_lanes.csv",
            "AGRV2K arch: loaded {n}/32 exact AHB hwdata lane(s) ({skip} skipped)",
        ),
        (
            "mcu_ahb_request_controls.csv",
            "AGRV2K arch: loaded {n}/10 exact AHB request control lane(s) ({skip} skipped)",
        ),
    ] {
        if let Some(t) = table(a, name)? {
            let (mut n, mut skip) = (0, 0);
            for r in t.rows() {
                let bit = crate::py::int(r.req("bel_bit")?)?;
                match st.entry_lane(a, &r)? {
                    Some(entry) => {
                        bit_entry.insert(bit, entry);
                        n += 1;
                    }
                    None => skip += 1,
                }
            }
            a.print(
                label
                    .replace("{n}", &n.to_string())
                    .replace("{skip}", &skip.to_string()),
            );
        }
    }

    // Control oracle hops.
    let mut control_names = vec![
        "mcu_ahb_control_oracle_paths.csv",
        "mcu_hwrite_hwdata1_hburst2_paths.csv",
        "mcu_ahb_write_qualifier_paths.csv",
        "mcu_ahb_write_qualifier_slice1_paths.csv",
        "mcu_ahb_pipelined_token_paths.csv",
        "mcu_ahb_pipelined_internal_paths.csv",
        "mcu_ahb_pipelined_wait_paths.csv",
        "mcu_hwdata0_logic_paths.csv",
        "mcu_hwdata0_storage_paths.csv",
        "mcu_hwdata1_logic_paths.csv",
        "mcu_hwdata2_logic_paths.csv",
        "mcu_hwdata3_logic_paths.csv",
        "mcu_hwdata4_logic_paths.csv",
        "mcu_hwdata5_logic_paths.csv",
        "mcu_scratch3_final_paths.csv",
        "mcu_scratch4_final_paths.csv",
        "mcu_scratch5_final_paths.csv",
        "mcu_scratch2_hrdata1_paths.csv",
        "mcu_scratch2_internal_paths.csv",
        "mcu_hrdata2_x15y12_s2_paths.csv",
        "mcu_hwdata7_logic_paths.csv",
    ];
    if a.opts.env_set("AGRV2K_SCRATCH3_EXPERIMENT") {
        control_names.push("mcu_scratch3_internal_candidate_paths.csv");
    }
    if a.opts.env_set("AGRV2K_PIPELINED_APPLY_EXPERIMENT") {
        control_names.push("mcu_ahb_pipelined_apply_candidate_paths.csv");
    }
    let (mut n, mut skip) = (0, 0);
    for name in control_names {
        if let Some((dn, ds)) = simple_paths(a, &mut st, name, "MCUEDGE", true)? {
            n += dn;
            skip += ds;
        }
    }
    a.print(format!(
        "AGRV2K arch: loaded {n} AHB control oracle hop(s) ({skip} skipped)"
    ));

    // HADDR source lanes.
    let (mut n, mut skip) = (0, 0);
    for name in ["mcu_haddr_lanes.csv", "mcu_haddr_missing_lanes.csv"] {
        let Some(t) = table(a, name)? else { continue };
        for r in t.rows() {
            match st.entry_lane(a, &r)? {
                Some(entry) => {
                    bit_entry.insert(crate::py::int(r.req("bel_bit")?)?, entry);
                    n += 1;
                }
                None => skip += 1,
            }
        }
    }
    a.print(format!(
        "AGRV2K arch: loaded {n}/32 exact AHB haddr source lane(s) ({skip} skipped)"
    ));

    // Request-control corridors.
    let (mut n, mut skip) = (0, 0);
    for name in [
        "mcu_haddr_missing_paths.csv",
        "mcu_haddr5_logic_paths.csv",
        "mcu_haddr_region_logic_paths.csv",
        "mcu_haddr3_logic_paths.csv",
        "mcu_haddr2_logic_paths.csv",
        "mcu_hsize1_logic_paths.csv",
    ] {
        if let Some((dn, ds)) = simple_paths(a, &mut st, name, "MCUEDGE", true)? {
            n += dn;
            skip += ds;
        }
    }
    a.print(format!(
        "AGRV2K arch: loaded {n} qualified request-control oracle hop(s) ({skip} skipped)"
    ));

    // Complete simultaneous vendor corridors, gated on encodable BBMUXW exits.
    let mut encodable_exits: HashSet<String> = HashSet::new();
    for name in [
        "mcu_haddr_missing_exit_pairs.csv",
        "mcu_ahb_control_exit_pairs.csv",
        "mcu_haddr_full_exit_pairs.csv",
    ] {
        let Some(t) = table(a, name)? else { continue };
        for r in t.rows() {
            encodable_exits.insert(format!(
                "X{}Y{}_{}.X{}Y{}_{}",
                r.req("src_x")?,
                r.req("src_y")?,
                r.req("src_res")?,
                r.req("edge_x")?,
                r.req("edge_y")?,
                r.req("edge_res")?
            ));
        }
    }
    for name in [
        "mcu_ahb32_pip_cfg.csv",
        "mcu_haddr_full_pip_cfg.csv",
        "mcu_ahb_control_pip_cfg.csv",
        "mcu_haddr_missing_pip_cfg.csv",
        "mcu_haddr5_logic_pip_cfg.csv",
        "mcu_haddr_region_logic_pip_cfg.csv",
        "mcu_haddr3_logic_pip_cfg.csv",
        "mcu_hsize1_logic_pip_cfg.csv",
    ] {
        let Some(t) = table(a, name)? else { continue };
        for r in t.rows() {
            encodable_exits.insert(format!("{}.{}", r.req("src_wire")?, r.req("dst_wire")?));
        }
    }
    for (name, evidence) in [
        ("mcu_ahb32_corridors.csv", "ahbrwide32"),
        ("mcu_haddr_full_corridors.csv", "haddr-full"),
    ] {
        let Some(t) = table(a, name)? else { continue };
        let (mut n, mut skip) = (0, 0);
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            if src.contains("_alta_slice") || dst.contains("_alta_slice") {
                continue;
            }
            if !a.wires.contains(src) || !a.wires.contains(dst) || dst_xy(dst).is_none() {
                skip += 1;
                continue;
            }
            let after = dst.split_once('_').map_or("", |(_, rest)| rest);
            let head: String = after.chars().take(6).collect();
            if dst.contains("_BBMUX")
                && head == "BBMUXW"
                && !encodable_exits.contains(&format!("{src}.{dst}"))
            {
                skip += 1;
                continue;
            }
            st.path_hop(a, src, dst, "MCUEDGE");
            n += 1;
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} {evidence} corridor hop(s) ({skip} skipped)"
        ));
    }

    // x9 HADDR-to-BRAM ingress.
    if let Some(t) = table(a, "bram_x9_haddr_paths.csv")? {
        let (mut n, mut skip) = (0, 0);
        let full = a.opts.enabled("AGRV2K_X9_FULL_ADDRESS");
        for r in t.rows() {
            if crate::py::int(r.req("logical_bit")?)? > 5 && !full {
                continue;
            }
            if st.path_hop(a, r.req("src_wire")?, r.req("dst_wire")?, "BRAMX9") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} x9 HADDR-to-BRAM hop(s) ({skip} skipped)"
        ));
    }
    if let Some((n, skip)) = simple_paths(a, &mut st, "bram_x9_data5_paths.csv", "BRAMX9", false)? {
        a.print(format!(
            "AGRV2K arch: loaded {n} x9 data5 egress hop(s) ({skip} skipped)"
        ));
    }
    if let Some((n, skip)) = simple_paths(
        a,
        &mut st,
        "bram_x9_data4_simultaneous_paths.csv",
        "BRAMX9",
        false,
    )? {
        a.print(format!(
            "AGRV2K arch: loaded {n} simultaneous x9 data4 egress hop(s) ({skip} skipped)"
        ));
    }
    if a.opts.env_set("AGRV2K_X9_Q5_ALT_EXPERIMENT") {
        simple_paths(
            a,
            &mut st,
            "bram_x9_data5_alt_candidate_paths.csv",
            "BRAMX9",
            false,
        )?;
    }

    // Reset source and stop observation: a path whose first source is a root.
    for (name, bit, label) in [
        ("mcu_resetn_fabric_path.csv", 120, "reset-to-fabric"),
        ("mcu_stop_path.csv", 258, "stop-observation"),
    ] {
        let Some(t) = table(a, name)? else { continue };
        let (mut n, mut skip) = (0, 0);
        let mut root: Option<String> = None;
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            if root.is_none() {
                root = Some(src.to_string());
            }
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        match root {
            Some(root) if a.wires.contains(&root) => {
                bit_entry.insert(bit, root);
            }
            _ => skip += 1,
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} {label} hop(s) ({skip} skipped)"
        ));
    }

    a.mcu.bit_entry = bit_entry;
    a.mcu.bit_exit = bit_exit;
    a.mcu.mcu_pip_count = st.n_mpip;
    super::mcu_gpio::add_architecture(a)?;
    st.n_mpip = a.mcu.mcu_pip_count;
    let mut bit_entry = std::mem::take(&mut a.mcu.bit_entry);
    let mut bit_exit = std::mem::take(&mut a.mcu.bit_exit);

    // Read-only analog hard-block routes.
    for (csv_name, root_wire, exit_wire, ty, port, label, z) in [
        (
            "analog_adc0_db0_path.csv",
            "X22Y7_ADCDBSOURCE00",
            "X22Y7_InputMUX100",
            "AGRV2K_ADC0_DB0",
            "DB",
            "ADC0 DB0",
            0,
        ),
        (
            "analog_adc0_eoc_path.csv",
            "X22Y7_ADCEOCSOURCE00",
            "X22Y7_BufMUX100",
            "AGRV2K_ADC0_EOC",
            "EOC",
            "ADC0 EOC",
            1,
        ),
        (
            "analog_adc0_db1_path.csv",
            "X22Y7_ADCDBSOURCE01",
            "X22Y7_InputMUX101",
            "AGRV2K_ADC0_DB1",
            "DB",
            "ADC0 DB1",
            2,
        ),
    ] {
        let Some(t) = table(a, csv_name)? else {
            continue;
        };
        for w in [root_wire, exit_wire] {
            if !a.wires.contains(w) {
                a.rec.add_wire(w, fam(last_part(w)), 22, 7);
                a.wires.insert(w.to_string());
                a.wire_count += 1;
            }
        }
        let (mut n, mut skip) = (0, 0);
        let mut path_root: Option<String> = None;
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            if path_root.is_none() {
                path_root = Some(src.to_string());
            }
            if st.path_hop(a, src, dst, "ANALOG") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        match path_root {
            Some(root) if root == root_wire && a.wires.contains(&root) => {
                let bel = format!("X22Y7_{ty}00");
                a.rec.add_bel(&bel, ty, 22, 7, z);
                a.rec.add_bel_output(&bel, port, root);
            }
            _ => skip += 1,
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} {label} hop(s) ({skip} skipped)"
        ));
    }

    // Fabric-to-core local interrupts.
    for bit in 0..4i64 {
        let Some(t) = table(a, &format!("mcu_local_int{bit}_path.csv"))? else {
            continue;
        };
        let (mut n, mut skip) = (0, 0);
        let mut sink: Option<String> = None;
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            sink = Some(dst.to_string());
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        match sink {
            Some(s) if a.wires.contains(&s) => {
                bit_exit.insert(121 + bit, s);
            }
            _ => skip += 1,
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} local_int[{bit}] hop(s) ({skip} skipped)"
        ));
    }

    // Fabric-master response inputs.
    let response_bits: [(&str, i64); 3] = [
        ("slave_ahb_hreadyout", 125),
        ("slave_ahb_hresp", 126),
        ("slave_ahb_hrdata[0]", 127),
    ];
    if let Some(t) = table(a, "mcu_slave_ahb_response_paths.csv")? {
        let (mut n, mut skip) = (0, 0);
        let mut roots: IndexMap<String, String> = IndexMap::new();
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            if crate::py::int(r.req("step")?)? == 0 {
                roots.insert(r.req("signal")?.to_string(), src.to_string());
            }
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        for (signal, bit) in response_bits {
            match roots.get(signal) {
                Some(root) if a.wires.contains(root) => {
                    bit_entry.insert(bit, root.clone());
                }
                _ => skip += 1,
            }
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} fabric-master response hop(s) ({skip} skipped)"
        ));
    }

    // Bounded four-lane HRDATA groups.
    let grouped = "mcu_slave_ahb_hrdata_grouped_full_paths.csv";
    let hrdata_csvs: Vec<String> = if a.data.chipdb.join(grouped).exists() {
        vec![grouped.to_string()]
    } else {
        let mut names: Vec<String> = std::fs::read_dir(&a.data.chipdb)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| HRDATA_GROUP.is_match(n))
            .collect();
        names.sort();
        names
    };
    let (mut n, mut skip) = (0, 0);
    let mut hrdata_roots: IndexMap<String, String> = IndexMap::new();
    for name in &hrdata_csvs {
        let t = a.data.table(&a.data.chipdb.join(name))?;
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            if crate::py::int(r.req("step")?)? == 0 {
                hrdata_roots.insert(r.req("signal")?.to_string(), src.to_string());
            }
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
    }
    for (signal, root) in &hrdata_roots {
        match HRDATA_LANE.captures(signal) {
            Some(c) if a.wires.contains(root) => {
                bit_entry.insert(133 + crate::py::int(&c[1])?, root.clone());
            }
            _ => skip += 1,
        }
    }
    if !hrdata_csvs.is_empty() {
        a.print(format!(
            "AGRV2K arch: loaded {n} bounded fabric-master HRDATA hop(s) ({skip} skipped)"
        ));
    }

    // Fabric-master request qualifiers.
    let request_bits: [(&str, i64); 11] = [
        ("slave_ahb_hsel", 165),
        ("slave_ahb_hready", 166),
        ("slave_ahb_htrans[0]", 167),
        ("slave_ahb_htrans[1]", 168),
        ("slave_ahb_hsize[0]", 169),
        ("slave_ahb_hsize[1]", 170),
        ("slave_ahb_hsize[2]", 171),
        ("slave_ahb_hburst[0]", 172),
        ("slave_ahb_hburst[1]", 173),
        ("slave_ahb_hburst[2]", 174),
        ("slave_ahb_hwrite", 175),
    ];
    let (mut n, mut skip) = (0usize, 0);
    let mut request_sinks: IndexMap<String, String> = IndexMap::new();
    for name in [
        "mcu_slave_ahb_request_control_paths.csv",
        "mcu_slave_ahb_request_control_independent_paths.csv",
    ] {
        let Some(t) = table(a, name)? else { continue };
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            if dst.contains("_SinkMUXPseudo") {
                let signal = r.req("signal")?;
                if let Some(old) = request_sinks.get(signal)
                    && old != dst
                {
                    bail!(
                        "conflicting fabric-master request-control sink for {signal}: {old} then {dst}"
                    );
                }
                request_sinks.insert(signal.to_string(), dst.to_string());
            }
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
    }
    for (signal, bit) in request_bits {
        match request_sinks.get(signal) {
            Some(sink) if a.wires.contains(sink) => {
                bit_exit.insert(bit, sink.clone());
            }
            _ => skip += 1,
        }
    }
    if n > 0 {
        a.print(format!(
            "AGRV2K arch: loaded {n} fabric-master request-control hop(s) ({skip} skipped)"
        ));
    }

    // Fabric-master request payload tree.
    if let Some(t) = table(a, "mcu_slave_ahb_request_payload_paths.csv")? {
        let (mut n, mut skip) = (0, 0);
        let mut sinks: IndexMap<String, String> = IndexMap::new();
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            sinks.insert(r.req("signal")?.to_string(), dst.to_string());
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        for lane in 0..32i64 {
            for (name, bit) in [
                (format!("slave_ahb_haddr[{lane}]"), 176 + lane),
                (format!("slave_ahb_hwdata[{lane}]"), 208 + lane),
            ] {
                match sinks.get(&name) {
                    Some(sink) if a.wires.contains(sink) => {
                        bit_exit.insert(bit, sink.clone());
                    }
                    _ => skip += 1,
                }
            }
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} fabric-master request-payload hop(s) ({skip} skipped)"
        ));
    }

    if let Some((n, skip)) = simple_paths(
        a,
        &mut st,
        "mcu_slave_ahb_haddr2_dynamic_paths.csv",
        "MCUEDGE",
        false,
    )? {
        a.print(format!(
            "AGRV2K arch: loaded {n} exact dynamic HADDR[2] hop(s) ({skip} skipped)"
        ));
    }
    if let Some((n, skip)) = simple_paths(
        a,
        &mut st,
        "mcu_slave_ahb_haddr29_sram_base_paths.csv",
        "MCUEDGE",
        false,
    )? {
        a.print(format!(
            "AGRV2K arch: loaded {n} exact SRAM-base HADDR[29] hop(s) ({skip} skipped)"
        ));
    }

    // DMA response channels (MCU -> fabric).
    let dma_response_bits: [(&str, i64); 8] = [
        ("ext_dma_DMACCLR[0]", 128),
        ("ext_dma_DMACTC[0]", 129),
        ("ext_dma_DMACCLR[1]", 252),
        ("ext_dma_DMACCLR[2]", 253),
        ("ext_dma_DMACCLR[3]", 254),
        ("ext_dma_DMACTC[1]", 255),
        ("ext_dma_DMACTC[2]", 256),
        ("ext_dma_DMACTC[3]", 257),
    ];
    if let Some(t) = table(a, "mcu_dma_response_all_paths.csv")? {
        let (mut n, mut skip) = (0, 0);
        let mut roots: IndexMap<String, String> = IndexMap::new();
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            if crate::py::int(r.req("step")?)? == 0 {
                roots.insert(r.req("signal")?.to_string(), src.to_string());
            }
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        for (signal, bit) in dma_response_bits {
            match roots.get(signal) {
                Some(root) if a.wires.contains(root) => {
                    bit_entry.insert(bit, root.clone());
                }
                _ => skip += 1,
            }
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} DMA-response hop(s) ({skip} skipped)"
        ));
    }

    // DMA request endpoints (fabric -> MCU).
    let dma_request_bits: [(&str, i64); 16] = [
        ("ext_dma_DMACBREQ[0]", 130),
        ("ext_dma_DMACLBREQ[0]", 131),
        ("ext_dma_DMACSREQ[0]", 132),
        ("ext_dma_DMACLSREQ[0]", 133),
        ("ext_dma_DMACBREQ[1]", 240),
        ("ext_dma_DMACBREQ[2]", 241),
        ("ext_dma_DMACBREQ[3]", 242),
        ("ext_dma_DMACLBREQ[1]", 243),
        ("ext_dma_DMACLBREQ[2]", 244),
        ("ext_dma_DMACLBREQ[3]", 245),
        ("ext_dma_DMACSREQ[1]", 246),
        ("ext_dma_DMACSREQ[2]", 247),
        ("ext_dma_DMACSREQ[3]", 248),
        ("ext_dma_DMACLSREQ[1]", 249),
        ("ext_dma_DMACLSREQ[2]", 250),
        ("ext_dma_DMACLSREQ[3]", 251),
    ];
    if let Some(t) = table(a, "mcu_dma_request_all_paths.csv")? {
        let (mut n, mut skip) = (0, 0);
        let mut sinks: IndexMap<String, String> = IndexMap::new();
        for r in t.rows() {
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            sinks.insert(r.req("signal")?.to_string(), dst.to_string());
            if st.path_hop(a, src, dst, "MCUEDGE") {
                n += 1;
            } else {
                skip += 1;
            }
        }
        for (signal, bit) in dma_request_bits {
            match sinks.get(signal) {
                Some(sink) if a.wires.contains(sink) => {
                    bit_exit.insert(bit, sink.clone());
                }
                _ => skip += 1,
            }
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} DMA-request hop(s) ({skip} skipped)"
        ));
    }

    // Alternate HADDR->HRDATA endpoint fan-ins.
    if let Some(t) = table(a, "mcu_hrdata_addr_lanes.csv")? {
        let (mut n, mut skip) = (0, 0);
        for r in t.rows() {
            let src = wire_name(r.req("src_x")?, r.req("src_y")?, r.req("src_res")?);
            let edge = wire_name(r.req("edge_x")?, r.req("edge_y")?, r.req("edge_res")?);
            let sink = wire_name(0, 5, r.req("sink_res")?);
            if !a.wires.contains(&src) || !a.wires.contains(&edge) || !a.wires.contains(&sink) {
                skip += 1;
                continue;
            }
            let loc = (
                crate::py::int(r.req("edge_x")?)?,
                crate::py::int(r.req("edge_y")?)?,
            );
            st.lane_hops(a, &src, &edge, &sink, loc);
            n += 1;
        }
        a.print(format!(
            "AGRV2K arch: loaded {n}/32 alternate HADDR->HRDATA endpoint(s) ({skip} skipped)"
        ));
    }

    // OMUX[3z+2] -> OMUX[3z+0] output bridges.
    for (x, y, z) in crate::io::mcu_ahb::MCU_OUTPUT_BRIDGE_SITES {
        let (x, y, z) = (i64::from(x), i64::from(y), i64::from(z));
        let src = wire_name(x, y, &format!("OMUX{:02}", 3 * z + 2));
        let dst = wire_name(x, y, &format!("OMUX{:02}", 3 * z));
        if a.wires.contains(&src) && a.wires.contains(&dst) {
            let nm = format!("{src}.{dst}");
            if !a.seen_pips.contains(&nm) {
                let delay = a.routing.wire_delay("OMUX");
                st.add_pip(a, &nm, "MCUEDGE", &src, &dst, delay, (x, y, z));
                a.seen_pips.insert(nm);
                st.n_mpip += 1;
            }
        }
    }

    // pintest2 F/Q presentation bridges.
    if a.opts.env_set("AGRV2K_PHYSICAL_IO") {
        for (x, y, si, di) in [(14i64, 11i64, 13, 12), (14, 11, 16, 15)] {
            let src = wire_name(x, y, &format!("OMUX{si:02}"));
            let dst = wire_name(x, y, &format!("OMUX{di:02}"));
            let nm = format!("{src}.{dst}");
            if a.wires.contains(&src) && a.wires.contains(&dst) && !a.seen_pips.contains(&nm) {
                let delay = a.routing.wire_delay("OMUX");
                st.add_pip(a, &nm, "PADOUT", &src, &dst, delay, (x, y, 0));
                a.seen_pips.insert(nm);
                st.n_mpip += 1;
            }
        }
    }

    if !st.ban_skipped.is_empty() {
        let mut sorted = st.ban_skipped.clone();
        sorted.sort();
        sorted.truncate(12);
        a.print(format!(
            "AGRV2K arch: edge blacklist removed {} MCU/BRAM corridor hop(s): {}",
            st.ban_skipped.len(),
            py_str_list(&sorted)
        ));
    }
    // Keep insertion order of bits the GPIO pass may have touched.
    a.mcu.bit_entry = std::mem::take(&mut bit_entry);
    a.mcu.bit_exit = std::mem::take(&mut bit_exit);
    a.mcu.mcu_pip_count = st.n_mpip;
    Ok(st.n_mpip)
}

/// `_typed_mcu`: bel types of the named MCU signals.
pub const TYPED_MCU: &[(i64, &str)] = &[
    (102, "MCU_AHB_HREADY"),
    (103, "MCU_AHB_HTRANS0"),
    (104, "MCU_AHB_HSIZE0"),
    (105, "MCU_AHB_HSIZE1"),
    (106, "MCU_AHB_HSIZE2"),
    (107, "MCU_AHB_HBURST0"),
    (108, "MCU_AHB_HBURST1"),
    (109, "MCU_AHB_HBURST2"),
    (110, "MCU_AHB_HREADYOUT"),
    (111, "MCU_AHB_HRESP"),
    (120, "MCU_RESETN"),
    (121, "MCU_LOCAL_INT0"),
    (122, "MCU_LOCAL_INT1"),
    (123, "MCU_LOCAL_INT2"),
    (124, "MCU_LOCAL_INT3"),
    (125, "MCU_SLAVE_AHB_HREADYOUT"),
    (126, "MCU_SLAVE_AHB_HRESP"),
    (127, "MCU_SLAVE_AHB_HRDATA0"),
    (128, "MCU_DMA_CLR0"),
    (129, "MCU_DMA_TC0"),
    (130, "MCU_DMA_BREQ0"),
    (131, "MCU_DMA_LBREQ0"),
    (132, "MCU_DMA_SREQ0"),
    (133, "MCU_DMA_LSREQ0"),
    (240, "MCU_DMA_BREQ1"),
    (241, "MCU_DMA_BREQ2"),
    (242, "MCU_DMA_BREQ3"),
    (243, "MCU_DMA_LBREQ1"),
    (244, "MCU_DMA_LBREQ2"),
    (245, "MCU_DMA_LBREQ3"),
    (246, "MCU_DMA_SREQ1"),
    (247, "MCU_DMA_SREQ2"),
    (248, "MCU_DMA_SREQ3"),
    (249, "MCU_DMA_LSREQ1"),
    (250, "MCU_DMA_LSREQ2"),
    (251, "MCU_DMA_LSREQ3"),
    (252, "MCU_DMA_CLR1"),
    (253, "MCU_DMA_CLR2"),
    (254, "MCU_DMA_CLR3"),
    (255, "MCU_DMA_TC1"),
    (256, "MCU_DMA_TC2"),
    (257, "MCU_DMA_TC3"),
    (258, "MCU_STOP"),
    (259, "MCU_GPIO5_OUT_DATA1"),
    (260, "MCU_GPIO5_OUT_EN1"),
    (261, "MCU_GPIO5_IN2"),
    (262, "MCU_GPIO5_OUT_DATA0"),
    (263, "MCU_GPIO5_OUT_EN0"),
    (264, "MCU_UART0_TXD_DATA"),
    (265, "MCU_UART0_TXD_OE"),
    (266, "MCU_SPI0_SCK_DATA"),
    (267, "MCU_SPI0_SCK_OE"),
    (268, "MCU_SPI0_CSN_DATA"),
    (269, "MCU_SPI0_CSN_OE"),
    (270, "MCU_SPI0_MOSI_DATA"),
    (271, "MCU_SPI0_MOSI_OE"),
    (272, "MCU_SPI0_MISO_INPUT"),
    (273, "MCU_SPI1_SCK_DATA"),
    (274, "MCU_SPI1_SCK_OE"),
    (275, "MCU_SPI1_CSN_DATA"),
    (276, "MCU_SPI1_CSN_OE"),
    (277, "MCU_SPI1_MOSI_DATA"),
    (278, "MCU_SPI1_MOSI_OE"),
    (279, "MCU_SPI1_MISO_INPUT"),
    (280, "MCU_I2C0_SCL_DATA"),
    (281, "MCU_I2C0_SCL_OE"),
    (282, "MCU_I2C0_SCL_INPUT"),
    (283, "MCU_I2C0_SDA_DATA"),
    (284, "MCU_I2C0_SDA_OE"),
    (285, "MCU_I2C0_SDA_INPUT"),
    (286, "MCU_I2C1_SCL_DATA"),
    (287, "MCU_I2C1_SCL_OE"),
    (288, "MCU_I2C1_SCL_INPUT"),
    (289, "MCU_I2C1_SDA_DATA"),
    (290, "MCU_I2C1_SDA_OE"),
    (291, "MCU_I2C1_SDA_INPUT"),
    (292, "MCU_UART1_TXD_DATA"),
    (293, "MCU_UART1_TXD_OE"),
    (294, "MCU_UART2_TXD_DATA"),
    (295, "MCU_UART2_TXD_OE"),
    (296, "MCU_GPIO4_OUT_DATA1"),
    (134, "MCU_SLAVE_AHB_HRDATA1"),
    (135, "MCU_SLAVE_AHB_HRDATA2"),
    (136, "MCU_SLAVE_AHB_HRDATA3"),
    (137, "MCU_SLAVE_AHB_HRDATA4"),
    (138, "MCU_SLAVE_AHB_HRDATA5"),
    (139, "MCU_SLAVE_AHB_HRDATA6"),
    (140, "MCU_SLAVE_AHB_HRDATA7"),
    (141, "MCU_SLAVE_AHB_HRDATA8"),
    (142, "MCU_SLAVE_AHB_HRDATA9"),
    (143, "MCU_SLAVE_AHB_HRDATA10"),
    (144, "MCU_SLAVE_AHB_HRDATA11"),
    (145, "MCU_SLAVE_AHB_HRDATA12"),
    (146, "MCU_SLAVE_AHB_HRDATA13"),
    (147, "MCU_SLAVE_AHB_HRDATA14"),
    (148, "MCU_SLAVE_AHB_HRDATA15"),
    (149, "MCU_SLAVE_AHB_HRDATA16"),
    (150, "MCU_SLAVE_AHB_HRDATA17"),
    (151, "MCU_SLAVE_AHB_HRDATA18"),
    (152, "MCU_SLAVE_AHB_HRDATA19"),
    (153, "MCU_SLAVE_AHB_HRDATA20"),
    (154, "MCU_SLAVE_AHB_HRDATA21"),
    (155, "MCU_SLAVE_AHB_HRDATA22"),
    (156, "MCU_SLAVE_AHB_HRDATA23"),
    (157, "MCU_SLAVE_AHB_HRDATA24"),
    (158, "MCU_SLAVE_AHB_HRDATA25"),
    (159, "MCU_SLAVE_AHB_HRDATA26"),
    (160, "MCU_SLAVE_AHB_HRDATA27"),
    (161, "MCU_SLAVE_AHB_HRDATA28"),
    (162, "MCU_SLAVE_AHB_HRDATA29"),
    (163, "MCU_SLAVE_AHB_HRDATA30"),
    (164, "MCU_SLAVE_AHB_HRDATA31"),
    (165, "MCU_SLAVE_AHB_HSEL"),
    (166, "MCU_SLAVE_AHB_HREADY"),
    (167, "MCU_SLAVE_AHB_HTRANS0"),
    (168, "MCU_SLAVE_AHB_HTRANS1"),
    (169, "MCU_SLAVE_AHB_HSIZE0"),
    (170, "MCU_SLAVE_AHB_HSIZE1"),
    (171, "MCU_SLAVE_AHB_HSIZE2"),
    (172, "MCU_SLAVE_AHB_HBURST0"),
    (173, "MCU_SLAVE_AHB_HBURST1"),
    (174, "MCU_SLAVE_AHB_HBURST2"),
    (175, "MCU_SLAVE_AHB_HWRITE"),
];

/// `McuAhbFeature.add_bels`: one typed hard-boundary bel per surfaced MCU
/// signal.
pub fn add_bels(a: &mut Arch) -> Result<usize> {
    let xy = a.opts.coordinates("AGRV2K_MCU_XY", 2)?;
    let (mcux, mcuy) = (xy[0], xy[1]);
    let mut typed: IndexMap<i64, String> =
        TYPED_MCU.iter().map(|&(b, n)| (b, n.to_string())).collect();
    let mut lane_sites: IndexMap<i64, (i64, i64)> = IndexMap::new();
    if a.opts.env("AGRV2K_DEVICE") == Some("AGRV2KQ32") {
        let q32_names: HashSet<&str> = crate::q32::tables::MCU_LANES
            .iter()
            .map(|(n, _)| *n)
            .collect();
        let doomed: Vec<i64> = typed
            .iter()
            .filter(|(_, n)| q32_names.contains(n.as_str()))
            .map(|(b, _)| *b)
            .collect();
        for bit in doomed {
            a.mcu.bit_entry.shift_remove(&bit);
            a.mcu.bit_exit.shift_remove(&bit);
        }
        for (name, (index, _, _)) in crate::q32::tables::MCU_LANES {
            typed.insert(i64::from(*index), name.to_string());
        }
        for (index, (x, y)) in crate::q32::lane_sites() {
            lane_sites.insert(i64::from(index), (i64::from(x), i64::from(y)));
        }
    }
    let bits: BTreeSet<i64> = a
        .mcu
        .bit_entry
        .keys()
        .chain(a.mcu.bit_exit.keys())
        .copied()
        .collect();
    let mut n_mbel = 0;
    for bit in bits {
        let entry = a.mcu.bit_entry.get(&bit).cloned();
        let exit = a.mcu.bit_exit.get(&bit).cloned();
        let typ = match typed.get(&bit) {
            Some(t) => t.clone(),
            None => match (&entry, &exit) {
                (Some(_), Some(_)) => "MCU".to_string(),
                (Some(_), None) => "MCU_DIN".to_string(),
                _ => "MCU_DOUT".to_string(),
            },
        };
        let bel = format!("X{mcux}Y{mcuy}_{typ}{bit}");
        let site = lane_sites.get(&bit).copied().unwrap_or((mcux, mcuy));
        a.rec.add_bel(&bel, &typ, site.0, site.1, bit);
        if let Some(e) = &entry {
            let pin = if typ == "MCU_RESETN" { "RESETN" } else { "DIN" };
            a.rec.add_bel_output(&bel, pin, e);
        }
        if let Some(x) = &exit {
            a.rec.add_bel_input(&bel, "DOUT", x);
        }
        a.print(format!(
            "AGRV2K arch: {typ} bel {bel}  DIN->{}  DOUT<-{}",
            entry.as_deref().unwrap_or("-"),
            exit.as_deref().unwrap_or("-")
        ));
        n_mbel += 1;
    }
    if n_mbel == 0 {
        a.print("AGRV2K arch: no MCU bels added (entry/exit wires absent)");
    }
    Ok(n_mbel)
}
