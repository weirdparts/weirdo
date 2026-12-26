use super::*;
use std::path::Path;
use steps::Wire;

fn run(path: &str, text: &str, pick: Pick) -> Result<Simulation> {
    simulate(Path::new(path), pick, &mut |file| {
        if file == Path::new("delay.asm") {
            return Ok(include_str!("../../../weird-pioc-programs/asm/delay.asm").into());
        }
        anyhow::ensure!(file == Path::new(path), "no {}", file.display());
        Ok(text.to_owned())
    })
}

const ECHO: &str = "\
#![no_std]
#[program]
mod echo {
    pub static mut COUNT: u16 = 255;
    pub static mut LAST: [u8; 2] = [0; 2];
    // sim: send 7, set COUNT = 300
    // sim: expect 8
    // sim: expect COUNT 301
    // sim: expect LAST 7 0
    fn main() -> ! {
        IO0.set_output();
        loop {
            let c = host::recv();
            COUNT += 1;
            LAST[0] = c;
            IO0.toggle();
            host::reply(c + 1);
        }
    }
}
";

#[test]
fn steps_drive_a_program_and_check_it() {
    let text = ECHO.replace(
        "send 7, set COUNT = 300",
        "set COUNT = 300\n    // sim: send 7",
    );
    let done = run("src/main.rs", &text, Pick::Only).unwrap();
    assert_eq!(done.errors, [] as [&str; 0], "{:?}", done.report);
    assert_eq!((&done.program[..], done.lines), ("echo", (2, 21)));
    assert_eq!(
        done.report,
        ["echo ran for 1 ms", "IO0 changes 1 time", "IO1 is open"]
    );
    for line in [
        "$timescale 1ps $end",
        "$var wire 1 ! IO0 $end",
        "$scope module shared $end",
        "$var reg 16 % COUNT $end",
        "$var reg 8 ' LAST[1] $end",
        "$var reg 8 ( command $end",
        "z\"",
        "smain $",
        // The line that toggles the pin, in the second copy of the clock that it takes.
        "b10001 #",
        "b100101101 %",
        "1+",
    ] {
        assert!(
            done.waves.lines().any(|l| l == line),
            "{line}\n{}",
            done.waves
        );
    }
    // The pin follows the line that sets it by a clock or two.
    let at = |line: &str| {
        let mut time = 0;
        for l in done.waves.lines() {
            if let Some(t) = l.strip_prefix('#') {
                time = t.parse().unwrap();
            }
            if l == line {
                return time;
            }
        }
        panic!("no {line}");
    };
    assert!((20_000..80_000).contains(&(at("1!") - at("b10001 #"))));
}

#[test]
fn wrong_steps_and_results_name_their_line() {
    let wrong = |step: &str| {
        let text = ECHO.replace("send 7, set COUNT = 300", step);
        run("src/main.rs", &text, Pick::Only)
            .unwrap_err()
            .to_string()
    };
    assert!(wrong("jump").starts_with("src/main.rs:6: error: unknown step `jump`; expected"));
    assert!(wrong("send 256").ends_with("`256` is not a number from 0 to 255"));
    assert!(wrong("set SPEED 1").ends_with("no variable SPEED. The program has COUNT, LAST"));
    assert!(wrong("set LAST 1").ends_with("LAST takes 2 bytes"));
    assert!(wrong("wait 5").ends_with("expected a time such as `10us`, `1.5 ms` or `48 clocks`"));
    assert!(wrong("IO0 off").ends_with("`uart` or `nec`, not `off`"));
    assert!(wrong("").contains("expected `set NAME 1`"));

    let text = ECHO.replace("send 7, set COUNT = 300", "send 0b1000");
    let done = run("src/main.rs", &text, Pick::Only).unwrap();
    assert_eq!(
        done.errors,
        [
            "src/main.rs:7: error: the reply is 9, expected 8",
            "src/main.rs:8: error: COUNT is 256, expected 301",
            "src/main.rs:9: error: LAST is 8 0, expected 7 0",
        ]
    );
    let text = ECHO.replace("sim: send 7, set COUNT = 300", "");
    let done = run("src/main.rs", &text, Pick::Only).unwrap();
    assert_eq!(done.errors[0], "src/main.rs:7: error: there is no reply");
    assert!(run("src/main.rs", "fn", Pick::Only).is_err());
    let none = run("src/main.rs", "#![no_std]", Pick::Only).unwrap_err();
    assert!(none.to_string().contains("has no PIOC program"));
}

