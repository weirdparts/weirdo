//! Experimental Arduino runtime for CH32X035. USB starts before any sketch
//! code, so 1200-baud ROM entry stays available; crash records come from
//! weird-hal's `panic-handler` and trap handler.
#![no_std]
#![no_main]

// Shared with the D121 runtime: a fixed BSS arena for the C allocator.
#[path = "../../d121/src/arduino_heap.rs"]
mod arduino_heap;
const ARDUINO_HEAP_SIZE: usize = 4 * 1024;

use weird_hal::uart::Controller;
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

// The linker-collected arrays hold compiler-emitted constructors; QingKe
// startup has already initialized .data and .bss.
unsafe fn constructors(mut at: *const u32, end: *const u32) {
    while at < end {
        // SAFETY: the caller supplies the linker's aligned array of valid
        // extern-C no-argument functions, called exactly once.
        unsafe {
            let function: unsafe extern "C" fn() = core::mem::transmute(at.read());
            function();
            at = at.add(1);
        }
    }
}

#[weird_hal::entry]
fn main() -> ! {
    let p = board::init();
    let console = board::usb_console(p.USBFS, p.PC16, p.PC17);
    let mut platform = Platform::new(console.into());
    #[cfg(feature = "ch32x035g8u6")]
    let pins = [
        p.PA0.into(),
        p.PA1.into(),
        p.PA2.into(),
        p.PA3.into(),
        p.PA4.into(),
        p.PA5.into(),
        p.PA6.into(),
        p.PA7.into(),
        p.PB0.into(),
        p.PB1.into(),
        p.PB3.into(),
        p.PB4.into(),
        p.PB6.into(),
        p.PB7.into(),
        p.PB8.into(),
        p.PB9.into(),
        p.PB10.into(),
        p.PB11.into(),
        p.PB12.into(),
        p.PC0.into(),
        p.PC3.into(),
    ];
    #[cfg(feature = "ch32x035c8t6")]
    let pins = [
        p.PA0.into(),
        p.PA1.into(),
        p.PA2.into(),
        p.PA3.into(),
        p.PA4.into(),
        p.PA5.into(),
        p.PA6.into(),
        p.PA7.into(),
        p.PA8.into(),
        p.PA9.into(),
        p.PA10.into(),
        p.PA11.into(),
        p.PA12.into(),
        p.PA13.into(),
        p.PA14.into(),
        p.PA15.into(),
        p.PA16.into(),
        p.PA17.into(),
        p.PA18.into(),
        p.PA19.into(),
        p.PA20.into(),
        p.PA22.into(),
        p.PA23.into(),
        p.PB0.into(),
        p.PB1.into(),
        p.PB2.into(),
        p.PB3.into(),
        p.PB4.into(),
        p.PB5.into(),
        p.PB6.into(),
        p.PB7.into(),
        p.PB8.into(),
        p.PB9.into(),
        p.PB10.into(),
        p.PB11.into(),
        p.PB12.into(),
        p.PB13.into(),
        p.PC6.into(),
        #[cfg(not(weird_pioc_pc7))]
        p.PC7.into(),
    ];
    for pin in pins {
        if platform.add_pin(pin).is_err() {
            panic!("GPIO table mismatch");
        }
    }
    // PA21 is the RST input unless the board's option bytes make it a GPIO;
    // weirdo flash checks the device's option bytes against the board.
    #[cfg(all(feature = "ch32x035c8t6", weird_reset_pin_gpio))]
    if platform.add_pin(p.PA21.into()).is_err() {
        panic!("GPIO table mismatch");
    }
    // The USB-C CC pins stay with the PD PHY when the board configures USB-PD.
    #[cfg(not(weird_usb_pd))]
    for pin in [p.PC14.into(), p.PC15.into()] {
        if platform.add_pin(pin).is_err() {
            panic!("GPIO table mismatch");
        }
    }
    // The sink starts only when the sketch opens it (weird::UsbPd).
    #[cfg(all(weird_usb_pd, feature = "pd-sink"))]
    platform.add_usb_pd(p.USBPD, p.PC14, p.PC15, board::USB_PD_MAX_MV);
    #[cfg(feature = "usb-hid")]
    if let Some(hid) = weird_hal::usb::Hid::take() {
        platform.add_usb_hid(hid);
    }
    #[cfg(feature = "usb-midi")]
    if let Some(midi) = weird_hal::usb::Midi::take() {
        platform.add_usb_midi(midi);
    }
    platform.add_uart(Controller::from(p.USART1));
    platform.add_uart(Controller::from(p.USART2));
    platform.add_uart(Controller::from(p.USART3));
    platform.add_uart(Controller::from(p.USART4));
    #[cfg(feature = "analog")]
    platform.add_analog(p.ADC1, p.TIM1, p.TIM3);
    // Time runs on SysTick, so TIM2 adds PWM routes.
    #[cfg(feature = "analog")]
    platform.add_tim2(p.TIM2);
    #[cfg(feature = "analog-front")]
    platform.add_opa(p.OPA);
    #[cfg(feature = "i2c")]
    platform.add_i2c(p.I2C1);
    #[cfg(feature = "spi")]
    {
        platform.add_spi(p.SPI1);
        platform.add_spi_dma(p.DMA1_CH2, p.DMA1_CH3);
    }
    #[cfg(all(weird_storage, feature = "storage"))]
    platform.add_storage(board::storage(p.FLASH).into());
    // `[pioc]` reserved the PIOC SRAM and withholds its pins from GPIO; the
    // binding links only when the sketch calls weird_pioc_*.
    #[cfg(all(weird_pioc, feature = "pioc"))]
    {
        let (io0, io1) = board::pioc_pins!(p);
        platform.add_pioc(io0, io1);
    }
    if install(platform).is_err() {
        panic!("FFI already installed");
    }
    // SAFETY: linker-provided constructor arrays, run once before the sketch.
    unsafe {
        constructors(
            &raw const __preinit_array_start,
            &raw const __preinit_array_end,
        );
        constructors(&raw const __init_array_start, &raw const __init_array_end);
        weird_foreign_main()
    }
}
