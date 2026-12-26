//! Cycle-counting simulator of the PIOC core and its peripherals.
//!
//! One [`Sim::clock`] is one system clock (48 MHz on the CH32X035 boards).
//! Instructions take one clock; jumps, calls, returns, taken conditional
//! jumps and skips, `RDCODE` and writes to `SFR_PRG_COUNT` take two, as the
//! RISC8B and PIOC manuals state. Register effects are visible from the end
//! of an instruction's first clock. Peripherals advance every clock.
//!
//! Modelled: all SFRs, indirect addressing (including `SFR_INDIR_ADDR2`
//! auto-increment), the 6-level stack, `WAITB` events with IO0 edge records,
//! timer 0 (timer and PWM modes, IO0 output, `WAITB` timeout reset), the IO0
//! PWM-duty bit codec, `SLEEP` and wake-up, pins with pull-ups and external
//! drivers, and the host side of `SFR_SYS_CFG`, the mailbox handshake and
//! `SB_INT_REQ`.
//!
//! The manuals leave some behaviour open; this model chooses, and the
//! hardware self-test probe checks what it can:
//! - Reset starts at address 0, whose word is skipped (costs one clock).
//! - Reading `SFR_PRG_COUNT` gives the low byte of the next address.
//! - Codec period is `SB_BIT_CYCLE` clocks, as measured on a ch32-pico (the
//!   manual says one more); PWM high time is `period / 4` (0) or
//!   `3 * period / 4` (1); RX samples mid-period.
//! - Manchester mode flips IO0 at mid-period for a 1 and is unverified.
//! - Stack overflow/underflow and undefined words stop the simulation with a
//!   [`Fault`] instead of silently wrapping.
use crate::{
    PROGRAM_WORDS,
    isa::{BitMove, BitOp, ByteOp, Cond, ConstOp, Dest, Instruction},
    sfr::{self, codec, io, status, sys, timer},
};

/// Stack depth.
pub const STACK_DEPTH: usize = 6;

/// Why the simulated core stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A seventh nested `CALL`/`PUSHAS`.
    StackOverflow {
        /// Address of the instruction.
        pc: u16,
    },
    /// A return or pop with an empty stack.
    StackUnderflow {
        /// Address of the instruction.
        pc: u16,
    },
    /// A word with no PIOC instruction meaning, or `RCODE`, whose PIOC
    /// behaviour is undocumented.
    Undefined {
        /// Address of the word.
        pc: u16,
        /// The word.
        word: u16,
    },
}

/// What drives a pin from outside the PIOC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum External {
    /// Nothing; the pin floats (reads low) unless the host turned its pull-up on.
    #[default]
    Float,
    /// A resistor to VDD; any driver overrides it.
    PullUp,
    /// Actively driven low (open-drain device or switch).
    Low,
    /// Actively driven high.
    High,
}

/// Host access refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostError {
    /// The SRAM belongs to the PIOC while `SB_MST_CLK_GATE` is set.
    SramOwnedByPioc,
    /// The program does not fit at that offset.
    TooLarge,
}

/// Simulator state.
#[derive(Clone, PartialEq)]
pub struct Sim {
    code: [u16; PROGRAM_WORDS],
    regs: [u8; 64],
    a: u8,
    pc: u16,
    stack: [u16; STACK_DEPTH],
    sp: usize,
    clocks: u64,
    instructions: u64,
    stall: u8,
    fault: Option<Fault>,
    sleeping: bool,
    in_wait: bool,
    // Host-owned SYS_CFG bits 0..4 and handshake/interrupt status.
    host_cfg: u8,
    int_req: bool,
    sw_mr: bool,
    mw_sr: bool,
    external: [External; 2],
    // IO0 edge records.
    /// Pins whose pull-up the host turned on, and when it looks for them.
    pulls: u8,
    pulls_at: Option<u64>,
    /// Clocks until the chip sets the output bit of IO0.
    latch: u8,
    last_in0: bool,
    rise: bool,
    fall: bool,
    // Timer 0.
    prescale: u16,
    tmr_cycle: bool,
    tmr_toggle: bool,
    // Bit codec.
    bit_count: u8,
    tx_bit: bool,
    rx_bit: bool,
    rx_first: bool,
    man_level: bool,
    tail: bool,
}

impl Default for Sim {
    fn default() -> Self {
        Self::new()
    }
}

/// Clocks from the start until the host's driver turns on pull-ups.
const PULLS_AFTER: u64 = 480;
/// Clocks from a rise of IO0 until its output bit is set.
const LATCH: u8 = 3;

const fn bit(value: u8, n: u8) -> bool {
    value >> n & 1 != 0
}
fn with_bit(value: u8, n: u8, set: bool) -> u8 {
    if set {
        value | 1 << n
    } else {
        value & !(1 << n)
    }
}

impl crate::Registers for Sim {
    fn read_register(&mut self, index: usize) -> u8 {
        self.host_read(sfr::DATA_REG0 + index as u8)
    }
    fn write_register(&mut self, index: usize, value: u8) {
        self.host_write(sfr::DATA_REG0 + index as u8, value);
    }
}

impl Sim {
    /// Power-on state: clock gated, SRAM owned by the host and zeroed.
    pub fn new() -> Self {
        let mut s = Self {
            code: [0; PROGRAM_WORDS],
            regs: [0; 64],
            a: 0,
            pc: 0,
            stack: [0; STACK_DEPTH],
            sp: 0,
            clocks: 0,
            instructions: 0,
            stall: 0,
            fault: None,
            sleeping: false,
            in_wait: false,
            host_cfg: 0,
            int_req: false,
            sw_mr: false,
            mw_sr: false,
            external: [External::Float; 2],
            pulls: 0,
            pulls_at: None,
            latch: 0,
            last_in0: false,
            rise: false,
            fall: false,
            prescale: 0,
            tmr_cycle: false,
            tmr_toggle: false,
            bit_count: 0,
            tx_bit: false,
            rx_bit: false,
            rx_first: false,
            man_level: false,
            tail: true,
        };
        s.reset_core();
        s.regs[sfr::STATUS_REG as usize] = 0;
        s
    }

    /// A simulator with `code` loaded at word 0.
    pub fn with_program(code: &[u16]) -> Self {
        let mut s = Self::new();
        s.load(0, code).expect("program larger than 2048 words");
        s
    }

