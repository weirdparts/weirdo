//! `#[program]` modules run in the simulator and agree with Rust semantics.
use weird_pioc::{sfr, sim::Sim};
use weird_pioc_macros::program;

#[program]
mod calc {
    pub static mut A8: u8 = 0;
    pub static mut B8: u8 = 0;
    pub static mut R8: u8 = 0;
    pub static mut A16: u16 = 0;
    pub static mut B16: u16 = 0;
    pub static mut R16: u16 = 0;
    pub static mut ARR: [u8; 4] = [1, 2, 3, 4];

    pub const UNKNOWN: u8 = 0xEE;

    fn main() -> ! {
        loop {
            let op = host::recv();
            let a = A8;
            let b = B8;
            R8 = match op {
                0 => a + b,
                1 => a - b,
                2 => a & b,
                3 => a | b,
                4 => a ^ b,
                5 => !a,
                6 => a << 3,
                7 => a >> 5,
                8 => a * 10,
                9 => a / 4,
                10 => a % 8,
                11 => (a == b) as u8,
                12 => (a != b) as u8,
                13 => (a < b) as u8,
                14 => (a <= b) as u8,
                15 => (a > b) as u8,
                16 => (a >= b) as u8,
                17 => (a < 100) as u8,
                18 => (200 < a) as u8,
                19 => (a >= 37 && b <= 200 || a == 7) as u8,
                20 => {
                    if a & 0x10 != 0 {
                        1
                    } else {
                        0
                    }
                }
                21 => a.wrapping_sub(b).wrapping_add(3),
                22 => helper(a, b),
                23 => max(a, b),
                24 => {
                    ARR[b & 3] = a;
                    ARR[0] + ARR[1] + ARR[2] + ARR[3]
                }
                25 => count_bits(a),
                26 => (a + 1) * 3 + b,
                27 => (a - b) - (b - a),
                28 => ARR[a & 3],
                29 => (a > 3 && !(b == 9)) as u8 + (a == 0 || b > a) as u8,
                30..=33 => op - 30,
                34 | 35 => 100,
                _ => UNKNOWN,
            };
            R16 = match op {
                0 => A16 + B16,
                1 => A16 - B16,
                2 => A16 & B16,
                3 => A16 | B16,
                4 => A16 ^ B16,
                5 => A16 << 3,
                6 => A16 >> 9,
                7 => A16 + 1000,
                8 => A16 - 1,
                9 => (A16 < B16) as u16,
                10 => (A16 == B16) as u16,
                11 => (A16 >= B16) as u16,
                12 => (A16 > 999) as u16,
                13 => A16 >> 8,
                14 => a as u16 + B16,
                15 => wide(A16, b),
                16 => (A16 as u8) as u16,
                17 => ((A16 >> 8) as u8) as u16,
                18 => !A16,
                19 => A16 * 4 + B16 / 2,
                20 => (B16 - A16) + (A16 - B16) + 7,
                _ => 0xBEEF,
            };
            host::reply(op);
        }
    }

    fn helper(x: u8, y: u8) -> u8 {
        let mut t = x;
        t += y;
        t ^ 0x55
    }

    #[inline]
    fn max(x: u8, y: u8) -> u8 {
        if x > y { x } else { y }
    }

    fn count_bits(v: u8) -> u8 {
        let mut v = v;
        let mut n = 0;
        while v != 0 {
            n += v & 1;
            v >>= 1;
        }
        n
    }

    fn wide(x: u16, y: u8) -> u16 {
        if x < 1000 {
            return x + y as u16;
        }
        x - 1000
    }
}

fn start(code: &[u16]) -> Sim {
    let mut s = Sim::with_program(code);
    s.host_write(
        sfr::SYS_CFG,
        1 | 1 << sfr::sys::MST_IO_EN0 | 1 << sfr::sys::MST_IO_EN1,
    );
    s.run(400).unwrap();
    s
}

/// Send `command` and return the reply, checking the program drops its interrupt.
fn transact(s: &mut Sim, command: u8, limit: u64) -> u8 {
    s.host_write(sfr::CTRL_WR, command);
    let done = s.run_until(limit, Sim::irq).unwrap();
    assert!(done.is_some(), "no reply to {command} (pc {:#x})", s.pc());
    let reply = s.host_read(sfr::CTRL_RD);
    s.run(20).unwrap();
    assert!(!s.irq());
    reply
}

