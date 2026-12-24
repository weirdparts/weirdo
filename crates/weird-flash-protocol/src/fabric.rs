//! Compression for FPGA images, whose columns repeat with small changes. Only
//! the program decodes this stream. The loader still verifies two ordinary v1
//! slots.
//!
//! The image is a list of plain bytes and copies of earlier ones, in the
//! manner of LZMA: an adaptive binary range coder writes each choice, and the
//! copy most recently made is cheap to repeat. The number of words comes first.

const WINDOW: usize = 1024;
const LONGEST: usize = 257;
const TOP: u32 = 1 << 24;

/// Codes one bit at the probability it is 0, in 4096ths, which then adapts.
/// A decoder ignores `bit` and returns the bit it read.
trait Coder {
    fn bit(&mut self, zero: &mut u16, bit: bool) -> bool;

    /// The low `width` bits of `value`, highest first.
    fn number(&mut self, zero: &mut [u16], width: u32, value: usize) -> usize {
        let mut node = 1;
        for n in (0..width).rev() {
            node = node * 2 + usize::from(self.bit(&mut zero[node], value >> n & 1 != 0));
        }
        node - (1 << width)
    }
}

struct Model {
    copy: [[u16; 4]; 3],
    again: [u16; 3],
    length: [[u16; 256]; 2],
    /// Bits in a distance, all but its last four, and those.
    magnitude: [u16; 16],
    high: [[u16; 32]; 11],
    low: [u16; 16],
    plain: [u16; 256],
    /// Whether the previous step was plain, a copy or the same copy again.
    previous: usize,
    distance: usize,
}

#[derive(Clone, Copy)]
enum Step {
    Plain(u8),
    Copy { length: usize, distance: usize },
}

impl Model {
    const fn new() -> Self {
        const EVEN: u16 = 2048;
        Self {
            copy: [[EVEN; 4]; 3],
            again: [EVEN; 3],
            length: [[EVEN; 256]; 2],
            magnitude: [EVEN; 16],
            high: [[EVEN; 32]; 11],
            low: [EVEN; 16],
            plain: [EVEN; 256],
            previous: 0,
            distance: 1,
        }
    }

    fn step(&mut self, coder: &mut impl Coder, at: usize, step: Step) -> Step {
        let (copy, length, distance) = match step {
            Step::Plain(_) => (false, 2, 1),
            Step::Copy { length, distance } => (true, length, distance),
        };
        if !coder.bit(&mut self.copy[self.previous][at % 4], copy) {
            let byte = if let Step::Plain(byte) = step {
                byte
            } else {
                0
            };
            self.previous = 0;
            return Step::Plain(coder.number(&mut self.plain, 8, byte.into()) as u8);
        }
        let again = distance == self.distance;
        let again = coder.bit(&mut self.again[self.previous], again);
        self.previous = 1 + usize::from(again);
        let length = coder.number(&mut self.length[usize::from(again)], 8, length - 2) + 2;
        if !again {
            let value = distance - 1;
            let bits = usize::BITS - value.leading_zeros();
            let bits = coder.number(&mut self.magnitude, 4, bits as usize);
            self.distance = 1 + match bits.min(10) as u32 {
                0 => 0,
                bits @ 1..=5 => {
                    let first = 1 << (bits - 1);
                    first | coder.number(&mut self.high[bits as usize], bits - 1, value)
                }
                bits => {
                    let high = coder.number(&mut self.high[bits as usize], bits - 5, value >> 4);
                    let low = coder.number(&mut self.low, 4, value);
                    1 << (bits - 1) | high << 4 | low
                }
            };
        }
        Step::Copy {
            length,
            distance: self.distance,
        }
    }
}

struct Encoder<F> {
    emit: F,
    low: u64,
    range: u32,
    /// Bytes that a carry can still change. The first one is always 0.
    held: u8,
    count: usize,
    started: bool,
}
impl<F: FnMut(u8)> Encoder<F> {
    fn shift(&mut self) {
        if self.low < 0xff00_0000 || self.low > 0xffff_ffff {
            let carry = (self.low >> 32) as u8;
            if self.started {
                (self.emit)(self.held.wrapping_add(carry));
            }
            self.started = true;
            for _ in 0..self.count {
                (self.emit)(0xffu8.wrapping_add(carry));
            }
            self.count = 0;
            self.held = (self.low >> 24) as u8;
        } else {
            self.count += 1;
        }
        self.low = (self.low & 0x00ff_ffff) << 8;
    }
}
impl<F: FnMut(u8)> Coder for Encoder<F> {
    fn bit(&mut self, zero: &mut u16, bit: bool) -> bool {
        let bound = (self.range >> 12) * u32::from(*zero);
        if bit {
            self.low += u64::from(bound);
            self.range -= bound;
            *zero -= *zero >> 4;
        } else {
            self.range = bound;
            *zero += (4096 - *zero) >> 4;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift();
        }
        bit
    }
}

