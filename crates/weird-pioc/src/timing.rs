//! Finds how long a program can take between two events, on every path.
//!
//! The program runs with values that may be unknown, bit by bit. Where the way
//! on depends on something unknown, both ways count. What the host and the pins
//! say is always unknown, so the times hold whatever they do:
//!
//! - Inputs, the mailbox and the registers that the host changes are unknown.
//! - A write through a pointer stays in the data registers.
//! - A released pin is high, as with a pull-up. The chip then sets the output
//!   bit of IO0. The first use of a pin after reset is no event.
pub mod rules;

use crate::{
    PROGRAM_WORDS,
    isa::{BitMove, BitOp, ByteOp, Cond, ConstOp, Dest, Instruction},
    sfr::{self, codec, io, status, sys, timer},
    sim::STACK_DEPTH,
};
use alloc::{
    collections::{BTreeMap, BTreeSet, BinaryHeap},
    vec,
    vec::Vec,
};
use core::cmp::Reverse;

/// No longest time.
pub const FOREVER: u64 = u64::MAX;
/// Different times to keep apart. More become ranges.
const TIMES: usize = 64;
/// States where the way on is not clear.
const STATES: usize = 50_000;
/// Instructions to follow. Delays that count down are one step for each turn
/// of the loop around them.
const STEPS: u64 = 4_000_000;

/// Something that happens in a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The pin goes high.
    Rise(u8),
    /// The pin goes low.
    Fall(u8),
    /// The instruction at one of these addresses starts.
    At(Vec<u16>),
}

/// A program to look at.
#[derive(Clone, Copy, Debug)]
pub struct Code<'a> {
    /// Its words from address 0.
    pub words: &'a [u16],
    /// Data registers that the host may change at any time, one bit for each.
    pub host: u32,
    /// The fewest and most clocks that `WAITB`, `SLEEP` and a loop that asks
    /// for a pin or the host are said to take.
    pub waits: (u64, u64),
}

/// The fewest and most clocks between two events.
pub type Span = (u64, u64);

/// How long it takes from one event to the next other one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The instruction where the first event happens.
    pub from: u16,
    /// Each time that can pass, the shortest first. `(FOREVER, FOREVER)` is a
    /// path that never gets there.
    pub times: Vec<Span>,
}

/// Why the times of a program can't be known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// A jump to a calculated address, or a word that is no instruction.
    Lost(u16),
    /// The timer or the encoder drives the pin.
    Driven(u16),
    /// Too many paths or too long a run from here.
    Long(u16),
}

impl Trouble {
    /// Where it is.
    pub fn at(self) -> u16 {
        match self {
            Self::Lost(at) | Self::Driven(at) | Self::Long(at) => at,
        }
    }
}
impl core::fmt::Display for Trouble {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Lost(_) => "can't tell where the program goes from here",
            Self::Driven(_) => "the timer or the encoder drives the pin, not the program",
            Self::Long(_) => "too many paths start here to time each one",
        })
    }
}

/// One path between two events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    /// The addresses on the way.
    pub places: Vec<u16>,
    /// The wait or loop without a longest time.
    pub open: Option<u16>,
}

/// A byte with unknown bits, whose value is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Byte {
    value: u8,
    known: u8,
}

impl Byte {
    const UNKNOWN: Self = Self { value: 0, known: 0 };
    const fn new(value: u8) -> Self {
        Self { value, known: 0xff }
    }
    fn exact(self) -> Option<u8> {
        (self.known == 0xff).then_some(self.value)
    }
    fn bit(self, n: u8) -> Option<bool> {
        (self.known >> n & 1 != 0).then_some(self.value >> n & 1 != 0)
    }
    fn with(self, n: u8, bit: Option<bool>) -> Self {
        let mask = 1 << n;
        Self {
            value: self.value & !mask | u8::from(bit == Some(true)) << n,
            known: self.known & !mask | u8::from(bit.is_some()) << n,
        }
    }
    /// The bits of `mask` from `other`.
    fn mix(self, other: Self, mask: u8) -> Self {
        Self {
            value: self.value & !mask | other.value & mask,
            known: self.known & !mask | other.known & mask,
        }
    }
    fn join(self, other: Self) -> Self {
        let known = self.known & other.known & !(self.value ^ other.value);
        Self {
            value: self.value & known,
            known,
        }
    }
    fn and(self, other: Self) -> Self {
        let zero = self.known & !self.value | other.known & !other.value;
        Self {
            value: self.value & other.value,
            known: self.known & other.known | zero,
        }
    }
    fn or(self, other: Self) -> Self {
        Self {
            value: self.value | other.value,
            known: self.known & other.known | self.value | other.value,
        }
    }
    fn xor(self, other: Self) -> Self {
        let known = self.known & other.known;
        Self {
            value: (self.value ^ other.value) & known,
            known,
        }
    }
    fn zero(self) -> Option<bool> {
        if self.value != 0 {
            Some(false)
        } else {
            (self.known == 0xff).then_some(true)
        }
    }
    /// `self + other + carry`, and the carry out of it.
    fn add(self, other: Self, carry: bool) -> (Self, Option<bool>) {
        let mut carry = Some(carry);
        let mut sum = Self::UNKNOWN;
        for n in 0..8 {
            let bits = [self.bit(n), other.bit(n), carry];
            let ones = bits.iter().filter(|bit| **bit == Some(true)).count();
            let zeros = bits.iter().filter(|bit| **bit == Some(false)).count();
            sum = sum.with(n, (ones + zeros == 3).then_some(ones % 2 == 1));
            carry = match (ones, zeros) {
                (2.., _) => Some(true),
                (_, 2..) => Some(false),
                _ => None,
            };
        }
        (sum, carry)
    }
    fn not(self) -> Self {
        Self {
            value: !self.value & self.known,
            known: self.known,
        }
    }
    /// `self - other`, and whether it had to borrow.
    fn sub(self, other: Self) -> (Self, Option<bool>) {
        let (difference, carry) = self.add(other.not(), true);
        (difference, carry.map(|carry| !carry))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Address(u16),
    /// `A` and the flags.
    Values(Byte, Byte),
}
fn joined(a: Slot, b: Slot) -> Slot {
    match (a, b) {
        (Slot::Values(a, f), Slot::Values(b, g)) => Slot::Values(a.join(b), f.join(g)),
        (Slot::Address(a), Slot::Address(b)) if a == b => Slot::Address(a),
        // Where a return goes to is part of the place, so these never meet.
        _ => Slot::Values(Byte::UNKNOWN, Byte::UNKNOWN),
    }
}

/// Whether the program has used the pin since reset, beside its bits in `PORT_IO`.
const USED: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    pc: u16,
    stack: Vec<Slot>,
    a: Byte,
    regs: [Byte; 64],
}

/// What the program does next.
struct Step {
    state: State,
    clocks: Span,
}

/// Where a pin's level comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    High,
    Low,
    /// Not used since reset.
    Fresh,
}