    fn reset_core(&mut self) {
        let keep =
            self.regs[sfr::STATUS_REG as usize] & (1 << status::GP_BIT_X | 1 << status::GP_BIT_Y);
        let indir = self.regs[sfr::INDIR_ADDR as usize];
        self.regs = [0; 64];
        self.regs[sfr::STATUS_REG as usize] = keep;
        self.regs[sfr::INDIR_ADDR as usize] = indir;
        self.regs[sfr::BIT_CONFIG as usize] = 1 << codec::CYC_TAIL;
        self.a = 0;
        self.pc = 0;
        self.sp = 0;
        self.stall = 0;
        self.fault = None;
        self.sleeping = false;
        self.in_wait = false;
        self.int_req = false;
        self.sw_mr = false;
        self.mw_sr = false;
        self.rise = false;
        self.fall = false;
        self.prescale = 0;
        self.tmr_cycle = false;
        self.tmr_toggle = false;
        self.bit_count = 0;
        self.tx_bit = false;
        self.rx_bit = false;
        self.tail = true;
        self.pulls = 0;
        self.latch = 0;
        self.last_in0 = self.level(0);
    }

    // ----- host side -------------------------------------------------------

    /// Copy words into the SRAM at `offset` (in words). Only while gated.
    pub fn load(&mut self, offset: usize, words: &[u16]) -> Result<(), HostError> {
        if self.clock_enabled() {
            return Err(HostError::SramOwnedByPioc);
        }
        let end = offset
            .checked_add(words.len())
            .filter(|e| *e <= PROGRAM_WORDS);
        let end = end.ok_or(HostError::TooLarge)?;
        self.code[offset..end].copy_from_slice(words);
        Ok(())
    }

    /// The SRAM as words. Only while gated.
    pub fn sram(&self) -> Result<&[u16; PROGRAM_WORDS], HostError> {
        if self.clock_enabled() {
            Err(HostError::SramOwnedByPioc)
        } else {
            Ok(&self.code)
        }
    }

    fn clock_enabled(&self) -> bool {
        bit(self.host_cfg, sys::MST_CLK_GATE)
    }
    fn in_reset(&self) -> bool {
        bit(self.host_cfg, sys::MST_RESET)
    }

    /// Host write to a PIOC register (offset from `PIOC_BASE`). Host writes
    /// win over simultaneous PIOC writes; read-only registers ignore it.
    pub fn host_write(&mut self, address: u8, value: u8) {
        if address == sfr::SYS_CFG {
            let was = self.host_cfg;
            self.host_cfg = value & 0x1f;
            if self.in_reset() {
                self.reset_core();
            } else if !bit(was, sys::MST_CLK_GATE) && self.clock_enabled() {
                self.sleeping = false;
                self.pulls_at = Some(self.clocks + PULLS_AFTER);
            }
            return;
        }
        if self.in_reset() {
            return;
        }
        match address {
            sfr::BIT_CYCLE => self.write_bit_cycle(value),
            sfr::BIT_CONFIG => {
                let r = &mut self.regs[address as usize];
                *r = *r & 0x1f | value & 0xe0;
            }
            sfr::CTRL_RD => self.int_req = false,
            sfr::CTRL_WR => {
                self.regs[address as usize] = value;
                self.mw_sr = true;
            }
            sfr::DATA_EXCH..=0x3f => self.regs[address as usize] = value,
            _ => {}
        }
    }

    /// Host read of a PIOC register. Reading `SFR_CTRL_RD` clears
    /// `SB_DATA_SW_MR`. `SFR_TIMER_CTRL` bits 5/4 show `SB_GP_BIT_Y`/`X`.
    pub fn host_read(&mut self, address: u8) -> u8 {
        match address {
            sfr::CTRL_RD => {
                self.sw_mr = false;
                self.regs[address as usize]
            }
            sfr::TIMER_CTRL => {
                let st = self.regs[sfr::STATUS_REG as usize];
                let t = self.regs[address as usize] & 0xcf;
                t | u8::from(bit(st, status::GP_BIT_Y)) << 5
                    | u8::from(bit(st, status::GP_BIT_X)) << 4
            }
            0x04..=0x0c | 0x1c..=0x3f => self.peek(address),
            _ => 0,
        }
    }

    /// Host read of a `#[program]` variable in the shared data registers.
    pub fn get<T: crate::SharedValue>(&mut self, var: crate::Shared<T>) -> T {
        let mut bytes = [0u8; sfr::DATA_REGS];
        let n = T::BYTES.min(sfr::DATA_REGS - var.index());
        for (i, b) in bytes[..n].iter_mut().enumerate() {
            *b = self.host_read(var.address() + i as u8);
        }
        T::from_bytes(&bytes[..T::BYTES])
    }

    /// Host write of a `#[program]` variable. Ignored while the PIOC is in
    /// reset, as on hardware.
    pub fn set<T: crate::SharedValue>(&mut self, var: crate::Shared<T>, value: T) {
        let mut bytes = [0u8; sfr::DATA_REGS];
        value.to_bytes(&mut bytes);
        let n = T::BYTES.min(sfr::DATA_REGS - var.index());
        for (i, &b) in bytes[..n].iter().enumerate() {
            self.host_write(var.address() + i as u8, b);
        }
    }

    /// `SB_INT_REQ`: the PIOC interrupt line to the host (PIOC_IRQn).
    pub fn irq(&self) -> bool {
        self.int_req
    }

    // ----- observation ---------------------------------------------------

