//! zlib (RFC 1950/1951) decompression for `.agdb` containers.

use anyhow::{Result, bail};

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    #[inline]
    fn refill(&mut self) {
        while self.count <= 56 {
            let byte = if self.pos < self.data.len() {
                self.data[self.pos]
            } else {
                0
            };
            self.pos += 1;
            self.acc |= u64::from(byte) << self.count;
            self.count += 8;
        }
    }

    #[inline]
    fn take(&mut self, n: u32) -> u32 {
        if self.count < n {
            self.refill();
        }
        let value = (self.acc & ((1u64 << n) - 1)) as u32;
        self.acc >>= n;
        self.count -= n;
        value
    }

    fn align(&mut self) {
        let drop = self.count % 8;
        self.take(drop);
    }

    fn overrun(&self) -> bool {
        self.pos > self.data.len() + 8
    }
}

const FAST: u32 = 10;

/// Canonical Huffman decoder: a direct table for codes up to FAST bits, then a slow walk.
struct Huffman {
    fast: Vec<u32>,
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut offsets = [0u16; 16];
        for i in 1..16 {
            offsets[i] = offsets[i - 1] + counts[i - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offsets[l as usize] as usize] = symbol as u16;
                offsets[l as usize] += 1;
            }
        }
        let mut fast = vec![0u32; 1 << FAST];
        let mut code = 0u32;
        let mut next = [0u32; 16];
        for bits in 1..16 {
            code = (code + u32::from(counts[bits - 1])) << 1;
            next[bits] = code;
        }
        for (symbol, &l) in lengths.iter().enumerate() {
            if l == 0 || u32::from(l) > FAST {
                continue;
            }
            let code = next[l as usize];
            next[l as usize] += 1;
            let mut reversed = 0u32;
            for i in 0..l {
                reversed |= ((code >> i) & 1) << (l - 1 - i);
            }
            let step = 1u32 << l;
            let mut index = reversed;
            while index < (1 << FAST) {
                fast[index as usize] = (symbol as u32) << 4 | u32::from(l);
                index += step;
            }
        }
        Ok(Huffman {
            fast,
            counts,
            symbols,
        })
    }

    #[inline]
    fn decode(&self, bits: &mut Bits) -> Result<u16> {
        if bits.count < 16 {
            bits.refill();
        }
        let entry = self.fast[(bits.acc & ((1 << FAST) - 1)) as usize];
        if entry != 0 {
            let length = entry & 15;
            bits.acc >>= length;
            bits.count -= length;
            return Ok((entry >> 4) as u16);
        }
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for length in 1..16 {
            code |= bits.take(1) as i32;
            let count = i32::from(self.counts[length]);
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        bail!("invalid zlib Huffman code")
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// Decompress a zlib stream whose decoded size is `expected`.
pub fn zlib_decompress(data: &[u8], expected: usize) -> Result<Vec<u8>> {
    if data.len() < 2
        || data[0] & 0x0F != 8
        || (u16::from(data[0]) << 8 | u16::from(data[1])) % 31 != 0
    {
        bail!("invalid AGDB compressed payload");
    }
    let mut out: Vec<u8> = Vec::with_capacity(expected);
    let mut bits = Bits {
        data: &data[2..],
        pos: 0,
        acc: 0,
        count: 0,
    };
    loop {
        let last = bits.take(1);
        let kind = bits.take(2);
        match kind {
            0 => {
                bits.align();
                let len = bits.take(16) as usize;
                let nlen = bits.take(16) as usize;
                if len != !nlen & 0xFFFF {
                    bail!("invalid AGDB compressed payload");
                }
                for _ in 0..len {
                    out.push(bits.take(8) as u8);
                }
            }
            1 | 2 => {
                let (lit, dist) = if kind == 1 {
                    let mut l = [0u8; 288];
                    l[..144].fill(8);
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    l[280..].fill(8);
                    (Huffman::new(&l)?, Huffman::new(&[5u8; 30])?)
                } else {
                    let hlit = bits.take(5) as usize + 257;
                    let hdist = bits.take(5) as usize + 1;
                    let hclen = bits.take(4) as usize + 4;
                    const ORDER: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    let mut cl = [0u8; 19];
                    for &i in ORDER.iter().take(hclen) {
                        cl[i] = bits.take(3) as u8;
                    }
                    let clh = Huffman::new(&cl)?;
                    let mut lengths = vec![0u8; hlit + hdist];
                    let mut i = 0;
                    while i < hlit + hdist {
                        let sym = clh.decode(&mut bits)?;
                        match sym {
                            0..=15 => {
                                lengths[i] = sym as u8;
                                i += 1;
                            }
                            16 => {
                                if i == 0 {
                                    bail!("invalid AGDB compressed payload");
                                }
                                let prev = lengths[i - 1];
                                for _ in 0..3 + bits.take(2) {
                                    if i < lengths.len() {
                                        lengths[i] = prev;
                                    }
                                    i += 1;
                                }
                            }
                            17 => i += 3 + bits.take(3) as usize,
                            _ => i += 11 + bits.take(7) as usize,
                        }
                    }
                    if i > hlit + hdist {
                        bail!("invalid AGDB compressed payload");
                    }
                    (
                        Huffman::new(&lengths[..hlit])?,
                        Huffman::new(&lengths[hlit..])?,
                    )
                };
                loop {
                    let sym = lit.decode(&mut bits)?;
                    if sym < 256 {
                        out.push(sym as u8);
                        continue;
                    }
                    if sym == 256 {
                        break;
                    }
                    let li = (sym - 257) as usize;
                    if li >= 29 {
                        bail!("invalid AGDB compressed payload");
                    }
                    let length =
                        LENGTH_BASE[li] as usize + bits.take(u32::from(LENGTH_EXTRA[li])) as usize;
                    let di = dist.decode(&mut bits)? as usize;
                    if di >= 30 {
                        bail!("invalid AGDB compressed payload");
                    }
                    let distance =
                        DIST_BASE[di] as usize + bits.take(u32::from(DIST_EXTRA[di])) as usize;
                    if distance > out.len() {
                        bail!("invalid AGDB compressed payload");
                    }
                    let start = out.len() - distance;
                    if distance >= length {
                        out.extend_from_within(start..start + length);
                    } else {
                        for k in 0..length {
                            let byte = out[start + k];
                            out.push(byte);
                        }
                    }
                }
            }
            _ => bail!("invalid AGDB compressed payload"),
        }
        if bits.overrun() || out.len() > expected {
            bail!("AGDB length mismatch");
        }
        if last == 1 {
            break;
        }
    }
    if out.len() != expected {
        bail!("AGDB length mismatch");
    }
    Ok(out)
}
