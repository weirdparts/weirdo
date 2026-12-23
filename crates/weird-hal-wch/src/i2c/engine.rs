//! Register-free I2C1 sequencing shared by the blocking master and the
//! interrupt engines. Hardware supplies [`Status`] snapshots and implements
//! [`Regs`]; the host tests drive the same code against a bus model.
// Without `i2c-irq` (and `embassy` for the master) the blocking driver uses
// only the frame planner.
#![cfg_attr(
    not(all(target_arch = "riscv32", feature = "i2c-irq", feature = "embassy")),
    allow(dead_code)
)]
use super::Error;
use embedded_hal::i2c::Operation;

/// How a read frame ends after its last byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// More bytes follow in the same frame: keep ACKing.
    Ack,
    /// NACK, then repeated START (a later frame or a held segment).
    Restart,
    /// NACK, then STOP.
    Stop,
}

/// One non-empty operation's place in a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub read: bool,
    /// A (repeated) START and the address phase precede this operation.
    pub restart: bool,
    /// That START is a repeated one: the bus is already ours.
    pub repeated: bool,
    /// The frame ends with this operation.
    pub last_of_frame: bool,
    /// A write followed by STOP.
    pub stop: bool,
    /// How a read ends; `Ack` for writes.
    pub ending: End,
}

pub(crate) fn len(op: &Operation<'_>) -> usize {
    match op {
        Operation::Read(b) => b.len(),
        Operation::Write(b) => b.len(),
    }
}

fn is_read(op: &Operation<'_>) -> bool {
    matches!(op, Operation::Read(_))
}

/// Plan operation `i` of a segment, or `None` when it is empty. Adjacent
/// operations of one direction share a frame; empty ones are skipped. `held`
/// means a previous segment kept the bus; `end` means this one sends STOP.
pub(crate) fn step(ops: &[Operation<'_>], i: usize, held: bool, end: bool) -> Option<Step> {
    let op = &ops[i];
    if len(op) == 0 {
        return None;
    }
    let read = is_read(op);
    let previous = ops[..i].iter().rev().find(|o| len(o) != 0).map(is_read);
    let next = ops[i + 1..].iter().find(|o| len(o) != 0).map(is_read);
    let last_of_frame = next != Some(read);
    let final_op = next.is_none();
    Some(Step {
        read,
        restart: previous != Some(read),
        repeated: held || previous.is_some(),
        last_of_frame,
        stop: !read && final_op && end,
        ending: if !read || !last_of_frame {
            End::Ack
        } else if final_op && end {
            End::Stop
        } else {
            End::Restart
        },
    })
}

/// STAR1 flags of one event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Status {
    pub sb: bool,
    pub addr: bool,
    pub btf: bool,
    pub stopf: bool,
    pub rxne: bool,
    pub txe: bool,
    pub berr: bool,
    pub arlo: bool,
    pub af: bool,
    pub ovr: bool,
}

impl Status {
    /// Decode STAR1.
    pub fn from_bits(bits: u32) -> Self {
        let bit = |n: u32| bits & 1 << n != 0;
        Self {
            sb: bit(0),
            addr: bit(1),
            btf: bit(2),
            stopf: bit(4),
            rxne: bit(6),
            txe: bit(7),
            berr: bit(8),
            arlo: bit(9),
            af: bit(10),
            ovr: bit(11),
        }
    }
}

/// Register actions the engines need.
pub(crate) trait Regs {
    fn write_data(&mut self, byte: u8);
    fn read_data(&mut self) -> u8;
    /// Read STAR2, which completes clearing ADDR; returns TRA.
    fn clear_addr(&mut self) -> bool;
    /// Request a (repeated) START, ACKing received bytes if `ack`.
    fn start(&mut self, ack: bool);
    fn set_ack(&mut self, ack: bool);
    fn stop(&mut self);
    /// NACK, then STOP or repeated START; nothing for [`End::Ack`].
    fn end_frame(&mut self, ending: End);
    /// MSL: the controller is master.
    fn master(&mut self) -> bool;
    /// TxE/RxNE interrupts (ITBUFEN).
    fn buffer_events(&mut self, on: bool);
    /// Target: write CTLR1 after STOPF and keep ACKing.
    fn release(&mut self);
}

