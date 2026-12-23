//! Internal flash data partition with `embedded-storage` NOR traits.
//!
//! Upstream ch32-hal leaves the X035 (`flash_x0`) program/erase backend
//! unimplemented. This uses the 256-byte fast page erase/program sequence.
//! Each operation masks interrupts for a few milliseconds while the CPU
//! stalls on flash; USB service resumes afterwards. Offsets are relative to
//! the partition, which must lie entirely above the running image.

pub use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};

/// Erase and program granularity in bytes.
pub const PAGE: u32 = 256;
/// CH32X035G8U6 user flash capacity.
pub const CAPACITY: u32 = 62 * 1024;

/// Storage error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Access past the partition, or a partition outside user flash.
    OutOfBounds,
    /// Offset or length is not a whole number of pages.
    NotAligned,
    /// The partition overlaps the running application image.
    OverlapsImage,
    /// Read-back after programming did not match.
    Verify,
    /// NOR programming can only clear bits; erase first.
    NotErased,
}

#[cfg_attr(not(all(target_arch = "riscv32", feature = "x035")), allow(dead_code))]
/// Validate a partition against flash capacity and the image's end offset.
pub(crate) fn check_partition(offset: u32, size: u32, image_end: u32) -> Result<(), Error> {
    if size == 0 || offset.checked_add(size).is_none_or(|end| end > CAPACITY) {
        return Err(Error::OutOfBounds);
    }
    if !offset.is_multiple_of(PAGE) || !size.is_multiple_of(PAGE) {
        return Err(Error::NotAligned);
    }
    if offset < image_end {
        return Err(Error::OverlapsImage);
    }
    Ok(())
}

#[cfg_attr(not(all(target_arch = "riscv32", feature = "x035")), allow(dead_code))]
/// Validate an access within a partition of `size` bytes.
pub(crate) fn check_access(size: u32, offset: u32, len: usize, align: u32) -> Result<(), Error> {
    let len = u32::try_from(len).map_err(|_| Error::OutOfBounds)?;
    if offset.checked_add(len).is_none_or(|end| end > size) {
        return Err(Error::OutOfBounds);
    }
    if !offset.is_multiple_of(align) || !len.is_multiple_of(align) {
        return Err(Error::NotAligned);
    }
    Ok(())
}

#[cfg_attr(not(all(target_arch = "riscv32", feature = "x035")), allow(dead_code))]
/// Whether `new` can be programmed over `old` without an erase.
pub(crate) fn programmable(old: &[u8], new: &[u8]) -> bool {
    old.iter().zip(new).all(|(o, n)| o & n == *n)
}

impl embedded_storage::nor_flash::NorFlashError for Error {
    fn kind(&self) -> embedded_storage::nor_flash::NorFlashErrorKind {
        use embedded_storage::nor_flash::NorFlashErrorKind;
        match self {
            Self::OutOfBounds | Self::OverlapsImage => NorFlashErrorKind::OutOfBounds,
            Self::NotAligned => NorFlashErrorKind::NotAligned,
            Self::Verify | Self::NotErased => NorFlashErrorKind::Other,
        }
    }
}

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
pub use hardware::Storage;

#[cfg(all(target_arch = "riscv32", feature = "x035"))]
mod hardware {
    use super::{Error, PAGE, check_access, check_partition};
    use crate::pac;
    use ch32_hal::{Peri, peripherals};
    use embedded_storage::nor_flash::{ErrorType, NorFlash, ReadNorFlash};

    /// Code-flash alias used for program/erase addressing and reads.
    const BASE: u32 = 0x0800_0000;
    const KEYS: [u32; 2] = [0x4567_0123, 0xcdef_89ab];

    /// Owned data partition in internal flash.
    pub struct Storage {
        _flash: Peri<'static, peripherals::FLASH>,
        offset: u32,
        size: u32,
    }

    fn image_end() -> u32 {
        unsafe extern "C" {
            static _data_lma: u8;
            static _data_vma: u8;
            static _edata: u8;
        }
        // QingKe link.x places .data last in flash; only symbol addresses are used.
        let (lma, start, end) = (
            &raw const _data_lma as u32,
            &raw const _data_vma as u32,
            &raw const _edata as u32,
        );
        (lma & !BASE) + (end - start)
    }

    impl Storage {
        /// Claim `size` bytes at flash `offset` (from the start of user flash).
        pub fn new(
            flash: Peri<'static, peripherals::FLASH>,
            offset: u32,
            size: u32,
        ) -> Result<Self, Error> {
            check_partition(offset, size, image_end())?;
            Ok(Self {
                _flash: flash,
                offset,
                size,
            })
        }

        /// Program bytes with NOR semantics: bits only change from 1 to 0.
        /// The chip programs whole pages, so a partial-page program erases
        /// and rewrites its page; that page's other bytes are not
        /// power-loss safe during the call.
        pub fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
            check_access(self.size, offset, bytes.len(), 1)?;
            let (mut at, mut rest) = (offset, bytes);
            while !rest.is_empty() {
                let page = at & !(PAGE - 1);
                let start = (at - page) as usize;
                let (chunk, tail) = rest.split_at(rest.len().min(PAGE as usize - start));
                let mut buf = [0; PAGE as usize];
                self.read(page, &mut buf)?;
                let old = &mut buf[start..start + chunk.len()];
                if !super::programmable(old, chunk) {
                    return Err(Error::NotErased);
                }
                if old != chunk {
                    old.copy_from_slice(chunk);
                    self.page(page, Some(&buf))?;
                }
                at += chunk.len() as u32;
                rest = tail;
            }
            Ok(())
        }

