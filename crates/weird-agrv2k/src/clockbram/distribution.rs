//! Physical clock-buffer selection at the two tile clock inputs.
//!
//! Buffer numbers name ClkdisTILE BufMUX resources, not the logical GCLK net.
//! Each tile input has a separate six-bit seam selector bank.

use crate::{
    canvas::Canvas,
    cells::{Bit, CellMap},
    ownership::Writer,
};
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

/// One physical global buffer feeding one tile clock input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockTap {
    buffer: u8,
    input: u8,
}

/// The enable-sampling behavior of a physical clock gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateMode {
    /// AND the clock directly with its enable, which can create short pulses.
    Combinational,
    /// Sample the enable at the falling clock edge before gating the next pulse.
    FallingEdgeRegistered,
}

/// Mode encoding for the Q32 pin-clock gate resources, buffers 0..4.
///
/// Encoding a field does not admit its input route or qualify enable timing.
#[derive(Clone, Copy, Debug)]
pub struct Q32ClockGate {
    buffer: u8,
    mode: GateMode,
}

impl Q32ClockGate {
    /// Select an explicit gate mode on a pin-clock buffer.
    pub fn new(buffer: u8, mode: GateMode) -> Result<Self> {
        ensure!(buffer < 5, "Q32 pin-clock gate must be in 0..4");
        Ok(Self { buffer, mode })
    }

    /// The payload field and its value, for the feature's owned set/clear lists.
    pub fn configuration(self) -> (Bit, bool) {
        (
            (66170 + usize::from(self.buffer) * 696, 0x10),
            self.mode == GateMode::FallingEdgeRegistered,
        )
    }
}

/// Exclusive physical source assignments for tile clock inputs.
#[derive(Default)]
pub struct ClockDistribution {
    taps: BTreeMap<(i32, i32, u8), ClockTap>,
}

impl ClockDistribution {
    /// Reject two physical buffers driving the same tile clock input.
    pub fn assign(&mut self, x: i32, y: i32, buffer: u8, input: u8) -> Result<ClockTap> {
        let tap = ClockTap::new(buffer, input)?;
        let previous = self.taps.get(&(x, y, input));
        ensure!(
            previous.is_none_or(|old| *old == tap),
            "conflicting physical clock sources at X{x}Y{y} input {input}"
        );
        self.taps.insert((x, y, input), tap);
        Ok(tap)
    }
}

impl ClockTap {
    /// Construct a tap on global buffer 0..5 and tile clock input 0..1.
    pub fn new(buffer: u8, input: u8) -> Result<Self> {
        ensure!(buffer < 6, "clock buffer must be in 0..5");
        ensure!(input < 2, "tile clock input must be 0 or 1");
        Ok(Self { buffer, input })
    }

    /// The CFG_SEAMMUX selector bit for this tap.
    pub fn selector(self) -> i32 {
        i32::from(self.input) * 6 + i32::from(self.buffer)
    }

    /// Resolve the complete exclusive selector bank before writing any bits.
    pub fn bank(self, cells: &CellMap, x: i32, y: i32) -> Result<[(Bit, bool); 6]> {
        let mut bank = [((0, 0), false); 6];
        for buffer in 0..6 {
            let selector = i32::from(self.input) * 6 + buffer;
            let bit = cells
                .get(x, y, "CFG_SEAMMUX", selector)
                .ok_or_else(|| anyhow::anyhow!("missing clock selector {selector} at X{x}Y{y}"))?;
            ensure!(bit.1.count_ones() == 1, "clock selector must be one bit");
            ensure!(
                !bank[..buffer as usize]
                    .iter()
                    .any(|(other, _)| *other == bit),
                "clock selectors alias at X{x}Y{y}"
            );
            bank[buffer as usize] = (bit, buffer == i32::from(self.buffer));
        }
        Ok(bank)
    }

