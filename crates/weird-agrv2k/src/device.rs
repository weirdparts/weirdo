//! The routing graph: bels, wires and pips, as nextpnr's generic architecture holds them.

use crate::collections::Dict;
use crate::id::Id;
use std::collections::HashMap;

/// Delays are in nanoseconds.
pub type Delay = f32;

macro_rules! index_id {
    ($name:ident) => {
        /// An index into the device, or `NONE`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u32);

        impl $name {
            /// No object.
            pub const NONE: $name = $name(u32::MAX);
            /// Whether this is `NONE`.
            pub fn is_none(self) -> bool {
                self == Self::NONE
            }
            /// Whether this names an object.
            pub fn is_some(self) -> bool {
                self != Self::NONE
            }
            /// The index.
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::NONE
            }
        }
    };
}

index_id!(BelId);
index_id!(WireId);
index_id!(PipId);

/// A grid location; `z` is the position within a tile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Loc {
    #[allow(missing_docs)]
    pub x: i32,
    #[allow(missing_docs)]
    pub y: i32,
    #[allow(missing_docs)]
    pub z: i32,
}

impl Loc {
    /// A location.
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Loc { x, y, z }
    }
}

/// Direction of a port or bel pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortType {
    #[allow(missing_docs)]
    In,
    #[allow(missing_docs)]
    Out,
    #[allow(missing_docs)]
    Inout,
}

/// A bel and one of its pins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BelPin {
    #[allow(missing_docs)]
    pub bel: BelId,
    #[allow(missing_docs)]
    pub pin: Id,
}

/// A wire.
#[derive(Clone, Debug)]
pub struct WireInfo {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub ty: Id,
    #[allow(missing_docs)]
    pub x: i32,
    #[allow(missing_docs)]
    pub y: i32,
    /// Pips leaving this wire, in insertion order.
    pub downhill: Vec<PipId>,
    /// Pips arriving at this wire, in insertion order.
    pub uphill: Vec<PipId>,
    #[allow(missing_docs)]
    pub bel_pins: Vec<BelPin>,
}

/// A pip.
#[derive(Clone, Debug)]
pub struct PipInfo {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub ty: Id,
    #[allow(missing_docs)]
    pub src: WireId,
    #[allow(missing_docs)]
    pub dst: WireId,
    #[allow(missing_docs)]
    pub delay: Delay,
    #[allow(missing_docs)]
    pub loc: Loc,
}

/// A bel pin's wire and direction.
#[derive(Clone, Copy, Debug)]
pub struct PinInfo {
    #[allow(missing_docs)]
    pub wire: WireId,
    #[allow(missing_docs)]
    pub dir: PortType,
}

/// A bel.
#[derive(Clone, Debug)]
pub struct BelInfo {
    #[allow(missing_docs)]
    pub name: Id,
    #[allow(missing_docs)]
    pub ty: Id,
    #[allow(missing_docs)]
    pub loc: Loc,
    /// Pins in nextpnr's iteration order.
    pub pins: Dict<Id, PinInfo>,
    #[allow(missing_docs)]
    pub gb: bool,
    #[allow(missing_docs)]
    pub hidden: bool,
}

/// The device graph.
#[derive(Clone, Debug, Default)]
pub struct Device {
    #[allow(missing_docs)]
    pub wires: Vec<WireInfo>,
    #[allow(missing_docs)]
    pub pips: Vec<PipInfo>,
    #[allow(missing_docs)]
    pub bels: Vec<BelInfo>,
    #[allow(missing_docs)]
    pub wire_by_name: HashMap<Id, WireId>,
    #[allow(missing_docs)]
    pub pip_by_name: HashMap<Id, PipId>,
    #[allow(missing_docs)]
    pub bel_by_name: HashMap<Id, BelId>,
    #[allow(missing_docs)]
    pub bel_by_loc: HashMap<Loc, BelId>,
    /// `bels_by_tile[x][y]`.
    pub bels_by_tile: Vec<Vec<Vec<BelId>>>,
    #[allow(missing_docs)]
    pub grid_x: i32,
    #[allow(missing_docs)]
    pub grid_y: i32,
    /// LUT inputs per slice.
    pub lut_k: i32,
}

