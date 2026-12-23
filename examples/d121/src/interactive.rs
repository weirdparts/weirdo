//! Device construction and error translation for the interactive example.
use crate::board;
use crate::{halt, multitouch::telemetry};
use weird_gt911::Contacts;
use weird_hal::{
    chip,
    framebuffer::{Rgb565Framebuffer, Rgb565Layout},
    time::{Delay, Duration, Ticker},
};

pub static STATUS: telemetry::Telemetry = telemetry::Telemetry::new();

pub const WIDTH: u16 = board::display::TIMING.width;
pub const HEIGHT: u16 = board::display::TIMING.height;
pub const STRIDE: u16 = board::display::TIMING.stride_words;

/// Values preserve the documented serial status protocol.
#[derive(Clone, Copy, Debug)]
#[repr(u32)]
pub enum Error {
    Dimensions = 3,
    TouchInit = 4,
    Layout = 5,
    InvalidContacts = 6,
    TouchRead = 7,
    BufferUnavailable = 8,
    Submit = 9,
    Present = 10,
}

pub struct Devices {
    display: chip::display::Scanout,
    touch: board::touch::Touch,
    pub backlight: board::display::Backlight,
}

impl Devices {
    #[inline]
    pub fn initialize_touch(&mut self) -> Result<(), Error> {
        weird_gt911::initialize(&mut self.touch.bus, board::touch::ADDRESS, WIDTH, HEIGHT).map_err(
            |error| match error {
                weird_gt911::InitError::Dimensions => Error::Dimensions,
                _ => Error::TouchInit,
            },
        )
    }

    // The controller currently uses blocking I²C. Keep that explicit rather
    // than presenting a synchronous transaction as an async driver.
    #[inline]
    pub fn read_touch(&mut self) -> Result<Option<Contacts>, Error> {
        weird_gt911::poll(&mut self.touch.bus, board::touch::ADDRESS, WIDTH, HEIGHT).map_err(
            |error| match error {
                weird_gt911::Error::Bus(_) => Error::TouchRead,
                weird_gt911::Error::InvalidReport => Error::InvalidContacts,
            },
        )
    }

    #[inline]
    pub fn frame(&mut self, layout: Rgb565Layout) -> Result<Rgb565Framebuffer<'_>, Error> {
        let pixels = self
            .display
            .back_buffer_mut()
            .ok_or(Error::BufferUnavailable)?;
        Rgb565Framebuffer::new(layout, pixels).map_err(|_| Error::Layout)
    }

    #[inline]
    pub async fn present(&mut self) -> Result<(), Error> {
        self.display.queue_present().map_err(|_| Error::Submit)?;
        self.display
            .wait_present(&mut Delay)
            .await
            .map_err(|_| Error::Present)
    }
}

#[embassy_executor::task]
pub async fn report(mut uart: board::Console) {
    let mut ticker = Ticker::every(Duration::from_millis(10));
    loop {
        ticker.next().await;
        if STATUS.tick() {
            for &byte in &STATUS.line() {
                uart.write_byte(byte).await;
            }
        }
    }
}

pub fn setup() -> (Devices, board::Console) {
    let mut p = board::init().unwrap();
    let mut uart = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
        .unwrap()
        .unwrap();
    uart.write_blocking(b"\r\nweird-hal interactive demo\r\n");
    let panel = board::display::take(&mut p.pins).unwrap();
    let touch = match board::touch::take(p.touch_bus, &mut p.pins).unwrap() {
        Ok(touch) => touch,
        Err(_) => {
            uart.write_blocking(b"I2C INIT FAIL\r\n");
            halt();
        }
    };
    let memory = match board::psram(p.psram, |_| {}) {
        Ok(memory) => memory,
        Err(error) => {
            use chip::psram::Error;
            let status = match error {
                Error::Transfer(status) => status,
                _ => u32::MAX,
            };
            let mut line = *b"PSRAM FAIL 00000000\r\n";
            telemetry::hex(status, &mut line[11..19]);
            uart.write_blocking(&line);
            halt();
        }
    };
    let (mut front, mut back, _app_memory) = board::display_memory(memory);
    front.words_mut().fill(0x001f);
    back.words_mut().fill(0x001f);
    let display = match chip::display::Scanout::new(
        p.display,
        [front, back],
        board::display::TIMING,
        panel.rgb,
        board::display::CLOCK_PHASE,
    ) {
        Ok(display) => display,
        Err(_) => {
            uart.write_blocking(b"SCANOUT INIT FAIL\r\n");
            halt();
        }
    };
    (
        Devices {
            display,
            touch,
            backlight: panel.backlight,
        },
        uart,
    )
}