/// Progress of an interrupt-driven segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    Pending,
    Done(Result<(), Error>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Waiting for SB.
    Start,
    /// Waiting for ADDR.
    Address,
    /// Feeding TxE.
    Write,
    /// The last byte of a write frame is in flight; waiting for BTF.
    Drain,
    /// Taking RxNE.
    Read,
}

/// Interrupt-driven master segment. It follows the blocking driver's register
/// order: the NACK and STOP/START of a read are programmed right after the
/// second-to-last byte is read (or with ADDR for a single byte).
pub(crate) struct Master {
    address: u8,
    end: bool,
    held: bool,
    armed: bool,
    index: usize,
    pos: usize,
    step: Step,
    phase: Phase,
}

impl Master {
    /// `held`: a previous segment kept the bus. `armed`: its final read
    /// already requested this segment's repeated START.
    pub fn new(address: u8, end: bool, held: bool, armed: bool) -> Self {
        Self {
            address,
            end,
            held,
            armed,
            index: 0,
            pos: 0,
            step: Step {
                read: false,
                restart: false,
                repeated: false,
                last_of_frame: false,
                stop: false,
                ending: End::Ack,
            },
            phase: Phase::Start,
        }
    }

    /// Whether the segment ended with a repeated START already requested.
    pub fn armed(&self) -> bool {
        self.armed
    }

