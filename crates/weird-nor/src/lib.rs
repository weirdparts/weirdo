#![no_std]
#![forbid(unsafe_code)]
//! Single-lane SPI NOR storage, independent of the processor and executor.
//! Commands are intentionally limited to read, status, WREN, page program and
//! sector erase. This driver never changes protection, OTP, or address mode.
use embedded_storage::nor_flash::{
    ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash,
};

/// A transaction keeps CS asserted across command bytes and returned data.
pub trait CommandBus {
    type Error: core::fmt::Debug;
    fn command(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), Self::Error>;
    fn delay_us(&mut self, us: u32);
}
#[derive(Debug, PartialEq)]
pub enum Error<E> {
    Bus(E),
    UnsupportedId([u8; 3]),
    Sfdp,
    Range,
    Alignment,
    Timeout,
    Protected,
    NeedsErase,
    Verify,
    Faulted,
}
impl<E: core::fmt::Debug> NorFlashError for Error<E> {
    fn kind(&self) -> NorFlashErrorKind {
        match self {
            Self::Range => NorFlashErrorKind::OutOfBounds,
            Self::Alignment => NorFlashErrorKind::NotAligned,
            _ => NorFlashErrorKind::Other,
        }
    }
}
/// P25Q128-compatible 3-byte-address profile. JEDEC and SFDP must both agree.
/// New devices need an explicit qualified profile, not a capacity-byte guess.
pub struct Nor<B> {
    bus: B,
    id: [u8; 3],
    faulted: bool,
}
pub use weird_chip_config::nor::Profile;
pub const CAPACITY: u32 = Profile::P25q128.capacity();
pub const SECTOR: u32 = Profile::P25q128.erase_size();
impl<B: CommandBus> Nor<B> {
    /// Return the owned command transport. A previously failed write may leave
    /// the external chip busy; a new storage owner must check status before use.
    pub fn free(self) -> B {
        self.bus
    }
    pub fn new(bus: B) -> Result<Self, Error<B::Error>> {
        let mut n = Self {
            bus,
            id: [0; 3],
            faulted: false,
        };
        let mut id = [0; 3];
        n.cmd(&[0x9f], &mut id)?;
        if id != Profile::P25q128.jedec() {
            return Err(Error::UnsupportedId(id));
        }
        n.id = id;
        let mut h = [0; 16];
        n.cmd(&[0x5a, 0, 0, 0, 0], &mut h)?;
        if &h[..4] != b"SFDP" || h[5] != 1 || h[8] != 0 || h[10] != 1 || h[11] < 9 || h[15] != 0xff
        {
            return Err(Error::Sfdp);
        }
        let ptr = u32::from_le_bytes([h[12], h[13], h[14], 0]);
        let mut basic = [0; 36];
        n.cmd(
            &[0x5a, (ptr >> 16) as u8, (ptr >> 8) as u8, ptr as u8, 0],
            &mut basic,
        )?;
        // BFPT density, 3-byte addressing, 4K erase opcode, and erase type 1..4.
        let density = u32::from_le_bytes(basic[4..8].try_into().unwrap());
        if density != CAPACITY * 8 - 1
            || basic[2] & 6 != 0
            || basic[0] & 3 != 1
            || basic[1] != 0x20
            || !basic[28..36].chunks_exact(2).any(|t| t == [12, 0x20])
        {
            return Err(Error::Sfdp);
        }
        n.ready(10_000)?;
        Ok(n)
    }
    /// Qualified geometry for this driver instance.
    pub fn profile(&self) -> Profile {
        Profile::P25q128
    }
    pub fn id(&self) -> [u8; 3] {
        self.id
    }
    fn cmd(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), Error<B::Error>> {
        if self.faulted {
            return Err(Error::Faulted);
        }
        self.bus.command(tx, rx).map_err(|e| {
            self.faulted = true;
            Error::Bus(e)
        })
    }
    fn ready(&mut self, polls: u32) -> Result<u8, Error<B::Error>> {
        for _ in 0..polls {
            let mut s = [0];
            self.cmd(&[5], &mut s)?;
            if s[0] & 1 == 0 {
                return Ok(s[0]);
            }
            self.bus.delay_us(100);
        }
        self.faulted = true;
        Err(Error::Timeout)
    }
    fn enable(&mut self) -> Result<(), Error<B::Error>> {
        let status = self.ready(10_000)?;
        if status & 0x7c != 0 {
            return Err(Error::Protected);
        }
        self.cmd(&[6], &mut [])?;
        let mut s = [0];
        self.cmd(&[5], &mut s)?;
        if s[0] & 3 != 2 {
            return Err(Error::Protected);
        }
        Ok(())
    }
    fn range(offset: u32, len: usize) -> Result<(), Error<B::Error>> {
        if len > CAPACITY as usize
            || offset
                .checked_add(len as u32)
                .is_none_or(|end| end > CAPACITY)
        {
            Err(Error::Range)
        } else {
            Ok(())
        }
    }
    pub fn read(&mut self, mut offset: u32, bytes: &mut [u8]) -> Result<(), Error<B::Error>> {
        Self::range(offset, bytes.len())?;
        for chunk in bytes.chunks_mut(1024) {
            self.cmd(
                &[3, (offset >> 16) as u8, (offset >> 8) as u8, offset as u8],
                chunk,
            )?;
            offset += chunk.len() as u32;
        }
        Ok(())
    }
    /// Write across page boundaries and verify every page. A failed command
    /// poisons this owner until reset; no automatic mutation retry occurs.
    pub fn write(&mut self, mut offset: u32, mut bytes: &[u8]) -> Result<(), Error<B::Error>> {
        Self::range(offset, bytes.len())?;
        while !bytes.is_empty() {
            let len = bytes.len().min(256 - (offset as usize & 255));
            let page = &bytes[..len];
            let mut old = [0; 256];
            self.read(offset, &mut old[..len])?;
            if old[..len].iter().zip(page).any(|(a, b)| a & b != *b) {
                return Err(Error::NeedsErase);
            }
            if old[..len] != *page {
                self.enable()?;
                let mut tx = [0; 260];
                tx[..4].copy_from_slice(&[
                    2,
                    (offset >> 16) as u8,
                    (offset >> 8) as u8,
                    offset as u8,
                ]);
                tx[4..4 + len].copy_from_slice(page);
                self.cmd(&tx[..4 + len], &mut [])?;
                self.ready(10_000)?;
                self.read(offset, &mut old[..len])?;
                if old[..len] != *page {
                    self.faulted = true;
                    return Err(Error::Verify);
                }
            }
            bytes = &bytes[len..];
            offset += len as u32;
        }
        Ok(())
    }
    pub fn erase(&mut self, from: u32, to: u32) -> Result<(), Error<B::Error>> {
        if from > to {
            return Err(Error::Range);
        }
        Self::range(from, (to - from) as usize)?;
        if !from.is_multiple_of(SECTOR) || !to.is_multiple_of(SECTOR) {
            return Err(Error::Alignment);
        }
        for offset in (from..to).step_by(SECTOR as usize) {
            self.enable()?;
            self.cmd(
                &[
                    0x20,
                    (offset >> 16) as u8,
                    (offset >> 8) as u8,
                    offset as u8,
                ],
                &mut [],
            )?;
            self.ready(50_000)?;
            let mut buffer = [0; 256];
            for address in (offset..offset + SECTOR).step_by(256) {
                self.read(address, &mut buffer)?;
                if buffer.iter().any(|b| *b != 255) {
                    self.faulted = true;
                    return Err(Error::Verify);
                }
            }
        }
        Ok(())
    }
}
impl<B: CommandBus> ErrorType for Nor<B> {
    type Error = Error<B::Error>;
}
impl<B: CommandBus> ReadNorFlash for Nor<B> {
    const READ_SIZE: usize = 1;
    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        Nor::read(self, offset, bytes)
    }
    fn capacity(&self) -> usize {
        CAPACITY as usize
    }
}
impl<B: CommandBus> NorFlash for Nor<B> {
    const WRITE_SIZE: usize = 1;
    const ERASE_SIZE: usize = 4096;
    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        Nor::write(self, offset, bytes)
    }
    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        Nor::erase(self, from, to)
    }
}

