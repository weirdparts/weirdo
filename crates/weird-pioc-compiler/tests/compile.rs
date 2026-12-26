//! Compiler behaviour: exact delays, limits and error messages.
use weird_pioc::{sfr, sim::Sim};
use weird_pioc_compiler::{Compiled, compile_source};

fn build(src: &str) -> Compiled {
    compile_source("test.rs", src).unwrap_or_else(|e| panic!("{e}"))
}

fn error(src: &str) -> String {
    match compile_source("test.rs", src) {
        Ok(c) => panic!("compiled:\n{}", c.asm),
        Err(e) => e,
    }
}

fn start(c: &Compiled) -> Sim {
    let mut s = Sim::with_program(&c.assembly.code);
    s.host_write(sfr::SYS_CFG, 1 | 1 << sfr::sys::MST_IO_EN0);
    s
}

/// Clocks IO0 is high.
fn high_time(s: &mut Sim, limit: u64) -> u64 {
    s.run_until(limit, |s| s.level(0))
        .unwrap()
        .expect("never high");
    s.run_until(limit, |s| !s.level(0))
        .unwrap()
        .expect("never low")
}

#[test]
fn delay_cycles_is_exact() {
    let mut cases: Vec<u64> = (0..40).collect();
    cases.extend([
        100, 767, 768, 769, 770, 771, 772, 773, 1000, 1543, 1544, 1545, 5000, 99_999, 197_632,
        197_633, 197_634, 197_637, 197_638, 400_000, 1_000_003,
    ]);
    for n in cases {
        let c = build(&format!(
            "fn main() {{ IO0.set_output(); IO0.set_high(); delay_cycles({n}); IO0.set_low(); }}"
        ));
        let mut s = start(&c);
        assert_eq!(high_time(&mut s, 2_000_000), n + 1, "delay_cycles({n})");
    }
}

#[test]
fn delay_units_round_to_clocks() {
    for (call, clocks, hz) in [
        ("delay_us(1)", 48, 48_000_000),
        ("delay_ns(300)", 14, 48_000_000),
        ("delay_ms(2)", 96_000, 48_000_000),
        ("delay_us(1)", 24, 24_000_000),
    ] {
        let c = build(&format!(
            "#[pioc::program(clock_hz = {hz})] mod p {{ fn main() {{ IO0.set_output(); IO0.set_high(); {call}; IO0.set_low(); }} }}"
        ));
        assert!(c.asm.contains(&format!("Clock {hz} Hz")));
        let mut s = start(&c);
        assert_eq!(high_time(&mut s, 500_000), clocks + 1, "{call} at {hz}");
    }
}

#[test]
fn pin_set_changes_the_pin_on_the_same_clock_either_way() {
    // Each pass writes V to IO0 and then flips V, so IO0 alternates. The
    // high and low times are equal only if both edges land on the same
    // clock of set().
    let c = build(
        r#"
        static mut V: bool = false;
        fn main() -> ! {
            IO0.set_output();
            loop {
                V = !V;
                IO0.set(V);
                delay_cycles(20);
            }
        }
    "#,
    );
    let mut s = start(&c);
    let mut runs = vec![(false, 0u32)];
    for _ in 0..400 {
        s.clock();
        let level = s.level(0);
        match runs.last_mut() {
            Some((l, n)) if *l == level => *n += 1,
            _ => runs.push((level, 1)),
        }
    }
    // Drop the start-up run and the unfinished last one.
    let steady: Vec<u32> = runs[1..runs.len() - 1].iter().map(|r| r.1).collect();
    assert!(
        steady.len() >= 10 && steady.iter().all(|&n| n == 28),
        "{steady:?}"
    );
    assert!(c.asm.contains("BP1F  BO_PORT_OUT0, 0"), "{}", c.asm);
}

