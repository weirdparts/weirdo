//! Touch-key sensing on ADC1's external channels.
//!
//! `crate::adc::Adc::touch` takes one raw measurement. The pad is charged
//! for the charge time and then sampled, so a pad whose capacitance is small
//! for that time charges to the rail and a finger cannot lower it: on the
//! ch32-pico's header pads WCH's example charge time read about 4080 of 4095.
//! [`calibrate`] picks the charge time that puts an untouched pad near
//! [`TARGET`]. [`Filter`] turns raw samples into a debounced touched/released
//! state against a slowly tracked baseline. A finger adds capacitance, so a
//! touch lowers the count; a rise past the threshold means the baseline was
//! taken while touched, and the filter re-seeds it. The size of the drop
//! depends on the pad, the wiring and the charge time, so measure a board
//! before choosing a threshold.

/// WCH's TouchKey example charge time, in ADC clock cycles. It saturates
/// untouched ch32-pico header pads; [`calibrate`] instead.
pub const CHARGE: u16 = 0x80;
/// Default discharge time, in ADC clock cycles.
pub const DISCHARGE: u16 = 0x08;
/// Default threshold in raw counts. On ch32-pico pin 31 untouched noise spans
/// about 55 counts and a fingertip drops the reading by 20-50%.
pub const THRESHOLD: u16 = 150;
/// Default number of agreeing samples before the state changes.
pub const DEBOUNCE: u8 = 3;

/// Calibration target for an untouched pad: 40% of full scale. A finger on
/// the pad while calibrating lengthens the charge time; from 40% the bare pad
/// still reads below the rail.
pub const TARGET: u16 = 1638;
/// Untouched readings accepted by [`calibrate`]: 25% to 85% of full scale.
pub const ACCEPT: (u16, u16) = (1024, 3480);
/// Charge times tried by [`calibrate`], about a factor of 1.4 apart.
pub const CHARGES: [u16; 20] = [
    1, 2, 3, 4, 6, 8, 11, 16, 23, 32, 45, 64, 91, 128, 181, 256, 362, 512, 724, 1024,
];

/// Pick the charge time whose untouched reading is closest to [`TARGET`].
/// `measure` takes one (preferably averaged) reading at a charge time; a
/// `None` skips that step. Returns `(charge, reading)`, or `None` if no step
/// landed within [`ACCEPT`]. The scan stops once readings saturate after a
/// usable step. Keep the pad untouched while this runs.
pub fn calibrate(mut measure: impl FnMut(u16) -> Option<u16>) -> Option<(u16, u16)> {
    let mut best: Option<(u16, u16)> = None;
    for charge in CHARGES {
        let Some(reading) = measure(charge) else {
            continue;
        };
        if (ACCEPT.0..=ACCEPT.1).contains(&reading)
            && best.is_none_or(|(_, r)| reading.abs_diff(TARGET) < r.abs_diff(TARGET))
        {
            best = Some((charge, reading));
        }
        if best.is_some() && reading > ACCEPT.1 {
            break;
        }
    }
    best
}

/// Baseline-tracking touch detector. The first sample seeds the baseline;
/// take it with the pad untouched. If it was touched, the reading rises past
/// the threshold on release and the filter re-seeds the baseline there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    /// Baseline in 1/16 counts.
    baseline: u32,
    threshold: u16,
    debounce: u8,
    pending: u8,
    rising: u8,
    touched: bool,
    primed: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Self::new(THRESHOLD, DEBOUNCE)
    }
}

impl Filter {
    /// A touch is a drop of more than `threshold` counts below the baseline
    /// for `debounce` samples in a row (at least one). Release needs the
    /// drop to fall below half the threshold for as long. A rise of more than
    /// `threshold` for as long re-seeds the baseline and releases the key.
    pub const fn new(threshold: u16, debounce: u8) -> Self {
        Self {
            baseline: 0,
            threshold,
            debounce,
            pending: 0,
            rising: 0,
            touched: false,
            primed: false,
        }
    }

    /// Change the threshold and debounce count, keeping the baseline.
    pub fn set(&mut self, threshold: u16, debounce: u8) {
        (self.threshold, self.debounce) = (threshold, debounce);
    }

    /// Forget the baseline and state; the next sample seeds it again.
    pub fn reset(&mut self) {
        *self = Self::new(self.threshold, self.debounce);
    }