impl State {
    fn start() -> Self {
        let mut regs = [Byte::UNKNOWN; 64];
        for at in [
            sfr::TIMER_CTRL,
            sfr::TMR0_INIT,
            sfr::BIT_CYCLE,
            sfr::PORT_DIR,
            sfr::PORT_IO,
            sfr::BIT_CONFIG,
            sfr::CTRL_RD,
        ] {
            regs[usize::from(at)] = Byte::new(0);
        }
        Self {
            pc: 1,
            stack: Vec::new(),
            a: Byte::new(0),
            regs,
        }
    }
    fn reg(&self, at: u8) -> Byte {
        self.regs[usize::from(at)]
    }
    fn key(&self) -> (u16, Vec<Option<u16>>) {
        let back = self.stack.iter().map(|slot| match slot {
            Slot::Address(at) => Some(*at),
            Slot::Values(..) => None,
        });
        (self.pc, back.collect())
    }
    /// Keep what both agree on. Returns whether that is less than before.
    fn join(&mut self, other: &Self) -> bool {
        let before = (self.a, self.regs, self.stack.clone());
        self.a = self.a.join(other.a);
        for (own, other) in self.regs.iter_mut().zip(&other.regs) {
            *own = own.join(*other);
        }
        for (own, other) in self.stack.iter_mut().zip(&other.stack) {
            *own = joined(*own, *other);
        }
        before != (self.a, self.regs, self.stack.clone())
    }
    fn flag(&self, n: u8) -> Option<bool> {
        self.reg(sfr::STATUS_REG).bit(n)
    }
    fn set_flag(&mut self, n: u8, bit: Option<bool>) {
        let s = &mut self.regs[usize::from(sfr::STATUS_REG)];
        *s = s.with(n, bit);
    }
    /// The level that a pin has, or the bit that has to be known first.
    fn level(&self, pin: u8) -> Result<Level, (u8, u8)> {
        let ask = |at: u8, n: u8| self.reg(at).bit(n).ok_or((at, n));
        if !ask(sfr::PORT_IO, USED + pin)? {
            return Ok(Level::Fresh);
        }
        if ask(sfr::PORT_DIR, pin)? && !ask(sfr::PORT_IO, pin)? {
            Ok(Level::Low)
        } else {
            Ok(Level::High)
        }
    }
    /// Whether the timer or the encoder may drive IO0.
    fn driven(&self) -> bool {
        let encoder = self.reg(sfr::BIT_CONFIG).bit(codec::TX_EN) != Some(false)
            && self.reg(sfr::BIT_CYCLE).and(Byte::new(0x7c)).zero() != Some(true);
        encoder || self.reg(sfr::TIMER_CTRL).bit(timer::TMR0_OUT_EN) != Some(false)
    }

    fn read(&self, at: u16, host: u32) -> Byte {
        let at = match at {
            0 | 1 => {
                let index = [sfr::INDIR_ADDR, sfr::INDIR_ADDR2][usize::from(at)];
                match self.reg(index).exact() {
                    Some(0 | 1) => return Byte::new(0),
                    Some(at) => u16::from(at),
                    None => return Byte::UNKNOWN,
                }
            }
            at => at,
        };
        let Ok(at @ 0..=0x3f) = u8::try_from(at) else {
            return Byte::new(0);
        };
        match at {
            sfr::PRG_COUNT => Byte::new((self.pc + 1) as u8),
            sfr::STATUS_REG => self
                .reg(at)
                .with(status::STACK_USED, Some(!self.stack.is_empty())),
            // The levels come from outside.
            sfr::PORT_IO => Byte::UNKNOWN.mix(self.reg(at), 1 << io::OUT0 | 1 << io::OUT1),
            sfr::BIT_CONFIG => Byte::UNKNOWN.mix(self.reg(at), 0xe0),
            sfr::SYS_CFG => Byte::UNKNOWN.mix(self.reg(at), 1 << sys::INT_REQ),
            sfr::TMR0_COUNT | sfr::CTRL_WR | sfr::DATA_EXCH | 0x0d..=0x1b => Byte::UNKNOWN,
            sfr::DATA_REG0.. if host >> (at - sfr::DATA_REG0) & 1 != 0 => Byte::UNKNOWN,
            _ => self.reg(at),
        }
    }
    /// Write a register. Returns whether that is a jump, to somewhere if known.
    fn write(&mut self, at: u16, value: Byte) -> Option<Option<u16>> {
        let at = match at {
            0 | 1 => {
                let index = [sfr::INDIR_ADDR, sfr::INDIR_ADDR2][usize::from(at)];
                match self.reg(index).exact() {
                    Some(0 | 1) => return None,
                    Some(at) => u16::from(at),
                    None => {
                        self.regs[usize::from(sfr::DATA_REG0)..].fill(Byte::UNKNOWN);
                        return None;
                    }
                }
            }
            at => at,
        };
        let Ok(at @ 0..=0x3f) = u8::try_from(at) else {
            return None;
        };
        let reg = &mut self.regs[usize::from(at)];
        match at {
            sfr::PRG_COUNT => {
                let page = (self.pc + 1) & 0x700;
                return Some(value.exact().map(|low| page | u16::from(low)));
            }
            sfr::STATUS_REG => *reg = reg.mix(value, 0x2f),
            sfr::PORT_IO => *reg = reg.mix(value, 1 << io::OUT0 | 1 << io::OUT1),
            sfr::PORT_DIR => {
                let was = reg.bit(0);
                *reg = value;
                // A pin that is an output once is in use from then on.
                let used = &mut self.regs[usize::from(sfr::PORT_IO)];
                for pin in 0..2 {
                    let before = used.bit(USED + pin);
                    let now = match (before, value.bit(pin)) {
                        (Some(true), _) | (_, Some(true)) => Some(true),
                        (Some(false), Some(false)) => Some(false),
                        _ => None,
                    };
                    *used = used.with(USED + pin, now);
                }
                let high = Some(true);
                if was != Some(false) && value.bit(0) != high && used.bit(io::OUT0) != high {
                    let released = was.is_some() && value.bit(0).is_some();
                    *used = used.with(io::OUT0, released.then_some(true));
                }
            }
            sfr::BIT_CONFIG => *reg = reg.mix(value, 0xe0),
            sfr::SYS_CFG => *reg = reg.mix(value, 1 << sys::INT_REQ),
            sfr::CTRL_WR | 0x0d..=0x1b => {}
            _ => *reg = value,
        }
        None
    }

