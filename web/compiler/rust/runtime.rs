// Compiled at SDK packaging time by native Weirdo, with the starter's own
// build.rs, startup, HAL, executor, linker scripts and fabric configuration.
// Only C scalars, pointers and callbacks cross the compiler version boundary.
#![no_std]
#![no_main]

#[allow(dead_code)]
mod board {
    include!(concat!(env!("OUT_DIR"), "/board.rs"));
}

unsafe extern "C" {
    fn browser_main();
}

#[cfg(feature = "ag32vf303kcu6")]
type Console = weird_hal::chip::usb::UsbSerial;
#[cfg(feature = "ch32x035g8u6")]
type Console = weird_hal::usb::Console;

// Only the foreground entry or the single spin executor accesses the handles.
// The application-side types expose one non-Copy owner per peripheral.
static mut USB: Option<Console> = None;

#[weird_hal::entry]
fn main() -> ! {
    #[cfg(feature = "ch32x035g8u6")]
    unsafe {
        let p = board::init();
        led::take(board::pin!(p, status_led));
        USB = Some(board::usb_console(p.USBFS, p.PC16, p.PC17));
    }
    #[cfg(browser_async)]
    executor::run();
    #[cfg(not(browser_async))]
    unsafe {
        browser_main();
        loop {
            core::hint::spin_loop()
        }
    }
}

#[cfg(feature = "ag32vf303kcu6")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop()
    }
}

#[unsafe(no_mangle)]
#[cfg_attr(feature = "ag32vf303kcu6", unsafe(link_section = ".usb_service"))]
extern "C" fn browser_usb(op: u32, buf: *mut u8, len: usize) -> i32 {
    // SAFETY: initialization precedes browser_main and calls do not overlap.
    let usb = unsafe { (*(&raw mut USB)).as_mut().unwrap() };
    #[cfg(feature = "ch32x035g8u6")]
    unsafe {
        match op {
            0 => usb.connected() as i32,
            1 => usb
                .try_read(core::slice::from_raw_parts_mut(buf, len))
                .map_or(-1, |n| n as i32),
            2 => usb
                .try_write(core::slice::from_raw_parts(buf, len))
                .map_or(-1, |n| n as i32),
            _ => -1,
        }
    }
    #[cfg(feature = "ag32vf303kcu6")]
    unsafe {
        match op {
            0 => usb.is_open() as i32,
            1 => usb.read(core::slice::from_raw_parts_mut(buf, len)) as i32,
            2 => usb.write(core::slice::from_raw_parts(buf, len)) as i32,
            _ => -1,
        }
    }
}

// These are on their own, so that the linker leaves them out of programs that
// don't use them.
#[cfg(feature = "ag32vf303kcu6")]
#[unsafe(no_mangle)]
extern "C" fn browser_usb_more(op: u32, buf: *mut u8, len: usize) -> i32 {
    // SAFETY: as above. `set_product` passes a text that lasts.
    unsafe {
        let usb = (*(&raw mut USB)).as_mut().unwrap();
        match op {
            0 => usb.is_configured() as i32,
            1 => usb.tx_idle() as i32,
            2 => {
                usb.poll();
                0
            }
            3 => usb.frame().into(),
            4 => {
                usb.write_all(core::slice::from_raw_parts(buf, len));
                0
            }
            _ => {
                let name = core::slice::from_raw_parts(buf, len);
                usb.set_product(core::str::from_utf8_unchecked(name));
                0
            }
        }
    }
}

#[cfg(feature = "ag32vf303kcu6")]
#[unsafe(no_mangle)]
extern "C" fn browser_capture() {
    let usb = &raw mut USB;
    // SAFETY: as above. The circuit of a project that calls this has the recorder.
    unsafe { *usb = (*usb).take().map(|usb| usb.with_capture()) };
}

#[cfg(feature = "ch32x035g8u6")]
#[unsafe(no_mangle)]
extern "C" fn browser_report(dst: *mut u8) -> usize {
    let Some(report) = weird_hal::crash::take_report() else {
        return 0;
    };
    let bytes = report.as_bytes();
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len()) };
    bytes.len()
}

#[cfg(feature = "ch32x035g8u6")]
#[unsafe(no_mangle)]
extern "C" fn browser_delay(ms: u32) {
    weird_hal::chip::delay::Delay.delay_ms(ms);
}

// The application's own board.rs starts the chip through these, with the clock
// and circuit of its weird.toml. Programs in RAM have little room for code, and
// more beside the USB driver.
#[cfg(feature = "ag32vf303kcu6")]
#[unsafe(no_mangle)]
#[cfg_attr(feature = "ag32vf303kcu6", unsafe(link_section = ".usb_service"))]
extern "C" fn browser_start(image: *const u32, release_jtag: bool, clock_hz: u32) -> u32 {
    // SAFETY: board.rs calls this once, with the address of the circuit that
    // the loader put there.
    unsafe { weird_hal::chip::fabric::start(image, release_jtag, clock_hz) }
}

#[cfg(feature = "ag32vf303kcu6")]
#[unsafe(no_mangle)]
#[cfg_attr(feature = "ag32vf303kcu6", unsafe(link_section = ".usb_service"))]
extern "C" fn browser_usb_start() {
    let usb = &raw mut USB;
    // SAFETY: board.rs calls this once, for a circuit with the USB clock.
    unsafe { *usb = Some(Console::new().with_loader_reset()) };
}

