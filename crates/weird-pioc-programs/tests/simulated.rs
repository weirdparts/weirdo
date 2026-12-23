//! The ready-made programs run in the simulator against modelled devices.
use weird_pioc::{
    sfr,
    sim::{External, Sim},
};
use weird_pioc_programs::{nec, onewire, ws2812};

const MHZ: u64 = 48;

fn start(code: &[u16]) -> Sim {
    let mut s = Sim::with_program(code);
    s.host_write(
        sfr::SYS_CFG,
        1 | 1 << sfr::sys::MST_IO_EN0 | 1 << sfr::sys::MST_IO_EN1,
    );
    s.run(200).unwrap();
    s
}

/// Send a command and run until the reply; `bus` runs before every clock.
fn command(s: &mut Sim, cmd: u8, limit: u64, mut bus: impl FnMut(&mut Sim)) -> u8 {
    s.host_write(sfr::CTRL_WR, cmd);
    for _ in 0..limit {
        bus(s);
        s.clock();
        if s.irq() {
            let reply = s.host_read(sfr::CTRL_RD);
            for _ in 0..100 {
                bus(s);
                s.clock();
            }
            assert!(!s.irq(), "program keeps SB_INT_REQ after the read");
            return reply;
        }
    }
    panic!(
        "no reply to command {cmd} within {limit} clocks (pc {:#x})",
        s.pc()
    );
}

// ---------------------------------------------------------------- WS2812

#[test]
fn ws2812_frame_bits_timing_and_latch() {
    let frame = [0x00u8, 0xff, 0xa5, 0x5a, 0x01, 0x80, 0x12];
    let mut s = Sim::with_program(ws2812::PROGRAM.code);
    let mut words = [0u16; 4];
    ws2812::pack(&frame, &mut words);
    s.load(usize::from(ws2812::DATA_WORD), &words).unwrap();
    s.host_write(sfr::SYS_CFG, 1 | 1 << sfr::sys::MST_IO_EN0);
    s.run(100).unwrap();
    for (i, v) in ws2812::parameters(frame.len() as u16, 48_000_000, 300)
        .into_iter()
        .enumerate()
    {
        s.host_write(sfr::DATA_REG0 + i as u8, v);
    }
    s.host_write(sfr::CTRL_WR, ws2812::CMD_SEND);
    let (mut highs, mut rises) = (Vec::new(), Vec::new());
    let (mut last, mut run, mut done) = (false, 0, None);
    for t in 0..200_000u64 {
        s.clock();
        let level = s.level(0);
        if level && !last {
            rises.push(t);
        }
        if level {
            run += 1;
        } else if last {
            highs.push(run);
            run = 0;
        }
        last = level;
        if s.irq() {
            done = Some(t);
            break;
        }
    }
    let bits: Vec<bool> = highs
        .iter()
        .map(|&h| match h {
            14 => false,
            42 => true,
            other => panic!("unexpected high time {other}"),
        })
        .collect();
    let bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &x| b << 1 | u8::from(x)))
        .collect();
    assert_eq!(bytes, frame);
    assert!(
        rises.windows(2).all(|w| w[1] - w[0] == 56),
        "constant 56-clock bit period"
    );
    let end_of_frame = rises.last().unwrap() + 56;
    assert!(
        done.unwrap() - end_of_frame >= 300 * MHZ,
        "latch time before the reply"
    );
    assert_eq!(s.host_read(sfr::CTRL_RD), ws2812::REPLY_DONE);
}

#[test]
fn ws2812_rejects_empty_frames_and_unknown_commands() {
    let mut s = start(ws2812::PROGRAM.code);
    assert_eq!(
        command(&mut s, ws2812::CMD_SEND, 1000, |_| {}),
        ws2812::REPLY_EMPTY
    );
    assert_eq!(command(&mut s, 9, 1000, |_| {}), 1);
}

