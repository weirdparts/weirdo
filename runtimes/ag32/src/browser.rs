//! The browser IDE links sketches and Python with this runtime, built in advance.
//! The project's clock, pins and circuit come from symbols that the IDE
//! generates from weird.toml; see `crates/weirdo-core/src/browser/circuit.rs`.
use weird_hal::chip::{fabric, usb::UsbSerial};
use weird_hal_ffi::Platform;

#[repr(C)]
struct Setup {
    clock_hz: u32,
    /// Hand the debug port's pins IO26 to IO28 to the circuit.
    release_jtag: u32,
    /// Registers of the `lights` core.
    lights: usize,
    /// The circuit has a recorder.
    capture: u32,
    /// Bytes of the packed circuit.
    circuit: usize,
    pads: [u8; 8],
}

unsafe extern "C" {
    static weird_board: Setup;
    /// Starts the peripherals that the circuit connects.
    fn weird_board_start(clock_hz: u32);
    #[cfg(feature = "micropython")]
    static weird_circuit: u8;
}

/// What the generated `board::init()` does in other builds. Call once.
pub fn platform() -> Platform {
    // SAFETY: the linked symbols describe the circuit that the loader checked,
    // or the one packed into this program. Nothing else uses these handles.
    unsafe {
        let setup = &*(&raw const weird_board);
        let jtag = setup.release_jtag != 0;
        #[cfg(feature = "micropython")]
        let clock_hz = {
            let packed = core::slice::from_raw_parts(&raw const weird_circuit, setup.circuit);
            let words = weird_flash_protocol::fabric::unpack(packed);
            fabric::start_from_words(words, jtag, setup.clock_hz)
        };
        #[cfg(not(feature = "micropython"))]
        let clock_hz = fabric::start(CIRCUIT, jtag, setup.clock_hz);
        weird_board_start(clock_hz);
        let mut usb = UsbSerial::new().with_loader_reset();
        if setup.capture != 0 {
            usb = usb.with_capture();
        }
        Platform::new(
            usb,
            fabric::Gpio::at(setup.lights),
            setup.pads,
            setup.clock_hz,
        )
    }
}

/// Where the loader keeps the circuit of a saved program.
#[cfg(not(feature = "micropython"))]
const CIRCUIT: *const u32 = 0x8002_7000 as *const u32;

macro_rules! starts {
    ($($name:ident($($argument:ident),*) => $new:expr;)*) => {$(
        /// # Safety
        /// The loaded circuit connects this peripheral, and this runs once.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name($($argument: u32),*) {
            // SAFETY: as for the caller.
            let _ = unsafe { $new };
        }
    )*};
}

use weird_hal::chip::{can, i2c, mac, port, spi, timer, uart};
starts! {
    weird_start_uart0(hz, baud, cts, rts) => uart::Uart0::new(hz, baud).with_flow_control(cts != 0, rts != 0);
    weird_start_uart1(hz, baud, cts, rts) => uart::Uart1::new(hz, baud).with_flow_control(cts != 0, rts != 0);
    weird_start_uart2(hz, baud, cts, rts) => uart::Uart2::new(hz, baud).with_flow_control(cts != 0, rts != 0);
    weird_start_uart3(hz, baud, cts, rts) => uart::Uart3::new(hz, baud).with_flow_control(cts != 0, rts != 0);
    weird_start_uart4(hz, baud, cts, rts) => uart::Uart4::new(hz, baud).with_flow_control(cts != 0, rts != 0);
    weird_start_spi0() => spi::Spi0::new();
    weird_start_spi1() => spi::Spi1::new();
    weird_start_qspi0() => spi::Spi0::new_quad();
    weird_start_i2c0(hz) => i2c::I2c0::new(hz);
    weird_start_i2c1(hz) => i2c::I2c1::new(hz);
    weird_start_gptimer0(hz, lanes) => timer::Timer0::new(hz, lanes);
    weird_start_gptimer1(hz, lanes) => timer::Timer1::new(hz, lanes);
    weird_start_gptimer2(hz, lanes) => timer::Timer2::new(hz, lanes);
    weird_start_gptimer3(hz, lanes) => timer::Timer3::new(hz, lanes);
    weird_start_gptimer4(hz, lanes) => timer::Timer4::new(hz, lanes);
    weird_start_gpio1(lanes) => port::Port1::new(lanes);
    weird_start_gpio2(lanes) => port::Port2::new(lanes);
    weird_start_gpio3(lanes) => port::Port3::new(lanes);
    weird_start_can0(hz, bitrate) => can::Can::new(hz, bitrate);
    weird_start_mac0(hz) => mac::Mac::new(hz);
}
