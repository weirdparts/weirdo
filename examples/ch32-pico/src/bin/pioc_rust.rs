//! A PIOC program written in Rust with `#[pioc::program]`: a square wave on
//! PC7 whose half period the host retunes through a shared variable. The
//! program also counts periods and answers mailbox pings, and the host
//! reports both once a second while a terminal is connected.
#![no_std]
#![no_main]
use core::fmt::Write as _;
use weird_hal::{
    embedded_io_async::Write,
    pioc::program,
    time::{Duration, Instant, Ticker},
};
#[path = "../line.rs"]
mod line;
use line::Line;
pub mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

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
            // Answer a ping with ping + 1, without stopping the wave.
            if let Some(ping) = host::try_recv() {
                host::send(ping + 1);
            }
            if !host::reply_pending() {
                host::clear_interrupt();
            }
        }
    }
}

#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    let p = board::init();
    let mut console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut pioc = board::pioc!(p).ok().expect("PIOC unavailable");
    pioc.run(&square::PROGRAM).ok().expect("load");
    let mut ticker = Ticker::every(Duration::from_secs(1));
    let mut ping = 0u8;
    for half_us in [500u16, 250, 100, 50, 1000].into_iter().cycle() {
        ticker.next().await;
        pioc.set(square::HALF_US, half_us);
        ping = ping.wrapping_add(1);
        let start = Instant::now();
        let pong = pioc.transact(ping).await;
        let micros = start.elapsed().as_micros();
        let periods = pioc.get(square::PERIODS);
        if console.connected() {
            let mut line = Line::new();
            let _ = write!(
                line,
                "half_us={half_us} periods={periods} ping={ping} pong={pong} round_trip_us={micros}\r\n"
            );
            let _ = console.write_all(line.as_bytes()).await;
        }
    }
    unreachable!()
}
