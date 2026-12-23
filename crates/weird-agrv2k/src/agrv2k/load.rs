//! `AgrvImpl`'s constructor, `init` and loaders: lines 14192-14210,
//! 14335-14728, 15029-15334 and 16017-16396.

use super::csv::{Csv, Scan, atoi, to_double, to_int};
use super::state::{ClockSourceProfile, PinClockEntry, SpecialRouteLane, Ua};
use super::switches::validate_switches;
use super::{Arch, HotSwitches, tkey};
use crate::ctx::Ctx;
use crate::devdb;
use crate::device::{BelId, Delay, PipId, PortType, WireId};
use crate::env::Env;
use crate::id::{Id, ids};
use crate::property::Property;
use anyhow::{Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

/// `wire_family_of` (line 8681): the resource name after the tile prefix,
/// trailing digits dropped (`X3Y4_RMUX12` is `RMUX`).
pub fn wire_family_of(name: &str) -> &str {
    let fam = name.find('_').map_or(name, |us| &name[us + 1..]);
    fam.trim_end_matches(|c: char| c.is_ascii_digit())
}

impl Arch {
    /// `AgrvImpl(args)` plus a fresh context: `args` are the `-o key=value`
    /// options (only `chipdb=<dir>`), `env` the build's environment.
    pub fn new<'a>(args: impl IntoIterator<Item = (&'a str, &'a str)>, env: Env) -> Result<Arch> {
        let mut chipdb = String::new();
        for (k, v) in args {
            if k == "chipdb" {
                chipdb = v.to_string();
            } else {
                bail!("agrv2k: unrecognised option '{k}' (expected chipdb=<dir>)");
            }
        }
        if chipdb.is_empty() {
            bail!("agrv2k: missing required option -o chipdb=<dir> (the dev_*.csv directory)");
        }
        let mut ctx = Ctx::default();
        ctx.env = env;
        validate_switches(&ctx)?;
        let mut ua = Ua::new(chipdb);
        ua.hot = HotSwitches::from_env(&ctx.env);
        Ok(Arch { ctx, ua })
    }

    /// `path`: a file in the chipdb directory.
    pub fn path(&self, f: &str) -> String {
        let chipdb = &self.ua.chipdb;
        if chipdb.ends_with('/') || chipdb.ends_with('\\') {
            format!("{chipdb}{f}")
        } else {
            format!("{chipdb}/{f}")
        }
    }

    /// `init`: load the device and every typed authority table.
    pub fn init(&mut self) -> Result<()> {
        self.load_db()?;
        self.load_mcu_endpoint_profile()?;
        self.load_clock_resources()?;
        self.load_special_routes()?;
        self.load_mcu_region_witness()?;
        self.load_soft_ripple_region_witness()?;
        self.load_conduction()?;
        Ok(())
    }

    /// `load_mcu_endpoint_profile`: the one bounded HWDATA25 capability row,
    /// cross-checked against the lane and selector tables and the graph.
    pub fn load_mcu_endpoint_profile(&mut self) -> Result<()> {
        let mut capability = Csv::open(self.path("mcu_endpoint_capabilities.csv"))?;
        let header = [
            "schema_version",
            "interface",
            "lane",
            "cell_type",
            "cell_port",
            "hard_pin",
            "hard_bel",
            "source_root",
            "first_hop_dst",
            "mode",
            "selector_owner",
            "selector_field",
            "selector_selection",
            "evidence_tier",
            "evidence",
        ];
        if !capability.next()? || !capability.is(&header) {
            bail!("agrv2k: malformed mcu_endpoint_capabilities.csv schema");
        }
        if !capability.next()? {
            bail!("agrv2k: mcu_endpoint_capabilities.csv has no HWDATA25 row");
        }
        let exact = [
            "1",
            "HWDATA",
            "25",
            "MCU_DIN",
            "DIN",
            "MCU_DIN69",
            "X10Y5_MCU_DIN69",
            "X13Y9_BufMUX07",
            "X13Y9_InputMUX06",
            "DIRECT_FABRIC_INPUT",
            "mcu",
            "InputMUX6",
            "0",
            "silicon_lane_identity",
            "group6-hwdata25-lane-identity-and-vendor-ahbrwide32-route",
        ];
        if !capability.is(&exact) || capability.next()? {
            bail!("agrv2k: endpoint capability must be exactly the one bounded HWDATA25 row");
        }

        let mut lane_matches = 0;
        let mut lanes = Csv::open(self.path("mcu_hwdata_lanes.csv"))?;
        if !lanes.next()?
            || lanes.at(0) != "logical_bit"
            || lanes.at(1) != "bel_bit"
            || lanes.at(2) != "entry_x"
            || lanes.at(3) != "entry_y"
            || lanes.at(4) != "entry_res"
            || lanes.at(5) != "next_res"
            || lanes.at(6) != "evidence"
        {
            bail!("agrv2k: malformed mcu_hwdata_lanes.csv schema");
        }
        while lanes.next()? {
            if lanes.at(0) == "25" {
                lane_matches += 1;
                if !lanes.is(&[
                    "25",
                    "69",
                    "13",
                    "9",
                    "BufMUX07",
                    "InputMUX06",
                    "vendor-ahbrwide32",
                ]) {
                    bail!("agrv2k: HWDATA25 lane mapping contradicts endpoint capability");
                }
            }
        }
        if lane_matches != 1 {
            bail!("agrv2k: endpoint capability requires one exact HWDATA25 lane mapping");
        }

        let mut selector_matches = 0;
        let mut selectors = Csv::open(self.path("mcu_ahb32_pip_cfg.csv"))?;
        if !selectors.next()?
            || selectors.at(0) != "src_wire"
            || selectors.at(1) != "dst_wire"
            || selectors.at(2) != "cell_table"
            || selectors.at(5) != "cfg_group"
            || selectors.at(6) != "clear_selectors"
            || selectors.at(7) != "set_selectors"
        {
            bail!("agrv2k: malformed mcu_ahb32_pip_cfg.csv schema");
        }
        while selectors.next()? {
            if selectors.at(0) == exact[7] && selectors.at(1) == exact[8] {
                selector_matches += 1;
                if selectors.at(2) != "mcu"
                    || selectors.at(3) != "13"
                    || selectors.at(4) != "9"
                    || selectors.at(5) != "InputMUX6"
                    || selectors.at(6) != "0"
                    || selectors.at(7) != "0"
                {
                    bail!("agrv2k: HWDATA25 first-hop selector contradicts capability");
                }
            }
        }
        if selector_matches != 1 {
            bail!("agrv2k: endpoint capability requires one exact first-hop selector row");
        }

        let ctx = &self.ctx;
        let p = &mut self.ua.mcu_endpoint_profile;
        p.hard_bel = exact[6].into();
        p.source_root = exact[7].into();
        p.first_hop_dst = exact[8].into();
        p.bel = ctx.bel_by_name_str(&p.hard_bel);
        let root = ctx.wire_by_name_str(&p.source_root);
        let first_dst = ctx.wire_by_name_str(&p.first_hop_dst);
        p.first_hop = ctx.pip_by_name_str(&format!("{}.{}", p.source_root, p.first_hop_dst));
        if p.bel.is_none() || root.is_none() || first_dst.is_none() || p.first_hop.is_none() {
            bail!("agrv2k: HWDATA25 capability references an absent BEL/wire/PIP");
        }
        p.root = root;
        p.after_first_hop = first_dst;
        if ctx.dev.bel(p.bel).ty != ids::MCU_DIN
            || ctx.dev.bel_pin_wire(p.bel, ids::DIN) != p.root
            || ctx.dev.pip(p.first_hop).src != p.root
            || ctx.dev.pip(p.first_hop).dst != p.after_first_hop
        {
            bail!("agrv2k: HWDATA25 capability fails BEL-pin/graph referential integrity");
        }
        p.loaded = true;
        ctx.log.info(format!(
            "agrv2k: loaded one typed HWDATA25 endpoint at {} with mandatory {} -> {}",
            p.hard_bel, p.source_root, p.first_hop_dst
        ));
        Ok(())
    }

    /// A `key,value` table with a unique non-empty key per row.
    fn key_value_csv(
        &self,
        file: &str,
        header_error: &str,
        row_error: Option<&str>,
        key_error: &str,
    ) -> Result<BTreeMap<String, String>> {
        let mut c = Csv::open(self.path(file))?;
        if !c.next()? || c.fields.len() != 2 || c.at(0) != "key" || c.at(1) != "value" {
            bail!("{header_error}");
        }
        let mut meta = BTreeMap::new();
        while c.next()? {
            if let Some(row_error) = row_error
                && c.fields.len() != 2
            {
                bail!("{row_error}");
            }
            if (row_error.is_none() && c.fields.len() != 2)
                || c.at(0).is_empty()
                || meta
                    .insert(c.at(0).to_string(), c.at(1).to_string())
                    .is_some()
            {
                bail!("{key_error}");
            }
        }
        Ok(meta)
    }

    /// `load_clock_resources`: the typed single-GCLK0 authority, every count
    /// and digest pinned to the reviewed N5.7A content.
    pub fn load_clock_resources(&mut self) -> Result<()> {
        let pin0 = crate::validate::clock_resources::pin_clock0_enabled(
            self.ctx.env.get("AGRV2K_PIN_CLOCK0"),
        )?;
        if pin0 && self.ctx.env.get("AGRV2K_DEVICE") != Some("AGRV2KQ32") {
            bail!("agrv2k: PIN21 clock source requires Q32");
        }
        let meta = self.key_value_csv(
            "dev_clock_meta.csv",
            "agrv2k: malformed dev_clock_meta.csv header",
            None,
            "agrv2k: malformed/duplicate clock metadata key",
        )?;
        let get = |m: &BTreeMap<String, String>, k: &str| m.get(k).cloned().unwrap_or_default();
        let required: BTreeMap<&str, &str> = [
            ("schema", "1"),
            ("class", "GCLK0"),
            ("version", "1"),
            ("device", "AGRV2KL48"),
            ("package", "L48"),
            ("spine", "GCLK0"),
            ("wire_type", "GCLK0_SPINE"),
            ("entry_type", "GCLK0_ENTRY"),
            ("slice_leaf_type", "GCLK0_SLICE_LEAF"),
            ("bram_root_type", "GCLK0_BRAM_ROOT"),
            ("bram_branch_type", "GCLK0_BRAM_BRANCH"),
            ("source_count", if pin0 { "4" } else { "3" }),
            ("admitted_source_count", if pin0 { "3" } else { "2" }),
            ("entry_count", "46"),
            ("slice_leaf_count", "2112"),
            ("bram_root_count", "1"),
            (
                "bram_branch_count",
                match crate::validate::clock_resources::BramSites::env(&self.ctx.env) {
                    crate::validate::clock_resources::BramSites::External => "8",
                    crate::validate::clock_resources::BramSites::Pair => "4",
                    crate::validate::clock_resources::BramSites::Y4 => "2",
                },
            ),
        ]
        .into_iter()
        .collect();
        if meta.len() != required.len() + 2 {
            bail!("agrv2k: dev_clock_meta.csv has an unexpected key set");
        }
        for (k, v) in &required {
            if get(&meta, k) != *v {
                bail!("agrv2k: typed clock metadata drift at {k}");
            }
        }
        let valid_digest = |v: &str| {
            v.len() == 64
                && v.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        };
        self.ua.clock_source_catalog_digest = get(&meta, "source_catalog_sha256");
        self.ua.clock_topology_digest = get(&meta, "topology_sha256");
        if !valid_digest(&self.ua.clock_source_catalog_digest)
            || !valid_digest(&self.ua.clock_topology_digest)
        {
            bail!("agrv2k: typed clock metadata contains a malformed digest");
        }
        const EXACT_SOURCE_DIGEST: &str =
            "0166c3d2eaec1bc7e2832b33d6e7d9afcfb79d23c5d4f185762bf6356d53b1cd";
        if self.ua.clock_source_catalog_digest
            != if pin0 {
                crate::validate::clock_resources::PIN0_SOURCE_CATALOG_SHA256
            } else {
                EXACT_SOURCE_DIGEST
            }
            || self.ua.clock_topology_digest
                != crate::validate::clock_resources::BramSites::env(&self.ctx.env).digest()
        {
            bail!("agrv2k: typed clock authority is not exact reviewed N5.7A content");
        }

        let dev_meta = self.key_value_csv(
            "dev_meta.csv",
            "agrv2k: malformed dev_meta.csv header",
            Some("agrv2k: malformed dev_meta.csv row"),
            "agrv2k: malformed/duplicate dev_meta key",
        )?;
        if get(&dev_meta, "clock_class") != "GCLK0"
            || get(&dev_meta, "clock_source_catalog_sha256") != self.ua.clock_source_catalog_digest
            || get(&dev_meta, "clock_topology_sha256") != self.ua.clock_topology_digest
        {
            bail!("agrv2k: typed clock dev_meta/cache binding drift");
        }

        // Verify the one global wire's generated type directly from the flat database.
        let mut spine_rows = 0;
        let mut c = Csv::open(self.path("dev_wires.csv"))?;
        if !c.next()? || !c.is(&["name", "type", "x", "y"]) {
            bail!("agrv2k: malformed dev_wires.csv header");
        }
        while c.next()? {
            if c.at(0) == "GCLK0" {
                spine_rows += 1;
                if c.fields.len() != 4
                    || c.at(1) != "GCLK0_SPINE"
                    || c.at(2) != "0"
                    || c.at(3) != "0"
                {
                    bail!("agrv2k: GCLK0 wire/type/location drift");
                }
            }
        }
        let sources_path = self.path("dev_clock_sources.csv");
        let spine = self.ctx.dev.wire_by_name.get(&ids::GCLK0).copied();
        let Some(spine) = spine.filter(|_| spine_rows == 1) else {
            bail!("agrv2k: typed clock database requires exactly one GCLK0 spine");
        };
        let ctx = &self.ctx;
        let ua = &mut self.ua;
        ua.global_clock_spine = spine;
        ua.global_clock_protected_wires.insert(spine.0 as i32);

        let (mut entries, mut leaves, mut roots, mut branches) = (0, 0, 0, 0);
        let mut entry_sources = HashSet::new();
        let mut leaf_masks: HashMap<i32, u32> = HashMap::new();
        for (i, info) in ctx.dev.pips.iter().enumerate() {
            let pip = PipId(i as u32);
            let (src, dst) = (info.src, info.dst);
            let source = ctx.wire_name(src);
            let target = ctx.wire_name(dst);
            if info.ty == ids::GCLK0_ENTRY {
                entries += 1;
                if dst != spine || !source.contains("_InputMUX") || !entry_sources.insert(src) {
                    bail!(
                        "agrv2k: malformed or duplicate GCLK0 entry PIP {}",
                        ctx.pip_name(pip)
                    );
                }
                ua.global_clock_protected_pips.insert(pip.0 as i32);
            } else if info.ty == ids::GCLK0_SLICE_LEAF {
                leaves += 1;
                let parsed = (|| {
                    let mut s = Scan::new(target);
                    s.lit("X")?;
                    let x = s.int()?;
                    s.lit("Y")?;
                    let y = s.int()?;
                    s.lit("_ClkMUX")?;
                    let z = s.int()?;
                    // sscanf(...) == 3: a fourth `%c` must not match.
                    s.char().is_none().then_some((x, y, z))
                })();
                let Some((x, y, z)) =
                    parsed.filter(|&(_, _, z)| src == spine && (0..16).contains(&z))
                else {
                    bail!(
                        "agrv2k: malformed GCLK0 slice leaf PIP {}",
                        ctx.pip_name(pip)
                    );
                };
                let bel_name = format!("X{x}Y{y}_SLICE{z}");
                let bel = ctx.bel_by_name_str(&bel_name);
                if bel.is_none()
                    || ctx.dev.bel(bel).ty != ids::GENERIC_SLICE
                    || ctx.dev.bel_pin_wire(bel, ids::CLK) != dst
                    || ua.global_clock_leaf_by_bel.contains_key(&(bel.0 as i32))
                {
                    bail!("agrv2k: GCLK0 leaf/BEL-pin mapping drift at {bel_name}");
                }
                ua.global_clock_leaf_by_bel.insert(bel.0 as i32, pip);
                let mask = leaf_masks.entry(tkey(x, y)).or_default();
                if *mask & (1 << z) != 0 {
                    bail!("agrv2k: duplicate GCLK0 leaf at {bel_name}");
                }
                *mask |= 1 << z;
                ua.global_clock_protected_pips.insert(pip.0 as i32);
                ua.global_clock_protected_wires.insert(dst.0 as i32);
            } else if info.ty == ids::GCLK0_BRAM_ROOT {
                roots += 1;
                if src != spine || target != "X13Y0_BufMUX05" || ua.global_clock_bram_root.is_some()
                {
                    bail!("agrv2k: malformed or duplicate GCLK0 BRAM root");
                }
                ua.global_clock_bram_root = pip;
                ua.global_clock_protected_pips.insert(pip.0 as i32);
                ua.global_clock_protected_wires.insert(dst.0 as i32);
            } else if info.ty == ids::GCLK0_BRAM_BRANCH {
                branches += 1;
                let recognized = crate::validate::clock_resources::bram_branch_site(
                    source,
                    target,
                    crate::validate::clock_resources::BramSites::env(&ctx.env),
                )
                .is_some();
                let duplicate = ua
                    .global_clock_bram_branches
                    .iter()
                    .any(|&old| ctx.dev.pip(old).src == src && ctx.dev.pip(old).dst == dst);
                if !recognized || duplicate {
                    bail!("agrv2k: malformed or duplicate GCLK0 BRAM branch");
                }
                ua.global_clock_bram_branches.push(pip);
                ua.global_clock_protected_pips.insert(pip.0 as i32);
                ua.global_clock_protected_wires.insert(src.0 as i32);
                ua.global_clock_protected_wires.insert(dst.0 as i32);
            } else if src == spine || dst == spine {
                bail!(
                    "agrv2k: untyped PIP enters or leaves the GCLK0 spine: {}",
                    ctx.pip_name(pip)
                );
            }
        }
        let expected_branches = crate::validate::clock_resources::BramSites::env(&ctx.env)
            .rows()
            .len()
            * 2;
        if entries != 46
            || leaves != 2112
            || roots != 1
            || branches != expected_branches
            || leaf_masks.len() != 132
        {
            bail!(
                "agrv2k: typed GCLK0 topology count drift ({entries}/{leaves}/{roots}/{branches}, {} tiles)",
                leaf_masks.len()
            );
        }
        for (&tile, &mask) in &leaf_masks {
            if mask != 0xffff {
                bail!("agrv2k: GCLK0 slice-leaf completeness drift at tile key {tile}");
            }
        }
        let src_name = |p: PipId| ctx.wire_name(ctx.dev.pip(p).src);
        ua.global_clock_bram_branches
            .sort_by(|&a, &b| src_name(a).cmp(src_name(b)));
        // Lexical order is SeamMUX first; restore physical root-to-leaf order.
        if src_name(ua.global_clock_bram_branches[0]) != "X13Y0_BufMUX05" {
            ua.global_clock_bram_branches.reverse();
        }

        let mut c = Csv::open(&sources_path)?;
        let header = [
            "schema",
            "device",
            "package",
            "profile",
            "source_class",
            "version",
            "admitted",
            "cell_type",
            "bel",
            "port",
            "root_wire",
            "entry_src",
            "entry_dst",
            "rate_policy",
            "evidence",
        ];
        if !c.next()? || !c.is(&header) {
            bail!("agrv2k: malformed dev_clock_sources.csv header");
        }
        while c.next()? {
            if c.fields.len() != 15
                || c.at(0) != "1"
                || (if pin0 && c.at(3) == "Q32_PIN21_BUF0_V1" {
                    c.at(1) != "AGRV2KQ32" || c.at(2) != "Q32"
                } else {
                    c.at(1) != "AGRV2KL48" || c.at(2) != "L48"
                })
                || c.at(5) != "1"
                || (c.at(6) != "0" && c.at(6) != "1")
                || c.at(3).is_empty()
                || c.at(4).is_empty()
                || c.at(13).is_empty()
                || c.at(14).is_empty()
            {
                bail!("agrv2k: malformed typed clock source row");
            }
            ua.clock_sources.push(ClockSourceProfile {
                profile: c.at(3).into(),
                source_class: c.at(4).into(),
                admitted: c.at(6) == "1",
                cell_type: c.at(7).into(),
                bel: c.at(8).into(),
                port: c.at(9).into(),
                root_wire: c.at(10).into(),
                entry_src: c.at(11).into(),
                entry_dst: c.at(12).into(),
                rate_policy: c.at(13).into(),
                evidence: c.at(14).into(),
                ..Default::default()
            });
        }
        if ua.clock_sources.len() != if pin0 { 4 } else { 3 } {
            bail!("agrv2k: typed clock source catalog must contain exactly three rows");
        }
        // Every semantic field and row position is frozen, so a changed value or
        // a pure row permutation cannot keep the old digest and gain authority.
        let exact = |profile: &str,
                     source_class: &str,
                     cell_type: &str,
                     bel: &str,
                     port: &str,
                     root_wire: &str,
                     entry_src: &str,
                     entry_dst: &str,
                     rate_policy: &str,
                     evidence: &str,
                     admitted: bool| ClockSourceProfile {
            profile: profile.into(),
            source_class: source_class.into(),
            cell_type: cell_type.into(),
            bel: bel.into(),
            port: port.into(),
            root_wire: root_wire.into(),
            entry_src: entry_src.into(),
            entry_dst: entry_dst.into(),
            rate_policy: rate_policy.into(),
            evidence: evidence.into(),
            admitted,
            ..Default::default()
        };
        let mut exact_sources = vec![
            exact(
                "HSE_PLL_CLKIN_V1",
                "HSE_PLL",
                "GENERIC_IOB",
                "CLKIN",
                "O",
                "X14Y13_InputMUX01",
                "X14Y13_InputMUX01",
                "GCLK0",
                "SUPPORTED_PLL_RATIOS",
                "qualification/timing_evidence.jsonl",
                true,
            ),
            exact(
                "MCU_BUS_DEFAULT_V1",
                "MCU_BUS",
                "MCU_BUS_CLOCK",
                "X10Y5_MCU_BUS_CLOCK",
                "CLK",
                "GCLK0",
                "",
                "",
                "DEFAULT_SYS_GCK",
                "qualification/mcu_bus_clock_evidence.jsonl#bus-clock-lfsr16-mtime-rate-20260803",
                true,
            ),
            exact(
                "MCU_SYS_UNSUPPORTED_V1",
                "MCU_SYS",
                "MCU_SYS_CLOCK",
                "X10Y5_MCU_SYS_CLOCK",
                "CLK",
                "GCLK0",
                "",
                "",
                "UNSUPPORTED",
                "qualification/pack_regression.json#no-MCU_SYS_CLOCK-source",
                false,
            ),
        ];
        if pin0 {
            exact_sources.push(exact(
                "Q32_PIN21_BUF0_V1",
                "PIN_BUFFER0",
                "AG32_PIN_CLKBUF0",
                "X22Y4_PIN_CLKBUF0",
                "CLK",
                "GCLK0",
                "",
                "",
                "EXTERNAL_MAX_6MHZ",
                "qualification/q32_pin21_clock_buffer0.json",
                true,
            ));
        }
        for (index, (actual, exact)) in ua.clock_sources.iter().zip(&exact_sources).enumerate() {
            if actual != exact {
                bail!("agrv2k: typed clock source canonical row/digest drift at row {index}");
            }
        }
        use crate::clockbram::pin_entry;
        let buffer = pin_entry::Buffer::select(ctx.env.get(pin_entry::BUFFER_OPTION))?;
        if pin0 {
            let mut entry = PinClockEntry::default();
            for (src, dst) in buffer.edges() {
                let pip = ctx.pip_by_name_str(&format!("{src}.{dst}"));
                if pip.is_none() || ctx.s(ctx.dev.pip(pip).ty) != "PIN21_CLOCK_ENTRY" {
                    bail!("agrv2k: missing or mistyped PIN21 clock-entry corridor");
                }
                entry.pips.push(pip);
                entry.wires.insert(ctx.dev.pip(pip).src.0 as i32);
                entry.wires.insert(ctx.dev.pip(pip).dst.0 as i32);
            }
            for pip in &ctx.dev.pips {
                if (entry.wires.contains(&(pip.src.0 as i32))
                    || entry.wires.contains(&(pip.dst.0 as i32)))
                    && pip.ty != ids::GCLK0_ENTRY
                    && !entry
                        .pips
                        .iter()
                        .any(|id| std::ptr::eq(ctx.dev.pip(*id), pip))
                {
                    bail!("agrv2k: foreign edge touches reserved PIN21 clock-entry corridor");
                }
            }
            ua.pin_clock_entry = Some(entry);
        }
        if let Some(route) = crate::clockbram::enable_entry::Pin5::select(
            ctx.env.get("AGRV2K_PIN_ENABLE5"),
            ctx.env.get("AGRV2K_PIN_CLOCK1"),
            buffer,
            ctx.env
                .get(crate::clockbram::enable_entry::SECOND_BUFFER_OPTION),
        )? {
            if !pin0 {
                bail!("PIN5 clock enable requires the PIN21 clock profile");
            }
            let mut entry = PinClockEntry::default();
            for (src, dst) in route.edges() {
                let pip = ctx.pip_by_name_str(&format!("{src}.{dst}"));
                if pip.is_none() || ctx.s(ctx.dev.pip(pip).ty) != route.kind() {
                    bail!("missing or mistyped PIN5 corridor");
                }
                entry.pips.push(pip);
                entry.wires.insert(ctx.dev.pip(pip).src.0 as i32);
                entry.wires.insert(ctx.dev.pip(pip).dst.0 as i32);
            }
            for pip in &ctx.dev.pips {
                if (entry.wires.contains(&(pip.src.0 as i32))
                    || entry.wires.contains(&(pip.dst.0 as i32)))
                    && pip.ty != ids::GCLK0_ENTRY
                    && !entry
                        .pips
                        .iter()
                        .any(|id| std::ptr::eq(ctx.dev.pip(*id), pip))
                {
                    bail!("foreign edge touches reserved PIN5 corridor");
                }
            }
            ua.pin_enable_entry = Some(entry);
        }
        let (mut admitted, mut hse, mut bus, mut sys, mut pin) = (0, 0, 0, 0, 0);
        let mut classes = HashSet::new();
        for row in &mut ua.clock_sources {
            if !classes.insert(row.source_class.clone()) {
                bail!("agrv2k: duplicate typed clock source class");
            }
            row.bel_id = ctx.bel_by_name_str(&row.bel);
            let root = ctx.wire_by_name_str(&row.root_wire);
            let port = ctx.find_id(&row.port).unwrap_or(Id(u32::MAX));
            if row.bel_id.is_none()
                || root.is_none()
                || Some(ctx.dev.bel(row.bel_id).ty) != ctx.find_id(&row.cell_type)
                || ctx.dev.bel_pin_wire(row.bel_id, port) != root
                || ctx.dev.bel_pin_type(row.bel_id, port) != Some(PortType::Out)
            {
                bail!(
                    "agrv2k: typed clock source BEL/port/root drift for {}",
                    row.source_class
                );
            }
            row.root = root;
            if row.cell_type == "GENERIC_IOB" && row.bel == "CLKIN" && row.port == "O" {
                hse += 1;
                if !row.admitted
                    || row.root_wire != "X14Y13_InputMUX01"
                    || row.entry_src != row.root_wire
                    || row.entry_dst != "GCLK0"
                {
                    bail!("agrv2k: exact HSE/CLKIN source profile drift");
                }
                row.entry = ctx.pip_by_name_str(&format!("{}.{}", row.entry_src, row.entry_dst));
                if row.entry.is_none() || ctx.dev.pip(row.entry).ty != ids::GCLK0_ENTRY {
                    bail!("agrv2k: exact HSE/CLKIN entry is absent or mistyped");
                }
            } else if row.cell_type == "MCU_BUS_CLOCK"
                && row.bel == "X10Y5_MCU_BUS_CLOCK"
                && row.port == "CLK"
            {
                bus += 1;
                if !row.admitted
                    || row.root_wire != "GCLK0"
                    || !row.entry_src.is_empty()
                    || !row.entry_dst.is_empty()
                {
                    bail!("agrv2k: exact MCU_BUS source profile drift");
                }
            } else if row.cell_type == "MCU_SYS_CLOCK"
                && row.bel == "X10Y5_MCU_SYS_CLOCK"
                && row.port == "CLK"
            {
                sys += 1;
                if row.admitted
                    || row.root_wire != "GCLK0"
                    || !row.entry_src.is_empty()
                    || !row.entry_dst.is_empty()
                {
                    bail!("agrv2k: exact unsupported MCU_SYS source profile drift");
                }
            } else if pin0 && row.profile == "Q32_PIN21_BUF0_V1" {
                pin += 1;
                if ctx
                    .dev
                    .bel_pin_wire(row.bel_id, ctx.find_id("I").unwrap_or(Id(u32::MAX)))
                    != ctx.wire_by_name_str(buffer.wires()[9])
                {
                    bail!("agrv2k: PIN21 clock source input endpoint drift");
                }
            } else {
                bail!(
                    "agrv2k: unrecognized typed clock source identity for {}",
                    row.source_class
                );
            }
            admitted += i32::from(row.admitted);
        }
        if admitted != if pin0 { 3 } else { 2 }
            || hse != 1
            || bus != 1
            || sys != 1
            || pin != i32::from(pin0)
        {
            bail!("agrv2k: typed clock source role/count drift");
        }

        let (source_digest, topology_digest) = (
            ua.clock_source_catalog_digest.clone(),
            ua.clock_topology_digest.clone(),
        );
        let attrs = &mut self.ctx.attrs;
        attrs.insert(ids::AGRV2K_CLOCK_SCHEMA, Property::from(1));
        attrs.insert(ids::AGRV2K_CLOCK_CLASS, Property::string("GCLK0"));
        attrs.insert(
            ids::AGRV2K_CLOCK_SOURCE_CATALOG_SHA256,
            Property::string(source_digest.clone()),
        );
        attrs.insert(
            ids::AGRV2K_CLOCK_TOPOLOGY_SHA256,
            Property::string(topology_digest.clone()),
        );
        self.ctx.log.info(format!(
            "agrv2k: loaded typed GCLK0 authority (3 sources, 46 entries, 2112 slice leaves, 1+2 BRAM tree; {}.../{}...)",
            &source_digest[..12],
            &topology_digest[..12]
        ));
        Ok(())
    }

    /// `load_special_routes`: the typed L48 left-output authority (N5.5),
    /// every lane, step, wire and evidence string pinned.
    pub fn load_special_routes(&mut self) -> Result<()> {
        let meta = self.key_value_csv(
            "dev_special_route_meta.csv",
            "agrv2k: malformed dev_special_route_meta.csv header",
            Some("agrv2k: malformed dev_special_route_meta.csv row"),
            "agrv2k: duplicate/empty special-route metadata key",
        )?;
        let get = |m: &BTreeMap<String, String>, k: &str| m.get(k).cloned().unwrap_or_default();
        for (k, v) in [
            ("schema", "1"),
            ("class", "L48_LEFT_OUTPUT"),
            ("version", "1"),
            ("device", "AGRV2KL48"),
            ("package", "L48"),
            ("profile", "physical-io"),
            ("pip_count", "36"),
            ("wire_count", "40"),
        ]
        .into_iter()
        .collect::<BTreeMap<_, _>>()
        {
            if get(&meta, k) != v {
                bail!("agrv2k: special-route metadata drift at {k}");
            }
        }
        let enabled = get(&meta, "enabled");
        if enabled != "0" && enabled != "1" {
            bail!("agrv2k: invalid special-route enabled flag");
        }
        self.ua.special_routes_enabled = enabled == "1";
        self.ua.special_route_digest = get(&meta, "catalog_sha256");
        if self.ua.special_route_digest
            != "c900368abe07fe61e0c97a76dcb11e9e8b3d9acdfc56ada99d56de6e5bf30e8e"
        {
            bail!("agrv2k: special-route catalog digest is not the exact reviewed N5.5 authority");
        }
        // jsonwrite carries Context attributes onto the physical top module.
        let enabled_flag = self.ua.special_routes_enabled;
        let digest = self.ua.special_route_digest.clone();
        let attrs = &mut self.ctx.attrs;
        attrs.insert(ids::AGRV2K_SPECIAL_ROUTE_SCHEMA, Property::from(1));
        attrs.insert(
            ids::AGRV2K_SPECIAL_ROUTE_CLASS,
            Property::string("L48_LEFT_OUTPUT"),
        );
        attrs.insert(ids::AGRV2K_SPECIAL_ROUTE_VERSION, Property::string("v1"));
        attrs.insert(
            ids::AGRV2K_SPECIAL_ROUTE_DEVICE,
            Property::string("AGRV2KL48"),
        );
        attrs.insert(ids::AGRV2K_SPECIAL_ROUTE_PACKAGE, Property::string("L48"));
        attrs.insert(
            ids::AGRV2K_SPECIAL_ROUTE_PROFILE,
            Property::string("physical-io"),
        );
        attrs.insert(
            ids::AGRV2K_SPECIAL_ROUTE_ENABLED,
            Property::from(i64::from(enabled_flag)),
        );
        attrs.insert(
            ids::AGRV2K_SPECIAL_ROUTE_CATALOG_SHA256,
            Property::string(digest.clone()),
        );

        let mut direct_d_sites: BTreeSet<(i32, i32, i32)> = BTreeSet::new();
        {
            let dev_meta = self.key_value_csv(
                "dev_meta.csv",
                "agrv2k: malformed dev_meta.csv header",
                Some("agrv2k: malformed dev_meta.csv row"),
                "agrv2k: duplicate/empty dev_meta key",
            )?;
            if get(&dev_meta, "special_route_class") != "L48_LEFT_OUTPUT"
                || get(&dev_meta, "special_route_enabled") != enabled
                || get(&dev_meta, "special_route_catalog_sha256") != digest
            {
                bail!("agrv2k: special-route dev_meta/cache binding drift");
            }
            // Match special_routes.split_env_summary: escaped semicolons belong
            // to option values (notably multi-site direct-D lists).
            let summary = get(&dev_meta, "agrv2k_env");
            let mut cached_env: BTreeMap<String, String> = BTreeMap::new();
            let mut token = String::new();
            let mut consume = |token: &mut String| -> Result<()> {
                let eq = token.find('=');
                let Some(eq) = eq.filter(|&eq| eq != 0 && !token.is_empty()) else {
                    bail!("agrv2k: malformed/duplicate agrv2k_env token");
                };
                if cached_env
                    .insert(token[..eq].to_string(), token[eq + 1..].to_string())
                    .is_some()
                {
                    bail!("agrv2k: malformed/duplicate agrv2k_env token");
                }
                token.clear();
                Ok(())
            };
            let mut escaped = false;
            for ch in summary.chars() {
                if escaped {
                    token.push(ch);
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == ';' {
                    consume(&mut token)?;
                } else {
                    token.push(ch);
                }
            }
            if escaped {
                bail!("agrv2k: malformed/duplicate agrv2k_env token: dangling escape");
            }
            if !summary.is_empty() {
                consume(&mut token)?;
            }
            // The summary leaves out unset options; an unset device is the L48.
            let cached_physical_profile = cached_env
                .get("AGRV2K_DEVICE")
                .is_none_or(|device| device == "AGRV2KL48")
                && get(&cached_env, "AGRV2K_PHYSICAL_IO") == "1"
                && get(&cached_env, "AGRV2K_LEFT_PAD_OUT") == "1";
            if enabled_flag != cached_physical_profile {
                bail!("agrv2k: special-route enabled state does not match exact cached profile");
            }
            // Same site semantics as slice_profiles.direct_d_arch_sites.
            if !get(&cached_env, "AGRV2K_DIRECT_D").is_empty() {
                let raw_sites = get(&cached_env, "AGRV2K_DIRECT_D_SITES");
                if raw_sites.is_empty() {
                    for z in 4..=7 {
                        direct_d_sites.insert((14, 11, z));
                    }
                } else {
                    for site in raw_sites.split(';') {
                        let Some(xyz) = parse_slice_site(site) else {
                            bail!("agrv2k: invalid AGRV2K_DIRECT_D_SITES token '{site}'");
                        };
                        let Some(xyz) = xyz else {
                            bail!("agrv2k: out-of-range AGRV2K_DIRECT_D_SITES token");
                        };
                        direct_d_sites.insert(xyz);
                    }
                }
            }
            let comb = get(&cached_env, "AGRV2K_DIRECT_D_COMB_F2");
            if !comb.is_empty() {
                let Some(xyz) = parse_coords(&comb) else {
                    bail!("agrv2k: invalid AGRV2K_DIRECT_D_COMB_F2 coordinates");
                };
                let Some(xyz) = xyz else {
                    bail!("agrv2k: out-of-range AGRV2K_DIRECT_D_COMB_F2 coordinates");
                };
                direct_d_sites.remove(&xyz);
            }
        }

        struct Row {
            lane: i32,
            step: i32,
            pin: String,
            sb: String,
            sp: String,
            tb: String,
            tp: String,
            src: String,
            dst: String,
            evidence: String,
        }
        let mut rows = Vec::new();
        let mut c = Csv::open(self.path("dev_special_routes.csv"))?;
        let header = [
            "schema",
            "device",
            "package",
            "profile",
            "class",
            "version",
            "lane",
            "pin",
            "source_bel",
            "source_port",
            "sink_bel",
            "sink_port",
            "step",
            "src_wire",
            "dst_wire",
            "evidence",
        ];
        if !c.next()? || !c.is(&header) {
            bail!("agrv2k: malformed dev_special_routes.csv header");
        }
        while c.next()? {
            let lane_value = to_int(c.at(6), -1);
            let step_value = to_int(c.at(12), -1);
            if c.fields.len() != 16
                || c.at(0) != "1"
                || c.at(1) != "AGRV2KL48"
                || c.at(2) != "L48"
                || c.at(3) != "physical-io"
                || c.at(4) != "L48_LEFT_OUTPUT"
                || c.at(5) != "1"
                || c.at(9) != "Q"
                || c.at(11) != "I"
                || c.at(15).is_empty()
                || c.at(6) != lane_value.to_string()
                || c.at(12) != step_value.to_string()
            {
                bail!("agrv2k: malformed special-route catalog row");
            }
            rows.push(Row {
                lane: lane_value,
                step: step_value,
                pin: c.at(7).into(),
                sb: c.at(8).into(),
                sp: c.at(9).into(),
                tb: c.at(10).into(),
                tp: c.at(11).into(),
                src: c.at(13).into(),
                dst: c.at(14).into(),
                evidence: c.at(15).into(),
            });
        }
        if rows.len() != 36 {
            bail!("agrv2k: typed L48 left-output catalog must contain 36 PIPs");
        }
        const PINS: [&str; 4] = ["PIN_25", "PIN_26", "PIN_27", "PIN_28"];
        const SOURCE_BELS: [&str; 4] = [
            "X14Y11_SLICE4",
            "X14Y11_SLICE5",
            "X14Y11_SLICE6",
            "X14Y11_SLICE7",
        ];
        const SINK_BELS: [&str; 4] = ["X0Y4_IOB0", "X0Y4_IOB1", "X0Y4_IOB2", "X0Y4_IOB3"];
        const COUNTS: [usize; 4] = [10, 9, 9, 8];
        const EXPECTED_WIRES: [&[&str]; 4] = [
            &[
                "X14Y11_OMUX13",
                "X14Y11_OMUX12",
                "X15Y11_RMUX44",
                "X15Y8_RMUX80",
                "X15Y4_RMUX26",
                "X11Y4_RMUX08",
                "X12Y4_RMUX26",
                "X8Y4_RMUX03",
                "X4Y4_RMUX20",
                "X0Y4_RMUX30",
                "X0Y4_IOMUX00",
            ],
            &[
                "X14Y11_OMUX16",
                "X14Y11_OMUX15",
                "X15Y11_RMUX27",
                "X15Y8_RMUX21",
                "X15Y4_RMUX86",
                "X12Y4_RMUX56",
                "X8Y4_RMUX43",
                "X4Y4_RMUX79",
                "X0Y4_RMUX06",
                "X0Y4_IOMUX01",
            ],
            &[
                "X14Y11_OMUX20",
                "X14Y11_RMUX44",
                "X14Y8_RMUX80",
                "X14Y4_RMUX26",
                "X11Y4_RMUX03",
                "X7Y4_RMUX20",
                "X3Y4_RMUX74",
                "X4Y4_RMUX13",
                "X0Y4_RMUX18",
                "X0Y4_IOMUX02",
            ],
            &[
                "X14Y11_OMUX23",
                "X14Y11_RMUX27",
                "X14Y8_RMUX21",
                "X14Y4_RMUX93",
                "X12Y4_RMUX86",
                "X8Y4_RMUX56",
                "X4Y4_RMUX26",
                "X0Y4_RMUX00",
                "X0Y4_IOMUX03",
            ],
        ];
        const EXACT_EVIDENCE: &str =
            "qualification/left_edge_output_evidence.jsonl#2026-07-15-l48-pin25-28-simultaneous";
        let ctx = &self.ctx;
        let ua = &mut self.ua;
        ua.special_route_lanes = vec![SpecialRouteLane::default(); 4];
        let mut all_wires: HashSet<String> = HashSet::new();
        for lane_index in 0..4 {
            let mut lane_rows: Vec<&Row> = rows
                .iter()
                .filter(|r| r.lane == lane_index as i32)
                .collect();
            lane_rows.sort_by_key(|r| r.step);
            if lane_rows.len() != COUNTS[lane_index] {
                bail!("agrv2k: special-route lane {lane_index} has wrong PIP count");
            }
            let mut lane = SpecialRouteLane {
                index: lane_index as i32,
                pin: PINS[lane_index].into(),
                source_bel: SOURCE_BELS[lane_index].into(),
                source_port: "Q".into(),
                sink_bel: SINK_BELS[lane_index].into(),
                sink_port: "I".into(),
                ..Default::default()
            };
            let mut prior = String::new();
            let mut lane_wire_names: HashSet<String> = HashSet::new();
            for step in 0..COUNTS[lane_index] {
                let row = lane_rows[step];
                if row.step != step as i32
                    || row.pin != lane.pin
                    || row.sb != lane.source_bel
                    || row.sp != lane.source_port
                    || row.tb != lane.sink_bel
                    || row.tp != lane.sink_port
                    || (step != 0 && row.src != prior)
                {
                    bail!(
                        "agrv2k: special-route lane {lane_index} endpoint/continuity drift at step {step}"
                    );
                }
                if row.src != EXPECTED_WIRES[lane_index][step]
                    || row.dst != EXPECTED_WIRES[lane_index][step + 1]
                    || row.evidence != EXACT_EVIDENCE
                {
                    bail!(
                        "agrv2k: actual special-route catalog row drift at lane {lane_index} step {step}"
                    );
                }
                prior = row.dst.clone();
                lane_wire_names.insert(row.src.clone());
                lane_wire_names.insert(row.dst.clone());
                if !ua.special_routes_enabled {
                    continue;
                }
                let src = ctx.wire_by_name_str(&row.src);
                let dst = ctx.wire_by_name_str(&row.dst);
                if src.is_none() || dst.is_none() {
                    bail!(
                        "agrv2k: enabled special-route wire absent: {} -> {}",
                        row.src,
                        row.dst
                    );
                }
                let pip = ctx.pip_by_name_str(&format!("{}.{}", row.src, row.dst));
                if pip.is_none() {
                    bail!(
                        "agrv2k: enabled special-route PIP absent: {} -> {}",
                        row.src,
                        row.dst
                    );
                }
                if ctx.dev.pip(pip).src != src || ctx.dev.pip(pip).dst != dst {
                    bail!(
                        "agrv2k: named special-route PIP endpoint drift: {} -> {}",
                        row.src,
                        row.dst
                    );
                }
                if ua
                    .special_route_pip_lane
                    .insert(pip.0 as i32, lane_index as i32)
                    .is_some()
                {
                    bail!("agrv2k: duplicate typed special-route PIP");
                }
                lane.pips.push(pip);
                for w in [src, dst] {
                    if lane.wire_indices.insert(w.0 as i32) {
                        lane.wires.push(w);
                    }
                }
                lane.predecessor_by_dst.insert(dst.0 as i32, src.0 as i32);
            }
            for wire_name in lane_wire_names {
                if !all_wires.insert(wire_name) {
                    bail!("agrv2k: special-route lanes are not wire-disjoint");
                }
            }
            if ua.special_routes_enabled {
                for &wire in &lane.wires {
                    if ua
                        .special_route_wire_lane
                        .insert(wire.0 as i32, lane_index as i32)
                        .is_some()
                    {
                        bail!("agrv2k: typed special-route lanes share a wire");
                    }
                }
                let source_bel = ctx.bel_by_name_str(&lane.source_bel);
                let sink_bel = ctx.bel_by_name_str(&lane.sink_bel);
                let mut expected_source = lane.wires[0];
                for z in [6, 7] {
                    if lane.source_bel == format!("X14Y11_SLICE{z}")
                        && direct_d_sites.contains(&(14, 11, z))
                    {
                        let alternate = ctx.wire_by_name_str(&format!("X14Y11_OMUX{}", 3 * z + 1));
                        if alternate.is_none() {
                            bail!("agrv2k: direct-D special-route source wire absent");
                        }
                        expected_source = alternate;
                    }
                }
                lane.available = expected_source == lane.wires[0];
                let pin_ok = |bel: BelId, port: &str, wire: WireId, dir: PortType, ty: Id| {
                    let port = ctx.find_id(port).unwrap_or(Id(u32::MAX));
                    bel.is_some()
                        && ctx.dev.bel(bel).ty == ty
                        && ctx.dev.bel_pin_wire(bel, port) == wire
                        && ctx.dev.bel_pin_type(bel, port) == Some(dir)
                };
                if !pin_ok(
                    source_bel,
                    &lane.source_port,
                    expected_source,
                    PortType::Out,
                    ids::GENERIC_SLICE,
                ) {
                    bail!(
                        "agrv2k: special-route source BEL-pin endpoint drift at {}.{}",
                        lane.source_bel,
                        lane.source_port
                    );
                }
                if !pin_ok(
                    sink_bel,
                    &lane.sink_port,
                    *lane.wires.last().unwrap(),
                    PortType::In,
                    ids::GENERIC_IOB,
                ) {
                    bail!(
                        "agrv2k: special-route sink BEL-pin endpoint drift at {}.{}",
                        lane.sink_bel,
                        lane.sink_port
                    );
                }
            }
            ua.special_route_lanes[lane_index] = lane;
        }
        // Bind original row order too, so a pure permutation cannot keep the
        // metadata digest under a different interpretation.
        let mut expected_position = 0;
        for lane_index in 0..4 {
            for step in 0..COUNTS[lane_index] {
                let row = &rows[expected_position];
                expected_position += 1;
                if row.lane != lane_index as i32
                    || row.step != step as i32
                    || row.pin != PINS[lane_index]
                    || row.sb != SOURCE_BELS[lane_index]
                    || row.sp != "Q"
                    || row.tb != SINK_BELS[lane_index]
                    || row.tp != "I"
                    || row.src != EXPECTED_WIRES[lane_index][step]
                    || row.dst != EXPECTED_WIRES[lane_index][step + 1]
                    || row.evidence != EXACT_EVIDENCE
                {
                    bail!(
                        "agrv2k: special-route catalog canonical row-order/digest drift at row {}",
                        expected_position - 1
                    );
                }
            }
        }
        if all_wires.len() != 40 {
            bail!("agrv2k: typed L48 left-output catalog must contain 40 wires");
        }
        ctx.log.info(format!(
            "agrv2k: typed L48 left-output authority {} (36 PIPs/40 wires, digest {}...)",
            if ua.special_routes_enabled {
                "ENABLED"
            } else {
                "disabled for non-physical profile"
            },
            &ua.special_route_digest[..12]
        ));
        Ok(())
    }

    /// `load_mcu_region_witness`: the witnessed wide-MCU placement envelope.
    pub fn load_mcu_region_witness(&mut self) -> Result<()> {
        let mut c = Csv::open(self.path("mcu_region_witness.csv"))?;
        if !c.next()?
            || c.at(0) != "scope"
            || c.at(1) != "x_min"
            || c.at(2) != "x_max"
            || c.at(3) != "y_min"
            || c.at(4) != "y_max"
        {
            bail!("agrv2k: malformed mcu_region_witness.csv header");
        }
        if !c.next()? || c.at(0) != "wide_mcu_release" {
            bail!("agrv2k: mcu_region_witness.csv has no wide_mcu_release row");
        }
        let w = &mut self.ua.mcu_region_witness;
        w.min_x = to_int(c.at(1), 0);
        w.max_x = to_int(c.at(2), 0);
        w.min_y = to_int(c.at(3), 0);
        w.max_y = to_int(c.at(4), 0);
        w.decoded_builds = to_int(c.at(5), 0);
        w.max_logic_slices = to_int(c.at(6), 0);
        w.max_occupied_tiles = to_int(c.at(7), 0);
        w.max_slices_per_tile = to_int(c.at(8), 0);
        if w.min_x > w.max_x
            || w.min_y > w.max_y
            || w.decoded_builds < 1
            || w.max_logic_slices < 1
            || w.max_occupied_tiles < 1
            || w.max_slices_per_tile < 1
            || w.max_logic_slices > w.max_occupied_tiles * w.max_slices_per_tile
        {
            bail!("agrv2k: invalid witnessed wide-MCU placement bounds");
        }
        if c.next()? {
            bail!("agrv2k: mcu_region_witness.csv must contain exactly one data row");
        }
        w.loaded = true;
        self.ctx.log.info(format!(
            "agrv2k: loaded witnessed wide-MCU placement envelope X{}..{} Y{}..{} from {} decoded builds",
            w.min_x, w.max_x, w.min_y, w.max_y, w.decoded_builds
        ));
        Ok(())
    }

    /// `load_soft_ripple_region_witness`: the witnessed soft-ripple envelope.
    pub fn load_soft_ripple_region_witness(&mut self) -> Result<()> {
        let mut c = Csv::open(self.path("soft_ripple_region_witness.csv"))?;
        if !c.next()?
            || !(c.at(0) == "scope"
                && c.at(1) == "x_min"
                && c.at(2) == "x_max"
                && c.at(3) == "y_min"
                && c.at(4) == "y_max"
                && c.at(5) == "decoded_builds"
                && c.at(6) == "chain_stages"
                && c.at(7) == "max_slices_per_tile"
                && c.at(8) == "provenance")
        {
            bail!("agrv2k: malformed soft_ripple_region_witness.csv header");
        }
        if !c.next()? || c.at(0) != "bounded_shared_fanin_soft_ripple" {
            bail!("agrv2k: soft_ripple_region_witness.csv has no bounded ripple row");
        }
        let w = &mut self.ua.soft_ripple_region_witness;
        w.min_x = to_int(c.at(1), 0);
        w.max_x = to_int(c.at(2), 0);
        w.min_y = to_int(c.at(3), 0);
        w.max_y = to_int(c.at(4), 0);
        w.decoded_builds = to_int(c.at(5), 0);
        w.chain_stages = to_int(c.at(6), 0);
        w.max_slices_per_tile = to_int(c.at(7), 0);
        if w.min_x > w.max_x
            || w.min_y > w.max_y
            || w.decoded_builds < 1
            || w.chain_stages < 2
            || (w.chain_stages & 1) != 0
            || w.max_slices_per_tile < 4
            || c.at(8).is_empty()
        {
            bail!("agrv2k: invalid witnessed soft-ripple placement bounds");
        }
        if c.next()? {
            bail!("agrv2k: soft_ripple_region_witness.csv must contain exactly one data row");
        }
        w.loaded = true;
        self.ctx.log.info(format!(
            "agrv2k: loaded witnessed soft-ripple placement envelope X{}..{} Y{}..{} from {} decoded builds",
            w.min_x, w.max_x, w.min_y, w.max_y, w.decoded_builds
        ));
        Ok(())
    }

    /// `load_conduction`: inter-tile RMUX->RMUX edges of
    /// `master_conduction.csv` into `tile_adj`; absent file disables the check.
    pub fn load_conduction(&mut self) -> Result<()> {
        let Ok(text) = std::fs::read_to_string(self.path("master_conduction.csv")) else {
            self.ctx.log.info(
                "agrv2k: no master_conduction.csv in chipdb dir — conducting-pair check DISABLED",
            );
            return Ok(());
        };
        let mut n = 0i64;
        for line in text.split_terminator('\n').skip(1) {
            let line = line.strip_suffix('\r').unwrap_or(line);
            // std::getline(ss, cur, ','): a trailing comma yields no empty field.
            let mut fs: Vec<&str> = if line.is_empty() {
                Vec::new()
            } else {
                line.split(',').collect()
            };
            if line.ends_with(',') {
                fs.pop();
            }
            if fs.len() < 6 {
                continue;
            }
            if !fs[0].starts_with("RMUX") || !fs[3].starts_with("RMUX") {
                continue; // only inter-tile RMUX->RMUX mesh hops define tile adjacency
            }
            let (sx, sy, dx, dy) = (
                to_int(fs[1], 0),
                to_int(fs[2], 0),
                to_int(fs[4], 0),
                to_int(fs[5], 0),
            );
            if sx == dx && sy == dy {
                continue;
            }
            self.ua
                .tile_adj
                .entry(tkey(sx, sy))
                .or_default()
                .insert(tkey(dx, dy));
            n += 1;
        }
        self.ctx.log.info(format!(
            "agrv2k: loaded {n} conducting inter-tile RMUX->RMUX edges (master_conduction.csv)"
        ));
        Ok(())
    }

    /// `load_congestion_marginal_wire_pairs`: optional, fail-open.
    pub fn load_congestion_marginal_wire_pairs(&mut self) -> Result<()> {
        let path = self.path("congestion_marginal_edges.csv");
        if std::fs::File::open(&path).is_err() {
            self.ctx.log.info(
                "agrv2k: no congestion_marginal_edges.csv in chipdb dir — router avoidance DISABLED (post-route refusal, if any, remains the only guard)",
            );
            return Ok(());
        }
        let mut c = Csv::open(&path)?;
        if !c.next()? || !c.is(&["edge", "tile", "source", "evidence", "note"]) {
            bail!("agrv2k: malformed congestion_marginal_edges.csv schema");
        }
        while c.next()? {
            if c.at(0).is_empty() {
                continue;
            }
            let parsed = (|| {
                let mut s = Scan::new(c.at(0));
                let src = s.until('@', 63)?;
                s.lit("@")?;
                let sx = s.int()?;
                s.lit(",")?;
                let sy = s.int()?;
                s.lit("->")?;
                let dst = s.until('@', 63)?;
                s.lit("@")?;
                let dx = s.int()?;
                s.lit(",")?;
                let dy = s.int()?;
                Some((src, sx, sy, dst, dx, dy))
            })();
            let Some((src, sx, sy, dst, dx, dy)) = parsed else {
                bail!("agrv2k: malformed congestion-marginal edge '{}'", c.at(0));
            };
            // snprintf into char[96].
            let clip = |mut s: String| {
                while s.len() > 95 {
                    s.pop();
                }
                s
            };
            self.ua.congestion_marginal_wire_pairs.insert((
                clip(format!("X{sx}Y{sy}_{src}")),
                clip(format!("X{dx}Y{dy}_{dst}")),
            ));
        }
        self.ctx.log.info(format!(
            "agrv2k: loaded {} congestion-marginal pip(s) for router avoidance (congestion_marginal_edges.csv)",
            self.ua.congestion_marginal_wire_pairs.len()
        ));
        Ok(())
    }

    /// `load_carry_qualified_sites`: optional, fail-open.
    pub fn load_carry_qualified_sites(&mut self) -> Result<()> {
        let path = self.path("carry_qualified_sites.csv");
        if std::fs::File::open(&path).is_err() {
            self.ctx.log.info(
                "agrv2k: no carry_qualified_sites.csv in chipdb dir -- wide native carry corridor has no qualified sites (only the retained X20 corridor remains)",
            );
            return Ok(());
        }
        let mut c = Csv::open(&path)?;
        if !c.next()? || !c.is(&["x", "y", "evidence"]) {
            bail!("agrv2k: malformed carry_qualified_sites.csv schema");
        }
        while c.next()? {
            if c.at(0).is_empty() {
                continue;
            }
            self.ua
                .carry_qualified_wide_sites
                .insert((to_int(c.at(0), 0), to_int(c.at(1), 0)));
        }
        self.ctx.log.info(format!(
            "agrv2k: loaded {} silicon-witnessed wide-native-carry site(s) (carry_qualified_sites.csv)",
            self.ua.carry_qualified_wide_sites.len()
        ));
        Ok(())
    }

    /// `load_db`: the device graph with witnessed per-pip delays, the
    /// congestion-marginal penalty, the timing lookahead and the tile graph.
    pub fn load_db(&mut self) -> Result<()> {
        self.load_congestion_marginal_wire_pairs()?;
        self.load_carry_qualified_sites()?;
        let mut lutk = 4;
        {
            let mut c = Csv::open(self.path("dev_meta.csv"))?;
            c.next()?; // header
            while c.next()? {
                if c.at(0) == "lutk" {
                    lutk = to_int(c.at(1), 4);
                }
            }
        }

        // The generator's witness column is consumed as-is; the optional
        // silicon calibration rescales it per destination family. Board-confirmed
        // congestion-marginal pips get a large-but-finite routed delay, while
        // the witnessed delay still seeds the lookahead.
        let mut witnessed: Vec<Delay> = Vec::new();
        let mut penalized = 0i64;
        let mut ids = std::mem::take(&mut self.ctx.ids);
        let dev = {
            let ctx = &self.ctx;
            let pairs = &self.ua.congestion_marginal_wire_pairs;
            devdb::load_with(Path::new(&self.ua.chipdb), &mut ids, |src, dst, delay| {
                let pip_delay = ctx.delay_from_ns(ctx.timing_pip_ns(dst, to_double(delay, 0.05)));
                let mut routed = pip_delay;
                if !pairs.is_empty() && pairs.contains(&(src.to_string(), dst.to_string())) {
                    let penalty_ns = ctx.congestion_marginal_penalty_ns()?;
                    if penalty_ns > 0.0 {
                        routed = ctx.delay_from_ns(penalty_ns);
                        penalized += 1;
                    }
                }
                witnessed.push(pip_delay);
                Ok(routed)
            })
        };
        self.ctx.ids = ids;
        let mut dev = dev?;
        dev.lut_k = lutk;
        self.ctx.dev = dev;
        self.ctx.resize_bindings();
        self.ua.congestion_marginal_penalized = penalized;

        let ctx = &self.ctx;
        let ua = &mut self.ua;
        let dev = &ctx.dev;
        let mut timing_node_by_key: HashMap<(i32, i32, Id), i32> = HashMap::new();
        ua.timing_node_by_wire = vec![-1; dev.wires.len()];
        for (i, w) in dev.wires.iter().enumerate() {
            let next = ua.timing_uphill.len() as i32;
            let node = *timing_node_by_key.entry((w.x, w.y, w.ty)).or_insert(next);
            if node == next {
                ua.timing_uphill.push(HashMap::new());
            }
            ua.timing_node_by_wire[i] = node;
        }
        let mut npin = 0usize;
        for (i, b) in dev.bels.iter().enumerate() {
            let bel = BelId(i as u32);
            if ua.unique_bel_by_type.contains_key(&b.ty) {
                ua.unique_bel_by_type.insert(b.ty, BelId::NONE);
            } else {
                ua.unique_bel_by_type.insert(b.ty, bel);
            }
            let ty = ctx.s(b.ty);
            if ty == "GENERIC_SLICE" {
                ua.slice_tiles.insert(tkey(b.loc.x, b.loc.y));
            } else if ty == "ALTA_BRAM9K" {
                ua.bram_xy = tkey(b.loc.x, b.loc.y);
            }
            npin += b.pins.len();
        }
        // The BRAM's conduction approach: the neighbouring slice column that
        // feeds its IMUX and reads its BufMUX.
        if ua.bram_xy >= 0 {
            let (bx, by) = (ua.bram_xy >> 8, ua.bram_xy & 0xff);
            if ua.slice_tiles.contains(&tkey(bx + 1, by)) {
                ua.bram_approach = tkey(bx + 1, by);
            } else if ua.slice_tiles.contains(&tkey(bx - 1, by)) {
                ua.bram_approach = tkey(bx - 1, by);
            }
        }
        ua.pip_delay_by_index = dev.pips.iter().map(|p| p.delay).collect();
        ua.wire_external_feed = if dev.pips.is_empty() {
            Vec::new()
        } else {
            vec![0; dev.wires.len()]
        };
        for (p, &pip_delay) in dev.pips.iter().zip(&witnessed) {
            let src_name = ctx.wire_name(p.src);
            let dst_name = ctx.wire_name(p.dst);
            if wire_family_of(src_name) != "OMUX" {
                ua.wire_external_feed[p.dst.index()] = 1;
            }
            let source_node = ua.timing_node_by_wire[p.src.index()];
            let destination_node = ua.timing_node_by_wire[p.dst.index()];
            let aggregate = &mut ua.timing_uphill[destination_node as usize];
            match aggregate.get_mut(&source_node) {
                #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-faithful
                Some(old) if !(pip_delay < *old) => {}
                Some(old) => *old = pip_delay,
                None => {
                    aggregate.insert(source_node, pip_delay);
                }
            }
            // The placer's conducting tile graph comes from the devdb pips
            // themselves, so pack_condplace agrees with what the router can route.
            if src_name.contains("_RMUX") && dst_name.contains("_RMUX") {
                let xy = |name: &str| {
                    let mut s = Scan::new(name);
                    s.lit("X")?;
                    let x = s.int()?;
                    s.lit("Y")?;
                    Some((x, s.int()?))
                };
                if let (Some((sx, sy)), Some((dx, dy))) = (xy(src_name), xy(dst_name))
                    && (sx != dx || sy != dy)
                {
                    ua.tile_adj
                        .entry(tkey(sx, sy))
                        .or_default()
                        .insert(tkey(dx, dy));
                }
            }
        }
        ctx.log.info(format!(
            "agrv2k: loaded chipdb '{}' — lutk={} wires={} bels={} belpins={} pips={}",
            ua.chipdb,
            lutk,
            dev.wires.len(),
            dev.bels.len(),
            npin,
            dev.pips.len()
        ));

        self.build_timing_distances();
        let ctx = &self.ctx;
        let ua = &mut self.ua;
        ctx.log.info(format!(
            "agrv2k: witnessed interconnect timing active for {} pips over {} lookahead nodes",
            ua.pip_delay_by_index.len(),
            ua.timing_uphill.len()
        ));
        if !ua.congestion_marginal_wire_pairs.is_empty() {
            ctx.log.info(format!(
                "agrv2k: {}/{} congestion-marginal pip(s) matched this graph and were router-penalised at {:.3} ns",
                ua.congestion_marginal_penalized,
                ua.congestion_marginal_wire_pairs.len(),
                ctx.congestion_marginal_penalty_ns()?
            ));
        }

        // K-hop conducting closure for CONDPAIR legality (AGRV2K_CONDPAIR_HOPS,
        // default 1). K > 1 follows outgoing tile edges only.
        let k = ctx
            .env
            .get("AGRV2K_CONDPAIR_HOPS")
            .map_or(1, |e| atoi(e).max(1));
        if k > 1 {
            let mut nodes: HashSet<i32> = HashSet::new();
            for (&s, ds) in &ua.tile_adj {
                nodes.insert(s);
                nodes.extend(ds);
            }
            for &s in &nodes {
                let mut seen: HashSet<i32> = HashSet::from([s]);
                let mut frontier = vec![s];
                for _ in 0..k {
                    if frontier.is_empty() {
                        break;
                    }
                    let mut nxt = Vec::new();
                    for x in &frontier {
                        if let Some(ys) = ua.tile_adj.get(x) {
                            for &y in ys {
                                if seen.insert(y) {
                                    nxt.push(y);
                                }
                            }
                        }
                    }
                    frontier = nxt;
                }
                seen.remove(&s);
                ua.tile_reach.insert(s, seen);
            }
            ctx.log.info(format!(
                "agrv2k: CONDPAIR K={k} directed conducting closure over {} tiles",
                ua.tile_reach.len()
            ));
        }
        Ok(())
    }
}

/// `^\s*X([0-9]+)Y([0-9]+)_SLICE([0-9]+)\s*$`: `None` for no match,
/// `Some(None)` for a match `std::stoi` rejects as out of range.
fn parse_slice_site(site: &str) -> Option<Option<(i32, i32, i32)>> {
    let s = site.trim_matches(|c: char| c.is_ascii_whitespace());
    let s = s.strip_prefix('X')?;
    let (x, s) = split_digits(s)?;
    let s = s.strip_prefix('Y')?;
    let (y, s) = split_digits(s)?;
    let s = s.strip_prefix("_SLICE")?;
    let (z, s) = split_digits(s)?;
    if !s.is_empty() {
        return None;
    }
    Some(stoi3(x, y, z))
}

/// `^\s*([+-]?[0-9]+)\s*,\s*([+-]?[0-9]+)\s*,\s*([+-]?[0-9]+)\s*$`, as [`parse_slice_site`].
fn parse_coords(text: &str) -> Option<Option<(i32, i32, i32)>> {
    let parts: Vec<&str> = text
        .split(',')
        .map(|p| p.trim_matches(|c: char| c.is_ascii_whitespace()))
        .collect();
    let [x, y, z] = parts[..] else { return None };
    for p in [x, y, z] {
        let digits = p.strip_prefix(['+', '-']).unwrap_or(p);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    Some(stoi3(x, y, z))
}

fn split_digits(s: &str) -> Option<(&str, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    (n > 0).then(|| s.split_at(n))
}

fn stoi3(x: &str, y: &str, z: &str) -> Option<(i32, i32, i32)> {
    Some((x.parse().ok()?, y.parse().ok()?, z.parse().ok()?))
}
