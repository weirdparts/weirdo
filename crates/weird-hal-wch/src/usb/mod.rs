//! Interrupt-driven USB CDC on PC16/PC17, including 1200-baud ROM entry.
//!
//! Start once after initializing the 48 MHz HSI clock, before application work.
//! Transfers and ROM entry continue while the main loop is stalled, provided
//! interrupts remain enabled. This is not independent recovery from corrupt
//! firmware or disabled interrupts; keep the SWD pins accessible.
mod bus;
// Console-only builds use only its `Classes` types on the target.
#[cfg_attr(not(any(feature = "usb-hid", feature = "usb-midi")), allow(dead_code))]
mod device;
pub mod hid;
#[cfg(feature = "usb-hid")]
mod hid_handle;
#[cfg(feature = "usb-midi")]
mod midi;
use bus::{Bus, Dma};
use ch32_hal::{
    Peri,
    interrupt::typelevel::{Interrupt, USBFS},
    pac, peripherals,
};
use core::{
    cell::{Cell, RefCell},
    future::poll_fn,
    task::Poll,
};
use critical_section::Mutex;
pub use device::{Classes, HidReports};
use embassy_sync::waitqueue::AtomicWaker;
#[cfg(feature = "usb-hid")]
pub use hid_handle::Hid;
#[cfg(feature = "usb-midi")]
pub use midi::Midi;
use static_cell::StaticCell;
/// Error type of the nonblocking console methods.
pub use usb_device::UsbError;
use usb_device::bus::UsbBusAllocator;

/// HID support is compiled in (`usb-hid`). Generated board code checks this.
pub const HID: bool = cfg!(feature = "usb-hid");
/// MIDI support is compiled in (`usb-midi`). Generated board code checks this.
pub const MIDI: bool = cfg!(feature = "usb-midi");
// Composite builds add EP5-EP7; the console-only bus keeps EP1-EP3.
#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
const ENDPOINT_SLOTS: usize = 7;
#[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
const ENDPOINT_SLOTS: usize = 4;
type DeviceBus = Bus<ENDPOINT_SLOTS>;

/// MCU supply, used to select the USB PHY and D+ pull-up.
#[derive(Clone, Copy)]
pub enum Supply {
    /// 3.3 V MCU supply.
    V3_3,
    /// 5 V MCU supply.
    V5,
}
/// USB identity and electrical configuration from the board definition.
pub struct Config {
    /// Allocated vendor ID, or a development-only test ID.
    pub vid: u16,
    /// Product ID belonging to that vendor.
    pub pid: u16,
    /// Board's USB product string, at most 31 ASCII characters.
    pub product: &'static str,
    /// Manufacturer string, at most 31 ASCII characters; "weird.parts" by default.
    pub manufacturer: &'static str,
    /// MCU supply voltage, not the voltage on the USB connector.
    pub supply: Supply,
    /// Functions beside the console. [`Classes::NONE`] keeps the CDC-only device.
    pub classes: Classes,
}

