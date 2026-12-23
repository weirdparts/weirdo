//! TIM1–TIM3 AFIO routes and bonded pads, shared by the PWM drivers.
//!
//! The tables follow ch32-metapac 0.1.2 and agree with Table 2-3 of the
//! CH32X035 datasheet (V2.3). Pads are `port * 32 + pin`. TIM1 and TIM2 are
//! both advanced-control timers on this chip, with complementary outputs,
//! dead time and a break input; TIM3 has two channels.

/// Chip package, which decides the bonded pads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    /// CH32X035G8U6.
    Qfn28,
    /// CH32X035C8T6.
    Lqfp48,
}

/// The package selected by the part feature.
#[cfg(feature = "ch32x035c8t6")]
pub const PACKAGE: Package = Package::Lqfp48;
/// The package selected by the part feature.
#[cfg(not(feature = "ch32x035c8t6"))]
pub const PACKAGE: Package = Package::Qfn28;

/// True for a pad the package bonds that is not USB (PC16/PC17), SWD
/// (PC18/PC19) or the LQFP48 RST input (PA21). On QFN28, PB5 shares PB1's pad
/// and is refused.
pub fn usable(package: Package, pad: u8) -> bool {
    let bonded = match package {
        Package::Lqfp48 => matches!(pad, 0..=23 | 32..=45 | 70 | 71 | 78 | 79),
        Package::Qfn28 => matches!(pad, 0..=7 | 32 | 33 | 35 | 36 | 38..=44 | 64 | 67 | 78 | 79),
    };
    bonded && pad != 21
}

/// A timer with output routes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    /// Advanced-control TIM1.
    Tim1,
    /// Advanced-control TIM2. Unavailable while it runs the time driver.
    Tim2,
    /// General-purpose TIM3, channels 1 and 2 only.
    Tim3,
}

/// A timer pad function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// Channel output, 0..=3 for CH1..CH4.
    Ch(u8),
    /// Complementary output, 0..=2 for CH1N..CH3N.
    ChN(u8),
    /// Break input.
    Bkin,
}

impl Signal {
    fn index(self) -> Option<usize> {
        match self {
            Signal::Ch(n) if n < 4 => Some(usize::from(n)),
            Signal::ChN(n) if n < 3 => Some(4 + usize::from(n)),
            Signal::Bkin => Some(7),
            _ => None,
        }
    }
}

// Columns: CH1, CH2, CH3, CH4, CH1N, CH2N, CH3N, BKIN.
const TIM1: [[u8; 8]; 4] = [
    [41, 42, 43, 80, 38, 39, 40, 37], // PB9-PB11, PC16; PB6-PB8; PB5
    [41, 42, 43, 80, 7, 32, 33, 6],   // PB9-PB11, PC16; PA7, PB0, PB1; PA6
    [41, 42, 43, 44, 38, 39, 40, 37], // PB9-PB12; PB6-PB8; PB5
    [64, 65, 66, 67, 69, 70, 71, 68], // PC0-PC3; PC5-PC7; PC4
];
const TIM2: [[u8; 8]; 7] = [
    [0, 1, 2, 3, 21, 22, 23, 20],     // PA0-PA3; PA21-PA23; PA20
    [53, 47, 2, 3, 12, 13, 14, 9],    // PB21, PB15, PA2, PA3; PA12-PA14; PA9
    [0, 1, 35, 36, 67, 22, 23, 20],   // PA0, PA1, PB3, PB4; PC3, PA22, PA23; PA20
    [53, 47, 35, 36, 12, 13, 14, 9],  // PB21, PB15, PB3, PB4; PA12-PA14; PA9
    [48, 49, 50, 51, 65, 66, 67, 64], // PB16-PB19; PC1-PC3; PC0
    [83, 12, 13, 64, 82, 44, 35, 36], // PC19, PA12, PA13, PC0; PC18, PB12, PB3; PB4
    [83, 78, 79, 64, 43, 44, 35, 36], // PC19, PC14, PC15, PC0; PB11, PB12, PB3; PB4
];
const TIM3: [[u8; 2]; 4] = [[6, 7], [36, 37], [83, 82], [3, 4]];

