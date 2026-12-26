//! Records pins while the program runs, for Capture in Weirdo IDE.
//!
//! TIM2 paces DMA channels that copy whole GPIO input registers into the SRAM
//! that the program leaves free. The IDE asks for a recording over the USB
//! console, whose driver answers here before the program sees the request.
//!
//! Only programs built with `capture = true` in `weird.toml` contain this. The
//! linker then sets `__usb_request` and `__usb_reply` to the functions here,
//! see `weird_board_config::ch32::CAPTURE_SYMBOLS`.

use weird_link::{Reader, Writer};

const VERSION: u8 = b'1';
/// GPIO ports in one recording. Each has a DMA channel.
const PORTS: usize = 3;
/// Halves of the ports A, B and C. A sample is 16 bits.
const HALVES: u8 = 6;
/// Fewest clocks from one sample to the next, for each port.
const FASTEST: u32 = 24;
/// Fewest samples of a port.
const LEAST: usize = 32;
/// Samples in one answer, four digits each.
const MOST: u32 = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum State {
    Idle = b'i',
    Waiting = b'w',
    Recording = b'r',
    Done = b'd',
}

#[derive(Clone, Copy)]
struct Settings {
    ports: [u8; PORTS],
    count: usize,
    /// Clocks from one sample to the next.
    period: u32,
    size: usize,
}

/// The timer, the DMA channels and the memory for the samples.
trait Machine {
    /// Samples that fit, of all ports together.
    fn capacity(&self) -> usize;
    /// Record in a circle, or once. Returns false if the program uses the timer or DMA.
    fn start(&mut self, settings: &Settings, circle: bool) -> bool;
    /// Stop, and return where the next sample would go. It is `size` after the last one.
    fn stop(&mut self) -> usize;
    /// Samples of a port, two in each word. `from` and `to` are even.
    fn samples(&self, port: usize, from: usize, to: usize) -> &[u32];
}

/// The first sample that changes to `value`. `held` is whether the one before had it.
fn find(samples: &[u32], (mask, value): (u16, u16), held: &mut bool) -> Option<usize> {
    let (masks, values) = (u32::from(mask) * 0x1_0001, u32::from(value) * 0x1_0001);
    let mut n = 0;
    loop {
        // Skip the words like the one before. This has to keep up with the DMA.
        let same = if *held { values } else { !values };
        let changed = |word: &u32| (word ^ same) & masks != 0;
        n += samples.get(n..)?.iter().position(changed)?;
        let other = (samples[n] ^ values) & masks;
        for half in 0..2 {
            let now = (other >> (16 * half)) as u16 == 0;
            if now && !*held {
                return Some(2 * n + half);
            }
            *held = now;
        }
        n += 1;
    }
}

struct Recorder {
    state: State,
    settings: Settings,
    /// Which port, its bits and their value.
    trigger: Option<(usize, u16, u16)>,
    /// Whether the last sample had the trigger's value. It has to change to it.
    held: bool,
    found: Option<usize>,
    /// Every sample of the circle was written.
    full: bool,
    end: usize,
}

impl Recorder {
    const fn new() -> Self {
        Self {
            state: State::Idle,
            settings: Settings {
                ports: [0; PORTS],
                count: 0,
                period: 0,
                size: 0,
            },
            trigger: None,
            held: true,
            found: None,
            full: false,
            end: 0,
        }
    }

    fn start(&mut self, machine: &mut impl Machine) -> bool {
        self.held = true;
        self.found = None;
        self.full = false;
        self.state = if self.trigger.is_some() {
            State::Waiting
        } else {
            State::Recording
        };
        machine.start(&self.settings, self.trigger.is_some())
    }

    fn stop(&mut self, machine: &mut impl Machine) {
        if matches!(self.state, State::Waiting | State::Recording) {
            self.end = machine.stop();
            self.state = State::Done;
        }
    }

