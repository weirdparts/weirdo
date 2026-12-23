//! Experimental in-package OPI PSRAM bring-up from an SRAM-resident program.
//!
//! Supports the APS3208K-compatible ID in the vendor D12x OPI profile. Unknown
//! IDs stop initialization before mapped memory access. This implementation
//! deliberately uses uncached memory and leaves CPU/UART frequencies intact.
//! See `docs/src/content/docs/chips/d121/psram.md` for usage and `docs/internal/development/psram.md`
//! for controller sequencing and hardware validation records.

use super::{mmio, timer};
use crate::{
    PART,
    calculations::pll_rate,
    psram_config::{initial_write_dummy, sequence, training_phase},
};

const XSPI: usize = 0x1030_0000;
const SYSCFG: usize = 0x1800_0000;
const BASE: usize = 0x4000_0000;
pub(crate) const SYSMAP: usize = 0x2fff_f000;
const TIMEOUT_TICKS: u64 = 40_000; // 10 ms for short register transfers
const ERROR_MASK: u32 = 0x01ff_cf00; // ISR errors, excluding DONE and FIFO levels

/// A bring-up failure. No memory reference is returned on failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Safe initialization requires the HAL's SRAM startup to have completed.
    Startup,
    /// Initialization requires the data cache to be disabled on entry.
    CacheEnabled,
    /// The ROM system map does not match the documented PSRAM address range.
    MemoryMap,
    /// PLL_FRA0 is not an enabled, integer-mode PLL with system output selected.
    ClockState,
    /// A shared PLL consumer is enabled, so an inactive PLL cannot be set up.
    ClockInUse,
    /// No documented divider yields a 50..100 MHz OPI clock.
    ClockRate,
    /// Controller polling timed out; the register offset identifies the wait.
    Timeout(u16),
    /// XSPI reported a transfer error, containing its interrupt status.
    Transfer(u32),
    /// Unsupported memory ID on a channel. Contains channel and observed bytes.
    UnknownId(u8, u32),
    /// Mode-register readback did not match the configured OPI profile.
    Configuration(u8, u32),
    /// No passing phase interval with sufficient margin on the given channel.
    Training(u8, u16),
    /// A memory word did not match. Contains byte offset, expected, and observed.
    Memory(usize, u32, u32),
}

/// Progress notifications for an SRAM diagnostic, before memory is exposed.
#[derive(Clone, Copy, Debug)]
pub enum Progress {
    /// Controller input frequency in Hz; OPI clock is half this rate.
    Clock(u32),
    /// Channel and the four bytes returned from mode-register address 2.
    Id(u8, u32),
    /// Channel, passing phase mask, and chosen phase.
    Trained(u8, u16, u8),
    /// Full-capacity memory test is starting; capacity in bytes.
    Testing(usize),
    /// A full-capacity pattern pass completed, numbered from zero.
    Pass(u8),
}

/// Non-cloneable ownership of XSPI and the in-package memory.
pub struct Instance {
    _private: (),
}