#[test]
fn calls_inline_functions_and_u16_parameters() {
    let c = build(
        r#"
        pub static mut R: u16 = 0;
        fn main() -> ! {
            loop {
                let a = host::recv();
                R = scale(a as u16, 3) + twice(a);
                host::reply(level1(a));
            }
        }
        fn scale(x: u16, n: u8) -> u16 {
            let mut acc: u16 = 0;
            for _ in 0..n { acc += x; }
            acc
        }
        #[inline]
        fn twice(x: u8) -> u16 { (x as u16) << 1 }
        fn level1(x: u8) -> u8 { level2(x) + 1 }
        fn level2(x: u8) -> u8 { level3(x) + 1 }
        fn level3(x: u8) -> u8 { add(x, scale(1, 2) as u8) }
        fn add(x: u8, y: u8) -> u8 { x + y }
    "#,
    );
    assert_eq!(c.stack_depth, 4);
    let mut s = start(&c);
    for a in [0u8, 1, 77, 200, 255] {
        s.host_write(sfr::CTRL_WR, a);
        s.run_until(10_000, Sim::irq).unwrap().unwrap();
        assert_eq!(s.host_read(sfr::CTRL_RD), a.wrapping_add(4));
        s.run(10).unwrap();
        let want = u16::from(a) * 3 + u16::from(a) * 2;
        assert_eq!(s.get(weird_pioc::Shared::<u16>::new(0)), want);
    }
}

#[test]
fn asm_sram_and_sfr_access() {
    let c = build(
        r#"
        static mut LO: u8 = 0;
        static mut W: u16 = 0;
        const ADDR: u16 = 0x700;
        fn main() {
            W = sram::read(ADDR);
            asm!("MOVL 0x5A", "MOVA {LO}");
            sfr::write(sfr::DATA_EXCH, LO);
            sfr::set_bit(sfr::DATA_EXCH, 0);
            if sfr::bit(sfr::DATA_EXCH, 0) && host::exchange() == 0x5B {
                LO += 1;
            }
        }
    "#,
    );
    let mut s = Sim::with_program(&c.assembly.code);
    s.load(0x700, &[0xBEEF]).unwrap();
    s.host_write(sfr::SYS_CFG, 1);
    s.run(200).unwrap();
    assert!(s.sleeping());
    assert_eq!(s.peek(sfr::DATA_REG0), 0x5B);
    assert_eq!(s.get(weird_pioc::Shared::<u16>::new(1)), 0xBEEF);
    assert_eq!(s.peek(sfr::DATA_EXCH), 0x5B);
}

#[test]
fn large_programs_use_long_jumps() {
    // A branch over 1100 words cannot use a conditional jump, which stays in
    // its 1 Ki-word page, so the compiler falls back to skip-and-JMP.
    let body = "X += 1;\n".repeat(1100);
    let c = build(&format!(
        "static mut X: u8 = 0; fn main() {{ loop {{ if host::recv() == 1 {{ {body} }} host::reply(X); }} }}"
    ));
    assert!(c.assembly.code.len() > 1100);
    assert!(
        !c.asm.contains("JNZ") && !c.asm.contains("JZ "),
        "conditional jump left in"
    );
    let mut s = start(&c);
    for (cmd, want) in [(0u8, 0u8), (1, (1100 % 256) as u8), (2, (1100 % 256) as u8)] {
        s.host_write(sfr::CTRL_WR, cmd);
        s.run_until(10_000, Sim::irq).unwrap().unwrap();
        assert_eq!(s.host_read(sfr::CTRL_RD), want);
        s.run(10).unwrap();
    }
}

#[test]
fn run_time_delays_keep_their_length_in_long_programs() {
    let filler = "X += 1;\n".repeat(1100);
    let c = build(&format!(
        "static mut X: u8 = 0; static mut N: u8 = 5; static mut F: bool = false;
         fn main() {{ IO0.set_output(); F |= true; F &= true; F ^= false;
           if F {{ IO0.set_high(); delay_us(N); IO0.set_low(); }}
           if host::recv() == 9 {{ {filler} }} }}"
    ));
    assert!(c.assembly.code.len() > 1100);
    let mut s = start(&c);
    let short = high_time(&mut s, 2000);
    let c = build(
        "static mut N: u8 = 5; static mut F: bool = false;
         fn main() { IO0.set_output(); F |= true; if F { IO0.set_high(); delay_us(N); IO0.set_low(); } }",
    );
    let mut s = start(&c);
    assert_eq!(short, high_time(&mut s, 2000));
    assert!(short > 5 * 48 && short < 5 * 48 + 16, "{short}");
}

