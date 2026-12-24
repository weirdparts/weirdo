// Application side of the browser SDK. The native runtime owns the actual
// peripherals. No Rust types, including Future and Waker, cross this ABI.
#![no_std]
#![allow(async_fn_in_trait)]
// Stable since the version that compiles these drivers everywhere else.
#![cfg_attr(diretta, feature(let_chains, unsigned_is_multiple_of))]

unsafe extern "C" {
    fn browser_usb(op: u32, buf: *mut u8, len: usize) -> i32;
    #[cfg(chiare)]
    fn browser_delay(ms: u32);
    #[cfg(chiare)]
    fn browser_report(buf: *mut u8) -> usize;
    #[cfg(diretta)]
    fn browser_usb_more(op: u32, buf: *mut u8, len: usize) -> i32;
    #[cfg(diretta)]
    fn browser_start(image: *const u32, release_jtag: bool, clock_hz: u32) -> u32;
    #[cfg(diretta)]
    fn browser_usb_start();
    #[cfg(diretta)]
    fn browser_capture();
    #[cfg(diretta)]
    fn browser_handler(source: usize, handler: usize);
}

// The drivers are the native ones, compiled with the application. pack.py copies
// them here. The trap, USB, the clocks and the circuit's image belong to the
// runtime, which was built in advance.
#[cfg(diretta)]
#[path = "hal/can.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod can;
#[cfg(diretta)]
#[path = "hal/countdown.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod countdown;
#[cfg(diretta)]
#[path = "hal/crc.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod crc;
#[cfg(diretta)]
#[path = "hal/dma.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod dma;
#[cfg(diretta)]
#[path = "hal/fabric.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod fabric;
#[cfg(diretta)]
#[path = "hal/fcb.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod fcb;
#[cfg(diretta)]
#[path = "hal/flash.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod flash;
#[cfg(diretta)]
#[path = "hal/i2c.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod i2c;
#[cfg(diretta)]
#[path = "hal/irq.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod irq;
#[cfg(diretta)]
#[path = "hal/iwdg.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod iwdg;
#[cfg(diretta)]
#[path = "hal/mac.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod mac;
#[cfg(diretta)]
#[path = "hal/peripherals.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod peripherals;
#[cfg(diretta)]
#[path = "hal/port.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod port;
#[cfg(diretta)]
#[path = "hal/rtc.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod rtc;
#[cfg(diretta)]
#[path = "hal/spi.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod spi;
#[cfg(diretta)]
#[path = "hal/system.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod system;
#[cfg(diretta)]
#[path = "hal/timer.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod timer;
#[cfg(diretta)]
#[path = "hal/uart.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod uart;
#[cfg(diretta)]
#[path = "hal/watchdog.rs"]
#[allow(dead_code)]
#[doc(hidden)]
pub mod watchdog;
#[cfg(diretta)]
const DIAGNOSTIC: *mut u32 = 0x2000_1000 as *mut u32;
#[cfg(diretta)]
const SRAM_TOP: usize = 0x2002_0000;
#[cfg(diretta)]
#[allow(dead_code)]
const DEVICE_ID: *const u32 = 0x0300_0100 as *const u32;
/// Interrupt lines of the circuit come after the sources of the processor's
/// own peripherals.
#[cfg(diretta)]
const FABRIC_LINES: usize = 64;
/// Call `handler` from the runtime's trap.
#[cfg(diretta)]
fn set_handler(source: usize, handler: fn()) {
    unsafe { browser_handler(source, handler as usize) };
}

#[cfg(chiare)]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe extern "C" {
        fn browser_panic() -> !;
    }
    unsafe { browser_panic() }
}

pub struct Console(());
impl Console {
    #[cfg(chiare)]
    pub fn connected(&self) -> bool {
        unsafe { browser_usb(0, core::ptr::null_mut(), 0) != 0 }
    }
    #[cfg(chiare)]
    pub fn try_read(&mut self, buf: &mut [u8]) -> Result<usize, ()> {
        unsafe {
            browser_usb(1, buf.as_mut_ptr(), buf.len())
                .try_into()
                .map_err(|_| ())
        }
    }
    #[cfg(chiare)]
    pub fn try_write(&mut self, buf: &[u8]) -> Result<usize, ()> {
        unsafe {
            browser_usb(2, buf.as_ptr().cast_mut(), buf.len())
                .try_into()
                .map_err(|_| ())
        }
    }
    #[cfg(diretta)]
    pub fn read(&mut self, buf: &mut [u8]) -> usize {
        unsafe { browser_usb(1, buf.as_mut_ptr(), buf.len()) as usize }
    }
    #[cfg(diretta)]
    pub fn write(&mut self, buf: &[u8]) -> usize {
        unsafe { browser_usb(2, buf.as_ptr().cast_mut(), buf.len()) as usize }
    }
}

