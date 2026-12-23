//! PIOC special function register addresses and bit numbers.
//!
//! Names follow WCH's PIOC manual so WASM53B sources assemble unchanged. The
//! assembler predefines every name in [`SYMBOLS`]. Host-side register offsets
//! from `PIOC_BASE` equal these SFR addresses for the host-visible registers.

/// Indirect data port addressed by [`INDIR_ADDR`].
pub const INDIR_PORT: u8 = 0x00;
/// Indirect data port addressed by [`INDIR_ADDR2`]; auto-increments on `MOV`/`MOVA`.
pub const INDIR_PORT2: u8 = 0x01;
/// Low byte of the program counter.
pub const PRG_COUNT: u8 = 0x02;
/// Status: carry, zero, general bits X/Y, stack-used, timeout-reset enable.
pub const STATUS_REG: u8 = 0x03;
/// Indirect address 1, also the `BP1F`/`BG1F` bit register and `RDCODE` address.
pub const INDIR_ADDR: u8 = 0x04;
/// Timer 0 count.
pub const TMR0_COUNT: u8 = 0x05;
/// Timer 0 control and level-change enables.
pub const TIMER_CTRL: u8 = 0x06;
/// Timer 0 reload or PWM compare value.
pub const TMR0_INIT: u8 = 0x07;
/// Bit codec period (bits 6..0, in clocks; measured, the manual says plus one)
/// and next TX bit (bit 7).
pub const BIT_CYCLE: u8 = 0x08;
/// Indirect address 2.
pub const INDIR_ADDR2: u8 = 0x09;
/// Pin directions, pull-ups and host-defined mode bits.
pub const PORT_DIR: u8 = 0x0a;
/// Pin outputs and input/compare status.
pub const PORT_IO: u8 = 0x0b;
/// Bit codec configuration and period status.
pub const BIT_CONFIG: u8 = 0x0c;
/// Host control (bits 0..4) and handshake/interrupt status (bits 5..7).
pub const SYS_CFG: u8 = 0x1c;
/// PIOC-to-host mailbox byte.
pub const CTRL_RD: u8 = 0x1d;
/// Host-to-PIOC mailbox byte.
pub const CTRL_WR: u8 = 0x1e;
/// Shared byte usable by `BP2F`/`BG2F`.
pub const DATA_EXCH: u8 = 0x1f;
/// First of the 32 shared data registers.
pub const DATA_REG0: u8 = 0x20;
/// Number of shared data registers.
pub const DATA_REGS: usize = 32;

/// `STATUS_REG` bits.
pub mod status {
    /// Reset the PIOC when the timer overflows during `WAITB`.
    pub const EN_TOUT_RST: u8 = 5;
    /// The hardware stack holds at least one entry.
    pub const STACK_USED: u8 = 4;
    /// General bit Y; kept across PIOC resets.
    pub const GP_BIT_Y: u8 = 3;
    /// Zero flag.
    pub const FLAG_Z: u8 = 2;
    /// General bit X; kept across PIOC resets.
    pub const GP_BIT_X: u8 = 1;
    /// Carry/borrow flag.
    pub const FLAG_C: u8 = 0;
}

/// `TIMER_CTRL` bits.
pub mod timer {
    /// IO1 level change wakes the PIOC.
    pub const EN_LEVEL1: u8 = 7;
    /// IO0 level change wakes the PIOC.
    pub const EN_LEVEL0: u8 = 6;
    /// Timer 0 counts.
    pub const TMR0_ENABLE: u8 = 5;
    /// Timer 0 drives IO0.
    pub const TMR0_OUT_EN: u8 = 4;
    /// 0: timer (reload) mode, 1: PWM mode.
    pub const TMR0_MODE: u8 = 3;
}

/// `PORT_DIR` bits.
pub mod dir {
    /// IO1 pull-up.
    pub const PU1: u8 = 3;
    /// IO0 pull-up.
    pub const PU0: u8 = 2;
    /// IO1 is an output.
    pub const DIR1: u8 = 1;
    /// IO0 is an output.
    pub const DIR0: u8 = 0;
}

