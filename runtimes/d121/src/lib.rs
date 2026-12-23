//! Experimental foreign runtime static archive. It owns startup/panic integration;
//! the reusable FFI crate has neither a panic handler nor an application entry.
#![cfg_attr(target_os = "none", no_std)]

#[cfg(feature = "arduino-heap")]
mod arduino_heap;

// This is a second-stage RAM execution contract. Persistent builds must retain
// the checked SRAM/NOR first stage and its early BOOT recovery hook.
#[cfg(all(target_os = "none", feature = "psram-runtime", weird_boot_recovery))]
compile_error!(
    "PSRAM runtime is RAM-only; persistent firmware requires the checked first stage with BOOT recovery"
);

#[cfg(all(not(target_os = "none"), feature = "host-test"))]
#[unsafe(no_mangle)]
pub extern "C" fn weird_test_install() -> u32 {
    weird_hal_ffi::install(weird_hal_ffi::Platform::new())
        .map(|_| weird_hal_ffi::WEIRD_OK)
        .unwrap_or(weird_hal_ffi::WEIRD_BUSY)
}
#[cfg(all(not(target_os = "none"), feature = "host-test"))]
#[unsafe(no_mangle)]
pub extern "C" fn weird_test_gpio_interrupt(pin: u32) {
    weird_hal_ffi::test_gpio_interrupt(pin);
}
/// Simulate a remote controller writing `write_len` bytes (none if null),
/// then reading up to `capacity`; returns the reply length.
/// # Safety
/// Non-null buffers must be valid for their lengths.
#[cfg(all(not(target_os = "none"), feature = "host-test"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_test_i2c_target(
    write: *const u8,
    write_len: u32,
    read: *mut u8,
    capacity: u32,
) -> u32 {
    // SAFETY: the caller's buffers; host conformance only.
    let write = (!write.is_null())
        .then(|| unsafe { core::slice::from_raw_parts(write, write_len as usize) });
    let read = unsafe { core::slice::from_raw_parts_mut(read, capacity as usize) };
    weird_hal_ffi::test_i2c_target(write, read) as u32
}

#[cfg(target_os = "none")]
mod firmware {
    #[cfg(feature = "psram-runtime")]
    mod diagnostics;
    #[cfg(feature = "ui-benchmark")]
    mod ui_benchmark;
    use weird_hal_ffi::{Platform, install};
    #[allow(dead_code)]
    mod board {
        include!(concat!(env!("OUT_DIR"), "/board.rs"));
    }

    unsafe extern "C" {
        fn weird_foreign_main() -> !;
        static __preinit_array_start: u32;
        static __preinit_array_end: u32;
        static __init_array_start: u32;
        static __init_array_end: u32;
    }

    // No libc constructor runner is needed. The generated linker collects only
    // compiler-emitted function pointers; Rust startup initialized data/BSS first.
    unsafe fn constructors(mut at: *const u32, end: *const u32) {
        while at < end {
            // SAFETY: the caller supplies the linker's aligned, initialized array
            // of valid extern-C no-argument functions, and calls it exactly once.
            unsafe {
                let function: unsafe extern "C" fn() = core::mem::transmute(at.read());
                function();
                at = at.add(1);
            }
        }
    }

