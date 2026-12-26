//! What a `#[program]` module offers its host beside variables: commands
//! and queues. The driver and the simulator both take them.
use crate::{SharedValue, sfr};
use core::marker::PhantomData;

/// The most that the arguments of a command can take, in bytes.
pub const MOST_ARGUMENTS: usize = 16;

/// The shared data registers, `SFR_DATA_REG0` to `SFR_DATA_REG31`.
pub trait Registers {
    /// Read data register `index`.
    fn read_register(&mut self, index: usize) -> u8;
    /// Write data register `index`.
    fn write_register(&mut self, index: usize, value: u8);
}

/// What a command returns.
pub trait Reply: Sized {
    /// Decode it from the byte in the mailbox and the registers from `index`.
    fn read(byte: u8, registers: &mut impl Registers, index: usize) -> Self;
}

impl Reply for () {
    fn read(_: u8, _: &mut impl Registers, _: usize) -> Self {}
}
impl Reply for u8 {
    fn read(byte: u8, _: &mut impl Registers, _: usize) -> Self {
        byte
    }
}
impl Reply for bool {
    fn read(byte: u8, _: &mut impl Registers, _: usize) -> Self {
        byte & 1 != 0
    }
}
impl Reply for u16 {
    fn read(_: u8, registers: &mut impl Registers, index: usize) -> Self {
        let bytes = [0, 1].map(|n| registers.read_register(index + n));
        u16::from_le_bytes(bytes)
    }
}

/// A call of a `#[command]` function, with its arguments. `Pioc::call` and
/// [`Sim::call`](crate::sim::Sim::call) run it.
#[derive(Debug)]
#[must_use = "`Pioc::call` runs it"]
pub struct Command<R> {
    number: u8,
    index: u8,
    length: u8,
    arguments: [u8; MOST_ARGUMENTS],
    _returns: PhantomData<fn() -> R>,
}

impl<R> Clone for Command<R> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<R> Copy for Command<R> {}

impl<R: Reply> Command<R> {
    /// Command `number`, whose arguments start at `SFR_DATA_REG{index}`.
    pub const fn new(number: u8, index: u8) -> Self {
        assert!(index as usize <= sfr::DATA_REGS);
        Self {
            number,
            index,
            length: 0,
            arguments: [0; MOST_ARGUMENTS],
            _returns: PhantomData,
        }
    }
    /// The same with one more argument.
    pub fn with<T: SharedValue>(mut self, argument: T) -> Self {
        let from = usize::from(self.length);
        argument.to_bytes(&mut self.arguments[from..from + T::BYTES]);
        self.length += T::BYTES as u8;
        self
    }
    /// The byte in the mailbox that calls it.
    pub const fn number(&self) -> u8 {
        self.number
    }
    /// Put the arguments where the program expects them. The program must
    /// have answered the last command.
    pub fn write_arguments(&self, registers: &mut impl Registers) {
        let bytes = &self.arguments[..usize::from(self.length)];
        for (n, byte) in bytes.iter().enumerate() {
            registers.write_register(usize::from(self.index) + n, *byte);
        }
    }
    /// What it returned, once the program answered with `byte`.
    pub fn read_reply(&self, byte: u8, registers: &mut impl Registers) -> R {
        R::read(byte, registers, usize::from(self.index + self.length))
    }
}

/// The registers before the bytes of a queue: how many went in and came out.
const COUNTS: usize = 2;

/// A `static NAME: Queue<N>` that the program empties with `pop`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToPioc<const N: usize> {
    index: u8,
}

impl<const N: usize> ToPioc<N> {
    /// The queue from `SFR_DATA_REG{index}`.
    pub const fn new(index: u8) -> Self {
        assert!(N.is_power_of_two() && index as usize + COUNTS + N <= sfr::DATA_REGS);
        Self { index }
    }
    /// How many bytes fit now.
    pub fn free(self, registers: &mut impl Registers) -> usize {
        let index = usize::from(self.index);
        let [put, taken] = [0, 1].map(|n| registers.read_register(index + n));
        N.saturating_sub(usize::from(put.wrapping_sub(taken)))
    }
    /// Add a byte, unless the queue is full.
    pub fn push(self, registers: &mut impl Registers, byte: u8) -> bool {
        if self.free(registers) == 0 {
            return false;
        }
        let index = usize::from(self.index);
        let put = registers.read_register(index);
        registers.write_register(index + COUNTS + usize::from(put) % N, byte);
        registers.write_register(index, put.wrapping_add(1));
        true
    }
}

/// A `static NAME: Queue<N>` that the program fills with `push`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToHost<const N: usize> {
    index: u8,
}

impl<const N: usize> ToHost<N> {
    /// The queue from `SFR_DATA_REG{index}`.
    pub const fn new(index: u8) -> Self {
        assert!(N.is_power_of_two() && index as usize + COUNTS + N <= sfr::DATA_REGS);
        Self { index }
    }
    /// How many bytes wait.
    pub fn len(self, registers: &mut impl Registers) -> usize {
        let index = usize::from(self.index);
        let [put, taken] = [0, 1].map(|n| registers.read_register(index + n));
        usize::from(put.wrapping_sub(taken))
    }
    /// Take the oldest byte.
    pub fn pop(self, registers: &mut impl Registers) -> Option<u8> {
        if self.len(registers) == 0 {
            return None;
        }
        let index = usize::from(self.index);
        let taken = registers.read_register(index + 1);
        let byte = registers.read_register(index + COUNTS + usize::from(taken) % N);
        registers.write_register(index + 1, taken.wrapping_add(1));
        Some(byte)
    }
}