#[test]
fn ws2812_long_frames_use_the_whole_buffer() {
    let frame: Vec<u8> = (0..ws2812::CAPACITY).map(|i| (i * 7) as u8).collect();
    let mut words = vec![0u16; frame.len() / 2];
    ws2812::pack(&frame, &mut words);
    let mut s = Sim::with_program(ws2812::PROGRAM.code);
    s.load(usize::from(ws2812::DATA_WORD), &words).unwrap();
    s.host_write(sfr::SYS_CFG, 1 | 1 << sfr::sys::MST_IO_EN0);
    s.run(100).unwrap();
    for (i, v) in ws2812::parameters(frame.len() as u16, 48_000_000, 0)
        .into_iter()
        .enumerate()
    {
        s.host_write(sfr::DATA_REG0 + i as u8, v);
    }
    s.host_write(sfr::CTRL_WR, ws2812::CMD_SEND);
    let (mut bits, mut last, mut run) = (Vec::new(), false, 0);
    s.run_until(80_000_000, |s| {
        let level = s.level(0);
        if level {
            run += 1;
        } else if last {
            bits.push(run > 28);
            run = 0;
        }
        last = level;
        s.irq()
    })
    .unwrap()
    .expect("frame completes");
    let bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().fold(0, |b, &x| b << 1 | u8::from(x)))
        .collect();
    assert_eq!(bytes, frame);
}

// ---------------------------------------------------------------- 1-Wire

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Idle,
    RomCommand,
    ReadRom,
    MatchRom,
    Search(u8),
    Function,
    Send,
}

struct Device {
    rom: [u8; 8],
    data: Vec<u8>,
    phase: Phase,
    bits: u64,
    count: u32,
    converted: bool,
}

impl Device {
    fn new(family: u8, serial: u8) -> Self {
        let mut rom = [family, serial, 0x10, 0x20, 0, 0, 0, 0];
        rom[7] = onewire::crc8(&rom[..7]);
        let mut scratch = vec![0x50, 0x05, 0x4b, 0x46, 0x7f, 0xff, 0x0c, 0x10, 0];
        scratch[8] = onewire::crc8(&scratch[..8]);
        Self {
            rom,
            data: scratch,
            phase: Phase::Idle,
            bits: 0,
            count: 0,
            converted: false,
        }
    }
    fn rom_bit(&self, n: u32) -> bool {
        self.rom[n as usize / 8] >> (n % 8) & 1 != 0
    }
    /// What this device sends in the coming slot, or None to sample.
    fn sends(&self) -> Option<Option<bool>> {
        match self.phase {
            Phase::Idle => Some(None),
            Phase::ReadRom => Some(Some(self.rom_bit(self.count))),
            Phase::Search(0) => Some(Some(self.rom_bit(self.count))),
            Phase::Search(1) => Some(Some(!self.rom_bit(self.count))),
            Phase::Send => Some(Some(
                self.data[self.count as usize / 8] >> (self.count % 8) & 1 != 0,
            )),
            _ => None,
        }
    }
    fn slot_done(&mut self, received: Option<bool>) {
        let take = |d: &mut Self, bit: bool| {
            d.bits |= u64::from(bit) << d.count;
            d.count += 1;
        };
        match self.phase {
            Phase::RomCommand | Phase::Function | Phase::MatchRom => take(self, received.unwrap()),
            Phase::ReadRom | Phase::Send => self.count += 1,
            Phase::Search(s) if s < 2 => self.phase = Phase::Search(s + 1),
            Phase::Search(_) => {
                if received.unwrap() != self.rom_bit(self.count) {
                    self.phase = Phase::Idle;
                    return;
                }
                self.count += 1;
                self.phase = Phase::Search(0);
                if self.count == 64 {
                    self.to(Phase::Function);
                }
                return;
            }
            Phase::Idle => return,
        }
        match (self.phase, self.count) {
            (Phase::RomCommand, 8) => match self.bits as u8 {
                0x33 => self.to(Phase::ReadRom),
                0x55 => self.to(Phase::MatchRom),
                0xcc => self.to(Phase::Function),
                0xf0 => self.to(Phase::Search(0)),
                _ => self.to(Phase::Idle),
            },
            (Phase::ReadRom, 64) => self.to(Phase::Function),
            (Phase::MatchRom, 64) => {
                let next = if self.bits == u64::from_le_bytes(self.rom) {
                    Phase::Function
                } else {
                    Phase::Idle
                };
                self.to(next)
            }
            (Phase::Function, 8) => match self.bits as u8 {
                0xbe => self.to(Phase::Send),
                0x44 => {
                    self.converted = true;
                    self.to(Phase::Idle)
                }
                _ => self.to(Phase::Idle),
            },
            (Phase::Send, n) if n as usize == self.data.len() * 8 => self.to(Phase::Idle),
            _ => {}
        }
    }
    fn to(&mut self, phase: Phase) {
        self.phase = phase;
        self.bits = 0;
        self.count = 0;
    }
}

