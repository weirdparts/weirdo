//! A custom PIOC program written inline with `pioc!`: a square wave on PC7
//! whose half period the host sets through the mailbox. Each command byte
//! `n` sets the half period to about `3 * n` clocks at 48 MHz, and the PIOC
//! answers with the number of commands so far. The host reports the round
//! trip once a second while a terminal is connected.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    embedded_io_async::Write,
    pioc::{Program, pioc},
    time::{Duration, Instant, Ticker},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

const SQUARE: Program<'static> = pioc!(
    r#"
    HALF    EQU   SFR_DATA_REG0         ; loop count per half period
    COUNT   EQU   SFR_DATA_REG1         ; commands answered
    SPIN    EQU   SFR_DATA_REG2
            BS    SFR_PORT_DIR, SB_PORT_DIR0
            MOVL  100
            MOVA  HALF
    WAVE:   BTSS  SFR_SYS_CFG, SB_DATA_SW_MR  ; answer read by the host?
            BC    SFR_SYS_CFG, SB_INT_REQ   ; then drop the request
            BTSC  SFR_SYS_CFG, SB_DATA_MW_SR
            CALL  COMMAND
            MOV   HALF, A
            MOVA  SPIN
    DELAY:  DECSZ SPIN
            JMP   DELAY
            MOVL  1 << SB_PORT_OUT0
            XOR   SFR_PORT_IO, F        ; toggle IO0
            JMP   WAVE
    COMMAND:
            MOV   SFR_CTRL_WR, A
            MOVA  HALF
            INC   COUNT
            MOV   COUNT, A
            MOVA  SFR_CTRL_RD
            BS    SFR_SYS_CFG, SB_INT_REQ
            RET
    "#
);

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut pioc = board::pioc!(p).ok().expect("PIOC unavailable");
    pioc.run(&SQUARE).ok().expect("load");
    let mut ticker = Ticker::every(Duration::from_secs(1));
    let mut half = 10u8;
    loop {
        ticker.next().await;
        half = half.wrapping_add(10).max(1);
        let start = Instant::now();
        let count = pioc.transact(half).await;
        let micros = start.elapsed().as_micros();
        if console.connected() {
            let mut line = Line::new();
            let _ = write!(
                line,
                "half={half} commands={count} round_trip_us={micros}\r\n"
            );
            let _ = console.write_all(line.as_bytes()).await;
        }
    }
}