fn expect8(op: u8, a: u8, b: u8, arr: &mut [u8; 4]) -> u8 {
    let helper = (a.wrapping_add(b)) ^ 0x55;
    match op {
        0 => a.wrapping_add(b),
        1 => a.wrapping_sub(b),
        2 => a & b,
        3 => a | b,
        4 => a ^ b,
        5 => !a,
        6 => a << 3,
        7 => a >> 5,
        8 => a.wrapping_mul(10),
        9 => a / 4,
        10 => a % 8,
        11 => (a == b) as u8,
        12 => (a != b) as u8,
        13 => (a < b) as u8,
        14 => (a <= b) as u8,
        15 => (a > b) as u8,
        16 => (a >= b) as u8,
        17 => (a < 100) as u8,
        18 => (200 < a) as u8,
        19 => (a >= 37 && b <= 200 || a == 7) as u8,
        20 => (a & 0x10 != 0) as u8,
        21 => a.wrapping_sub(b).wrapping_add(3),
        22 => helper,
        23 => a.max(b),
        24 => {
            arr[usize::from(b & 3)] = a;
            arr.iter().fold(0u8, |s, v| s.wrapping_add(*v))
        }
        25 => a.count_ones() as u8,
        26 => a.wrapping_add(1).wrapping_mul(3).wrapping_add(b),
        27 => a.wrapping_sub(b).wrapping_sub(b.wrapping_sub(a)),
        28 => arr[usize::from(a & 3)],
        29 => (a > 3 && b != 9) as u8 + (a == 0 || b > a) as u8,
        30..=33 => op - 30,
        34 | 35 => 100,
        _ => 0xEE,
    }
}

fn expect16(op: u8, x: u16, y: u16, a: u8, b: u8) -> u16 {
    match op {
        0 => x.wrapping_add(y),
        1 => x.wrapping_sub(y),
        2 => x & y,
        3 => x | y,
        4 => x ^ y,
        5 => x << 3,
        6 => x >> 9,
        7 => x.wrapping_add(1000),
        8 => x.wrapping_sub(1),
        9 => (x < y) as u16,
        10 => (x == y) as u16,
        11 => (x >= y) as u16,
        12 => (x > 999) as u16,
        13 => x >> 8,
        14 => u16::from(a).wrapping_add(y),
        15 => {
            if x < 1000 {
                x + u16::from(b)
            } else {
                x - 1000
            }
        }
        16 => x & 0xff,
        17 => x >> 8,
        18 => !x,
        19 => x.wrapping_mul(4).wrapping_add(y / 2),
        20 => y
            .wrapping_sub(x)
            .wrapping_add(x.wrapping_sub(y))
            .wrapping_add(7),
        _ => 0xBEEF,
    }
}

#[test]
fn byte_and_word_operations_match_rust() {
    let mut s = start(calc::PROGRAM.code);
    let mut arr = [1u8, 2, 3, 4];
    let values8 = [
        0u8, 1, 2, 3, 7, 9, 15, 16, 37, 99, 100, 101, 127, 128, 199, 200, 201, 254, 255,
    ];
    let values16 = [
        0u16, 1, 255, 256, 999, 1000, 1001, 0x1234, 0x7fff, 0x8000, 0xff00, 0xfffe, 0xffff,
    ];
    let mut n = 0;
    for (i, &a) in values8.iter().enumerate() {
        for &b in values8.iter().skip(i % 3).step_by(2) {
            let x = values16[(i + usize::from(b)) % values16.len()];
            let y = values16[(i * 7 + usize::from(a)) % values16.len()];
            for op in 0..=36u8 {
                s.set(calc::A8, a);
                s.set(calc::B8, b);
                s.set(calc::A16, x);
                s.set(calc::B16, y);
                assert_eq!(transact(&mut s, op, 20_000), op);
                let want = expect8(op, a, b, &mut arr);
                assert_eq!(s.get(calc::R8), want, "u8 op {op} a={a} b={b}");
                assert_eq!(
                    s.get(calc::R16),
                    expect16(op, x, y, a, b),
                    "u16 op {op} x={x} y={y} a={a} b={b}"
                );
                assert_eq!(s.get(calc::ARR), arr);
                n += 1;
            }
        }
    }
    assert!(n > 3000, "{n}");
    assert_eq!(calc::UNKNOWN, 0xEE);
}