    /// Execute the instruction at `pc`. Gives every way on.
    fn step(&self, code: &Code) -> Result<Vec<Step>, Trouble> {
        let pc = self.pc;
        let lost = Err(Trouble::Lost(pc));
        let Some(&word) = code.words.get(usize::from(pc)) else {
            return lost;
        };
        let mut s = self.clone();
        let mut next = (pc + 1) & 0x7ff;
        let mut clocks = 1;
        // Set by a jump to a register's value.
        let mut jump = None;
        // Skip the next instruction, if this is so.
        let mut skip = Some(false);
        // Go there, if this is so.
        let mut branch = (Some(false), 0);
        match Instruction::decode(word) {
            Instruction::Nop | Instruction::Clrwdt => {}
            Instruction::Clra => {
                s.a = Byte::new(0);
                s.set_flag(status::FLAG_Z, Some(true));
            }
            Instruction::Sleep | Instruction::Sleepx(_) | Instruction::Waitb(_) => {
                s.pc = next;
                return Ok(vec![Step {
                    state: s,
                    clocks: code.waits,
                }]);
            }
            Instruction::Rdcode => {
                let place = (self.a.exact(), self.reg(sfr::INDIR_ADDR).exact());
                let word = match place {
                    (Some(high), Some(low)) => {
                        let at = usize::from(high & 7) << 8 | usize::from(low);
                        code.words.get(at).copied()
                    }
                    _ => None,
                };
                let [low, high] =
                    word.map_or([Byte::UNKNOWN; 2], |w| w.to_le_bytes().map(Byte::new));
                s.a = low;
                s.regs[usize::from(sfr::INDIR_ADDR)] = high;
                clocks = 2;
            }
            Instruction::Rcode(_) | Instruction::Data(_) => return lost,
            Instruction::Bctc(_) => s.set_flag(status::FLAG_C, None),
            Instruction::Pushas => s
                .stack
                .push(Slot::Values(self.a, self.reg(sfr::STATUS_REG))),
            Instruction::Popas => {
                let Some(Slot::Values(a, flags)) = s.stack.pop() else {
                    return lost;
                };
                s.a = a;
                s.set_flag(status::FLAG_Z, flags.bit(status::FLAG_Z));
                s.set_flag(status::FLAG_C, flags.bit(status::FLAG_C));
            }
            Instruction::Pusha2 => {
                let own = self.reg(sfr::INDIR_ADDR2);
                s.stack.push(Slot::Values(own, Byte::UNKNOWN));
            }
            Instruction::Popa2 => {
                let Some(Slot::Values(own, _)) = s.stack.pop() else {
                    return lost;
                };
                s.regs[usize::from(sfr::INDIR_ADDR2)] = own;
            }
            i @ (Instruction::Ret | Instruction::Retie | Instruction::Retz) => {
                let Some(Slot::Address(back)) = s.stack.pop() else {
                    return lost;
                };
                if i == Instruction::Retz {
                    s.set_flag(status::FLAG_Z, Some(true));
                }
                next = back;
                clocks = 2;
            }
            Instruction::BitMove(kind, a, b) => match kind {
                BitMove::Bp1f | BitMove::Bp2f => {
                    let bit = if kind == BitMove::Bp1f {
                        self.reg(sfr::INDIR_ADDR).bit(b)
                    } else {
                        None
                    };
                    match a {
                        0 => s.set_flag(status::FLAG_C, bit),
                        1 => {
                            let reg = &mut s.regs[usize::from(sfr::BIT_CYCLE)];
                            *reg = reg.with(7, bit);
                        }
                        _ => {
                            let reg = &mut s.regs[usize::from(sfr::PORT_IO)];
                            *reg = reg.with(a - 2, bit);
                        }
                    }
                }
                BitMove::Bg1f | BitMove::Bg2f => {
                    let bit = if a == 0 {
                        self.flag(status::FLAG_C)
                    } else {
                        None
                    };
                    if kind == BitMove::Bg1f {
                        let reg = &mut s.regs[usize::from(sfr::INDIR_ADDR)];
                        *reg = reg.with(b, bit);
                    }
                }
            },
            Instruction::Clr(f) => {
                jump = s.write(f.into(), Byte::new(0));
                s.set_flag(status::FLAG_Z, Some(true));
            }
            Instruction::Mova(f) => {
                jump = s.write(f, self.a);
                s.bump(f);
            }
            Instruction::Mov(f, d) => {
                let v = self.read(f, code.host);
                s.set_flag(status::FLAG_Z, v.zero());
                match d {
                    Dest::A => s.a = v,
                    Dest::F => jump = s.write(f, v),
                }
                s.bump(f);
            }
            Instruction::Byte(op, f, d) => {
                let v = self.read(f.into(), code.host);
                let a = self.a;
                let c = self.flag(status::FLAG_C);
                let mut carry = c;
                let r = match op {
                    ByteOp::Inc | ByteOp::Incsz => v.add(Byte::new(0), true).0,
                    ByteOp::Dec | ByteOp::Decsz => v.sub(Byte::new(1)).0,
                    ByteOp::Swap => Byte {
                        value: v.value.rotate_left(4),
                        known: v.known.rotate_left(4),
                    },
                    ByteOp::And => a.and(v),
                    ByteOp::Ior => a.or(v),
                    ByteOp::Xor => a.xor(v),
                    ByteOp::Add => {
                        let (r, out) = a.add(v, false);
                        carry = out;
                        r
                    }
                    ByteOp::Sub => {
                        let (r, out) = v.sub(a);
                        carry = out;
                        r
                    }
                    ByteOp::Rcl => {
                        carry = v.bit(7);
                        let moved = Byte {
                            value: v.value << 1,
                            known: v.known << 1,
                        };
                        moved.with(0, c)
                    }
                    ByteOp::Rcr => {
                        carry = v.bit(0);
                        let moved = Byte {
                            value: v.value >> 1,
                            known: v.known >> 1,
                        };
                        moved.with(7, c)
                    }
                };
                s.set_flag(status::FLAG_C, carry);
                match op {
                    ByteOp::Incsz | ByteOp::Decsz => skip = r.zero(),
                    ByteOp::Swap | ByteOp::Rcl | ByteOp::Rcr => {}
                    _ => s.set_flag(status::FLAG_Z, r.zero()),
                }
                match d {
                    Dest::A => s.a = r,
                    Dest::F => jump = s.write(f.into(), r),
                }
            }
            Instruction::Const(op, k) => {
                let a = self.a;
                let k_ = Byte::new(k);
                match op {
                    ConstOp::Retl | ConstOp::Retln => {
                        let Some(Slot::Address(back)) = s.stack.pop() else {
                            return lost;
                        };
                        s.a = k_;
                        if op == ConstOp::Retln {
                            s.set_flag(status::FLAG_Z, Some(false));
                        }
                        next = back;
                        clocks = 2;
                    }
                    ConstOp::Movip => s.regs[usize::from(sfr::INDIR_ADDR)] = k_,
                    ConstOp::Movia => s.regs[usize::from(sfr::INDIR_ADDR2)] = k_,
                    ConstOp::Mova1f => jump = s.write(sfr::PORT_DIR.into(), k_),
                    ConstOp::Mova2f => jump = s.write(sfr::PORT_IO.into(), k_),
                    ConstOp::Mova1p => jump = s.write(sfr::INDIR_PORT.into(), k_),
                    ConstOp::Mova2p => jump = s.write(sfr::INDIR_PORT2.into(), k_),
                    ConstOp::Movl => s.a = k_,
                    ConstOp::Andl | ConstOp::Iorl | ConstOp::Xorl => {
                        s.a = match op {
                            ConstOp::Andl => a.and(k_),
                            ConstOp::Iorl => a.or(k_),
                            _ => a.xor(k_),
                        };
                        s.set_flag(status::FLAG_Z, s.a.zero());
                    }
                    ConstOp::Addl | ConstOp::Cmpln | ConstOp::Subl | ConstOp::Cmpl => {
                        let (r, carry) = if matches!(op, ConstOp::Addl | ConstOp::Cmpln) {
                            a.add(k_, false)
                        } else {
                            k_.sub(a)
                        };
                        s.set_flag(status::FLAG_C, carry);
                        s.set_flag(status::FLAG_Z, r.zero());
                        if matches!(op, ConstOp::Addl | ConstOp::Subl) {
                            s.a = r;
                        }
                    }
                }
            }
            Instruction::Jump(cond, k) => {
                let (flag, on) = match cond {
                    Cond::Nz => (status::FLAG_Z, false),
                    Cond::Z => (status::FLAG_Z, true),
                    Cond::Nc => (status::FLAG_C, false),
                    Cond::C => (status::FLAG_C, true),
                };
                let to = pc & 0x400 | k;
                let Some(is) = self.flag(flag) else {
                    let way = |is: bool| {
                        let mut state = s.clone();
                        state.set_flag(flag, Some(is));
                        state.pc = if is == on { to } else { next };
                        let clocks = if is == on { (2, 2) } else { (1, 1) };
                        Step { state, clocks }
                    };
                    return Ok(vec![way(!on), way(on)]);
                };
                branch = (Some(is == on), to);
            }
            Instruction::Bit(op, f, b) => {
                let v = self.read(f.into(), code.host);
                match op {
                    BitOp::Bc | BitOp::Bs => {
                        jump = s.write(f.into(), v.with(b, Some(op == BitOp::Bs)));
                    }
                    BitOp::Btsc | BitOp::Btss => {
                        let on = op == BitOp::Btss;
                        skip = v.bit(b).map(|is| is == on);
                        // The way tells what the bit is, unless it can change.
                        if skip.is_none() && self.keeps(f, code.host) {
                            let way = |is: bool| {
                                let mut state = s.clone();
                                let reg = &mut state.regs[usize::from(f)];
                                *reg = reg.with(b, Some(is));
                                state.pc = if is == on { (next + 1) & 0x7ff } else { next };
                                let clocks = if is == on { (2, 2) } else { (1, 1) };
                                Step { state, clocks }
                            };
                            return Ok(vec![way(!on), way(on)]);
                        }
                    }
                }
            }
            Instruction::Jmp(k) => {
                next = k & 0x7ff;
                clocks = 2;
            }
            Instruction::Call(k) => {
                s.stack.push(Slot::Address(next));
                next = k & 0x7ff;
                clocks = 2;
            }
            Instruction::Cmpz(k7, k) => {
                let same = self.a.xor(Byte::new(k7)).zero();
                branch = (same, pc & 0x700 | u16::from(k));
            }
        }
        if s.stack.len() > STACK_DEPTH {
            return lost;
        }
        if let Some(to) = jump {
            let Some(to) = to else { return lost };
            next = to;
            clocks = 2;
        }
        let plain = Step {
            state: State { pc: next, ..s },
            clocks: (clocks, clocks),
        };
        let (on, to) = match (skip, branch) {
            (Some(false), way) => way,
            (skip, _) => (skip, (next + 1) & 0x7ff),
        };
        let away = |plain: &Step| Step {
            state: State {
                pc: to,
                ..plain.state.clone()
            },
            clocks: (2, 2),
        };
        Ok(match on {
            Some(false) => vec![plain],
            Some(true) => vec![away(&plain)],
            None => {
                let away = away(&plain);
                vec![plain, away]
            }
        })
    }
    /// `MOVA` and `MOV` through the second pointer move it on.
    fn bump(&mut self, f: u16) {
        if f == u16::from(sfr::INDIR_PORT2) {
            let reg = &mut self.regs[usize::from(sfr::INDIR_ADDR2)];
            *reg = reg.add(Byte::new(0), true).0;
        }
    }
    /// The register and the turns left of a loop that only counts them down.
    /// Short loops are not worth it.
    fn counts(&self, code: &Code) -> Option<(usize, u64)> {
        let at = usize::from(self.pc);
        let Instruction::Byte(ByteOp::Decsz, reg @ sfr::DATA_REG0..=0x3f, Dest::F) =
            Instruction::decode(*code.words.get(at)?)
        else {
            return None;
        };
        let back = Instruction::decode(*code.words.get(at + 1)?);
        if back != Instruction::Jmp(self.pc) || !self.keeps(reg, code.host) {
            return None;
        }
        let turns = match self.reg(reg).exact()? {
            0 => 256,
            turns => turns.into(),
        };
        (turns > 16).then_some((reg.into(), turns))
    }
    /// Whether the way on here depends on a pin, the host or the timer.
    fn asks(&self, code: &Code) -> bool {
        let word = code.words.get(usize::from(self.pc));
        let Some(Instruction::Bit(BitOp::Btsc | BitOp::Btss, at, _)) =
            word.map(|word| Instruction::decode(*word))
        else {
            return false;
        };
        matches!(
            at,
            sfr::PORT_IO | sfr::SYS_CFG | sfr::BIT_CONFIG | sfr::CTRL_WR | sfr::TMR0_COUNT
        )
    }
    /// Whether a register keeps what the program knows about it.
    fn keeps(&self, at: u8, host: u32) -> bool {
        match at {
            sfr::DATA_REG0..=0x3f => host >> (at - sfr::DATA_REG0) & 1 == 0,
            sfr::INDIR_ADDR | sfr::INDIR_ADDR2 | sfr::PORT_DIR | sfr::STATUS_REG => true,
            _ => false,
        }
    }
}