impl Instance {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }

    /// Adopt only unused memory from the checked PSRAM application startup.
    ///
    /// Does not train, clear memory, reset the controller or expose code/stack
    /// reservations. Consumes the controller token so initialization cannot run
    /// later through it. Requires the experimental `rt-psram` first-stage contract.
    #[cfg(feature = "rt-psram")]
    pub fn adopt_from_runtime(self) -> Result<Region, Error> {
        let start = super::runtime::psram_free_start().ok_or(Error::Startup)? as usize;
        Ok(Region {
            address: start,
            words: (BASE + PART.psram_bytes() - start) / 2,
        })
    }

    /// Initialize owned PSRAM under the HAL's SRAM runtime.
    ///
    /// Returns [`Error::Startup`] with no hardware changes if that runtime has
    /// not run. Startup and its linker keep code, statics, vectors and stacks
    /// outside PSRAM and drain inherited DMA. This unique instance excludes
    /// existing safe PSRAM users. Cache and mapping checks still run normally.
    /// Foreign SRAM startup uses [`Self::initialize_with_max_clock`] with its
    /// explicit safety contract. The checked `rt-psram` startup instead uses
    /// `adopt_from_runtime` and cannot initialize live application memory again.
    pub fn initialize_from_runtime(
        self,
        max_hz: u32,
        progress: impl FnMut(Progress),
    ) -> Result<Psram, Error> {
        #[cfg(feature = "rt")]
        let ready = super::runtime::has_sram_startup();
        #[cfg(not(feature = "rt"))]
        let ready = false;
        if !ready {
            return Err(Error::Startup);
        }
        // SAFETY: runtime residency and DMA guarantees plus unique controller
        // ownership exclude references or bus masters using this memory. Safe
        // callbacks cannot create such access before initialization succeeds.
        unsafe { self.initialize_with_max_clock(max_hz, progress) }
    }

    /// Initialize, train, and zero the selected part's PSRAM.
    /// Exhaustive capacity tests are separate: call [`Psram::test_and_clear`]
    /// explicitly for bring-up or diagnostics before lending memory.
    ///
    /// This is destructive to PSRAM contents. Polls use the D121 core timer.
    /// CPU/UART clocks are not changed. An inactive PLL_FRA0 is started at
    /// 384 MHz only when its other consumers are gated off. An active PLL is
    /// preserved; unsupported fractional/spread-spectrum states are rejected.
    ///
    /// # Safety
    /// The caller, its stack/data, interrupt handlers, and `progress` must live
    /// outside PSRAM. No reference, code, allocator, or bus master may access
    /// PSRAM until this call succeeds. Enter from the ROM SRAM loader with data
    /// cache disabled, not from arbitrary vendor firmware. These conditions
    /// must hold even while the progress callback runs. The 24 MHz oscillator
    /// and 4 MHz core timer must be running. After success, only the returned
    /// owner may lend CPU memory; do not reconfigure XSPI or its clocks through
    /// another interface while it lives.
    pub unsafe fn initialize(self, progress: impl FnMut(Progress)) -> Result<Psram, Error> {
        // SAFETY: identical contract, default maximum qualified OPI rate.
        unsafe { self.initialize_with_max_clock(100_000_000, progress) }
    }
    /// Initialize at the fastest available OPI rate not exceeding the limit.
    /// The qualified latency/training profile supports 50..100 MHz only.
    /// # Safety
    /// Same SRAM residency and exclusive-memory contract as [`Self::initialize`].
    pub unsafe fn initialize_with_max_clock(
        self,
        max_hz: u32,
        mut progress: impl FnMut(Progress),
    ) -> Result<Psram, Error> {
        if !(50_000_000..=100_000_000).contains(&max_hz) {
            return Err(Error::ClockRate);
        }

        let mhcr: u32;
        // SAFETY: machine-mode CSR read on the D121's E907 core.
        unsafe {
            core::arch::asm!("csrr {0}, 0x7c1", out(reg) mhcr, options(nostack));
        }
        if mhcr & 2 != 0 {
            return Err(Error::CacheEnabled);
        }
        if mmio::read(SYSMAP + 0x28) != 0x40000 || mmio::read(SYSMAP + 0x30) != 0x60000 {
            return Err(Error::MemoryMap);
        }
        let pll = prepare_clock()?;
        if pll & 0x0015_0000 != 0x0015_0000
            || (pll & 0x30 != 0 && pll & (1 << 19) == 0)
            || mmio::read(mmio::CMU + 0x60) & (1 << 20) != 0
            || mmio::read(mmio::CMU + 0x80) & (1 << 31) != 0
        {
            return Err(Error::ClockState);
        }
        let source = pll_rate(pll, 24_000_000);
        let divider = (1..=16)
            .find(|d| (100_000_000..=max_hz * 2).contains(&(source / d)))
            .ok_or(Error::ClockRate)?;
        let input_hz = source / divider;
        progress(Progress::Clock(input_hz));

        // No data-cache lines may predate this mapping: checked above and
        // required by the ROM-entry contract. Vendor uncacheable mapping.
        mmio::write(SYSMAP + 0x34, 4);
        mmio::fence();
        if mmio::read(SYSMAP + 0x34) != 4 {
            return Err(Error::MemoryMap);
        }
        mmio::enable_clock(0x800, false);
        mmio::write(SYSCFG + 0x20, mmio::read(SYSCFG + 0x20) | (3 << 16));
        // Enable at nominal 1.8 V, preserving unrelated and reserved fields.
        let ldo = mmio::read(SYSCFG + 0x24);
        mmio::write(SYSCFG + 0x24, (ldo & !0x37) | 0x13);
        timer::delay_us(200);

        mmio::write(mmio::CMU + 0x45c, 0x1000 | (divider - 1));
        timer::delay_us(10);
        mmio::write(mmio::CMU + 0x45c, 0x3100 | (divider - 1));
        timer::delay_us(10);
        write(0x50, input_hz / 1000); // hardware transaction timeout, nominal 1 ms
        write(0x00, 0x11a9); // OPI, single channel, timeout, split wrap, 2K boundary
        write(0x04, 0); // vendor DDR mode: module clock / 2
        write(0x08, 0x0048_0001); // CS read hold 4, write hold 8, CPHA=1
        write(0x20, 0); // polled; no interrupt or DMA requests
        for channel in 0..channels() {
            let base = 0x70 + usize::from(channel) * 0x10;
            for (index, &value) in [0x0606_0606, 0x0606_0606, 0x3606_2636, 0x26]
                .iter()
                .enumerate()
            {
                write(base + 4 * index, value);
            }
            set_phase(channel, 3);
        }
        let mut device = Psram {
            _instance: self,
            input_hz,
            ids: [0; 2],
            phases: [0; 2],
        };
        for channel in 0..channels() {
            select(channel)?;
            transfer(0xff, 0, 0, Some(&[0]), 0)?;
            timer::delay_us(200);
            let id = transfer(0x40, 2, 3, None, 4)?;
            progress(Progress::Id(channel, id));
            device.ids[usize::from(channel)] = id;
            // This register stream alternates MR2 (ID) and MR4 (writable
            // latency). Power-on BAV returns 00c900c9, whereas the vendor PBP
            // profile expects 80c980c9 after configuring MR4.
            let write_dummy = initial_write_dummy(id).ok_or(Error::UnknownId(channel, id))?;
            // Vendor APS3208K OPI profile: MR0 latency/drive, MR4 write latency.
            transfer(0xc0, 0, write_dummy, Some(&[0x19]), 0)?;
            transfer(0xc0, 4, write_dummy, Some(&[0x80]), 0)?;
            let configured = transfer(0x40, 2, 3, None, 4)?;
            if configured != 0x80c9_80c9 {
                return Err(Error::Configuration(channel, configured));
            }
        }
        write_lut(0, sequence(0x80, 2, false, 2));
        write_lut(16, sequence(0, 6, true, 3));
        write(0x58, 1);
        wait(0x58, 1, 0)?;
        write(0x54, 1);
        write(0x00, read(0x00) | 4);
        mmio::fence();
        for channel in 0..channels() {
            select(channel)?;
            let mut mask = 0;
            for phase in 0..15 {
                set_phase(channel, phase);
                if device.pattern_test(64 * 1024, false).is_ok()
                    && device.pattern_test(64 * 1024, true).is_ok()
                {
                    mask |= 1 << phase;
                }
            }
            let phase = training_phase(mask).ok_or(Error::Training(channel, mask))?;
            set_phase(channel, phase);
            device.phases[usize::from(channel)] = phase;
            progress(Progress::Trained(channel, mask, phase));
        }
        select(0)?;
        if channels() == 2 {
            write(0x00, read(0x00) | (1 << 6));
        }
        mmio::fence();
        device.clear();
        Ok(device)
    }
}

