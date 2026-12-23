//! Logical D121 pad identities. These values describe pads, not ownership.

/// D121 GPIO bank.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Port {
    /// Bank A.
    A,
    /// Bank B.
    B,
    /// Bank C.
    C,
    /// Bank D.
    D,
    /// Bank E.
    E,
}

/// A validated logical pad. Package bonding and board wiring still determine
/// whether a pad is physically accessible. Copying this ID does not claim it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PinId(u8);
impl PinId {
    /// Validate a logical bank/pad pair.
    pub const fn new(port: Port, number: u8) -> Option<Self> {
        if number < [12, 12, 8, 28, 20][port as usize] {
            Some(Self((port as u8) * 32 + number))
        } else {
            None
        }
    }
    /// GPIO bank index for register addressing.
    pub const fn bank(self) -> usize {
        (self.0 >> 5) as usize
    }
    /// Pad number within its bank.
    pub const fn number(self) -> u8 {
        self.0 & 31
    }
    /// GPIO bank.
    pub const fn port(self) -> Port {
        match self.bank() {
            0 => Port::A,
            1 => Port::B,
            2 => Port::C,
            3 => Port::D,
            _ => Port::E,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_pad_round_trips_and_invalid_numbers_are_rejected() {
        for (port, count) in [
            (Port::A, 12),
            (Port::B, 12),
            (Port::C, 8),
            (Port::D, 28),
            (Port::E, 20),
        ] {
            for number in 0..count {
                let id = PinId::new(port, number).unwrap();
                assert_eq!(id.port(), port);
                assert_eq!(id.number(), number);
                assert_eq!(id.bank(), port as usize);
            }
            for number in count..=u8::MAX {
                assert_eq!(PinId::new(port, number), None);
            }
        }
    }
}