        /// Partition start offset in user flash.
        pub fn offset(&self) -> u32 {
            self.offset
        }

        fn page(&mut self, offset: u32, data: Option<&[u8]>) -> Result<(), Error> {
            let address = BASE + self.offset + offset;
            let flash = pac::FLASH;
            let busy = || while flash.statr().read().bsy() {};
            critical_section::with(|_| {
                for key in KEYS {
                    flash.keyr().write(|w| w.set_keyr(key));
                }
                for key in KEYS {
                    flash.modekeyr().write(|w| w.set_modekeyr(key));
                }
                flash.ctlr().write(|w| w.set_fter(true));
                flash.addr().write(|w| w.set_far(address));
                flash.ctlr().write(|w| {
                    w.set_fter(true);
                    w.set_strt(true);
                });
                busy();
                if let Some(data) = data {
                    flash.ctlr().write(|w| w.set_ftpg(true));
                    flash.ctlr().write(|w| {
                        w.set_ftpg(true);
                        w.set_bufrst(true);
                    });
                    flash.addr().write(|w| w.set_far(address));
                    busy();
                    for (i, word) in data.chunks_exact(4).enumerate() {
                        let word = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
                        // The page buffer is loaded through the target address.
                        unsafe { ((address as *mut u32).add(i)).write_volatile(word) };
                        flash.ctlr().write(|w| {
                            w.set_ftpg(true);
                            w.set_bufload(true);
                        });
                        busy();
                    }
                    flash.ctlr().write(|w| {
                        w.set_ftpg(true);
                        w.set_strt(true);
                    });
                    busy();
                }
                flash.ctlr().write(|w| w.set_lock(true));
            });
            let mut bytes = [0; PAGE as usize];
            self.read(offset, &mut bytes)?;
            let expected = |i: usize| data.map_or(0xff, |d| d[i]);
            if bytes.iter().enumerate().all(|(i, &b)| b == expected(i)) {
                Ok(())
            } else {
                Err(Error::Verify)
            }
        }
    }

    impl ErrorType for Storage {
        type Error = Error;
    }

    impl ReadNorFlash for Storage {
        const READ_SIZE: usize = 1;

        fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
            check_access(self.size, offset, bytes.len(), 1)?;
            let address = BASE + self.offset + offset;
            for (i, byte) in bytes.iter_mut().enumerate() {
                // In-bounds flash, checked above.
                *byte = unsafe { ((address as *const u8).add(i)).read_volatile() };
            }
            Ok(())
        }

        fn capacity(&self) -> usize {
            self.size as usize
        }
    }

    impl NorFlash for Storage {
        const WRITE_SIZE: usize = PAGE as usize;
        const ERASE_SIZE: usize = PAGE as usize;

        fn erase(&mut self, from: u32, to: u32) -> Result<(), Error> {
            let len = to.checked_sub(from).ok_or(Error::OutOfBounds)?;
            check_access(self.size, from, len as usize, PAGE)?;
            for page in (from..to).step_by(PAGE as usize) {
                self.page(page, None)?;
            }
            Ok(())
        }

        /// Erases and programs whole pages; prior contents are replaced.
        fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
            check_access(self.size, offset, bytes.len(), PAGE)?;
            for (i, data) in bytes.chunks_exact(PAGE as usize).enumerate() {
                self.page(offset + i as u32 * PAGE, Some(data))?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partitions_stay_inside_flash_and_above_the_image() {
        assert_eq!(check_partition(0x6c00, 0x400, 0x5000), Ok(()));
        assert_eq!(check_partition(0x6c00, 0, 0x5000), Err(Error::OutOfBounds));
        assert_eq!(
            check_partition(0xf700, 0x200, 0x5000),
            Err(Error::OutOfBounds)
        );
        assert_eq!(check_partition(0xf700, 0x100, 0x5000), Ok(()));
        assert_eq!(
            check_partition(u32::MAX - 255, 256, 0),
            Err(Error::OutOfBounds)
        );
        assert_eq!(
            check_partition(0x6c80, 0x100, 0x5000),
            Err(Error::NotAligned)
        );
        assert_eq!(
            check_partition(0x4f00, 0x400, 0x5000),
            Err(Error::OverlapsImage)
        );
    }

    #[test]
    fn programs_only_clear_bits() {
        assert!(programmable(&[0xff, 0xf0], &[0x12, 0x30]));
        assert!(!programmable(&[0x0f], &[0x10]));
        assert!(programmable(&[0x00], &[0x00]));
    }

    #[test]
    fn accesses_are_partition_relative_and_page_granular() {
        assert_eq!(check_access(0x400, 0, 0x400, PAGE), Ok(()));
        assert_eq!(
            check_access(0x400, 0x300, 0x200, PAGE),
            Err(Error::OutOfBounds)
        );
        assert_eq!(
            check_access(0x400, 0x80, 0x100, PAGE),
            Err(Error::NotAligned)
        );
        assert_eq!(check_access(0x400, 0, 3, PAGE), Err(Error::NotAligned));
        assert_eq!(check_access(0x400, 0x3ff, 1, 1), Ok(()));
        assert_eq!(check_access(0x400, u32::MAX, 2, 1), Err(Error::OutOfBounds));
    }
}
