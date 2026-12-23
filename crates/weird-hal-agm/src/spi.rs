//! SPI0 and SPI1, the processor's SPI masters.
//!
//! Like the UARTs they have no pins of their own: a handle comes from a `spi0`
//! or `spi1` core in the project's fabric. The controllers run mode 3 (clock
//! idles high, data sampled on the rising edge), most significant bit first,
//! and frame each call with chip select.

use core::ptr::{read_volatile, write_volatile};

const APB_RESET: *mut u32 = 0x0300_0040 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;

/// `(GPIO port, bit)` of each master's data out, data in, clock and chip
/// select lanes.
const LANES: [[(usize, u32); 4]; 2] = [
    [(0, 0), (0, 1), (4, 5), (4, 6)],
    [(0, 4), (0, 5), (4, 7), (5, 0)],
];

const fn register(master: usize, offset: usize) -> *mut u32 {
    (0x4001_2000 + 0x1000 * master + offset) as *mut u32
}

const CTRL_START: u32 = 1;
const CTRL_DONE: u32 = 1 << 1;
const CTRL_ERROR: u32 = 1 << 2;
const CTRL_DMA: u32 = 1 << 8;
/// The low byte of a phase word goes on the wire first.
const CTRL_LOW_BYTE_FIRST: u32 = 1 << 10;
const PHASE_RECEIVE: u32 = 2 << 4;
const PHASES: usize = 8;
const SPINS: u32 = 4_000_000;

/// Most bytes one call can send.
pub const MAX_WRITE: usize = 4 * PHASES;
/// Most bytes one call can receive; the controller receives in its last phase.
pub const MAX_READ: usize = 4;
/// Most bytes one DMA call can move.
pub const MAX_DMA: usize = 0x1000 - 4;

/// Why a transfer did not complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// More bytes than one framed transfer holds.
    Length,
    /// The controller reported an error.
    Controller,
    /// The controller did not finish.
    Timeout,
}

/// SPI master `N`.
pub struct Spi<const N: usize> {
    divider: u32,
}

/// The processor's SPI0.
pub type Spi0 = Spi<0>;
/// The processor's SPI1.
pub type Spi1 = Spi<1>;

impl<const N: usize> Spi<N> {
    const CTRL: *mut u32 = register(N, 0);
    const PHASE_CTRL: *mut u32 = register(N, 0x10);
    const PHASE_DATA: *mut u32 = register(N, 0x30);