    /// Register value without read side effects.
    pub fn peek(&self, address: u8) -> u8 {
        match address {
            sfr::INDIR_PORT | sfr::INDIR_PORT2 => {
                let index = if address == sfr::INDIR_PORT {
                    sfr::INDIR_ADDR
                } else {
                    sfr::INDIR_ADDR2
                };
                match self.regs[index as usize] {
                    0 | 1 => 0,
                    target => self.peek(target),
                }
            }
            sfr::PRG_COUNT => (self.next() & 0xff) as u8,
            sfr::STATUS_REG => with_bit(self.regs[3], status::STACK_USED, self.sp > 0),
            sfr::TMR0_COUNT => self.regs[address as usize],
            sfr::PORT_IO => self.port_io(),
            sfr::BIT_CONFIG => {
                let cnt = (self.bit_count >> 3) & 0xf;
                self.regs[address as usize] & 0xe0 | u8::from(self.tail) << 4 | cnt
            }
            sfr::SYS_CFG => {
                self.host_cfg
                    | u8::from(self.mw_sr) << sys::DATA_MW_SR
                    | u8::from(self.sw_mr) << sys::DATA_SW_MR
                    | u8::from(self.int_req) << sys::INT_REQ
            }
            0x0d..=0x1b | 0x40..=0xff => 0,
            _ => self.regs[address as usize],
        }
    }
    /// All of the shared data registers.
    pub fn data_registers(&self) -> &[u8; sfr::DATA_REGS] {
        self.regs[usize::from(sfr::DATA_REG0)..]
            .first_chunk()
            .expect("they are the last registers")
    }
    /// Working register.
    pub fn a(&self) -> u8 {
        self.a
    }
    /// Address of the next instruction to execute.
    pub fn pc(&self) -> u16 {
        self.pc
    }
    /// Stack entries in use.
    pub fn stack_depth(&self) -> usize {
        self.sp
    }
    /// System clocks simulated, including gated ones.
    pub fn clocks(&self) -> u64 {
        self.clocks
    }
    /// Instructions completed (each `WAITB` poll counts).
    pub fn instructions(&self) -> u64 {
        self.instructions
    }
    /// The fault that stopped the core, if any.
    pub fn fault(&self) -> Option<Fault> {
        self.fault
    }
    /// The core is sleeping (or gated).
    pub fn sleeping(&self) -> bool {
        self.sleeping || !self.clock_enabled()
    }
    /// The core is polling a `WAITB` whose condition is false.
    pub fn waiting(&self) -> bool {
        self.in_wait
    }

    // ----- pins ----------------------------------------------------------

    /// Set what drives IO0 (`pin = 0`) or IO1 from outside.
    pub fn set_external(&mut self, pin: usize, external: External) {
        self.external[pin & 1] = external;
    }

    /// The level the PIOC drives on a pin, or `None` when it is an input or
    /// the host owns the pin (`SB_MST_IO_EN*` clear).
    pub fn driven(&self, pin: usize) -> Option<bool> {
        let pin = pin & 1;
        let enabled = bit(
            self.host_cfg,
            if pin == 0 {
                sys::MST_IO_EN0
            } else {
                sys::MST_IO_EN1
            },
        );
        let dir = self.regs[sfr::PORT_DIR as usize];
        if !enabled || !bit(dir, pin as u8) || bit(self.pulls, pin as u8) {
            return None;
        }
        let out = self.regs[sfr::PORT_IO as usize];
        if pin == 0 && bit(self.regs[sfr::TIMER_CTRL as usize], timer::TMR0_OUT_EN) {
            let pwm = bit(self.regs[sfr::TIMER_CTRL as usize], timer::TMR0_MODE);
            return Some(if pwm { self.tmr_cycle } else { self.tmr_toggle });
        }
        Some(bit(out, pin as u8))
    }

    /// Pad level: PIOC driver, else external driver, else pull-up, else low.
    ///
    /// The chip ignores `SB_PORT_PU*`. The host's driver looks at them once, 10 us
    /// after the start, and turns on the pad's own pull-up for an input.
    pub fn level(&self, pin: usize) -> bool {
        let pin = pin & 1;
        if let Some(level) = self.driven(pin) {
            return level;
        }
        match self.external[pin] {
            External::High => true,
            External::Low => false,
            External::PullUp => true,
            External::Float => bit(self.pulls, pin as u8),
        }
    }

    /// Nothing drives a pin or pulls it up.
    pub fn floating(&self, pin: usize) -> bool {
        let pin = pin & 1;
        self.driven(pin).is_none()
            && self.external[pin] == External::Float
            && !bit(self.pulls, pin as u8)
    }

    fn port_io(&self) -> u8 {
        let out = self.regs[sfr::PORT_IO as usize] & 3;
        let (in0, in1) = (self.level(0), self.level(1));
        out | u8::from(in0 ^ bit(out, 0)) << io::XOR0
            | u8::from(in1 ^ bit(out, 1)) << io::XOR1
            | u8::from(in0) << io::IN0
            | u8::from(in1) << io::IN1
            | u8::from(self.rx_bit) << io::BIT_RX_I0
            | u8::from(in0 ^ in1) << io::IN_XOR
    }

    // ----- execution -----------------------------------------------------

    /// Run until the current instruction completes; returns its clocks. A
    /// gated or sleeping core advances one clock.
    pub fn step(&mut self) -> Result<u32, Fault> {
        let mut n = 0;
        loop {
            self.clock();
            n += 1;
            if let Some(f) = self.fault {
                return Err(f);
            }
            if self.stall == 0 {
                return Ok(n);
            }
        }
    }

    /// Run `clocks` system clocks.
    pub fn run(&mut self, clocks: u64) -> Result<(), Fault> {
        for _ in 0..clocks {
            self.clock();
            if let Some(f) = self.fault {
                return Err(f);
            }
        }
        Ok(())
    }

    /// Run until `done` holds (checked after every clock) or `limit` clocks
    /// pass. Returns the clocks run, or `None` on timeout.
    pub fn run_until(
        &mut self,
        limit: u64,
        mut done: impl FnMut(&Self) -> bool,
    ) -> Result<Option<u64>, Fault> {
        for n in 1..=limit {
            self.clock();
            if let Some(f) = self.fault {
                return Err(f);
            }
            if done(self) {
                return Ok(Some(n));
            }
        }
        Ok(None)
    }

    /// Call a `#[command]` of the program as the host does. Returns `None`
    /// if the program takes longer than `limit` clocks.
    pub fn call<R: crate::Reply>(
        &mut self,
        command: crate::Command<R>,
        limit: u64,
    ) -> Result<Option<R>, Fault> {
        command.write_arguments(self);
        self.host_write(sfr::CTRL_WR, command.number());
        if self.run_until(limit, |s| s.sw_mr)?.is_none() {
            return Ok(None);
        }
        let byte = self.host_read(sfr::CTRL_RD);
        Ok(Some(command.read_reply(byte, self)))
    }

