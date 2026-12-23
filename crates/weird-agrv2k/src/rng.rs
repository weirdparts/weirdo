//! nextpnr's `DeterministicRNG` (xorshift64*).

/// A deterministic random number generator with nextpnr's sequence.
#[derive(Clone, Debug)]
pub struct DeterministicRng {
    state: u64,
}

impl Default for DeterministicRng {
    fn default() -> Self {
        DeterministicRng {
            state: 0x3141592653589793,
        }
    }
}

impl DeterministicRng {
    /// Next 64-bit value.
    pub fn rng64(&mut self) -> u64 {
        let ret = self.state.wrapping_mul(0x2545F4914F6CDD1D);
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        ret
    }

    /// Next 30-bit value.
    pub fn rng(&mut self) -> i32 {
        (self.rng64() & 0x3fffffff) as i32
    }

    /// Uniform in `0..n`.
    pub fn rng_n(&mut self, n: i32) -> i32 {
        assert!(n > 0);
        let mut m = n - 1;
        m |= m >> 1;
        m |= m >> 2;
        m |= m >> 4;
        m |= m >> 8;
        m |= m >> 16;
        m += 1;
        loop {
            let x = (self.rng64() & (m as u64 - 1)) as i32;
            if x < n {
                return x;
            }
        }
    }

    /// The current state (nextpnr's `rngstate`).
    pub fn state(&self) -> u64 {
        self.state
    }

    /// Reseed (zero means the default seed) and skip five values.
    pub fn seed(&mut self, seed: u64) {
        self.state = if seed != 0 { seed } else { 0x3141592653589793 };
        for _ in 0..5 {
            self.rng64();
        }
    }

    /// Fisher-Yates shuffle in nextpnr's order.
    pub fn shuffle<T>(&mut self, a: &mut [T]) {
        let size = a.len();
        for i in 0..size {
            let j = i + self.rng_n((size - i) as i32) as usize;
            if j > i {
                a.swap(i, j);
            }
        }
    }

    /// Sort then shuffle.
    pub fn sorted_shuffle<T: Ord>(&mut self, a: &mut [T]) {
        a.sort();
        self.shuffle(a);
    }
}