    /// # Safety
    /// The loaded fabric image must route this master to pads, and no other
    /// handle to it may exist.
    pub unsafe fn new() -> Self {
        let enable = 1 << (2 + N);
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | enable);
            for lane in LANES[N] {
                crate::uart::peripheral_lane(lane);
            }
            write_volatile(APB_RESET, read_volatile(APB_RESET) | enable);
            write_volatile(APB_RESET, read_volatile(APB_RESET) & !enable);
        }
        let mut spi = Self { divider: 0 };
        spi.set_divider(16);
        spi
    }

    /// Divide the system clock for SCK: a power of two from 2 to 256. Other
    /// values are rounded up to the next one. The default is 16.
    pub fn set_divider(&mut self, divider: u32) {
        let divider = divider.clamp(2, 256).next_power_of_two();
        self.divider = CTRL_LOW_BYTE_FIRST | (divider & 0xff) << 12;
        // SAFETY: the control register, owned through this handle.
        unsafe { write_volatile(Self::CTRL, self.divider) };
    }

    fn run(&mut self, phases: usize) -> Result<(), Error> {
        self.run_with(phases, 0)
    }

    fn run_with(&mut self, phases: usize, extra: u32) -> Result<(), Error> {
        // SAFETY: the control register, owned through this handle.
        unsafe {
            write_volatile(
                Self::CTRL,
                self.divider | ((phases as u32 - 1) << 4) | extra | CTRL_START,
            );
            for _ in 0..SPINS {
                let status = read_volatile(Self::CTRL);
                if status & CTRL_DONE != 0 {
                    return if status & CTRL_ERROR != 0 {
                        Err(Error::Controller)
                    } else {
                        Ok(())
                    };
                }
            }
        }
        Err(Error::Timeout)
    }

    /// Fill the transmit phases; returns how many were used.
    fn load(&mut self, bytes: &[u8]) -> usize {
        for (phase, chunk) in bytes.chunks(4).enumerate() {
            let word = chunk
                .iter()
                .rev()
                .fold(0u32, |word, byte| word << 8 | u32::from(*byte));
            // SAFETY: the phase registers, in bounds for at most 8 phases.
            unsafe {
                write_volatile(Self::PHASE_CTRL.add(phase), (chunk.len() as u32) << 8);
                write_volatile(Self::PHASE_DATA.add(phase), word);
            }
        }
        bytes.len().div_ceil(4)
    }

    /// Send up to [`MAX_WRITE`] bytes in one chip-select frame.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.is_empty() || bytes.len() > MAX_WRITE {
            return Err(Error::Length);
        }
        let phases = self.load(bytes);
        self.run(phases)
    }

    /// Send `bytes`, then receive into `buffer`, in one chip-select frame.
    /// At most [`MAX_WRITE`] - 4 bytes out and [`MAX_READ`] in.
    pub fn write_read(&mut self, bytes: &[u8], buffer: &mut [u8]) -> Result<(), Error> {
        if bytes.is_empty()
            || bytes.len() > MAX_WRITE - 4
            || buffer.is_empty()
            || buffer.len() > MAX_READ
        {
            return Err(Error::Length);
        }
        let phases = self.load(bytes);
        // SAFETY: the phase registers, in bounds.
        unsafe {
            write_volatile(
                Self::PHASE_CTRL.add(phases),
                PHASE_RECEIVE | (buffer.len() as u32) << 8,
            );
        }
        self.run(phases + 1)?;
        // SAFETY: as above.
        let word = unsafe { read_volatile(Self::PHASE_DATA.add(phases)) };
        for (index, byte) in buffer.iter_mut().enumerate() {
            *byte = (word >> (8 * index)) as u8;
        }
        Ok(())
    }

    /// Send the first `bytes` bytes of `words` (low byte of each word first)
    /// in one chip-select frame, fed by DMA channel `n`, and wait.
    pub fn write_dma(
        &mut self,
        dma: &mut crate::dma::Dma,
        n: usize,
        words: &[u32],
        bytes: usize,
    ) -> Result<(), Error> {
        if bytes == 0 || bytes > MAX_DMA || bytes.div_ceil(4) > words.len() {
            return Err(Error::Length);
        }
        // SAFETY: the phase registers, owned through this handle. The
        // controller sends the phase data it holds before asking for more,
        // so the first word is loaded here.
        unsafe {
            write_volatile(Self::PHASE_CTRL, (bytes as u32) << 8);
            write_volatile(Self::PHASE_DATA, words[0]);
        }
        dma.words(
            n,
            Self::PHASE_DATA as u32,
            words[1..].as_ptr() as *mut u32,
            6 + 2 * N as u32,
            true,
        )
        .map_err(|_| Error::Controller)?;
        let result = self.run_with(1, CTRL_DMA);
        dma.halt(n);
        result
    }

    /// Send `command` (1 to [`MAX_WRITE`] - 4 bytes), then receive `bytes`
    /// bytes into `words` (low byte of each word first) through DMA channel
    /// `n`, in one chip-select frame, and wait.
    pub fn read_dma(
        &mut self,
        dma: &mut crate::dma::Dma,
        n: usize,
        command: &[u8],
        words: &mut [u32],
        bytes: usize,
    ) -> Result<(), Error> {
        if command.is_empty()
            || command.len() > MAX_WRITE - 4
            || bytes == 0
            || bytes > MAX_DMA
            || bytes.div_ceil(4) > words.len()
        {
            return Err(Error::Length);
        }
        let phases = self.load(command);
        // SAFETY: the phase registers, in bounds.
        unsafe {
            write_volatile(
                Self::PHASE_CTRL.add(phases),
                PHASE_RECEIVE | (bytes as u32) << 8,
            );
        }
        // SAFETY: as above.
        let register = unsafe { Self::PHASE_DATA.add(phases) } as u32;
        dma.words(n, register, words.as_mut_ptr(), 7 + 2 * N as u32, false)
            .map_err(|_| Error::Controller)?;
        let result = self.run_with(phases + 1, CTRL_DMA);
        dma.halt(n);
        result
    }
}