    /// Start the first non-empty operation. A first START on an idle bus
    /// must follow the caller's STOP and BUSY checks.
    pub fn begin(&mut self, regs: &mut impl Regs, ops: &mut [Operation<'_>]) -> Progress {
        self.next(regs, ops, 0)
    }

    fn next(&mut self, regs: &mut impl Regs, ops: &mut [Operation<'_>], from: usize) -> Progress {
        for i in from..ops.len() {
            let Some(step) = step(ops, i, self.held, self.end) else {
                continue;
            };
            self.index = i;
            self.pos = 0;
            self.step = step;
            if step.restart {
                if !self.armed {
                    regs.start(step.read);
                }
                self.phase = Phase::Start;
                regs.buffer_events(false);
            } else {
                if step.read && len(&ops[i]) == 1 {
                    // A merged single byte is already being clocked.
                    regs.end_frame(step.ending);
                }
                self.phase = if step.read { Phase::Read } else { Phase::Write };
                regs.buffer_events(true);
            }
            return Progress::Pending;
        }
        regs.buffer_events(false);
        Progress::Done(Ok(()))
    }

    /// Handle one interrupt's STAR1 snapshot. Error flags must already be
    /// cleared in hardware.
    pub fn event(
        &mut self,
        regs: &mut impl Regs,
        ops: &mut [Operation<'_>],
        s: Status,
    ) -> Progress {
        if s.arlo {
            return Progress::Done(Err(Error::Arbitration));
        }
        if s.ovr {
            return Progress::Done(Err(Error::Overrun));
        }
        if s.af {
            return Progress::Done(Err(if self.phase == Phase::Address {
                Error::AddressNack
            } else {
                Error::DataNack
            }));
        }
        let step = self.step;
        let n = len(&ops[self.index]);
        match self.phase {
            Phase::Start if s.sb => {
                if core::mem::take(&mut self.armed) {
                    // START went out with the previous read's NACK.
                    regs.set_ack(step.read);
                }
                if !regs.master() {
                    return Progress::Done(Err(Error::Arbitration));
                }
                regs.write_data(self.address << 1 | u8::from(step.read));
                self.phase = Phase::Address;
            }
            Phase::Address if s.addr => {
                regs.clear_addr();
                if step.read && n == 1 {
                    regs.end_frame(step.ending);
                }
                self.phase = if step.read { Phase::Read } else { Phase::Write };
                regs.buffer_events(true);
            }
            Phase::Write if s.txe => {
                let Operation::Write(bytes) = &ops[self.index] else {
                    unreachable!()
                };
                regs.write_data(bytes[self.pos]);
                self.pos += 1;
                if self.pos == n {
                    if !step.last_of_frame {
                        return self.next(regs, ops, self.index + 1);
                    }
                    self.phase = Phase::Drain;
                    regs.buffer_events(false);
                }
            }
            Phase::Drain if s.btf => {
                if step.stop {
                    regs.stop();
                }
                return self.next(regs, ops, self.index + 1);
            }
            Phase::Read if s.rxne => {
                let byte = regs.read_data();
                let Operation::Read(buffer) = &mut ops[self.index] else {
                    unreachable!()
                };
                buffer[self.pos] = byte;
                self.pos += 1;
                if self.pos + 1 == n {
                    regs.end_frame(step.ending);
                }
                if self.pos == n {
                    self.armed = step.ending == End::Restart;
                    return self.next(regs, ops, self.index + 1);
                }
            }
            _ => {}
        }
        Progress::Pending
    }
}

/// Bytes a target receives or serves per transaction.
pub const TARGET_BUFFER: usize = 64;

/// Target-mode callbacks, called from the I2C1 interrupt with interrupts
/// masked. While `request` runs the controller stretches SCL.
#[derive(Clone, Copy)]
pub struct Handler {
    /// Bytes written by the controller, at STOP or at a repeated START.
    /// Bytes beyond [`TARGET_BUFFER`] are acknowledged and dropped.
    pub receive: fn(usize, &[u8]),
    /// Fill the reply when the controller addresses this target for a read;
    /// return its length. Bytes beyond it read as 0xff.
    pub request: fn(usize, &mut [u8]) -> usize,
    /// Passed to both callbacks.
    pub context: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Idle,
    Receiving,
    Transmitting,
}

/// Seven-bit target (slave) with clock stretching.
pub(crate) struct Target {
    rx: [u8; TARGET_BUFFER],
    rx_len: usize,
    tx: [u8; TARGET_BUFFER],
    tx_len: usize,
    tx_pos: usize,
    role: Role,
}

impl Target {
    pub const fn new() -> Self {
        Self {
            rx: [0; TARGET_BUFFER],
            rx_len: 0,
            tx: [0; TARGET_BUFFER],
            tx_len: 0,
            tx_pos: 0,
            role: Role::Idle,
        }
    }

    fn deliver(&mut self, handler: &Handler) {
        (handler.receive)(handler.context, &self.rx[..self.rx_len]);
        self.rx_len = 0;
    }

    /// Handle one interrupt's STAR1 snapshot; error flags must already be
    /// cleared in hardware.
    pub fn event(&mut self, regs: &mut impl Regs, s: Status, handler: &Handler) {
        if s.berr || s.arlo {
            // A misplaced START/STOP: drop the partial transaction.
            self.role = Role::Idle;
            self.rx_len = 0;
        }
        if s.af {
            // The controller NACKed the last byte it wanted.
            self.role = Role::Idle;
        }
        // A final byte can arrive together with STOP or a repeated START.
        if s.rxne {
            let byte = regs.read_data();
            if self.role == Role::Receiving && self.rx_len < TARGET_BUFFER {
                self.rx[self.rx_len] = byte;
                self.rx_len += 1;
            }
        }
        if s.addr {
            let transmit = regs.clear_addr();
            if self.role == Role::Receiving {
                self.deliver(handler);
            }
            if transmit {
                let n = (handler.request)(handler.context, &mut self.tx);
                self.tx_len = n.min(TARGET_BUFFER);
                self.tx_pos = 0;
                self.role = Role::Transmitting;
            } else {
                self.rx_len = 0;
                self.role = Role::Receiving;
            }
        }
        if s.txe && self.role == Role::Transmitting {
            let byte = if self.tx_pos < self.tx_len {
                self.tx[self.tx_pos]
            } else {
                0xff
            };
            self.tx_pos = self.tx_pos.saturating_add(1);
            regs.write_data(byte);
        }
        if s.stopf {
            regs.release();
            if self.role == Role::Receiving {
                self.deliver(handler);
            }
            self.role = Role::Idle;
        }
        // An idle target leaves TxE set until the next START or STOP.
        regs.buffer_events(self.role != Role::Idle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, thread_local, vec, vec::Vec};

    #[derive(Debug, PartialEq, Eq)]
    enum Op {
        Write(u8),
        Read,
        ClearAddr,
        Start(bool),
        Ack(bool),
        Stop,
        End(End),
        Buffer(bool),
        Release,
    }
    #[derive(Default)]
    struct Model {
        log: Vec<Op>,
        data: Vec<u8>,
        transmit: bool,
        master: bool,
    }
    impl Regs for Model {
        fn write_data(&mut self, byte: u8) {
            self.log.push(Op::Write(byte));
        }
        fn read_data(&mut self) -> u8 {
            self.log.push(Op::Read);
            if self.data.is_empty() {
                0
            } else {
                self.data.remove(0)
            }
        }
        fn clear_addr(&mut self) -> bool {
            self.log.push(Op::ClearAddr);
            self.transmit
        }
        fn start(&mut self, ack: bool) {
            self.log.push(Op::Start(ack));
        }
        fn set_ack(&mut self, ack: bool) {
            self.log.push(Op::Ack(ack));
        }
        fn stop(&mut self) {
            self.log.push(Op::Stop);
        }
        fn end_frame(&mut self, ending: End) {
            if ending != End::Ack {
                self.log.push(Op::End(ending));
            }
        }
        fn master(&mut self) -> bool {
            self.master
        }
        fn buffer_events(&mut self, on: bool) {
            self.log.push(Op::Buffer(on));
        }
        fn release(&mut self) {
            self.log.push(Op::Release);
        }
    }
    fn ev(f: impl FnOnce(&mut Status)) -> Status {
        let mut s = Status::default();
        f(&mut s);
        s
    }
    fn model() -> Model {
        Model {
            master: true,
            ..Default::default()
        }
    }

    #[test]
    fn status_bits_match_star1() {
        let s = Status::from_bits(0b1111_1101_0111);
        assert!(s.sb && s.addr && s.btf && s.stopf && s.rxne && s.txe);
        assert!(s.berr && s.arlo && s.af && s.ovr);
        assert_eq!(Status::from_bits(1 << 3), Status::default());
        assert_eq!(Status::from_bits(1 << 10), ev(|s| s.af = true));
    }

    #[test]
    fn steps_merge_frames_and_choose_endings() {
        let (mut a, mut b) = ([0u8; 2], [0u8; 1]);
        let ops = [
            Operation::Write(&[1]),
            Operation::Write(&[]),
            Operation::Write(&[2]),
            Operation::Read(&mut a),
            Operation::Read(&mut b),
        ];
        assert_eq!(step(&ops, 1, false, true), None);
        let w0 = step(&ops, 0, false, true).unwrap();
        assert!(w0.restart && !w0.repeated && !w0.last_of_frame && !w0.stop);
        let w2 = step(&ops, 2, false, true).unwrap();
        assert!(!w2.restart && w2.last_of_frame && !w2.stop);
        let r3 = step(&ops, 3, false, true).unwrap();
        assert!(r3.restart && r3.repeated && r3.ending == End::Ack);
        let r4 = step(&ops, 4, false, true).unwrap();
        assert!(!r4.restart && r4.ending == End::Stop);
        // A held segment ends a read with repeated START and starts repeated.
        assert_eq!(step(&ops, 4, false, false).unwrap().ending, End::Restart);
        assert!(step(&ops, 0, true, false).unwrap().repeated);
        let write = [Operation::Write(&[1])];
        assert!(step(&write, 0, false, true).unwrap().stop);
        assert!(!step(&write, 0, false, false).unwrap().stop);
    }

    #[test]
    fn write_then_read_with_repeated_start() {
        let mut m = model();
        m.data = vec![0xa1, 0xa2, 0xa3];
        let mut rx = [0u8; 3];
        let mut ops = [Operation::Write(&[0x10, 0x11]), Operation::Read(&mut rx)];
        let mut e = Master::new(0x50, true, false, false);
        assert_eq!(e.begin(&mut m, &mut ops), Progress::Pending);
        let events = [
            ev(|s| s.sb = true),
            ev(|s| s.addr = true),
            ev(|s| s.txe = true),
            ev(|s| s.txe = true),
            ev(|s| s.txe = true), // ignored while draining
            ev(|s| s.btf = true),
            ev(|s| s.sb = true),
            ev(|s| s.addr = true),
            ev(|s| s.rxne = true),
            ev(|s| s.rxne = true),
        ];
        for s in events {
            assert_eq!(e.event(&mut m, &mut ops, s), Progress::Pending);
        }
        assert_eq!(
            e.event(&mut m, &mut ops, ev(|s| s.rxne = true)),
            Progress::Done(Ok(()))
        );
        assert_eq!(rx, [0xa1, 0xa2, 0xa3]);
        use Op::*;
        assert_eq!(
            m.log,
            [
                Start(false),
                Buffer(false),
                Write(0xa0),
                ClearAddr,
                Buffer(true),
                Write(0x10),
                Write(0x11),
                Buffer(false),
                Start(true),
                Buffer(false),
                Write(0xa1),
                ClearAddr,
                Buffer(true),
                Read,
                Read,
                End(super::End::Stop),
                Read,
                Buffer(false),
            ]
        );
    }

    #[test]
    fn single_byte_read_programs_stop_with_addr() {
        let mut m = model();
        m.data = vec![7];
        let mut rx = [0u8; 1];
        let mut ops = [Operation::Read(&mut rx)];
        let mut e = Master::new(0x20, true, false, false);
        e.begin(&mut m, &mut ops);
        e.event(&mut m, &mut ops, ev(|s| s.sb = true));
        e.event(&mut m, &mut ops, ev(|s| s.addr = true));
        let addr = m.log.iter().position(|o| *o == Op::ClearAddr).unwrap();
        assert_eq!(m.log[addr + 1], Op::End(End::Stop));
        assert_eq!(
            e.event(&mut m, &mut ops, ev(|s| s.rxne = true)),
            Progress::Done(Ok(()))
        );
        assert_eq!(rx, [7]);
    }

    #[test]
    fn held_read_arms_the_next_segment() {
        let mut m = model();
        m.data = vec![1, 2];
        let mut rx = [0u8; 2];
        let mut ops = [Operation::Read(&mut rx)];
        let mut e = Master::new(0x20, false, false, false);
        e.begin(&mut m, &mut ops);
        e.event(&mut m, &mut ops, ev(|s| s.sb = true));
        e.event(&mut m, &mut ops, ev(|s| s.addr = true));
        e.event(&mut m, &mut ops, ev(|s| s.rxne = true));
        assert!(m.log.contains(&Op::End(End::Restart)));
        assert_eq!(
            e.event(&mut m, &mut ops, ev(|s| s.rxne = true)),
            Progress::Done(Ok(()))
        );
        assert!(e.armed());
        // The next segment waits for that START instead of requesting one.
        let mut m = model();
        let mut ops = [Operation::Write(&[9])];
        let mut e = Master::new(0x20, true, true, true);
        e.begin(&mut m, &mut ops);
        assert!(!m.log.iter().any(|o| matches!(o, Op::Start(_))));
        e.event(&mut m, &mut ops, ev(|s| s.sb = true));
        assert_eq!(m.log[1..], [Op::Ack(false), Op::Write(0x40)]);
    }

    #[test]
    fn errors_end_the_segment() {
        let mut ops = [Operation::Write(&[1])];
        let mut m = model();
        let mut e = Master::new(0x20, true, false, false);
        e.begin(&mut m, &mut ops);
        e.event(&mut m, &mut ops, ev(|s| s.sb = true));
        assert_eq!(
            e.event(&mut m, &mut ops, ev(|s| s.af = true)),
            Progress::Done(Err(Error::AddressNack))
        );
        let mut m = model();
        let mut e = Master::new(0x20, true, false, false);
        e.begin(&mut m, &mut ops);
        e.event(&mut m, &mut ops, ev(|s| s.sb = true));
        e.event(&mut m, &mut ops, ev(|s| s.addr = true));
        e.event(&mut m, &mut ops, ev(|s| s.txe = true));
        assert_eq!(
            e.event(&mut m, &mut ops, ev(|s| s.af = true)),
            Progress::Done(Err(Error::DataNack))
        );
        let mut m = Model::default();
        let mut e = Master::new(0x20, true, false, false);
        e.begin(&mut m, &mut ops);
        assert_eq!(
            e.event(&mut m, &mut ops, ev(|s| s.sb = true)),
            Progress::Done(Err(Error::Arbitration))
        );
    }

    thread_local! {
        static RECEIVED: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
    }
    fn receive(context: usize, bytes: &[u8]) {
        assert_eq!(context, 7);
        RECEIVED.with(|r| r.borrow_mut().push(bytes.to_vec()));
    }
    fn request(_: usize, reply: &mut [u8]) -> usize {
        assert_eq!(reply.len(), TARGET_BUFFER);
        reply[..2].copy_from_slice(&[0xc0, 0xc1]);
        2
    }
    const HANDLER: Handler = Handler {
        receive,
        request,
        context: 7,
    };
    fn received() -> Vec<Vec<u8>> {
        RECEIVED.with(|r| r.take())
    }

    #[test]
    fn target_receives_until_stop() {
        let mut m = Model {
            data: (0..70).collect(),
            ..Model::default()
        };
        let mut t = Target::new();
        t.event(&mut m, ev(|s| s.addr = true), &HANDLER);
        assert_eq!(m.log.last(), Some(&Op::Buffer(true)));
        for _ in 0..69 {
            t.event(&mut m, ev(|s| s.rxne = true), &HANDLER);
        }
        assert!(received().is_empty());
        t.event(
            &mut m,
            ev(|s| {
                s.rxne = true;
                s.stopf = true
            }),
            &HANDLER,
        );
        let got = received();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0], (0..64).collect::<Vec<u8>>());
        assert!(m.log.contains(&Op::Release));
        assert_eq!(m.log.last(), Some(&Op::Buffer(false)));
        // An address-only write (a scan) is delivered empty.
        t.event(&mut m, ev(|s| s.addr = true), &HANDLER);
        t.event(&mut m, ev(|s| s.stopf = true), &HANDLER);
        assert_eq!(received(), [Vec::<u8>::new()]);
    }

    #[test]
    fn target_register_read_delivers_then_requests() {
        let mut m = Model {
            data: vec![0x05],
            ..Model::default()
        };
        let mut t = Target::new();
        t.event(&mut m, ev(|s| s.addr = true), &HANDLER);
        t.event(&mut m, ev(|s| s.rxne = true), &HANDLER);
        m.transmit = true;
        t.event(
            &mut m,
            ev(|s| {
                s.addr = true;
                s.txe = true
            }),
            &HANDLER,
        );
        assert_eq!(received(), [vec![0x05]]);
        t.event(&mut m, ev(|s| s.txe = true), &HANDLER);
        t.event(&mut m, ev(|s| s.txe = true), &HANDLER);
        let writes: Vec<_> = m
            .log
            .iter()
            .filter_map(|o| match o {
                Op::Write(b) => Some(*b),
                _ => None,
            })
            .collect();
        assert_eq!(writes, [0xc0, 0xc1, 0xff]);
        // The controller NACKs; TxE then stays set until STOP.
        t.event(
            &mut m,
            ev(|s| {
                s.af = true;
                s.txe = true
            }),
            &HANDLER,
        );
        assert_eq!(m.log.last(), Some(&Op::Buffer(false)));
        assert_eq!(
            m.log.iter().filter(|o| matches!(o, Op::Write(_))).count(),
            3
        );
        t.event(&mut m, ev(|s| s.stopf = true), &HANDLER);
        assert!(received().is_empty());
    }

    #[test]
    fn target_bus_error_drops_partial_writes() {
        let mut m = Model {
            data: vec![1, 2],
            ..Model::default()
        };
        let mut t = Target::new();
        t.event(&mut m, ev(|s| s.addr = true), &HANDLER);
        t.event(&mut m, ev(|s| s.rxne = true), &HANDLER);
        t.event(&mut m, ev(|s| s.berr = true), &HANDLER);
        t.event(&mut m, ev(|s| s.stopf = true), &HANDLER);
        assert!(received().is_empty());
    }
}
