//! nextpnr's delay and cell-timing types.

use crate::collections::Dict;
use crate::device::Delay;
use crate::id::Id;
use std::ops::{Add, AddAssign, Sub};

/// A min/max delay pair.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DelayPair {
    #[allow(missing_docs)]
    pub min_delay: Delay,
    #[allow(missing_docs)]
    pub max_delay: Delay,
}

impl DelayPair {
    /// Both bounds equal to `d`.
    pub const fn new(d: Delay) -> Self {
        DelayPair {
            min_delay: d,
            max_delay: d,
        }
    }
    /// Explicit bounds.
    pub const fn min_max(min_delay: Delay, max_delay: Delay) -> Self {
        DelayPair {
            min_delay,
            max_delay,
        }
    }
    #[allow(missing_docs)]
    pub fn min_delay(self) -> Delay {
        self.min_delay
    }
    #[allow(missing_docs)]
    pub fn max_delay(self) -> Delay {
        self.max_delay
    }
}

impl Add for DelayPair {
    type Output = DelayPair;
    fn add(self, o: DelayPair) -> DelayPair {
        DelayPair::min_max(self.min_delay + o.min_delay, self.max_delay + o.max_delay)
    }
}

impl AddAssign for DelayPair {
    fn add_assign(&mut self, o: DelayPair) {
        *self = *self + o;
    }
}

impl Sub for DelayPair {
    type Output = DelayPair;
    fn sub(self, o: DelayPair) -> DelayPair {
        DelayPair::min_max(self.min_delay - o.min_delay, self.max_delay - o.max_delay)
    }
}

/// Rise and fall delay pairs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DelayQuad {
    #[allow(missing_docs)]
    pub rise: DelayPair,
    #[allow(missing_docs)]
    pub fall: DelayPair,
}

impl DelayQuad {
    /// All four delays equal to `d`.
    pub const fn new(d: Delay) -> Self {
        DelayQuad {
            rise: DelayPair::new(d),
            fall: DelayPair::new(d),
        }
    }
    /// Same min/max for rise and fall.
    pub const fn min_max(min: Delay, max: Delay) -> Self {
        DelayQuad {
            rise: DelayPair::min_max(min, max),
            fall: DelayPair::min_max(min, max),
        }
    }
    /// Smallest delay.
    pub fn min_delay(self) -> Delay {
        cmin(self.rise.min_delay, self.fall.min_delay)
    }
    /// Largest delay.
    pub fn max_delay(self) -> Delay {
        cmax(self.rise.max_delay, self.fall.max_delay)
    }
    /// `(min_delay, max_delay)`.
    pub fn delay_pair(self) -> DelayPair {
        DelayPair::min_max(self.min_delay(), self.max_delay())
    }
}

/// `std::min`: `b` if `b < a`, else `a` (NaN behaviour included).
pub fn cmin(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

/// `std::max`: `b` if `a < b`, else `a` (NaN behaviour included).
pub fn cmax(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// A clock edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClockEdge {
    #[default]
    #[allow(missing_docs)]
    Rising,
    #[allow(missing_docs)]
    Falling,
}

/// nextpnr's `TimingPortClass`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TimingPortClass {
    /// Clock input to a sequential cell.
    ClockInput,
    /// Generated clock output (PLL, DCC, etc.).
    GenClock,
    /// Register output (clock-to-Q).
    RegisterOutput,
    /// Register input (setup/hold).
    RegisterInput,
    /// Combinational input.
    CombInput,
    /// Combinational output.
    CombOutput,
    /// Unclocked primary startpoint.
    Startpoint,
    /// Unclocked primary endpoint.
    Endpoint,
    /// Ignored for timing.
    #[default]
    Ignore,
}

/// Capture budget kept separate from physical setup delay for Fmax reporting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimingBudget {
    /// Target-period adjustment already included in the setup arc.
    pub setup_extra: crate::device::Delay,
    /// Physical setup before target-period credit, retained without cancellation.
    pub setup_physical: Option<crate::device::Delay>,
    /// Capture cycles at the endpoint's own clock frequency.
    pub cycles: f32,
    /// Endpoint clock target in MHz, or zero to use the generic constraint.
    pub clock_mhz: f32,
}

impl Default for TimingBudget {
    fn default() -> Self {
        Self {
            setup_extra: 0.0,
            setup_physical: None,
            cycles: 1.0,
            clock_mhz: 0.0,
        }
    }
}

/// Clocking relationship of a register port.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimingClockingInfo {
    #[allow(missing_docs)]
    pub clock_port: Id,
    #[allow(missing_docs)]
    pub edge: ClockEdge,
    #[allow(missing_docs)]
    pub setup: DelayPair,
    #[allow(missing_docs)]
    pub hold: DelayPair,
    #[allow(missing_docs)]
    pub clock_to_q: DelayQuad,
    /// Physical-delay normalization for target-independent frequency reports.
    pub budget: TimingBudget,
}

/// Generic-arch timing of one cell (`Arch::cellTiming[cell]`).
#[derive(Clone, Debug, Default)]
pub struct CellTiming {
    #[allow(missing_docs)]
    pub port_classes: Dict<Id, TimingPortClass>,
    /// Keyed by `(from, to)`.
    pub comb_delays: Dict<(Id, Id), DelayQuad>,
    #[allow(missing_docs)]
    pub clocking_info: Dict<Id, Vec<TimingClockingInfo>>,
}

/// An inclusive rectangle of tiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BoundingBox {
    #[allow(missing_docs)]
    pub x0: i32,
    #[allow(missing_docs)]
    pub y0: i32,
    #[allow(missing_docs)]
    pub x1: i32,
    #[allow(missing_docs)]
    pub y1: i32,
}

impl BoundingBox {
    /// A box.
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        BoundingBox { x0, y0, x1, y1 }
    }
    /// Whether `(x, y)` lies inside.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
}