/// Where the program can be, and what it knows there.
pub struct Flow<'a> {
    code: Code<'a>,
    places: BTreeMap<(u16, Vec<Option<u16>>), State>,
    trouble: Option<Trouble>,
}

/// What a state means for a path.
enum Here {
    On,
    End,
    /// It can end here or go on.
    Both,
    /// The path does not count.
    Void,
}
impl Here {
    fn end(is: bool) -> Self {
        if is { Self::End } else { Self::On }
    }
}
type Until<'f> = &'f dyn Fn(&State) -> Result<Here, Trouble>;

impl<'a> Flow<'a> {
    /// Find every place that `code` can reach.
    pub fn new(code: Code<'a>) -> Self {
        let mut flow = Self {
            code,
            places: BTreeMap::new(),
            trouble: None,
        };
        if code.words.len() > PROGRAM_WORDS {
            flow.trouble = Some(Trouble::Lost(0));
            return flow;
        }
        let first = State::start();
        let mut left = BTreeSet::from([first.key()]);
        flow.places.insert(first.key(), first);
        while let Some(key) = left.pop_first() {
            let steps = match flow.places[&key].step(&code) {
                Ok(steps) => steps,
                Err(trouble) => {
                    flow.trouble.get_or_insert(trouble);
                    continue;
                }
            };
            for Step { state, .. } in steps {
                let key = state.key();
                if let Some(known) = flow.places.get_mut(&key) {
                    if known.join(&state) {
                        left.insert(key);
                    }
                } else {
                    left.insert(key.clone());
                    flow.places.insert(key, state);
                }
            }
        }
        flow
    }

