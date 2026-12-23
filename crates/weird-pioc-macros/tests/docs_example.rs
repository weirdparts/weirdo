//! The docs/src/content/docs/chips/ch32x035/pioc.md example program behaves as described.
use weird_pioc::{Program, sfr, sim::Sim};

const SQUARE: Program<'static> = weird_pioc_macros::pioc!(
    r#"
            BS    SFR_PORT_DIR, SB_PORT_DIR0    ; IO0 is an output
    LOOP:   BTSS  SFR_SYS_CFG, SB_DATA_SW_MR    ; answer read by the host?
            BC    SFR_SYS_CFG, SB_INT_REQ       ; then drop the request
            MOVL  1 << SB_PORT_OUT0
            XOR   SFR_PORT_IO, F                ; toggle IO0
            BTSS  SFR_SYS_CFG, SB_DATA_MW_SR    ; a host command?
            JMP   LOOP
            MOV   SFR_CTRL_WR, A                ; take it (clears the flag)
            ADDL  1
            MOVA  SFR_CTRL_RD                   ; answer command + 1
            BS    SFR_SYS_CFG, SB_INT_REQ       ; and wake the host
            JMP   LOOP
    "#
);

#[test]
fn square_wave_and_mailbox() {
    let mut sim = Sim::with_program(SQUARE.code);
    sim.host_write(sfr::SYS_CFG, 0b0101);
    let mut edges = 0;
    let mut last = sim.level(0);
    for _ in 0..100 {
        sim.clock();
        edges += usize::from(sim.level(0) != last);
        last = sim.level(0);
    }
    assert!(edges >= 10, "{edges}");
    sim.host_write(sfr::CTRL_WR, 41);
    sim.run_until(1000, Sim::irq).unwrap().unwrap();
    assert_eq!(sim.host_read(sfr::CTRL_RD), 42);
    sim.run(20).unwrap();
    assert!(!sim.irq(), "the program drops SB_INT_REQ after the read");
}