#[program]
mod flow {
    pub static mut OUT: [u8; 8] = [0; 8];
    pub static mut WIDE: u16 = 0;
    pub static mut FLAG: bool = false;

    fn main() -> ! {
        loop {
            match host::recv() {
                1 => {
                    // Inclusive and exclusive ranges, including the full u8 range.
                    let mut sum: u16 = 0;
                    for i in 0..=255 {
                        sum += i as u16;
                    }
                    WIDE = sum;
                    let mut n = 0;
                    for _ in 0..256 {
                        n += 1;
                    }
                    OUT[0] = n;
                    let mut m: u8 = 0;
                    for i in 3..7 {
                        m += i;
                    }
                    OUT[1] = m;
                    let mut k = 0;
                    for i in 10..10 {
                        k += i;
                    }
                    OUT[2] = k;
                }
                2 => {
                    // break/continue, labels and nested loops.
                    let mut hits = 0;
                    'outer: for i in 1..10 {
                        if i == 2 {
                            continue;
                        }
                        let mut j = 0;
                        loop {
                            j += 1;
                            if j == i {
                                break;
                            }
                            if i == 8 {
                                break 'outer;
                            }
                            hits += 1;
                        }
                    }
                    OUT[3] = hits;
                    let mut w: u16 = 0;
                    let limit: u16 = 700;
                    for i in 600..limit {
                        w += i & 1;
                    }
                    WIDE = w;
                }
                3 => {
                    let mut total = 0;
                    while total < 18 {
                        if let Some(c) = host::try_recv() {
                            total += c;
                            host::reply(c);
                        }
                    }
                    OUT[4] = total;
                    // Take whatever else arrives promptly, then stop.
                    let mut extra = 0;
                    delay_us(5);
                    while let Some(c) = host::try_recv() {
                        extra += c;
                        host::reply(c);
                        delay_us(5);
                    }
                    OUT[7] = extra;
                }
                4 => {
                    FLAG = !FLAG;
                    IO0.set_output();
                    IO0.set(FLAG);
                    OUT[5] = IO0.is_high() as u8;
                    IO1.set_output();
                    IO1.set(OUT[5] & 1 == 0);
                    OUT[6] = IO1.is_low() as u8;
                }
                _ => {}
            }
            host::reply(0xA5);
        }
    }
}

#[test]
fn loops_ranges_and_pins() {
    let mut s = start(flow::PROGRAM.code);
    assert_eq!(transact(&mut s, 1, 100_000), 0xA5);
    let out = s.get(flow::OUT);
    assert_eq!(s.get(flow::WIDE), 255 * 128);
    assert_eq!(out[..3], [0, 3 + 4 + 5 + 6, 0], "256 passes wrap to 0");
    assert_eq!(transact(&mut s, 2, 100_000), 0xA5);
    let mut hits = 0;
    'outer: for i in 1..10 {
        if i == 2 {
            continue;
        }
        let mut j = 0;
        loop {
            j += 1;
            if j == i {
                break;
            }
            if i == 8 {
                break 'outer;
            }
            hits += 1;
        }
    }
    assert_eq!(s.get(flow::OUT)[3], hits);
    assert_eq!(s.get(flow::WIDE), 50);
    for round in 0..4 {
        assert_eq!(transact(&mut s, 4, 1000), 0xA5);
        let high = round % 2 == 0;
        assert_eq!(s.level(0), high);
        assert_eq!(s.get(flow::FLAG), high);
        assert_eq!(s.get(flow::OUT)[5], u8::from(high));
        assert_eq!(s.level(1), !high);
        assert_eq!(s.get(flow::OUT)[6], u8::from(high));
    }
}