/// The rest of the native `UsbSerial`.
#[cfg(diretta)]
impl Console {
    fn more(&self, op: u32, bytes: &[u8]) -> i32 {
        unsafe { browser_usb_more(op, bytes.as_ptr().cast_mut(), bytes.len()) }
    }
    pub fn is_open(&self) -> bool {
        unsafe { browser_usb(0, core::ptr::null_mut(), 0) != 0 }
    }
    pub fn is_configured(&self) -> bool {
        self.more(0, &[]) != 0
    }
    pub fn tx_idle(&mut self) -> bool {
        self.more(1, &[]) != 0
    }
    pub fn poll(&mut self) {
        self.more(2, &[]);
    }
    pub fn frame(&self) -> u16 {
        self.more(3, &[]) as u16
    }
    pub fn read_byte(&mut self) -> Option<u8> {
        let mut byte = [0];
        (self.read(&mut byte) == 1).then_some(byte[0])
    }
    pub fn write_all(&mut self, bytes: &[u8]) {
        self.more(4, bytes);
    }
    pub fn set_product(&mut self, name: &'static str) {
        self.more(5, name.as_bytes());
    }
}
#[cfg(diretta)]
impl core::fmt::Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        self.write_all(text.as_bytes());
        Ok(())
    }
}

#[cfg(chiare)]
pub mod crash {
    pub struct Report([u8; 128], usize);
    impl Report {
        pub fn as_bytes(&self) -> &[u8] {
            &self.0[..self.1]
        }
    }
    pub fn take_report() -> Option<Report> {
        let mut bytes = [0; 128];
        let n = unsafe { super::browser_report(bytes.as_mut_ptr()) };
        (n != 0).then_some(Report(bytes, n))
    }
}

#[cfg(chiare)]
#[macro_export]
macro_rules! pin {
    ($p:ident, status_led) => {
        $p.PB12
    };
}

pub mod chip {
    #[cfg(chiare)]
    pub mod gpio {
        use super::super::board::Peripheral;
        unsafe extern "C" {
            fn browser_led(op: u8, high: bool) -> bool;
        }
        #[derive(Copy, Clone, PartialEq, Eq)]
        pub enum Level {
            Low,
            High,
        }
        // All speed choices select the same hardware mode on CH32X035.
        #[derive(Default)]
        pub enum Speed {
            Low,
            Medium,
            #[default]
            High,
        }
        pub struct Output<'d>(core::marker::PhantomData<&'d mut ()>);
        impl Output<'static> {
            pub fn new(_: Peripheral<12>, level: Level, _: Speed) -> Self {
                unsafe {
                    browser_led(0, level == Level::High);
                }
                Self(core::marker::PhantomData)
            }
        }
        impl Output<'_> {
            pub fn set_level(&mut self, level: Level) {
                unsafe {
                    browser_led(1, level == Level::High);
                }
            }
            pub fn set_high(&mut self) {
                self.set_level(Level::High);
            }
            pub fn set_low(&mut self) {
                self.set_level(Level::Low);
            }
            pub fn is_set_high(&self) -> bool {
                unsafe { browser_led(2, false) }
            }
            pub fn is_set_low(&self) -> bool {
                !self.is_set_high()
            }
            pub fn toggle(&mut self) {
                unsafe {
                    browser_led(3, false);
                }
            }
        }
        impl Drop for Output<'_> {
            fn drop(&mut self) {
                unsafe {
                    browser_led(4, false);
                }
            }
        }
    }

    #[cfg(chiare)]
    pub mod delay {
        pub struct Delay;
        impl Delay {
            pub fn delay_ms(&mut self, ms: u32) {
                unsafe { super::super::browser_delay(ms) }
            }
        }
    }
    #[cfg(diretta)]
    pub use super::{
        can, countdown, crc, dma, fcb, flash, i2c, irq, iwdg, mac, peripherals::Peripherals, port,
        rtc, spi, system, timer, uart, watchdog,
    };
    #[cfg(diretta)]
    pub fn init() -> Peripherals {
        static mut TAKEN: bool = false;
        unsafe {
            assert!(!TAKEN);
            TAKEN = true;
        }
        Peripherals::new()
    }
    #[cfg(diretta)]
    pub mod usb {
        pub use super::super::Console as UsbSerial;
        impl UsbSerial {
            /// # Safety
            /// Only the generated board makes the one console, after it loaded
            /// a circuit with the USB clock.
            pub unsafe fn new() -> Self {
                Self(())
            }
            /// # Safety
            /// As [`UsbSerial::new`], for programs that the loader started.
            pub unsafe fn with_loader_reset(self) -> Self {
                unsafe { crate::browser_usb_start() };
                self
            }
            /// # Safety
            /// The circuit must have cores with registers.
            pub unsafe fn with_capture(self) -> Self {
                unsafe { crate::browser_capture() };
                self
            }
        }
    }
    #[cfg(diretta)]
    pub mod fabric {
        pub use crate::fabric::*;
        /// # Safety
        /// Only the generated board calls this, for the circuit it describes.
        pub unsafe fn start(image: *const u32, release_jtag: bool, clock_hz: u32) -> u32 {
            unsafe { crate::browser_start(image, release_jtag, clock_hz) }
        }
    }
}

