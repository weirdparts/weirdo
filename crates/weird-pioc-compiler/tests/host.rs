//! Commands and queues, run in the simulator.
#![allow(missing_docs)]
use weird_pioc::sim::Sim;
use weird_pioc_compiler::{Compiled, Direction, Ty, compile_source};

fn error(source: &str) -> String {
    compile_source("t.rs", source).err().expect("it compiles")
}

/// Start it, with a clock and IO0.
fn start(source: &str) -> (Compiled, Sim) {
    let c = compile_source("t.rs", source).unwrap_or_else(|e| panic!("{e}"));
    let mut sim = Sim::with_program(&c.assembly.code);
    sim.host_write(weird_pioc::sfr::SYS_CFG, 0b0101);
    sim.run(200).unwrap();
    (c, sim)
}

/// Call the command `name`, and return the byte in the mailbox.
fn call(c: &Compiled, sim: &mut Sim, name: &str, arguments: &[u8]) -> u8 {
    use weird_pioc::sfr;
    let command = c.commands.iter().find(|c| c.name == name).unwrap();
    for (at, byte) in (command.index..).zip(arguments) {
        sim.host_write(sfr::DATA_REG0 + at, *byte);
    }
    sim.host_write(sfr::CTRL_WR, command.number);
    let replied = |s: &Sim| s.irq();
    sim.run_until(100, |s| !s.irq()).unwrap().unwrap();
    sim.run_until(50_000, replied).unwrap().unwrap();
    sim.host_read(sfr::CTRL_RD)
}

const COUNTER: &str = "
static mut TOTAL: u16 = 3;
static mut LAST: [u8; 4] = [0; 4];
#[command] fn add(amount: u16, mut times: u8) { while times != 0 { TOTAL += amount; times -= 1; } }
#[command] fn total() -> u16 { TOTAL }
#[command] #[inline] fn both(a: u8, b: u8) -> bool { a == b }
#[command] fn sum(bytes: [u8; 4]) -> u8 { let mut all = 0; for i in 0..4 { all += bytes[i]; LAST[i] = bytes[i]; } all }
#[command] #[inline] fn doubled(x: u16) -> u16 { x << 1 }
";

#[test]
fn the_host_calls_functions() {
    for take in [
        "fn main() { IO0.set_output(); loop { IO0.toggle(); host::poll(); } }",
        "fn main() { loop { host::serve(); } }",
        // More than one place can take them.
        "fn main() { loop { host::serve(); host::poll(); host::poll(); } }",
    ] {
        let (c, mut sim) = start(&format!("{COUNTER}{take}"));
        // Each ends at the last register, with its result.
        assert_eq!(
            c.commands.iter().map(|c| c.index).collect::<Vec<_>>(),
            [29, 30, 30, 28, 28]
        );
        let returned =
            |sim: &mut Sim| u16::from(sim.host_read(0x3e)) | u16::from(sim.host_read(0x3f)) << 8;
        call(&c, &mut sim, "add", &[0x2c, 1, 3]);
        call(&c, &mut sim, "total", &[]);
        assert_eq!(returned(&mut sim), 903);
        assert_eq!(call(&c, &mut sim, "both", &[4, 4]), 1);
        assert_eq!(call(&c, &mut sim, "both", &[4, 5]), 0);
        assert_eq!(call(&c, &mut sim, "sum", &[1, 2, 3, 40]), 46);
        assert_eq!(sim.host_read(0x25), 40);
        call(&c, &mut sim, "doubled", &[0xff, 1]);
        assert_eq!(returned(&mut sim), 0x3fe);
        assert_eq!(c.commands[3].arguments, [("bytes".into(), Ty::Array(4))]);
    }
}

