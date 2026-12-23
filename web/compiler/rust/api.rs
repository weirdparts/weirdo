// Application side of the browser SDK. The native runtime owns the actual
// peripherals. No Rust types, including Future and Waker, cross this ABI.
#![no_std]
#![allow(async_fn_in_trait)]

unsafe extern "C" {
    fn browser_usb(op: u32, buf: *mut u8, len: usize) -> i32;
    #[cfg(chiare)]
    fn browser_delay(ms: u32);
    #[cfg(chiare)]
    fn browser_report(buf: *mut u8) -> usize;
    #[cfg(all(diretta, embassy))]
    fn browser_lights(op: u8, value: u8) -> u8;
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
    #[cfg(all(diretta, embassy))]
    pub mod fabric {
        use super::super::browser_lights;
        pub struct Gpio(pub(crate) ());
        impl Gpio {
            pub fn set_outputs(&mut self, mask: u8) {
                unsafe {
                    browser_lights(0, mask);
                }
            }
            pub fn write(&mut self, levels: u8) {
                unsafe {
                    browser_lights(1, levels);
                }
            }
            pub fn read(&self) -> u8 {
                unsafe { browser_lights(2, 0) }
            }
        }
    }
}

#[allow(non_snake_case)]
pub mod board {
    use super::Console;
    #[cfg(chiare)]
    pub use crate::pin;
    #[cfg(chiare)]
    pub struct Peripheral<const N: u8>(());
    #[cfg(chiare)]
    pub struct Board {
        pub PB12: Peripheral<12>,
        pub USBFS: Peripheral<0>,
        pub PC16: Peripheral<16>,
        pub PC17: Peripheral<17>,
    }
    #[cfg(chiare)]
    pub fn usb_console(_: Peripheral<0>, _: Peripheral<16>, _: Peripheral<17>) -> Console {
        Console(())
    }
    #[cfg(diretta)]
    pub struct Fabric {
        pub usb: Console,
        #[cfg(embassy)]
        pub lights: super::chip::fabric::Gpio,
    }
    #[cfg(diretta)]
    pub struct Board {
        pub fabric: Fabric,
    }
    pub fn init() -> Board {
        // Both targets run application code on one foreground thread.
        static mut TAKEN: bool = false;
        unsafe {
            assert!(!TAKEN);
            TAKEN = true;
        }
        #[cfg(chiare)]
        return Board {
            PB12: Peripheral(()),
            USBFS: Peripheral(()),
            PC16: Peripheral(()),
            PC17: Peripheral(()),
        };
        #[cfg(diretta)]
        return Board {
            fabric: Fabric {
                usb: Console(()),
                #[cfg(embassy)]
                lights: super::chip::fabric::Gpio(()),
            },
        };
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
