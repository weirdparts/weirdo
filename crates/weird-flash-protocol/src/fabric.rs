//! Word-oriented compression for sparse FPGA images. Only the program
//! decodes this stream. The loader still verifies two ordinary v1 slots.
//! Tags 0..=125 and 126..=251 encode runs of 1..126 zero or all-one words.
//! Two common routing patterns get single-byte tags. Other words are literal.
const COMMON: [u32; 2] = [0x00ff_ffff, 0xff0f_0000];

/// Pack little-endian words, emitting bytes without allocation.
pub fn pack(words: &[u32], mut emit: impl FnMut(u8)) {
    let mut remaining = words;
    while let Some((&word, tail)) = remaining.split_first() {
        if matches!(word, 0 | u32::MAX) {
            let n = tail.iter().take(125).take_while(|&&w| w == word).count();
            emit(n as u8 + if word == 0 { 0 } else { 126 });
            remaining = &tail[n..];
        } else {
            if let Some(index) = COMMON.iter().position(|&w| w == word) {
                emit(252 + index as u8);
            } else {
                emit(254);
                for byte in word.to_le_bytes() {
                    emit(byte);
                }
            }
            remaining = tail;
        }
    }
}

/// Decode without staging a second copy in SRAM. The build checks the exact
/// word count and bytes against the routed image before linking.
pub fn unpack(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    let mut input = bytes.iter().copied();
    let mut count = 0;
    let mut word = 0;
    core::iter::from_fn(move || {
        if count > 0 {
            count -= 1;
            return Some(word);
        }
        let tag = input.next()?;
        word = match tag {
            0..=125 => {
                count = tag;
                0
            }
            126..=251 => {
                count = tag - 126;
                u32::MAX
            }
            252..=253 => COMMON[usize::from(tag - 252)],
            254 => u32::from_le_bytes([input.next()?, input.next()?, input.next()?, input.next()?]),
            _ => return None,
        };
        Some(word)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_run_boundary_and_literal_round_trip() {
        let mut words = [0; 1024];
        words[127..253].fill(u32::MAX);
        words[254..256].copy_from_slice(&COMMON);
        for (i, word) in words[256..512].iter_mut().enumerate() {
            *word = (i as u32) * 0x01010101;
        }
        let mut data = [0; 5120];
        let mut n = 0;
        pack(&words, |b| {
            data[n] = b;
            n += 1;
        });
        assert!(unpack(&data[..n]).eq(words));
        assert_eq!(unpack(&[254, 1, 2, 3]).next(), None);
    }
}