/// Devices on IO0 with a pull-up, reacting at 1-Wire standard-speed times.
struct Bus {
    devices: Vec<Device>,
    now: u64,
    master_low: bool,
    fell: u64,
    pull: Vec<(u64, u64)>,
    samples: Vec<(u64, usize)>,
    pending: Vec<usize>,
    stuck_low: bool,
}

impl Bus {
    fn new(devices: Vec<Device>) -> Self {
        Self {
            devices,
            now: 0,
            master_low: false,
            fell: 0,
            pull: Vec::new(),
            samples: Vec::new(),
            pending: Vec::new(),
            stuck_low: false,
        }
    }
    fn step(&mut self, s: &mut Sim) {
        self.now += 1;
        let low = s.driven(0) == Some(false);
        if low && !self.master_low {
            self.fell = self.now;
            // Slot start: transmitting devices pull low for a 0, others sample.
            for (i, d) in self.devices.iter_mut().enumerate() {
                match d.sends() {
                    Some(Some(bit)) => {
                        if !bit {
                            self.pull.push((self.now, self.now + 30 * MHZ));
                        }
                        self.pending.push(i);
                    }
                    Some(None) => {}
                    None => self.samples.push((self.now + 25 * MHZ, i)),
                }
            }
        }
        if !low && self.master_low && self.now - self.fell > 400 * MHZ {
            // Reset: drop slot state, answer with a presence pulse.
            self.samples.clear();
            self.pending.clear();
            for d in &mut self.devices {
                d.to(Phase::RomCommand);
            }
            if !self.devices.is_empty() {
                self.pull.push((self.now + 30 * MHZ, self.now + 150 * MHZ));
            }
        }
        if !low && self.master_low {
            for i in self.pending.drain(..) {
                self.devices[i].slot_done(None);
            }
        }
        self.master_low = low;
        self.pull.retain(|&(_, end)| end > self.now);
        let device_low = self.stuck_low
            || self
                .pull
                .iter()
                .any(|&(from, end)| from <= self.now && self.now < end);
        s.set_external(
            0,
            if device_low {
                External::Low
            } else {
                External::PullUp
            },
        );
        let level = !low && !device_low;
        let now = self.now;
        let due: Vec<usize> = self
            .samples
            .iter()
            .filter(|(t, _)| *t == now)
            .map(|&(_, i)| i)
            .collect();
        self.samples.retain(|(t, _)| *t != now);
        for i in due {
            self.devices[i].slot_done(Some(level));
        }
    }
}

struct Master {
    sim: Sim,
    bus: Bus,
}

