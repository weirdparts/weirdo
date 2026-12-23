#![no_std]
#![no_main]
//! Standalone SRAM touch diagnostic. Does not initialize display or PSRAM.
use core::{
    fmt::Write,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use embassy_executor::Spawner;
use weird_hal::{
    embedded_hal::{digital::InputPin, i2c::I2c},
    embedded_io::Write as _,
    time::Timer,
};
use weird_hal_d121_diagnostics::{board, halt};

static HEARTBEATS: AtomicU32 = AtomicU32::new(0);
struct Console(board::Console);
impl core::fmt::Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.0
            .write_all(text.as_bytes())
            .map_err(|_| core::fmt::Error)
    }
}
#[embassy_executor::task]
async fn heartbeat() {
    loop {
        Timer::after_millis(10).await;
        HEARTBEATS.fetch_add(1, Relaxed);
    }
}
async fn touch(mut touch: board::touch::Touch, mut log: Console) {
    // Read identity/configuration before asking the reusable driver to issue
    // its normal command/status writes. Never rewrite the configuration block.
    let mut identity = [0; 11];
    if let Err(error) = touch
        .bus
        .write_read(board::touch::ADDRESS, &[0x81, 0x40], &mut identity)
    {
        writeln!(log, "GT911 ID FAIL {error:?}\r").unwrap();
        halt();
    }
    writeln!(log, "GT911 ID {identity:02x?}\r").unwrap();
    if &identity[..4] != b"911\0" {
        writeln!(log, "GT911 PRODUCT MISMATCH\r").unwrap();
        halt();
    }
    let mut config = [0; 6];
    if let Err(error) = touch
        .bus
        .write_read(board::touch::ADDRESS, &[0x80, 0x47], &mut config)
    {
        writeln!(log, "GT911 CONFIG FAIL {error:?}\r").unwrap();
        halt();
    }
    let width = u16::from_le_bytes([config[1], config[2]]);
    let height = u16::from_le_bytes([config[3], config[4]]);
    writeln!(
        log,
        "GT911 CONFIG version={} width={width} height={height} contacts={}\r",
        config[0],
        config[5] & 15
    )
    .unwrap();
    let driver = gt911::Gt911Blocking::new(board::touch::ADDRESS);
    if let Err(error) = driver.init(&mut touch.bus) {
        writeln!(log, "GT911 INIT FAIL {error:?}\r").unwrap();
        halt();
    }
    writeln!(
        log,
        "TOUCH READY; tap corners, drag, then release; display stays disabled\r"
    )
    .unwrap();
    let mut polls = 0u32;
    let mut events = 0u32;
    loop {
        match driver.get_touch(&mut touch.bus) {
            Ok(Some(point)) => {
                events += 1;
                writeln!(
                    log,
                    "TOUCH id={} x={} y={} area={}\r",
                    point.track_id, point.x, point.y, point.area
                )
                .unwrap();
                if point.x >= width || point.y >= height {
                    writeln!(log, "TOUCH OUT OF RANGE\r").unwrap();
                }
            }
            Ok(None) => {
                events += 1;
                writeln!(log, "RELEASE\r").unwrap();
            }
            Err(gt911::Error::NotReady) => (),
            Err(error) => {
                writeln!(log, "TOUCH FAIL {error:?}\r").unwrap();
                halt();
            }
        }
        polls = polls.wrapping_add(1);
        if polls.is_multiple_of(100) {
            writeln!(
                log,
                "TOUCH POLL {polls} events={events} heartbeat={} int={}\r",
                HEARTBEATS.load(Relaxed),
                u8::from(touch.interrupt.is_high().unwrap())
            )
            .unwrap();
        }
        Timer::after_millis(10).await;
    }
}
#[embassy_executor::main(entry = "weird_hal::entry")]
async fn main(spawner: Spawner) {
    let mut p = board::init().unwrap();
    let mut log = Console(
        board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
            .unwrap()
            .unwrap(),
    );
    writeln!(log, "\r\nweird-hal GT911 SRAM diagnostic\r").unwrap();
    let hardware = match board::touch::take(p.touch_bus, &mut p.pins).unwrap() {
        Ok(touch) => touch,
        Err(error) => {
            writeln!(log, "I2C INIT FAIL {error:?}\r").unwrap();
            halt();
        }
    };
    spawner.spawn(heartbeat().unwrap());
    touch(hardware, log).await
}