    /// Feed one raw sample; returns whether the key is touched.
    pub fn update(&mut self, raw: u16) -> bool {
        let scaled = u32::from(raw) << 4;
        if !self.primed {
            self.baseline = scaled;
            self.primed = true;
            return false;
        }
        let debounce = self.debounce.max(1);
        if raw.saturating_sub(self.baseline()) > self.threshold {
            self.rising = self.rising.saturating_add(1);
            if self.rising >= debounce {
                *self = Self {
                    baseline: scaled,
                    primed: true,
                    ..Self::new(self.threshold, self.debounce)
                };
            }
            return self.touched;
        }
        self.rising = 0;
        let delta = u32::from(self.baseline().saturating_sub(raw));
        let release = u32::from(self.threshold / 2);
        let candidate = if self.touched {
            delta > release
        } else {
            delta > u32::from(self.threshold)
        };
        if candidate == self.touched {
            self.pending = 0;
        } else {
            self.pending = self.pending.saturating_add(1);
            if self.pending >= debounce {
                self.touched = candidate;
                self.pending = 0;
            }
        }
        // Track slow drift only while clearly untouched.
        if !self.touched && raw.abs_diff(self.baseline()) <= self.threshold / 2 {
            self.baseline = self.baseline - self.baseline / 16 + scaled / 16;
        }
        self.touched
    }

    /// Current debounced state.
    pub fn touched(&self) -> bool {
        self.touched
    }

    /// Current baseline in raw counts; zero before the first sample.
    pub fn baseline(&self) -> u16 {
        (self.baseline >> 4) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounces_press_and_release_with_hysteresis() {
        let mut f = Filter::new(100, 3);
        assert!(!f.update(2000));
        assert_eq!(f.baseline(), 2000);
        // A single spike is ignored.
        assert!(!f.update(1700));
        assert!(!f.update(2000));
        // Three samples beyond the threshold press the key.
        assert!(!f.update(1850));
        assert!(!f.update(1850));
        assert!(f.update(1850));
        // Between half and full threshold it stays pressed.
        for _ in 0..10 {
            assert!(f.update(1930));
        }
        assert_eq!(f.baseline(), 2000);
        assert!(f.update(1990));
        assert!(f.update(1990));
        assert!(!f.update(1990));
    }

    #[test]
    fn baseline_tracks_drift() {
        let mut f = Filter::new(100, 1);
        f.update(1000);
        for _ in 0..200 {
            f.update(1040);
        }
        assert!((1035..=1040).contains(&f.baseline()));
        assert!(f.update(900));
        f.reset();
        assert_eq!(f.baseline(), 0);
        assert!(!f.update(1200));
        assert!(!f.update(1150));
        assert!(f.update(1090));
    }

    /// ch32-pico pin 31, 2026-11-11: seeded under a finger at 2268, touched
    /// down to 1727, released to 3190.
    #[test]
    fn baseline_seeded_while_touched_recovers_on_release() {
        let mut f = Filter::new(228, 3);
        assert!(!f.update(2268));
        for raw in [1900, 1800, 1727] {
            f.update(raw);
        }
        assert!(f.touched());
        // Release rises past the threshold: never a touch, and re-seeds.
        assert!(f.update(3190));
        assert!(f.update(3190));
        assert!(!f.update(3190));
        assert_eq!(f.baseline(), 3190);
        for _ in 0..20 {
            assert!(!f.update(3200));
        }
        // The next touch is seen against the true baseline.
        for _ in 0..3 {
            f.update(2600);
        }
        assert!(f.touched());
    }

    /// Charge into a pad capacitance until the 12-bit rail.
    fn pad(picofarads: u32) -> impl FnMut(u16) -> Option<u16> {
        move |charge| Some((u32::from(charge) * 400 / picofarads).min(4080) as u16)
    }

    #[test]
    fn calibration_lands_near_mid_scale() {
        let (charge, reading) = calibrate(pad(10)).unwrap();
        assert!((ACCEPT.0..=ACCEPT.1).contains(&reading));
        assert_eq!(charge, 45);
        assert_eq!(reading, 1800);
        // A larger pad needs a longer charge.
        assert!(calibrate(pad(100)).unwrap().0 > charge);
        // A pad that saturates at the shortest time, or never charges, fails.
        assert_eq!(calibrate(|_| Some(4080)), None);
        assert_eq!(calibrate(|_| Some(10)), None);
        assert_eq!(calibrate(|_| None), None);
    }

    #[test]
    fn calibration_stops_after_saturating() {
        let mut tried = 0;
        calibrate(|charge| {
            tried += 1;
            pad(1)(charge)
        });
        assert!(tried < CHARGES.len());
    }

    #[test]
    fn zero_debounce_acts_as_one() {
        let mut f = Filter::new(10, 0);
        f.update(500);
        assert!(f.update(400));
    }
}