    /// Whether the program is where it was at `then`, with the same registers
    /// and pins. If nothing outside changes, it goes on doing the same.
    pub fn repeats(&self, then: &Self) -> bool {
        self.pc == then.pc
            && self.stall == then.stall
            && self.regs == then.regs
            && *self
                == Self {
                    clocks: self.clocks,
                    instructions: self.instructions,
                    ..then.clone()
                }
    }
    /// Let clocks pass in which the program would only repeat itself.
    pub fn skip(&mut self, clocks: u64) {
        self.clocks += clocks;
    }

    /// Advance one system clock.
    pub fn clock(&mut self) {
        self.clocks += 1;
        if self.pulls_at.is_some_and(|at| at <= self.clocks) {
            self.pulls_at = None;
            let dir = self.regs[sfr::PORT_DIR as usize];
            self.pulls = dir >> 2 & !dir & 3;
        }
        if !self.clock_enabled() || self.in_reset() || self.fault.is_some() {
            return;
        }
        if self.stall > 0 {
            self.stall -= 1;
        } else if self.sleeping {
            let t = self.regs[sfr::TIMER_CTRL as usize];
            let io = self.port_io();
            if bit(t, timer::EN_LEVEL0) && bit(io, io::XOR0)
                || bit(t, timer::EN_LEVEL1) && bit(io, io::XOR1)
            {
                self.sleeping = false;
            }
        } else {
            let cycles = self.execute();
            self.instructions += 1;
            self.stall = cycles - 1;
        }
        self.tick();
    }

    fn next(&self) -> u16 {
        (self.pc + 1) & 0x7ff
    }

    fn push(&mut self, value: u16) -> bool {
        if self.sp == STACK_DEPTH {
            self.fault = Some(Fault::StackOverflow { pc: self.pc });
            return false;
        }
        self.stack[self.sp] = value & 0x7ff;
        self.sp += 1;
        true
    }
    fn pop(&mut self) -> Option<u16> {
        if self.sp == 0 {
            self.fault = Some(Fault::StackUnderflow { pc: self.pc });
            return None;
        }
        self.sp -= 1;
        Some(self.stack[self.sp])
    }

    fn flag(&self, n: u8) -> bool {
        bit(self.regs[sfr::STATUS_REG as usize], n)
    }
    fn set_flag(&mut self, n: u8, v: bool) {
        let s = &mut self.regs[sfr::STATUS_REG as usize];
        *s = with_bit(*s, n, v);
    }
    fn set_z(&mut self, v: u8) {
        self.set_flag(status::FLAG_Z, v == 0);
    }

    /// Register read by an instruction, with side effects.
    fn read(&mut self, address: u16) -> u8 {
        let address = match address {
            0x00 => u16::from(self.regs[sfr::INDIR_ADDR as usize]),
            0x01 => u16::from(self.regs[sfr::INDIR_ADDR2 as usize]),
            a => a,
        };
        if address > 0xff || address <= 1 {
            return 0;
        }
        let value = self.peek(address as u8);
        if address == u16::from(sfr::CTRL_WR) {
            self.mw_sr = false;
        }
        value
    }

    /// Register write by an instruction. Returns true if it moved the PC.
    fn write(&mut self, address: u16, value: u8) -> bool {
        let address = match address {
            0x00 => u16::from(self.regs[sfr::INDIR_ADDR as usize]),
            0x01 => u16::from(self.regs[sfr::INDIR_ADDR2 as usize]),
            a => a,
        };
        if address > 0x3f || address <= 1 {
            return false;
        }
        let a = address as u8;
        match a {
            sfr::PRG_COUNT => {
                self.pc = (self.next() & 0x700) | u16::from(value);
                return true;
            }
            sfr::STATUS_REG => {
                let s = &mut self.regs[3];
                *s = *s & 0xd0 | value & 0x2f;
            }
            sfr::BIT_CYCLE => self.write_bit_cycle(value),
            sfr::PORT_IO => {
                let r = &mut self.regs[a as usize];
                *r = *r & !3 | value & 3;
            }
            sfr::BIT_CONFIG => {
                let r = &mut self.regs[a as usize];
                *r = *r & 0x1f | value & 0xe0;
            }
            sfr::SYS_CFG => self.int_req = bit(value, sys::INT_REQ),
            sfr::CTRL_RD => {
                self.regs[a as usize] = value;
                self.sw_mr = true;
            }
            sfr::CTRL_WR | 0x0d..=0x1b => {}
            _ => self.regs[a as usize] = value,
        }
        false
    }

    fn write_bit_cycle(&mut self, value: u8) {
        let was_active = self.codec_active();
        self.regs[sfr::BIT_CYCLE as usize] = value;
        self.rise = false;
        self.fall = false;
        if !was_active && self.codec_active() {
            self.bit_count = 0;
            self.start_bit();
        }
    }

    fn codec_active(&self) -> bool {
        self.regs[sfr::BIT_CYCLE as usize] & 0x7c != 0
    }

    fn waitb(&mut self, b: u8) -> bool {
        let io = self.port_io();
        match b {
            sfr::wait::DATA_SW_MR_0 => !self.sw_mr,
            sfr::wait::BIT_CYC_TAIL_1 => self.tail,
            sfr::wait::PORT_I0_FALL => core::mem::take(&mut self.fall),
            sfr::wait::PORT_I0_RISE => core::mem::take(&mut self.rise),
            sfr::wait::DATA_MW_SR_1 => self.mw_sr,
            sfr::wait::PORT_XOR1_1 => bit(io, io::XOR1),
            sfr::wait::PORT_XOR0_0 => !bit(io, io::XOR0),
            _ => bit(io, io::XOR0),
        }
    }

    fn independent_in(&mut self, a: u8) -> bool {
        match a {
            0 => self.flag(status::FLAG_C),
            1 => self.rx_bit,
            2 => self.level(0),
            _ => self.level(1),
        }
    }