#[test]
fn local_arrays_and_mutable_parameters() {
    let c = build(
        r#"
        fn main() -> ! {
            loop {
                let mut buf = [1, 2, 3, 4];
                let i = host::recv() & 3;
                buf[i] = 10;
                host::reply(sum(buf[0], buf[1]) + buf[2] + buf[3]);
            }
        }
        fn sum(mut a: u8, b: u8) -> u8 { a += b; a }
    "#,
    );
    let mut s = start(&c);
    for (i, want) in [(0u8, 19u8), (1, 18), (2, 17), (3, 16)] {
        s.host_write(sfr::CTRL_WR, i);
        s.run_until(1000, Sim::irq).unwrap().unwrap();
        assert_eq!(s.host_read(sfr::CTRL_RD), want);
        s.run(20).unwrap();
    }
}

#[test]
fn variable_count_loops_cost_three_clocks_a_pass() {
    let c = build(
        r#"
        pub static mut N: u8 = 0;
        pub static mut HITS: u8 = 0;
        fn main() -> ! {
            IO0.set_output();
            loop {
                host::recv();
                HITS = 0;
                IO0.set_high();
                for _ in 0..N {
                    HITS += 1;
                }
                IO0.set_low();
                host::reply(HITS);
            }
        }
    "#,
    );
    let mut s = start(&c);
    let mut base = None;
    for n in [0u8, 1, 2, 10, 255] {
        s.set(weird_pioc::Shared::<u8>::new(0), n);
        s.host_write(sfr::CTRL_WR, 1);
        let high = high_time(&mut s, 10_000);
        s.run_until(10_000, Sim::irq).unwrap().unwrap();
        assert_eq!(s.host_read(sfr::CTRL_RD), n);
        s.run(20).unwrap();
        // INC (1) + DECSZ/JMP (3) per pass, one clock less on the last.
        if n > 0 {
            let b = *base.get_or_insert(high - 4 * u64::from(n));
            assert_eq!(high, b + 4 * u64::from(n), "n = {n}");
        }
    }
}

#[test]
fn registers_are_shared_between_sibling_frames() {
    let c = build(
        r#"
        fn main() -> ! { loop { a(); b(); } }
        fn a() { let x = host::recv(); let y = x + 1; host::reply(y); }
        fn b() { let x = host::recv(); let y = x + 2; host::reply(y); }
    "#,
    );
    // a and b each need two registers and share them.
    assert_eq!(c.registers_used, 2);
}

#[test]
fn errors_point_at_the_problem() {
    let cases: &[(&str, &str)] = &[
        ("fn main() { f(); } fn f() { f(); }", "recursion"),
        ("fn main() { let x = 1; x = 2; }", "let mut"),
        ("static X: u8 = 0; fn main() { X = 1; }", "static mut"),
        (
            "fn main() { IO0.set_pull_up(true); IO0.set_output(); }",
            "IO0 can't be an output and have a pull-up",
        ),
        (
            "fn main() { IO1.set_output(); IO1.set_pull_up(true); }",
            "IO1 can't be an output and have a pull-up",
        ),
        ("fn main() { IO1.set_pull_up(false); }", "write `true`"),
        ("fn main() { let x: u8 = 300; }", "does not fit in u8"),
        (
            "fn main() { let x: u8 = 1; let y: u16 = x; }",
            "mismatched types",
        ),
        (
            "fn main() { let x: u8 = 3; let y = x * x; }",
            "no multiplier",
        ),
        (
            "fn main() { let x: u8 = 3; let y = x / 3; }",
            "power of two",
        ),
        (
            "fn main() { frobnicate(); }",
            "cannot find function `frobnicate`",
        ),
        ("fn main() { IO1.wait_rise(); }", "only IO0 has edge waits"),
        ("fn main() { let x = host::try_recv(); }", "if let Some"),
        ("fn main() { delay_ms(10_000); }", "too long"),
        ("fn other() {}", "needs `fn main()`"),
        ("use foo::bar; fn main() {}", "cannot see items outside"),
        (
            "static mut A: [u8; 32] = [0; 32]; fn main() { let x = 1; }",
            "out of data registers",
        ),
        (
            "fn main() { let a: [u8; 2] = [0; 2]; let b = a[2]; }",
            "out of bounds",
        ),
        (
            "fn main() { match host::recv() { x if x > 2 => {} _ => {} } }",
            "guards",
        ),
        (
            "fn main() { asm!(\"MOVA {nope}\"); }",
            "no variable or constant `nope`",
        ),
        (
            "fn main() { a(); } fn a() { b(); } fn b() { c(); } fn c() { d(); } fn d() { e(); } fn e() { f(); } fn f() { g(); } fn g() {}",
            "nest 7 deep",
        ),
    ];
    for (src, want) in cases {
        let e = error(src);
        assert!(e.contains(want), "{src}\n=> {e}");
        assert!(e.starts_with("test.rs:1:"), "{e}");
    }
}