/// How many data lines a phase of a [`Spi0::read_wide`] or
/// [`Spi0::write_wide`] uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    /// io0 out, io1 in.
    Single = 0,
    /// io0 and io1, two bits a clock.
    Dual = 1,
    /// io0 to io3, four bits a clock.
    Quad = 2,
}

impl Width {
    fn lines(self) -> u32 {
        1 << self as u32
    }
}

const PHASE_DUMMY: u32 = 1 << 4;

impl Spi<0> {
    /// SPI0 with all four data lines.
    ///
    /// # Safety
    /// As [`new`](Self::new), for a `qspi0` core.
    pub unsafe fn new_quad() -> Self {
        // SAFETY: the caller's; GPIO0 bits 2 and 3 are io2 and io3.
        unsafe {
            crate::uart::peripheral_lane((0, 2));
            crate::uart::peripheral_lane((0, 3));
            Self::new()
        }
    }

    fn phase(&mut self, index: usize, control: u32, word: u32) {
        // SAFETY: the phase registers, in bounds for at most 8 phases.
        unsafe {
            write_volatile(Self::PHASE_CTRL.add(index), control);
            write_volatile(Self::PHASE_DATA.add(index), word);
        }
    }

    /// Send `command` on io0, then `dummy` clocks, then receive up to
    /// [`MAX_READ`] bytes into `buffer` on `width` lines, in one chip-select
    /// frame. `dummy` must fill whole bytes at `width` (8 clocks single, 4
    /// dual, 2 quad).
    pub fn read_wide(
        &mut self,
        command: &[u8],
        dummy: u32,
        width: Width,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let clocks = 8 / width.lines();
        if command.is_empty()
            || command.len() > MAX_WRITE - 8
            || !dummy.is_multiple_of(clocks)
            || dummy / clocks > 4
            || buffer.is_empty()
            || buffer.len() > MAX_READ
        {
            return Err(Error::Length);
        }
        let mode = (width as u32) << 20;
        let mut phases = self.load(command);
        if dummy != 0 {
            self.phase(phases, PHASE_DUMMY | mode | (dummy / clocks) << 8, 0);
            phases += 1;
        }
        self.phase(phases, PHASE_RECEIVE | mode | (buffer.len() as u32) << 8, 0);
        self.run(phases + 1)?;
        // SAFETY: the phase registers, in bounds.
        let word = unsafe { read_volatile(Self::PHASE_DATA.add(phases)) };
        for (index, byte) in buffer.iter_mut().enumerate() {
            *byte = (word >> (8 * index)) as u8;
        }
        Ok(())
    }

    /// Send `command` on io0, then `data` on `width` lines, in one
    /// chip-select frame; at most [`MAX_WRITE`] bytes in all, each part
    /// starting a new group of four.
    pub fn write_wide(&mut self, command: &[u8], width: Width, data: &[u8]) -> Result<(), Error> {
        if command.is_empty()
            || data.is_empty()
            || 4 * (command.len().div_ceil(4) + data.len().div_ceil(4)) > MAX_WRITE
        {
            return Err(Error::Length);
        }
        let mode = (width as u32) << 20;
        let mut phases = self.load(command);
        for chunk in data.chunks(4) {
            let word = chunk
                .iter()
                .rev()
                .fold(0u32, |word, byte| word << 8 | u32::from(*byte));
            self.phase(phases, mode | (chunk.len() as u32) << 8, word);
            phases += 1;
        }
        self.run(phases)
    }
}