fn channels() -> u8 {
    PART.psram_channels()
}
fn read(offset: usize) -> u32 {
    mmio::read(XSPI + offset)
}
fn write(offset: usize, value: u32) {
    mmio::write(XSPI + offset, value);
}

pub(crate) fn prepare_clock() -> Result<u32, Error> {
    let original = mmio::read(mmio::CMU + 0x20);
    if original & (1 << 16) != 0 {
        return Ok(original);
    }
    // PLL_FRA0 feeds QSPI0/1 and SDMC0/1 as well as XSPI. Do not change
    // another active peripheral's clock, including one still using bypass.
    for offset in [0x460, 0x464, 0x470, 0x474] {
        if mmio::read(mmio::CMU + offset) & (1 << 8) != 0 {
            return Err(Error::ClockInUse);
        }
    }
    // Integer PLL: 24 MHz * 32 / 2 = 384 MHz, 768 MHz VCO. Keep output
    // bypassed during stabilization. Parameters follow D12x CMU and the SDK.
    mmio::write(mmio::CMU + 0x60, 0);
    mmio::write(mmio::CMU + 0x80, 0);
    let config = 0x0808_1f10;
    mmio::write(mmio::CMU + 0x20, config);
    mmio::write(mmio::CMU + 0x20, config | (1 << 16) | (1 << 18));
    // The vendor HAL waits 200 us instead of polling LOCK. On the attached
    // BAV, ROM's working 384 MHz PLL reads bit 17 as zero too.
    timer::delay_us(200);
    mmio::write(mmio::CMU + 0x20, config | (1 << 16) | (1 << 18) | (1 << 20));
    Ok(mmio::read(mmio::CMU + 0x20))
}

