//! `timing!`, `mark!` and `#[equal_time]`.
use weird_pioc::sim::Sim;
use weird_pioc_compiler::{Compiled, compile_source};

fn build(src: &str) -> Compiled {
    compile_source("t.rs", src).unwrap_or_else(|e| panic!("{e}"))
}
fn error(src: &str) -> String {
    match compile_source("t.rs", src) {
        Ok(_) => panic!("this compiles:\n{src}"),
        Err(e) => e,
    }
}
/// How long IO0 stays at each level, in clocks.
fn levels(program: &Compiled, clocks: u64) -> Vec<(bool, u64)> {
    let mut sim = Sim::with_program(&program.assembly.code);
    sim.host_write(weird_pioc::sfr::SYS_CFG, 0b0000_0101);
    let (mut level, mut since, mut out) = (None, 0, Vec::new());
    while sim.clocks() < clocks {
        sim.step().unwrap();
        let now = sim.driven(0);
        if now != level {
            if let Some(level) = level {
                out.push((level, sim.clocks() - since));
            }
            (level, since) = (now, sim.clocks());
        }
    }
    out
}

const STRIP: &str = r#"
timing! {
    IO0 high: 250..=550 ns, 650..=950 ns;
    IO0 low: 300..=1000 ns, 280 us..;
    IO0 period: 0.95..=1.55 us, 280 us..;
}
static mut COLOR: [u8; 3] = [16, 0, 32];

#[inline]
fn bit(one: bool) {
    IO0.set_high();
    #[equal_time]
    if one {
        delay_ns(700);
        IO0.set_low();
        delay_ns(100);
    } else {
        delay_ns(300);
        IO0.set_low();
        delay_ns(400);
    }
}
fn main() {
    IO0.set_low();
    IO0.set_output();
    loop {
        for n in 0..3 {
            let mut byte = COLOR[n];
            for _ in 0..8 {
                bit(byte & 0x80 != 0);
                byte <<= 1;
            }
        }
        delay_us(300);
    }
}
"#;

#[test]
fn a_led_strip_keeps_its_times() {
    let program = build(STRIP);
    let [high, low, period] = &program.timing[..] else {
        panic!("{:?}", program.timing);
    };
    assert_eq!((high.line, low.line, period.line), (3, 4, 5));
    // Both colors and the pause, and nothing between them.
    let seen = levels(&program, 200_000);
    assert!(seen.len() > 200);
    for (is_high, time) in &seen[1..] {
        let times = if *is_high { &high.times } else { &low.times };
        let fits = times.iter().any(|t| (t.0..=t.1).contains(time));
        assert!(fits, "{is_high} {time} {times:?}");
    }
    assert_eq!(high.times.len(), 2, "{:?}", high.times);
}

#[test]
fn a_broken_rule_names_the_time_and_the_lines() {
    let e = error(&STRIP.replace("delay_ns(700)", "delay_ns(1200)"));
    assert!(e.starts_with("t.rs:3:5: IO0 can stay high for 1."), "{e}");
    assert!(
        e.contains("it has to be 250 ns to 550 ns or 650 ns to 950 ns. See lines 11"),
        "{e}"
    );
    let e = error(&STRIP.replace("280 us..;\n    IO0 period", "500 us..;\n    IO0 period"));
    assert!(e.starts_with("t.rs:4:5: IO0 can stay low for 3"), "{e}");
}

#[test]
fn marks_time_a_sample() {
    let program = |delay: u32| {
        format!(
            "timing! {{
                IO0 falls -> sample: 13..=15 us;
                sample -> next: 1 us..;
                waits: ..=10 us;
            }}
            static mut GOT: u8 = 0;
            fn main() {{
                loop {{
                    IO0.set_low();
                    IO0.set_output();
                    delay_us(2);
                    IO0.set_input();
                    delay_us({delay});
                    mark!(sample);
                    if IO0.is_high() {{ GOT += 1; }}
                    delay_us(5);
                    IO0.wait_high();
                    mark!(next);
                }}
            }}"
        )
    };
    let done = build(&program(12));
    assert_eq!(done.timing[0].times.len(), 1);
    let (min, max) = done.timing[0].times[0];
    assert_eq!(min, max);
    assert!((13 * 48..=15 * 48).contains(&min));
    let e = error(&program(20));
    assert!(
        e.contains("t.rs:2:17: IO0 falling to `sample` can take 22."),
        "{e}"
    );
    let e = error(&program(12).replace("mark!(sample);", ""));
    assert!(e.contains("no code has `mark!(sample)`"), "{e}");
}

#[test]
fn unclear_rules_point_at_the_word() {
    let rule = |rule: &str| error(&format!("timing! {{ {rule} }}\nfn main() {{}}"));
    let e = rule("IO0 high: 250..=550 sec;");
    assert!(e.starts_with("t.rs:1:31: write the time in"), "{e}");
    let e = rule("IO0 high 250 ns;");
    assert!(e.starts_with("t.rs:1:20: write `:`"), "{e}");
    let e = rule("IO0 high: 250 +- 50;");
    assert!(e.contains("add `ns`"), "{e}");
    let e = rule("IO0 high: 250 ns;");
    assert!(e.starts_with("t.rs:1:11: IO0 rising never happens"), "{e}");
}

#[test]
fn both_sides_take_the_same_time() {
    let source = "
        static mut N: u8 = 0;
        fn main() {
            IO0.set_output();
            loop {
                IO0.toggle();
                #[equal_time]
                if N & 1 != 0 {
                    N += 1;
                    #[equal_time]
                    if N > 9 { N = 0; } else { delay_us(1); N += 2; }
                } 
            }
        }";
    let program = build(source);
    let seen = levels(&program, 40_000);
    assert!(seen.len() > 100);
    assert!(seen[1..].iter().all(|s| s.1 == seen[1].1), "{seen:?}");

    let e = error(
        "static mut N: u8 = 0;
        fn main() { loop { #[equal_time] if N == 1 { delay_us(N); } } }",
    );
    assert!(e.starts_with("t.rs:2:28: `#[equal_time]` needs"), "{e}");
}