impl Master {
    fn new(devices: Vec<Device>) -> Self {
        Self {
            sim: start(onewire::PROGRAM.code),
            bus: Bus::new(devices),
        }
    }
    fn run(&mut self, cmd: u8) -> u8 {
        let bus = &mut self.bus;
        command(&mut self.sim, cmd, 10_000_000, |s| bus.step(s))
    }
    fn reset(&mut self) -> u8 {
        self.run(onewire::CMD_RESET)
    }
    fn write(&mut self, bytes: &[u8]) {
        self.sim.host_write(sfr::DATA_REG0, bytes.len() as u8);
        for (i, b) in bytes.iter().enumerate() {
            self.sim.host_write(sfr::DATA_REG0 + 1 + i as u8, *b);
        }
        assert_eq!(self.run(onewire::CMD_WRITE), onewire::REPLY_OK);
    }
    fn read(&mut self, n: usize) -> Vec<u8> {
        self.sim.host_write(sfr::DATA_REG0, n as u8);
        assert_eq!(self.run(onewire::CMD_READ), onewire::REPLY_OK);
        (0..n)
            .map(|i| self.sim.host_read(sfr::DATA_REG0 + 1 + i as u8))
            .collect()
    }
}

#[test]
fn onewire_reset_reports_presence_absence_and_a_held_bus() {
    let mut m = Master::new(vec![Device::new(0x28, 1)]);
    assert_eq!(m.reset(), onewire::REPLY_OK);
    let mut m = Master::new(vec![]);
    assert_eq!(m.reset(), onewire::REPLY_NO_DEVICE);
    m.bus.stuck_low = true;
    m.bus.step(&mut m.sim);
    assert_eq!(m.reset(), onewire::REPLY_BUS_LOW);
}

#[test]
fn onewire_reads_rom_and_scratchpad() {
    let device = Device::new(0x28, 0x42);
    let (rom, scratch) = (device.rom, device.data.clone());
    let mut m = Master::new(vec![device]);
    assert_eq!(m.reset(), 0);
    m.write(&[onewire::READ_ROM]);
    assert_eq!(m.read(8), rom);
    assert_eq!(m.reset(), 0);
    let mut select = vec![onewire::MATCH_ROM];
    select.extend(rom);
    select.push(0xbe);
    m.write(&select);
    let got = m.read(9);
    assert_eq!(got, scratch);
    assert_eq!(onewire::crc8(&got), 0);
}

#[test]
fn onewire_search_finds_every_device() {
    let devices = vec![
        Device::new(0x28, 3),
        Device::new(0x28, 5),
        Device::new(0x10, 3),
        Device::new(0x3b, 0x80),
    ];
    let mut want: Vec<[u8; 8]> = devices.iter().map(|d| d.rom).collect();
    let mut m = Master::new(devices);
    let mut search = onewire::Search::new();
    let mut found = Vec::new();
    while !search.finished() {
        assert_eq!(m.reset(), 0);
        m.write(&[onewire::SEARCH_ROM]);
        search.begin();
        for bit in 0..64 {
            m.sim
                .host_write(sfr::DATA_REG0, u8::from(search.direction(bit)));
            assert_eq!(m.run(onewire::CMD_TRIPLET), 0);
            let t = onewire::Triplet::from_register(m.sim.host_read(sfr::DATA_REG0));
            search.record(bit, t).unwrap();
        }
        found.push(search.end().unwrap());
        assert!(found.len() <= 4);
    }
    found.sort();
    want.sort();
    assert_eq!(found, want);
}

