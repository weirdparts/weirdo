//! A debugger that lives in the program. The IDE stops and steps the program
//! and reads its memory over the program's own USB serial port.
//!
//! A debug build is a normal build with `weird_debug_entry` as the trap entry
//! and `weird_debug_ready` as the function to call when USB is up. Both are
//! linker symbols, so other builds hold none of this module.
//!
//! The processor has eight triggers that stop it before an instruction or a
//! store. Six belong to the IDE. The other two step: one waits at the next
//! instruction, the second where a load-reserved sequence can branch to.
//!
//! Requests are application strings such as `ESC _ D q ESC \`, like those of
//! [`crate::capture`]. The USB driver passes them here from its interrupt, or
//! from the loop in [`halt`] while the program is stopped.
#![cfg_attr(not(target_arch = "riscv32"), allow(dead_code))]

use crate::capture::{Reader, Writer};

/// Changes with the requests and answers below.
const VERSION: u8 = b'1';
/// Triggers for the IDE's breakpoints.
const BREAKPOINTS: usize = 6;
/// Words in one answer, eight digits each.
const MOST: u32 = 6;
/// Address ranges in one request to step.
const RANGES: usize = 5;

/// What the trap entry saves. `x[0]` is unused.
#[repr(C)]
pub(crate) struct Frame {
    x: [u32; 32],
    pc: u32,
    status: u32,
}

