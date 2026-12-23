//! `features/mcu_gpio.py` `add_architecture` (called from the MCU AHB
//! feature): GPIO/peripheral boundary corridors.

use super::Arch;
use super::mcu_ahb::{dst_xy, last_part, py_str_list};
use anyhow::{Result, bail};
use indexmap::IndexMap;
use regex::Regex;
use std::sync::LazyLock;

struct St {
    ban_skipped: Vec<String>,
    n_mpip: usize,
}

/// One `(src_wire, dst_wire)` row.
type Hop = (String, String);

impl St {
    /// `_add_pip`: false (nothing recorded) for a banned hop.
    fn add_pip(
        &mut self,
        a: &mut Arch,
        name: &str,
        src: &str,
        dst: &str,
        loc: (i64, i64),
        exact: bool,
    ) -> bool {
        let denied = if exact {
            a.routing.is_edge_blacklisted_wires(src, dst)
        } else {
            a.routing.is_blacklisted_wires(src, dst)
        };
        if denied {
            self.ban_skipped.push(name.to_string());
            return false;
        }
        let delay = a.routing.wire_delay(last_part(src));
        a.rec
            .add_pip(name, "MCUEDGE", src, dst, delay, Some((loc.0, loc.1, 0)));
        true
    }

    /// The common hop body; false for a skipped row.
    fn hop(&mut self, a: &mut Arch, src: &str, dst: &str, exact: bool) -> bool {
        let dm = dst_xy(dst);
        if !a.wires.contains(src) || !a.wires.contains(dst) || dm.is_none() {
            return false;
        }
        let nm = format!("{src}.{dst}");
        if !a.seen_pips.contains(&nm) && self.add_pip(a, &nm, src, dst, dm.unwrap(), exact) {
            a.seen_pips.insert(nm);
            self.n_mpip += 1;
        }
        true
    }

    /// Load a path table grouped by `signal` (`collections.defaultdict(list)`),
    /// optionally keeping only one signal. Returns `(groups, loaded, skipped)`.
    fn load(
        &mut self,
        a: &mut Arch,
        name: &str,
        exact: bool,
        only: Option<&str>,
    ) -> Result<(IndexMap<String, Vec<Hop>>, usize, usize)> {
        let t = a.data.table(&a.data.chipdb.join(name))?;
        let mut groups: IndexMap<String, Vec<Hop>> = IndexMap::new();
        let (mut n, mut skip) = (0, 0);
        for r in t.rows() {
            let signal = r.req("signal")?;
            if only.is_some_and(|s| s != signal) {
                continue;
            }
            let (src, dst) = (r.req("src_wire")?, r.req("dst_wire")?);
            groups
                .entry(signal.to_string())
                .or_default()
                .push((src.to_string(), dst.to_string()));
            if self.hop(a, src, dst, exact) {
                n += 1;
            } else {
                skip += 1;
            }
        }
        Ok((groups, n, skip))
    }
}

/// First source of a signal's path, if it is a wire.
fn first_src(a: &Arch, groups: &IndexMap<String, Vec<Hop>>, signal: &str) -> Option<String> {
    groups
        .get(signal)
        .and_then(|p| p.first())
        .map(|h| h.0.clone())
        .filter(|w| a.wires.contains(w))
}

/// Last destination of a signal's path, if it is a wire.
fn last_dst(a: &Arch, groups: &IndexMap<String, Vec<Hop>>, signal: &str) -> Option<String> {
    groups
        .get(signal)
        .and_then(|p| p.last())
        .map(|h| h.1.clone())
        .filter(|w| a.wires.contains(w))
}

fn require(a: &Arch, name: &str) -> Result<()> {
    if !a.data.chipdb.join(name).exists() {
        bail!("mcu_gpio requires chipdb/{name} for device {}", a.dev.name);
    }
    Ok(())
}

static COLUMN_EXIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^X13Y(\d+)_(InputMUX|BufMUX)(\d+)\.X(\d+)Y(\d+)_RMUX(\d+)$").unwrap()
});

/// `q32_pads.MCU_LANE_PIPS` in a reproducible order.
///
/// The Python builds part of this tuple by iterating a set of tuples that
/// contain strings (`_column` in q32_pads, the x = 13 column exits), so the
/// order of those hops changes from run to run with string hashing. Each such
/// run of consecutive column-exit hops leaving one source wire is sorted here.
fn q32_lane_pips() -> Vec<(&'static str, &'static str)> {
    let mut pips: Vec<(&str, &str)> = crate::q32::lane_order::MCU_LANE_PIPS.to_vec();
    let is_column = |p: &(&str, &str)| COLUMN_EXIT.is_match(&format!("{}.{}", p.0, p.1));
    let mut i = 0;
    while i < pips.len() {
        if !is_column(&pips[i]) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < pips.len() && is_column(&pips[j]) && pips[j].0 == pips[i].0 {
            j += 1;
        }
        pips[i..j].sort();
        i = j;
    }
    pips
}