#[test]
fn while_let_drains_commands() {
    let mut s = start(flow::PROGRAM.code);
    s.host_write(sfr::CTRL_WR, 3);
    s.run(200).unwrap();
    for c in [5u8, 6, 7] {
        assert_eq!(transact(&mut s, c, 1000), c);
    }
    assert_eq!(transact(&mut s, 9, 1000), 9);
    assert_eq!(transact(&mut s, 2, 1000), 2);
    // Nothing more: the loop ends and the final answer comes.
    s.run_until(2000, Sim::irq).unwrap().unwrap();
    assert_eq!(s.host_read(sfr::CTRL_RD), 0xA5);
    assert_eq!(s.get(flow::OUT)[4], 18);
    assert_eq!(s.get(flow::OUT)[7], 11);
}

#[program(clock_hz = 48_000_000)]
mod timing {
    pub static mut US: u8 = 0;
    pub static mut US16: u16 = 0;

    fn main() -> ! {
        IO0.set_output();
        loop {
            match host::recv() {
                1 => {
                    IO0.set_high();
                    delay_us(10);
                    IO0.set_low();
                }
                2 => {
                    IO0.set_high();
                    delay_us(US);
                    IO0.set_low();
                }
                3 => {
                    IO0.set_high();
                    delay_us(US16);
                    IO0.set_low();
                }
                4 => {
                    IO0.set_high();
                    delay_ns(500);
                    IO0.set_low();
                }
                _ => {}
            }
            host::reply(0);
        }
    }
}

/// Clocks IO0 stays high after `command`.
fn pulse(s: &mut Sim, command: u8) -> u64 {
    s.host_write(sfr::CTRL_WR, command);
    s.run_until(100_000, |s| s.level(0))
        .unwrap()
        .expect("no pulse");
    let width = s
        .run_until(10_000_000, |s| !s.level(0))
        .unwrap()
        .expect("no end");
    s.run_until(1000, Sim::irq).unwrap();
    s.host_read(sfr::CTRL_RD);
    s.run(20).unwrap();
    width
}

#[test]
fn delays_are_clock_exact() {
    let mut s = start(timing::PROGRAM.code);
    // BS .. BC: the delay plus the BC's own clock.
    assert_eq!(pulse(&mut s, 1), 480 + 1);
    assert_eq!(pulse(&mut s, 4), 24 + 1);
    let mut base = None;
    for us in [0u8, 1, 2, 3, 50, 255] {
        s.set(timing::US, us);
        let w = pulse(&mut s, 2);
        let fixed = *base.get_or_insert(w);
        assert_eq!(w, fixed + 48 * u64::from(us), "delay_us({us})");
    }
    let mut base = None;
    for us in [0u16, 1, 255, 256, 1000, 4097] {
        s.set(timing::US16, us);
        let w = pulse(&mut s, 3);
        let fixed = *base.get_or_insert(w);
        assert_eq!(w, fixed + 48 * u64::from(us), "delay_us({us}u16)");
    }
}

/// The square-wave program and simulator snippet from the PIOC programs guide.
#[program]
mod square {
    /// Half period in microseconds; the host may change it at any time.
    pub static mut HALF_US: u16 = 500;
    /// Completed periods, wrapping at 65536.
    pub static mut PERIODS: u16 = 0;

    fn main() -> ! {
        IO0.set_output();
        loop {
            IO0.toggle();
            delay_us(HALF_US);
            if IO0.is_low() {
                PERIODS += 1;
            }
            // Answer a ping with ping + 1.
            if let Some(ping) = host::try_recv() {
                host::send(ping + 1);
            }
            if !host::reply_pending() {
                host::clear_interrupt();
            }
        }
    }
}

#[test]
fn guide_square_wave() -> Result<(), weird_pioc::sim::Fault> {
    let mut sim = Sim::with_program(square::PROGRAM.code);
    sim.host_write(sfr::SYS_CFG, 0b0101); // clock on, IO0 to the PIOC
    sim.run(100)?; // let the statics initialize
    sim.set(square::HALF_US, 10);
    sim.host_write(sfr::CTRL_WR, 41);
    sim.run_until(50_000, Sim::irq)?;
    assert_eq!(sim.host_read(sfr::CTRL_RD), 42);
    // High for 10 us (480 clocks) plus the rest of the loop.
    sim.run_until(50_000, |s| !s.level(0))?;
    sim.run_until(50_000, |s| s.level(0))?;
    let high = sim.run_until(50_000, |s| !s.level(0))?.unwrap();
    assert_eq!(high, 480 + 22);
    sim.run(100)?;
    assert!(!sim.irq(), "interrupt dropped after the read");
    let before = sim.get(square::PERIODS);
    sim.run(48 * 100)?;
    let periods = sim.get(square::PERIODS).wrapping_sub(before);
    assert!((4..=5).contains(&periods), "{periods}");
    Ok(())
}