impl Device {
    /// Add a wire; its name must be new.
    pub fn add_wire(&mut self, name: Id, ty: Id, x: i32, y: i32) -> WireId {
        let wire = WireId(self.wires.len() as u32);
        assert!(
            self.wire_by_name.insert(name, wire).is_none(),
            "duplicate wire"
        );
        self.wires.push(WireInfo {
            name,
            ty,
            x,
            y,
            downhill: Vec::new(),
            uphill: Vec::new(),
            bel_pins: Vec::new(),
        });
        wire
    }

    /// Add a pip; its name must be new.
    pub fn add_pip(
        &mut self,
        name: Id,
        ty: Id,
        src: WireId,
        dst: WireId,
        delay: Delay,
        loc: Loc,
    ) -> PipId {
        let pip = PipId(self.pips.len() as u32);
        assert!(
            self.pip_by_name.insert(name, pip).is_none(),
            "duplicate pip"
        );
        self.pips.push(PipInfo {
            name,
            ty,
            src,
            dst,
            delay,
            loc,
        });
        self.wires[src.index()].downhill.push(pip);
        self.wires[dst.index()].uphill.push(pip);
        self.grid_x = self.grid_x.max(loc.x + 1);
        self.grid_y = self.grid_y.max(loc.y + 1);
        pip
    }

    /// Add a bel; its name and location must be new.
    pub fn add_bel(&mut self, name: Id, ty: Id, loc: Loc, gb: bool, hidden: bool) -> BelId {
        let bel = BelId(self.bels.len() as u32);
        assert!(
            self.bel_by_name.insert(name, bel).is_none(),
            "duplicate bel"
        );
        assert!(
            self.bel_by_loc.insert(loc, bel).is_none(),
            "duplicate bel location"
        );
        self.bels.push(BelInfo {
            name,
            ty,
            loc,
            pins: Dict::new(),
            gb,
            hidden,
        });
        let (x, y) = (loc.x as usize, loc.y as usize);
        if self.bels_by_tile.len() <= x {
            self.bels_by_tile.resize(x + 1, Vec::new());
        }
        if self.bels_by_tile[x].len() <= y {
            self.bels_by_tile[x].resize(y + 1, Vec::new());
        }
        self.bels_by_tile[x][y].push(bel);
        self.grid_x = self.grid_x.max(loc.x + 1);
        self.grid_y = self.grid_y.max(loc.y + 1);
        bel
    }

    /// Connect a bel pin to a wire.
    pub fn add_bel_pin(&mut self, bel: BelId, pin: Id, wire: WireId, dir: PortType) {
        let pins = &mut self.bels[bel.index()].pins;
        assert!(!pins.contains_key(&pin), "duplicate bel pin");
        pins.insert(pin, PinInfo { wire, dir });
        self.wires[wire.index()].bel_pins.push(BelPin { bel, pin });
    }

    /// The wire of a bel pin, or `NONE`.
    pub fn bel_pin_wire(&self, bel: BelId, pin: Id) -> WireId {
        self.bels[bel.index()]
            .pins
            .get(&pin)
            .map_or(WireId::NONE, |p| p.wire)
    }

    /// The direction of a bel pin.
    pub fn bel_pin_type(&self, bel: BelId, pin: Id) -> Option<PortType> {
        self.bels[bel.index()].pins.get(&pin).map(|p| p.dir)
    }

    /// The bel at `loc`, or `NONE`.
    pub fn bel_by_location(&self, loc: Loc) -> BelId {
        self.bel_by_loc.get(&loc).copied().unwrap_or(BelId::NONE)
    }

    /// The bels of tile `(x, y)`.
    pub fn bels_by_tile(&self, x: i32, y: i32) -> &[BelId] {
        self.bels_by_tile
            .get(x as usize)
            .and_then(|c| c.get(y as usize))
            .map_or(&[], Vec::as_slice)
    }

    /// Pips leaving `wire`.
    pub fn pips_downhill(&self, wire: WireId) -> &[PipId] {
        &self.wires[wire.index()].downhill
    }

    /// Pips arriving at `wire`.
    pub fn pips_uphill(&self, wire: WireId) -> &[PipId] {
        &self.wires[wire.index()].uphill
    }

    #[allow(missing_docs)]
    pub fn pip(&self, pip: PipId) -> &PipInfo {
        &self.pips[pip.index()]
    }
    #[allow(missing_docs)]
    pub fn wire(&self, wire: WireId) -> &WireInfo {
        &self.wires[wire.index()]
    }
    #[allow(missing_docs)]
    pub fn bel(&self, bel: BelId) -> &BelInfo {
        &self.bels[bel.index()]
    }
}
