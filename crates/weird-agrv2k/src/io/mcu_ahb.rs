//! External MCU-AHB exact-corridor selector metadata (`features/mcu_ahb.py`).

use super::{PipKey, Wire, exact_wire, int_list, int32};
use crate::data::Data;
use crate::options::Options;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

/// Slices whose OMUX[3z+2]->OMUX[3z+0] output bridge is an MCUEDGE pip.
pub const MCU_OUTPUT_BRIDGE_SITES: [(i32, i32, i32); 7] = [
    (14, 10, 3),
    (14, 9, 7),
    (14, 11, 7),
    (16, 7, 12),
    (16, 10, 14),
    (14, 10, 10),
    (17, 8, 12),
];

pub const EXACT_PIP_CFG_FILES: [&str; 10] = [
    "mcu_ahb32_pip_cfg.csv",
    "mcu_ahb32_addr_pip_cfg.csv",
    "mcu_ahb_control_pip_cfg.csv",
    "mcu_haddr_missing_pip_cfg.csv",
    "mcu_haddr5_logic_pip_cfg.csv",
    "mcu_haddr_region_logic_pip_cfg.csv",
    "mcu_haddr3_logic_pip_cfg.csv",
    "mcu_hsize1_logic_pip_cfg.csv",
    "mcu_hwrite_hwdata1_hburst2_pip_cfg.csv",
    "mcu_haddr_full_pip_cfg.csv",
];

pub const CORRIDOR_PIP_CFG_FILES: [&str; 30] = [
    "bram_site_read_pip_cfg.csv",
    "bram_x9_haddr_pip_cfg.csv",
    "bram_x9_data5_pip_cfg.csv",
    "bram_address_gnd_terminal_pip_cfg.csv",
    "mcu_resetn_fabric_pip_cfg.csv",
    "mcu_local_int0_pip_cfg.csv",
    "mcu_local_int1_pip_cfg.csv",
    "mcu_local_int2_pip_cfg.csv",
    "mcu_local_int3_pip_cfg.csv",
    "mcu_slave_ahb_response_pip_cfg.csv",
    "mcu_slave_ahb_hrdata1_4_pip_cfg.csv",
    "mcu_slave_ahb_hrdata5_8_pip_cfg.csv",
    "mcu_slave_ahb_hrdata9_12_pip_cfg.csv",
    "mcu_slave_ahb_hrdata13_16_pip_cfg.csv",
    "mcu_slave_ahb_hrdata17_20_pip_cfg.csv",
    "mcu_slave_ahb_hrdata21_24_pip_cfg.csv",
    "mcu_slave_ahb_hrdata25_28_pip_cfg.csv",
    "mcu_slave_ahb_hrdata29_31_pip_cfg.csv",
    "mcu_slave_ahb_hrdata_grouped_full_pip_cfg.csv",
    "mcu_slave_ahb_request_control_pip_cfg.csv",
    "mcu_slave_ahb_request_control_independent_pip_cfg.csv",
    "mcu_slave_ahb_request_payload_pip_cfg.csv",
    "mcu_slave_ahb_haddr2_dynamic_pip_cfg.csv",
    "mcu_slave_ahb_haddr29_sram_base_pip_cfg.csv",
    "mcu_dma_response_all_pip_cfg.csv",
    "mcu_dma_request_all_pip_cfg.csv",
    "mcu_stop_pip_cfg.csv",
    "analog_adc0_db0_pip_cfg.csv",
    "analog_adc0_eoc_pip_cfg.csv",
    "analog_adc0_db1_pip_cfg.csv",
];

pub const EXIT_PAIR_FILES: [&str; 10] = [
    "mcu_hrdata_lanes.csv",
    "mcu_hrdata_addr_lanes.csv",
    "mcu_ahb_response_controls.csv",
    "mcu_ahb_control_exit_pairs.csv",
    "mcu_haddr_missing_exit_pairs.csv",
    "mcu_haddr_full_exit_pairs.csv",
    "bram_x9_data3_mcu_exit.csv",
    "bram_x9_data4_mcu_exit.csv",
    "bram_x9_data5_mcu_exit.csv",
    "mcu_edge_feeder_exit_pairs.csv",
];

/// `(cell_table, cfg_group, clear_selectors, set_selectors)`.
pub type ExactField = (String, String, Vec<i32>, Vec<i32>);
/// Exact pip fields keyed by `exact_wire(src) + exact_wire(dst)`, in insertion order.
pub type ExactFields = IndexMap<PipKey, ExactField>;

/// `McuRoutingMetadata`.
#[derive(Clone, Debug, Default)]
pub struct McuRoutingMetadata {
    pub exact_pips: ExactFields,
    /// `(edge_x, edge_y, edge family, edge index, src_x, src_y, src family, src index) -> selectors`.
    pub exit_pairs: IndexMap<PipKey, Vec<i32>>,
}

/// `required_chipdb_path`.
pub fn required_chipdb_path(data: &Data, filename: &str) -> Result<PathBuf> {
    let path = data.chipdb_path(filename);
    if !path.exists() {
        bail!(
            "mcu_ahb requires chipdb/{filename}; refusing to continue with missing release routing metadata"
        );
    }
    Ok(path)
}