// The console-only state keeps the qualified console's flat layout, so its
// image is unchanged; composite builds hold the whole function set.
#[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
struct State {
    device: usb_device::device::UsbDevice<'static, DeviceBus>,
    serial: usbd_serial::SerialPort<'static, DeviceBus>,
    recovery_pending: bool,
}
#[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
impl State {
    fn serial(&mut self) -> &mut usbd_serial::SerialPort<'static, DeviceBus> {
        &mut self.serial
    }
    fn serial_ref(&self) -> &usbd_serial::SerialPort<'static, DeviceBus> {
        &self.serial
    }
    fn poll(&mut self) {
        self.device.poll(&mut [&mut self.serial]);
    }
}
#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
struct State {
    dev: device::Device<'static, DeviceBus>,
    recovery_pending: bool,
    #[cfg(feature = "usb-hid")]
    hid_taken: bool,
    #[cfg(feature = "usb-midi")]
    midi: midi::Rx,
}
#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
impl State {
    fn new(dev: device::Device<'static, DeviceBus>) -> Self {
        Self {
            dev,
            recovery_pending: false,
            #[cfg(feature = "usb-hid")]
            hid_taken: false,
            #[cfg(feature = "usb-midi")]
            midi: midi::Rx::new(),
        }
    }
    fn serial(&mut self) -> &mut usbd_serial::SerialPort<'static, DeviceBus> {
        &mut self.dev.serial
    }
    fn serial_ref(&self) -> &usbd_serial::SerialPort<'static, DeviceBus> {
        &self.dev.serial
    }
    fn poll(&mut self) {
        self.dev.poll();
    }
}
static STARTED: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));
// A reference keeps the uninitialized slot zero-filled in .bss; an inline
// Option<State> needs a ~1 KiB flash initializer for .data.
static STATE: Mutex<RefCell<Option<&'static mut State>>> = Mutex::new(RefCell::new(None));
static STATE_CELL: StaticCell<State> = StaticCell::new();
static ALLOCATOR: StaticCell<UsbBusAllocator<DeviceBus>> = StaticCell::new();
static DMA: StaticCell<[Dma; ENDPOINT_SLOTS]> = StaticCell::new();
#[cfg(feature = "usb-hid")]
static HID_DESCRIPTOR: StaticCell<[u8; hid::DESCRIPTOR_CAPACITY]> = StaticCell::new();
static SERIAL: StaticCell<[u8; 24]> = StaticCell::new();
static RX_WAKER: AtomicWaker = AtomicWaker::new();
static TX_WAKER: AtomicWaker = AtomicWaker::new();
#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
static CLASS_WAKER: AtomicWaker = AtomicWaker::new();
#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    critical_section::with(|cs| STATE.borrow(cs).borrow_mut().as_mut().map(|s| f(s)))
}

