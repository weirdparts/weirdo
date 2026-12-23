//! D121 variants from the ArtInChip D12x datasheet, revision 1.1, table 1.
//!
//! Source: <https://artinchip.com/upload/files/product/20240201/17067892866374626.pdf>
//! Memory sizes here are capacities, not usable linker regions. PSRAM requires
//! controller initialization before access.

/// Exact D121 package variants currently described by this scaffold.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Part {
    /// D121BAV, QFN68, 4 MiB PSRAM.
    D121Bav,
    /// D121BBV, QFN68, 8 MiB PSRAM.
    D121Bbv,
}

impl Part {
    /// Number of in-package XSPI PSRAM channels.
    pub const fn psram_channels(self) -> u8 {
        match self {
            Self::D121Bav => 1,
            Self::D121Bbv => 2,
        }
    }

    /// Manufacturer part number.
    pub const fn name(self) -> &'static str {
        match self {
            Self::D121Bav => "D121BAV",
            Self::D121Bbv => "D121BBV",
        }
    }

    /// Installed PSRAM capacity, which is not necessarily initialized by boot.
    pub const fn psram_bytes(self) -> usize {
        match self {
            Self::D121Bav => 4 * 1024 * 1024,
            Self::D121Bbv => 8 * 1024 * 1024,
        }
    }
}

/// CPU PLL plans and register decoding.
pub mod clock;

/// Validated logical GPIO identities, independent of peripheral ownership.
pub mod gpio;