    /// Something that hides part of the program.
    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble
    }

    /// The addresses that the program can reach.
    pub fn reached(&self) -> BTreeSet<u16> {
        self.places.keys().map(|(pc, _)| *pc).collect()
    }

    /// Split a state until it tells whether the instruction there is `event`.
    /// Gives each state with what comes after it.
    fn events(&self, state: &State, event: &Event) -> Result<Vec<(State, bool)>, Trouble> {
        let (pin, up) = match event {
            Event::At(places) => {
                return Ok(vec![(state.clone(), places.contains(&state.pc))]);
            }
            Event::Rise(pin) => (*pin, true),
            Event::Fall(pin) => (*pin, false),
        };
        if !self.writes_pins(state) {
            return Ok(vec![(state.clone(), false)]);
        }
        let mut done = Vec::new();
        let mut left = vec![state.clone()];
        while let Some(state) = left.pop() {
            let split = |(at, n): (u8, u8)| {
                [false, true].map(|bit| {
                    let mut state = state.clone();
                    let reg = &mut state.regs[usize::from(at)];
                    *reg = reg.with(n, Some(bit));
                    state
                })
            };
            let before = match state.level(pin) {
                Ok(level) => level,
                Err(bit) => {
                    left.extend(split(bit));
                    continue;
                }
            };
            for Step { state: after, .. } in state.step(&self.code)? {
                if pin == 0 && after.driven() {
                    return Err(Trouble::Driven(state.pc));
                }
                // What it writes can be unknown too.
                let after = match after.level(pin) {
                    Ok(level) => vec![level],
                    Err(_) => vec![Level::High, Level::Low],
                };
                let happens = |after: &Level| match before {
                    Level::High => !up && *after == Level::Low,
                    Level::Low => up && *after == Level::High,
                    Level::Fresh => false,
                };
                let hits = after.iter().filter(|after| happens(after)).count();
                if hits > 0 {
                    done.push((state.clone(), true));
                }
                if hits < after.len() {
                    done.push((state.clone(), false));
                }
            }
        }
        done.dedup();
        Ok(done)
    }
    fn writes_pins(&self, state: &State) -> bool {
        let word = self.code.words.get(usize::from(state.pc));
        let to = match word.map(|word| Instruction::decode(*word)) {
            Some(Instruction::Const(ConstOp::Mova1f | ConstOp::Mova2f, _)) => return true,
            Some(Instruction::BitMove(BitMove::Bp1f | BitMove::Bp2f, 1.., _)) => return true,
            Some(Instruction::Const(ConstOp::Mova1p | ConstOp::Mova2p, _)) => 0,
            Some(Instruction::Clr(f) | Instruction::Byte(_, f, Dest::F)) => f.into(),
            Some(Instruction::Bit(BitOp::Bc | BitOp::Bs, f, _)) => f.into(),
            Some(Instruction::Mova(f) | Instruction::Mov(f, Dest::F)) => f,
            _ => return false,
        };
        let pins = [
            sfr::PORT_DIR,
            sfr::PORT_IO,
            sfr::TIMER_CTRL,
            sfr::BIT_CYCLE,
            sfr::BIT_CONFIG,
        ];
        to <= 1 || pins.iter().any(|at| to == u16::from(*at))
    }

    /// How long the program takes from each `from` to the next `to`. Paths
    /// that come to another `from` first don't count.
    pub fn between(&self, from: &Event, to: &Event) -> Result<Vec<Found>, Trouble> {
        self.each(from, to, |_| ())
    }

    /// A path from `from` at an address that takes this time.
    pub fn path(&self, from: &Event, to: &Event, at: u16, time: u64) -> Option<Path> {
        let mut best = None;
        let _ = self.each(from, to, |graph| {
            let own = graph.times[0].iter().any(|t| (t.0..=t.1).contains(&time));
            if own && best.is_none() && graph.nodes[0].pc == at {
                best = Some(graph.path(time));
            }
        });
        best
    }

    fn each(
        &self,
        from: &Event,
        to: &Event,
        mut look: impl FnMut(&Graph),
    ) -> Result<Vec<Found>, Trouble> {
        if let Some(trouble) = self.trouble {
            return Err(trouble);
        }
        let mut found: BTreeMap<u16, Vec<Span>> = BTreeMap::new();
        for state in self.places.values() {
            for (state, hit) in self.events(state, from)? {
                if !hit {
                    continue;
                }
                let at = state.pc;
                // The other event can happen right at the place.
                if matches!(from, Event::At(_)) && from != to {
                    let ends = self.events(&state, to)?;
                    if ends.iter().any(|(_, hit)| *hit) {
                        found.entry(at).or_default().push((0, 0));
                    }
                    if ends.iter().all(|(_, hit)| *hit) {
                        continue;
                    }
                }
                let graph = Graph::new(self, state, from, &|state| {
                    let ends = self.events(state, to)?;
                    let hits = ends.iter().filter(|(_, hit)| *hit).count();
                    if hits > 0 {
                        return Ok(if hits == ends.len() {
                            Here::End
                        } else {
                            Here::Both
                        });
                    }
                    let again = self.events(state, from)?.iter().all(|(_, hit)| *hit);
                    Ok(if again { Here::Void } else { Here::On })
                })?;
                look(&graph);
                let times = found.entry(at).or_default();
                times.extend(&graph.times[0]);
                tidy(times);
            }
        }
        let found = found.into_iter();
        Ok(found.map(|(from, times)| Found { from, times }).collect())
    }

    /// How long the program stays at the addresses in `inside`, each time that
    /// it gets there. What they call belongs to them.
    pub fn stay(&self, inside: &dyn Fn(u16) -> bool) -> Result<Vec<Span>, Trouble> {
        let mut entries: Vec<State> = Vec::new();
        let start = State::start();
        if inside(start.pc) {
            entries.push(start);
        }
        for state in self.places.values().filter(|state| !inside(state.pc)) {
            // Coming back from their own call is not a new entry.
            let returns = matches!(
                self.code
                    .words
                    .get(usize::from(state.pc))
                    .map(|word| Instruction::decode(*word)),
                Some(
                    Instruction::Ret
                        | Instruction::Retie
                        | Instruction::Retz
                        | Instruction::Const(ConstOp::Retl | ConstOp::Retln, _)
                )
            );
            let Ok(steps) = state.step(&self.code) else {
                continue;
            };
            let next = steps.into_iter().map(|step| step.state.key());
            for key in next.filter(|(pc, _)| inside(*pc) && !(returns && inside(pc - 1))) {
                let entry = &self.places[&key];
                if !entries.contains(entry) {
                    entries.push(entry.clone());
                }
            }
        }
        let mut times = Vec::new();
        for entry in entries {
            let depth = entry.stack.len();
            let graph = Graph::new(self, entry, &Event::At(Vec::new()), &|state| {
                let out = state.stack.len() == depth && !inside(state.pc);
                Ok(Here::end(out || state.stack.len() < depth))
            })?;
            times.extend(&graph.times[0]);
        }
        tidy(&mut times);
        Ok(times)
    }

    /// How long each line takes, each time that the program gets to it.
    /// `lines` has the line of each address.
    pub fn lines<L: Copy + Ord>(&self, lines: &[Option<L>]) -> BTreeMap<L, Vec<Span>> {
        let own: BTreeSet<L> = lines.iter().flatten().copied().collect();
        let times = own.into_iter().filter_map(|line| {
            let inside = |at: u16| lines.get(usize::from(at)) == Some(&Some(line));
            let times = self.stay(&inside).ok()?;
            (!times.is_empty()).then_some((line, times))
        });
        times.collect()
    }

    /// The jumps back in the program, as the first and the last address of
    /// each loop.
    pub fn loops(&self) -> Vec<(u16, u16)> {
        let jumps = self.reached().into_iter().filter_map(|at| {
            let word = *self.code.words.get(usize::from(at))?;
            let top = match Instruction::decode(word) {
                Instruction::Jmp(to) => to,
                Instruction::Jump(_, to) => at & 0x400 | to,
                _ => return None,
            };
            (top <= at).then_some((top, at))
        });
        jumps.collect()
    }

    /// How long one turn of a loop takes that starts at `top` and has the
    /// addresses in `inside`. What leaves the loop does not count.
    pub fn turn(&self, top: u16, inside: &dyn Fn(u16) -> bool) -> Result<Vec<Span>, Trouble> {
        let mut times = Vec::new();
        for state in self.places.values().filter(|state| state.pc == top) {
            let depth = state.stack.len();
            let graph = Graph::new(self, state.clone(), &Event::At(Vec::new()), &|state| {
                let again = state.stack.len() == depth && state.pc == top;
                let out = state.stack.len() == depth && !inside(state.pc);
                Ok(if out || state.stack.len() < depth {
                    Here::Void
                } else {
                    Here::end(again)
                })
            })?;
            times.extend(&graph.times[0]);
        }
        tidy(&mut times);
        Ok(times)
    }
}