pub fn add_architecture(a: &mut Arch) -> Result<()> {
    let mut st = St {
        ban_skipped: Vec::new(),
        n_mpip: a.mcu.mcu_pip_count,
    };
    let l48 = a.dev.name == "AGRV2KL48";

    // GPIO5 boundary unit.
    let gpio5 = if l48 {
        "mcu_gpio5_loop_l48_paths.csv"
    } else {
        "mcu_gpio5_loop_paths.csv"
    };
    if !a.data.chipdb.join(gpio5).exists() {
        bail!("mcu_gpio requires chipdb/{gpio5} for device {}", a.dev.name);
    }
    let (g, n, mut skip) = st.load(a, gpio5, false, None)?;
    match first_src(a, &g, "gpio5_io_out_data") {
        Some(w) => {
            a.mcu.bit_entry.insert(259, w);
        }
        None => skip += 1,
    }
    match first_src(a, &g, "gpio5_io_out_en") {
        Some(w) => {
            a.mcu.bit_entry.insert(260, w);
        }
        None => skip += 1,
    }
    match last_dst(a, &g, "gpio5_io_in") {
        Some(w) => {
            a.mcu.bit_exit.insert(261, w);
        }
        None => skip += 1,
    }
    a.print(format!(
        "AGRV2K arch: loaded {n} GPIO5 boundary hop(s) from {gpio5} ({skip} skipped)"
    ));

    // GPIO4 request corridor (opt-in).
    if a.opts.enabled("AGRV2K_MCU_GPIO4_REQUEST_PATHS") {
        let name = "mcu_gpio4_request_paths.csv";
        if !a.data.chipdb.join(name).exists() {
            bail!("mcu_gpio requires chipdb/{name}");
        }
        let (g, n, mut skip) = st.load(a, name, true, None)?;
        match first_src(a, &g, "gpio4_io_out_data") {
            Some(w) => {
                a.mcu.bit_entry.insert(296, w);
            }
            None => skip += 1,
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} GPIO4 request boundary hop(s) from {name} ({skip} skipped)"
        ));
    }

    // L48 GPIO5 lane 0.
    if l48 {
        let name = "mcu_gpio5_lane0_l48_paths.csv";
        require(a, name)?;
        let (g, n, mut skip) = st.load(a, name, false, None)?;
        for (signal, bit) in [("gpio5_io_out_data", 262), ("gpio5_io_out_en", 263)] {
            match first_src(a, &g, signal) {
                Some(w) => {
                    a.mcu.bit_entry.insert(bit, w);
                }
                None => skip += 1,
            }
        }
        a.print(format!(
            "AGRV2K arch: loaded {n} GPIO5 lane0 hop(s) from {name} ({skip} skipped)"
        ));

        // UART transmitters.
        for (controller, name, lanes) in [
            (
                "UART0",
                "mcu_uart0_tx_l48_paths.csv",
                [("uart0_txd_data", 264), ("uart0_txd_oe", 265)],
            ),
            (
                "UART1",
                "mcu_uart1_tx_l48_paths.csv",
                [("uart1_txd_data", 292), ("uart1_txd_oe", 293)],
            ),
            (
                "UART2",
                "mcu_uart2_tx_l48_paths.csv",
                [("uart2_txd_data", 294), ("uart2_txd_oe", 295)],
            ),
        ] {
            require(a, name)?;
            let (g, n, mut skip) = st.load(a, name, true, None)?;
            for (signal, bit) in lanes {
                match first_src(a, &g, signal) {
                    Some(w) => {
                        a.mcu.bit_entry.insert(bit, w);
                    }
                    None => skip += 1,
                }
            }
            a.print(format!(
                "AGRV2K arch: loaded {n} {controller} TX boundary hop(s) from {name} ({skip} skipped)"
            ));
        }
    }

    // Q32 processor lanes.
    if a.dev.name == "AGRV2KQ32" {
        for (src, dst) in q32_lane_pips() {
            let nm = format!("{src}.{dst}");
            if !a.wires.contains(src) || !a.wires.contains(dst) {
                bail!("Q32 processor lane wire missing: {nm}");
            }
            let Some(loc) = dst_xy(dst) else {
                bail!("Q32 processor lane wire has no tile: {dst}");
            };
            if !a.seen_pips.contains(&nm) && st.add_pip(a, &nm, src, dst, loc, true) {
                a.seen_pips.insert(nm);
                st.n_mpip += 1;
            }
        }
        for (_, (index, entry, exit)) in crate::q32::tables::MCU_LANES {
            if let Some(e) = entry {
                a.mcu.bit_entry.insert(i64::from(*index), e.to_string());
            }
            if let Some(x) = exit {
                a.mcu.bit_exit.insert(i64::from(*index), x.to_string());
            }
        }
    }

    if l48 {
        // SPI0 / SPI1 master TX.
        for (label, name, lanes) in [
            (
                "SPI0",
                "mcu_spi0_tx_l48_paths.csv",
                [
                    ("spi0_sck_data", 266),
                    ("spi0_sck_oe", 267),
                    ("spi0_csn_data", 268),
                    ("spi0_csn_oe", 269),
                    ("spi0_mosi_data", 270),
                    ("spi0_mosi_oe", 271),
                ],
            ),
            (
                "SPI1",
                "mcu_spi1_tx_l48_paths.csv",
                [
                    ("spi1_sck_data", 273),
                    ("spi1_sck_oe", 274),
                    ("spi1_csn_data", 275),
                    ("spi1_csn_oe", 276),
                    ("spi1_mosi_data", 277),
                    ("spi1_mosi_oe", 278),
                ],
            ),
        ] {
            require(a, name)?;
            let (g, n, mut skip) = st.load(a, name, true, None)?;
            for (signal, bit) in lanes {
                match first_src(a, &g, signal) {
                    Some(w) => {
                        a.mcu.bit_entry.insert(bit, w);
                    }
                    None => skip += 1,
                }
            }
            a.print(format!(
                "AGRV2K arch: loaded {n} {label} TX boundary hop(s) from {name} ({skip} skipped)"
            ));
        }

        // SPI0 / SPI1 MISO sinks.
        for (label, name, signal, bit) in [
            ("SPI0", "mcu_spi0_rx_l48_paths.csv", "spi0_miso_input", 272),
            ("SPI1", "mcu_spi1_rx_l48_paths.csv", "spi1_miso_input", 279),
        ] {
            require(a, name)?;
            let (g, n, mut skip) = st.load(a, name, true, Some(signal))?;
            match last_dst(a, &g, signal) {
                Some(w) => {
                    a.mcu.bit_exit.insert(bit, w);
                }
                None => skip += 1,
            }
            a.print(format!(
                "AGRV2K arch: loaded {n} {label} RX boundary hop(s) from {name} ({skip} skipped)"
            ));
        }

        // I2C0 / I2C1 open-drain compositions.
        for (label, name, prefix, base) in [
            ("I2C0", "mcu_i2c0_l48_paths.csv", "i2c0", 280),
            ("I2C1", "mcu_i2c1_l48_paths.csv", "i2c1", 286),
        ] {
            require(a, name)?;
            let (g, n, mut skip) = st.load(a, name, true, None)?;
            let lanes = [
                ("scl_data", 0, true),
                ("scl_oe", 1, true),
                ("scl_input", 2, false),
                ("sda_data", 3, true),
                ("sda_oe", 4, true),
                ("sda_input", 5, false),
            ];
            for (suffix, offset, entry) in lanes {
                let signal = format!("{prefix}_{suffix}");
                let bit = base + offset;
                if entry {
                    match first_src(a, &g, &signal) {
                        Some(w) => {
                            a.mcu.bit_entry.insert(bit, w);
                        }
                        None => skip += 1,
                    }
                } else {
                    match last_dst(a, &g, &signal) {
                        Some(w) => {
                            a.mcu.bit_exit.insert(bit, w);
                        }
                        None => skip += 1,
                    }
                }
            }
            a.print(format!(
                "AGRV2K arch: loaded {n} {label} bidirectional boundary hop(s) from {name} ({skip} skipped)"
            ));
        }
    }

    if !st.ban_skipped.is_empty() {
        let mut sorted = st.ban_skipped.clone();
        sorted.sort();
        a.print(format!(
            "AGRV2K arch: edge blacklist removed {} GPIO5 boundary hop(s): {}",
            st.ban_skipped.len(),
            py_str_list(&sorted)
        ));
    }
    a.mcu.mcu_pip_count = st.n_mpip;
    Ok(())
}