/// The UART transmitter from the language reference.
#[program]
mod uart_tx {
    /// Clocks per bit: 48 MHz / 115200 baud, rounded.
    pub const BIT: u16 = 417;

    fn main() -> ! {
        IO0.set_high(); // idle high
        IO0.set_output();
        loop {
            let mut byte = host::recv();
            IO0.set_low(); // start bit
            delay_cycles(BIT - 5);
            for _ in 0..8 {
                IO0.set(byte & 1 != 0); // LSB first; the pin changes on set()'s last clock
                byte >>= 1;
                delay_cycles(BIT - 8);
            }
            delay_cycles(3);
            IO0.set_high(); // stop bit
            delay_cycles(BIT);
            host::reply(0);
        }
    }
}

#[test]
fn guide_uart_bits_are_clock_exact() {
    let mut s = start(uart_tx::PROGRAM.code);
    for byte in [0x55u8, 0x00, 0xff, 0xa3, 0x01, 0x80] {
        s.host_write(sfr::CTRL_WR, byte);
        // Sample each bit cell at its middle, and record every edge.
        s.run_until(10_000, |s| !s.level(0))
            .unwrap()
            .expect("start bit");
        let mut edges = vec![0u64];
        let mut bits = Vec::new();
        let mut last = false;
        let bit = u64::from(uart_tx::BIT);
        for t in 1..=bit * 10 {
            s.clock();
            let level = s.level(0);
            if level != last {
                edges.push(t);
                last = level;
            }
            if t % bit == bit / 2 {
                bits.push(level);
            }
        }
        assert!(!bits[0], "start");
        let got = (1..9).fold(0u8, |b, i| b | u8::from(bits[i]) << (i - 1));
        assert_eq!(got, byte);
        assert!(bits[9], "stop");
        for e in &edges {
            assert_eq!(e % bit, 0, "edge at {e} for {byte:#04x}: {edges:?}");
        }
        s.run_until(10_000, Sim::irq).unwrap().unwrap();
        s.host_read(sfr::CTRL_RD);
        s.run(50).unwrap();
    }
}

/// The command interpreter from the language reference.
#[program]
mod lamp {
    pub const CMD_ON: u8 = 1;
    pub const CMD_OFF: u8 = 2;
    pub const CMD_BLINK: u8 = 3;

    /// Blink count for CMD_BLINK.
    pub static mut COUNT: u8 = 3;

    fn main() -> ! {
        IO0.set_output();
        loop {
            let answer = match host::recv() {
                CMD_ON => {
                    IO0.set_high();
                    0
                }
                CMD_OFF => {
                    IO0.set_low();
                    0
                }
                CMD_BLINK => blink(COUNT),
                _ => 0xff,
            };
            host::reply(answer);
        }
    }

    fn blink(n: u8) -> u8 {
        for _ in 0..n {
            IO0.set_high();
            delay_ms(100);
            IO0.set_low();
            delay_ms(100);
        }
        n
    }
}

#[test]
fn guide_lamp() {
    let mut s = start(lamp::PROGRAM.code);
    assert_eq!(transact(&mut s, lamp::CMD_ON, 1000), 0);
    assert!(s.level(0));
    assert_eq!(transact(&mut s, lamp::CMD_OFF, 1000), 0);
    assert!(!s.level(0));
    assert_eq!(transact(&mut s, 9, 1000), 0xff);
    s.set(lamp::COUNT, 2);
    s.host_write(sfr::CTRL_WR, lamp::CMD_BLINK);
    let clocks = s.run_until(30_000_000, Sim::irq).unwrap().unwrap();
    assert_eq!(s.host_read(sfr::CTRL_RD), 2);
    // Two blinks of 100 ms on and 100 ms off.
    assert!((19_200_000..19_201_000).contains(&clocks), "{clocks}");
}