/// Adapt any embedded-hal SPI device and delay provider to the NOR command bus.
/// The device implementation owns chip select and any shared-bus locking.
pub struct SpiDeviceBus<S, D> {
    device: S,
    delay: D,
}
impl<S, D> SpiDeviceBus<S, D> {
    pub fn new(device: S, delay: D) -> Self {
        Self { device, delay }
    }
    /// Return the SPI device and delay provider.
    pub fn free(self) -> (S, D) {
        (self.device, self.delay)
    }
}
impl<S: embedded_hal::spi::SpiDevice<u8>, D: embedded_hal::delay::DelayNs> CommandBus
    for SpiDeviceBus<S, D>
{
    type Error = S::Error;
    fn command(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), Self::Error> {
        use embedded_hal::spi::Operation;
        if rx.is_empty() {
            self.device.transaction(&mut [Operation::Write(tx)])
        } else {
            self.device
                .transaction(&mut [Operation::Write(tx), Operation::Read(rx)])
        }
    }
    fn delay_us(&mut self, us: u32) {
        self.delay.delay_us(us);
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

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests {
    use super::*;
    use std::{vec, vec::Vec};
    struct Mock {
        bytes: Vec<u8>,
        wel: bool,
        writes: Vec<(u8, u32, usize)>,
        protected: bool,
        busy: bool,
        drop_write: bool,
    }
    impl Mock {
        fn new() -> Self {
            Self {
                bytes: vec![255; 8192],
                wel: false,
                writes: vec![],
                protected: false,
                busy: false,
                drop_write: false,
            }
        }
    }
    impl CommandBus for Mock {
        type Error = ();
        fn delay_us(&mut self, _: u32) {}
        fn command(&mut self, tx: &[u8], rx: &mut [u8]) -> Result<(), ()> {
            let address = if tx.len() >= 4 {
                u32::from_be_bytes([0, tx[1], tx[2], tx[3]])
            } else {
                0
            };
            match tx[0] {
                0x9f => rx.copy_from_slice(&[0x85, 0x20, 0x18]),
                0x5a if address == 0 => rx.copy_from_slice(&[
                    b'S', b'F', b'D', b'P', 0, 1, 1, 255, 0, 0, 1, 9, 48, 0, 0, 255,
                ]),
                0x5a => {
                    rx.fill(0);
                    rx[0] = 1;
                    rx[1] = 0x20;
                    rx[4..8].copy_from_slice(&(CAPACITY * 8 - 1).to_le_bytes());
                    rx[28] = 12;
                    rx[29] = 0x20;
                }
                5 => {
                    rx[0] =
                        u8::from(self.wel) * 2 + u8::from(self.protected) * 4 + u8::from(self.busy)
                }
                6 => self.wel = true,
                3 => rx.copy_from_slice(&self.bytes[address as usize..address as usize + rx.len()]),
                2 => {
                    assert!(self.wel);
                    assert!(tx.len() - 4 <= 256 - (address as usize & 255));
                    self.writes.push((2, address, tx.len() - 4));
                    if !self.drop_write {
                        for (a, b) in self.bytes[address as usize..].iter_mut().zip(&tx[4..]) {
                            *a &= b;
                        }
                    }
                    self.wel = false;
                }
                0x20 => {
                    assert!(self.wel);
                    assert!(address.is_multiple_of(SECTOR));
                    self.writes.push((0x20, address, 4096));
                    self.bytes[address as usize..address as usize + 4096].fill(255);
                    self.wel = false;
                }
                _ => panic!("unexpected command"),
            }
            Ok(())
        }
    }
    #[test]
    fn splits_pages_and_checks_contents() {
        let mut n = Nor::new(Mock::new()).unwrap();
        n.write(250, &[0x55; 300]).unwrap();
        assert_eq!(n.bus.writes, [(2, 250, 6), (2, 256, 256), (2, 512, 38)]);
        assert_eq!(n.write(250, &[255]), Err(Error::NeedsErase));
        n.erase(0, 4096).unwrap();
        assert!(n.bus.bytes.iter().all(|b| *b == 255));
    }
    #[test]
    fn invalid_requests_do_not_mutate() {
        let mut n = Nor::new(Mock::new()).unwrap();
        assert_eq!(n.write(CAPACITY, &[0]), Err(Error::Range));
        assert_eq!(n.erase(1, 4096), Err(Error::Alignment));
        assert_eq!(n.erase(4096, 0), Err(Error::Range));
        assert!(n.bus.writes.is_empty());
        n.bus.protected = true;
        assert_eq!(n.write(0, &[0]), Err(Error::Protected));
        assert!(n.bus.writes.is_empty());
    }
    #[test]
    fn failures_poison_owner() {
        let mut n = Nor::new(Mock::new()).unwrap();
        n.bus.drop_write = true;
        assert_eq!(n.write(0, &[0]), Err(Error::Verify));
        assert_eq!(n.read(0, &mut [0]), Err(Error::Faulted));
        let mut n = Nor::new(Mock::new()).unwrap();
        n.bus.busy = true;
        assert_eq!(n.write(0, &[0]), Err(Error::Timeout));
        assert!(n.bus.writes.is_empty());
    }
}