struct Decoder<I> {
    input: I,
    code: u32,
    range: u32,
}
impl<I: Iterator<Item = u8>> Decoder<I> {
    fn new(mut input: I) -> Self {
        let mut code = 0;
        for _ in 0..4 {
            code = code << 8 | u32::from(input.next().unwrap_or(0));
        }
        Self {
            input,
            code,
            range: u32::MAX,
        }
    }
}
impl<I: Iterator<Item = u8>> Coder for Decoder<I> {
    fn bit(&mut self, zero: &mut u16, _: bool) -> bool {
        let bound = (self.range >> 12) * u32::from(*zero);
        let bit = self.code >= bound;
        if bit {
            self.code -= bound;
            self.range -= bound;
            *zero -= *zero >> 4;
        } else {
            self.range = bound;
            *zero += (4096 - *zero) >> 4;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.code = self.code << 8 | u32::from(self.input.next().unwrap_or(0));
        }
        bit
    }
}

/// Pack up to 65535 little-endian words, emitting bytes without allocation.
pub fn pack(words: &[u32], mut emit: impl FnMut(u8)) {
    let end = 4 * words.len();
    let byte = |at: usize| words[at / 4].to_le_bytes()[at % 4];
    let same = |at: usize, distance: usize| {
        if distance > at {
            return 0;
        }
        (at..end.min(at + LONGEST))
            .take_while(|&at| byte(at) == byte(at - distance))
            .count()
    };
    let longest = |at: usize| {
        let mut best = (0, 1);
        for distance in 1..=WINDOW.min(at) {
            let length = same(at, distance);
            // A short copy from far away costs more than its bytes.
            if length > best.0 && (length > 3 || distance <= 128) {
                best = (length, distance);
            }
            if length == LONGEST {
                break;
            }
        }
        best
    };
    for byte in (words.len() as u16).to_le_bytes() {
        emit(byte);
    }
    let mut coder = Encoder {
        emit,
        low: 0,
        range: u32::MAX,
        held: 0,
        count: 0,
        started: false,
    };
    let mut model = Model::new();
    let mut at = 0;
    while at < end {
        let (length, distance) = longest(at);
        let again = same(at, model.distance);
        let step = if again >= 2 && again + 2 >= length {
            Step::Copy {
                length: again,
                distance: model.distance,
            }
        } else if length >= 3 && longest(at + 1).0 <= length + 1 {
            Step::Copy { length, distance }
        } else {
            Step::Plain(byte(at))
        };
        model.step(&mut coder, at, step);
        at += if let Step::Copy { length, .. } = step {
            length
        } else {
            1
        };
    }
    for _ in 0..5 {
        coder.shift();
    }
}

/// Decode without staging a second copy in SRAM. The build checks the exact
/// word count and bytes against the routed image before linking.
pub fn unpack(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let mut input = bytes.iter().copied();
    let mut byte = || input.next().unwrap_or(0);
    let count = u16::from_le_bytes([byte(), byte()]);
    let mut coder = Decoder::new(input);
    let mut model = Model::new();
    let mut window = [0; WINDOW];
    let mut at = 0usize;
    let mut left = 0;
    (0..count).map(move |_| {
        let mut word = [0; 4];
        for byte in &mut word {
            let mut plain = None;
            if left == 0 {
                match model.step(&mut coder, at, Step::Plain(0)) {
                    Step::Plain(byte) => plain = Some(byte),
                    Step::Copy { length, .. } => left = length,
                }
            }
            *byte = plain.unwrap_or_else(|| {
                left -= 1;
                window[at.wrapping_sub(model.distance) % WINDOW]
            });
            window[at % WINDOW] = *byte;
            at += 1;
        }
        u32::from_le_bytes(word)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(words: &[u32]) -> usize {
        let mut data = [0; 8192];
        let mut n = 0;
        pack(words, |b| {
            data[n] = b;
            n += 1;
        });
        assert!(unpack(&data[..n]).eq(words.iter().copied()));
        n
    }

    #[test]
    fn repeats_and_plain_bytes_round_trip() {
        let mut words = [0; 1024];
        assert!(round_trip(&words) < 40);
        words[127..253].fill(u32::MAX);
        let mut seed = 1u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        // One copy just inside the window and one just outside it.
        words[256..512].fill_with(&mut noise);
        words.copy_within(256..300, 256 + WINDOW / 4);
        words.copy_within(300..340, 301 + WINDOW / 4);
        assert!(round_trip(&words) < 1600);
        for length in 0..12 {
            round_trip(&words[256..256 + length]);
        }
        for _ in 0..20 {
            words.fill_with(&mut noise);
            assert!(round_trip(&words) < 4096 + 200);
            // Mostly repeats, with every distance.
            for at in 0..words.len() {
                let random = noise();
                words[at] = if random & 7 == 0 || at == 0 {
                    noise()
                } else {
                    words[at - 1 - (random >> 8) as usize % at.min(255)]
                };
            }
            round_trip(&words);
        }
    }
}