#[test]
fn a_command_says_what_is_wrong() {
    let main = "fn main() { loop { host::poll(); } }";
    let never = error("#[command] fn a() {}\nfn main() { loop {} }");
    assert!(
        never.starts_with("t.rs:1:15: the program never takes a command"),
        "{never}"
    );
    let none = error(main);
    assert!(none.contains("the program has no command"), "{none}");
    let both =
        error("#[command] fn a() {}\nfn main() { loop { host::poll(); let x = host::recv(); } }");
    assert!(
        both.starts_with("t.rs:2:42: a program with `#[command]`"),
        "{both}"
    );
    let own =
        error("#[command] fn a() {}\nfn b() { a(); }\nfn main() { b(); loop { host::poll(); } }");
    assert!(own.contains("only the host calls the command `a`"), "{own}");
    let nested = error(&format!("#[command] fn a() {{ host::poll(); }}\n{main}"));
    assert!(
        nested.contains("a command can't wait for another one"),
        "{nested}"
    );
    let long = error(&format!("#[command] fn a(b: [u8; 16], c: u8) {{}}\n{main}"));
    assert!(long.contains("the arguments take 17 bytes"), "{long}");
    let full = error(&format!(
        "static B: [u8; 30] = [0; 30];\n#[command] fn a(b: u16, c: u8) {{}}\n{main}"
    ));
    assert!(full.contains("the commands need 3"), "{full}");
}

#[test]
fn queues_go_both_ways() {
    let (c, mut sim) = start(
        "static IN: Queue<4> = Queue::new();
        static OUT: Queue<8> = Queue::new();
        static mut LOST: u8 = 0;
        fn main() {
            loop {
                if let Some(byte) = IN.pop() {
                    if !OUT.push(byte + 1) { LOST += 1; }
                    OUT.push(byte);
                }
                while OUT.len() > 6 {}
            }
        }",
    );
    let at = |name: &str| {
        let var = c.vars.iter().find(|v| v.name == name).unwrap();
        (0x20 + var.index, var.queue.unwrap())
    };
    let ((to, tq), (from, fq)) = (at("IN"), at("OUT"));
    assert_eq!((tq.size, tq.direction), (4, Direction::ToPioc));
    assert_eq!((fq.size, fq.direction), (8, Direction::ToHost));
    let mut got = Vec::new();
    let mut sent = 0u8;
    // Enough for the counts to go around.
    for _ in 0..20_000 {
        let inside = sent.wrapping_sub(sim.host_read(to + 1));
        if inside < 4 {
            sim.host_write(to + 2 + sent % 4, sent);
            sent = sent.wrapping_add(1);
            sim.host_write(to, sent);
        }
        sim.run(17).unwrap();
        let taken = sim.host_read(from + 1);
        if sim.host_read(from) != taken {
            got.push(sim.host_read(from + 2 + taken % 8));
            sim.host_write(from + 1, taken.wrapping_add(1));
        }
    }
    assert!(got.len() > 1000);
    for (n, pair) in got.chunks_exact(2).enumerate() {
        assert_eq!(pair, [(n as u8).wrapping_add(1), n as u8], "{n}");
    }
}

#[test]
fn a_queue_says_what_is_wrong() {
    let size = error("static Q: Queue<5> = Queue::new();\nfn main() {}");
    assert!(size.contains("2, 4, 8 or 16 bytes"), "{size}");
    let ways = error(
        "static Q: Queue<4> = Queue::new();\nfn main() { Q.push(1); if let Some(x) = Q.pop() { nop(); } }",
    );
    assert!(ways.contains("a queue goes one way"), "{ways}");
    let pop = error("static Q: Queue<4> = Queue::new();\nfn main() { let x = Q.pop(); }");
    assert!(pop.starts_with("t.rs:2:21: use `if let"), "{pop}");
    let other = error("static Q: Queue<4> = Queue::new();\nfn main() { Q.clear(); }");
    assert!(other.contains("a queue has `push`"), "{other}");
}

#[test]
fn a_bit_of_a_word_is_one_test() {
    let source = "static mut SEEN: u8 = 0;
        fn main() {
            let mut word: u16 = 0x8102;
            for _ in 0..16 {
                if word & 0x8000 != 0 { SEEN += 1; }
                if word & 0x0200 == 0x0200 { SEEN += 16; }
                if word & 2 == 0 { SEEN += 0; } else { SEEN += 64; }
                word <<= 1;
            }
        }";
    let (c, mut sim) = start(source);
    sim.run(1000).unwrap();
    assert_eq!(sim.host_read(0x20), 3 + 2 * 16 + 64);
    assert!(c.asm.contains("+1, 7"), "{}", c.asm);
}