#[test]
fn words_know_their_line() {
    let source = "static mut N: u8 = 0;\n\nfn main() -> ! {\n    loop {\n        N += 1;\n        if N == 3 {\n            bump();\n        } else if N == 4 {\n            N = match N {\n                4 => 9,\n                _ => 1,\n            };\n        }\n        delay_cycles(4);\n    }\n}\n\nfn bump() {\n    N += 2;\n}\n";
    let c = build(source);
    assert_eq!(c.places.len(), c.assembly.code.len());
    let line = |code: &str| {
        let row = 1 + c.asm.lines().position(|l| l.trim() == code).unwrap();
        let locations = &c.assembly.locations;
        let word = locations
            .iter()
            .position(|at| at.is_some_and(|at| at.line == row));
        c.places[word.unwrap()].clone().unwrap()
    };
    assert_eq!(line("INC   N"), ("main".into(), 5));
    assert_eq!(line("CALL  F_bump"), ("main".into(), 7));
    assert_eq!(line("MOVL  9"), ("main".into(), 10));
    assert_eq!(line("RET"), ("bump".into(), 18));
    let lines: std::collections::BTreeSet<usize> =
        c.places.iter().flatten().map(|(_, line)| *line).collect();
    assert_eq!(
        lines.into_iter().collect::<Vec<_>>(),
        [3, 4, 5, 6, 7, 8, 9, 10, 11, 14, 18, 19]
    );
}

#[test]
fn programs_are_found_in_firmware() {
    let source = r##"#![no_std]
use weird_hal::pioc::{Program, pioc, program};

#[program(clock_hz = 24_000_000)]
mod square {
    fn main() -> ! { loop { IO0.toggle(); } }
}

const TOGGLE: Program<'static> = pioc!(
    r#"
        NOP
    "#
);

fn main() {
    let lines = pioc!(
        "a: NOP",
        "   JMP a",
    );
    let pioc = board::pioc!(p);
    let other = pioc!(file = "src/x.asm");
}
"##;
    let found = weird_pioc_compiler::programs("src/main.rs", "main", source).unwrap();
    let names: Vec<_> = found.iter().map(|f| (&f.name[..], f.lines)).collect();
    assert_eq!(
        names,
        [
            ("square", (4, 7)),
            ("TOGGLE", (9, 13)),
            ("lines", (16, 19)),
            ("other", (21, 21))
        ]
    );
    use weird_pioc_compiler::Source;
    assert!(matches!(&found[0].source, Source::Rust(c) if c.clock_hz == 24_000_000));
    assert!(
        matches!(&found[1].source, Source::Assembly { text, lines } if text == "\n        NOP\n    \n" && lines == &[10, 11, 12])
    );
    assert!(matches!(&found[2].source, Source::Assembly { lines, .. } if lines == &[17, 18]));
    assert!(matches!(&found[3].source, Source::File(f) if f == "src/x.asm"));
    let e =
        weird_pioc_compiler::programs("a.rs", "a", "#[program]\nmod a { fn main() { x(); } }\n");
    assert!(e.is_err_and(|e| e.starts_with("a.rs:2:")));
    let bare = weird_pioc_compiler::programs("a.rs", "a", "fn main() {}").unwrap();
    assert_eq!(bare[0].name, "a");
}