// Diretta projects generate their board from weird.toml.
#[cfg(chiare)]
#[allow(non_snake_case)]
pub mod board {
    use super::Console;
    pub use crate::pin;
    pub struct Peripheral<const N: u8>(());
    pub struct Board {
        pub PB12: Peripheral<12>,
        pub USBFS: Peripheral<0>,
        pub PC16: Peripheral<16>,
        pub PC17: Peripheral<17>,
    }
    pub fn usb_console(_: Peripheral<0>, _: Peripheral<16>, _: Peripheral<17>) -> Console {
        Console(())
    }
    pub fn init() -> Board {
        // Application code runs on one foreground thread.
        static mut TAKEN: bool = false;
        unsafe {
            assert!(!TAKEN);
            TAKEN = true;
        }
        Board {
            PB12: Peripheral(()),
            USBFS: Peripheral(()),
            PC16: Peripheral(()),
            PC17: Peripheral(()),
        }
    }
}

#[cfg(embassy)]
mod tasks;
#[cfg(embassy)]
pub use tasks::*;

#[cfg(embassy)]
pub mod embedded_io_async {
    use super::Console;
    #[cfg(diretta)]
    use super::time::Timer;
    #[cfg(chiare)]
    async fn transfer(write: bool, ptr: *mut u8, len: usize) -> Result<usize, ()> {
        use core::task::Poll;
        unsafe extern "C" {
            fn browser_poll_usb(write: bool, ptr: *mut u8, len: usize, id: usize) -> i32;
        }
        core::future::poll_fn(|cx| {
            match unsafe { browser_poll_usb(write, ptr, len, cx.waker().data() as usize) } {
                -2 => Poll::Pending,
                -1 => Poll::Ready(Err(())),
                n => Poll::Ready(Ok(n as usize)),
            }
        })
        .await
    }
    pub trait Read {
        async fn read(&mut self, buf: &mut [u8]) -> Result<usize, ()>;
    }
    pub trait Write {
        async fn write(&mut self, buf: &[u8]) -> Result<usize, ()>;
        async fn write_all(&mut self, mut buf: &[u8]) -> Result<(), ()> {
            while !buf.is_empty() {
                buf = &buf[self.write(buf).await?..];
            }
            Ok(())
        }
    }
    impl Read for Console {
        async fn read(&mut self, buf: &mut [u8]) -> Result<usize, ()> {
            #[cfg(chiare)]
            return transfer(false, buf.as_mut_ptr(), buf.len()).await;
            #[cfg(diretta)]
            while !buf.is_empty() {
                let n = unsafe { super::browser_usb(1, buf.as_mut_ptr(), buf.len()) };
                if n > 0 {
                    return Ok(n as usize);
                }
                Timer::after_millis(1).await;
            }
            #[cfg(diretta)]
            return Ok(0);
        }
    }
    impl Write for Console {
        async fn write(&mut self, buf: &[u8]) -> Result<usize, ()> {
            #[cfg(chiare)]
            return transfer(true, buf.as_ptr().cast_mut(), buf.len()).await;
            #[cfg(diretta)]
            while !buf.is_empty() {
                let n = unsafe { super::browser_usb(2, buf.as_ptr().cast_mut(), buf.len()) };
                if n > 0 {
                    return Ok(n as usize);
                }
                Timer::after_millis(1).await;
            }
            #[cfg(diretta)]
            return Ok(0);
        }
    }
}