/// Merge what is the same, and the closest ones if there are too many.
fn tidy(times: &mut Vec<Span>) {
    times.sort_unstable();
    let mut out: Vec<Span> = Vec::with_capacity(times.len());
    for &(min, max) in times.iter() {
        match out.last_mut() {
            Some(last) if min <= last.1 && last.0 != FOREVER => last.1 = last.1.max(max),
            Some(last) if *last == (min, max) => {}
            _ => out.push((min, max)),
        }
    }
    while out.len() > TIMES {
        let closest = (1..out.len())
            .min_by_key(|&n| out[n].0 - out[n - 1].1)
            .unwrap();
        out[closest - 1].1 = out[closest].1;
        out.remove(closest);
    }
    *times = out;
}

fn later((a, b): Span, (c, d): Span) -> Span {
    (a.saturating_add(c), b.saturating_add(d))
}

/// A way on from a node.
#[derive(Clone)]
struct Edge {
    /// The next node, or the end.
    to: Option<usize>,
    clocks: Span,
    /// A wait on the way without a longest time.
    wait: Option<u16>,
    /// The first addresses on the way.
    places: Vec<u16>,
}

/// Every path from a state, joined where they meet. A node is a state where
/// the way on is not clear.
struct Graph {
    nodes: Vec<State>,
    edges: Vec<Vec<Edge>>,
    times: Vec<Vec<Span>>,
    /// Nodes in a loop without a known end.
    open: Vec<bool>,
    /// Nodes with paths that don't count.
    void: Vec<bool>,
    /// The most clocks to wait for something outside.
    limit: u64,
}

impl Graph {
    fn new(flow: &Flow, start: State, from: &Event, until: Until) -> Result<Self, Trouble> {
        let mut graph = Self {
            nodes: vec![start.clone()],
            edges: Vec::new(),
            times: Vec::new(),
            open: Vec::new(),
            void: Vec::new(),
            limit: flow.code.waits.1,
        };
        let mut index = BTreeMap::new();
        let mut budget = STEPS;
        while graph.edges.len() < graph.nodes.len() {
            let node = graph.edges.len();
            let state = graph.nodes[node].clone();
            let mut steps = state.step(&flow.code)?;
            if node == 0 {
                settle(from, &mut steps);
            }
            let mut edges = Vec::with_capacity(steps.len());
            graph.void.push(false);
            'steps: for step in steps {
                let mut edge = Edge {
                    to: None,
                    clocks: step.clocks,
                    wait: (step.clocks.1 == FOREVER).then_some(state.pc),
                    places: vec![state.pc],
                };
                let mut now = step.state;
                // Brent's way to notice that the program goes round for ever.
                let (mut seen, mut power, mut turns) = (now.clone(), 1u64, 0u64);
                loop {
                    match until(&now)? {
                        Here::End => {
                            edge.places.push(now.pc);
                            break;
                        }
                        Here::On => {}
                        Here::Both => {
                            let mut end = edge.clone();
                            end.places.push(now.pc);
                            edges.push(end);
                        }
                        Here::Void => {
                            graph.void[node] = true;
                            continue 'steps;
                        }
                    }
                    budget = budget
                        .checked_sub(1)
                        .ok_or(Trouble::Long(graph.nodes[0].pc))?;
                    if let Some((reg, turns)) = now.counts(&flow.code) {
                        let mut jump = State {
                            pc: now.pc + 1,
                            ..now.clone()
                        };
                        jump.regs[reg] = Byte::new(1);
                        if matches!(until(&jump)?, Here::On) {
                            edge.clocks = later(edge.clocks, (3 * (turns - 1), 3 * (turns - 1)));
                            edge.places.extend([now.pc, now.pc + 1]);
                            now.regs[reg] = Byte::new(1);
                        }
                    }
                    let mut steps = now.step(&flow.code)?;
                    if steps.len() > 1 {
                        let next = graph.nodes.len();
                        let to = *index.entry(now.clone()).or_insert(next);
                        if to == next {
                            if next == STATES {
                                return Err(Trouble::Long(graph.nodes[0].pc));
                            }
                            graph.nodes.push(now);
                        }
                        edge.to = Some(to);
                        break;
                    }
                    if edge.places.len() < 256 && edge.places.last() != Some(&now.pc) {
                        edge.places.push(now.pc);
                    }
                    let Some(step) = steps.pop() else { break };
                    if step.clocks.1 == FOREVER {
                        edge.wait.get_or_insert(now.pc);
                    }
                    edge.clocks = later(edge.clocks, step.clocks);
                    now = step.state;
                    if now == seen {
                        edge.clocks = (FOREVER, FOREVER);
                        edge.wait.get_or_insert(now.pc);
                        break;
                    }
                    turns += 1;
                    if turns == power {
                        (seen, power, turns) = (now.clone(), power * 2, 0);
                    }
                }
                edges.push(edge);
            }
            graph.edges.push(edges);
        }
        graph.solve(&|state| state.asks(&flow.code));
        Ok(graph)
    }

    /// Find the times of every node. `asks` is whether a state waits for
    /// something outside.
    fn solve(&mut self, asks: &dyn Fn(&State) -> bool) {
        let count = self.nodes.len();
        self.times = vec![Vec::new(); count];
        self.open = vec![false; count];
        for group in self.groups() {
            let own = |node: usize| group.binary_search(&node).is_ok();
            let first = group[0];
            let loops = group.len() > 1 || self.edges[first].iter().any(|e| e.to == Some(first));
            if !loops {
                let mut times = Vec::new();
                for edge in &self.edges[first] {
                    match edge.to {
                        None => times.push(edge.clocks),
                        Some(to) => {
                            times.extend(self.times[to].iter().map(|t| later(edge.clocks, *t)));
                        }
                    }
                }
                tidy(&mut times);
                self.times[first] = times;
                continue;
            }
            // Any number of turns, so only the shortest way out is certain.
            let mut heap = BinaryHeap::new();
            let mut back: BTreeMap<usize, Vec<(usize, u64)>> = BTreeMap::new();
            for &node in &group {
                self.open[node] = true;
                for edge in &self.edges[node] {
                    let least = match edge.to {
                        None => Some(edge.clocks.0),
                        Some(to) if own(to) => {
                            back.entry(to).or_default().push((node, edge.clocks.0));
                            None
                        }
                        Some(to) => {
                            let least = self.times[to].first();
                            least.map(|least| least.0.saturating_add(edge.clocks.0))
                        }
                    };
                    heap.extend(least.map(|least| Reverse((least, node))));
                }
            }
            while let Some(Reverse((least, node))) = heap.pop() {
                if self.times[node].is_empty() {
                    self.times[node].push((least, FOREVER));
                    for (before, clocks) in back.get(&node).into_iter().flatten() {
                        heap.push(Reverse((least.saturating_add(*clocks), *before)));
                    }
                }
            }
            let gone = |edge: &Edge| {
                edge.to
                    .is_some_and(|to| !own(to) && self.times[to].is_empty())
            };
            let void = group
                .iter()
                .any(|node| self.void[*node] || self.edges[*node].iter().any(gone));
            if !void {
                for &node in &group {
                    if self.times[node].is_empty() {
                        self.times[node].push((FOREVER, FOREVER));
                    }
                }
            }
            if self.limit == FOREVER || !group.iter().all(|node| asks(&self.nodes[*node])) {
                continue;
            }
            // What it waits for comes in time. It may just have missed that.
            let (mut turn, mut out) = (0u64, 0);
            for edge in group.iter().flat_map(|node| &self.edges[*node]) {
                match edge.to {
                    Some(to) if own(to) => turn = turn.saturating_add(edge.clocks.1),
                    Some(to) => {
                        let most = self.times[to].last().map_or(0, |t| t.1);
                        out = out.max(most.saturating_add(edge.clocks.1));
                    }
                    None => out = out.max(edge.clocks.1),
                }
            }
            for &node in &group {
                if let Some(time) = self.times[node].first_mut() {
                    time.1 = self.limit.saturating_add(turn).saturating_add(out);
                }
                self.open[node] = false;
            }
        }
    }

    /// Nodes that lead to each other, the last ones first. Each is sorted.
    fn groups(&self) -> Vec<Vec<usize>> {
        // Tarjan's algorithm, with its own stack.
        const NEW: usize = usize::MAX;
        let count = self.nodes.len();
        let mut number = vec![NEW; count];
        let mut low = vec![0; count];
        let mut on = vec![false; count];
        let (mut path, mut calls, mut groups) = (Vec::new(), vec![(0, 0)], Vec::new());
        let mut next = 0;
        while let Some((node, edge)) = calls.pop() {
            if edge == 0 {
                number[node] = next;
                low[node] = next;
                next += 1;
                path.push(node);
                on[node] = true;
            }
            if let Some(e) = self.edges[node].get(edge) {
                calls.push((node, edge + 1));
                if let Some(to) = e.to {
                    if number[to] == NEW {
                        calls.push((to, 0));
                    } else if on[to] {
                        low[node] = low[node].min(number[to]);
                    }
                }
                continue;
            }
            if let Some((before, _)) = calls.last() {
                low[*before] = low[*before].min(low[node]);
            }
            if low[node] == number[node] {
                let start = path.iter().rposition(|other| *other == node).unwrap();
                let mut group = path.split_off(start);
                group.iter().for_each(|node| on[*node] = false);
                group.sort_unstable();
                groups.push(group);
            }
        }
        groups
    }

    /// A path that takes a time, which has to be one of the first node's.
    fn path(&self, time: u64) -> Path {
        let mut path = Path {
            places: Vec::new(),
            open: None,
        };
        let mut left = time;
        let mut node = Some(0);
        while let Some(at) = node.take() {
            if left == FOREVER && self.open[at] {
                path.open = Some(self.nodes[at].pc);
                path.places.push(self.nodes[at].pc);
                break;
            }
            // How far each way is from the time, and what is left after it.
            let ways = self.edges[at].iter().flat_map(|edge| {
                let rest: &[Span] = match edge.to {
                    Some(to) => &self.times[to],
                    None => &[(0, 0)],
                };
                rest.iter().map(move |rest| {
                    let (min, max) = later(edge.clocks, *rest);
                    let off = min.saturating_sub(left).max(left.saturating_sub(max));
                    let next = if left == FOREVER {
                        rest.1
                    } else {
                        left.saturating_sub(edge.clocks.0).clamp(rest.0, rest.1)
                    };
                    (off, edge, next)
                })
            });
            let Some((_, way, next)) = ways.min_by_key(|(off, ..)| *off) else {
                break;
            };
            path.places.extend(&way.places);
            if left == FOREVER && way.wait.is_some() {
                path.open = way.wait;
                break;
            }
            if path.places.len() > 4096 {
                break;
            }
            left = next;
            node = way.to;
        }
        path
    }
}