/// Call `handler` for one of the processor's interrupt sources, or for a line of
/// the circuit from 64.
#[cfg(feature = "ag32vf303kcu6")]
#[unsafe(no_mangle)]
extern "C" fn browser_handler(source: usize, handler: usize) {
    use weird_hal::chip::{fabric, irq};
    // SAFETY: the application holds the one handle for this source, and passes
    // the address of a function without arguments.
    unsafe {
        let handler = core::mem::transmute::<usize, fn()>(handler);
        if source < 64 {
            irq::Interrupt::new(source as u8).enable(handler);
        } else {
            fabric::Interrupt::new((source - 64) as u8).enable(handler);
        }
    }
}

#[cfg(browser_async)]
mod executor {
    use core::{
        future::Future,
        pin::{Pin, pin},
        task::{Context, Poll, Waker},
    };
    use embassy_executor::{Executor, Spawner, raw::TaskStorage};
    use weird_hal::time::{Duration, Instant, Timer};

    type Callback = unsafe extern "C" fn(*mut u8, usize) -> bool;
    struct AppTask {
        slot: usize,
        poll: Callback,
        data: *mut u8,
    }
    const COUNT: usize = 8;
    static TASKS: [TaskStorage<AppTask>; COUNT] = [const { TaskStorage::new() }; COUNT];
    static mut WAKERS: [Option<Waker>; COUNT] = [const { None }; COUNT];
    static mut SPAWNER: Option<Spawner> = None;

    impl Future for AppTask {
        type Output = ();
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            // Each static Embassy task has one permanent waker, even on reuse.
            unsafe {
                if (*(&raw const WAKERS))[self.slot].is_none() {
                    (*(&raw mut WAKERS))[self.slot] = Some(cx.waker().clone());
                }
                if (self.poll)(self.data, self.slot) {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            }
        }
    }

    pub fn run() -> ! {
        let mut executor = Executor::new();
        // The executor never returns or moves after run.
        let executor = unsafe { &mut *(&raw mut executor) };
        executor.run(|spawner| unsafe {
            SPAWNER = Some(spawner);
            super::browser_main();
        })
    }

    #[unsafe(no_mangle)]
    extern "C" fn browser_spawn(poll: Callback, data: *mut u8) -> bool {
        for (slot, task) in TASKS.iter().enumerate() {
            if let Ok(token) = task.spawn(|| AppTask { slot, poll, data }) {
                unsafe { SPAWNER.unwrap().spawn(token) };
                return true;
            }
        }
        false
    }

    pub(super) fn waker(id: usize) -> &'static Waker {
        // Only exposed after first poll. Embassy retains each task forever.
        unsafe { (*(&raw const WAKERS))[id].as_ref().unwrap() }
    }
    #[unsafe(no_mangle)]
    extern "C" fn browser_wake(id: usize) {
        waker(id).wake_by_ref()
    }
    #[unsafe(no_mangle)]
    extern "C" fn browser_deadline(ms: u64) -> u64 {
        (Instant::now() + Duration::from_millis(ms)).as_ticks()
    }
    #[unsafe(no_mangle)]
    extern "C" fn browser_timer(ticks: u64, id: usize) -> bool {
        let at = Instant::from_ticks(ticks);
        if Instant::now() >= at {
            return true;
        }
        let _ = pin!(Timer::at(at)).poll(&mut Context::from_waker(waker(id)));
        false
    }
}

#[cfg(feature = "ch32x035g8u6")]
#[unsafe(no_mangle)]
extern "C" fn browser_panic() -> ! {
    panic!("Rust application panic")
}

#[cfg(feature = "ch32x035g8u6")]
mod led {
    use weird_hal::chip::{
        Peri,
        gpio::{Level, Output, Speed},
        peripherals::PB12,
    };
    static mut PIN: Option<Peri<'static, PB12>> = None;
    static mut OUTPUT: Option<Output<'static>> = None;

    pub fn take(pin: Peri<'static, PB12>) {
        unsafe {
            PIN = Some(pin);
        }
    }

    #[unsafe(no_mangle)]
    extern "C" fn browser_led(op: u8, high: bool) -> bool {
        // The application consumes PB12 on construction and releases the
        // driver's output on drop. No other code can claim the pin.
        unsafe {
            let output = &mut *(&raw mut OUTPUT);
            match op {
                0 => {
                    let pin = (*(&raw mut PIN)).take().unwrap();
                    *output = Some(Output::new(pin, Level::from(high), Speed::default()));
                }
                1 => output.as_mut().unwrap().set_level(Level::from(high)),
                2 => return output.as_ref().unwrap().is_set_high(),
                3 => output.as_mut().unwrap().toggle(),
                _ => *output = None,
            }
        }
        false
    }
}

// The Chiare HAL registers a USB interrupt waker on the first poll.
// On a wake, the next poll retries the transfer using the original buffer.
#[cfg(all(feature = "ch32x035g8u6", browser_async))]
#[unsafe(no_mangle)]
extern "C" fn browser_poll_usb(write: bool, buf: *mut u8, len: usize, id: usize) -> i32 {
    use core::{
        future::Future,
        pin::pin,
        task::{Context, Poll},
    };
    use weird_hal::embedded_io_async::{Read, Write};
    let usb = unsafe { (*(&raw mut USB)).as_mut().unwrap() };
    let mut cx = Context::from_waker(executor::waker(id));
    let state = if write {
        pin!(usb.write(unsafe { core::slice::from_raw_parts(buf, len) })).poll(&mut cx)
    } else {
        pin!(usb.read(unsafe { core::slice::from_raw_parts_mut(buf, len) })).poll(&mut cx)
    };
    match state {
        Poll::Ready(Ok(n)) => n as i32,
        Poll::Ready(Err(_)) => -1,
        Poll::Pending => -2,
    }
}