/// `PORT_IO` bits.
pub mod io {
    /// IO1 input XOR IO0 input.
    pub const IN_XOR: u8 = 7;
    /// Decoded codec bit received on IO0.
    pub const BIT_RX_I0: u8 = 6;
    /// IO1 input level.
    pub const IN1: u8 = 5;
    /// IO0 input level.
    pub const IN0: u8 = 4;
    /// IO1 input differs from OUT1.
    pub const XOR1: u8 = 3;
    /// IO0 input differs from OUT0.
    pub const XOR0: u8 = 2;
    /// IO1 output level.
    pub const OUT1: u8 = 1;
    /// IO0 output level.
    pub const OUT0: u8 = 0;
}

/// `BIT_CONFIG` bits.
pub mod codec {
    /// Encode `BIT_TX_O0` onto IO0; otherwise decode IO0.
    pub const TX_EN: u8 = 7;
    /// 0: PWM duty (25 %/75 %), 1: Manchester.
    pub const CODE_MOD: u8 = 6;
    /// Sample inputs half a clock early.
    pub const IN_EDGE: u8 = 5;
    /// In the last quarter of the bit period.
    pub const CYC_TAIL: u8 = 4;
}

/// `SYS_CFG` bits.
pub mod sys {
    /// PIOC interrupt request to the host (PIOC-controlled).
    pub const INT_REQ: u8 = 7;
    /// PIOC wrote `CTRL_RD`; the host has not read it.
    pub const DATA_SW_MR: u8 = 6;
    /// Host wrote `CTRL_WR`; the PIOC has not read it.
    pub const DATA_MW_SR: u8 = 5;
    /// Host-defined configuration bit.
    pub const MST_CFG_B4: u8 = 4;
    /// IO1 is controlled by the PIOC.
    pub const MST_IO_EN1: u8 = 3;
    /// IO0 is controlled by the PIOC.
    pub const MST_IO_EN0: u8 = 2;
    /// Hold the PIOC in reset.
    pub const MST_RESET: u8 = 1;
    /// Clock the PIOC; also hands the 4 KiB SRAM to it.
    pub const MST_CLK_GATE: u8 = 0;
}

/// `WAITB` conditions.
pub mod wait {
    /// Until the host has read `CTRL_RD`.
    pub const DATA_SW_MR_0: u8 = 0;
    /// Until the codec reaches the last quarter of a bit.
    pub const BIT_CYC_TAIL_1: u8 = 1;
    /// Until a falling edge on IO0 (clears the record).
    pub const PORT_I0_FALL: u8 = 2;
    /// Until a rising edge on IO0 (clears the record).
    pub const PORT_I0_RISE: u8 = 3;
    /// Until the host has written `CTRL_WR`.
    pub const DATA_MW_SR_1: u8 = 4;
    /// Until IO1 differs from OUT1.
    pub const PORT_XOR1_1: u8 = 5;
    /// Until IO0 equals OUT0.
    pub const PORT_XOR0_0: u8 = 6;
    /// Until IO0 differs from OUT0.
    pub const PORT_XOR0_1: u8 = 7;
}

