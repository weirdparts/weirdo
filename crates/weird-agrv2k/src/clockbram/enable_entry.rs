//! The mutually exclusive PIN5 routes to gates or independent buffers 0..4.
use super::pin_entry::{BUFFER_OPTION, Buffer};
use crate::{Options, cells::Bit, data::Data};
use anyhow::{Result, ensure};

pub const PAD_BEL: &str = "X22Y3_IPAD1";
pub const WIRES: [&str; 6] = [
    "X22Y3_InputMUX02",
    "X21Y3_BufMUX01",
    "X21Y3_RMUX19",
    "X21Y4_RMUX89",
    "X21Y4_OMUX14",
    "X22Y4_IOMUX01",
];

/// Maximum burst rate exercised on Diretta with the independent PIN5 buffer.
pub const SECOND_MAX_HZ: u32 = 7_500_000;
pub(crate) const MODE_OPTION: &str = "AGRV2K_PIN_ENABLE_MODE";
pub(crate) const RATE_OPTION: &str = "AGRV2K_PIN_CLOCK1_HZ";
pub(crate) const CLOCK_OPTION: &str = "AGRV2K_PIN_CLOCK1";
pub(crate) const SECOND_BUFFER_OPTION: &str = "AGRV2K_PIN_CLOCK1_BUFFER";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pin5 {
    Enable(Buffer),
    Clock { primary: Buffer, secondary: Buffer },
}

impl Pin5 {
    pub(crate) fn select(
        gate: Option<&str>,
        clock: Option<&str>,
        primary: Buffer,
        secondary: Option<&str>,
    ) -> Result<Option<Self>> {
        let gate = enabled(gate)?;
        let dual = crate::validate::clock_resources::pin_clock0_enabled(clock)
            .map_err(|_| anyhow::anyhow!("AGRV2K_PIN_CLOCK1 must be 0 or 1"))?;
        ensure!(!(gate && dual), "PIN5 cannot be both an enable and a clock");
        ensure!(
            dual || secondary.is_none(),
            "PIN5 buffer requires an independent PIN5 clock"
        );
        Ok(if gate {
            Some(Self::Enable(primary))
        } else if dual {
            let secondary = match secondary {
                Some(s) => Buffer::select(Some(s))?,
                None if primary == Buffer::SECOND => Buffer::DEFAULT,
                None => Buffer::SECOND,
            };
            ensure!(
                primary != secondary,
                "PIN21 and PIN5 require distinct buffers"
            );
            Some(Self::Clock { primary, secondary })
        } else {
            None
        })
    }

    pub(crate) fn profile(opts: &Options) -> Result<Option<Self>> {
        let mode = Self::select(
            opts.env("AGRV2K_PIN_ENABLE5"),
            opts.env(CLOCK_OPTION),
            Buffer::select(opts.env(BUFFER_OPTION))?,
            opts.env(SECOND_BUFFER_OPTION),
        )?;
        if let Some(rate) = opts.env(RATE_OPTION) {
            ensure!(
                matches!(mode, Some(Self::Clock { .. }))
                    && (1..=SECOND_MAX_HZ).contains(&rate.parse::<u32>()?),
                "PIN5 rate requires an independent clock in 1..={SECOND_MAX_HZ} Hz"
            );
        }
        if mode.is_some() {
            ensure!(
                crate::validate::clock_resources::pin_clock0_enabled(
                    opts.env("AGRV2K_PIN_CLOCK0")
                )?,
                "PIN5 requires the PIN21 clock profile"
            );
            super::pin_entry::validate_options(opts)?;
        }
        Ok(mode)
    }

    pub(crate) fn clock_buffer(self) -> Option<Buffer> {
        match self {
            Self::Clock { secondary, .. } => Some(secondary),
            Self::Enable(_) => None,
        }
    }