    fn execute(&mut self) -> u8 {
        let pc = self.pc;
        let word = self.code[usize::from(pc)];
        let mut next = self.next();
        let mut cycles = 1;
        self.in_wait = false;
        if pc == 0 {
            // Word 0 is reserved and never executed.
            self.pc = next;
            return 1;
        }
        let k8 = |v: i32| v as u8;
        match Instruction::decode(word) {
            Instruction::Nop | Instruction::Clrwdt => {}
            Instruction::Clra => {
                self.a = 0;
                self.set_z(0);
            }
            Instruction::Sleep | Instruction::Sleepx(_) => self.sleeping = true,
            Instruction::Waitb(b) => {
                if self.waitb(b) {
                    self.regs[sfr::TMR0_COUNT as usize] = self.regs[sfr::TMR0_INIT as usize];
                } else {
                    self.in_wait = true;
                    next = pc;
                }
            }
            Instruction::Rdcode => {
                let address =
                    u16::from(self.a & 7) << 8 | u16::from(self.regs[sfr::INDIR_ADDR as usize]);
                let w = self.code[usize::from(address)];
                self.a = w as u8;
                self.regs[sfr::INDIR_ADDR as usize] = (w >> 8) as u8;
                cycles = 2;
            }
            Instruction::Rcode(_) | Instruction::Data(_) => {
                self.fault = Some(Fault::Undefined { pc, word });
                return 1;
            }
            Instruction::Bctc(a) => {
                let c = self.flag(status::FLAG_C);
                let v = match a {
                    0 => c ^ self.level(0),
                    1 => self.rx_bit,
                    2 => self.level(0),
                    _ => self.level(1),
                };
                self.set_flag(status::FLAG_C, v);
            }
            Instruction::Pushas => {
                let v = u16::from(self.a)
                    | u16::from(self.flag(status::FLAG_Z)) << 8
                    | u16::from(self.flag(status::FLAG_C)) << 9;
                if !self.push(v) {
                    return 1;
                }
            }
            Instruction::Popas => {
                let Some(v) = self.pop() else { return 1 };
                self.a = v as u8;
                self.set_flag(status::FLAG_Z, v & 0x100 != 0);
                self.set_flag(status::FLAG_C, v & 0x200 != 0);
            }
            Instruction::Pusha2 => {
                let v = u16::from(self.regs[sfr::INDIR_ADDR2 as usize]);
                if !self.push(v) {
                    return 1;
                }
            }
            Instruction::Popa2 => {
                let Some(v) = self.pop() else { return 1 };
                self.regs[sfr::INDIR_ADDR2 as usize] = v as u8;
            }
            Instruction::Ret | Instruction::Retie | Instruction::Retz => {
                let Some(v) = self.pop() else { return 1 };
                if word & 0xfc == 0x34 {
                    self.set_flag(status::FLAG_Z, true);
                }
                next = v;
                cycles = 2;
            }
            Instruction::BitMove(kind, a, b) => match kind {
                BitMove::Bp1f | BitMove::Bp2f => {
                    let source = if kind == BitMove::Bp1f {
                        sfr::INDIR_ADDR
                    } else {
                        sfr::DATA_EXCH
                    };
                    let v = bit(self.regs[source as usize], b);
                    match a {
                        0 => self.set_flag(status::FLAG_C, v),
                        1 => {
                            let r = &mut self.regs[sfr::BIT_CYCLE as usize];
                            *r = with_bit(*r, 7, v);
                        }
                        _ => {
                            let r = &mut self.regs[sfr::PORT_IO as usize];
                            *r = with_bit(*r, a - 2, v);
                        }
                    }
                }
                BitMove::Bg1f | BitMove::Bg2f => {
                    let target = if kind == BitMove::Bg1f {
                        sfr::INDIR_ADDR
                    } else {
                        sfr::DATA_EXCH
                    };
                    let v = self.independent_in(a);
                    let r = &mut self.regs[target as usize];
                    *r = with_bit(*r, b, v);
                }
            },
            Instruction::Clr(f) => {
                if self.write(f.into(), 0) {
                    next = self.pc;
                    cycles = 2;
                }
                self.set_z(0);
            }
            Instruction::Mova(f) => {
                if self.write(f, self.a) {
                    next = self.pc;
                    cycles = 2;
                }
                if f == u16::from(sfr::INDIR_PORT2) {
                    self.bump_addr2();
                }
            }
            Instruction::Mov(f, d) => {
                let v = self.read(f);
                self.set_z(v);
                match d {
                    Dest::A => self.a = v,
                    Dest::F => {
                        if self.write(f, v) {
                            next = self.pc;
                            cycles = 2;
                        }
                    }
                }
                if f == u16::from(sfr::INDIR_PORT2) {
                    self.bump_addr2();
                }
            }
            Instruction::Byte(op, f, d) => {
                let v = self.read(f.into());
                let a = self.a;
                let c = self.flag(status::FLAG_C);
                let r = match op {
                    ByteOp::Inc | ByteOp::Incsz => v.wrapping_add(1),
                    ByteOp::Dec | ByteOp::Decsz => v.wrapping_sub(1),
                    ByteOp::Swap => v.rotate_left(4),
                    ByteOp::And => a & v,
                    ByteOp::Ior => a | v,
                    ByteOp::Xor => a ^ v,
                    ByteOp::Add => {
                        let (r, carry) = a.overflowing_add(v);
                        self.set_flag(status::FLAG_C, carry);
                        r
                    }
                    ByteOp::Sub => {
                        self.set_flag(status::FLAG_C, a > v);
                        v.wrapping_sub(a)
                    }
                    ByteOp::Rcl => {
                        self.set_flag(status::FLAG_C, v & 0x80 != 0);
                        v << 1 | u8::from(c)
                    }
                    ByteOp::Rcr => {
                        self.set_flag(status::FLAG_C, v & 1 != 0);
                        v >> 1 | u8::from(c) << 7
                    }
                };
                if !matches!(
                    op,
                    ByteOp::Incsz | ByteOp::Decsz | ByteOp::Swap | ByteOp::Rcl | ByteOp::Rcr
                ) {
                    self.set_z(r);
                }
                let skip = matches!(op, ByteOp::Incsz | ByteOp::Decsz) && r == 0;
                match d {
                    Dest::A => self.a = r,
                    Dest::F => {
                        if self.write(f.into(), r) {
                            next = self.pc;
                            cycles = 2;
                        }
                    }
                }
                if skip {
                    next = (next + 1) & 0x7ff;
                    cycles = 2;
                }
            }
            Instruction::Const(op, k) => {
                let a = self.a;
                match op {
                    ConstOp::Retl | ConstOp::Retln => {
                        let Some(v) = self.pop() else { return 1 };
                        self.a = k;
                        if op == ConstOp::Retln {
                            self.set_flag(status::FLAG_Z, false);
                        }
                        next = v;
                        cycles = 2;
                    }
                    ConstOp::Movip => self.regs[sfr::INDIR_ADDR as usize] = k,
                    ConstOp::Movia => self.regs[sfr::INDIR_ADDR2 as usize] = k,
                    ConstOp::Mova1f => {
                        self.write(sfr::PORT_DIR.into(), k);
                    }
                    ConstOp::Mova2f => {
                        self.write(sfr::PORT_IO.into(), k);
                    }
                    ConstOp::Mova1p | ConstOp::Mova2p => {
                        let target = if op == ConstOp::Mova1p {
                            sfr::INDIR_PORT
                        } else {
                            sfr::INDIR_PORT2
                        };
                        if self.write(target.into(), k) {
                            next = self.pc;
                            cycles = 2;
                        }
                    }
                    ConstOp::Movl => self.a = k,
                    ConstOp::Andl => {
                        self.a = a & k;
                        self.set_z(self.a);
                    }
                    ConstOp::Iorl => {
                        self.a = a | k;
                        self.set_z(self.a);
                    }
                    ConstOp::Xorl => {
                        self.a = a ^ k;
                        self.set_z(self.a);
                    }
                    ConstOp::Addl | ConstOp::Cmpln => {
                        let (r, carry) = a.overflowing_add(k);
                        self.set_flag(status::FLAG_C, carry);
                        self.set_z(r);
                        if op == ConstOp::Addl {
                            self.a = r;
                        }
                    }
                    ConstOp::Subl | ConstOp::Cmpl => {
                        let r = k8(i32::from(k) - i32::from(a));
                        self.set_flag(status::FLAG_C, a > k);
                        self.set_z(r);
                        if op == ConstOp::Subl {
                            self.a = r;
                        }
                    }
                }
            }
            Instruction::Jump(cond, k) => {
                let taken = match cond {
                    Cond::Nz => !self.flag(status::FLAG_Z),
                    Cond::Z => self.flag(status::FLAG_Z),
                    Cond::Nc => !self.flag(status::FLAG_C),
                    Cond::C => self.flag(status::FLAG_C),
                };
                if taken {
                    next = pc & 0x400 | k;
                    cycles = 2;
                }
            }
            Instruction::Bit(op, f, b) => match op {
                BitOp::Bc | BitOp::Bs => {
                    let v = self.read(f.into());
                    if self.write(f.into(), with_bit(v, b, op == BitOp::Bs)) {
                        next = self.pc;
                        cycles = 2;
                    }
                }
                BitOp::Btsc | BitOp::Btss => {
                    let set = bit(self.read(f.into()), b);
                    if set == (op == BitOp::Btss) {
                        next = (next + 1) & 0x7ff;
                        cycles = 2;
                    }
                }
            },
            Instruction::Jmp(k) => {
                next = k & 0x7ff;
                cycles = 2;
            }
            Instruction::Call(k) => {
                if !self.push(next) {
                    return 1;
                }
                next = k & 0x7ff;
                cycles = 2;
            }
            Instruction::Cmpz(k7, k) => {
                if self.a == k7 {
                    next = pc & 0x700 | u16::from(k);
                    cycles = 2;
                }
            }
        }
        self.pc = next;
        cycles
    }