/// After an event, the pin has the level that the event gave it.
fn settle(from: &Event, steps: &mut [Step]) {
    let (pin, up) = match from {
        Event::At(_) => return,
        Event::Rise(pin) => (*pin, true),
        Event::Fall(pin) => (*pin, false),
    };
    for Step { state, .. } in steps {
        if !up {
            let dir = &mut state.regs[usize::from(sfr::PORT_DIR)];
            *dir = dir.with(pin, Some(true));
        }
        let out = &mut state.regs[usize::from(sfr::PORT_IO)];
        if out.bit(pin).is_none() {
            *out = out.with(pin, Some(up));
        }
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use crate::{asm::assemble, sim::Sim};

    const LOW: Event = Event::Fall(0);
    const HIGH: Event = Event::Rise(0);

    fn code(words: &[u16]) -> Code<'_> {
        Code {
            words,
            host: 0,
            waits: (1, FOREVER),
        }
    }
    fn times(source: &str, from: &Event, to: &Event) -> Vec<Span> {
        let words = assemble(source).unwrap().code;
        let flow = Flow::new(code(&words));
        let mut all: Vec<_> = flow.between(from, to).unwrap();
        let mut times: Vec<_> = all.drain(..).flat_map(|found| found.times).collect();
        tidy(&mut times);
        times
    }

    #[test]
    fn times_every_path_of_a_pulse() {
        // An unknown bit chooses between a short and a long pulse.
        let bit = "
            BS SFR_PORT_DIR, SB_PORT_DIR0
        LOOP: BS SFR_PORT_IO, SB_PORT_OUT0
            RCL SFR_DATA_REG0, F
            JC LONG
            BC SFR_PORT_IO, SB_PORT_OUT0
            JMP LOOP
        LONG: MOVL 10
            MOVA SFR_DATA_REG1
        WAIT: DECSZ SFR_DATA_REG1, F
            JMP WAIT
            BC SFR_PORT_IO, SB_PORT_OUT0
            JMP LOOP";
        // BS, RCL and JC, and for the long one 31 more.
        assert_eq!(times(bit, &HIGH, &LOW), [(3, 3), (35, 35)]);
        assert_eq!(times(bit, &LOW, &HIGH), [(3, 3)]);
        let words = assemble(bit).unwrap().code;
        let flow = Flow::new(code(&words));
        let path = flow.path(&HIGH, &LOW, 2, 35).unwrap();
        assert_eq!(path.places[..5], [2, 3, 4, 7, 8]);
        assert_eq!(path.open, None);
    }

    #[test]
    fn waits_and_endless_loops_have_no_longest_time() {
        let wait = "
            BS SFR_PORT_DIR, SB_PORT_DIR0
        LOOP: BS SFR_PORT_IO, SB_PORT_OUT0
            WAITB WB_DATA_MW_SR_1
            BC SFR_PORT_IO, SB_PORT_OUT0
            JMP LOOP";
        assert_eq!(times(wait, &HIGH, &LOW), [(2, FOREVER)]);
        let words = assemble(wait).unwrap().code;
        let limited = Code {
            waits: (1, 100),
            ..code(&words)
        };
        let found = Flow::new(limited).between(&HIGH, &LOW).unwrap();
        assert_eq!(found[0].times, [(2, 101)]);
        let path = Flow::new(code(&words))
            .path(&HIGH, &LOW, 2, FOREVER)
            .unwrap();
        assert_eq!(path.open, Some(3));

        let poll = "
            BS SFR_PORT_DIR, SB_PORT_DIR0
        LOOP: BS SFR_PORT_IO, SB_PORT_OUT0
        IN: BTSC SFR_PORT_IO, SB_PORT_IN1
            JMP IN
            BC SFR_PORT_IO, SB_PORT_OUT0
            JMP LOOP";
        assert_eq!(times(poll, &HIGH, &LOW), [(3, FOREVER)]);
        let words = assemble(poll).unwrap().code;
        let limited = Code {
            waits: (1, 100),
            ..code(&words)
        };
        let found = Flow::new(limited).between(&HIGH, &LOW).unwrap();
        // It asks every 3 clocks.
        assert_eq!(found[0].times, [(3, 106)]);
        let stuck = "
            BS SFR_PORT_DIR, SB_PORT_DIR0
            BS SFR_PORT_IO, SB_PORT_OUT0
            BC SFR_PORT_IO, SB_PORT_OUT0
            BS SFR_PORT_IO, SB_PORT_OUT0
        END_: JMP END_";
        assert_eq!(times(stuck, &HIGH, &LOW), [(1, 1), (FOREVER, FOREVER)]);
    }

    #[test]
    fn a_toggled_or_released_pin_has_edges() {
        let toggle = "
            BS SFR_PORT_DIR, SB_PORT_DIR0
        LOOP: MOVL 1
            XOR SFR_PORT_IO, F
            JMP LOOP";
        assert_eq!(times(toggle, &HIGH, &LOW), [(4, 4)]);
        assert_eq!(times(toggle, &LOW, &HIGH), [(4, 4)]);
        // As on a bus with a pull-up.
        let release = "
        LOOP: BC SFR_PORT_IO, SB_PORT_OUT0
            BS SFR_PORT_DIR, SB_PORT_DIR0
            NOP
            BC SFR_PORT_DIR, SB_PORT_DIR0
            JMP LOOP";
        assert_eq!(times(release, &LOW, &HIGH), [(2, 2)]);
        assert_eq!(times(release, &HIGH, &LOW), [(4, 4)]);
        // The chip sets OUT0 of a released pin, so this is low only once.
        let forgets = "
            BC SFR_PORT_IO, SB_PORT_OUT0
        LOOP: BS SFR_PORT_DIR, SB_PORT_DIR0
            NOP
            BC SFR_PORT_DIR, SB_PORT_DIR0
            JMP LOOP";
        assert_eq!(times(forgets, &LOW, &HIGH), [(2, 2)]);
        assert_eq!(times(forgets, &HIGH, &LOW), [(FOREVER, FOREVER)]);
    }

    #[test]
    fn other_drivers_and_calculated_jumps_are_trouble() {
        let pwm = "
            BS SFR_PORT_DIR, SB_PORT_DIR0
            BS SFR_TIMER_CTRL, SB_TMR0_OUT_EN
        L: JMP L";
        let words = assemble(pwm).unwrap().code;
        assert_eq!(
            Flow::new(code(&words)).between(&HIGH, &LOW),
            Err(Trouble::Driven(2))
        );
        let table = "MOV SFR_DATA_REG0, A\n MOVA SFR_PRG_COUNT\n NOP";
        let words = assemble(table).unwrap().code;
        assert_eq!(Flow::new(code(&words)).trouble(), Some(Trouble::Lost(2)));
    }

    #[test]
    fn lines_and_turns_count_calls() {
        let source = "
            JMP LOOP
        SUB_: NOP
            NOP
            RET
        LOOP: CALL SUB_
            BTSC SFR_DATA_REG0, 0
            NOP
            JMP LOOP";
        let assembly = assemble(source).unwrap();
        let flow = Flow::new(code(&assembly.code));
        let top = assembly.symbol("LOOP").unwrap();
        assert_eq!(flow.stay(&|at| at == top).unwrap(), [(6, 6)]);
        assert_eq!(flow.stay(&|at| at == top + 1).unwrap(), [(1, 1), (2, 2)]);
        assert_eq!(flow.turn(top, &|at| at >= top).unwrap(), [(10, 10)]);
    }

    /// Any time that the simulator sees is one of those found.
    #[test]
    fn agrees_with_the_simulator() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut random = move |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        let (mut checked, mut pulses) = (0, 0);
        for _ in 0..3000 {
            let length = 6 + random(24) as u16;
            let mut words = vec![0, 0x2301];
            while words.len() < usize::from(length) {
                let reg = 0x20 + random(4) as u16;
                let place = 1 + random(u64::from(length) - 1) as u16;
                let low = random(256) as u16;
                words.push(match random(16) {
                    0 | 1 => 0x480b,   // BS PORT_IO, OUT0
                    2 | 3 => 0x400b,   // BC PORT_IO, OUT0
                    4 => 0x2800 | low, // MOVL
                    5 => 0x1000 | reg, // MOVA
                    6 => 0x0200 | reg, // MOV reg, A
                    7 => (4 + random(12) as u16) << 8 | reg | (random(2) as u16) << 12,
                    8 => (0x29 + random(7) as u16) << 8 | low, // ANDL to CMPL
                    9 => 0x3000 | (random(4) as u16) << 10 | place,
                    10 => 0x4000 | (random(32) as u16) << 8 | reg,
                    11 => 0x5000 | (random(16) as u16) << 8 | 0x0b, // BTSC, BTSS PORT_IO
                    12 => 0x6000 | place,
                    13 => 0x1500 | reg, // DEC
                    14 => 0x1700 | reg, // DECSZ
                    _ => 0,
                });
            }
            words.push(0x6001);
            let flow = Flow::new(code(&words));
            let (Ok(high), Ok(low)) = (flow.between(&HIGH, &LOW), flow.between(&LOW, &HIGH)) else {
                continue;
            };
            checked += 1;
            let mut sim = Sim::with_program(&words);
            sim.host_write(sfr::SYS_CFG, 0b0000_0101);
            let mut last: Option<(u16, u64)> = None;
            let mut level = None;
            for _ in 0..4000 {
                if random(50) == 0 {
                    sim.set_external(
                        1,
                        [crate::sim::External::High, crate::sim::External::Low][random(2) as usize],
                    );
                }
                let (pc, at) = (sim.pc(), sim.clocks());
                if sim.step().is_err() {
                    break;
                }
                let now = sim.driven(0);
                if now == level {
                    continue;
                }
                if let Some((from, start)) = last {
                    let found = if level == Some(true) { &high } else { &low };
                    let time = at - start;
                    let own = found.iter().find(|found| found.from == from);
                    assert!(
                        own.is_some_and(|f| f.times.iter().any(|t| (t.0..=t.1).contains(&time))),
                        "{time} clocks from {from:#x}, {own:?} in {words:04x?}"
                    );
                    pulses += 1;
                }
                last = level.is_some().then_some((pc, at));
                level = now;
            }
        }
        assert!(checked > 2000 && pulses > 50_000, "{checked} {pulses}");
    }
}
