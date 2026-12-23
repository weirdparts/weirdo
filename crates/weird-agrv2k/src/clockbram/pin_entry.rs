//! Exact Q32 PIN21 input corridor for five physical clock buffers.
//!
//! This is a bounded route, not a rule for other pin/buffer pairs. Every wire
//! is reserved exclusively, including the fabric and BRAM-tile crossings.

use crate::{cells::Bit, data::Data};
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

/// Highest input rate exercised with the plain and gated paths.
pub const MAX_HZ: u32 = 6_000_000;
pub const CELL: &str = "AG32_PIN_CLKBUF0";
pub const BEL: &str = "X22Y4_PIN_CLKBUF0";
pub const PAD_BEL: &str = "X0Y1_IPAD0";
/// Default buffer-zero route.
pub const WIRES: [&str; 10] = [
    "X0Y1_InputMUX00",
    "X1Y1_RMUX09",
    "X1Y4_RMUX38",
    "X5Y4_RMUX51",
    "X9Y4_RMUX15",
    "X13Y4_RMUX68",
    "X17Y4_RMUX91",
    "X21Y4_RMUX95",
    "X21Y4_OMUX15",
    "X22Y4_IOMUX00",
];
const TABLE: &str = "q32_pin21_clock_entry.csv";
const DIGEST: &str = "67651cf100fcdf4ae8346e34e1880d46641bbd02f29c35524624494031ce5f88";
pub type Fields = BTreeMap<String, Vec<(Bit, bool)>>;

pub(crate) const BUFFER_OPTION: &str = "AGRV2K_PIN_BUFFER";

/// Logical GCLK0 can occupy one of five vendor-routed physical buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Buffer(u8);

impl Buffer {
    pub(crate) const DEFAULT: Self = Self(0);
    pub(crate) const SECOND: Self = Self(1);

    pub(crate) fn select(value: Option<&str>) -> Result<Self> {
        match value.unwrap_or("0").as_bytes() {
            [n @ b'0'..=b'4'] => Ok(Self(n - b'0')),
            _ => anyhow::bail!("external clock buffer must be in 0..=4"),
        }
    }

    pub(crate) fn index(self) -> u8 {
        self.0
    }

    pub(crate) fn wires(self) -> [&'static str; 10] {
        let mut wires = WIRES;
        let tail = match self.0 {
            0 => return wires,
            1 => [
                "X17Y4_RMUX81",
                "X21Y4_RMUX28",
                "X21Y4_OMUX04",
                "X22Y4_IOMUX02",
            ],
            2 => [WIRES[6], WIRES[7], WIRES[8], "X22Y4_IOMUX04"],
            3 => [WIRES[6], "X21Y4_RMUX89", "X21Y4_OMUX14", "X22Y4_IOMUX06"],
            4 => [WIRES[6], "X21Y4_RMUX89", "X21Y4_OMUX14", "X22Y4_IOMUX08"],
            _ => unreachable!(),
        };
        wires[6..].copy_from_slice(&tail);
        wires
    }

    pub(crate) fn edges(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let wires = self.wires();
        wires.into_iter().zip(wires.into_iter().skip(1))
    }

    // GclkDMUX and the inactive enable input, measured in the five vendor images.
    pub(crate) fn global_bits(self) -> [Bit; 3] {
        let offset = usize::from(self.0) * 696;
        [
            (66518 + offset, 16),
            (66634 + offset, 16),
            // IOMUX01/03/05/07/09 selector 9 skips four rows after IOMUX05.
            ([67793, 68489, 69185, 70345, 71041][usize::from(self.0)], 4),
        ]
    }
}

/// Edges of the default buffer-zero route.
pub fn edges() -> impl Iterator<Item = (&'static str, &'static str)> {
    Buffer(0).edges()
}

/// Authenticated selectors for the default buffer-zero route.
pub fn configuration(data: &Data) -> Result<Fields> {
    Buffer(0).configuration(data)
}