/// Owned application handle. USB service stays active when this handle is dropped.
///
/// The IRQ owns the controller and DMA buffers for the rest of this boot. The
/// handle supports nonblocking operations and standard async stream traits.
pub struct Console {
    _private: (),
}
impl Console {
    /// Start CDC and recovery, plus any configured HID or MIDI function.
    /// Consumes the USB controller and its fixed pins. Take the function
    /// handles afterwards with `Hid::take` and `Midi::take`.
    ///
    /// Panics on repeated initialization or invalid descriptor configuration.
    /// Without the `usb-hid`/`usb-midi` features, `classes` is ignored and the
    /// device is the console alone (generated board code refuses that case at
    /// compile time).
    pub fn start(
        _usb: Peri<'static, peripherals::USBFS>,
        dm: Peri<'static, peripherals::PC16>,
        dp: Peri<'static, peripherals::PC17>,
        config: Config,
    ) -> Self {
        assert_eq!(
            ch32_hal::rcc::clocks().hclk.0,
            48_000_000,
            "USB console requires the 48 MHz clock profile"
        );
        assert!(config.product.is_ascii() && config.product.len() <= 31);
        #[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
        assert!(config.manufacturer.is_ascii() && config.manufacturer.len() <= 31);
        USBFS::disable();
        // The pin owners are consumed permanently, including their USB mux.
        let _dm = ch32_hal::gpio::Input::new(dm, ch32_hal::gpio::Pull::None);
        let _dp = ch32_hal::gpio::Input::new(dp, ch32_hal::gpio::Pull::Up);
        critical_section::with(|_| {
            pac::RCC.ahbpcenr().modify(|w| w.set_usbfsen(true));
            pac::RCC.ahbrstr().modify(|w| w.set_usbfsrst(true));
            pac::RCC.ahbrstr().modify(|w| w.set_usbfsrst(false));
            pac::AFIO.ctlr().modify(|w| {
                w.set_usb_ioen(true);
                w.set_udm_pue(0);
                w.set_usb_phy_v33(matches!(config.supply, Supply::V3_3));
                // WCH X035 AFIO: 10 = 10 kOhm, 11 = 1.5 kOhm.
                w.set_udp_pue(if matches!(config.supply, Supply::V3_3) {
                    3
                } else {
                    2
                });
            });
        });
        let mut serial = [0; 24];
        for (i, byte) in ch32_hal::signature::unique_id().iter().enumerate() {
            serial[i * 2] = b"0123456789ABCDEF"[(byte >> 4) as usize];
            serial[i * 2 + 1] = b"0123456789ABCDEF"[(byte & 15) as usize];
        }
        let serial = core::str::from_utf8(SERIAL.init(serial)).unwrap();
        let allocator = ALLOCATOR.init(UsbBusAllocator::new(Bus::new(
            DMA.init([const { Dma::new() }; ENDPOINT_SLOTS]),
        )));
        // The console alone is the hardware-qualified CDC chain, unchanged.
        #[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
        let (device, port) = {
            let _ = config.classes;
            let port = usbd_serial::SerialPort::new(allocator);
            let device = usb_device::device::UsbDeviceBuilder::new(
                allocator,
                usb_device::device::UsbVidPid(config.vid, config.pid),
            )
            .device_class(usbd_serial::USB_CLASS_CDC)
            .strings(&[usb_device::device::StringDescriptors::default()
                .manufacturer(config.manufacturer)
                .product(config.product)
                .serial_number(serial)])
            .unwrap()
            .max_packet_size_0(64)
            .unwrap()
            .build();
            (device, port)
        };
        #[cfg(feature = "usb-hid")]
        let hid_descriptor: &'static [u8] = if config.classes.hid.is_empty() {
            &[]
        } else {
            let buffer = HID_DESCRIPTOR.init([0; hid::DESCRIPTOR_CAPACITY]);
            let len = hid::compose(config.classes.hid, buffer);
            &buffer[..len]
        };
        #[cfg(all(feature = "usb-midi", not(feature = "usb-hid")))]
        let hid_descriptor: &'static [u8] = &[];
        #[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
        let dev = device::build(
            allocator,
            &device::Identity {
                vid: config.vid,
                pid: config.pid,
                manufacturer: config.manufacturer,
                product: config.product,
                serial,
            },
            config.classes,
            hid_descriptor,
        );
        critical_section::with(|cs| {
            #[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
            let state = State {
                device,
                serial: port,
                recovery_pending: false,
            };
            #[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
            let state = State::new(dev);
            *STATE.borrow(cs).borrow_mut() = Some(STATE_CELL.init(state));
            STARTED.borrow(cs).set(true);
            USBFS::unpend();
            // The IRQ state and permanent DMA storage are installed before enable.
            unsafe {
                USBFS::enable();
            }
        });
        if let Some(ready) = crate::linked!("__usb_ready", extern "C" fn()) {
            ready();
        }
        Self { _private: () }
    }
    /// Whether a host terminal has asserted DTR.
    pub fn connected(&self) -> bool {
        critical_section::with(|cs| {
            STATE
                .borrow(cs)
                .borrow()
                .as_ref()
                .is_some_and(|s| s.serial_ref().dtr())
        })
    }
    /// Read available bytes; `WouldBlock` means no input is buffered.
    pub fn try_read(&mut self, bytes: &mut [u8]) -> Result<usize, UsbError> {
        critical_section::with(|cs| {
            let mut state = STATE.borrow(cs).borrow_mut();
            let s = state.as_mut().unwrap();
            s.serial().read(bytes)
        })
    }
    /// Queue output; returns `WouldBlock` while disconnected or full.
    pub fn try_write(&mut self, bytes: &[u8]) -> Result<usize, UsbError> {
        critical_section::with(|cs| {
            let mut state = STATE.borrow(cs).borrow_mut();
            let s = state.as_mut().unwrap();
            if !s.serial().dtr() {
                return Err(UsbError::WouldBlock);
            }
            s.serial().write(bytes)
        })
    }
    /// Poll queued output; `WouldBlock` while bytes still await the host.
    pub fn try_flush(&self) -> Result<(), UsbError> {
        critical_section::with(|cs| {
            let mut state = STATE.borrow(cs).borrow_mut();
            state.as_mut().unwrap().serial().flush()
        })
    }
}
/// USB stream error.
#[derive(Debug)]
pub struct Error(UsbError);
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "USB error: {:?}", self.0)
    }
}
impl core::error::Error for Error {}
impl embedded_io::Error for Error {
    fn kind(&self) -> embedded_io::ErrorKind {
        match self.0 {
            UsbError::BufferOverflow => embedded_io::ErrorKind::InvalidInput,
            _ => embedded_io::ErrorKind::Other,
        }
    }
}
impl embedded_io::ErrorType for Console {
    type Error = Error;
}
impl embedded_io_async::Read for Console {
    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        poll_fn(|cx| {
            RX_WAKER.register(cx.waker());
            match self.try_read(buf) {
                Err(UsbError::WouldBlock) => Poll::Pending,
                result => Poll::Ready(result.map_err(Error)),
            }
        })
        .await
    }
}
impl embedded_io_async::Write for Console {
    async fn write(&mut self, buf: &[u8]) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        poll_fn(|cx| {
            TX_WAKER.register(cx.waker());
            match self.try_write(buf) {
                Err(UsbError::WouldBlock) => Poll::Pending,
                result => Poll::Ready(result.map_err(Error)),
            }
        })
        .await
    }
    async fn flush(&mut self) -> Result<(), Error> {
        poll_fn(|cx| {
            TX_WAKER.register(cx.waker());
            let result = critical_section::with(|cs| {
                STATE
                    .borrow(cs)
                    .borrow_mut()
                    .as_mut()
                    .unwrap()
                    .serial()
                    .flush()
            });
            match result {
                Err(UsbError::WouldBlock) => Poll::Pending,
                result => Poll::Ready(result.map_err(Error)),
            }
        })
        .await
    }
}