#[test]
fn one_of_several_programs_runs() {
    let text = "\
use weird_hal::pioc::pioc;
// sim: IO1 low 10us high 5 us low 10us open
const COPY: Program = pioc!(
    r#\"
WIDTH   EQU  SFR_DATA_REG3
        BS   SFR_PORT_DIR, SB_PORT_DIR0
again:  BP1F SFR_PORT_IO, SB_PORT_IN1
        BP2F SFR_PORT_IO, SB_PORT_OUT0
        JMP  again
    \"#
);
// sim: expect 1
#[program(clock_hz = 24_000_000)]
mod quiet { fn main() {} }
"
    .replace("BP1F SFR_PORT_IO, SB_PORT_IN1", "BTSS SFR_PORT_IO, SB_PORT_IN1")
    .replace("        BP2F SFR_PORT_IO, SB_PORT_OUT0\n", "        BC   SFR_PORT_IO, SB_PORT_OUT0\n        BTSC SFR_PORT_IO, SB_PORT_IN1\n        BS   SFR_PORT_IO, SB_PORT_OUT0\n");
    let done = run("a.rs", &text, Pick::Name("COPY")).unwrap();
    assert_eq!(done.errors, [] as [&str; 0]);
    assert!(done.waves.contains("sagain $") && done.waves.contains("WIDTH"));
    assert!(
        done.report[1].starts_with("IO0 changes 2 times, high for "),
        "{:?}",
        done.report
    );
    assert!(done.report[2].starts_with("IO1 changes 2 times, high for 5 µs"));
    let quiet = run("a.rs", &text, Pick::Line(16)).unwrap();
    assert_eq!(quiet.program, "quiet");
    assert_eq!(quiet.errors, ["a.rs:14: error: there is no reply"]);
    assert_eq!(run("a.rs", &text, Pick::Line(1)).unwrap().program, "COPY");
    let many = run("a.rs", &text, Pick::Only).unwrap_err().to_string();
    assert_eq!(many, "Choose a program with --program: COPY, quiet");
}

#[test]
fn the_neopixel_program_sends_a_frame() {
    let text = include_str!("../../../weird-pioc-programs/asm/ws2812.asm");
    let quiet = run("ws2812.asm", text, Pick::Only).unwrap();
    assert!(
        quiet.report[3].contains("`; sim: send 1`"),
        "{:?}",
        quiet.report
    );
    let steps = "
; sim: load 0x00 0xff 0x12
; sim: set COUNT_L 3
; sim: set PERIOD 56
; sim: set ADDR_L data.low
; sim: set ADDR_H data.high
; sim: send 1
; sim: expect 0
";
    let done = run("ws2812.asm", &(text.to_owned() + steps), Pick::Only).unwrap();
    assert_eq!(done.errors, [] as [&str; 0]);
    assert_eq!(
        done.report[1],
        "IO0 changes 48 times, high for 291.7 ns to 875 ns, low for 291.7 ns to 875 ns"
    );
}

#[test]
fn faults_stop_at_their_line() {
    let done = run("a.asm", " NOP\nup: CALL up\n", Pick::Only).unwrap();
    assert_eq!(done.errors, ["a.asm:2: error: calls nest deeper than 6"]);
    let error = run("a.asm", " NOP\n MOVLW 3\n", Pick::Only).unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("a.asm:2: error: unknown instruction `MOVLW`")
    );
}

fn asm(name: &str, text: &str, steps: &str) -> Simulation {
    let steps = steps
        .lines()
        .map(|step| format!("; sim: {}\n", step.trim()));
    let text = steps.collect::<String>() + text;
    run(name, &text, Pick::Only).unwrap()
}
const WS2812: &str = include_str!("../../../weird-pioc-programs/asm/ws2812.asm");
const ONE_WIRE: &str = include_str!("../../../weird-pioc-programs/asm/onewire.asm");
const NEC: &str = include_str!("../../../weird-pioc-programs/asm/nec_rx.asm");

#[test]
fn leds_show_their_colors() {
    let steps = "IO0 leds 3
        load #ff0000 #010203
        set R0 6, set R1 0, set R2 56, set R5 5
        set R3 data.high, set R4 data.low
        send 1
        expect IO0 #ff0000 #010203";
    let steps = steps.replace(", ", "\n");
    let done = asm("ws2812.asm", WS2812, &steps);
    assert_eq!(done.errors, [] as [&str; 0]);
    assert!(
        done.report
            .contains(&"The LEDs on IO0 changed once and show #ff0000 #010203 #000000".into()),
        "{:?}",
        done.report
    );
    let [wire] = &done.wires[..] else { panic!() };
    assert_eq!((&wire.pin[..], wire.wire), ("IO0", Wire::Leds));

    let strict = steps
        .replace("leds 3", "leds 3 ws2812b-v5")
        .replace("expect IO0 #ff", "expect IO0 #fe");
    let done = asm("ws2812.asm", WS2812, &strict);
    let [color, low] = &done.errors[..] else {
        panic!("{:?}", done.errors)
    };
    assert!(
        color.ends_with(":10: error: the LEDs show #ff0000 #010203, expected #fe0000 #010203"),
        "{color}"
    );
    assert!(
        low.contains(":1: error: on IO0 at ")
            && low.ends_with("a 1 is low for 291 ns, the LEDs need 580 ns to 1 us"),
        "{low}"
    );
}