fn wait(offset: u16, mask: u32, value: u32) -> Result<(), Error> {
    let start = timer::now();
    while read(usize::from(offset)) & mask != value {
        if timer::now().wrapping_sub(start) >= TIMEOUT_TICKS {
            return Err(Error::Timeout(offset));
        }
    }
    Ok(())
}
fn select(channel: u8) -> Result<(), Error> {
    wait(0x0c, 1, 0)?;
    write(0x08, (read(0x08) & !0x10) | (u32::from(channel) << 4));
    Ok(())
}
fn set_phase(channel: u8, phase: u8) {
    let offset = 0x14 + usize::from(channel) * 8;
    let base = 0x30 | (u32::from(phase) << 8); // ICP=0, 50..100 MHz
    write(offset, base);
    timer::delay_us(5);
    for enable in [1, 3, 7] {
        write(offset, base | enable);
        timer::delay_us(1);
    }
    timer::delay_us(5);
}
fn write_lut(index: usize, words: [u32; 4]) {
    write(0x54, 2);
    for (i, &word) in words.iter().enumerate() {
        write(0x100 + (index + i) * 4, word);
    }
}
fn transfer(
    command: u8,
    address: u32,
    dummy: u8,
    tx: Option<&[u8]>,
    rx_len: u8,
) -> Result<u32, Error> {
    wait(0x0c, 1, 0)?;
    write(0x28, (1 << 31) | (1 << 15));
    wait(0x28, (1 << 31) | (1 << 15), 0)?;
    write(0x24, 0x01ff_ff77); // W1C prior transfer status
    let count = tx.map_or(rx_len, |bytes| bytes.len() as u8);
    write_lut(0, sequence(command, dummy, tx.is_none(), count));
    // START executes this LUT directly for a CPU/AHB transfer. LUT_UP is
    // exclusively for the AXI mapped-memory read/write profiles; issuing it
    // here can parse the not-yet-initialized read profile at LUT16. Update
    // only after both mapped profiles have been installed during init.
    write(0x54, 1);
    write(0x34, address);
    if let Some(bytes) = tx {
        for &byte in bytes {
            // SAFETY: TX FIFO explicitly permits byte accesses, owned by driver.
            unsafe {
                core::ptr::write_volatile((XSPI + 0x200) as *mut u8, byte);
            }
        }
    }
    write(0x30, 0);
    // Wait for completion, not merely BUSY=0, which can race START acceptance.
    mmio::fence();
    let done = 1 << (12 + ((read(0x08) >> 4) & 1));
    let start = timer::now();
    loop {
        let status = read(0x24);
        if status & ERROR_MASK != 0 {
            return Err(Error::Transfer(status));
        }
        if status & done != 0 {
            break;
        }
        if timer::now().wrapping_sub(start) >= TIMEOUT_TICKS {
            return Err(Error::Timeout(0x24));
        }
    }
    wait(0x0c, 1, 0)?;
    if tx.is_some() {
        return Ok(0);
    }
    // The manual describes bytes while the SDK counts FIFO words. Require
    // nonempty only; all requested bytes have arrived when DONE is asserted.
    let start = timer::now();
    while read(0x2c) & 0xff == 0 {
        if timer::now().wrapping_sub(start) >= TIMEOUT_TICKS {
            return Err(Error::Timeout(0x2c));
        }
    }
    let mut value = 0;
    for i in 0..rx_len {
        // SAFETY: RX FIFO permits byte reads after at least one word is ready.
        let byte = unsafe { core::ptr::read_volatile((XSPI + 0x300) as *const u8) };
        value |= u32::from(byte) << (8 * i);
    }
    Ok(value)
}