/// External source timing is supplied in Hz; CPU PLL settings remain separate.
pub fn validate_options(options: &crate::Options) -> Result<u32> {
    ensure!(
        options.env("AGRV2K_DEVICE") == Some("AGRV2KQ32"),
        "PIN21 clock profile requires Q32"
    );
    ensure!(
        options.integer("AGRV2K_CLK_SEAM")? == 0,
        "PIN21 clock profile requires logical selector 0"
    );
    super::enable_entry::Pin5::select(
        options.env("AGRV2K_PIN_ENABLE5"),
        options.env(super::enable_entry::CLOCK_OPTION),
        Buffer::select(options.env(BUFFER_OPTION))?,
        options.env(super::enable_entry::SECOND_BUFFER_OPTION),
    )?;
    let hz = options
        .env("AGRV2K_PIN_CLOCK_HZ")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|hz| (1..=MAX_HZ).contains(hz))
        .ok_or_else(|| {
            anyhow::anyhow!("PIN21 clock requires AGRV2K_PIN_CLOCK_HZ in 1..={MAX_HZ}")
        })?;
    ensure!(
        options.env("AGRV2K_CORE_DIVIDER").is_none() && options.env("AGRV2K_FAST_MHZ").is_none(),
        "PIN21 clock profile does not admit core/processor clock splitting"
    );
    Ok(hz)
}

/// Logic tiles with a line-zero tap on the Q32 die. Column 13 is RAM.
pub fn has_tap(x: i64, y: i64) -> bool {
    matches!((x, y), (1..=12, 1..=4) | (14..=20, 1..=12))
}

impl Buffer {
    /// Authenticate full selector codewords, including each field's zero bits.
    pub(crate) fn configuration(self, data: &Data) -> Result<Fields> {
        let mut fields = Fields::new();
        for (table, digest) in [
            (TABLE, DIGEST),
            (
                "q32_pin21_clock_alternates.csv",
                "a512e3fc3a0d38e84eac7a2f8ad877c59fdbf7153697dfdc4298ffc63970bc12",
            ),
        ]
        .into_iter()
        .take(if self.0 == 0 { 1 } else { 2 })
        {
            let text = data.text(&data.chipdb_path(table))?;
            ensure!(
                crate::py::sha256_hex(text.as_bytes()) == digest,
                "PIN21 clock-entry table digest mismatch"
            );
            let table = crate::csv::Table::parse(&text);
            for row in table.rows() {
                let src = row.req("source")?;
                let dst = row.req("destination")?;
                if !self.edges().any(|edge| edge == (src, dst)) {
                    continue;
                }
                let byte = row.req("byte")?.parse::<usize>()?;
                let mask = row.req("mask")?.parse::<u8>()?;
                ensure!(
                    byte < 99932 && mask.count_ones() == 1,
                    "invalid clock-entry field"
                );
                let value = row.req("value")?;
                ensure!(matches!(value, "0" | "1"), "invalid clock-entry value");
                fields
                    .entry(format!("{src}.{dst}"))
                    .or_default()
                    .push(((byte, mask), value == "1"));
            }
        }
        ensure!(
            fields.len() == 9 && fields.values().map(Vec::len).sum::<usize>() == 81,
            "incomplete clock-entry codewords"
        );
        Ok(fields)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entry_codewords_match_accepted_vendor_image() {
        let data = Data::new(concat!(env!("CARGO_MANIFEST_DIR"), "/data"), None);
        for n in 0..5 {
            let buffer = Buffer(n);
            let fields = buffer.configuration(&data).unwrap();
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/validation/ag32-clock-buffers-2026-12-09/buffer{n}/buffer{n}-raw.bin"));
            let raw = std::fs::read(path).unwrap();
            let mut seen = std::collections::BTreeSet::new();
            for values in fields.values() {
                for &(bit, value) in values {
                    assert!(seen.insert(bit), "aliased configuration field");
                    assert_eq!(raw[8 + bit.0] & bit.1 != 0, value);
                }
            }
            assert_eq!(seen.len(), 81);
            for i in 0..5 {
                for (byte, mask) in Buffer(i).global_bits() {
                    assert_eq!(raw[8 + byte] & mask != 0, i == n);
                }
            }
        }
    }
}
