//! The AG32 `.bin` LZW codec: 9-bit initial codes, MSB-first packing, CLEAR=256, first code 258,
//! a dictionary reset at 1024 entries and no trailing EOI.

use anyhow::{Result, bail};
use std::collections::HashMap;

const CLEAR: u32 = 256;
const EOI: u32 = 257;
const FIRST: u32 = 258;
const MAXW: u32 = 16;
const RESET_AT: u32 = 1024;

struct BitWriter {
    acc: u64,
    nbits: u32,
    out: Vec<u8>,
}

impl BitWriter {
    fn write(&mut self, value: u32, width: u32) {
        self.acc = (self.acc << width) | u64::from(value & ((1 << width) - 1));
        self.nbits += width;
        while self.nbits >= 8 {
            self.nbits -= 8;
            self.out.push((self.acc >> self.nbits) as u8);
        }
        self.acc &= (1 << self.nbits) - 1;
    }

    fn flush(mut self) -> Vec<u8> {
        if self.nbits > 0 {
            self.out.push((self.acc << (8 - self.nbits)) as u8);
        }
        self.out
    }
}

/// Greedy LZW matching the vendor encoder byte for byte.
pub fn encode(data: &[u8]) -> Vec<u8> {
    let mut dict: HashMap<(u32, u8), u32> = HashMap::with_capacity(1024);
    let mut width = 9;
    let mut next = FIRST;
    let mut writer = BitWriter {
        acc: 0,
        nbits: 0,
        out: Vec::with_capacity(data.len() / 4),
    };
    let mut current: Option<u32> = None;
    for &byte in data {
        let Some(prefix) = current else {
            current = Some(u32::from(byte));
            continue;
        };
        if let Some(&code) = dict.get(&(prefix, byte)) {
            current = Some(code);
            continue;
        }
        writer.write(prefix, width);
        dict.insert((prefix, byte), next);
        next += 1;
        if next == (1 << width) + 1 && width < MAXW {
            width += 1;
        }
        if next >= RESET_AT {
            writer.write(CLEAR, width);
            dict.clear();
            width = 9;
            next = FIRST;
        }
        current = Some(u32::from(byte));
    }
    if let Some(code) = current {
        writer.write(code, width);
    }
    writer.flush()
}

pub fn decode(payload: &[u8]) -> Result<Vec<u8>> {
    let total_bits = payload.len() * 8;
    let mut position = 0usize;
    let read = |position: &mut usize, width: u32| -> Option<u32> {
        if *position + width as usize > total_bits {
            return None;
        }
        let mut value = 0u32;
        for _ in 0..width {
            let bit = (payload[*position / 8] >> (7 - *position % 8)) & 1;
            value = (value << 1) | u32::from(bit);
            *position += 1;
        }
        Some(value)
    };
    let mut entries: Vec<(usize, usize)> = Vec::new();
    let mut out: Vec<u8> = Vec::new();
    let mut width = 9;
    let mut next = FIRST;
    let mut prev: Option<(usize, usize)> = None;
    let reset = |entries: &mut Vec<(usize, usize)>| {
        entries.clear();
        entries.resize(FIRST as usize, (0, 0));
    };
    reset(&mut entries);
    // Literal entries refer to a 256-byte table kept in front of the output.
    let literals: Vec<u8> = (0..=255u8).collect();
    let mut store: Vec<u8> = literals.clone();
    while let Some(code) = read(&mut position, width) {
        if code == EOI {
            break;
        }
        if code == CLEAR {
            reset(&mut entries);
            width = 9;
            next = FIRST;
            prev = None;
            continue;
        }
        let entry: Vec<u8> = if code < CLEAR {
            vec![code as u8]
        } else if code < next && (code as usize) < entries.len() && code >= FIRST {
            let (start, len) = entries[code as usize];
            store[start..start + len].to_vec()
        } else if code == next {
            let Some((start, len)) = prev else {
                bail!("bad code {code} (nxt={next})")
            };
            let mut entry = store[start..start + len].to_vec();
            entry.push(store[start]);
            entry
        } else {
            bail!("bad code {code} (nxt={next})");
        };
        let at = store.len();
        store.extend_from_slice(&entry);
        out.extend_from_slice(&entry);
        if let Some((start, len)) = prev {
            let new_at = store.len();
            store.extend_from_within(start..start + len);
            store.push(entry[0]);
            if entries.len() <= next as usize {
                entries.resize(next as usize + 1, (0, 0));
            }
            entries[next as usize] = (new_at, len + 1);
            next += 1;
            if next == (1 << width) && width < MAXW {
                width += 1;
            }
        }
        prev = Some((at, entry.len()));
    }
    Ok(out)
}
