//! The real-time clock in the backup domain.
//!
//! A 20-bit prescaler divides a low-speed clock (the internal LSI or a
//! 32.768 kHz crystal on LSE) into ticks for a 32-bit counter. The registers
//! are 16 bits wide, and each write waits for the slow clock domain to take
//! the one before it.

use core::ptr::{read_volatile, write_volatile};

const BASE: usize = 0x4000_0000;
const CRL: *mut u16 = (BASE + 0x04) as *mut u16;
const PRLH: *mut u16 = (BASE + 0x08) as *mut u16;
const PRLL: *mut u16 = (BASE + 0x0c) as *mut u16;
const CNTH: *mut u16 = (BASE + 0x18) as *mut u16;
const CNTL: *mut u16 = (BASE + 0x1c) as *mut u16;
const ALRH: *mut u16 = (BASE + 0x20) as *mut u16;
const ALRL: *mut u16 = (BASE + 0x24) as *mut u16;
const BDCR: *mut u16 = (BASE + 0x30) as *mut u16;
const RTCCR: *mut u16 = (BASE + 0x3c) as *mut u16;
const BACKUP: usize = BASE + 0x40;

/// Backup data registers, kept across resets while the backup domain has power.
pub const BACKUP_REGISTERS: usize = 16;

const CRL_ALR: u16 = 1 << 1;
const CRL_RSF: u16 = 1 << 3;
const CRL_CNF: u16 = 1 << 4;
const CRL_RTOFF: u16 = 1 << 5;
const BDCR_LSEON: u16 = 1;
const BDCR_LSERDY: u16 = 1 << 1;
const BDCR_RTCSEL: u16 = 3 << 8;
const BDCR_RTCEN: u16 = 1 << 15;

const SPIN: u32 = 1_000_000;

/// The RTC's clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// The external 32.768 kHz crystal.
    Lse = 1,
    /// The internal low-speed oscillator.
    Lsi = 2,
}

/// The RTC did not respond in time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Timeout;

/// The RTC, taken from [`crate::Peripherals`].
pub struct Rtc {
    _private: (),
}

pub(crate) fn wait(mask: u16, register: *const u16) -> Result<(), Timeout> {
    for _ in 0..SPIN {
        // SAFETY: a fixed register of this part.
        if unsafe { read_volatile(register) } & mask != 0 {
            return Ok(());
        }
    }
    Err(Timeout)
}

/// Wait until the backup domain has taken the last write, so a read sees it.
pub(crate) fn settled() -> Result<(), Timeout> {
    wait(CRL_RTOFF, CRL)
}

pub(crate) fn write(register: *mut u16, value: u16) -> Result<(), Timeout> {
    wait(CRL_RTOFF, CRL)?;
    // SAFETY: a fixed register of this part.
    unsafe { write_volatile(register, value) };
    Ok(())
}

impl Rtc {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }

    /// Run the counter from `source`, one tick every `divider` cycles of it
    /// (1 to 2^20). The counter keeps its value.
    pub fn start(&mut self, source: Source, divider: u32) -> Result<(), Timeout> {
        // SAFETY: a fixed register of this part, owned through this handle.
        let mut bdcr = unsafe { read_volatile(BDCR) };
        if source == Source::Lse && bdcr & BDCR_LSEON == 0 {
            bdcr |= BDCR_LSEON;
            write(BDCR, bdcr)?;
            wait(BDCR_LSERDY, BDCR)?;
        }
        write(
            BDCR,
            (bdcr & !BDCR_RTCSEL) | (source as u16) << 8 | BDCR_RTCEN,
        )?;
        let reload = divider.clamp(1, 1 << 20) - 1;
        self.configure(&[(PRLH, (reload >> 16) as u16), (PRLL, reload as u16)])
    }

    /// The counter.
    pub fn counter(&self) -> u32 {
        loop {
            // SAFETY: fixed registers of this part, owned through this handle.
            let (high, low, again) = unsafe {
                (
                    read_volatile(CNTH),
                    read_volatile(CNTL),
                    read_volatile(CNTH),
                )
            };
            if high == again {
                return (high as u32) << 16 | low as u32;
            }
        }
    }

    /// Set the counter.
    pub fn set_counter(&mut self, value: u32) -> Result<(), Timeout> {
        self.configure(&[(CNTH, (value >> 16) as u16), (CNTL, value as u16)])
    }

    /// Raise the alarm flag when the counter reaches `value`.
    pub fn set_alarm(&mut self, value: u32) -> Result<(), Timeout> {
        // SAFETY: a fixed register of this part, owned through this handle.
        write(CRL, unsafe { read_volatile(CRL) } & !CRL_ALR)?;
        self.configure(&[(ALRH, (value >> 16) as u16), (ALRL, value as u16)])
    }

    /// Whether the alarm has gone off since it was set.
    pub fn alarm(&self) -> bool {
        // SAFETY: a fixed register of this part, owned through this handle.
        unsafe { read_volatile(CRL) & CRL_ALR != 0 }
    }

    /// Backup data register `index` (0 to 15).
    pub fn backup(&self, index: usize) -> u16 {
        // SAFETY: a backup data register of this part, owned through this handle.
        unsafe { read_volatile((BACKUP + 4 * (index % BACKUP_REGISTERS)) as *const u16) }
    }

    /// Set backup data register `index` (0 to 15).
    pub fn set_backup(&mut self, index: usize, value: u16) -> Result<(), Timeout> {
        write((BACKUP + 4 * (index % BACKUP_REGISTERS)) as *mut u16, value)
    }

    /// The 7-bit calibration that drops RTC clock pulses to slow the counter.
    pub fn calibration(&self) -> u8 {
        // SAFETY: a fixed register of this part, owned through this handle.
        (unsafe { read_volatile(RTCCR) } & 0x7f) as u8
    }

    /// Set the calibration, 0 to 127.
    pub fn set_calibration(&mut self, value: u8) -> Result<(), Timeout> {
        // SAFETY: a fixed register of this part, owned through this handle.
        let rtccr = unsafe { read_volatile(RTCCR) };
        write(RTCCR, rtccr & !0x7f | u16::from(value & 0x7f))
    }

    /// Wait until the counter registers have caught up with the RTC clock,
    /// as needed after a reset before trusting [`Rtc::counter`].
    pub fn sync(&mut self) -> Result<(), Timeout> {
        // SAFETY: a fixed register of this part, owned through this handle.
        write(CRL, unsafe { read_volatile(CRL) } & !CRL_RSF)?;
        wait(CRL_RSF, CRL)
    }

    fn configure(&mut self, writes: &[(*mut u16, u16)]) -> Result<(), Timeout> {
        // SAFETY: a fixed register of this part, owned through this handle.
        let crl = unsafe { read_volatile(CRL) };
        write(CRL, crl | CRL_CNF)?;
        for &(register, value) in writes {
            write(register, value)?;
        }
        write(CRL, crl & !CRL_CNF)?;
        wait(CRL_RTOFF, CRL)
    }
}