#[test]
fn onewire_bits_strong_pullup_and_bad_counts() {
    let mut m = Master::new(vec![Device::new(0x28, 9)]);
    assert_eq!(m.reset(), 0);
    m.write(&[onewire::SKIP_ROM]);
    m.sim.host_write(sfr::DATA_REG0, 1);
    m.sim.host_write(sfr::DATA_REG0 + 1, 0x44);
    assert_eq!(m.run(onewire::CMD_WRITE_STRONG), 0);
    assert!(m.bus.devices[0].converted);
    assert_eq!(m.sim.driven(0), Some(true), "strong pull-up holds IO0 high");
    m.sim.host_write(sfr::DATA_REG0, 0);
    assert_eq!(m.run(onewire::CMD_READ), 1, "zero count");
    assert_eq!(m.sim.driven(0), None, "the next command releases the bus");
    m.sim.host_write(sfr::DATA_REG0, 17);
    assert_eq!(m.run(onewire::CMD_WRITE), 1, "count above 16");
    assert_eq!(m.run(99), 1);
    // A lone read slot with an idle device reads 1.
    assert_eq!(m.run(onewire::CMD_READ_BIT), 0);
    assert_eq!(m.sim.host_read(sfr::DATA_REG0), 1);
    m.sim.host_write(sfr::DATA_REG0, 0);
    assert_eq!(m.run(onewire::CMD_WRITE_BIT), 0);
}

#[test]
fn onewire_slot_timing() {
    // Write 0x01: first slot is a 1 (short low), the rest 0 (long low).
    let mut s = start(onewire::PROGRAM.code);
    s.set_external(0, External::PullUp);
    s.host_write(sfr::DATA_REG0, 1);
    s.host_write(sfr::DATA_REG0 + 1, 0x01);
    s.host_write(sfr::CTRL_WR, onewire::CMD_WRITE);
    let (mut lows, mut run, mut slots, mut fell, mut last) =
        (Vec::new(), 0u64, Vec::new(), 0u64, true);
    s.run_until(10_000_000, |s| {
        let level = s.level(0);
        if !level {
            run += 1;
        }
        if level && !last {
            lows.push(run);
            run = 0;
        }
        if !level && last {
            slots.push(s.clocks() - fell);
            fell = s.clocks();
        }
        last = level;
        s.irq()
    })
    .unwrap()
    .unwrap();
    let us = |c: u64| c as f64 / MHZ as f64;
    assert!((6.0..6.5).contains(&us(lows[0])), "{}", us(lows[0]));
    assert!(lows[1..].iter().all(|&l| (60.0..60.5).contains(&us(l))));
    assert!(
        slots[1..].iter().all(|&p| us(p) >= 70.0 && us(p) < 72.0),
        "{slots:?}"
    );
}

// ---------------------------------------------------------------- NEC

/// Run the transmitter and return the envelope as (mark, clocks) runs.
fn transmit(cmd: u8, bytes: [u8; 4]) -> Vec<(bool, u64)> {
    transmit_with(nec::TX_PROGRAM.code, cmd, bytes)
}

fn transmit_with(code: &[u16], cmd: u8, bytes: [u8; 4]) -> Vec<(bool, u64)> {
    let mut s = start(code);
    for (i, b) in bytes.into_iter().enumerate() {
        s.host_write(sfr::DATA_REG0 + i as u8, b);
    }
    s.host_write(sfr::CTRL_WR, cmd);
    // A mark is any carrier edge within the last carrier period.
    let (mut runs, mut last_edge, mut mark, mut since, mut level) =
        (Vec::new(), None, false, 0u64, false);
    s.run_until(150 * 1000 * MHZ, |s| {
        let t = s.clocks();
        if s.level(0) != level {
            level = s.level(0);
            last_edge = Some(t);
        }
        let now_mark = last_edge.is_some_and(|e: u64| t - e < 700);
        if now_mark != mark {
            runs.push((mark, t - since));
            since = t;
            mark = now_mark;
        }
        s.irq()
    })
    .unwrap()
    .expect("transmission completes");
    let t = s.clocks();
    runs.push((mark, t - since));
    runs.remove(0);
    runs
}