/// Predefined assembler symbols, using WCH's names.
pub const SYMBOLS: &[(&str, u16)] = &[
    ("SFR_INDIR_PORT", INDIR_PORT as u16),
    ("SFR_INDIR_PORT2", INDIR_PORT2 as u16),
    ("SFR_PRG_COUNT", PRG_COUNT as u16),
    ("SFR_STATUS_REG", STATUS_REG as u16),
    ("SFR_INDIR_ADDR", INDIR_ADDR as u16),
    ("SFR_TMR0_COUNT", TMR0_COUNT as u16),
    ("SFR_TIMER_CTRL", TIMER_CTRL as u16),
    ("SFR_TMR0_INIT", TMR0_INIT as u16),
    ("SFR_BIT_CYCLE", BIT_CYCLE as u16),
    ("SFR_INDIR_ADDR2", INDIR_ADDR2 as u16),
    ("SFR_PORT_DIR", PORT_DIR as u16),
    ("SFR_PORT_IO", PORT_IO as u16),
    ("SFR_BIT_CONFIG", BIT_CONFIG as u16),
    ("SFR_SYS_CFG", SYS_CFG as u16),
    ("SFR_CTRL_RD", CTRL_RD as u16),
    ("SFR_CTRL_WR", CTRL_WR as u16),
    ("SFR_DATA_EXCH", DATA_EXCH as u16),
    ("SB_EN_TOUT_RST", 5),
    ("SB_STACK_USED", 4),
    ("SB_GP_BIT_Y", 3),
    ("SB_FLAG_Z", 2),
    ("SB_GP_BIT_X", 1),
    ("SB_FLAG_C", 0),
    ("SB_EN_LEVEL1", 7),
    ("SB_EN_LEVEL0", 6),
    ("SB_TMR0_ENABLE", 5),
    ("SB_TMR0_OUT_EN", 4),
    ("SB_TMR0_MODE", 3),
    ("SB_TMR0_FREQ2", 2),
    ("SB_TMR0_FREQ1", 1),
    ("SB_TMR0_FREQ0", 0),
    ("SB_BIT_TX_O0", 7),
    ("SB_BIT_CYCLE_6", 6),
    ("SB_BIT_CYCLE_5", 5),
    ("SB_BIT_CYCLE_4", 4),
    ("SB_BIT_CYCLE_3", 3),
    ("SB_BIT_CYCLE_2", 2),
    ("SB_BIT_CYCLE_1", 1),
    ("SB_BIT_CYCLE_0", 0),
    ("SB_PORT_MOD3", 7),
    ("SB_PORT_MOD2", 6),
    ("SB_PORT_MOD1", 5),
    ("SB_PORT_MOD0", 4),
    ("SB_PORT_PU1", 3),
    ("SB_PORT_PU0", 2),
    ("SB_PORT_DIR1", 1),
    ("SB_PORT_DIR0", 0),
    ("SB_PORT_IN_XOR", 7),
    ("SB_BIT_RX_I0", 6),
    ("SB_PORT_IN1", 5),
    ("SB_PORT_IN0", 4),
    ("SB_PORT_XOR1", 3),
    ("SB_PORT_XOR0", 2),
    ("SB_PORT_OUT1", 1),
    ("SB_PORT_OUT0", 0),
    ("SB_BIT_TX_EN", 7),
    ("SB_BIT_CODE_MOD", 6),
    ("SB_PORT_IN_EDGE", 5),
    ("SB_BIT_CYC_TAIL", 4),
    ("SB_BIT_CYC_CNT6", 3),
    ("SB_BIT_CYC_CNT5", 2),
    ("SB_BIT_CYC_CNT4", 1),
    ("SB_BIT_CYC_CNT3", 0),
    ("SB_INT_REQ", 7),
    ("SB_DATA_SW_MR", 6),
    ("SB_DATA_MW_SR", 5),
    ("SB_MST_CFG_B4", 4),
    ("SB_MST_IO_EN1", 3),
    ("SB_MST_IO_EN0", 2),
    ("SB_MST_RESET", 1),
    ("SB_MST_CLK_GATE", 0),
    ("BI_C_XOR_IN0", 0),
    ("BIO_FLAG_C", 0),
    ("BI_BIT_RX_I0", 1),
    ("BI_PORT_IN0", 2),
    ("BI_PORT_IN1", 3),
    ("BO_BIT_TX_O0", 1),
    ("BO_PORT_OUT0", 2),
    ("BO_PORT_OUT1", 3),
    ("WB_DATA_SW_MR_0", 0),
    ("WB_BIT_CYC_TAIL_1", 1),
    ("WB_PORT_I0_FALL", 2),
    ("WB_PORT_I0_RISE", 3),
    ("WB_DATA_MW_SR_1", 4),
    ("WB_PORT_XOR1_1", 5),
    ("WB_PORT_XOR0_0", 6),
    ("WB_PORT_XOR0_1", 7),
];