    #[weird_hal::entry]
    fn main() -> ! {
        let (mut p, uarts) = board::init().expect("board initialization").split_uarts();
        #[cfg(feature = "touch")]
        let touch_bus = p.take_touch_bus().expect("touch controller");
        let console = board::console(p.console, &mut p.pins, board::CONSOLE_BAUD)
            .expect("console ownership")
            .expect("console configuration");
        #[cfg(feature = "psram-runtime")]
        {
            diagnostics::enable();
            diagnostics::message(format_args!("PSRAM RUNTIME OK\r\n"));
        }
        #[cfg(feature = "psram-runtime")]
        let (_free, console) = {
            let mut free = p
                .psram
                .adopt_from_runtime()
                .expect("initialized PSRAM adoption");
            let bytes = free.bytes_mut();
            assert!(!bytes.is_empty());
            bytes[0] = 0x53;
            let last = bytes.len() - 1;
            bytes[last] = 0xa7;
            assert_eq!(bytes[0], 0x53);
            assert_eq!(bytes[last], 0xa7);
            let mut console = console;
            console.write_blocking(b"PSRAM ADOPT OK\r\n");
            (free, console)
        };
        // Reset touch before panel activation when both are selected, while
        // retaining independent controller, bus and framebuffer ownership.
        #[cfg(feature = "display")]
        let panel = board::display::take(&mut p.pins).expect("panel pins");
        #[cfg(feature = "touch")]
        let touch = board::touch::take(touch_bus, &mut p.pins)
            .expect("touch pins")
            .expect("touch bus");
        #[cfg(all(feature = "touch", feature = "psram-runtime"))]
        diagnostics::trace(format_args!("STARTUP touch reset OK\r\n"));
        #[cfg(feature = "display")]
        let (display, mut backlight, _unused) = {
            use weird_hal::chip::display::Scanout;
            let timing = board::display::TIMING;
            let words = usize::from(timing.stride_words) * usize::from(timing.height);
            let (mut front, rest) = _free
                .split_at_words(words)
                .unwrap_or_else(|_| panic!("front buffer"));
            let (mut back, unused) = rest
                .split_at_words(words)
                .unwrap_or_else(|_| panic!("back buffer"));
            front.words_mut().fill(0x001f);
            back.words_mut().fill(0x001f);
            diagnostics::trace(format_args!("STARTUP framebuffers OK\r\n"));
            let scanout = Scanout::new(
                p.display,
                [front, back],
                timing,
                panel.rgb,
                board::display::CLOCK_PHASE,
            )
            .expect("scanout");
            diagnostics::trace(format_args!("STARTUP scanout OK\r\n"));
            (
                weird_hal_ffi::Display::new(scanout),
                panel.backlight,
                unused,
            )
        };
        #[cfg(feature = "touch")]
        let touch = {
            let (bus, control_pins) = touch.into_parts();
            weird_hal_ffi::Touch::new(
                bus.into(),
                board::touch::ADDRESS,
                board::touch::WIDTH,
                board::touch::HEIGHT,
                control_pins,
            )
            .expect("touch identity and dimensions")
        };
        #[cfg(all(feature = "touch", feature = "psram-runtime"))]
        diagnostics::trace(format_args!("STARTUP touch ready\r\n"));
        #[cfg(feature = "display")]
        {
            use weird_hal::embedded_hal::digital::OutputPin;
            backlight.set_high().unwrap();
        }
        #[allow(unused_mut)]
        #[allow(unused_assignments)]
        let mut nor_pins_owned = false;
        #[cfg(feature = "storage")]
        let storage = if let Some((offset, size)) = board::FILESYSTEM_PARTITION {
            use weird_hal::chip::qspi::{Nor, Qspi};
            match Qspi::from_runtime(p.qspi, &mut p.pins) {
                Ok(bus) => {
                    // Even a failed identity check must keep NOR pins unavailable
                    // to general GPIO. The controller has already taken them.
                    nor_pins_owned = true;
                    Nor::new(bus)
                        .ok()
                        .and_then(|nor| weird_hal_ffi::Storage::new(nor, offset, size).ok())
                }
                Err(_) => None,
            }
        } else {
            None
        };
        #[allow(unused_mut)]
        let mut platform = Platform::new(p.pins, console.into());
        platform
            .add_watchdog(p.watchdog)
            .unwrap_or_else(|_| panic!("watchdog registration"));
        #[cfg(feature = "spi")]
        platform.add_spi(p.spi1).expect("SPI1 registration");
        #[cfg(feature = "analog")]
        platform
            .add_analog(p.adc, p.pwm)
            .expect("analog registration");
        if board::NOR_ATTACHED && !nor_pins_owned {
            platform
                .reserve_nor_pins()
                .unwrap_or_else(|_| panic!("NOR pins already owned"));
        }
        #[cfg(feature = "storage")]
        if let Some(storage) = storage {
            platform
                .add_storage(storage)
                .unwrap_or_else(|_| panic!("duplicate storage"));
        }
        macro_rules! register_uart {
            ($field:ident) => {
                if let Some(instance) = uarts.$field {
                    platform
                        .add_uart(instance.into())
                        .unwrap_or_else(|_| panic!("duplicate UART"));
                }
            };
        }
        register_uart!(uart0);
        register_uart!(uart1);
        register_uart!(uart2);
        register_uart!(uart3);
        #[cfg(feature = "i2c")]
        if let Some(instance) = p.i2c0 {
            platform
                .add_i2c(instance.into())
                .unwrap_or_else(|_| panic!("duplicate I2C"));
        }
        #[cfg(feature = "i2c")]
        if let Some(instance) = p.i2c1 {
            platform
                .add_i2c(instance.into())
                .unwrap_or_else(|_| panic!("duplicate I2C"));
        }
        #[cfg(feature = "display")]
        platform
            .add_display(display)
            .unwrap_or_else(|_| panic!("display registry full"));
        #[cfg(feature = "touch")]
        platform
            .add_touch(touch)
            .unwrap_or_else(|_| panic!("touch registry full"));
        if install(platform).is_err() {
            panic!("FFI already installed");
        }
        // The shared trap and peripheral registry are ready. Foreign runtimes
        // start with maskable IRQs enabled, as Arduino/MicroPython expect.
        #[cfg(feature = "irq")]
        weird_hal::chip::runtime::enable_interrupts();
        #[cfg(feature = "psram-runtime")]
        diagnostics::trace(format_args!("STARTUP FFI ready\r\n"));
        #[cfg(feature = "ui-benchmark")]
        ui_benchmark::run();
        // SAFETY: only the HAL entry reaches here, once, with initialized memory,
        // stack and peripherals. The linked foreign entry never returns/unwinds.
        unsafe {
            constructors(
                &raw const __preinit_array_start,
                &raw const __preinit_array_end,
            );
            constructors(&raw const __init_array_start, &raw const __init_array_end);
            weird_foreign_main()
        }
    }

    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        #[cfg(feature = "psram-runtime")]
        diagnostics::message(format_args!("PSRAM PANIC {info}\r\n"));
        let _ = info;
        loop {
            core::hint::spin_loop();
        }
    }
}

/// Arena for the Arduino C allocator in `arduino_heap`.
#[cfg(feature = "arduino-heap")]
const ARDUINO_HEAP_SIZE: usize = 64 * 1024;