    fn bump_addr2(&mut self) {
        let r = &mut self.regs[sfr::INDIR_ADDR2 as usize];
        *r = r.wrapping_add(1);
    }

    fn start_bit(&mut self) {
        self.tx_bit = bit(self.regs[sfr::BIT_CYCLE as usize], 7);
    }

    /// Peripherals after the clock's instruction.
    fn tick(&mut self) {
        // Timer 0.
        let ctrl = self.regs[sfr::TIMER_CTRL as usize];
        let timeout = self.in_wait && self.flag(status::EN_TOUT_RST);
        if bit(ctrl, timer::TMR0_ENABLE) || timeout {
            const DIVIDERS: [u16; 8] = [1024, 256, 64, 16, 8, 4, 2, 1];
            self.prescale += 1;
            if self.prescale >= DIVIDERS[usize::from(ctrl & 7)] {
                self.prescale = 0;
                let before = self.tmr_cycle;
                let init = self.regs[sfr::TMR0_INIT as usize];
                let count = &mut self.regs[sfr::TMR0_COUNT as usize];
                if bit(ctrl, timer::TMR0_MODE) {
                    *count = count.wrapping_add(1);
                    self.tmr_cycle = *count > init;
                } else {
                    *count = if *count == 0xff { init } else { *count + 1 };
                    self.tmr_cycle = *count == 0xff;
                    if self.tmr_cycle {
                        self.tmr_toggle = !self.tmr_toggle;
                    }
                }
                if timeout && self.tmr_cycle && !before {
                    let cfg = self.host_cfg;
                    self.reset_core();
                    self.host_cfg = cfg;
                    return;
                }
            }
        }
        // Bit codec on IO0.
        if self.codec_active() {
            let period = u16::from(self.regs[sfr::BIT_CYCLE as usize] & 0x7f);
            let n = u16::from(self.bit_count);
            let config = self.regs[sfr::BIT_CONFIG as usize];
            let manchester = bit(config, codec::CODE_MOD);
            if bit(config, codec::TX_EN) {
                let high = if manchester {
                    if n == 0 {
                        self.man_level = !self.man_level;
                    }
                    self.man_level ^ (self.tx_bit && n >= period / 2)
                } else {
                    n < if self.tx_bit {
                        3 * period / 4
                    } else {
                        period / 4
                    }
                };
                let r = &mut self.regs[sfr::PORT_IO as usize];
                *r = with_bit(*r, 0, high);
            } else {
                let level = self.level(0);
                if manchester {
                    if n == period / 4 {
                        self.rx_first = level;
                    } else if n == 3 * period / 4 {
                        self.rx_bit = level != self.rx_first;
                    }
                } else if n == period / 2 {
                    self.rx_bit = level;
                }
            }
            self.tail = n >= period - period / 4;
            let n = n + 1;
            if n >= period {
                self.bit_count = 0;
                self.start_bit();
            } else {
                self.bit_count = n as u8;
            }
        } else {
            self.bit_count = 0;
            self.tail = true;
        }
        // The chip sets the output bit of IO0 when it goes high as an input.
        if self.latch > 0 {
            self.latch -= 1;
            if self.latch == 0 {
                self.regs[sfr::PORT_IO as usize] |= 1 << io::OUT0;
            }
        }
        // IO0 edge records, from the level at the end of this clock.
        let in0 = self.level(0);
        if in0 && !self.last_in0 {
            self.rise = true;
            if !bit(self.regs[sfr::PORT_DIR as usize], 0) {
                self.latch = LATCH;
            }
        }
        if !in0 && self.last_in0 {
            self.fall = true;
        }
        self.last_in0 = in0;
    }
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
    use super::*;
    use crate::asm::assemble;
    extern crate std;
    use std::vec::Vec;

