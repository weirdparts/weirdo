#![no_std]
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

pub mod framebuffer;

/// Runtime entry attribute; also accepted by Embassy’s `main(entry = ...)`.
#[cfg(all(feature = "rt", not(feature = "x035")))]
pub use weird_hal_macros::entry;

/// Portable SPI NOR storage with embedded-hal and embedded-storage adapters.
#[cfg(feature = "nor")]
pub use weird_nor as nor;

/// Drawing traits and color types used by the optional framebuffer adapter.
#[cfg(feature = "embedded-graphics")]
pub use embedded_graphics_core;

#[cfg(all(feature = "d121bav", feature = "d121bbv"))]
compile_error!("select at most one chip: `d121bav` or `d121bbv`");

#[cfg(all(
    feature = "rt",
    not(any(
        feature = "d121bav",
        feature = "d121bbv",
        feature = "x035",
        feature = "ag32vf303kcu6"
    ))
))]
compile_error!(
    "the runtime requires a chip selection: d121bav, d121bbv, ch32x035g8u6, ch32x035c8t6 or ag32vf303kcu6"
);

/// Standard blocking peripheral traits. Prefer these bounds in portable drivers.
pub use embedded_hal;

/// Standard blocking byte-stream traits, used by UART.
pub use embedded_io;

/// Standard async byte-stream traits.
#[cfg(feature = "async")]
pub use embedded_io_async;

/// Standard async peripheral traits, independent of the executor.
#[cfg(feature = "async")]
pub use embedded_hal_async;

/// Embassy time APIs. The final application must provide a working time driver.
///
/// Enable `embassy-time-driver` for the D121 core timer, CH32 SysTick or
/// AG32 machine timer and TIMER1. On CH32, `time-driver-tim2` selects TIM2.
/// The host example uses Embassy's `std` driver in a separate workspace.
#[cfg(feature = "embassy")]
pub use embassy_time as time;

/// Selected chip backend. Hardware APIs are available on bare-metal RISC-V.
#[cfg(any(feature = "d121bav", feature = "d121bbv"))]
pub use weird_hal_artinchip as chip;

/// AG32 processor peripherals and FPGA circuit handles.
#[cfg(feature = "ag32vf303kcu6")]
pub use weird_hal_agm as chip;

#[cfg(all(
    feature = "ag32vf303kcu6",
    any(feature = "d121bav", feature = "d121bbv", feature = "x035")
))]
compile_error!("select exactly one chip family");

#[cfg(all(feature = "ag32vf303kcu6", any(feature = "usb", feature = "nor")))]
compile_error!("AG32 does not support the CH32 usb or nor features");

#[cfg(all(feature = "x035", any(feature = "d121bav", feature = "d121bbv")))]
compile_error!("select exactly one chip family");

#[cfg(all(feature = "time-driver-tim2", not(feature = "x035")))]
compile_error!("`time-driver-tim2` selects the CH32X035 TIM2 time driver; select a CH32X035 part");

#[cfg(all(feature = "ch32x035g8u6", feature = "ch32x035c8t6"))]
compile_error!("select at most one CH32X035 part: `ch32x035g8u6` or `ch32x035c8t6`");

#[cfg(all(
    feature = "x035",
    not(any(feature = "ch32x035g8u6", feature = "ch32x035c8t6"))
))]
compile_error!("`x035` is internal; select `ch32x035g8u6` or `ch32x035c8t6`");

/// CH32 peripheral ownership and drivers from upstream ch32-hal.
#[cfg(feature = "x035")]
pub use ch32_hal as chip;

/// Upstream QingKe runtime entry, also usable by Embassy.
#[cfg(all(feature = "rt", feature = "x035"))]
pub use ch32_hal::entry;

// `i2c-probe` only changes the D121 backend; CH32 probes through its I2C driver.
#[cfg(all(feature = "x035", feature = "rt-psram"))]
compile_error!("rt-psram is a D121-specific feature");

/// Internal flash data partition with `embedded-storage` NOR traits.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::flash;

/// Independent watchdog, system reset and reset-cause flags.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::watchdog;

/// Sleep, stop and standby with EXTI, AWU and PVD wake sources.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::power;

/// ADC1 conversions on a channel chosen at run time.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::adc;

/// I2C1 master on a route chosen at run time, with `embedded-hal` traits;
/// `i2c-irq` adds target mode and, with `embassy`, the async master.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::i2c;

/// SPI1 master with `embedded-hal` traits, optional DMA and, with `async`,
/// `embedded-hal-async`.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::spi;

/// TIM1/TIM2/TIM3 PWM outputs on pads chosen at run time.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::pwm;

/// Complementary PWM with dead time, break input and centre alignment on TIM1/TIM2.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::complementary as complementary_pwm;

/// Op-amps OPA1/OPA2 and comparators CMP1–CMP3 on pads chosen at run time.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::opa;

/// Touch-key debouncing; measurements come from `adc::Adc::touch`.
#[cfg(all(feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::touchkey;

/// Interrupt-buffered USART1–USART4 selected at run time.
#[cfg(all(feature = "buffered-uart", feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::uart;

/// The PIOC co-processor: driver, `pioc!` assembly and ready-made programs.
#[cfg(all(feature = "pioc", feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::pioc;

#[cfg(all(feature = "pioc", not(feature = "x035")))]
compile_error!("the PIOC driver requires a CH32X035 part");

/// Callback EXTI lines; `gpio-irq` on CH32.
#[cfg(all(feature = "gpio-irq", feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::exti as gpio_irq;

/// Crash records and crash-loop ROM entry; requires the USB console.
#[cfg(all(feature = "usb", feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::crash;

/// Interrupt-driven USB CDC and ROM entry on CH32X035.
#[cfg(all(feature = "usb", feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::usb;

/// USB-PD sink transport for the `usbpd` policy engine on CH32X035.
#[cfg(all(feature = "usbpd", feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::usbpd;

/// Compact interrupt-driven USB-PD sink on CH32X035.
#[cfg(all(feature = "pd-sink", feature = "x035", target_arch = "riscv32"))]
pub use weird_hal_wch::pd;

#[cfg(all(feature = "pd-sink", not(feature = "x035")))]
compile_error!("USB-PD support requires a CH32X035 part");

#[cfg(all(feature = "usbpd", not(feature = "x035")))]
compile_error!("USB-PD support requires a CH32X035 part");

#[cfg(all(feature = "usb", not(feature = "x035")))]
compile_error!("USB device support currently requires a CH32X035 part");