const SP: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Breakpoint {
    None,
    /// Stop before the instruction at this address.
    Code(u32),
    /// Stop after a store changes the word at this address.
    Data(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Reason {
    /// Waiting for the IDE before the program starts.
    Start = b'e',
    Breakpoint = b'b',
    Changed = b'w',
    Step = b's',
    Pause = b'p',
    Fault = b'f',
}

/// How to go on after a stop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Go {
    /// Run to a breakpoint.
    Run,
    /// Execute one instruction.
    Instruction,
    /// Leave `ranges`. `over` runs the functions called from there at full speed.
    Leave { over: bool },
    /// Reach an address with the stack at least this high.
    Until { address: u32, sp: u32 },
}

struct Debugger {
    attached: bool,
    halted: bool,
    /// Counts stops, so the IDE can tell a new one.
    stops: u8,
    reason: Reason,
    detail: [u32; 2],
    /// Registers of the stopped program.
    frame: *mut Frame,
    breakpoints: [Breakpoint; BREAKPOINTS],
    ranges: [(u32, u32); RANGES],
    /// What to do next, from the IDE.
    request: Option<Go>,
    pause: bool,

    go: Go,
    /// The step triggers wait for the end of one instruction.
    single: bool,
    /// Where a function called from `ranges` returns to, and its stack.
    call: Option<(u32, u32)>,
    /// A store to this breakpoint's word is under way, and the word before it.
    store: Option<(usize, u32)>,
    waiting: [u32; 2],
    /// Interrupts that have not returned, now and when the step began.
    depth: u32,
    depth_at_step: u32,
    steps: u8,
    /// The monitor accesses memory that may not exist.
    probing: bool,
    fault: bool,
}

impl Debugger {
    const fn new() -> Self {
        Self {
            attached: false,
            halted: false,
            stops: 0,
            reason: Reason::Start,
            detail: [0; 2],
            frame: core::ptr::null_mut(),
            breakpoints: [Breakpoint::None; BREAKPOINTS],
            ranges: [(0, 0); RANGES],
            request: None,
            pause: false,
            go: Go::Run,
            single: false,
            call: None,
            store: None,
            waiting: [0; 2],
            depth: 0,
            depth_at_step: 0,
            steps: 0,
            probing: false,
            fault: false,
        }
    }
}

/// The processor's triggers and memory.
trait Machine {
    /// Stop at an address, or never. The last two triggers step.
    fn trigger(&mut self, index: usize, at: Breakpoint);
    fn read(&mut self, address: u32) -> Option<u32>;
    fn write(&mut self, address: u32, value: u32) -> bool;

    /// The two or four bytes of the instruction at `at`.
    fn instruction(&mut self, at: u32) -> u32 {
        let mut half = |at: u32| self.read(at & !3).unwrap_or(0) >> (8 * (at & 2)) & 0xffff;
        let low = half(at);
        if low & 3 == 3 {
            low | half(at + 2) << 16
        } else {
            low
        }
    }
}

fn size(instruction: u32) -> u32 {
    if instruction & 3 == 3 { 4 } else { 2 }
}

fn is_break(instruction: u32) -> bool {
    matches!(instruction, 0x0010_0073 | 0x9002)
}

/// `value` with its lowest `bits` bits as a signed number.
fn signed(value: u32, bits: u32) -> u32 {
    ((value << (32 - bits)) as i32 >> (32 - bits)) as u32
}

/// `width` bits of `value` from bit `from`, moved to bit `to`.
fn field(value: u32, from: u32, width: u32, to: u32) -> u32 {
    (value >> from & ((1 << width) - 1)) << to
}

fn branch(i: u32) -> u32 {
    signed(
        field(i, 31, 1, 12) | field(i, 7, 1, 11) | field(i, 25, 6, 5) | field(i, 8, 4, 1),
        13,
    )
}

fn short_branch(i: u32) -> u32 {
    signed(
        field(i, 12, 1, 8)
            | field(i, 10, 2, 3)
            | field(i, 5, 2, 6)
            | field(i, 3, 2, 1)
            | field(i, 2, 1, 5),
        9,
    )
}

/// Where the program is after `instruction`, and whether it is a call.
fn next(pc: u32, instruction: u32, x: &[u32; 32]) -> (u32, bool) {
    let i = instruction;
    let after = pc.wrapping_add(size(i));
    let register = |from: u32| x[(i >> from & 31) as usize];
    let links = |from: u32| matches!(i >> from & 31, 1 | 5);
    if i & 3 == 3 {
        return match i & 0x7f {
            0x6f => {
                let offset = field(i, 31, 1, 20)
                    | field(i, 12, 8, 12)
                    | field(i, 20, 1, 11)
                    | field(i, 21, 10, 1);
                (pc.wrapping_add(signed(offset, 21)), links(7))
            }
            0x67 => (
                register(15).wrapping_add(signed(i >> 20, 12)) & !1,
                links(7),
            ),
            0x63 => {
                let (a, b) = (register(15), register(20));
                let taken = match i >> 12 & 7 {
                    0 => a == b,
                    1 => a != b,
                    4 => (a as i32) < b as i32,
                    5 => (a as i32) >= b as i32,
                    6 => a < b,
                    _ => a >= b,
                };
                (
                    if taken {
                        pc.wrapping_add(branch(i))
                    } else {
                        after
                    },
                    false,
                )
            }
            _ => (after, false),
        };
    }
    match (i & 3, i >> 13 & 7) {
        // c.jal and c.j
        (1, kind @ (1 | 5)) => {
            let offset = field(i, 12, 1, 11)
                | field(i, 11, 1, 4)
                | field(i, 9, 2, 8)
                | field(i, 8, 1, 10)
                | field(i, 7, 1, 6)
                | field(i, 6, 1, 7)
                | field(i, 3, 3, 1)
                | field(i, 2, 1, 5);
            (pc.wrapping_add(signed(offset, 12)), kind == 1)
        }
        // c.beqz and c.bnez
        (1, kind @ (6 | 7)) => {
            let zero = x[(8 + (i >> 7 & 7)) as usize] == 0;
            let taken = zero == (kind == 6);
            (
                if taken {
                    pc.wrapping_add(short_branch(i))
                } else {
                    after
                },
                false,
            )
        }
        // c.jr and c.jalr
        (2, 4) if i >> 2 & 31 == 0 && i >> 7 & 31 != 0 => (register(7) & !1, i >> 12 & 1 == 1),
        _ => (after, false),
    }
}

/// Where a load-reserved sequence that starts at `pc` can end. A trap inside
/// it would make its store fail, so it runs as one step.
fn sequence(machine: &mut impl Machine, pc: u32) -> Option<[u32; 2]> {
    let mut at = pc;
    let first = machine.instruction(at);
    if first & 0xf800_707f != 0x1000_202f {
        return None;
    }
    let mut out = None;
    for _ in 0..16 {
        let i = machine.instruction(at);
        let after = at.wrapping_add(size(i));
        if i & 0xf800_707f == 0x1800_202f {
            return Some([after, out.unwrap_or(after)]);
        }
        let target = match i & 0x7f {
            0x63 => Some(at.wrapping_add(branch(i))),
            _ if i & 3 == 1 && i >> 14 & 3 == 3 => Some(at.wrapping_add(short_branch(i))),
            _ => None,
        };
        if let Some(target) = target
            && target > after
        {
            out = Some(target);
        }
        at = after;
    }
    None
}

impl Debugger {
    fn arm(&self, machine: &mut impl Machine, on: bool) {
        for (index, at) in self.breakpoints.iter().enumerate() {
            machine.trigger(index, if on { *at } else { Breakpoint::None });
        }
    }

    fn wait(&mut self, machine: &mut impl Machine, at: [u32; 2]) {
        self.waiting = at;
        self.depth_at_step = self.depth;
        machine.trigger(BREAKPOINTS, Breakpoint::Code(at[0]));
        machine.trigger(
            BREAKPOINTS + 1,
            if at[1] == at[0] {
                Breakpoint::None
            } else {
                Breakpoint::Code(at[1])
            },
        );
    }

    fn stop_waiting(&mut self, machine: &mut impl Machine) {
        self.waiting = [0; 2];
        machine.trigger(BREAKPOINTS, Breakpoint::None);
        machine.trigger(BREAKPOINTS + 1, Breakpoint::None);
    }

    /// Let the program execute one instruction, with no other breakpoints.
    fn single(&mut self, machine: &mut impl Machine, frame: &Frame) {
        if !self.single {
            self.single = true;
            self.arm(machine, false);
        }
        let at = sequence(machine, frame.pc).unwrap_or_else(|| {
            let i = machine.instruction(frame.pc);
            let (to, call) = next(frame.pc, i, &frame.x);
            if call && self.call.is_none() && matches!(self.go, Go::Leave { over: true }) {
                self.call = Some((frame.pc.wrapping_add(size(i)), frame.x[SP]));
            }
            [to; 2]
        });
        self.wait(machine, at);
    }

    /// Run at full speed to a breakpoint, or to `until` as well.
    fn run(&mut self, machine: &mut impl Machine, until: Option<u32>) {
        self.single = false;
        match until {
            Some(address) => self.wait(machine, [address; 2]),
            None => self.stop_waiting(machine),
        }
        self.arm(machine, true);
    }

    fn breakpoint_at(&self, pc: u32) -> bool {
        self.breakpoints.contains(&Breakpoint::Code(pc))
    }

    /// Go on after a stop at `frame`. Some reasons end the step at once.
    fn start(&mut self, machine: &mut impl Machine, frame: &mut Frame, go: Go) {
        self.go = go;
        self.call = None;
        self.store = None;
        self.single = false;
        let i = machine.instruction(frame.pc);
        if is_break(i) {
            // It has done its work. Executing it would stop here again.
            frame.pc += size(i);
        }
        self.single(machine, frame);
    }

    /// One instruction is done, or the called function returned.
    fn stepped(&mut self, machine: &mut impl Machine, frame: &Frame) -> Option<Reason> {
        if let Some((index, before)) = self.store.take()
            && let Breakpoint::Data(address) = self.breakpoints[index]
            && machine.read(address & !3) != Some(before)
        {
            self.detail = [address, before];
            return Some(Reason::Changed);
        }
        let pc = frame.pc;
        match self.go {
            Go::Run if self.breakpoint_at(pc) => Some(Reason::Breakpoint),
            Go::Run => {
                self.run(machine, None);
                None
            }
            Go::Instruction => Some(Reason::Step),
            Go::Until { address, sp } => {
                if pc == address && frame.x[SP] >= sp {
                    return Some(Reason::Step);
                }
                if self.breakpoint_at(pc) {
                    return Some(Reason::Breakpoint);
                }
                self.run(machine, Some(address));
                None
            }
            Go::Leave { .. } => {
                if let Some((address, sp)) = self.call {
                    if pc != address || frame.x[SP] < sp {
                        if self.breakpoint_at(pc) {
                            return Some(Reason::Breakpoint);
                        }
                        self.run(machine, Some(address));
                        return None;
                    }
                    self.call = None;
                }
                if !self
                    .ranges
                    .iter()
                    .any(|(from, to)| (*from..*to).contains(&pc))
                {
                    return Some(if self.breakpoint_at(pc) {
                        Reason::Breakpoint
                    } else {
                        Reason::Step
                    });
                }
                self.single(machine, frame);
                None
            }
        }
    }

    /// The processor stopped at a trigger or an `ebreak`. Returns why the
    /// program stops here, if it does. `busy` says that it cannot.
    fn triggered(
        &mut self,
        machine: &mut impl Machine,
        frame: &mut Frame,
        busy: bool,
    ) -> Option<Reason> {
        let pc = frame.pc;
        if self.waiting.contains(&pc) && self.waiting[0] != 0 {
            if self.depth != self.depth_at_step {
                // An interrupt runs the same code. Wait again when it returns.
                machine.trigger(BREAKPOINTS, Breakpoint::None);
                machine.trigger(BREAKPOINTS + 1, Breakpoint::None);
                return None;
            }
            // A function that calls itself comes by here before it returns.
            let sp = match (self.go, self.call) {
                (Go::Leave { .. }, Some((_, sp))) => sp,
                (Go::Until { sp, .. }, _) => sp,
                _ => 0,
            };
            if !self.single && frame.x[SP] < sp {
                self.single(machine, frame);
                return None;
            }
            if busy {
                if self.go == Go::Run && !self.breakpoint_at(pc) {
                    self.run(machine, None);
                } else {
                    self.single(machine, frame);
                }
                return None;
            }
            return self.stepped(machine, frame);
        }
        let i = machine.instruction(pc);
        if is_break(i) {
            return Some(if self.attached && self.stops == 0 {
                Reason::Start
            } else {
                Reason::Breakpoint
            });
        }
        if self.breakpoint_at(pc) {
            if !busy {
                return Some(Reason::Breakpoint);
            }
        } else if let Some((index, address)) = self.stored(i, &frame.x) {
            self.store = machine.read(address & !3).map(|before| (index, before));
        }
        self.single(machine, frame);
        None
    }

    /// The data breakpoint that the store instruction `i` is for.
    fn stored(&self, i: u32, x: &[u32; 32]) -> Option<(usize, u32)> {
        let address = match (i & 3, i >> 13 & 7) {
            (3, _) if i & 0x7f == 0x23 => {
                x[(i >> 15 & 31) as usize].wrapping_add(signed(i >> 25 << 5 | i >> 7 & 31, 12))
            }
            (3, _) if i & 0x7f == 0x2f => x[(i >> 15 & 31) as usize],
            (0, 6) => x[(8 + (i >> 7 & 7)) as usize]
                .wrapping_add(field(i, 10, 3, 3) | field(i, 6, 1, 2) | field(i, 5, 1, 6)),
            (2, 6) => x[SP].wrapping_add(field(i, 9, 4, 2) | field(i, 7, 2, 6)),
            _ => return None,
        };
        self.breakpoints
            .iter()
            .enumerate()
            .find_map(|(index, at)| match at {
                Breakpoint::Data(to) if to & !3 == address & !3 => Some((index, *to)),
                _ => None,
            })
    }

    /// Answer `body` in `out`. `?` stands for a request that isn't one of these.
    ///
    /// - `q`: the version, `r`unning or `h`alted, the number of the stop, its
    ///   reason, the pc and two details.
    /// - `m`, an address and a count: words of memory. `x` where there is none.
    /// - `u`, an address and a word: write it.
    /// - `g` and a register in two digits: registers from there. The pc is 32.
    /// - `b`, a slot, then `c` or `d` and an address, or nothing to clear it.
    /// - `c`, the stop's number, and how to go on: nothing to run, `i` for one
    ///   instruction, `u` with an address and a stack pointer, `o` or `n` to
    ///   leave ranges and run called functions or enter them. Ranges are an
    ///   address, then pairs of offsets in four digits.
    /// - `p`: pause.
    fn answer(&mut self, machine: &mut impl Machine, body: &[u8], out: &mut Writer) -> Option<()> {
        let (kind, digits) = body.split_first()?;
        let mut rest = Reader(digits);
        out.bytes(&[*kind]);
        match kind {
            b'q' => {
                self.attached = true;
                out.bytes(&[VERSION, if self.halted { b'h' } else { b'r' }]);
                out.digits(self.stops.into(), 2);
                out.bytes(&[self.reason as u8]);
                if self.halted {
                    // SAFETY: the frame is on the stack of `halt` until it returns.
                    out.number(unsafe { (*self.frame).pc });
                    out.number(self.detail[0]);
                    out.number(self.detail[1]);
                }
            }
            b'm' => {
                out.bytes(digits.get(..8)?);
                let from = rest.number(8)? & !3;
                for word in 0..rest.number(1)?.min(MOST) {
                    match machine.read(from.wrapping_add(4 * word)) {
                        Some(value) => out.number(value),
                        None => {
                            out.bytes(b"x");
                            break;
                        }
                    }
                }
            }
            b'u' => {
                out.bytes(digits.get(..8)?);
                let to = rest.number(8)?;
                if !machine.write(to & !3, rest.number(8)?) {
                    out.bytes(b"x");
                }
            }
            b'g' => {
                out.bytes(digits.get(..2)?);
                let from = rest.number(2)? as usize;
                if !self.halted {
                    return None;
                }
                // SAFETY: as above.
                let frame = unsafe { &*self.frame };
                for index in from..(from + MOST as usize).min(33) {
                    out.number(*frame.x.get(index).unwrap_or(&frame.pc));
                }
            }
            b'b' => {
                out.bytes(digits.get(..1)?);
                let slot = rest.number(1)? as usize;
                let at = match rest.0.split_first() {
                    None => Breakpoint::None,
                    Some((kind, address)) => {
                        rest = Reader(address);
                        let address = rest.number(8)?;
                        match kind {
                            b'c' => Breakpoint::Code(address),
                            b'd' => Breakpoint::Data(address),
                            _ => return None,
                        }
                    }
                };
                *self.breakpoints.get_mut(slot)? = at;
                if !self.halted && !self.single {
                    machine.trigger(slot, at);
                }
            }
            b'c' => {
                out.bytes(digits.get(..2)?);
                let stop = rest.number(2)?;
                let go = match rest.0.split_first() {
                    None => Go::Run,
                    Some((b'i', _)) => Go::Instruction,
                    Some((b'u', at)) => {
                        rest = Reader(at);
                        Go::Until {
                            address: rest.number(8)?,
                            sp: rest.number(8)?,
                        }
                    }
                    Some((kind @ (b'o' | b'n'), at)) => {
                        rest = Reader(at);
                        let base = rest.number(8)?;
                        self.ranges = [(0, 0); RANGES];
                        for range in &mut self.ranges {
                            if rest.0.is_empty() {
                                break;
                            }
                            *range = (base + rest.number(4)?, base + rest.number(4)?);
                        }
                        Go::Leave {
                            over: *kind == b'o',
                        }
                    }
                    _ => return None,
                };
                // The IDE asks again when an answer is late. Go on only once.
                if self.halted && stop == u32::from(self.stops) {
                    self.request = Some(go);
                }
            }
            b'p' => self.pause = !self.halted,
            _ => return None,
        }
        Some(())
    }
}

#[cfg(target_arch = "riscv32")]
mod target {
    use super::*;
    use crate::{capture, fabric, irq, usb};
    use core::ptr::addr_of_mut;

    // In a section of its own, so that builds without the debugger drop it.
    #[unsafe(link_section = ".data.weird_debugger")]
    static mut DEBUGGER: Debugger = Debugger::new();

    core::arch::global_asm!(
        r#"
    .section .text.weird_debug_entry, "ax", @progbits
    .globl weird_debug_entry
    .type weird_debug_entry, @function
    .align 2
weird_debug_entry:
    addi sp, sp, -144
    sw x1, 4(sp)
    .irp n, 3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    sw x\n, 4*\n(sp)
    .endr
    addi t0, sp, 144
    sw t0, 8(sp)
    csrr t0, mepc
    sw t0, 128(sp)
    csrr t0, mstatus
    sw t0, 132(sp)
    mv a0, sp
    csrr a1, mcause
    csrr a2, mtval
    call {trap}
    lw t0, 128(sp)
    csrw mepc, t0
    lw t0, 132(sp)
    csrw mstatus, t0
    lw x1, 4(sp)
    .irp n, 3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    lw x\n, 4*\n(sp)
    .endr
    addi sp, sp, 144
    mret

    .section .text.weird_debug_ready, "ax", @progbits
    .globl weird_debug_ready
    .type weird_debug_ready, @function
weird_debug_ready:
    tail {ready}
    .text
"#,
        trap = sym trap,
        ready = sym ready,
    );

    struct Chip;

    macro_rules! csr {
        ($name:literal, $value:expr) => {
            // SAFETY: a trigger register, which only the debugger uses.
            unsafe {
                core::arch::asm!(concat!("csrw ", $name, ", {0}"), in(reg) $value, options(nomem, nostack))
            }
        };
    }

    impl Machine for Chip {
        fn trigger(&mut self, index: usize, at: Breakpoint) {
            // An address match in machine mode that raises a breakpoint
            // exception, for execution or for a store.
            const MATCH: u32 = 0x2000_0040;
            const WORD: u32 = 1 << 7;
            let (control, address) = match at {
                Breakpoint::None => (0, 0),
                Breakpoint::Code(address) => (MATCH | 4, address),
                // The lowest bits say which size of region to match.
                Breakpoint::Data(address) => (MATCH | WORD | 2, address & !3 | 1),
            };
            csr!("0x7a0", index);
            csr!("0x7a1", 0);
            csr!("0x7a2", address);
            csr!("0x7a1", control);
        }
        fn read(&mut self, address: u32) -> Option<u32> {
            probe(|| {
                // SAFETY: a fault in here skips the load.
                unsafe {
                    let value: u32;
                    core::arch::asm!("li {0}, 0", "lw {0}, 0({1})", out(reg) value, in(reg) address, options(nostack));
                    value
                }
            })
        }
        fn write(&mut self, address: u32, value: u32) -> bool {
            probe(|| {
                // SAFETY: a fault in here skips the store. The IDE asked for it.
                unsafe { core::arch::asm!("sw {0}, 0({1})", in(reg) value, in(reg) address, options(nostack)) }
            })
            .is_some()
        }
    }

    fn probe<T>(access: impl FnOnce() -> T) -> Option<T> {
        // SAFETY: `trap` reads and sets these two flags when `access` faults.
        // They are never held in a reference across it.
        unsafe {
            let probing = addr_of_mut!(DEBUGGER.probing);
            let fault = addr_of_mut!(DEBUGGER.fault);
            fault.write_volatile(false);
            probing.write_volatile(true);
            let value = access();
            probing.write_volatile(false);
            (!fault.read_volatile()).then_some(value)
        }
    }

    fn cycles() -> u32 {
        let value;
        // SAFETY: reads the cycle counter.
        unsafe { core::arch::asm!("csrr {0}, mcycle", out(reg) value, options(nomem, nostack)) };
        value
    }

    /// Called by the USB driver when the port can be used. Gives the IDE the
    /// time to set breakpoints before the program starts.
    extern "C" fn ready() {
        usb::set_debugger(answer);
        // SAFETY: the interrupt handler changes this.
        let attached = || unsafe { addr_of_mut!(DEBUGGER.attached).read_volatile() };
        // At 20 MHz this is about 2 seconds, and a minute with a computer. Its
        // user may have to choose the port first.
        const TICK: u32 = 1_000_000;
        let mut left = 40u32;
        let mut configured = false;
        while left > 0 && !attached() {
            let start = cycles();
            while cycles().wrapping_sub(start) < TICK {}
            if !configured && usb::is_configured() {
                configured = true;
                left = 1200;
            }
            left -= 1;
        }
        if attached() {
            // SAFETY: stops in `trap`, which steps over the instruction.
            unsafe { core::arch::asm!("ebreak") };
        }
    }

    /// The USB driver got a packet that starts like one of ours.
    unsafe fn answer(request: &[u8], reply: &mut [u8]) -> usize {
        capture::reply(request, reply, |body, out| {
            // SAFETY: called with interrupts off, by the driver's handler or by
            // `halt`, which hold no reference to the debugger meanwhile.
            unsafe { (*addr_of_mut!(DEBUGGER)).answer(&mut Chip, body, out) }
        })
    }

    /// Serve the IDE until it lets the program go on.
    fn halt(frame: &mut Frame, reason: Reason) {
        let debugger = addr_of_mut!(DEBUGGER);
        // SAFETY: one hart, in a trap with interrupts off. `usb::service` runs
        // `answer`, so no reference to the debugger is held across it.
        unsafe {
            {
                let d = &mut *debugger;
                d.stop_waiting(&mut Chip);
                d.arm(&mut Chip, false);
                d.single = false;
                d.reason = reason;
                d.frame = frame;
                d.stops = d.stops.wrapping_add(1);
                d.request = None;
                d.pause = false;
                d.halted = true;
            }
            let go = loop {
                let open = usb::service();
                let d = &mut *debugger;
                if let Some(go) = d.request.take() {
                    break Some(go);
                }
                // Without the IDE, only a program that cannot go on stays.
                if d.attached && !open && reason != Reason::Fault {
                    break None;
                }
            };
            let d = &mut *debugger;
            d.halted = false;
            if go.is_none() {
                d.breakpoints = [Breakpoint::None; BREAKPOINTS];
            }
            d.start(&mut Chip, frame, go.unwrap_or(Go::Run));
        }
    }

    extern "C" fn trap(frame: &mut Frame, cause: u32, value: u32) {
        let debugger = addr_of_mut!(DEBUGGER);
        // SAFETY: one hart with interrupts off. Handlers and `halt` can run
        // code that uses the debugger, so references end before they start.
        unsafe {
            if cause >> 31 != 0 {
                (*debugger).depth += 1;
                let known = fabric::dispatch(cause) || irq::dispatch(cause);
                (*debugger).depth -= 1;
                let d = &mut *debugger;
                if !known {
                    d.detail = [cause, value];
                    return halt(frame, Reason::Fault);
                }
                if d.waiting[0] != 0 && d.depth == d.depth_at_step {
                    let waiting = d.waiting;
                    d.wait(&mut Chip, waiting);
                }
                if d.pause && !d.halted && d.depth == 0 {
                    halt(frame, Reason::Pause);
                }
                return;
            }
            let d = &mut *debugger;
            if core::ptr::read_volatile(&raw const d.probing) {
                core::ptr::write_volatile(&raw mut d.fault, true);
                // `lw` and `sw` may be compressed.
                let half = (frame.pc as *const u16).read();
                frame.pc += size(half.into());
                return;
            }
            if cause != 3 {
                d.detail = [cause, value];
                return halt(frame, Reason::Fault);
            }
            // The USB driver works with interrupts off, and the IDE needs it.
            // Such code runs to its end, except in an interrupt's handler.
            let busy = frame.status & 1 << 7 == 0 && d.depth == 0;
            if let Some(reason) = d.triggered(&mut Chip, frame, busy) {
                return halt(frame, reason);
            }
            // A long step can be paused.
            d.steps = d.steps.wrapping_add(1);
            if d.single && d.steps == 0 && !busy {
                usb::service();
                if (*debugger).pause {
                    halt(frame, Reason::Pause);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{borrow::ToOwned, collections::BTreeMap, format, string::String, vec, vec::Vec};

    #[derive(Default)]
    struct Fake {
        memory: BTreeMap<u32, u32>,
        triggers: BTreeMap<usize, Breakpoint>,
    }
    impl Machine for Fake {
        fn trigger(&mut self, index: usize, at: Breakpoint) {
            self.triggers.insert(index, at);
        }
        fn read(&mut self, address: u32) -> Option<u32> {
            self.memory.get(&address).copied()
        }
        fn write(&mut self, address: u32, value: u32) -> bool {
            self.memory.insert(address, value).is_some()
        }
    }
    impl Fake {
        /// A program in 16-bit parcels.
        fn program(at: u32, parcels: &[u16]) -> Self {
            let mut fake = Self::default();
            for (n, pair) in parcels.chunks(2).enumerate() {
                let high = pair.get(1).copied().unwrap_or(0);
                fake.memory.insert(
                    at + 4 * n as u32,
                    u32::from(high) << 16 | u32::from(pair[0]),
                );
            }
            fake
        }
        /// Where the processor would stop.
        fn stops(&self) -> Vec<u32> {
            let mut at: Vec<_> = self
                .triggers
                .values()
                .filter_map(|t| match t {
                    Breakpoint::Code(a) => Some(*a),
                    _ => None,
                })
                .collect();
            at.sort();
            at
        }
    }

    fn frame(pc: u32) -> Frame {
        let mut x = [0; 32];
        x[SP] = 0x2001_0000;
        Frame { x, pc, status: 0 }
    }

    #[test]
    fn finds_the_next_instruction() {
        let mut x = [0; 32];
        x[1] = 0x8000_0101;
        x[10] = 5;
        x[11] = u32::MAX;
        for (i, to, call) in [
            (0x0000_0013, 0x1004, false),      // nop
            (0x0001, 0x1002, false),           // c.nop
            (0x0080_006f, 0x1008, false),      // j +8
            (0xffdf_f0ef, 0xffc, true),        // jal -4
            (0x0000_8067, 0x8000_0100, false), // ret
            (0x0040_80e7, 0x8000_0104, true),  // jalr ra, 4(ra)
            (0x00b5_0463, 0x1004, false),      // beq a0, a1, +8
            (0x00b5_1463, 0x1008, false),      // bne a0, a1, +8
            (0x00b5_4463, 0x1004, false),      // blt a0, a1, +8
            (0x00b5_5463, 0x1008, false),      // bge
            (0x00b5_6463, 0x1008, false),      // bltu
            (0x00b5_7463, 0x1004, false),      // bgeu
            (0xfe00_0ee3, 0xffc, false),       // beqz zero, -4
            (0xa021, 0x1008, false),           // c.j +8
            (0xbff5, 0xffc, false),            // c.j -4
            (0x2021, 0x1008, true),            // c.jal +8
            (0xc501, 0x1002, false),           // c.beqz a0, +8
            (0xe501, 0x1008, false),           // c.bnez a0, +8
            (0x8082, 0x8000_0100, false),      // c.jr ra
            (0x9082, 0x8000_0100, true),       // c.jalr ra
            (0x852e, 0x1002, false),           // c.mv a0, a1
        ] {
            assert_eq!(next(0x1000, i, &x), (to, call), "{i:#x}");
        }
    }

    #[test]
    fn steps_a_reserved_sequence_at_once() {
        // 1: lr.w a5,(a0); bne a5,a1,2f; sc.w a4,a2,(a0); bnez a4,1b; 2:
        let mut fake = Fake::program(
            0x1000,
            &[
                0x27af, 0x1005, 0x9663, 0x00b7, 0x272f, 0x18c5, 0xfb75, 0x0001,
            ],
        );
        assert_eq!(sequence(&mut fake, 0x1000), Some([0x100c, 0x1010]));
        assert_eq!(sequence(&mut fake, 0x1004), None);
    }

    /// Request `body` and return the answer.
    fn ask(d: &mut Debugger, machine: &mut Fake, body: &str) -> String {
        let mut reply = [0; 63];
        let length = crate::capture::reply(
            format!("\x1b_D{body}\x1b\\").as_bytes(),
            &mut reply,
            |body, out| d.answer(machine, body, out),
        );
        let reply = core::str::from_utf8(&reply[..length]).unwrap();
        assert!(reply.starts_with("\x1b_D") && reply.ends_with("\x1b\\"));
        reply[3..length - 2].to_owned()
    }

    #[test]
    fn answers_requests() {
        let mut machine = Fake::program(0x2000_0000, &[1, 0, 2, 0]);
        let mut d = Debugger::new();
        assert_eq!(ask(&mut d, &mut machine, "q"), "q1r00e");
        assert!(d.attached);
        assert_eq!(
            ask(&mut d, &mut machine, "m200000003"),
            "m200000000000000100000002x"
        );
        assert_eq!(ask(&mut d, &mut machine, "u20000004000000ff"), "u20000004");
        assert_eq!(machine.memory[&0x2000_0004], 0xff);
        assert_eq!(ask(&mut d, &mut machine, "u30000000000000ff"), "u30000000x");
        assert_eq!(ask(&mut d, &mut machine, "g00"), "?");
        assert_eq!(ask(&mut d, &mut machine, "b1c80001234"), "b1");
        assert_eq!(machine.stops(), [0x8000_1234]);
        assert_eq!(ask(&mut d, &mut machine, "b1"), "b1");
        assert_eq!(machine.stops(), []);
        assert_eq!(ask(&mut d, &mut machine, "p"), "p");
        assert!(d.pause);

        let mut stopped = frame(0x8000_1000);
        stopped.x[31] = 31;
        d.frame = &mut stopped;
        d.halted = true;
        d.stops = 0x2a;
        assert_eq!(
            ask(&mut d, &mut machine, "q"),
            "q1h2ae800010000000000000000000"
        );
        assert_eq!(ask(&mut d, &mut machine, "g1f"), "g1f0000001f80001000");
        assert_eq!(
            ask(&mut d, &mut machine, "g00").len(),
            3 + 8 * MOST as usize
        );
        // An old request does not continue a new stop.
        assert_eq!(ask(&mut d, &mut machine, "c29"), "c29");
        assert_eq!(d.request, None);
        assert_eq!(
            ask(&mut d, &mut machine, "c2ao8000100000000010ff00ff10"),
            "c2a"
        );
        assert_eq!(d.request, Some(Go::Leave { over: true }));
        assert_eq!(d.ranges[1], (0x8001_0f00, 0x8001_0f10));
        for wrong in ["", "z", "m2", "b9c00000000", "b0z00000000", "c2az", "u2000"] {
            assert_eq!(ask(&mut d, &mut machine, wrong), "?", "{wrong}");
        }
    }

    /// Execute from one stop to the next, like the processor with `Fake`'s
    /// triggers, and return the reason and the instructions executed.
    fn go(d: &mut Debugger, m: &mut Fake, f: &mut Frame, go: Go) -> (Reason, usize) {
        d.start(m, f, go);
        for count in 1..1000 {
            let i = m.instruction(f.pc);
            let (to, call) = next(f.pc, i, &f.x);
            if call {
                f.x[1] = f.pc + size(i);
            }
            match i {
                0x1141 => f.x[SP] -= 16, // c.addi sp, -16
                0x0141 => f.x[SP] += 16,
                0x157d => f.x[10] -= 1, // c.addi a0, -1
                0xc188 => {
                    // c.sw a0, 0(a1)
                    m.memory.insert(f.x[11], f.x[10]);
                }
                _ => {}
            }
            f.pc = to;
            if m.stops().contains(&f.pc) {
                if let Some(reason) = d.triggered(m, f, false) {
                    d.stop_waiting(m);
                    d.arm(m, false);
                    d.single = false;
                    return (reason, count);
                }
            }
        }
        panic!("never stopped");
    }

    #[test]
    fn steps_over_and_into_calls() {
        // 1000 c.jal 100a; 1002 c.nop; 1004 c.nop; 1006 c.nop; 1008 c.nop
        // 100a c.addi sp,-16; 100c c.addi sp,16; 100e c.jr ra
        let program = [0x2029, 1, 1, 1, 1, 0x1141, 0x0141, 0x8082];
        let mut m = Fake::program(0x1000, &program);
        let mut d = Debugger::new();
        d.attached = true;
        d.ranges[0] = (0x1000, 0x1004);
        let mut f = frame(0x1000);
        assert_eq!(
            go(&mut d, &mut m, &mut f, Go::Leave { over: true }),
            (Reason::Step, 5)
        );
        assert_eq!(f.pc, 0x1004);
        let mut f = frame(0x1000);
        assert_eq!(
            go(&mut d, &mut m, &mut f, Go::Leave { over: false }),
            (Reason::Step, 1)
        );
        assert_eq!(f.pc, 0x100a);
        // Back to the caller.
        let until = Go::Until {
            address: 0x1002,
            sp: 0x2001_0000,
        };
        assert_eq!(go(&mut d, &mut m, &mut f, until), (Reason::Step, 3));
        // A breakpoint in the called function stops a step over it.
        d.breakpoints[0] = Breakpoint::Code(0x100c);
        let mut f = frame(0x1000);
        assert_eq!(
            go(&mut d, &mut m, &mut f, Go::Leave { over: true }),
            (Reason::Breakpoint, 2)
        );
        assert_eq!(
            go(&mut d, &mut m, &mut f, Go::Instruction),
            (Reason::Step, 1)
        );
    }

    #[test]
    fn a_function_that_calls_itself_returns_last() {
        // f: addi sp,-16; beqz a0, 1f; addi a0,-1; jal f; 1: addi sp,16; ret
        // The return address is lost here, so each return goes to 0x1008.
        let mut m = Fake::program(0x1000, &[0x1141, 0xc119, 0x157d, 0x3fed, 0x0141, 0x8082]);
        assert_eq!(next(0x1006, 0x3fed, &[0; 32]), (0x1000, true));
        let mut d = Debugger::new();
        let mut f = frame(0x1006);
        f.x[10] = 3;
        d.ranges[0] = (0x1006, 0x1008);
        assert_eq!(
            go(&mut d, &mut m, &mut f, Go::Leave { over: true }).0,
            Reason::Step
        );
        assert_eq!((f.pc, f.x[SP], f.x[10]), (0x1008, 0x2001_0000, 0));
    }

    #[test]
    fn runs_to_the_same_breakpoint_again() {
        // 1000 c.nop; 1002 c.j 1000
        let mut m = Fake::program(0x1000, &[0x0001, 0xbffd]);
        let mut d = Debugger::new();
        d.breakpoints[2] = Breakpoint::Code(0x1000);
        let mut f = frame(0x1000);
        assert_eq!(go(&mut d, &mut m, &mut f, Go::Run), (Reason::Breakpoint, 2));
        assert_eq!(f.pc, 0x1000);
    }

    #[test]
    fn stops_after_a_store_changes_a_value() {
        // 1000 c.sw a0, 0(a1); 1002 c.nop
        let mut m = Fake::program(0x1000, &[0xc188, 0x0001]);
        m.memory.insert(0x2000_0010, 7);
        let mut d = Debugger::new();
        d.breakpoints[0] = Breakpoint::Data(0x2000_0010);
        for (value, reason) in [(7, None), (8, Some(Reason::Changed))] {
            let mut f = frame(0x1000);
            f.x[10] = value;
            f.x[11] = 0x2000_0010;
            // The trigger stops the processor before the store.
            assert_eq!(d.triggered(&mut m, &mut f, false), None);
            assert_eq!(m.stops(), [0x1002]);
            m.memory.insert(0x2000_0010, value);
            f.pc = 0x1002;
            assert_eq!(d.triggered(&mut m, &mut f, false), reason);
        }
        assert_eq!(d.detail, [0x2000_0010, 7]);
    }

    #[test]
    fn an_interrupt_does_not_end_a_step() {
        let mut m = Fake::program(0x1000, &[1, 1]);
        let mut d = Debugger::new();
        let mut f = frame(0x1000);
        d.start(&mut m, &mut f, Go::Instruction);
        assert_eq!(m.stops(), [0x1002]);
        d.depth = 1;
        f.pc = 0x1002;
        assert_eq!(d.triggered(&mut m, &mut f, false), None);
        assert_eq!(m.stops(), vec![]);
        d.depth = 0;
        let waiting = d.waiting;
        d.wait(&mut m, waiting);
        assert_eq!(d.triggered(&mut m, &mut f, false), Some(Reason::Step));
    }
}