#[test]
fn nec_transmitter_timing_and_carrier() {
    let runs = transmit(nec::CMD_FRAME, nec::encode(0x04, 0x08));
    let us: Vec<(bool, u64)> = runs.iter().map(|&(m, c)| (m, c / MHZ)).collect();
    assert_eq!(runs.len(), 2 + 64 + 1, "{us:?}");
    // The envelope detector stretches marks by up to one carrier half period.
    let near = |got: u64, want: u64| got.abs_diff(want) * 100 <= want * 2 + 1500;
    assert!(
        us[0].0 && near(us[0].1, 8992) && !us[1].0 && near(us[1].1, 4496),
        "{:?}",
        &us[..2]
    );
    let mut bits = Vec::new();
    for pair in us[2..66].chunks(2) {
        assert!(pair[0].0 && near(pair[0].1, 562), "{pair:?}");
        bits.push(near(pair[1].1, 1686));
        assert!(near(pair[1].1, 562) || near(pair[1].1, 1686), "{pair:?}");
    }
    let bytes: Vec<u8> = bits
        .chunks(8)
        .map(|c| c.iter().rev().fold(0, |b, &x| b << 1 | u8::from(x)))
        .collect();
    assert_eq!(bytes, nec::encode(0x04, 0x08));
    // Carrier: 38 kHz square wave.
    let mut s = start(nec::TX_PROGRAM.code);
    s.host_write(sfr::CTRL_WR, nec::CMD_REPEAT);
    s.run(1000 * MHZ).unwrap();
    let mut edges = Vec::new();
    let mut level = s.level(0);
    for t in 0..20_000u64 {
        s.clock();
        if s.level(0) != level {
            level = s.level(0);
            edges.push(t);
        }
    }
    assert!(edges.windows(2).all(|w| w[1] - w[0] == 632), "{edges:?}");
}

/// Feed an envelope into the receiver as an active-low module output.
fn receive(rx: &mut Sim, runs: &[(bool, u64)]) -> Option<u8> {
    let mut answer = None;
    for &(mark, clocks) in runs.iter().chain([(false, 20_000 * MHZ)].iter()) {
        rx.set_external(0, if mark { External::Low } else { External::High });
        for _ in 0..clocks {
            rx.clock();
            if rx.irq() && answer.is_none() {
                answer = Some(rx.host_read(sfr::CTRL_RD));
            }
        }
    }
    answer
}

#[test]
fn nec_receiver_decodes_the_transmitter() {
    let mut rx = start(nec::RX_PROGRAM.code);
    rx.set_external(0, External::High);
    rx.run(1000).unwrap();
    for (address, command) in [(0x04u16, 0x08u8), (0x1234, 0xa5), (0xff, 0)] {
        let runs = transmit(nec::CMD_FRAME, nec::encode(address, command));
        assert_eq!(receive(&mut rx, &runs), Some(nec::REPLY_FRAME));
        let bytes = [0, 1, 2, 3].map(|i| rx.host_read(sfr::DATA_REG0 + i));
        assert_eq!(nec::decode(bytes), Some(nec::Command { address, command }));
    }
    let runs = transmit(nec::CMD_REPEAT, [0; 4]);
    assert_eq!(receive(&mut rx, &runs), Some(nec::REPLY_REPEAT));
    assert!(!rx.irq(), "the receiver drops SB_INT_REQ after the read");
    // Noise and truncated frames are ignored.
    let mut runs = transmit(nec::CMD_FRAME, nec::encode(1, 2));
    runs.truncate(20);
    assert_eq!(receive(&mut rx, &runs), None);
    assert_eq!(
        receive(&mut rx, &[(true, 300 * MHZ), (false, 300 * MHZ)]),
        None
    );
    // An unread answer is counted when the next one overwrites it.
    let runs = transmit(nec::CMD_REPEAT, [0; 4]);
    for _ in 0..2 {
        for &(mark, clocks) in &runs {
            rx.set_external(0, if mark { External::Low } else { External::High });
            rx.run(clocks).unwrap();
        }
        rx.set_external(0, External::High);
        rx.run(10_000 * MHZ).unwrap();
    }
    assert_eq!(rx.host_read(sfr::DATA_REG0 + nec::REG_OVERRUNS as u8), 1);
}

