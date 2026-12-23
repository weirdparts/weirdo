//! The hardware self-test probe's PIOC program: its generated header is
//! current, and the timings the sketch expects come from this simulator.
use std::path::Path;
use weird_pioc::{asm, sfr, sim::Sim};

const PROBE: &str = "../../docs/internal/development/runtime-probes/ch32-pioc-selftest";

fn program() -> Vec<u16> {
    asm::assemble_file(&Path::new(PROBE).join("probe.asm"))
        .unwrap_or_else(|e| panic!("{e}"))
        .code
}

fn header_words(name: &str) -> Vec<u16> {
    let header = std::fs::read_to_string(Path::new(PROBE).join("src").join(name)).unwrap();
    header
        .lines()
        .filter(|l| l.trim_start().starts_with("0x"))
        .flat_map(|l| {
            l.split("//")
                .next()
                .unwrap()
                .split(',')
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(|w| u16::from_str_radix(&w[2..], 16).unwrap())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn generated_headers_match_their_sources() {
    assert_eq!(
        header_words("probe.h"),
        program(),
        "regenerate src/probe.h with `weirdo pioc asm probe.asm --name PROBE -o src/probe.h`"
    );
    assert_eq!(
        header_words("ws2812.h"),
        weird_pioc_programs::ws2812::PROGRAM.code,
        "regenerate src/ws2812.h from crates/weird-pioc-programs/asm/ws2812.asm"
    );
}

fn start() -> Sim {
    let mut s = Sim::with_program(&program());
    s.host_write(sfr::SYS_CFG, 1 | 1 << sfr::sys::MST_IO_EN0);
    s.run(100).unwrap();
    s
}

/// Clocks from the command write to SB_INT_REQ, and the reply.
fn timed(s: &mut Sim, cmd: u8) -> (u64, u8) {
    s.host_write(sfr::CTRL_WR, cmd);
    let n = s.run_until(100_000_000, Sim::irq).unwrap().expect("reply");
    let reply = s.host_read(sfr::CTRL_RD);
    s.run(20).unwrap();
    (n, reply)
}

/// The sketch's check 5 loop: 256 echoes of bytes 0x20..=0xFF, never one of
/// the program's commands (the first two hardware runs wrapped into them).
#[test]
fn echo_loop_only_sends_echo_bytes() {
    let mut s = start();
    for i in 0..256u32 {
        let command = 0x20 + (i % 0xe0) as u8;
        assert!(command >= 0x20);
        assert_eq!(
            timed(&mut s, command).1,
            command.wrapping_add(1),
            "{command:#x}"
        );
    }
}

#[test]
fn timings_the_sketch_checks() {
    let mut s = start();
    assert_eq!(timed(&mut s, 0x41), (18, 0x42));
    // TIMED: 771 clocks per REG0 unit plus a fixed overhead.
    s.host_write(sfr::DATA_REG0, 200);
    let (n200, r) = timed(&mut s, 5);
    s.host_write(sfr::DATA_REG0, 100);
    let (n100, _) = timed(&mut s, 5);
    assert_eq!(r, 5);
    assert_eq!(n200 - n100, 100 * 771, "CLR + 256 DECSZ/JMP + DECSZ/JMP");
    // SQUARE: period and duty.
    s.host_write(sfr::DATA_REG0, 1);
    s.host_write(sfr::CTRL_WR, 6);
    let (mut rises, mut high, mut last) = (Vec::new(), 0u64, s.level(0));
    s.run_until(5_000_000, |s| {
        let level = s.level(0);
        if level && !last {
            rises.push(s.clocks());
        }
        high += u64::from(level);
        last = level;
        s.irq()
    })
    .unwrap()
    .unwrap();
    let periods: Vec<u64> = rises.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(periods.iter().all(|&p| p == 4791), "{:?}", &periods[..4]);
    assert_eq!(rises.len(), 256);
    assert_eq!(s.host_read(sfr::CTRL_RD), 6);
    s.run(20).unwrap();
    // Timer PWM: 25 % high at 48 MHz / 64 / 256.
    let (_, r) = timed(&mut s, 8);
    assert_eq!(r, 8);
    let mut high = 0;
    let span = 64 * 256 * 20;
    for _ in 0..span {
        s.clock();
        high += u64::from(s.level(0));
    }
    assert_eq!(high * 100 / span, 25);
    // Timer mode: output toggles every 128 * 1024 clocks.
    timed(&mut s, 9);
    let (mut edges, mut last) = (Vec::new(), s.level(0));
    for _ in 0..1_000_000 {
        s.clock();
        if s.level(0) != last {
            last = s.level(0);
            edges.push(s.clocks());
        }
    }
    assert!(
        edges.windows(2).all(|w| w[1] - w[0] == 128 * 1024),
        "{edges:?}"
    );
    assert_eq!(timed(&mut s, 10).1, 10);
    // RAISE: SB_INT_REQ without a reply; the next command lowers it.
    s.host_write(sfr::CTRL_WR, 7);
    s.run(50).unwrap();
    assert!(s.irq() && s.host_read(sfr::SYS_CFG) & 0x40 == 0);
    s.host_write(sfr::CTRL_WR, 0x20);
    s.run(5).unwrap();
    assert!(!s.irq());
    s.run_until(100, Sim::irq).unwrap().unwrap();
    assert_eq!(s.host_read(sfr::CTRL_RD), 0x21);
    s.run(20).unwrap();
    // INVERT and RELEASE.
    for i in 0..16 {
        s.host_write(sfr::DATA_REG0 + i, i * 17);
    }
    assert_eq!(timed(&mut s, 4).1, 4);
    for i in 0..16 {
        assert_eq!(s.host_read(sfr::DATA_REG0 + 16 + i), !(i * 17));
    }
    assert_eq!(timed(&mut s, 1).1, 1);
    assert!(s.level(0));
    s.set_external(0, weird_pioc::sim::External::PullUp);
    assert_eq!(timed(&mut s, 3).1, 1);
    assert_eq!(s.driven(0), None);
}