pub(super) fn exact_field(row: &crate::csv::Row) -> Result<(PipKey, ExactField)> {
    let key = (
        exact_wire(row.req("src_wire")?)?,
        exact_wire(row.req("dst_wire")?)?,
    );
    let value = (
        row.req("cell_table")?.to_string(),
        row.req("cfg_group")?.to_string(),
        int_list(row.req("clear_selectors")?, ';')?,
        int_list(row.req("set_selectors")?, ';')?,
    );
    Ok((key, value))
}

/// `McuAhbFeature.load_exact_pip_fields`.
pub fn load_exact_pip_fields(data: &Data) -> Result<ExactFields> {
    let mut fields = ExactFields::new();
    for filename in EXACT_PIP_CFG_FILES {
        let table = data.table(&required_chipdb_path(data, filename)?)?;
        for row in table.rows() {
            let (key, value) = exact_field(&row)?;
            if fields.get(&key).is_some_and(|known| *known != value) {
                bail!("conflicting exact MCU corridor codeword for {key:?}");
            }
            fields.insert(key, value);
        }
    }
    Ok(fields)
}

fn merge_field(
    fields: &mut ExactFields,
    key: PipKey,
    value: ExactField,
    label: &str,
) -> Result<()> {
    if fields.get(&key).is_some_and(|known| *known != value) {
        bail!("conflicting exact {label} codeword for {key:?}");
    }
    fields.insert(key, value);
    Ok(())
}

static EDGE_RES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(BBMUX[A-Z]+)0*([0-9]+)$").unwrap());
static SRC_RES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z]+)0*([0-9]+)$").unwrap());

/// `McuAhbFeature.load_routing_metadata`.
///
/// `ambiguous_exact_pips` is `selector_injectivity.ambiguous_exact_pips(chipdb_root)`
/// (`(src_wire, dst_wire) -> reason`). `q32_boundary_exit_pairs` is
/// `q32_pads.BOUNDARY_EXIT_PAIRS` in order, given only when `AGRV2K_DEVICE` is `AGRV2KQ32`.
pub fn load_routing_metadata(
    data: &Data,
    options: &Options,
    supplemental_fields: &[&ExactFields],
    ambiguous_exact_pips: &BTreeMap<(String, String), String>,
    q32_boundary_exit_pairs: Option<&[(PipKey, Vec<i32>)]>,
) -> Result<McuRoutingMetadata> {
    let mut fields = load_exact_pip_fields(data)?;
    for filename in CORRIDOR_PIP_CFG_FILES {
        if filename == "bram_site_read_pip_cfg.csv"
            && !options.enabled("AGRV2K_BRAM_SITE_READ_PATHS")
        {
            continue;
        }
        let table = data.table(&required_chipdb_path(data, filename)?)?;
        for (row_index, row) in table.rows().enumerate() {
            if filename == "bram_x9_haddr_pip_cfg.csv"
                && row_index >= 21
                && !options.enabled("AGRV2K_X9_FULL_ADDRESS")
            {
                continue;
            }
            let (key, value) = exact_field(&row)?;
            merge_field(&mut fields, key, value, "MCU corridor")?;
        }
    }
    for supplemental in supplemental_fields {
        for (key, value) in supplemental.iter() {
            merge_field(&mut fields, key.clone(), value.clone(), "MCU GPIO corridor")?;
        }
    }
    for (source, destination) in ambiguous_exact_pips.keys() {
        let key = (exact_wire(source)?, exact_wire(destination)?);
        fields.shift_remove(&key);
    }

    let mut exit_pairs: IndexMap<PipKey, Vec<i32>> = IndexMap::new();
    for filename in EXIT_PAIR_FILES {
        let table = data.table(&required_chipdb_path(data, filename)?)?;
        for row in table.rows() {
            let edge_res = row.req("edge_res")?;
            let src_res = row.req("src_res")?;
            let (Some(edge), Some(source)) =
                (EDGE_RES.captures(edge_res), SRC_RES.captures(src_res))
            else {
                bail!("bad {filename} resource: {src_res} -> {edge_res}");
            };
            let edge_wire: Wire = (
                int32(row.req("edge_x")?)?,
                int32(row.req("edge_y")?)?,
                edge[1].to_string(),
                int32(&edge[2])?,
            );
            let source_wire: Wire = (
                int32(row.req("src_x")?)?,
                int32(row.req("src_y")?)?,
                source[1].to_string(),
                int32(&source[2])?,
            );
            let key = (edge_wire, source_wire);
            let selectors = int_list(row.req("selectors")?, ';')?;
            if let Some(known) = exit_pairs.get(&key)
                && *known != selectors
            {
                bail!(
                    "conflicting exact boundary exit-pair codeword for {key:?}: {known:?} then {selectors:?} ({filename})"
                );
            }
            exit_pairs.insert(key, selectors);
        }
    }
    if let Some(q32) = q32_boundary_exit_pairs {
        for (key, selectors) in q32 {
            if exit_pairs.get(key).is_some_and(|known| known != selectors) {
                bail!("q32_pads boundary exit pair contradicts the chipdb: {key:?}");
            }
            exit_pairs.insert(key.clone(), selectors.clone());
        }
    }
    Ok(McuRoutingMetadata {
        exact_pips: fields,
        exit_pairs,
    })
}
