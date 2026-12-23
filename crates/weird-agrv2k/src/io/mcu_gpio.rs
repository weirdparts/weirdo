//! MCU GPIO5 corridor metadata and inactive-terminal emission (`features/mcu_gpio.py`).

use super::mcu_ahb::{ExactFields, exact_field};
use super::physical_io::PhysicalIoState;
use super::{Bit, cell_type, cells};
use crate::canvas::Canvas;
use crate::data::Data;
use crate::ownership::Writer;
use anyhow::{Result, bail};
use serde_json::Value;
use std::collections::BTreeSet;

pub const CFG_FILES: [&str; 13] = [
    "mcu_gpio4_request_pip_cfg.csv",
    "mcu_gpio5_loop_pip_cfg.csv",
    "mcu_gpio5_loop_l48_pip_cfg.csv",
    "mcu_gpio5_lane0_l48_pip_cfg.csv",
    "mcu_uart0_tx_l48_pip_cfg.csv",
    "mcu_uart1_tx_l48_pip_cfg.csv",
    "mcu_uart2_tx_l48_pip_cfg.csv",
    "mcu_spi0_tx_l48_pip_cfg.csv",
    "mcu_spi0_rx_l48_pip_cfg.csv",
    "mcu_spi1_tx_l48_pip_cfg.csv",
    "mcu_spi1_rx_l48_pip_cfg.csv",
    "mcu_i2c0_l48_pip_cfg.csv",
    "mcu_i2c1_l48_pip_cfg.csv",
];

#[derive(Clone, Debug, Default)]
pub struct McuGpioState {
    pub sets: Vec<Bit>,
}

/// `mark_spi_miso_pad_input`.
pub fn mark_spi_miso_pad_input(
    module: &Value,
    physical_io_state: Option<&mut PhysicalIoState>,
) -> Result<()> {
    let types = ["MCU_SPI0_MISO_INPUT", "MCU_SPI1_MISO_INPUT"];
    if !cells(module).any(|cell| cell_type(cell).is_some_and(|t| types.contains(&t))) {
        return Ok(());
    }
    let Some(state) = physical_io_state else {
        bail!("SPI MISO input requires prepared physical_io state")
    };
    let pad_key = (18, 13, 7, 18, 9, 56);
    let Some((_cfg, _selectors, set_bits, clear_bits)) = state.pad_input_edge.get(&pad_key) else {
        bail!("SPI MISO input has no characterized PIN17 pad codeword");
    };
    let used = (pad_key, set_bits.clone(), clear_bits.clone());
    state.pad_input_used.insert(used);
    Ok(())
}

/// `McuGpioFeature.load_exact_pip_fields`.
pub fn load_exact_pip_fields(data: &Data) -> Result<ExactFields> {
    let mut fields = ExactFields::new();
    for filename in CFG_FILES {
        let path = data.chipdb_path(filename);
        if !path.exists() {
            bail!(
                "mcu_gpio requires chipdb/{filename}; refusing to continue with missing release routing metadata"
            );
        }
        let table = data.table(&path)?;
        for row in table.rows() {
            let (key, value) = exact_field(&row)?;
            if fields.get(&key).is_some_and(|known| *known != value) {
                bail!("conflicting exact MCU GPIO codeword for {key:?}");
            }
            fields.insert(key, value);
        }
    }
    Ok(fields)
}

/// `McuGpioFeature.prepare`. `mcu_cells` looks up `routing.load_mcu_cells()[(x, y, mux, sel)]`.
pub fn prepare(
    module: &Value,
    mcu_cells: impl Fn(i32, i32, &str, i32) -> Option<Bit>,
    mut physical_io_state: Option<&mut PhysicalIoState>,
) -> Result<McuGpioState> {
    let mut state = McuGpioState::default();
    let source_types = [
        "MCU_GPIO5_OUT_DATA0",
        "MCU_GPIO5_OUT_EN0",
        "MCU_GPIO5_OUT_DATA1",
        "MCU_GPIO5_OUT_EN1",
    ];
    if cells(module).any(|cell| cell_type(cell).is_some_and(|t| source_types.contains(&t))) {
        for mux in [0, 1, 3, 4, 5, 6, 7] {
            let Some(bit) = mcu_cells(9, 5, &format!("BBMUXS{mux}"), 8) else {
                bail!("missing characterized GPIO5 inactive-terminal default BBMUXS{mux}[8]");
            };
            state.sets.push(bit);
        }
    }

    mark_spi_miso_pad_input(module, physical_io_state.as_deref_mut())?;

    let i2c_inputs: [(&str, (i32, i32, i32, i32, i32, i32)); 4] = [
        ("MCU_I2C0_SCL_INPUT", (19, 13, 2, 19, 9, 20)),
        ("MCU_I2C0_SDA_INPUT", (20, 13, 4, 20, 9, 26)),
        ("MCU_I2C1_SCL_INPUT", (19, 13, 2, 19, 9, 20)),
        ("MCU_I2C1_SDA_INPUT", (20, 13, 4, 20, 9, 26)),
    ];
    let present: BTreeSet<&str> = cells(module)
        .filter_map(cell_type)
        .filter(|t| i2c_inputs.iter().any(|(name, _)| name == t))
        .collect();
    if !present.is_empty() && physical_io_state.is_none() {
        bail!("typed I2C input requires prepared physical_io state");
    }
    for cell_type in present {
        let pad_key = i2c_inputs
            .iter()
            .find(|(name, _)| *name == cell_type)
            .unwrap()
            .1;
        let state = physical_io_state.as_deref_mut().unwrap();
        let Some((_cfg, _selectors, set_bits, clear_bits)) = state.pad_input_edge.get(&pad_key)
        else {
            bail!("{cell_type} has no characterized physical pad codeword");
        };
        let used = (pad_key, set_bits.clone(), clear_bits.clone());
        state.pad_input_used.insert(used);
    }
    Ok(state)
}

pub fn writable_bits(state: &McuGpioState) -> BTreeSet<Bit> {
    state.sets.iter().copied().collect()
}

pub fn emit_bitstream(canvas: &mut Canvas, writer: &Writer, state: &McuGpioState) -> Result<usize> {
    let mut count = 0;
    for &(byte, mask) in &state.sets {
        if byte < canvas.image.len() {
            canvas.set(writer, byte, mask, "PIP")?;
            count += 1;
        }
    }
    Ok(count)
}