/// Number of AFIO remaps of a timer.
pub fn remaps(timer: Timer) -> u8 {
    match timer {
        Timer::Tim1 | Timer::Tim3 => 4,
        Timer::Tim2 => 7,
    }
}

/// Pad of `signal` at `remap`, whether or not the package bonds it.
pub fn pad(timer: Timer, remap: u8, signal: Signal) -> Option<u8> {
    let (remap, index) = (usize::from(remap), signal.index()?);
    match timer {
        Timer::Tim1 => TIM1.get(remap).map(|row| row[index]),
        Timer::Tim2 => TIM2.get(remap).map(|row| row[index]),
        Timer::Tim3 => TIM3.get(remap)?.get(index).copied(),
    }
}

/// Remaps (bit n = remap n) in which `pad` carries `signal`.
pub fn remap_mask(timer: Timer, signal: Signal, pad: u8) -> u8 {
    (0..remaps(timer))
        .filter(|&r| self::pad(timer, r, signal) == Some(pad))
        .fold(0, |mask, r| mask | 1 << r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_match_the_datasheet_remap_suffixes() {
        // Datasheet "T2C1_2" on PA0: TIM2 CH1 at remaps 0 and 2.
        assert_eq!(remap_mask(Timer::Tim2, Signal::Ch(0), 0), 0b101);
        assert_eq!(remap_mask(Timer::Tim2, Signal::ChN(0), 12), 0b1010);
        assert_eq!(remap_mask(Timer::Tim2, Signal::Ch(3), 64), 0b110_0000);
        assert_eq!(remap_mask(Timer::Tim2, Signal::ChN(2), 35), 0b110_0000);
        assert_eq!(remap_mask(Timer::Tim2, Signal::Bkin, 36), 0b110_0000);
        assert_eq!(remap_mask(Timer::Tim1, Signal::Ch(0), 41), 0b111);
        assert_eq!(remap_mask(Timer::Tim1, Signal::ChN(0), 7), 0b10);
        assert_eq!(remap_mask(Timer::Tim1, Signal::Bkin, 68), 0b1000);
        assert_eq!(remap_mask(Timer::Tim3, Signal::Ch(1), 4), 0b1000);
        assert_eq!(pad(Timer::Tim3, 0, Signal::Ch(2)), None);
        assert_eq!(pad(Timer::Tim3, 0, Signal::ChN(0)), None);
        assert_eq!(pad(Timer::Tim2, 7, Signal::Ch(0)), None);
        assert_eq!(pad(Timer::Tim1, 0, Signal::ChN(3)), None);
    }

    #[test]
    fn one_pad_per_signal_and_remap() {
        // Each remap places a signal on one pad, so two pads for one channel
        // never share a remap.
        for timer in [Timer::Tim1, Timer::Tim2] {
            for r in 0..remaps(timer) {
                let mut seen = [0u8; 8];
                for (i, s) in (0..4)
                    .map(Signal::Ch)
                    .chain((0..3).map(Signal::ChN))
                    .chain([Signal::Bkin])
                    .enumerate()
                {
                    seen[i] = pad(timer, r, s).unwrap();
                }
                for (i, a) in seen.iter().enumerate() {
                    assert!(seen[i + 1..].iter().all(|b| b != a), "{timer:?} remap {r}");
                }
            }
        }
    }

    #[test]
    fn reserved_and_unbonded_pads_are_unusable() {
        for pad in [21, 80, 81, 82, 83] {
            assert!(!usable(Package::Lqfp48, pad));
            assert!(!usable(Package::Qfn28, pad));
        }
        assert!(usable(Package::Lqfp48, 22));
        assert!(!usable(Package::Qfn28, 22));
        assert!(usable(Package::Qfn28, 64));
        assert!(!usable(Package::Lqfp48, 64));
        assert!(!usable(Package::Qfn28, 37)); // PB5 shares PB1's pad
        assert!(usable(Package::Lqfp48, 37));
        assert!(!usable(Package::Lqfp48, 47)); // PB15 is LQFP64M only
        assert!(usable(Package::Lqfp48, 78));
    }
}
