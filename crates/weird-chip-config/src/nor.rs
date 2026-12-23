//! Qualified SPI NOR geometry shared by board tools and storage drivers.

/// Device profiles explicitly supported by the current single-lane NOR driver.
/// Adding a profile also requires qualifying its commands, SFDP and protection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Profile {
    /// Puya P25Q128, JEDEC 85 20 18, three-byte addressing.
    P25q128,
}
impl Profile {
    /// Match a qualified JEDEC identity. Capacity codes alone are insufficient.
    pub const fn from_jedec(id: [u8; 3]) -> Option<Self> {
        match id {
            [0x85, 0x20, 0x18] => Some(Self::P25q128),
            _ => None,
        }
    }
    /// JEDEC identity.
    pub const fn jedec(self) -> [u8; 3] {
        match self {
            Self::P25q128 => [0x85, 0x20, 0x18],
        }
    }
    /// Total accessible bytes.
    pub const fn capacity(self) -> u32 {
        match self {
            Self::P25q128 => 16 * 1024 * 1024,
        }
    }
    /// Uniform erase size used by the storage driver.
    pub const fn erase_size(self) -> u32 {
        match self {
            Self::P25q128 => 4096,
        }
    }
    /// Program page size. Writes must not cross a page boundary.
    pub const fn page_size(self) -> u32 {
        match self {
            Self::P25q128 => 256,
        }
    }
}