    fn sim(source: &str) -> Sim {
        let a = assemble(source).unwrap_or_else(|e| panic!("{e}"));
        let mut s = Sim::with_program(&a.code);
        s.host_write(
            sfr::SYS_CFG,
            1 << sys::MST_CLK_GATE | 1 << sys::MST_IO_EN0 | 1 << sys::MST_IO_EN1,
        );
        s
    }

    #[test]
    fn instruction_timing_matches_the_manual() {
        // Address 0 is skipped (one clock), then NOP=1, JMP=2, taken JZ=2,
        // untaken JNZ=1, skipping BTSS=2, CALL=2, RET=2.
        let mut s = sim(
            " NOP\n JMP L1\nL1: CLRA\n JZ L2\nL2: JNZ L2\n BTSS SFR_STATUS_REG, SB_FLAG_Z\n NOP\n CALL F\n SLEEP\nF: RET\n",
        );
        let cycles: Vec<u32> = (0..10).map(|_| s.step().unwrap()).collect();
        assert_eq!(cycles, [1, 1, 2, 1, 2, 1, 2, 2, 2, 1]);
        assert!(s.sleeping());
    }

    #[test]
    fn arithmetic_flags() {
        let mut s = sim(
            " MOVL 0x80\n MOVA SFR_DATA_REG0\n ADD SFR_DATA_REG0, A\n MOVA SFR_DATA_REG1\n MOVL 5\n CMPL 4\n SLEEP\n",
        );
        s.run(4).unwrap();
        s.run_until(100, Sim::sleeping).unwrap();
        assert_eq!(s.peek(0x21), 0);
        // 4 - 5 borrows: C set, Z clear.
        assert_eq!(s.peek(sfr::STATUS_REG) & 0b101, 0b001);
        let mut s = sim(" MOVL 3\n SUBL 3\n SLEEP\n");
        s.run_until(100, Sim::sleeping).unwrap();
        assert_eq!((s.a(), s.peek(sfr::STATUS_REG) & 0b101), (0, 0b100));
        let mut s = sim(
            " BS SFR_STATUS_REG, SB_FLAG_C\n MOVL 0x81\n MOVA SFR_DATA_REG0\n RCL SFR_DATA_REG0\n RCR SFR_DATA_REG0, A\n SLEEP\n",
        );
        s.run_until(100, Sim::sleeping).unwrap();
        assert_eq!((s.peek(0x20), s.a()), (0x03, 0x81));
        assert!(s.peek(sfr::STATUS_REG) & 1 == 1);
    }

    #[test]
    fn indirect_addressing_and_rdcode() {
        let mut s = sim(
            " MOVIA SFR_DATA_REG4\n MOVA2P 0x11\n MOV SFR_INDIR_PORT2, A\n MOVL 0x22\n MOVA SFR_INDIR_PORT2\n MOVIP 0x40\n MOVL 0\n RDCODE\n MOVA SFR_DATA_REG0\n SLEEP\n ORG 0x40\n DW 0xBEEF\n",
        );
        s.run_until(200, Sim::sleeping).unwrap();
        assert_eq!(s.peek(0x24), 0x11);
        assert_eq!(s.peek(0x25), 0x22);
        assert_eq!(s.peek(sfr::INDIR_ADDR2), 0x26);
        assert_eq!((s.peek(0x20), s.peek(sfr::INDIR_ADDR)), (0xef, 0xbe));
    }

    #[test]
    fn mailbox_handshake_and_interrupt() {
        let mut s = sim(
            "LOOP: WAITB WB_DATA_MW_SR_1\n MOV SFR_CTRL_WR, A\n ADDL 1\n MOVA SFR_CTRL_RD\n BS SFR_SYS_CFG, SB_INT_REQ\n WAITB WB_DATA_SW_MR_0\n BC SFR_SYS_CFG, SB_INT_REQ\n JMP LOOP\n",
        );
        s.run(50).unwrap();
        assert!(s.waiting() && !s.irq());
        s.host_write(sfr::CTRL_WR, 41);
        assert_ne!(s.host_read(sfr::SYS_CFG) & 1 << sys::DATA_MW_SR, 0);
        s.run_until(50, Sim::irq).unwrap().unwrap();
        assert_eq!(s.host_read(sfr::SYS_CFG) & 0xe0, 0xc0);
        assert_eq!(s.host_read(sfr::CTRL_RD), 42);
        s.run_until(50, |s| !s.irq()).unwrap().unwrap();
        assert_eq!(s.host_read(sfr::SYS_CFG) & 0xe0, 0);
    }

    #[test]
    fn pins_edges_and_level_wake() {
        let mut s = sim(
            " BS SFR_PORT_DIR, SB_PORT_DIR1\n WAITB WB_PORT_I0_RISE\n BS SFR_PORT_IO, SB_PORT_OUT1\n WAITB WB_PORT_I0_FALL\n BC SFR_PORT_IO, SB_PORT_OUT1\n BC SFR_PORT_IO, SB_PORT_OUT0\n BS SFR_TIMER_CTRL, SB_EN_LEVEL0\n SLEEP\n BS SFR_PORT_IO, SB_PORT_OUT1\n SLEEP\n",
        );
        s.run(20).unwrap();
        assert_eq!(s.driven(1), Some(false));
        s.set_external(0, External::High);
        s.run(5).unwrap();
        assert!(s.level(1));
        s.set_external(0, External::Low);
        s.run(20).unwrap();
        assert!(!s.level(1) && s.sleeping());
        s.set_external(0, External::High);
        s.run(5).unwrap();
        assert!(s.level(1));
        // The host owns the pin while IO_EN is clear.
        s.host_write(sfr::SYS_CFG, 1);
        assert_eq!(s.driven(1), None);
    }

