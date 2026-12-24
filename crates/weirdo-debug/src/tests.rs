//! `app/test/browser.test.mjs` runs whole programs. These cover their parts.
use crate::{Program, Session};
use serde_json::{Value, json};
use std::{fs, process::Command, sync::OnceLock};

const SOURCE: &str = r#"#![no_std]
#![no_main]

#[derive(Clone, Copy)]
#[repr(C)]
pub enum Order {
    Stop,
    Go { speed: i16 },
}

#[repr(C)]
pub struct Cart {
    name: &'static str,
    order: Option<Order>,
    at: (i32, f32),
    log: [u8; 3],
}

#[unsafe(no_mangle)]
static mut CART: Cart = Cart { name: "Ada", order: None, at: (-1, 0.5), log: [1, 2, 3] };

#[inline(never)]
fn double(value: i32) -> i32 {
    let twice = value * 2;
    twice
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let mut total = 0;
    loop {
        total += double(4);
        unsafe { CART.at.0 = total };
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
"#;

/// The line with `text`.
fn line(text: &str) -> u32 {
    1 + SOURCE.lines().position(|l| l.contains(text)).unwrap() as u32
}

fn session() -> Session {
    static ELF: OnceLock<Vec<u8>> = OnceLock::new();
    let elf = ELF.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("weirdo-debug-{}", std::process::id()));
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(folder.join("src/main.rs"), SOURCE).unwrap();
        let status = Command::new("rustc")
            .current_dir(&folder)
            .args(["src/main.rs", "-o", "out", "--edition=2024", "-g"])
            .args(["--target=riscv32imac-unknown-none-elf", "-Cpanic=abort"])
            .args([
                "-Clink-arg=-Ttext=0x80000000",
                "-Clink-arg=-Tdata=0x20000000",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        let elf = fs::read(folder.join("out")).unwrap();
        fs::remove_dir_all(folder).unwrap();
        elf
    });
    let mut session = Session::new(Program::load(elf).unwrap());
    ask(
        &mut session,
        json!({ "files": ["src/main.rs", "weird.toml"] }),
    );
    session
}

fn ask(session: &mut Session, question: Value) -> Value {
    session.ask(question.to_string().as_bytes()).unwrap()
}

/// Ask, and give it the memory that it needs to answer.
fn answer(session: &mut Session, question: Value, memory: impl Fn(u32) -> u32) -> Value {
    loop {
        let answer = ask(session, question.clone());
        let Some(want) = answer["want"].as_array() else {
            return answer;
        };
        for run in want {
            let [at, count] = [0, 1].map(|n| run[n].as_u64().unwrap() as u32);
            let words: Vec<u32> = (0..count).map(|n| memory(at + 4 * n)).collect();
            ask(session, json!({ "memory": { "at": at, "words": words } }));
        }
    }
}

fn breakpoint(session: &mut Session, line: u32) -> (u32, u32) {
    let found = ask(
        session,
        json!({ "breakpoint": { "path": "src/main.rs", "line": line } }),
    );
    let at = found["at"].as_array().unwrap();
    assert_eq!(at.len(), 1, "{found}");
    (
        found["line"].as_u64().unwrap() as u32,
        at[0].as_u64().unwrap() as u32,
    )
}

#[test]
fn refuses_what_it_cannot_read() {
    assert!(Program::load(b"text").is_err());
    let elf = std::env::current_exe().unwrap();
    assert!(Program::load(&fs::read(elf).unwrap()).is_err());
}

#[test]
fn finds_lines_with_code() {
    let mut session = session();
    let lines = &ask(&mut session, json!({ "files": ["src/main.rs"] }))["lines"]["src/main.rs"];
    let lines: Vec<u32> = serde_json::from_value(lines.clone()).unwrap();
    assert!(lines.contains(&line("let twice")));
    assert!(!lines.contains(&line("struct Cart")));

    let (at, body) = breakpoint(&mut session, line("let twice"));
    assert_eq!(at, line("let twice"));
    // A line without code moves to the next that has some, and a function's
    // first line to where it has its arguments.
    assert_eq!(breakpoint(&mut session, line("fn double") - 1), (at, body));
    let wrong = json!({ "breakpoint": { "path": "src/main.rs", "line": 999 } });
    assert!(session.ask(wrong.to_string().as_bytes()).is_err());
}

#[test]
fn asks_for_the_memory_that_it_needs() {
    let mut session = session();
    const NAME: u32 = 0x2000_0100;
    // The text's address and length come first. 7 stands for all the rest.
    let memory = |at: u32| match at {
        0x2000_0000 => NAME,
        0x2000_0004 => 3,
        NAME => u32::from_le_bytes(*b"Ada\0"),
        _ => 7,
    };
    let globals = answer(&mut session, json!("globals"), memory);
    let cart = &globals["variables"][0];
    assert_eq!(cart["name"], "CART");
    assert_eq!(cart["children"][0]["value"], "\"Ada\"");
    assert_eq!(cart["children"][3]["children"].as_array().unwrap().len(), 3);

    // The program ran, so all of it is unknown again.
    ask(&mut session, json!("running"));
    assert!(ask(&mut session, json!("globals"))["want"].is_array());
}

#[test]
fn steps_by_line_and_shows_the_stack() {
    let mut session = session();
    let (_, call) = breakpoint(&mut session, line("total += double"));
    let mut registers = vec![0u32; 33];
    registers[2] = 0x2000_8000;
    registers[32] = call;
    ask(&mut session, json!({ "stopped": registers }));
    let answer = |session: &mut Session, question| answer(session, question, |_| 0);
    let stack = &answer(&mut session, json!("stack"))["stack"];
    assert_eq!(stack[0]["name"], "_start");
    assert_eq!(stack[0]["path"], "src/main.rs");
    assert_eq!(stack[0]["line"], line("total += double"));

    let over = answer(&mut session, json!({ "step": "over" }));
    assert!(over["go"].as_str().unwrap().starts_with('o'), "{over}");
    // The next line begins there, so the step is done.
    let (_, next) = breakpoint(&mut session, line("CART.at.0"));
    registers[32] = next;
    ask(&mut session, json!({ "stopped": registers }));
    assert_eq!(answer(&mut session, json!("stepped"))["done"], true);

    // Into the function: first to its body, which has the argument.
    registers[32] = call;
    ask(&mut session, json!({ "stopped": registers }));
    let into = answer(&mut session, json!({ "step": "into" }));
    assert!(into["go"].as_str().unwrap().starts_with('n'), "{into}");
    let (_, body) = breakpoint(&mut session, line("let twice"));
    let entry = session.program.entry(body).unwrap();
    assert!(entry < body);
    registers[2] = 0x2000_7ff0;
    registers[1] = call + 4;
    registers[32] = entry;
    ask(&mut session, json!({ "stopped": registers }));
    let go = answer(&mut session, json!("stepped"));
    assert_eq!(go["go"], format!("u{body:08x}00000000"));
}