#[test]
fn a_thermometer_measures() {
    let steps = "IO0 ds18b20 -10.5
        send 1
        expect 0
        set R0 5
        set R1 0xcc
        set R2 0x4e
        set R5 0x1f
        send 2
        expect 0
        send 1
        expect 0
        set R0 2
        set R2 0x44
        send 2
        expect 0
        wait 94ms
        send 1
        expect 0
        set R0 2
        set R1 0xcc
        set R2 0xbe
        send 2
        expect 0
        set R0 9
        send 3
        expect 0
        expect R1 0x58
        expect R2 0xff";
    let done = asm("onewire.asm", ONE_WIRE, steps);
    assert_eq!(done.errors, [] as [&str; 0]);
    let told = "IO0 was reset 3 times, and the DS18B20 measured once";
    assert!(done.report.iter().any(|r| r == told), "{:?}", done.report);
}

#[test]
fn a_remote_control_and_a_serial_port_send() {
    let steps = "IO0 nec 4 8\nexpect 0\nexpect R0 4\nexpect R1 0xfb\nexpect R2 8\nexpect R3 0xf7";
    let done = asm("nec_rx.asm", NEC, steps);
    assert_eq!(done.errors, [] as [&str; 0]);

    let text = "\
// sim: IO0 uart 115200
// sim: IO1 uart 9600 \"A, b\"
// sim: expect IO0 \"Hi\\n\"
// sim: expect IO0 \"x\"
// sim: expect IO1 #ffffff
const BIT: u32 = 417;
fn send(byte: u8) {
    let mut rest = byte;
    IO0.set_low();
    delay_cycles(BIT - 7);
    for _ in 0..8 {
        IO0.set(rest & 1 == 1);
        rest >>= 1;
        delay_cycles(BIT - 7);
    }
    IO0.set_high();
    delay_cycles(2 * BIT);
}
fn main() {
    IO0.set_high();
    IO0.set_output();
    delay_us(100);
    send(b'H');
    send(b'i');
    send(b'\\n');
    loop {}
}
";
    let done = run("a.rs", text, Pick::Only).unwrap();
    assert_eq!(
        done.errors,
        [
            "a.rs:4: error: the text is nothing, expected \"x\"",
            "a.rs:5: error: IO1 has no LEDs. Write `IO1 leds 8`",
        ]
    );
    assert!(done.report.contains(&r#"IO0 sent "Hi\n""#.into()));
    let wires = serde_json::to_string(&done.wires).unwrap();
    assert_eq!(
        wires,
        r#"[{"pin":"IO0","kind":"uart","baud":115200},{"pin":"IO1","kind":"uart","baud":9600}]"#
    );
    for (step, problem) in [
        ("IO0 leds 8 ws2811", "`ws2811` is not one of"),
        ("IO0 ds18b20 200", "-55 to 125"),
        ("IO0 uart 9600 Hello", "put the text in quotes"),
        ("IO0 uart 9600 \"\\q\"", "use `\\n`"),
        ("IO0 nec 4", "write an address and a command"),
        ("IO0 lamp", "or has `leds`"),
        ("expect IO0 red", "is not a color such as"),
    ] {
        let text = format!("// sim: {step}\nfn main() {{ loop {{}} }}\n");
        let error = run("a.rs", &text, Pick::Only).unwrap_err().to_string();
        assert!(error.contains(problem), "{step}: {error}");
    }
}

/// The programs that the IDE offers.
const READY: [(&str, &str); 7] = [
    (
        "wave.rs",
        include_str!("../../../weird-pioc-programs/programs/wave.rs"),
    ),
    (
        "uart.rs",
        include_str!("../../../weird-pioc-programs/programs/uart.rs"),
    ),
    (
        "encoder.rs",
        include_str!("../../../weird-pioc-programs/programs/encoder.rs"),
    ),
    (
        "dht22.rs",
        include_str!("../../../weird-pioc-programs/programs/dht22.rs"),
    ),
    (
        "hx711.rs",
        include_str!("../../../weird-pioc-programs/programs/hx711.rs"),
    ),
    (
        "dshot.rs",
        include_str!("../../../weird-pioc-programs/programs/dshot.rs"),
    ),
    (
        "leds.rs",
        include_str!("../../../weird-pioc-programs/programs/leds.rs"),
    ),
];

#[test]
fn ready_programs_do_what_their_steps_say() {
    let mut wrong = Vec::new();
    for (name, text) in READY {
        match run(name, text, Pick::Only) {
            Ok(done) => {
                eprintln!("{name}: {:#?}", done.report);
                wrong.extend(done.errors);
            }
            Err(e) => wrong.push(e.to_string()),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