/// The SRAM table from the language reference.
#[program]
mod table {
    /// First word of the table, written by the host.
    pub static START: u16 = 0;
    pub static LEN: u8 = 0;

    fn main() -> ! {
        loop {
            host::recv();
            let mut sum: u16 = 0;
            let mut addr = START;
            for _ in 0..LEN {
                sum += sram::read(addr);
                addr += 1;
            }
            host::reply(sum as u8);
        }
    }
}

#[test]
fn guide_table() {
    let mut s = Sim::with_program(table::PROGRAM.code);
    let start_word = table::PROGRAM.len();
    s.load(start_word, &[10, 20, 30]).unwrap();
    s.host_write(sfr::SYS_CFG, 1);
    s.run(100).unwrap();
    s.set(table::START, start_word as u16);
    s.set(table::LEN, 3);
    assert_eq!(transact(&mut s, 0, 10_000), 60);
}

#[program]
mod sample {
    timing! {
        IO0 low: 1..=15 us;
        IO0 falls -> sample: 13..=15 us;
        IO0 period: 60 us..;
        waits: ..=100 us;
    }
    pub static mut BITS: u8 = 0;

    fn main() -> ! {
        loop {
            host::recv();
            IO0.set_low();
            IO0.set_output();
            delay_us(2);
            IO0.set_input();
            delay_us(11);
            mark!(sample);
            #[equal_time]
            if IO0.is_high() {
                BITS += 1;
            }
            delay_us(50);
        }
    }
}

#[test]
fn rules_and_marks_add_no_code() {
    let mut sim = Sim::with_program(sample::PROGRAM.code);
    sim.host_write(sfr::SYS_CFG, 0b0101);
    sim.host_write(sfr::CTRL_WR, 1);
    sim.run_until(1000, |s| s.driven(0) == Some(false))
        .unwrap()
        .unwrap();
    let start = sim.clocks();
    sim.run_until(1000, |s| s.driven(0).is_none())
        .unwrap()
        .unwrap();
    assert!((96..=100).contains(&(sim.clocks() - start)));
}

#[program]
mod tally {
    /// Bytes to add.
    pub static INPUT: Queue<4> = Queue::new();
    pub static ECHO: Queue<8> = Queue::new();
    static mut TOTAL: u16 = 0;

    /// Forget what came before.
    #[command]
    fn restart(from: u16, twice: bool) {
        TOTAL = from;
        if twice {
            TOTAL += from;
        }
    }
    #[command]
    pub fn total() -> u16 {
        TOTAL
    }
    #[command]
    fn sum(bytes: [u8; 3]) -> u8 {
        bytes[0] + bytes[1] + bytes[2]
    }
    #[command]
    fn is_even() -> bool {
        TOTAL & 1 == 0
    }

    fn main() {
        loop {
            host::poll();
            if let Some(byte) = INPUT.pop() {
                TOTAL += byte as u16;
                ECHO.push(byte);
            }
        }
    }
}

#[test]
fn the_host_calls_commands_and_fills_queues() {
    let mut sim = Sim::with_program(tally::PROGRAM.code);
    sim.host_write(sfr::SYS_CFG, 1);
    sim.run(200).unwrap();
    assert_eq!(sim.call(tally::restart(300, true), 1000), Ok(Some(())));
    assert_eq!(sim.call(tally::total(), 1000), Ok(Some(600)));
    assert_eq!(sim.call(tally::sum([1, 2, 4]), 1000), Ok(Some(7)));
    assert_eq!(sim.call(tally::is_even(), 1000), Ok(Some(true)));
    assert_eq!(tally::INPUT.free(&mut sim), 4);
    assert!((1..=4).all(|byte| tally::INPUT.push(&mut sim, byte)));
    assert!(!tally::INPUT.push(&mut sim, 9));
    sim.run(1000).unwrap();
    assert_eq!(tally::ECHO.len(&mut sim), 4);
    let echo: Vec<u8> = std::iter::from_fn(|| tally::ECHO.pop(&mut sim)).collect();
    assert_eq!(echo, [1, 2, 3, 4]);
    assert_eq!(sim.call(tally::total(), 1000), Ok(Some(610)));
    // It takes longer than that.
    assert_eq!(sim.call(tally::total(), 3), Ok(None));
}
