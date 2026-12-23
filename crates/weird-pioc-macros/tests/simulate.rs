//! pioc! programs from inline and file sources, run in the simulator.
use weird_pioc::{Program, sfr, sim::Sim};
use weird_pioc_macros::pioc;

const ECHO: Program<'static> = pioc!(file = "tests/fixtures/echo.asm");

const TOGGLE: Program<'static> = pioc!(
    r#"
            BS    SFR_PORT_DIR, SB_PORT_DIR0
    again:  BS    SFR_PORT_IO, SB_PORT_OUT0
            BC    SFR_PORT_IO, SB_PORT_OUT0
            JMP   again
    "#
);

#[test]
fn file_programs_include_files_and_run() {
    assert_eq!(ECHO.label("STEP"), Some(1));
    let mut s = Sim::with_program(ECHO.code);
    s.host_write(sfr::SYS_CFG, 1);
    s.host_write(sfr::CTRL_WR, 7);
    s.run(20).unwrap();
    assert_eq!(s.host_read(sfr::CTRL_RD), 8);
}

#[test]
fn inline_programs_run_with_cycle_timing() {
    let mut s = Sim::with_program(TOGGLE.code);
    s.host_write(sfr::SYS_CFG, 1 | 1 << sfr::sys::MST_IO_EN0);
    s.run(10).unwrap();
    // High one clock (BC), low three (JMP + BS): a 4-clock period.
    let mut levels = String::new();
    for _ in 0..8 {
        s.clock();
        levels.push(if s.level(0) { '1' } else { '0' });
    }
    assert!(
        levels.contains("10001000") || levels.contains("01000100"),
        "{levels}"
    );
}