    /// As a CH32X035 did it on 2026-12-26.
    #[test]
    fn a_rise_of_an_input_sets_out0() {
        let mut s = sim("STAY: JMP STAY");
        let port = |s: &mut Sim| s.host_read(sfr::PORT_IO);
        s.run(10).unwrap();
        assert_eq!(port(&mut s), 0);
        s.set_external(0, External::High);
        s.set_external(1, External::High);
        s.run(10).unwrap();
        assert_eq!(port(&mut s), 0x39);
        s.set_external(0, External::Low);
        s.set_external(1, External::Low);
        s.run(10).unwrap();
        assert_eq!(port(&mut s), 0x05);
    }

    #[test]
    fn the_host_turns_on_the_pull_up_of_an_input() {
        let level = |source| {
            let mut s = sim(source);
            s.run(400).unwrap();
            let before = s.level(1);
            s.run(200).unwrap();
            (before, s.level(1))
        };
        let up = " BS SFR_PORT_DIR, SB_PORT_PU1\nSTAY: JMP STAY";
        assert_eq!(level(up), (false, true));
        let output =
            " BS SFR_PORT_DIR, SB_PORT_PU1\n BS SFR_PORT_DIR, SB_PORT_DIR1\nSTAY: JMP STAY";
        assert_eq!(level(output), (false, false));
    }

    #[test]
    fn timer_pwm_and_divided_output() {
        // PWM mode, 1x clock, compare 191: high for 64 of every 256 clocks.
        let mut s = sim(
            " MOVL 191\n MOVA SFR_TMR0_INIT\n BS SFR_PORT_DIR, SB_PORT_DIR0\n MOVL 0b00111111\n MOVA SFR_TIMER_CTRL\n SLEEP\n",
        );
        s.run(300).unwrap();
        let high = (0..2560).filter(|_| {
            s.clock();
            s.level(0)
        });
        assert_eq!(high.count(), 640);
        // Timer mode, 1x, reload 0xF6: CYCLE every 10 clocks, IO0 period 20.
        let mut s = sim(
            " MOVL 0xF6\n MOVA SFR_TMR0_INIT\n BS SFR_PORT_DIR, SB_PORT_DIR0\n MOVL 0b00110111\n MOVA SFR_TIMER_CTRL\n SLEEP\n",
        );
        s.run(100).unwrap();
        let mut edges = Vec::new();
        let mut last = s.level(0);
        for n in 0..100 {
            s.clock();
            if s.level(0) != last {
                last = s.level(0);
                edges.push(n);
            }
        }
        assert!(edges.windows(2).all(|w| w[1] - w[0] == 10), "{edges:?}");
    }

    #[test]
    fn waitb_timeout_resets_the_core() {
        let mut s = sim(
            " INC SFR_DATA_REG0\n BS SFR_STATUS_REG, SB_GP_BIT_X\n MOVL 0xF0\n MOVA SFR_TMR0_INIT\n MOVA SFR_TMR0_COUNT\n MOVL 7\n MOVA SFR_TIMER_CTRL\n BS SFR_STATUS_REG, SB_EN_TOUT_RST\n WAITB WB_DATA_MW_SR_1\n",
        );
        s.run(40).unwrap();
        // Counted 0xF0..0xFF during WAITB, reset, then started again.
        assert!(s.pc() < 10 || s.peek(0x20) == 1);
        assert_ne!(s.peek(sfr::STATUS_REG) & 2, 0, "GP bit X survives reset");
        assert_eq!(
            s.host_read(sfr::TIMER_CTRL) & 0x10,
            0x10,
            "host sees GP X at bit 4"
        );
    }

    #[test]
    fn pwm_codec_encodes_bits() {
        // Period 56 clocks; send 1 then 0, then stop.
        let mut s = sim(
            " BS SFR_PORT_DIR, SB_PORT_DIR0\n BS SFR_BIT_CONFIG, SB_BIT_TX_EN\n MOVL 0x80 | 56\n MOVA SFR_BIT_CYCLE\n BC SFR_BIT_CYCLE, SB_BIT_TX_O0\n WAITB WB_PORT_I0_RISE\n WAITB WB_PORT_I0_RISE\n CLR SFR_BIT_CYCLE\n SLEEP\n",
        );
        let mut highs = Vec::new();
        let mut run = 0;
        for _ in 0..400 {
            s.clock();
            if s.level(0) {
                run += 1;
            } else if run > 0 {
                highs.push(run);
                run = 0;
            }
        }
        assert_eq!(&highs[..2], &[42, 14]);
    }

    #[test]
    fn faults_stop_the_core() {
        let mut s = sim("F: CALL F\n");
        let fault = s.run(100).unwrap_err();
        assert_eq!(fault, Fault::StackOverflow { pc: 1 });
        let mut s = sim(" RET\n");
        assert_eq!(s.run(10), Err(Fault::StackUnderflow { pc: 1 }));
        let mut s = sim(" DW 0x0040\n");
        assert_eq!(s.run(10), Err(Fault::Undefined { pc: 1, word: 0x40 }));
    }

    #[test]
    fn sram_belongs_to_the_pioc_while_clocked() {
        let mut s = Sim::new();
        assert!(s.load(0, &[0; 4]).is_ok());
        s.host_write(sfr::SYS_CFG, 1);
        assert_eq!(s.load(0, &[0]), Err(HostError::SramOwnedByPioc));
        s.host_write(sfr::SYS_CFG, 2);
        assert_eq!(s.load(2040, &[0; 9]), Err(HostError::TooLarge));
    }

    #[test]
    fn reset_holds_the_core_and_clears_registers() {
        let mut s = sim(" MOVL 9\n MOVA SFR_DATA_REG3\n SLEEP\n");
        s.run(10).unwrap();
        assert_eq!(s.peek(0x23), 9);
        s.host_write(sfr::SYS_CFG, 3);
        assert_eq!(s.peek(0x23), 0);
        s.host_write(sfr::DATA_REG0, 5);
        assert_eq!(s.peek(0x20), 0, "writes are ignored in reset");
        s.run(10).unwrap();
        assert_eq!(s.pc(), 0);
    }
}