/// Initialized, zeroed, uncached PSRAM and ownership of the live controller.
///
/// Borrowed views cannot outlive this owner. Dropping it does not reset clocks
/// or return the peripheral token. No allocator or DMA contract is implied.
pub struct Psram {
    _instance: Instance,
    input_hz: u32,
    ids: [u32; 2],
    phases: [u8; 2],
}
impl Psram {
    /// Installed capacity in bytes for the selected chip.
    pub fn capacity(&self) -> usize {
        PART.psram_bytes()
    }
    /// Nominal memory clock, half the XSPI module clock in OPI DDR mode.
    pub fn clock_hz(&self) -> u32 {
        self.input_hz / 2
    }
    /// Observed device IDs; unused channels contain zero.
    pub fn ids(&self) -> [u32; 2] {
        self.ids
    }
    /// Selected DLL phases; unused channels contain zero.
    pub fn phases(&self) -> [u8; 2] {
        self.phases
    }
    /// Lend the initialized memory as native words, suitable for RGB565 storage.
    ///
    /// Use `split_at_mut` to create disjoint framebuffers and work areas. This
    /// proves exclusive CPU access only; future DMA drivers must validate their
    /// own address/alignment and lifetime rules.
    pub fn words_mut(&mut self) -> &mut [u16] {
        // SAFETY: initialization validated and zeroed the entire installed RAM;
        // the consumed token excludes another owner, and this borrow is exclusive.
        unsafe { core::slice::from_raw_parts_mut(BASE as *mut u16, self.capacity() / 2) }
    }
    /// Borrow initialized PSRAM as bytes for non-graphics applications.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: same initialized, exclusively borrowed storage as words_mut.
        unsafe { core::slice::from_raw_parts_mut(BASE as *mut u8, self.capacity()) }
    }
    /// Consume the controller owner and obtain independently owned RAM storage.
    ///
    /// Split this region to reserve framebuffers while keeping the rest for the
    /// application. Regions have stable physical addresses when moved. Dropping
    /// a region never resets XSPI, reclaims memory, or makes a new owner available.
    /// No full-memory test or controller reconfiguration is available afterward.
    pub fn into_region(self) -> Region {
        Region {
            address: BASE,
            words: self.capacity() / 2,
        }
    }
    fn pattern_test(&mut self, bytes: usize, invert: bool) -> Result<(), Error> {
        for offset in (0..bytes).step_by(4) {
            let value = (BASE + offset) as u32 ^ if invert { 0xffff_ffff } else { 0 };
            mmio::write(BASE + offset, value);
        }
        mmio::fence();
        for offset in (0..bytes).step_by(4) {
            let expected = (BASE + offset) as u32 ^ if invert { 0xffff_ffff } else { 0 };
            let actual = mmio::read(BASE + offset);
            if actual != expected {
                return Err(Error::Memory(offset, expected, actual));
            }
        }
        Ok(())
    }
    /// Destructively test all memory, then zero it before returning CPU access.
    pub fn test_and_clear(&mut self, mut progress: impl FnMut(Progress)) -> Result<(), Error> {
        progress(Progress::Testing(self.capacity()));
        for pass in 0..2 {
            self.pattern_test(self.capacity(), pass != 0)?;
            progress(Progress::Pass(pass));
        }
        for (index, pattern) in [0x5555_5555, 0xaaaa_aaaa, 0, u32::MAX]
            .into_iter()
            .enumerate()
        {
            for offset in (0..self.capacity()).step_by(4) {
                mmio::write(BASE + offset, pattern);
            }
            mmio::fence();
            for offset in (0..self.capacity()).step_by(4) {
                let actual = mmio::read(BASE + offset);
                if actual != pattern {
                    return Err(Error::Memory(offset, pattern, actual));
                }
            }
            progress(Progress::Pass(index as u8 + 2));
        }
        self.clear();
        Ok(())
    }
    fn clear(&mut self) {
        for offset in (0..self.capacity()).step_by(4) {
            mmio::write(BASE + offset, 0);
        }
        mmio::fence();
    }
}