/// Whether [`serve`] works now. Not while something uses the port.
pub(crate) fn ready() -> bool {
    critical_section::with(|cs| {
        STATE
            .borrow(cs)
            .try_borrow()
            .is_ok_and(|state| state.is_some())
    })
}

/// Serve the bus for a stopped program. Returns whether the port is open.
pub(crate) fn serve() -> bool {
    USBFS::unpend();
    handle();
    critical_section::with(|cs| {
        let state = STATE.borrow(cs).borrow();
        state.as_ref().is_some_and(|s| s.serial_ref().dtr())
    })
}

/// Whether a host has set the device up.
pub(crate) fn configured() -> bool {
    critical_section::with(|cs| {
        STATE.borrow(cs).borrow().as_ref().is_some_and(|s| {
            #[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
            return s.device.state() == usb_device::device::UsbDeviceState::Configured;
            #[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
            return s.dev.configured();
        })
    })
}

#[ch32_hal::interrupt]
fn USBFS() {
    handle()
}

/// One copy for the interrupt and [`serve`], or every program gets larger.
#[inline(never)]
fn handle() {
    let reboot = critical_section::with(|cs| {
        let mut state = STATE.borrow(cs).borrow_mut();
        let Some(s) = state.as_mut() else {
            return false;
        };
        let flags = bus::regs().int_fg().read();
        let status = bus::regs().int_st().read();
        let completed = flags.transfer()
            && status.mask_uis_endp() == 0
            && status.mask_token() == pac::usb::vals::UsbToken::IN;
        if flags.bus_rst() {
            s.recovery_pending = false;
        }
        // Wait for the host to ACK SET_LINE_CODING's status stage before reset.
        let reboot = s.recovery_pending && completed;
        s.poll();
        s.recovery_pending = s.serial().line_coding().data_rate() == 1200;
        reboot
    });
    RX_WAKER.wake();
    TX_WAKER.wake();
    #[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
    CLASS_WAKER.wake();
    if reboot {
        enter_rom();
    }
}