    /// The DMA filled the first half of the memory, or `lap` its end. A
    /// recording goes on for one half after the one with the trigger, so its
    /// length never depends on how soon this runs.
    fn filled(&mut self, machine: &mut impl Machine, lap: bool) {
        let half = self.settings.size / 2;
        // Where the DMA is now.
        let next = if lap { 0 } else { half };
        match self.state {
            State::Waiting => {
                self.full |= lap;
                if let Some(at) = self.search(machine, half - next) {
                    self.found = Some(at);
                    self.state = State::Recording;
                }
            }
            State::Recording => {
                self.stop(machine);
                if self.trigger.is_some() {
                    self.full = true;
                    // A few samples of the oldest half are gone already.
                    if let Some(at) = &mut self.found
                        && (next..self.end).contains(at)
                    {
                        *at = self.end;
                    }
                }
            }
            _ => {}
        }
    }

    /// Look for the trigger in the half that starts at `from`.
    fn search(&mut self, machine: &mut impl Machine, from: usize) -> Option<usize> {
        let (port, mask, value) = self.trigger?;
        let samples = machine.samples(port, from, from + self.settings.size / 2);
        find(samples, (mask, value), &mut self.held).map(|at| from + at)
    }

    /// Answer `body` in `out`.
    ///
    /// - `q`: the version, the state, how many samples fit and the clocks per
    ///   second. After a recording also the place of its first sample, how many
    ///   there are and the place of the trigger, or `ffff`.
    /// - `s`: record. The number of ports and the three of them, the trigger's
    ///   port, bits and value, the samples of a port and the clocks between two.
    ///   Without bits it starts right away. Answers the clocks that it uses, or
    ///   `b` if the program uses TIM2 or its DMA channels.
    /// - `x`: stop.
    /// - `d`, a port's number in the recording, a place and a count: samples.
    fn answer(&mut self, machine: &mut impl Machine, body: &[u8], out: &mut Writer) -> Option<()> {
        let (kind, digits) = body.split_first()?;
        let mut rest = Reader(digits);
        out.bytes(&[*kind]);
        match kind {
            b'q' => {
                out.bytes(&[VERSION, self.state as u8]);
                out.digits(machine.capacity() as u32, 4);
                out.number(HZ);
                if self.state == State::Done {
                    let first = if self.full { self.end } else { 0 };
                    let count = if self.full {
                        self.settings.size
                    } else {
                        self.end
                    };
                    out.digits(first as u32, 4);
                    out.digits(count as u32, 4);
                    out.digits(self.found.map_or(0xffff, |at| at as u32), 4);
                }
            }
            b's' => {
                let count = rest.number(1)? as usize;
                let mut ports = [0; PORTS];
                for port in &mut ports {
                    *port = rest.number(1)? as u8;
                }
                let port = rest.number(1)? as usize;
                let (mask, value) = (rest.number(4)? as u16, rest.number(4)? as u16);
                let size = rest.number(4)? as usize;
                let asked = rest.number(8)?;
                let scale = asked.div_ceil(1 << 16).max(1);
                let settings = Settings {
                    ports,
                    count,
                    period: asked / scale * scale,
                    size,
                };
                let right = (1..=PORTS).contains(&count)
                    && ports.iter().all(|port| *port < HALVES)
                    && port < count
                    && size.is_multiple_of(4)
                    && size >= LEAST
                    && size * count <= machine.capacity()
                    && (FASTEST * count as u32..1 << 31).contains(&settings.period);
                if !right {
                    return None;
                }
                self.stop(machine);
                self.settings = settings;
                self.trigger = (mask != 0).then_some((port, mask, value & mask));
                if self.start(machine) {
                    out.number(self.settings.period);
                } else {
                    self.state = State::Idle;
                    out.bytes(b"b");
                }
            }
            b'x' => self.stop(machine),
            b'd' => {
                out.bytes(digits.get(..6)?);
                let port = rest.number(1)? as usize;
                let from = rest.number(4)? as usize;
                let count = rest.number(1)?.min(MOST) as usize;
                if self.state != State::Done
                    || port >= self.settings.count
                    || from + count > self.settings.size
                {
                    return None;
                }
                let words = machine.samples(port, from & !1, (from + count).next_multiple_of(2));
                for at in from % 2..from % 2 + count {
                    out.digits(words[at / 2] >> (16 * (at % 2)) & 0xffff, 4);
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// HCLK while the USB console runs.
const HZ: u32 = 48_000_000;

#[cfg(all(target_arch = "riscv32", feature = "x035", feature = "usb"))]
mod hardware {
    use super::*;
    use crate::pac;
    use core::{
        ptr::{addr_of_mut, with_exposed_provenance_mut},
        sync::atomic::{Ordering, compiler_fence},
    };
    use pac::dma::vals::{Dir, Pl, Size};

    /// DMA channel of each port, from 0, and the TIM2 compare channel that
    /// requests it. A lower DMA channel goes first, so channel 7 has the last word.
    const CHANNELS: [(usize, usize); PORTS] = [(6, 1), (4, 0), (0, 2)];
    /// Interrupt of DMA channel 7.
    const INTERRUPT: u32 = 28;
    /// Most memory for samples.
    const LIMIT: usize = 8 * 1024;
    /// The interrupt controller calls `weird_capture_filled` itself for one
    /// interrupt number, instead of the handler in the vector table.
    const VTFIDR: *mut u32 = with_exposed_provenance_mut(0xe000_e050);
    const VTFADDRR0: *mut u32 = with_exposed_provenance_mut(0xe000_e060);

    static mut RECORDER: Recorder = Recorder::new();
    static mut REPLY: ([u8; weird_link::LONGEST], usize) = ([0; weird_link::LONGEST], 0);

    unsafe extern "C" {
        /// End of the program's variables, and of what its stack may use.
        static _stack_end: u16;
        static __weird_stack_limit: u16;
        fn weird_capture_filled();
    }

    // `weird_capture_filled` is as `qingke_rt::interrupt` does it. The hardware
    // saves the other registers. Each function has a section of its own, so that
    // builds without the recorder drop it.
    core::arch::global_asm!(
        r#"
    .section .text.weird_capture_filled, "ax", @progbits
    .globl weird_capture_filled
    .align 2
weird_capture_filled:
    addi sp, sp, -4
    sw ra, 0(sp)
    jal {filled}
    lw ra, 0(sp)
    addi sp, sp, 4
    mret

    .section .text.weird_capture_request, "ax", @progbits
    .globl weird_capture_request
    .type weird_capture_request, @function
weird_capture_request:
    tail {request}

    .section .text.weird_capture_reply, "ax", @progbits
    .globl weird_capture_reply
    .type weird_capture_reply, @function
weird_capture_reply:
    tail {reply}
    .text
"#,
        filled = sym filled,
        request = sym request,
        reply = sym reply,
    );

    struct Chip {
        size: usize,
        count: usize,
    }

    impl Chip {
        fn memory() -> *mut u16 {
            &raw const _stack_end as *mut u16
        }
    }

    impl Machine for Chip {
        fn capacity(&self) -> usize {
            let bytes = (&raw const __weird_stack_limit as usize)
                .saturating_sub(Self::memory() as usize)
                .min(LIMIT);
            bytes / 8 * 4
        }

        fn start(&mut self, settings: &Settings, circle: bool) -> bool {
            let used = |(channel, _): &(usize, usize)| pac::DMA1.ch(*channel).cr().read().en();
            let channels = &CHANNELS[..settings.count];
            if pac::RCC.apb1pcenr().read().0 & 1 != 0 || channels.iter().any(used) {
                return false;
            }
            self.size = settings.size;
            self.count = settings.count;
            crate::pwm::enable(crate::tim::Timer::Tim2);
            let timer = pac::TIM2;
            let scale = settings.period.div_ceil(1 << 16);
            timer.psc().write_value((scale - 1) as u16);
            timer
                .atrlr()
                .write_value((settings.period / scale - 1) as u16);
            // Load the prescaler.
            timer.swevgr().write(|w| w.set_ug(true));
            timer.intfr().write(|_| {});
            for (index, (channel, compare)) in channels.iter().enumerate() {
                let half = settings.ports[index];
                pac::RCC
                    .apb2pcenr()
                    .modify(|w| w.0 |= 1 << (2 + u32::from(half / 2)));
                let input = pac::GPIO(usize::from(half / 2)).indr().as_ptr() as u32;
                let to = Self::memory().wrapping_add(index * self.size);
                let dma = pac::DMA1.ch(*channel);
                dma.par().write_value(input + 2 * u32::from(half % 2));
                dma.mar().write_value(to as u32);
                dma.ndtr().write(|w| w.set_ndt(self.size as u16));
                pac::DMA1.ifcr().write(|w| w.0 = 15 << (4 * channel));
                dma.cr().write(|w| {
                    w.set_psize(Size::BITS16);
                    w.set_msize(Size::BITS16);
                    w.set_minc(true);
                    w.set_dir(Dir::FROMPERIPHERAL);
                    w.set_pl(Pl::VERYHIGH);
                    w.set_circ(circle);
                    w.set_tcie(index == 0);
                    w.set_htie(index == 0 && circle);
                    w.set_en(true);
                });
                timer.dmaintenr().modify(|w| w.set_ccde(*compare, true));
            }
            // SAFETY: registers of the interrupt controller, for a handler that
            // saves what it uses. ch32-hal enables the interrupt at startup.
            unsafe {
                VTFIDR.write_volatile(VTFIDR.read_volatile() & !0xff | INTERRUPT);
                VTFADDRR0.write_volatile(weird_capture_filled as *const () as u32 | 1);
            }
            timer.ctlr1().write(|w| w.set_cen(true));
            true
        }

        fn stop(&mut self) -> usize {
            pac::TIM2.ctlr1().write(|_| {});
            // The channel that is served last.
            let left: usize = pac::DMA1.ch(CHANNELS[0].0).ndtr().read().ndt().into();
            for (channel, _) in &CHANNELS[..self.count] {
                pac::DMA1.ch(*channel).cr().write(|_| {});
            }
            pac::RCC.apb1pcenr().modify(|w| w.0 &= !1);
            // SAFETY: as in `start`.
            unsafe { VTFADDRR0.write_volatile(0) };
            compiler_fence(Ordering::Acquire);
            self.size - left
        }

        fn samples(&self, port: usize, from: usize, to: usize) -> &[u32] {
            compiler_fence(Ordering::Acquire);
            // SAFETY: inside the memory that the linker keeps free of variables
            // and stack, which starts at a word. The DMA is in the other half.
            unsafe {
                let start = Self::memory().add(port * self.size + from).cast();
                core::slice::from_raw_parts(start, (to - from) / 2)
            }
        }
    }

    static mut CHIP: Chip = Chip { size: 0, count: 0 };

    extern "C" fn filled() {
        let flags = pac::DMA1.isr().read().0 >> (4 * CHANNELS[0].0);
        pac::DMA1.ifcr().write(|w| w.0 = 15 << (4 * CHANNELS[0].0));
        // SAFETY: interrupts do not nest, and `request` runs with interrupts off.
        let (recorder, chip) = unsafe { (&mut *addr_of_mut!(RECORDER), &mut *addr_of_mut!(CHIP)) };
        if flags & 4 != 0 {
            recorder.filled(chip, false);
        }
        if flags & 2 != 0 {
            recorder.filled(chip, true);
        }
    }

    /// The host sent `packet`. Returns whether it was for the recorder.
    unsafe extern "C" fn request(packet: *const u8, length: usize) -> bool {
        // SAFETY: the USB driver's packet. It calls with interrupts off.
        unsafe {
            let packet = core::slice::from_raw_parts(packet, length);
            if weird_link::request(packet) != Some(b'P') {
                return false;
            }
            let reply = &mut *addr_of_mut!(REPLY);
            reply.1 = weird_link::reply(packet, &mut reply.0, |body, out| {
                (*addr_of_mut!(RECORDER)).answer(&mut *addr_of_mut!(CHIP), body, out)
            });
        }
        true
    }

    /// Put a waiting answer in `to` and return its length, or 0.
    unsafe extern "C" fn reply(to: *mut u8) -> usize {
        // SAFETY: an idle endpoint's 64-byte buffer, with interrupts off.
        unsafe {
            let reply = &mut *addr_of_mut!(REPLY);
            let length = core::mem::take(&mut reply.1);
            for (at, byte) in reply.0[..length].iter().enumerate() {
                to.add(at).write_volatile(*byte);
            }
            length
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{borrow::ToOwned, format, string::String, vec, vec::Vec};

    /// Pins that change with each sample, and DMA that copies them.
    struct Fake {
        pins: fn(usize) -> u16,
        memory: Vec<u32>,
        settings: Option<Settings>,
        circle: bool,
        at: usize,
        taken: usize,
        used: bool,
    }
    impl Fake {
        fn new(pins: fn(usize) -> u16) -> Self {
            Self {
                pins,
                memory: vec![0; 128],
                settings: None,
                circle: false,
                at: 0,
                taken: 0,
                used: false,
            }
        }
        /// Take one sample of each port. Returns which half is full.
        fn tick(&mut self) -> Option<bool> {
            let s = self.settings.unwrap();
            for port in 0..s.count {
                let at = port * s.size + self.at;
                let sample = u32::from((self.pins)(self.taken) >> s.ports[port]);
                let half = 16 * (at % 2);
                self.memory[at / 2] = self.memory[at / 2] & !(0xffff << half) | sample << half;
            }
            self.at += 1;
            self.taken += 1;
            if self.at == s.size {
                if self.circle {
                    self.at = 0;
                }
                return Some(true);
            }
            (self.circle && self.at == s.size / 2).then_some(false)
        }
    }
    impl Machine for Fake {
        fn capacity(&self) -> usize {
            2 * self.memory.len()
        }
        fn start(&mut self, settings: &Settings, circle: bool) -> bool {
            self.settings = Some(*settings);
            self.circle = circle;
            self.at = 0;
            self.taken = 0;
            !self.used
        }
        fn stop(&mut self) -> usize {
            self.at
        }
        fn samples(&self, port: usize, from: usize, to: usize) -> &[u32] {
            let start = port * self.settings.unwrap().size;
            &self.memory[(start + from) / 2..(start + to) / 2]
        }
    }

    fn ask(r: &mut Recorder, m: &mut Fake, body: &str) -> String {
        let mut to = [0; weird_link::LONGEST];
        let length = weird_link::reply(
            format!("\x1b_P{body}\x1b\\").as_bytes(),
            &mut to,
            |body, out| r.answer(m, body, out),
        );
        let text = core::str::from_utf8(&to[..length]).unwrap();
        assert!(text.ends_with("\x1b\\"));
        text[3..length - 2].to_owned()
    }

    /// A request to record 128 samples of ports 0, 1 and 2.
    fn start(count: usize, mask: u16, value: u16, period: u32) -> String {
        format!("s{count}0120{mask:04x}{value:04x}0080{period:08x}")
    }

    /// Record to the end. `late` samples pass before the interrupt.
    fn run(r: &mut Recorder, m: &mut Fake, late: usize) {
        for _ in 0..10_000 {
            if r.state == State::Done {
                return;
            }
            if let Some(lap) = m.tick() {
                if m.circle {
                    for _ in 0..late {
                        assert_eq!(m.tick(), None);
                    }
                }
                r.filled(m, lap);
            }
        }
        panic!("never done");
    }

    /// The samples from first to last, and where the trigger is.
    fn read(r: &mut Recorder, m: &mut Fake, port: usize) -> (Vec<u16>, Option<usize>) {
        let q = ask(r, m, "q");
        let number = |at: usize| usize::from_str_radix(&q[at..at + 4], 16).unwrap();
        let (first, count, found) = (number(15), number(19), number(23));
        let size = r.settings.size;
        let samples = (0..count)
            .map(|n| {
                let at = (first + n) % size;
                let answer = ask(r, m, &format!("d{port}{at:04x}1"));
                u16::from_str_radix(&answer[7..], 16).unwrap()
            })
            .collect();
        (
            samples,
            (found != 0xffff).then(|| (found + size - first) % size),
        )
    }

    #[test]
    fn records_right_away() {
        let (mut r, mut m) = (Recorder::new(), Fake::new(|n| n as u16));
        assert_eq!(ask(&mut r, &mut m, "q"), "q1i010002dc6c00");
        assert_eq!(ask(&mut r, &mut m, &start(2, 0, 0, 255)), "s000000ff");
        run(&mut r, &mut m, 0);
        assert_eq!(read(&mut r, &mut m, 0), ((0..128).collect(), None));
        assert_eq!(read(&mut r, &mut m, 1).0[..4], [0, 0, 1, 1]);
    }

    #[test]
    fn keeps_what_led_to_the_trigger() {
        // The trigger comes at every place of the memory, in the first laps and later.
        for (at, late) in (1..700).step_by(7).flat_map(|n| [(n, 0), (n, 20)]) {
            let mut r = Recorder::new();
            let mut m = Fake::new(|n| n as u16);
            // Bits 0 to 15 are the number of the sample.
            let body = start(1, 0xffff, at, 48);
            assert_eq!(ask(&mut r, &mut m, &body), "s00000030");
            assert_eq!(ask(&mut r, &mut m, "q")[..3], *"q1w");
            run(&mut r, &mut m, late);
            let (samples, found) = read(&mut r, &mut m, 0);
            let found = found.unwrap();
            // A late end takes the oldest samples, and maybe this one.
            assert_eq!(samples[found], at.max(samples[0]), "{at} {late}");
            assert!(samples[0] <= at + late as u16);
            let expected: Vec<u16> = (0..samples.len() as u16).map(|n| samples[0] + n).collect();
            assert_eq!(samples, expected, "{at} {late}");
            let after = samples.len() - 1 - found;
            assert!((64..=128).contains(&after), "{at} {after}");
            assert_eq!(samples.len(), 128);
        }
    }

    #[test]
    fn waits_for_a_change() {
        // High from the start, low from 100, high again from 300.
        let (mut r, mut m) = (
            Recorder::new(),
            Fake::new(|n| u16::from(!(100..300).contains(&n))),
        );
        assert_eq!(ask(&mut r, &mut m, &start(1, 1, 1, 48)), "s00000030");
        run(&mut r, &mut m, 3);
        let (samples, found) = read(&mut r, &mut m, 0);
        assert_eq!(samples[found.unwrap() - 1..=found.unwrap()], [0, 1]);
    }

    #[test]
    fn stops_early_and_refuses_what_it_cannot_do() {
        let (mut r, mut m) = (Recorder::new(), Fake::new(|n| n as u16 & 0xff));
        ask(&mut r, &mut m, &start(1, 0xffff, 0xffff, 48));
        for _ in 0..10 {
            m.tick();
        }
        assert_eq!(ask(&mut r, &mut m, "d000000"), "?");
        assert_eq!(ask(&mut r, &mut m, "x"), "x");
        assert_eq!(read(&mut r, &mut m, 0), ((0..10).collect(), None));
        for wrong in [
            "",
            "z",
            "s",
            &start(0, 0, 0, 255),
            &start(4, 0, 0, 255),
            &start(3, 0, 0, 255),
            &start(1, 0, 0, 1),
            &start(1, 0, 0, 48).replacen("0080", "0082", 1),
            &start(1, 0, 0, 48).replacen("s10", "s19", 1),
            "d0008",
            "d10000c",
            "d00080c",
        ] {
            assert_eq!(ask(&mut r, &mut m, wrong), "?", "{wrong}");
        }
        assert_eq!(ask(&mut r, &mut m, "d00000f").len(), 7 + 4 * MOST as usize);
        // A period longer than the timer is a multiple of its scale.
        assert_eq!(ask(&mut r, &mut m, &start(1, 0, 0, 100_001)), "s000186a0");
        m.used = true;
        assert_eq!(ask(&mut r, &mut m, &start(1, 0, 0, 255)), "sb");
        assert_eq!(ask(&mut r, &mut m, "q")[..3], *"q1i");
    }
}
