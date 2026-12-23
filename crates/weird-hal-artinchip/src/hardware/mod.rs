//! Hardware implementation for D121, running in machine mode on its only hart.

pub mod analog;
pub mod boot;
pub mod clocks;
pub mod display;
pub mod gpio;
#[cfg(feature = "gpio-irq")]
mod gpio_irq;
pub mod i2c;
mod mmio;
pub mod psram;
pub mod qspi;
#[cfg(feature = "rt")]
pub mod runtime;
pub mod spi;
#[cfg(feature = "embassy-time-driver")]
mod time_driver;
pub mod timer;
pub mod uart;
pub mod watchdog;

use core::cell::Cell;

/// Exclusive peripheral ownership. No public constructor or cloning is provided.
pub struct Peripherals {
    /// Watchdog register ownership; remains stopped until explicitly started.
    pub watchdog: watchdog::Instance,
    /// Exclusive CPU clock configuration.
    pub clocks: clocks::Instance,
    /// QSPI0 command controller, separate from PSRAM XSPI.
    pub qspi: qspi::Instance,
    /// General-purpose SPI1 bus controller.
    pub spi1: spi::Instance,
    /// ADCIM and six-channel general-purpose ADC.
    pub adc: analog::AdcInstance,
    /// PWM module and its independent counter owners.
    pub pwm: analog::PwmInstance,
    /// I²C0 master controller.
    pub i2c0: i2c::Instance<0>,
    /// I²C1 master controller.
    pub i2c1: i2c::Instance<1>,
    /// Display engine, RGB interface, and display PLL ownership.
    pub display: display::Instance,
    /// In-package PSRAM controller ownership; memory is not yet initialized.
    pub psram: psram::Instance,
    /// Pin ownership allocator.
    pub pins: gpio::Pins,
    /// UART0, available on PA0/PA1.
    pub uart0: uart::Instance<0>,
    /// UART1, available on PA2/PA3.
    pub uart1: uart::Instance<1>,
    /// UART2, available on PA4/PA5.
    pub uart2: uart::Instance<2>,
    /// UART3, available on PB10/PB11.
    pub uart3: uart::Instance<3>,
}

impl Peripherals {
    /// Acquire all peripherals once. Clock/pin initialization is done by drivers.
    /// Requires a critical-section implementation; `rt` supplies one for D121.
    pub fn take() -> Option<Self> {
        // D121's uncached PSRAM mapping faults on AtomicBool's memory RMW.
        // The single-hart critical section also works when this state is in PSRAM.
        static TAKEN: critical_section::Mutex<Cell<bool>> =
            critical_section::Mutex::new(Cell::new(false));
        if critical_section::with(|cs| TAKEN.borrow(cs).replace(true)) {
            return None;
        }
        Some(Self {
            watchdog: watchdog::Instance::new(),
            clocks: clocks::Instance::new(),
            qspi: qspi::Instance::new(),
            spi1: spi::Instance::new(),
            adc: analog::AdcInstance::new(),
            pwm: analog::PwmInstance::new(),
            i2c0: i2c::Instance::new(),
            i2c1: i2c::Instance::new(),
            display: display::Instance::new(),
            psram: psram::Instance::new(),
            pins: gpio::Pins::new(),
            uart0: uart::Instance::new(),
            uart1: uart::Instance::new(),
            uart2: uart::Instance::new(),
            uart3: uart::Instance::new(),
        })
    }
}

/// Initialize the HAL and, if selected, the global Embassy timer.
///
/// Call after the supplied runtime has configured the E907 interrupt controller.
/// The oscillator must be 24 MHz, as on the vendor D12x reference hardware.
/// Returns `None` on a second call. CPU/PSRAM PLLs are preserved.
/// With `embassy-time-driver`, enables interrupts after the time driver is ready.
pub fn init() -> Option<Peripherals> {
    let peripherals = Peripherals::take()?;
    mmio::enable_clock(0x083c, true);
    #[cfg(feature = "embassy-time-driver")]
    {
        time_driver::init();
        runtime::enable_interrupts();
    }
    Some(peripherals)
}