/// Whether a BOOT button is pulling D+ (PC17) up, sampled before USB starts.
///
/// The ROM checks this pull-up only after power-on, so a RESET press with BOOT
/// held would otherwise restart the application. The line is first driven low,
/// then released: only a real pull-up (the button's resistor) brings it high
/// within the wait. A host's 15 kOhm pull-down, or no host at all (a floating
/// line keeps its charge), both read low. Three samples must agree.
pub fn boot_button_held() -> bool {
    const DP: u8 = 2 * 32 + 17; // PC17
    pac::RCC.apb2pcenr().modify(|w| w.set_iopcen(true));
    let high = || pac::GPIO(2).indr().read().0 & 1 << 17 != 0;
    let mut held = true;
    for _ in 0..3 {
        crate::pad::pull_up(DP, false);
        crate::pad::configure(DP, crate::pad::OUTPUT_PUSH_PULL);
        qingke::riscv::asm::delay(500);
        crate::pad::configure(DP, crate::pad::INPUT_FLOATING);
        // At least 20 us at any reset-default clock up to 48 MHz.
        qingke::riscv::asm::delay(1_000);
        held &= high();
    }
    held
}

/// Enter ROM ISP if [`boot_button_held`]; otherwise return. Call before USB starts.
pub fn enter_rom_if_boot_held() {
    if boot_button_held() {
        enter_rom()
    }
}

/// Drop the D+ pull-up so the host sees the device leave, for stop and
/// standby. Returns the pull-up setting to restore, if USB was started.
pub(crate) fn detach() -> Option<u8> {
    if !critical_section::with(|cs| STARTED.borrow(cs).get()) {
        return None;
    }
    let pull_up = pac::AFIO.ctlr().read().udp_pue();
    pac::AFIO.ctlr().modify(|w| w.set_udp_pue(0));
    bus::regs().ctrl().modify(|w| w.set_dev_pu_en(false));
    Some(pull_up)
}

/// Reconnect after [`detach`]. The host resets and re-enumerates the device;
/// the CDC line state and 1200-baud request start again from that reset.
pub(crate) fn attach(pull_up: Option<u8>) {
    if let Some(pull_up) = pull_up {
        bus::regs().ctrl().modify(|w| w.set_dev_pu_en(true));
        pac::AFIO.ctlr().modify(|w| w.set_udp_pue(pull_up));
    }
}

// Retain a named entry so the host can reject USB profiles whose final ELF
// omitted the recovery implementation. This is not a hardware qualification.
#[unsafe(export_name = "__weird_ch32_usb_recovery")]
#[inline(never)]
pub(crate) fn enter_rom() -> ! {
    // The crash handler can also call this before USB was started; only then
    // is the unclocked controller left alone.
    if critical_section::with(|cs| STARTED.borrow(cs).get()) {
        USBFS::disable();
        bus::regs().ctrl().write(|w| {
            w.set_reset_sie(true);
            w.set_clr_all(true);
        });
    }
    pac::AFIO.ctlr().modify(|w| {
        w.set_udp_pue(0);
        w.set_udm_pue(0);
    });
    // Hold D+ released long enough for the host to see the previous device
    // leave, even when a crash loop restarted within milliseconds. QingKe V4
    // has no mcycle CSR: use a bounded instruction loop, no timer. HCLK 48 MHz.
    qingke::riscv::asm::delay(4_800_000);
    critical_section::with(|_| {
        for key in [0x4567_0123, 0xcdef_89ab] {
            pac::FLASH.keyr().write(|w| w.set_keyr(key));
        }
        for key in [0x4567_0123, 0xcdef_89ab] {
            pac::FLASH.boot_modekeyp().write(|w| w.set_modekeyr(key));
        }
        pac::FLASH.statr().write(|w| w.set_boot_mode(true));
        pac::FLASH.ctlr().modify(|w| w.set_lock(true));
        pac::RCC.rstsckr().modify(|w| w.set_rmvf(true));
        // Match WCH's X035 NVIC_SystemReset keyed CFGR request. SCTLR bit 31
        // is also documented to reset; the unsupported mcycle delay was the
        // earlier recovery path's defect, not the choice of reset register.
        // https://github.com/openwch/ch32x035/blob/main/EVT/EXAM/SRC/Core/core_riscv.h
        pac::PFIC.cfgr().write(|w| {
            w.set_keycode(pac::pfic::vals::Keycode::KEY3);
            w.set_resetsys(true);
        });
        loop {
            core::hint::spin_loop();
        }
    })
}