    pub(crate) fn wires(self) -> [&'static str; 6] {
        match self {
            Self::Enable(buffer) => {
                // Keep the gate path disjoint from the selected PIN21 route.
                const ROUTES: [[&str; 6]; 5] = [
                    WIRES,
                    [
                        WIRES[0],
                        WIRES[1],
                        WIRES[2],
                        "X21Y4_RMUX94",
                        "X21Y4_OMUX15",
                        "X22Y4_IOMUX03",
                    ],
                    [
                        WIRES[0],
                        WIRES[1],
                        WIRES[2],
                        "X21Y4_RMUX88",
                        "X21Y4_OMUX14",
                        "X22Y4_IOMUX05",
                    ],
                    [
                        WIRES[0],
                        WIRES[1],
                        WIRES[2],
                        "X21Y4_RMUX94",
                        "X21Y4_OMUX15",
                        "X22Y4_IOMUX07",
                    ],
                    [
                        WIRES[0],
                        WIRES[1],
                        "X21Y3_RMUX09",
                        "X21Y4_RMUX29",
                        "X21Y4_OMUX04",
                        "X22Y4_IOMUX09",
                    ],
                ];
                ROUTES[usize::from(buffer.index())]
            }
            Self::Clock { primary, secondary } => {
                // PIN21 uses OMUX14 on buffers 3 and 4. Take OMUX04
                // there, and the original OMUX14 path everywhere else.
                let [a, b, c] = if primary.index() >= 3 {
                    ["X21Y3_RMUX09", "X21Y4_RMUX29", "X21Y4_OMUX04"]
                } else {
                    [WIRES[2], "X21Y4_RMUX88", WIRES[4]]
                };
                let input = [
                    "X22Y4_IOMUX00",
                    "X22Y4_IOMUX02",
                    "X22Y4_IOMUX04",
                    "X22Y4_IOMUX06",
                    "X22Y4_IOMUX08",
                ][usize::from(secondary.index())];
                [WIRES[0], WIRES[1], a, b, c, input]
            }
        }
    }
    pub(crate) fn port(self) -> &'static str {
        match self {
            Self::Enable(_) => "ENA",
            Self::Clock { .. } => "SECOND",
        }
    }
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Self::Enable(_) => "PIN5_ENABLE_ENTRY",
            Self::Clock { .. } => "PIN5_CLOCK_ENTRY",
        }
    }
    pub(crate) fn edges(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let wires = self.wires();
        wires.into_iter().zip(wires.into_iter().skip(1))
    }
}

pub fn enabled(value: Option<&str>) -> Result<bool> {
    match value {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        _ => anyhow::bail!("AGRV2K_PIN_ENABLE5 must be 0 or 1"),
    }
}

pub(crate) fn parse_mode(value: &str) -> Result<super::distribution::GateMode> {
    use super::distribution::GateMode;
    match value {
        "registered" => Ok(GateMode::FallingEdgeRegistered),
        "combinational" => Ok(GateMode::Combinational),
        _ => anyhow::bail!("PIN5 enable mode must be registered or combinational"),
    }
}

pub(crate) fn gate_mode(options: &Options) -> Result<Option<super::distribution::GateMode>> {
    let mode = options.env(MODE_OPTION);
    if !matches!(Pin5::profile(options)?, Some(Pin5::Enable(_))) {
        ensure!(mode.is_none(), "PIN5 enable mode requires the PIN5 gate");
        return Ok(None);
    }
    parse_mode(mode.unwrap_or("registered")).map(Some)
}

pub fn validate(options: &Options) -> Result<bool> {
    Ok(gate_mode(options)?.is_some())
}

pub fn edges() -> impl Iterator<Item = (&'static str, &'static str)> {
    WIRES.windows(2).map(|p| (p[0], p[1]))
}

pub fn configuration(data: &Data) -> Result<super::pin_entry::Fields> {
    Pin5::Enable(Buffer::DEFAULT).configuration(data)
}