/// Name of an implemented SFR, for disassembly.
pub fn name(address: u16) -> Option<&'static str> {
    Some(match address {
        0x00 => "SFR_INDIR_PORT",
        0x01 => "SFR_INDIR_PORT2",
        0x02 => "SFR_PRG_COUNT",
        0x03 => "SFR_STATUS_REG",
        0x04 => "SFR_INDIR_ADDR",
        0x05 => "SFR_TMR0_COUNT",
        0x06 => "SFR_TIMER_CTRL",
        0x07 => "SFR_TMR0_INIT",
        0x08 => "SFR_BIT_CYCLE",
        0x09 => "SFR_INDIR_ADDR2",
        0x0a => "SFR_PORT_DIR",
        0x0b => "SFR_PORT_IO",
        0x0c => "SFR_BIT_CONFIG",
        0x1c => "SFR_SYS_CFG",
        0x1d => "SFR_CTRL_RD",
        0x1e => "SFR_CTRL_WR",
        0x1f => "SFR_DATA_EXCH",
        0x20..=0x3f => DATA_NAMES[(address - 0x20) as usize],
        _ => return None,
    })
}

const DATA_NAMES: [&str; 32] = [
    "SFR_DATA_REG0",
    "SFR_DATA_REG1",
    "SFR_DATA_REG2",
    "SFR_DATA_REG3",
    "SFR_DATA_REG4",
    "SFR_DATA_REG5",
    "SFR_DATA_REG6",
    "SFR_DATA_REG7",
    "SFR_DATA_REG8",
    "SFR_DATA_REG9",
    "SFR_DATA_REG10",
    "SFR_DATA_REG11",
    "SFR_DATA_REG12",
    "SFR_DATA_REG13",
    "SFR_DATA_REG14",
    "SFR_DATA_REG15",
    "SFR_DATA_REG16",
    "SFR_DATA_REG17",
    "SFR_DATA_REG18",
    "SFR_DATA_REG19",
    "SFR_DATA_REG20",
    "SFR_DATA_REG21",
    "SFR_DATA_REG22",
    "SFR_DATA_REG23",
    "SFR_DATA_REG24",
    "SFR_DATA_REG25",
    "SFR_DATA_REG26",
    "SFR_DATA_REG27",
    "SFR_DATA_REG28",
    "SFR_DATA_REG29",
    "SFR_DATA_REG30",
    "SFR_DATA_REG31",
];

/// Look up a predefined symbol, case-insensitively.
pub fn symbol(name: &str) -> Option<u16> {
    if let Some(n) = name
        .get(..12)
        .filter(|p| p.eq_ignore_ascii_case("SFR_DATA_REG"))
        .and_then(|_| name.get(12..))
    {
        let canonical = !n.is_empty() && n.len() <= 2 && (n == "0" || !n.starts_with('0'));
        return n
            .parse::<u16>()
            .ok()
            .filter(|v| canonical && n.bytes().all(|b| b.is_ascii_digit()) && *v < 32)
            .map(|v| 0x20 + v);
    }
    SYMBOLS
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case(name))
        .map(|&(_, v)| v)
}

#[cfg(test)]
mod tests {
    #[test]
    fn data_registers_and_names_resolve() {
        assert_eq!(super::symbol("SFR_DATA_REG0"), Some(0x20));
        assert_eq!(super::symbol("sfr_data_reg31"), Some(0x3f));
        assert_eq!(super::symbol("SFR_DATA_REG32"), None);
        assert_eq!(super::symbol("SFR_DATA_REG01"), None);
        assert_eq!(super::symbol("SFR_SYS_CFG"), Some(0x1c));
        assert_eq!(super::symbol("wb_port_i0_rise"), Some(3));
        for a in 0..0x40 {
            if let Some(n) = super::name(a) {
                assert_eq!(super::symbol(n), Some(a));
            }
        }
    }
}