/// The carrier gate (timer 0 enabled) as (on, clocks) runs, until the reply.
fn gate(code: &[u16], cmd: u8, bytes: [u8; 4]) -> Vec<(bool, u64)> {
    let mut s = start(code);
    for (i, b) in bytes.into_iter().enumerate() {
        s.host_write(sfr::DATA_REG0 + i as u8, b);
    }
    s.host_write(sfr::CTRL_WR, cmd);
    let (mut runs, mut on, mut since) = (Vec::new(), false, s.clocks());
    s.run_until(150 * 1000 * MHZ, |s| {
        let now = s.peek(sfr::TIMER_CTRL) >> sfr::timer::TMR0_ENABLE & 1 != 0;
        if now != on {
            runs.push((on, s.clocks() - since));
            since = s.clocks();
            on = now;
        }
        s.irq()
    })
    .unwrap()
    .expect("transmission completes");
    runs.remove(0);
    runs
}

#[test]
fn nec_rust_transmitter_matches_the_assembly_one() {
    const UNIT: u64 = 27_000; // 562.5 us
    for (cmd, bytes) in [
        (nec::CMD_FRAME, nec::encode(0x04, 0x08)),
        (nec::CMD_FRAME, nec::encode(0x1234, 0xa5)),
        (nec::CMD_REPEAT, [0; 4]),
    ] {
        let asm = gate(nec::TX_PROGRAM.code, cmd, bytes);
        let rust = gate(nec::tx::PROGRAM.code, cmd, bytes);
        assert_eq!(asm.len(), rust.len());
        for (a, r) in asm.iter().zip(&rust) {
            let units = (r.1 + UNIT / 2) / UNIT;
            // The Rust program's marks and spaces are whole units within a
            // few clocks of call overhead; the assembly one's within 1 us
            // per unit (its DELAY_US units are 26999 clocks).
            assert!(r.1.abs_diff(units * UNIT) <= 40, "rust {r:?}");
            assert!(
                a.0 == r.0 && a.1.abs_diff(r.1) <= units * MHZ,
                "{a:?} vs {r:?}"
            );
        }
    }
    // The carrier is the same 37.97 kHz square wave.
    let mut s = start(nec::tx::PROGRAM.code);
    s.host_write(sfr::CTRL_WR, nec::tx::CMD_REPEAT);
    s.run(1000 * MHZ).unwrap();
    let mut edges = Vec::new();
    let mut level = s.level(0);
    for t in 0..20_000u64 {
        s.clock();
        if s.level(0) != level {
            level = s.level(0);
            edges.push(t);
        }
    }
    assert!(edges.windows(2).all(|w| w[1] - w[0] == 632), "{edges:?}");
    // The assembly receiver decodes it, and unknown commands answer 1.
    let mut rx = start(nec::RX_PROGRAM.code);
    rx.set_external(0, External::High);
    rx.run(1000).unwrap();
    for (address, command) in [(0x55u16, 0x3cu8), (0xbeef, 0x01)] {
        let runs = transmit_with(
            nec::tx::PROGRAM.code,
            nec::CMD_FRAME,
            nec::encode(address, command),
        );
        assert_eq!(receive(&mut rx, &runs), Some(nec::REPLY_FRAME));
        let bytes = [0, 1, 2, 3].map(|i| rx.host_read(sfr::DATA_REG0 + i));
        assert_eq!(nec::decode(bytes), Some(nec::Command { address, command }));
    }
    let mut s = start(nec::tx::PROGRAM.code);
    s.host_write(sfr::CTRL_WR, 9);
    s.run_until(1000, Sim::irq).unwrap().unwrap();
    assert_eq!(
        s.host_read(sfr::CTRL_RD),
        weird_pioc_programs::REPLY_BAD_COMMAND
    );
    std::println!(
        "nec tx: asm {} words, rust {} words",
        nec::TX_PROGRAM.len(),
        nec::tx::PROGRAM.len()
    );
}