impl Pin5 {
    pub(crate) fn configuration(self, data: &Data) -> Result<super::pin_entry::Fields> {
        let (table, digest) = match self {
            Self::Enable(Buffer::DEFAULT) => (
                "q32_pin5_clock_enable.csv",
                "2940a18f6287239ad96e4762b1544548c750a2128661b772c60c62bb211b25c4",
            ),
            Self::Enable(_) => (
                "q32_pin5_gate_alternates.csv",
                "e35ed1f624a8cff934b50853ca73eb844339c3f1efa0c3d27f79c37914b1f720",
            ),
            Self::Clock { .. } => (
                "q32_pin5_clock_pairs.csv",
                "e0a845589514442f6e883251029a495f5b7be117a11c6de97acf2e61161bf0a8",
            ),
        };
        let text = data.text(&data.chipdb_path(table))?;
        ensure!(
            crate::py::sha256_hex(text.as_bytes()) == digest,
            "PIN5 route table digest mismatch"
        );
        let mut fields = super::pin_entry::Fields::new();
        for row in crate::csv::Table::parse(&text).rows() {
            let src = row.req("source")?;
            let dst = row.req("destination")?;
            // Select only the four programmable hops of this route.
            if !self.edges().skip(1).any(|e| e == (src, dst)) {
                continue;
            }
            let byte = row.req("byte")?.parse::<usize>()?;
            let mask = row.req("mask")?.parse::<u8>()?;
            let value = row.req("value")?;
            ensure!(
                byte < 99932 && mask.count_ones() == 1 && matches!(value, "0" | "1"),
                "invalid enable-entry field"
            );
            fields
                .entry(format!("{src}.{dst}"))
                .or_default()
                .push(((byte, mask), value == "1"));
        }
        ensure!(
            fields.len() == 4 && fields.values().map(Vec::len).sum::<usize>() == 31,
            "incomplete enable-entry codewords"
        );
        // This specific first hop has no selector. Authenticate the RRG fact as
        // well; an empty field on a configurable resource must not become a wire.
        let rrg = data.text(&data.chipdb_path("rrg_edges_full.csv"))?;
        let table = crate::csv::Table::parse(&rrg);
        let rows: Vec<_> = table
            .rows()
            .filter(|r| {
                r.get("src_tile") == Some("IOTILE")
                    && r.get("src_x") == Some("22")
                    && r.get("src_y") == Some("3")
                    && r.get("src_res") == Some("InputMUX02")
                    && r.get("dst_tile") == Some("RogicTILE")
                    && r.get("dst_x") == Some("21")
                    && r.get("dst_y") == Some("3")
                    && r.get("dst_res") == Some("BufMUX01")
            })
            .collect();
        ensure!(
            rows.len() == 1 && rows[0].req("cfg")?.is_empty(),
            "PIN5 enable fixed hop changed"
        );
        fields.insert(
            format!("{}.{}", WIRES[0], WIRES[1]),
            Vec::<(Bit, bool)>::new(),
        );
        Ok(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gate_mode_is_bound_to_the_enable_route() {
        use super::super::distribution::GateMode;
        let mut opts = Options::from_vars([
            ("AGRV2K_DEVICE", "AGRV2KQ32"),
            ("AGRV2K_PIN_CLOCK0", "1"),
            ("AGRV2K_PIN_CLOCK_HZ", "6000000"),
            ("AGRV2K_CLK_SEAM", "0"),
        ]);
        assert_eq!(gate_mode(&opts).unwrap(), None);
        opts.set(MODE_OPTION, "combinational");
        assert!(gate_mode(&opts).is_err());
        opts.set(CLOCK_OPTION, "1");
        assert!(gate_mode(&opts).is_err());
        opts.set(CLOCK_OPTION, "0");
        opts.set("AGRV2K_PIN_ENABLE5", "1");
        assert_eq!(gate_mode(&opts).unwrap(), Some(GateMode::Combinational));
        opts.set(MODE_OPTION, "registered");
        assert_eq!(
            gate_mode(&opts).unwrap(),
            Some(GateMode::FallingEdgeRegistered)
        );
        opts.set(MODE_OPTION, "invalid");
        assert!(gate_mode(&opts).is_err());
    }

    #[test]
    fn alternate_gate_routes_are_isolated_and_match_vendor_selectors() {
        use std::collections::BTreeSet;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let data = Data::new(root.join("data"), None);
        let native = root.join("tests/fixtures/validation/ag32-gated-buffers-2026-12-18/native");
        for (n, seed) in [(1, 42), (2, 7), (3, 1), (4, 1)] {
            let primary = Buffer::select(Some(&n.to_string())).unwrap();
            let gate = Pin5::Enable(primary);
            let raw = std::fs::read(native.join(format!("gate{n}-{seed}.bin"))).unwrap();
            let payload = crate::lzw::decode(&raw[8..]).unwrap();
            assert_eq!(payload.len(), 99936);
            assert!(
                gate.wires()
                    .iter()
                    .all(|wire| !primary.wires().contains(wire))
            );
            let clock = primary.configuration(&data).unwrap();
            let mut owned: BTreeSet<_> = clock.values().flatten().map(|&(bit, _)| bit).collect();
            let fields = gate.configuration(&data).unwrap();
            for &(bit, value) in fields.values().flatten() {
                assert!(owned.insert(bit), "selector alias for buffer {n}");
                assert_eq!(payload[bit.0] & bit.1 != 0, value, "buffer {n}, {bit:?}");
            }
            assert_eq!(owned.len(), 81 + 31);
        }
    }

    #[test]
    fn independent_clock_pairs_have_disjoint_vendor_routes() {
        use std::collections::BTreeSet;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let data = Data::new(root.join("data"), None);
        let native = root.join("tests/fixtures/validation/ag32-dual-buffers-2026-12-19/native");
        for a in 0..5 {
            let primary = Buffer::select(Some(&a.to_string())).unwrap();
            let select = |b: Option<&str>| Pin5::select(None, Some("1"), primary, b);
            let default = select(None).unwrap().unwrap().clock_buffer().unwrap();
            assert_eq!(default.index(), if a == 1 { 0 } else { 1 });
            assert!(Pin5::select(None, None, primary, Some("2")).is_err());
            assert!(Pin5::select(Some("1"), None, primary, Some("2")).is_err());
            assert!(select(Some("5")).is_err());
            let clock = primary.configuration(&data).unwrap();
            for b in 0..5 {
                let pair = select(Some(&b.to_string()));
                if a == b {
                    assert!(pair.is_err());
                    continue;
                }
                let route = pair.unwrap().unwrap();
                let secondary = route.clock_buffer().unwrap();
                assert_eq!(secondary.index(), b);
                assert!(route.wires().iter().all(|w| !primary.wires().contains(w)));
                let witness = if a >= 3 {
                    ["p10-1", "p01-1", "p02-1", "p03-1", "p04-1"]
                } else {
                    ["p30-1", "p01-42", "p02-42", "p03-42", "p04-42"]
                };
                let raw =
                    std::fs::read(native.join(format!("{}.bin", witness[usize::from(b)]))).unwrap();
                let payload = crate::lzw::decode(&raw[8..]).unwrap();
                let mut owned: BTreeSet<_> =
                    clock.values().flatten().map(|&(bit, _)| bit).collect();
                for &(bit, value) in route.configuration(&data).unwrap().values().flatten() {
                    assert!(owned.insert(bit), "alias for {a}/{b}");
                    assert_eq!(payload[bit.0] & bit.1 != 0, value, "{a}/{b} {bit:?}");
                }
                assert_eq!(owned.len(), 112);
                for bit in primary
                    .global_bits()
                    .into_iter()
                    .chain(secondary.global_bits())
                {
                    assert!(owned.insert(bit));
                }
            }
        }
    }

    #[test]
    fn gate_enable_codewords_match_the_native_witness() {
        let data = Data::new(concat!(env!("CARGO_MANIFEST_DIR"), "/data"), None);
        let fields = configuration(&data).unwrap();
        let raw = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/validation/ag32-pin-gate-2026-12-10/gate5-mode1.bin"),
        )
        .unwrap();
        let mut seen = std::collections::BTreeSet::new();
        assert!(fields[&format!("{}.{}", WIRES[0], WIRES[1])].is_empty());
        for values in fields.values() {
            for &(bit, value) in values {
                assert!(seen.insert(bit));
                assert_eq!(raw[8 + bit.0] & bit.1 != 0, value);
            }
        }
        assert_eq!(seen.len(), 31);
        let options = Options::from_vars([("AGRV2K_PIN_ENABLE5", "1")]);
        assert!(validate(&options).is_err());
        for value in ["true", "yes", "2", ""] {
            assert!(enabled(Some(value)).is_err());
        }
    }
}