    /// Emit exactly one selected source; clear stale selections in this bank.
    pub fn emit(
        self,
        canvas: &mut Canvas,
        writer: &Writer,
        cells: &CellMap,
        x: i32,
        y: i32,
    ) -> Result<()> {
        let bank = self.bank(cells, x, y)?;
        ensure!(
            bank.iter().all(|((byte, _), _)| *byte < canvas.image.len()),
            "clock selector is outside configuration image"
        );
        for ((byte, mask), selected) in bank {
            if selected {
                canvas.set(writer, byte, mask, "clock")?;
            } else {
                canvas.clear(writer, byte, mask, "clock")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Data;

    #[test]
    fn clock_taps_match_reviewed_tile_bank_positions() {
        let cells = CellMap::load(&Data::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/data"),
            None,
        ))
        .unwrap();
        let expected = [
            (6441, 64),
            (6441, 128),
            (6440, 1),
            (6440, 2),
            (6440, 4),
            (6440, 8),
        ];
        for buffer in 0..6 {
            let bank = ClockTap::new(buffer, 0)
                .unwrap()
                .bank(&cells, 19, 12)
                .unwrap();
            for (i, (bit, selected)) in bank.iter().enumerate() {
                assert_eq!(*bit, expected[i]);
                assert_eq!(*selected, i == usize::from(buffer));
            }
        }
        assert_eq!(ClockTap::new(5, 1).unwrap().selector(), 11);
        assert!(ClockTap::new(6, 0).is_err());
        assert!(ClockTap::new(0, 2).is_err());
    }
    #[test]
    fn independent_bram_clock_inputs_match_diretta_images() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/validation/ag32-split-ram-clock-2026-12-11");
        let cells = CellMap::load(&Data::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/data"),
            None,
        ))
        .unwrap();
        for y in 1..=4 {
            let raw = std::fs::read(root.join(format!("y{y}-working/fabric.bin"))).unwrap();
            let mut distribution = ClockDistribution::default();
            for (buffer, input) in [(0, 0), (1, 1)] {
                let tap = distribution.assign(13, y, buffer, input).unwrap();
                for ((byte, mask), active) in tap.bank(&cells, 13, y).unwrap() {
                    assert_eq!(raw[8 + byte] & mask != 0, active, "X13Y{y} input {input}");
                }
            }
        }

        // Redirect the BRAM read clock alone. The reader's slice registers
        // keep running on their original clock in the hardware control.
        let raw = std::fs::read(root.join("y4-working/fabric.bin")).unwrap();
        let tap = ClockTap::new(0, 1).unwrap();
        let bank = tap.bank(&cells, 13, 4).unwrap();
        let mut canvas = Canvas::new(raw[..8].to_vec(), raw[8..].to_vec());
        let writer = canvas
            .ownership
            .bind("clock", bank.iter().map(|(bit, _)| *bit), &[])
            .unwrap();
        tap.emit(&mut canvas, &writer, &cells, 13, 4).unwrap();
        let mut encoded = canvas.header;
        encoded.extend(canvas.image);
        let crc_at = encoded.len() - 4;
        let crc = crate::pll::crc32_bzip2(&encoded[..crc_at], 0x04c11db7);
        encoded[crc_at..].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(
            encoded,
            std::fs::read(root.join("y4-redirected/fabric.bin")).unwrap()
        );
    }

    #[test]
    fn tile_clock_inputs_have_exclusive_sources() {
        let mut distribution = ClockDistribution::default();
        distribution.assign(19, 12, 0, 0).unwrap();
        distribution.assign(19, 12, 0, 0).unwrap();
        assert!(distribution.assign(19, 12, 3, 0).is_err());
        distribution.assign(19, 12, 3, 1).unwrap();
        distribution.assign(18, 12, 3, 0).unwrap();
    }

    #[test]
    fn clock_selection_clears_stale_sources_and_preserves_other_bits() {
        let cells = CellMap::load(&Data::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/data"),
            None,
        ))
        .unwrap();
        let tap = ClockTap::new(2, 0).unwrap();
        let bank = tap.bank(&cells, 19, 12).unwrap();
        let mut canvas = Canvas::new(vec![], vec![255; 99936]);
        let original = canvas.image.clone();
        let writer = canvas
            .ownership
            .bind("clock", bank.iter().map(|(bit, _)| *bit), &[])
            .unwrap();
        tap.emit(&mut canvas, &writer, &cells, 19, 12).unwrap();
        for ((byte, mask), selected) in bank {
            assert_eq!(canvas.image[byte] & mask != 0, selected);
        }
        for (byte, value) in canvas.image.iter().enumerate() {
            let allowed = bank
                .iter()
                .filter(|((b, _), _)| *b == byte)
                .fold(0, |mask, ((_, m), _)| mask | m);
            assert_eq!((value ^ original[byte]) & !allowed, 0);
        }
        let mut missing = cells.clone();
        missing
            .cells
            .shift_remove(&(19, 12, "CFG_SEAMMUX".into(), 4));
        let before = canvas.image.clone();
        assert!(tap.emit(&mut canvas, &writer, &missing, 19, 12).is_err());
        assert_eq!(canvas.image, before);
    }
    #[test]
    fn registered_gate_encoding_matches_the_hardware_differential() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/validation/ag32-clock-buffers-2026-12-09/gating");
        let off = std::fs::read(root.join("mode0.bin")).unwrap();
        let on = std::fs::read(root.join("mode1.bin")).unwrap();
        let ((byte, mask), selected) = Q32ClockGate::new(0, GateMode::FallingEdgeRegistered)
            .unwrap()
            .configuration();
        assert!(selected);
        assert_eq!(off.len(), 99944);
        assert_eq!(on.len(), off.len());
        let mut encoded = off.clone();
        encoded[8 + byte] |= mask;
        let crc_at = encoded.len() - 4;
        let crc = crate::pll::crc32_bzip2(&encoded[..crc_at], 0x04c11db7);
        encoded[crc_at..].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(encoded, on);
        assert_eq!(
            Q32ClockGate::new(0, GateMode::Combinational)
                .unwrap()
                .configuration(),
            ((byte, mask), false)
        );
        assert!(Q32ClockGate::new(5, GateMode::FallingEdgeRegistered).is_err());
    }
}
