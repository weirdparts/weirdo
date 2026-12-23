//! Declared bit ownership: each feature may write only the bits it declared, and a claimed bit
//! may not be claimed again by another feature. Also tracks the last writer of every bit.

use anyhow::{Result, bail};
use std::collections::HashMap;

pub struct Ownership {
    byte_count: usize,
    names: Vec<String>,
    owners: Vec<u16>,
    claimants: Vec<u16>,
    allowed: HashMap<String, HashMap<usize, u8>>,
}

const NONE: u16 = u16::MAX;

/// A feature's writer. `claim` is false for clear-phase writes, which do not claim bits.
#[derive(Clone)]
pub struct Writer {
    pub feature: String,
    pub claim: bool,
}

impl Writer {
    pub fn clearing(&self) -> Writer {
        Writer {
            feature: self.feature.clone(),
            claim: false,
        }
    }
}

impl Ownership {
    pub fn new(byte_count: usize) -> Self {
        Ownership {
            byte_count,
            names: vec!["baseline".to_string()],
            owners: vec![0; byte_count * 8],
            claimants: vec![NONE; byte_count * 8],
            allowed: HashMap::new(),
        }
    }

    fn intern(&mut self, name: &str) -> u16 {
        if let Some(index) = self.names.iter().position(|known| known == name) {
            return index as u16;
        }
        self.names.push(name.to_string());
        (self.names.len() - 1) as u16
    }

    pub fn bind(
        &mut self,
        feature: &str,
        bits: impl IntoIterator<Item = (usize, u8)>,
        byte_ranges: &[(usize, usize)],
    ) -> Result<Writer> {
        if feature.is_empty() {
            bail!("feature_id must be non-empty");
        }
        let count = self.byte_count;
        let allowed = self.allowed.entry(feature.to_string()).or_default();
        for (byte, mask) in bits {
            if byte >= count {
                bail!("declared ownership byte is outside the payload");
            }
            *allowed.entry(byte).or_insert(0) |= mask;
        }
        for &(start, end) in byte_ranges {
            if !(start <= end && end <= count) {
                bail!("declared ownership byte range is outside the payload");
            }
            for byte in start..end {
                allowed.insert(byte, 0xFF);
            }
        }
        Ok(Writer {
            feature: feature.to_string(),
            claim: true,
        })
    }

    /// A feature write through `writer`, recorded as last written by `owner`.
    pub fn touch_feature(
        &mut self,
        writer: &Writer,
        byte: usize,
        mask: u8,
        owner: &str,
    ) -> Result<()> {
        if byte >= self.byte_count {
            bail!("ownership byte is outside the payload");
        }
        let allowed = self
            .allowed
            .get(&writer.feature)
            .and_then(|bits| bits.get(&byte))
            .copied()
            .unwrap_or(0);
        let outside = mask & !allowed;
        if outside != 0 {
            bail!(
                "feature {} wrote undeclared bit(s) at byte {} mask 0x{:02x}",
                writer.feature,
                byte,
                outside
            );
        }
        if writer.claim {
            let id = self.intern(&writer.feature);
            for bit in 0..8 {
                if mask & (1 << bit) == 0 {
                    continue;
                }
                let index = byte * 8 + bit;
                let previous = self.claimants[index];
                if previous != NONE && previous != id {
                    bail!(
                        "feature ownership collision at byte {} mask 0x{:02x}: {} and {}",
                        byte,
                        1u8 << bit,
                        self.names[previous as usize],
                        writer.feature
                    );
                }
                self.claimants[index] = id;
            }
        }
        self.touch(byte, mask, owner)
    }

    pub fn touch_feature_bytes(
        &mut self,
        writer: &Writer,
        start: usize,
        end: usize,
        owner: &str,
    ) -> Result<()> {
        for byte in start..end {
            self.touch_feature(writer, byte, 0xFF, owner)?;
        }
        Ok(())
    }

    /// An undeclared write (the baseline clear and the integrity field).
    pub fn touch(&mut self, byte: usize, mask: u8, owner: &str) -> Result<()> {
        if byte >= self.byte_count {
            bail!("ownership byte is outside the payload");
        }
        if owner.is_empty() {
            bail!("ownership stage must be non-empty");
        }
        let id = self.intern(owner);
        for bit in 0..8 {
            if mask & (1 << bit) != 0 {
                self.owners[byte * 8 + bit] = id;
            }
        }
        Ok(())
    }

    pub fn touch_bytes(&mut self, start: usize, end: usize, owner: &str) -> Result<()> {
        if !(start <= end && end <= self.byte_count) {
            bail!("ownership byte range is outside the payload");
        }
        for byte in start..end {
            self.touch(byte, 0xFF, owner)?;
        }
        Ok(())
    }

    /// Last-writer runs `[start_bit, end_bit, owner]` and per-owner bit counts.
    pub fn runs(&self) -> (Vec<(usize, usize, &str)>, Vec<(&str, usize)>) {
        let mut runs = Vec::new();
        let mut start = 0;
        let mut owner = self.owners[0];
        for (index, &current) in self.owners.iter().enumerate().skip(1) {
            if current != owner {
                runs.push((start, index, self.names[owner as usize].as_str()));
                start = index;
                owner = current;
            }
        }
        runs.push((
            start,
            self.owners.len(),
            self.names[owner as usize].as_str(),
        ));
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        for &id in &self.owners {
            *counts.entry(self.names[id as usize].as_str()).or_default() += 1;
        }
        (runs, counts.into_iter().collect())
    }
}
