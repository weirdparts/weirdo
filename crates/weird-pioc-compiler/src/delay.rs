//! Exact busy-wait delays built from `DECSZ` loops.
//!
//! Costs, in clocks (`DECSZ` takes 2 on its final, skipping pass and jumps 2):
//! - one loop of `k` (1..=256) passes: `MOVL k; MOVA t; L: DECSZ t; JMP L` = `3k + 1`
//! - two nested loops, `a` outer and `b` inner passes: `a(3b + 4) + 1`
//! - three nested loops, `c` passes around a two-loop body of `D` clocks: `c(D + 3) + 1`
//!
//! Any remainder is padded with 2-clock `JMP` to the next word and a `NOP`.

/// One piece of a delay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    /// `n` clocks of padding (`n / 2` jumps and `n % 2` `NOP`s).
    Pad(u64),
    /// One loop of `k` passes.
    Loop1(u16),
    /// Two nested loops.
    Loop2(u16, u16),
    /// Three nested loops: `c` outer passes around `Loop2(a, b)`.
    Loop3(u16, u16, u16),
}

pub(crate) const fn loop1(k: u64) -> u64 {
    3 * k + 1
}
pub(crate) const fn loop2(a: u64, b: u64) -> u64 {
    a * (3 * b + 4) + 1
}
pub(crate) const fn loop3(c: u64, a: u64, b: u64) -> u64 {
    c * (loop2(a, b) + 3) + 1
}

/// Longest single delay: about 8.4 s at 48 MHz.
pub(crate) const MAX: u64 = loop3(256, 256, 256) * 8;

impl Piece {
    pub(crate) fn cost(self) -> u64 {
        match self {
            Piece::Pad(n) => n,
            Piece::Loop1(k) => loop1(k.into()),
            Piece::Loop2(a, b) => loop2(a.into(), b.into()),
            Piece::Loop3(c, a, b) => loop3(c.into(), a.into(), b.into()),
        }
    }
    /// Counter registers needed.
    pub(crate) fn counters(self) -> u8 {
        match self {
            Piece::Pad(_) => 0,
            Piece::Loop1(_) => 1,
            Piece::Loop2(..) => 2,
            Piece::Loop3(..) => 3,
        }
    }
}

/// Pieces adding up to exactly `n` clocks; `n <= MAX`.
pub(crate) fn plan(mut n: u64) -> Vec<Piece> {
    let mut out = Vec::new();
    let max2 = loop2(256, 256);
    let max3 = loop3(256, 256, 256);
    while n > 0 {
        let piece = if n < 4 {
            Piece::Pad(n)
        } else if n <= loop1(256) {
            Piece::Loop1(((n - 1) / 3) as u16)
        } else if n <= max2 {
            let a = (n - 1).div_ceil(772).max(1);
            let b = (((n - 1) / a - 4) / 3).min(256);
            Piece::Loop2(a as u16, b as u16)
        } else if n <= max3 {
            match (n - 1) / (max2 + 3) {
                0 => Piece::Loop2(256, 256),
                c => Piece::Loop3(c.min(256) as u16, 256, 256),
            }
        } else {
            Piece::Loop3(256, 256, 256)
        };
        n -= piece.cost();
        out.push(piece);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plans_add_up_and_stay_short() {
        let mut n = 0;
        while n < MAX {
            let p = plan(n);
            assert_eq!(p.iter().map(|p| p.cost()).sum::<u64>(), n, "{n}");
            assert!(p.len() <= 12, "{n}: {p:?}");
            for piece in &p {
                match *piece {
                    Piece::Loop1(k) => assert!((1..=256).contains(&k)),
                    Piece::Loop2(a, b) => assert!((1..=256).contains(&a) && (1..=256).contains(&b)),
                    Piece::Loop3(c, ..) => assert!((1..=256).contains(&c)),
                    Piece::Pad(x) => assert!(x < 4),
                }
            }
            n = if n < 5000 { n + 1 } else { n * 1009 / 1000 + 7 };
        }
    }
}