/// Exclusive ownership of initialized, uncached in-package PSRAM.
///
/// Constructed only by consuming [`Psram`], then divided by ownership transfer.
/// This is not an allocator: dropping a region permanently reserves its bytes
/// until hardware reset. A DMA driver can own a region without a borrowed-memory
/// lifetime becoming invalid when that driver or a transfer future is forgotten.
pub struct Region {
    address: usize,
    words: usize,
}

impl Region {
    /// Length of the region in bytes.
    pub fn len_bytes(&self) -> usize {
        self.words * 2
    }
    /// Split an owned region at a byte offset, preserving native-word alignment.
    /// An odd or out-of-bounds offset returns the original owner. For arbitrary
    /// byte boundaries, borrow `bytes_mut()` and use slice `split_at_mut`.
    pub fn split_at_bytes(self, at: usize) -> Result<(Self, Self), Self> {
        if !at.is_multiple_of(2) {
            return Err(self);
        }
        self.split_at_words(at / 2)
    }
    /// Borrow this initialized region as bytes. The owner remains reserved.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: initialization and disjoint ownership establish validity, and
        // this borrow excludes simultaneous word or device access through self.
        unsafe { core::slice::from_raw_parts_mut(self.address as *mut u8, self.len_bytes()) }
    }
    /// Number of native `u16` words in this region.
    pub fn len_words(&self) -> usize {
        self.words
    }

    /// Divide storage into disjoint owners at a native-word offset.
    /// Returns the original owner if the offset exceeds the region length.
    /// Empty regions are permitted but cannot supply a display framebuffer.
    pub fn split_at_words(self, at: usize) -> Result<(Self, Self), Self> {
        if at > self.words {
            return Err(self);
        }
        Ok((
            Self {
                address: self.address,
                words: at,
            },
            Self {
                address: self.address + at * 2,
                words: self.words - at,
            },
        ))
    }

    /// Lend CPU access to this region, excluding all other disjoint regions.
    pub fn words_mut(&mut self) -> &mut [u16] {
        // SAFETY: regions originate from initialized PSRAM, cannot be cloned,
        // and can only be split into disjoint subranges. All access is borrowed.
        unsafe { core::slice::from_raw_parts_mut(self.address as *mut u16, self.words) }
    }

    pub(crate) fn address(&self) -> usize {
        self.address
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}
impl core::error::Error for Error {}
