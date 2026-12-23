#![no_std]
#![forbid(unsafe_code)]
//! Read GT911 contact reports without allocation or an executor.
//!
//! The caller owns the I2C bus and handles reset and address selection. Call
//! `initialize` to verify the product and existing panel configuration before
//! polling. Width and height are the configured
//! controller coordinate bounds. This reader supports coordinates 0..4096 and
//! tracking IDs 0..16. Contact area, keys and gestures are not exposed.
//!
//! A fresh zero-contact report means release; `None` means retain the last frame.
//! Data-read failures do not acknowledge the report. A completed data read is
//! acknowledged before validation. Invalid counts are rejected without an ack.
//! Errors never return a partial frame. After an I2C error the caller decides
//! whether to retry, reset the controller, or stop the application.

use embedded_hal::i2c::I2c;

/// A bus failure or a malformed controller report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Underlying I2C error, preserved for recovery decisions.
    Bus(E),
    /// Invalid count, tracking ID, duplicate ID or out-of-bounds coordinate.
    InvalidReport,
}

/// A startup failure. Initialization never rewrites the stored panel geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError<E> {
    /// Underlying I²C error.
    Bus(E),
    /// Requested bounds are invalid or differ from the controller's settings.
    Dimensions,
    /// Controller did not identify itself as a GT911.
    ProductId([u8; 4]),
}

/// Verify panel dimensions, enter normal mode, verify the product, and clear
/// stale contact status. Reset and address selection must already be complete.
pub fn initialize<I: I2c>(
    bus: &mut I,
    address: u8,
    width: u16,
    height: u16,
) -> Result<(), InitError<I::Error>> {
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err(InitError::Dimensions);
    }
    let mut dimensions = [0; 4];
    bus.write_read(address, &[0x80, 0x48], &mut dimensions)
        .map_err(InitError::Bus)?;
    if u16::from_le_bytes([dimensions[0], dimensions[1]]) != width
        || u16::from_le_bytes([dimensions[2], dimensions[3]]) != height
    {
        return Err(InitError::Dimensions);
    }
    bus.write(address, &[0x80, 0x40, 0])
        .map_err(InitError::Bus)?;
    let mut id = [0; 4];
    bus.write_read(address, &[0x81, 0x40], &mut id)
        .map_err(InitError::Bus)?;
    if &id != b"911\0" {
        return Err(InitError::ProductId(id));
    }
    bus.write(address, &[0x81, 0x4e, 0]).map_err(InitError::Bus)
}

/// One validated contact. The packed representation is private.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact(u32);
impl Contact {
    /// Controller tracking ID, independent of position in the report.
    pub fn id(self) -> u8 {
        ((self.0 >> 24) & 15) as u8
    }
    /// Horizontal coordinate in controller space.
    pub fn x(self) -> u16 {
        ((self.0 >> 12) & 4095) as u16
    }
    /// Vertical coordinate in controller space.
    pub fn y(self) -> u16 {
        (self.0 & 4095) as u16
    }
}

/// Five packed contacts. Zero denotes an unused slot, including after release.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Contacts([u32; 5]);

/// Read one GT911 report using the documented eight-byte contact records.
/// None means no fresh report; an empty frame means all fingers released.
pub fn poll<I: I2c>(
    bus: &mut I,
    address: u8,
    width: u16,
    height: u16,
) -> Result<Option<Contacts>, Error<I::Error>> {
    let mut status = [0];
    bus.write_read(address, &[0x81, 0x4e], &mut status)
        .map_err(Error::Bus)?;
    if status[0] & 0x80 == 0 {
        return Ok(None);
    }
    let count = usize::from(status[0] & 15);
    if count > 5 {
        return Err(Error::InvalidReport);
    }
    let mut bytes = [0; 40];
    let report = &mut bytes[..count * 8];
    if count != 0 {
        bus.write_read(address, &[0x81, 0x4f], report)
            .map_err(Error::Bus)?;
    }
    bus.write(address, &[0x81, 0x4e, 0]).map_err(Error::Bus)?;
    let mut contacts = Contacts::default();
    for (slot, point) in report.chunks_exact(8).enumerate() {
        let x = u16::from_le_bytes([point[1], point[2]]);
        let y = u16::from_le_bytes([point[3], point[4]]);
        if !contacts.set(slot, point[0], x, y, width, height) {
            return Err(Error::InvalidReport);
        }
    }
    Ok(Some(contacts))
}

impl Contacts {
    // The first word's unused bits 28..30 hold the report length.
    /// Number of active contacts in this report.
    pub fn len(&self) -> usize {
        ((self.0[0] >> 28) & 7) as usize
    }

    /// Validate and append a controller contact without allocating.
    fn set(&mut self, slot: usize, id: u8, x: u16, y: u16, width: u16, height: u16) -> bool {
        if slot >= 5
            || slot != self.len()
            || id >= 16
            || x >= width
            || y >= height
            || x >= 4096
            || y >= 4096
        {
            return false;
        }
        let bit = 1 << id;
        if self.ids() & bit != 0 {
            return false;
        }
        self.0[slot] = (1 << 31) | (u32::from(id) << 24) | (u32::from(x) << 12) | u32::from(y);
        self.0[0] += 1 << 28;
        true
    }

    /// True when a fresh report indicates all contacts have been released.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Contacts in controller report order. Tracking IDs survive reordering.
    pub fn iter(&self) -> impl Iterator<Item = Contact> + '_ {
        self.0.iter().take(self.len()).map(|&word| Contact(word))
    }

    /// Bit mask of active tracking IDs.
    pub fn ids(&self) -> u32 {
        let mut ids = 0;
        for &contact in &self.0 {
            if contact != 0 {
                ids |= 1 << ((contact >> 24) & 15);
            }
        }
        ids
    }
}

impl<E: core::fmt::Debug> core::fmt::Display for Error<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}
impl<E: core::error::Error + 'static> core::error::Error for Error<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Bus(error) => Some(error),
            _ => None,
        }
    }
}

impl<E: core::fmt::Debug> core::fmt::Display for InitError<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}
impl<E: core::error::Error + 'static> core::error::Error for InitError<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Bus(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests;
