//! Experimental CH32X035 backend: USB CDC console, bonded GPIO, USART1–4,
//! ADC1, TIM1/TIM2/TIM3 PWM, EXTI edge callbacks, internal-flash storage,
//! Embassy time and IWDG; op-amps, comparators and touch keys with
//! `analog-front`; the configured HID/MIDI functions and USB-PD sink.
//! With `pioc`, the PIOC co-processor. LQFP48 adds I2C1 (master or target)
//! and SPI1 with DMA.
//! Display and touch return
//! WEIRD_NOT_SUPPORTED. Hardware access goes through weird-hal; this module
//! holds no register code.
use crate::*;
#[cfg(any(
    feature = "analog",
    feature = "i2c",
    feature = "spi",
    feature = "pd-sink-abi"
))]
use weird_hal::chip::peripherals;
use weird_hal::chip::{
    Peri,
    gpio::{AnyPin, Flex, Level, Pin as _, Pull, Speed},
};
use weird_hal::time::{Duration, Instant};

#[cfg(any(feature = "display", feature = "touch", feature = "soft-spi"))]
compile_error!("the CH32X035 FFI backend has no display, touch or software SPI support");
#[cfg(all(feature = "ch32x035g8u6", any(feature = "i2c", feature = "spi")))]
compile_error!("CH32X035G8U6 QFN28 bonds I2C1 only to USB/SWD pads and SPI1 is not offered");

pub(crate) use weird_hal::watchdog::Watchdog;

/// EXTI lines 0–23 carry every offered pad; callbacks are kept per line.
#[cfg(feature = "irq")]
pub(crate) const IRQ_SLOTS: usize = weird_hal::gpio_irq::LINES;

pub(crate) fn reset() -> Result<(), u32> {
    weird_hal::watchdog::reset()
}
/// RCC_RSTSCKR as captured at boot: bit 26 pin, 27 power-on, 28 software,
/// 29 IWDG, 30 WWDG, 31 low-power.
pub(crate) fn reset_flags() -> u32 {
    weird_hal::watchdog::reset_flags().0
}

/// WFI; BUSY while interrupts are masked.
pub(crate) fn power_sleep() -> Result<(), u32> {
    if weird_hal::power::sleep() {
        Ok(())
    } else {
        Err(WEIRD_BUSY)
    }
}
/// The pad of an input pin, as a stop/standby wake source.
pub(crate) fn power_wake_pad(pin: &Pin) -> Result<u32, u32> {
    if pin.output {
        return Err(WEIRD_INVALID_ARGUMENT);
    }
    Ok(pad(&pin.pin).into())
}
/// Stop or standby through weird_hal::power. `pin` is (pad, trigger).
pub(crate) fn power_deep_sleep(
    standby: bool,
    timeout_ms: u32,
    pin: Option<(u32, u32)>,
) -> Result<u32, u32> {
    use weird_hal::power::{self, Edge, Error, Wake};
    let status = |error| match error {
        Error::Busy | Error::Watchdog => WEIRD_BUSY,
        Error::NoWake | Error::Duration | Error::NoLine => WEIRD_INVALID_ARGUMENT,
    };
    let mut wake = Wake::new();
    if timeout_ms > 0 {
        wake = wake.after_ms(timeout_ms).map_err(status)?;
    }
    let mut line = 0;
    if let Some((pad, trigger)) = pin {
        let edge = match trigger {
            0 => Edge::Falling,
            1 => Edge::Rising,
            _ => Edge::Both,
        };
        wake = wake.pin(pad as u8, edge).map_err(status)?;
        line = 1 << (pad % 32);
    }
    let reason = if standby {
        power::standby(&wake)
    } else {
        power::stop(&wake)
    }
    .map_err(status)?;
    let mut flags = 0;
    if reason.timer() {
        flags |= WEIRD_WAKE_TIMER;
    }
    if reason.0 & line != 0 {
        flags |= WEIRD_WAKE_PIN;
    }
    if reason.pins() & !line != 0 || reason.pvd() {
        flags |= WEIRD_WAKE_OTHER;
    }
    Ok(flags)
}
/// PVD comparison at one of its four thresholds.
pub(crate) fn power_vdd_below(mv: u32) -> Result<u32, u32> {
    let level = weird_hal::power::PvdLevel::from_mv(mv).ok_or(WEIRD_INVALID_ARGUMENT)?;
    Ok(weird_hal::power::vdd_below(level).into())
}

/// Pad IDs offered to foreign code: QFN28-bonded GPIO, port * 32 + pin.
/// PC16/PC17 (USB) and PC18/PC19 (SWD) are never offered. PB5, PC10 and PC11
/// share pads with PB1, PC17 and PC16 and are omitted.
#[cfg(feature = "ch32x035g8u6")]
pub(crate) const PINS: [u8; 23] = [
    0, 1, 2, 3, 4, 5, 6, 7, // PA0..PA7
    32, 33, 35, 36, 38, 39, 40, 41, 42, 43, 44, // PB0, PB1, PB3, PB4, PB6..PB12
    64, 67, 78, 79, // PC0, PC3, PC14, PC15
];
/// Pad IDs offered to foreign code: LQFP48-bonded GPIO, port * 32 + pin.
/// PC16/PC17 (USB) and PC18/PC19 (SWD) are never offered. Startup withholds
/// PC14/PC15 when the board reserves them for USB-PD, and adds PA21 only when
/// the board's option bytes make it a GPIO instead of the RST input.
#[cfg(feature = "ch32x035c8t6")]
pub(crate) const PINS: [u8; 42] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
    23, // PA0..PA23
    32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, // PB0..PB13
    70, 71, 78, 79, // PC6, PC7, PC14, PC15
];

fn pad(pin: &Peri<'static, AnyPin>) -> u8 {
    pin.port() * 32 + pin.pin()
}

/// The USB CDC console, or a general UART with its claimed pads. USB output
/// written while no terminal holds DTR is discarded, so firmware never stalls
/// waiting for a host.
pub enum Console {
    /// Board console over USB CDC.
    Usb(weird_hal::usb::Console),
    /// General USART opened through `weird_uart_open`.
    Uart {
        /// Running controller.
        uart: weird_hal::uart::Uart,
        /// Claimed TX and RX pads.
        pins: [Peri<'static, AnyPin>; 2],
    },
}
impl From<weird_hal::usb::Console> for Console {
    fn from(value: weird_hal::usb::Console) -> Self {
        Self::Usb(value)
    }
}
impl Console {
    pub(crate) fn read(&mut self) -> Result<Option<u8>, u32> {
        match self {
            Self::Usb(usb) => {
                let mut byte = [0];
                match usb.try_read(&mut byte) {
                    Ok(1) => Ok(Some(byte[0])),
                    Ok(_) | Err(weird_hal::usb::UsbError::WouldBlock) => Ok(None),
                    Err(_) => Err(WEIRD_IO),
                }
            }
            Self::Uart { uart, .. } => uart.read().map_err(|_| WEIRD_IO),
        }
    }
    pub(crate) fn write(&mut self, byte: u8) -> bool {
        match self {
            Self::Usb(usb) => !usb.connected() || matches!(usb.try_write(&[byte]), Ok(1)),
            Self::Uart { uart, .. } => uart.write(byte),
        }
    }
    /// Idle once queued bytes reach the host or the wire, or when no terminal is open.
    pub(crate) fn idle(&self) -> bool {
        match self {
            Self::Usb(usb) => !usb.connected() || usb.try_flush().is_ok(),
            Self::Uart { uart, .. } => uart.idle(),
        }
    }
}

/// A claimed pad. The `Peri` owner is kept; a transient `Flex` performs each
/// operation and changes no pin state when created or dropped.
pub(crate) struct Pin {
    pin: Peri<'static, AnyPin>,
    output: bool,
    #[cfg(feature = "irq")]
    listening: bool,
}
impl Pin {
    pub(crate) fn read(&mut self) -> bool {
        let flex = Flex::new(self.pin.reborrow());
        if self.output {
            flex.is_set_high()
        } else {
            flex.is_high()
        }
    }
    pub(crate) fn write(&mut self, high: bool) -> Result<(), u32> {
        if !self.output {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        Flex::new(self.pin.reborrow()).set_level(if high { Level::High } else { Level::Low });
        Ok(())
    }
    /// Edge triggers only: falling=0, rising=1, change=4. Level triggers are
    /// not supported by EXTI. Pins sharing a pin number share one EXTI line.
    #[cfg(feature = "irq")]
    pub(crate) fn irq(
        &mut self,
        trigger: u32,
        callback: Option<crate::irq_callbacks::Callback>,
    ) -> Result<(), u32> {
        use weird_hal::gpio_irq;
        if self.output {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let id = pad(&self.pin);
        let line = usize::from(self.pin.pin());
        let Some(callback) = callback else {
            if self.listening {
                gpio_irq::unlisten(id);
                crate::irq_callbacks::set(line, None);
                self.listening = false;
            }
            return Ok(());
        };
        let (rising, falling) = match trigger {
            0 => (false, true),
            1 => (true, false),
            4 => (true, true),
            _ => return Err(WEIRD_NOT_SUPPORTED),
        };
        critical_section::with(|_| {
            gpio_irq::set_handler(|line| crate::irq_callbacks::dispatch(line.into()));
            gpio_irq::listen(id, rising, falling).map_err(|_| WEIRD_BUSY)?;
            crate::irq_callbacks::set(line, Some(callback));
            self.listening = true;
            Ok(())
        })
    }
}

#[cfg(feature = "irq")]
pub(crate) fn interrupts_set(enabled: bool) -> u32 {
    u32::from(weird_hal::gpio_irq::set_interrupts(enabled))
}

/// An ADC input pad.
#[cfg(feature = "analog")]
pub(crate) struct AnalogPin {
    pin: Peri<'static, AnyPin>,
    channel: u8,
}
/// A PWM output pad.
#[cfg(feature = "analog")]
pub(crate) struct Pwm {
    pin: Peri<'static, AnyPin>,
    channel: weird_hal::pwm::Channel,
}
#[cfg(feature = "analog")]
impl Pwm {
    pub(crate) fn frequency(&self) -> u32 {
        self.channel.frequency()
    }
    /// Fails while another output shares this timer.
    pub(crate) fn set_frequency(&mut self, hz: u32) -> Result<u32, weird_hal::pwm::Error> {
        self.channel.set_frequency(hz)
    }
}
#[cfg(feature = "analog")]
pub(crate) fn pwm_duty(pwm: &mut Pwm, duty: u16) {
    pwm.channel.set_duty(duty);
}

/// The configured internal-flash data partition, in 256-byte erase blocks.
#[cfg(feature = "storage")]
pub struct Storage(weird_hal::flash::Storage);
#[cfg(feature = "storage")]
impl From<weird_hal::flash::Storage> for Storage {
    fn from(value: weird_hal::flash::Storage) -> Self {
        Self(value)
    }
}
#[cfg(feature = "storage")]
impl Storage {
    pub(crate) fn block_size(&self) -> u32 {
        weird_hal::flash::PAGE
    }
    pub(crate) fn blocks(&self) -> u32 {
        use weird_hal::flash::ReadNorFlash;
        self.0.capacity() as u32 / weird_hal::flash::PAGE
    }
    fn status(error: weird_hal::flash::Error) -> u32 {
        use weird_hal::flash::Error;
        match error {
            Error::OutOfBounds | Error::NotAligned => WEIRD_INVALID_ARGUMENT,
            _ => WEIRD_IO,
        }
    }
    pub(crate) fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), u32> {
        use weird_hal::flash::ReadNorFlash;
        self.0.read(offset, bytes).map_err(Self::status)
    }
    pub(crate) fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<(), u32> {
        self.0.program(offset, bytes).map_err(Self::status)
    }
    pub(crate) fn erase(&mut self, block: u32) -> Result<(), u32> {
        use weird_hal::flash::NorFlash;
        let from = block
            .checked_mul(weird_hal::flash::PAGE)
            .ok_or(WEIRD_INVALID_ARGUMENT)?;
        self.0
            .erase(from, from.saturating_add(weird_hal::flash::PAGE))
            .map_err(Self::status)
    }
}

/// The HID interface the board's `[usb] hid` list started with the console.
#[cfg(feature = "usb-hid-abi")]
pub(crate) struct Hid(weird_hal::usb::Hid);
#[cfg(any(feature = "usb-hid-abi", feature = "usb-midi-abi"))]
fn usb_status(error: weird_hal::usb::UsbError) -> u32 {
    use weird_hal::usb::UsbError;
    match error {
        UsbError::WouldBlock | UsbError::InvalidState => WEIRD_WOULD_BLOCK,
        UsbError::Unsupported => WEIRD_NOT_SUPPORTED,
        UsbError::BufferOverflow => WEIRD_INVALID_ARGUMENT,
        _ => WEIRD_IO,
    }
}
#[cfg(feature = "usb-hid-abi")]
impl Hid {
    /// Offered reports as 1 << report ID.
    pub(crate) fn reports(&self) -> u32 {
        use weird_hal::usb::{HidReports, hid};
        let r = self.0.reports();
        [
            (HidReports::MOUSE, hid::MOUSE_ID),
            (HidReports::KEYBOARD, hid::KEYBOARD_ID),
            (HidReports::CONSUMER, hid::CONSUMER_ID),
            (HidReports::GAMEPAD, hid::GAMEPAD_ID),
        ]
        .iter()
        .filter(|(set, _)| r.contains(*set))
        .fold(0, |bits, (_, id)| bits | 1 << id)
    }
    pub(crate) fn ready(&self) -> bool {
        self.0.ready()
    }
    pub(crate) fn leds(&self) -> u8 {
        self.0.keyboard_leds()
    }
    pub(crate) fn send(&mut self, id: u8, data: &[u8]) -> Result<(), u32> {
        self.0.try_send(id, data).map_err(usb_status)
    }
}
/// The USB-MIDI function the board's `[usb] midi` started with the console.
#[cfg(feature = "usb-midi-abi")]
pub(crate) struct Midi(weird_hal::usb::Midi);
#[cfg(feature = "usb-midi-abi")]
impl Midi {
    pub(crate) fn send(&mut self, packet: [u8; 4]) -> Result<(), u32> {
        self.0.try_send(packet).map_err(usb_status)
    }
    pub(crate) fn receive(&mut self) -> Result<[u8; 4], u32> {
        self.0.try_receive().ok_or(WEIRD_WOULD_BLOCK)
    }
}
/// The USB-PD sink: the PHY starts on first open and then keeps running.
#[cfg(feature = "pd-sink-abi")]
pub(crate) struct UsbPd {
    idle: Option<(
        Peri<'static, peripherals::USBPD>,
        Peri<'static, peripherals::PC14>,
        Peri<'static, peripherals::PC15>,
    )>,
    sink: Option<weird_hal::pd::Sink>,
    max_mv: u32,
}
#[cfg(feature = "pd-sink-abi")]
impl UsbPd {
    pub(crate) fn start(&mut self) {
        if let Some((usbpd, cc1, cc2)) = self.idle.take() {
            self.sink = Some(weird_hal::pd::Sink::start(usbpd, cc1, cc2, self.max_mv));
        }
    }
    fn sink(&mut self) -> &mut weird_hal::pd::Sink {
        self.start();
        self.sink.as_mut().unwrap()
    }
    pub(crate) fn request(&mut self, mv: u32, ma: u32) -> u32 {
        self.sink().request(mv, ma)
    }
    pub(crate) fn status(&mut self) -> WeirdUsbPdStatus {
        let max_mv = self.max_mv;
        let sink = self.sink();
        sink.poll();
        let events = sink.take_events();
        let s = sink.status();
        WeirdUsbPdStatus {
            status: WEIRD_OK,
            state: s.state as u32,
            millivolts: s.contract.map_or(0, |c| c.mv),
            milliamps: s.contract.map_or(0, |c| c.ma),
            source_pdos: s.source_pdos.into(),
            hard_resets: s.hard_resets,
            events,
            max_millivolts: max_mv,
        }
    }
    pub(crate) fn source_pdo(&mut self, index: u32) -> Result<u32, u32> {
        self.sink()
            .source_pdo(index as usize)
            .map(|(raw, _)| raw)
            .ok_or(WEIRD_INVALID_ARGUMENT)
    }
}

/// Resources transferred once from startup to the foreign runtime.
pub struct Platform {
    watchdog: Option<weird_hal::watchdog::Instance>,
    pins: [Option<Peri<'static, AnyPin>>; PINS.len()],
    uarts: [Option<weird_hal::uart::Controller>; 4],
    #[cfg(feature = "analog")]
    adc_owner: Option<Peri<'static, peripherals::ADC1>>,
    #[cfg(feature = "analog")]
    adc: Option<weird_hal::adc::Adc>,
    #[cfg(feature = "analog")]
    pwm: Option<weird_hal::pwm::Pwm>,
    #[cfg(feature = "analog-front")]
    opa: Option<weird_hal::opa::Opa>,
    #[cfg(feature = "i2c")]
    i2c: Option<Peri<'static, peripherals::I2C1>>,
    #[cfg(feature = "spi")]
    spi: Option<Peri<'static, peripherals::SPI1>>,
    #[cfg(feature = "spi")]
    spi_dma: Option<weird_hal::spi::DmaChannels>,
    #[cfg(feature = "storage")]
    pub(crate) storage: Option<Storage>,
    #[cfg(feature = "storage")]
    pub(crate) storage_claimed: bool,
    #[cfg(feature = "pioc")]
    #[allow(clippy::type_complexity)]
    pioc: Option<(Option<Peri<'static, AnyPin>>, Option<Peri<'static, AnyPin>>)>,
    #[cfg(feature = "usb-hid-abi")]
    pub(crate) hid: Option<Hid>,
    #[cfg(feature = "usb-hid-abi")]
    pub(crate) hid_claimed: bool,
    #[cfg(feature = "usb-midi-abi")]
    pub(crate) midi: Option<Midi>,
    #[cfg(feature = "usb-midi-abi")]
    pub(crate) midi_claimed: bool,
    #[cfg(feature = "pd-sink-abi")]
    pub(crate) usbpd: Option<UsbPd>,
    #[cfg(feature = "pd-sink-abi")]
    pub(crate) usbpd_claimed: bool,
    pub(crate) console: Option<Console>,
}
impl Platform {
    /// Install the started USB console. Add GPIO with [`Platform::add_pin`].
    pub fn new(console: Console) -> Self {
        Self {
            watchdog: weird_hal::watchdog::Instance::take(),
            pins: [const { None }; PINS.len()],
            uarts: [const { None }; 4],
            #[cfg(feature = "analog")]
            adc_owner: None,
            #[cfg(feature = "analog")]
            adc: None,
            #[cfg(feature = "analog")]
            pwm: None,
            #[cfg(feature = "analog-front")]
            opa: None,
            #[cfg(feature = "i2c")]
            i2c: None,
            #[cfg(feature = "spi")]
            spi: None,
            #[cfg(feature = "spi")]
            spi_dma: None,
            #[cfg(feature = "storage")]
            storage: None,
            #[cfg(feature = "storage")]
            storage_claimed: false,
            #[cfg(feature = "pioc")]
            pioc: None,
            #[cfg(feature = "usb-hid-abi")]
            hid: None,
            #[cfg(feature = "usb-hid-abi")]
            hid_claimed: false,
            #[cfg(feature = "usb-midi-abi")]
            midi: None,
            #[cfg(feature = "usb-midi-abi")]
            midi_claimed: false,
            #[cfg(feature = "pd-sink-abi")]
            usbpd: None,
            #[cfg(feature = "pd-sink-abi")]
            usbpd_claimed: false,
            console: Some(console),
        }
    }
    /// Offer one bonded GPIO to foreign code. Reserved or duplicate pads are
    /// returned unchanged.
    #[allow(clippy::result_large_err, reason = "ownership is returned on refusal")]
    pub fn add_pin(&mut self, pin: Peri<'static, AnyPin>) -> Result<(), Peri<'static, AnyPin>> {
        let id = pad(&pin);
        match PINS.iter().position(|&p| p == id) {
            Some(slot) if self.pins[slot].is_none() => {
                self.pins[slot] = Some(pin);
                Ok(())
            }
            _ => Err(pin),
        }
    }
    /// Offer a USART for `weird_uart_open`. Its pads must also be added.
    pub fn add_uart(&mut self, uart: weird_hal::uart::Controller) {
        let slot = usize::from(uart.index() - 1);
        self.uarts[slot] = Some(uart);
    }
    /// Offer ADC1 and the PWM timers. No clock or pad changes until first use.
    #[cfg(feature = "analog")]
    pub fn add_analog(
        &mut self,
        adc: Peri<'static, peripherals::ADC1>,
        tim1: Peri<'static, peripherals::TIM1>,
        tim3: Peri<'static, peripherals::TIM3>,
    ) {
        self.adc_owner = Some(adc);
        self.pwm = Some(weird_hal::pwm::Pwm::new(tim1, tim3));
    }
    /// Offer TIM2 for PWM after [`Platform::add_analog`]. Ignored while TIM2
    /// runs the time driver; its pads then have only their TIM1/TIM3 routes.
    #[cfg(feature = "analog")]
    pub fn add_tim2(&mut self, tim2: Peri<'static, peripherals::TIM2>) {
        if let Some(pwm) = self.pwm.as_mut() {
            let _ = pwm.add_tim2(tim2);
        }
    }
    /// Offer the op-amp/comparator block. ADC reads and touch keys also need
    /// [`Platform::add_analog`]. Nothing is written until a unit opens.
    #[cfg(feature = "analog-front")]
    pub fn add_opa(&mut self, opa: Peri<'static, peripherals::OPA>) {
        self.opa = Some(weird_hal::opa::Opa::new(opa));
    }
    /// Offer I2C1 for `weird_i2c_open`. Its pads must also be added.
    #[cfg(feature = "i2c")]
    pub fn add_i2c(&mut self, i2c: Peri<'static, peripherals::I2C1>) {
        self.i2c = Some(i2c);
    }
    /// Offer SPI1 for `weird_spi_open`. Its pads must also be added.
    #[cfg(feature = "spi")]
    pub fn add_spi(&mut self, spi: Peri<'static, peripherals::SPI1>) {
        self.spi = Some(spi);
    }
    /// Let SPI1 use DMA1 channels 2 (RX) and 3 (TX) for long transfers.
    #[cfg(feature = "spi")]
    pub fn add_spi_dma(
        &mut self,
        rx: Peri<'static, peripherals::DMA1_CH2>,
        tx: Peri<'static, peripherals::DMA1_CH3>,
    ) {
        self.spi_dma = Some((rx, tx));
    }
    /// Offer the board's flash data partition.
    #[cfg(feature = "storage")]
    pub fn add_storage(&mut self, storage: Storage) {
        self.storage = Some(storage);
    }
    /// Offer the HID interface started with the console.
    #[cfg(feature = "usb-hid-abi")]
    pub fn add_usb_hid(&mut self, hid: weird_hal::usb::Hid) {
        self.hid = Some(Hid(hid));
    }
    /// Offer the MIDI function started with the console.
    #[cfg(feature = "usb-midi-abi")]
    pub fn add_usb_midi(&mut self, midi: weird_hal::usb::Midi) {
        self.midi = Some(Midi(midi));
    }
    /// Offer the USB-PD PHY and the board's VBUS limit. Nothing is started
    /// until foreign code opens the sink; until then CC carries only the
    /// board's Rd and the source stays at 5 V.
    #[cfg(feature = "pd-sink-abi")]
    pub fn add_usb_pd(
        &mut self,
        usbpd: Peri<'static, peripherals::USBPD>,
        cc1: Peri<'static, peripherals::PC14>,
        cc2: Peri<'static, peripherals::PC15>,
        max_mv: u32,
    ) {
        self.usbpd = Some(UsbPd {
            idle: Some((usbpd, cc1, cc2)),
            sink: None,
            max_mv,
        });
    }
    fn take_pin(&mut self, id: u32) -> Result<Peri<'static, AnyPin>, u32> {
        let slot = PINS
            .iter()
            .position(|&p| u32::from(p) == id)
            .ok_or(WEIRD_INVALID_ARGUMENT)?;
        self.pins[slot].take().ok_or(WEIRD_BUSY)
    }
    /// Return a pad as a floating input.
    fn give_pin(&mut self, mut pin: Peri<'static, AnyPin>) {
        Flex::new(pin.reborrow()).set_as_input(Pull::None);
        let id = pad(&pin);
        if let Some(slot) = PINS.iter().position(|&p| p == id) {
            self.pins[slot] = Some(pin);
        }
    }
    pub(crate) fn watchdog_start(&mut self, timeout: u32) -> Result<Watchdog, u32> {
        let instance = self.watchdog.take().ok_or(WEIRD_BUSY)?;
        instance.start(timeout).map_err(|(instance, _)| {
            self.watchdog = Some(instance);
            WEIRD_INVALID_ARGUMENT
        })
    }
    pub(crate) fn watchdog_release(&mut self, watchdog: Watchdog) {
        self.watchdog = Some(watchdog.into_instance());
    }
    pub(crate) fn open(&mut self, id: u32, mode: u32, initial: u32) -> Result<Pin, u32> {
        let mut pin = self.take_pin(id)?;
        let output = mode == WEIRD_OUTPUT;
        let mut flex = Flex::new(pin.reborrow());
        if output {
            flex.set_level(if initial == 0 {
                Level::Low
            } else {
                Level::High
            });
            flex.set_as_output(Speed::default());
        } else {
            flex.set_as_input(match mode {
                WEIRD_INPUT_PULL_UP => Pull::Up,
                WEIRD_INPUT_PULL_DOWN => Pull::Down,
                _ => Pull::None,
            });
        }
        Ok(Pin {
            pin,
            output,
            #[cfg(feature = "irq")]
            listening: false,
        })
    }
    pub(crate) fn release(&mut self, pin: Pin) {
        self.give_pin(pin.pin);
    }
    /// USARTn, n in 1..=4, on one of its AFIO routes.
    pub(crate) fn open_uart(
        &mut self,
        index: u32,
        tx: u32,
        rx: u32,
        baud: u32,
    ) -> Result<Console, u32> {
        let index = u8::try_from(index)
            .ok()
            .filter(|i| (1..=4).contains(i))
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        let (Ok(tx_pad), Ok(rx_pad)) = (u8::try_from(tx), u8::try_from(rx)) else {
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        weird_hal::uart::route(index, tx_pad, rx_pad).ok_or(WEIRD_INVALID_ARGUMENT)?;
        let slot = index as usize - 1;
        let controller = self.uarts[slot].take().ok_or(WEIRD_BUSY)?;
        let tx = match self.take_pin(tx) {
            Ok(pin) => pin,
            Err(e) => {
                self.uarts[slot] = Some(controller);
                return Err(e);
            }
        };
        let rx = match self.take_pin(rx) {
            Ok(pin) => pin,
            Err(e) => {
                self.give_pin(tx);
                self.uarts[slot] = Some(controller);
                return Err(e);
            }
        };
        match controller.open(tx_pad, rx_pad, baud) {
            Ok(uart) => Ok(Console::Uart {
                uart,
                pins: [tx, rx],
            }),
            Err((controller, _)) => {
                self.uarts[slot] = Some(controller);
                self.give_pin(tx);
                self.give_pin(rx);
                Err(WEIRD_INVALID_ARGUMENT)
            }
        }
    }
    pub(crate) fn release_uart(&mut self, uart: Console) {
        if let Console::Uart { uart, pins } = uart {
            let controller = uart.close();
            let slot = usize::from(controller.index() - 1);
            self.uarts[slot] = Some(controller);
            for pin in pins {
                self.give_pin(pin);
            }
        }
    }
    #[cfg(feature = "analog")]
    fn adc(&mut self) -> Result<&mut weird_hal::adc::Adc, u32> {
        if self.adc.is_none() {
            let owner = self.adc_owner.take().ok_or(WEIRD_NOT_SUPPORTED)?;
            self.adc = Some(weird_hal::adc::Adc::new(owner));
        }
        Ok(self.adc.as_mut().unwrap())
    }
    /// Analog input on ADC1; returns raw 12-bit samples referenced to VDD.
    #[cfg(feature = "analog")]
    pub(crate) fn open_adc(&mut self, id: u32) -> Result<AnalogPin, u32> {
        self.adc()?;
        let channel = u8::try_from(id)
            .ok()
            .and_then(weird_hal::adc::channel)
            .ok_or(WEIRD_INVALID_ARGUMENT)?;
        let pin = self.take_pin(id)?;
        self.adc.as_mut().unwrap().configure_pad(pad(&pin));
        Ok(AnalogPin { pin, channel })
    }
    #[cfg(feature = "analog")]
    pub(crate) fn read_adc(&mut self, pin: &mut AnalogPin) -> Result<u32, u32> {
        self.adc
            .as_mut()
            .ok_or(WEIRD_NOT_SUPPORTED)?
            .read(pin.channel)
            .map(u32::from)
            .map_err(|_| WEIRD_TIMEOUT)
    }
    #[cfg(feature = "analog")]
    pub(crate) fn release_adc(&mut self, pin: AnalogPin) {
        self.give_pin(pin.pin);
    }
    /// PWM on TIM1, TIM2 or TIM3. Outputs of one timer share its frequency.
    #[cfg(feature = "analog")]
    pub(crate) fn open_pwm(&mut self, id: u32, hz: u32) -> Result<Pwm, u32> {
        let id = u8::try_from(id).map_err(|_| WEIRD_INVALID_ARGUMENT)?;
        if self.pwm.is_none() || !weird_hal::pwm::has_route(id) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let pin = self.take_pin(id.into())?;
        match self.pwm.as_mut().unwrap().open(id, hz) {
            Ok(channel) => Ok(Pwm { pin, channel }),
            Err(e) => {
                self.give_pin(pin);
                Err(match e {
                    weird_hal::pwm::Error::NoRoute | weird_hal::pwm::Error::Unavailable => {
                        WEIRD_NOT_SUPPORTED
                    }
                    weird_hal::pwm::Error::Busy => WEIRD_BUSY,
                    weird_hal::pwm::Error::Frequency => WEIRD_INVALID_ARGUMENT,
                })
            }
        }
    }
    #[cfg(feature = "analog")]
    pub(crate) fn release_pwm(&mut self, pwm: Pwm) {
        if let Some(timers) = self.pwm.as_mut() {
            timers.close(pwm.channel);
        }
        self.give_pin(pwm.pin);
    }
    pub(crate) fn now_us(&mut self) -> u64 {
        // Sketches read the clock constantly; it also runs due PD timers.
        #[cfg(feature = "pd-sink-abi")]
        weird_hal::pd::service();
        Instant::now().as_micros()
    }
    pub(crate) fn delay_us(&mut self, micros: u32) {
        let end = Instant::now() + Duration::from_micros(micros.into());
        while Instant::now() < end {
            #[cfg(feature = "pd-sink-abi")]
            weird_hal::pd::service();
            core::hint::spin_loop();
        }
    }
}

/// An open I2C1 master.
#[cfg(feature = "i2c")]
pub(crate) struct I2cBus(weird_hal::i2c::I2c);
#[cfg(feature = "i2c")]
impl I2cBus {
    fn status(error: weird_hal::i2c::Error) -> u32 {
        use weird_hal::i2c::Error;
        match error {
            Error::AddressNack => WEIRD_ADDRESS_NACK,
            Error::DataNack => WEIRD_DATA_NACK,
            Error::Timeout => WEIRD_TIMEOUT,
            Error::InvalidArgument => WEIRD_INVALID_ARGUMENT,
            Error::Route | Error::Frequency => WEIRD_NOT_SUPPORTED,
            Error::Arbitration | Error::Overrun | Error::Bus => WEIRD_IO,
        }
    }
    pub(crate) fn probe(&mut self, address: u8) -> Result<(), u32> {
        self.0.probe(address).map_err(Self::status)
    }
    /// 100 or 400 kHz, as on every Weird HAL I2C backend.
    pub(crate) fn set_frequency(&mut self, hz: u32) -> Result<(), u32> {
        if !matches!(hz, 100_000 | 400_000) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        self.0.set_frequency(hz).map_err(Self::status)
    }
    pub(crate) fn segment(
        &mut self,
        address: u8,
        tx: &[u8],
        rx: &mut [u8],
        stop: bool,
    ) -> Result<(), u32> {
        use weird_hal::embedded_hal::i2c::Operation;
        if tx.is_empty() && rx.is_empty() {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let mut operations = [Operation::Write(tx), Operation::Read(rx)];
        let start = usize::from(tx.is_empty());
        let end = if matches!(&operations[1], Operation::Read(b) if b.is_empty()) {
            1
        } else {
            2
        };
        self.0
            .segment(address, &mut operations[start..end], stop)
            .map_err(Self::status)
    }
    pub(crate) fn cancel(&mut self) -> Result<(), u32> {
        self.0.cancel();
        Ok(())
    }
}

/// An open SPI1 master.
#[cfg(feature = "spi")]
pub(crate) struct HardwareSpi(weird_hal::spi::Spi);
#[cfg(feature = "spi")]
impl HardwareSpi {
    pub(crate) fn transfer(&mut self, bytes: &mut [u8]) -> Result<(), u32> {
        let p = bytes.as_mut_ptr();
        // SAFETY: one exclusively borrowed buffer, exchanged in place, as
        // transfer_in_place does; sharing `exchange` keeps one copy linked.
        unsafe { self.0.exchange(Some(p), Some(p), 0, bytes.len()) }.map_err(|_| WEIRD_IO)
    }
    /// Whether `len` bytes go by DMA: caller memory is then used directly.
    pub(crate) fn direct(&self, len: usize) -> bool {
        self.0.has_dma() && len >= weird_hal::spi::DMA_MIN
    }
    /// Clock caller memory directly. Exactly equal TX and RX are in place;
    /// null TX sends `fill`, null RX discards. Polled for non-SRAM ranges.
    /// # Safety
    /// Non-null ranges are valid for `len` bytes, exclusively accessible,
    /// and otherwise disjoint.
    pub(crate) unsafe fn transfer_raw(
        &mut self,
        tx: *const u8,
        rx: *mut u8,
        len: usize,
        fill: u8,
    ) -> Result<(), u32> {
        let tx = (!tx.is_null()).then_some(tx);
        let rx = (!rx.is_null()).then_some(rx);
        // SAFETY: the caller's contract, forwarded unchanged.
        let result = unsafe { self.0.exchange(tx, rx, fill, len) };
        result.map_err(|_| WEIRD_IO)
    }
    pub(crate) fn configure(&mut self, hz: u32, mode: u32, lsb: bool) -> Result<u32, u32> {
        let mode = u8::try_from(mode).map_err(|_| WEIRD_INVALID_ARGUMENT)?;
        self.0
            .configure(hz, mode, lsb)
            .map_err(|_| WEIRD_INVALID_ARGUMENT)
    }
}

/// An I2C1 target.
#[cfg(feature = "i2c-target")]
pub(crate) struct I2cTarget(weird_hal::i2c::Target);

#[cfg(feature = "i2c-target")]
fn target_receive(_: usize, bytes: &[u8]) {
    crate::i2c_target::receive(bytes)
}
#[cfg(feature = "i2c-target")]
fn target_request(_: usize, reply: &mut [u8]) -> usize {
    crate::i2c_target::request(reply)
}

#[cfg(any(feature = "i2c", feature = "spi", feature = "analog-front"))]
impl Platform {
    /// Take several pads, returning any already taken on failure.
    fn take_pins<const N: usize>(
        &mut self,
        ids: [u32; N],
    ) -> Result<[Peri<'static, AnyPin>; N], u32> {
        let mut taken: [Option<Peri<'static, AnyPin>>; N] = [const { None }; N];
        for (slot, id) in taken.iter_mut().zip(ids) {
            match self.take_pin(id) {
                Ok(pin) => *slot = Some(pin),
                Err(e) => {
                    for pin in taken.into_iter().flatten() {
                        self.give_pin(pin);
                    }
                    return Err(e);
                }
            }
        }
        Ok(taken.map(Option::unwrap))
    }
}

#[cfg(feature = "i2c")]
impl Platform {
    /// I2C1 (index 1) on PA10/PA11 or PA13/PA14 at 100 or 400 kHz.
    pub(crate) fn open_i2c(
        &mut self,
        index: u32,
        scl: u32,
        sda: u32,
        frequency: u32,
    ) -> Result<I2cBus, u32> {
        if index != 1 || !matches!(frequency, 100_000 | 400_000) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let (Ok(scl_pad), Ok(sda_pad)) = (u8::try_from(scl), u8::try_from(sda)) else {
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        weird_hal::i2c::route(scl_pad, sda_pad).ok_or(WEIRD_INVALID_ARGUMENT)?;
        let controller = self.i2c.take().ok_or(WEIRD_BUSY)?;
        let [scl, sda] = match self.take_pins([scl, sda]) {
            Ok(pins) => pins,
            Err(e) => {
                self.i2c = Some(controller);
                return Err(e);
            }
        };
        match weird_hal::i2c::I2c::new(controller, scl, sda, frequency) {
            Ok(bus) => Ok(I2cBus(bus)),
            Err((_, controller, scl, sda)) => {
                self.i2c = Some(controller);
                self.give_pin(scl);
                self.give_pin(sda);
                Err(WEIRD_INVALID_ARGUMENT)
            }
        }
    }
    pub(crate) fn release_i2c(&mut self, bus: I2cBus) -> Result<(), u32> {
        let (controller, scl, sda) = bus.0.free();
        self.i2c = Some(controller);
        self.give_pin(scl);
        self.give_pin(sda);
        Ok(())
    }
    /// I2C1 (index 1) as a target on PA10/PA11 or PA13/PA14.
    #[cfg(feature = "i2c-target")]
    pub(crate) fn open_i2c_target(
        &mut self,
        index: u32,
        scl: u32,
        sda: u32,
        address: u8,
    ) -> Result<I2cTarget, u32> {
        if index != 1 {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let (Ok(scl_pad), Ok(sda_pad)) = (u8::try_from(scl), u8::try_from(sda)) else {
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        weird_hal::i2c::route(scl_pad, sda_pad).ok_or(WEIRD_INVALID_ARGUMENT)?;
        let controller = self.i2c.take().ok_or(WEIRD_BUSY)?;
        let [scl, sda] = match self.take_pins([scl, sda]) {
            Ok(pins) => pins,
            Err(e) => {
                self.i2c = Some(controller);
                return Err(e);
            }
        };
        let handler = weird_hal::i2c::Handler {
            receive: target_receive,
            request: target_request,
            context: 0,
        };
        match weird_hal::i2c::Target::new(controller, scl, sda, address, handler) {
            Ok(target) => Ok(I2cTarget(target)),
            Err((_, controller, scl, sda)) => {
                self.i2c = Some(controller);
                self.give_pin(scl);
                self.give_pin(sda);
                Err(WEIRD_INVALID_ARGUMENT)
            }
        }
    }
    #[cfg(feature = "i2c-target")]
    pub(crate) fn release_i2c_target(&mut self, target: I2cTarget) {
        let (controller, scl, sda) = target.0.free();
        self.i2c = Some(controller);
        self.give_pin(scl);
        self.give_pin(sda);
    }
}

#[cfg(feature = "spi")]
impl Platform {
    /// SPI1 (index 1) on PA5 SCK, PA7 MOSI, PA6 MISO (remap 0) or PA11 SCK,
    /// PA10 MOSI, PA9 MISO (remap 2), with DMA when startup offered it.
    pub(crate) fn open_hardware_spi(
        &mut self,
        index: u32,
        sck: u32,
        mosi: u32,
        miso: u32,
    ) -> Result<HardwareSpi, u32> {
        if index != 1 {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let pads = [sck, mosi, miso].map(|id| u8::try_from(id).unwrap_or(u8::MAX));
        weird_hal::spi::route(pads[0], pads[1], pads[2]).ok_or(WEIRD_INVALID_ARGUMENT)?;
        let controller = self.spi.take().ok_or(WEIRD_BUSY)?;
        let [sck, mosi, miso] = match self.take_pins([sck, mosi, miso]) {
            Ok(pins) => pins,
            Err(e) => {
                self.spi = Some(controller);
                return Err(e);
            }
        };
        match weird_hal::spi::Spi::new(controller, sck, mosi, miso) {
            Ok(bus) => Ok(HardwareSpi(match self.spi_dma.take() {
                Some((rx, tx)) => bus.with_dma(rx, tx),
                None => bus,
            })),
            Err((_, controller, pins)) => {
                self.spi = Some(controller);
                for pin in pins {
                    self.give_pin(pin);
                }
                Err(WEIRD_INVALID_ARGUMENT)
            }
        }
    }
    pub(crate) fn release_hardware_spi(&mut self, mut bus: HardwareSpi) {
        if let Some(dma) = bus.0.take_dma() {
            self.spi_dma = Some(dma);
        }
        let (controller, pins) = bus.0.free();
        self.spi = Some(controller);
        for pin in pins {
            self.give_pin(pin);
        }
    }
}

/// The PIOC behind a foreign handle: raw program control or the NeoPixel driver.
#[cfg(feature = "pioc")]
pub(crate) struct Pioc(Option<PiocState>);
#[cfg(feature = "pioc")]
enum PiocState {
    Raw(weird_hal::pioc::Pioc),
    Pixels(weird_hal::pioc::Ws2812),
}
#[cfg(feature = "pioc")]
fn pioc_status(e: weird_hal::pioc::Error) -> u32 {
    use weird_hal::pioc::Error;
    match e {
        Error::Busy | Error::Running => WEIRD_BUSY,
        Error::SramNotReserved | Error::Clock | Error::MissingPin => WEIRD_NOT_SUPPORTED,
        Error::Pin | Error::TooLarge => WEIRD_INVALID_ARGUMENT,
        Error::Timeout => WEIRD_TIMEOUT,
        Error::Verify(_) | Error::Reply(_) => WEIRD_IO,
    }
}
#[cfg(feature = "pioc")]
impl Pioc {
    fn raw(&mut self) -> &mut weird_hal::pioc::Pioc {
        if let Some(PiocState::Pixels(_)) = &self.0 {
            let Some(PiocState::Pixels(p)) = self.0.take() else {
                unreachable!()
            };
            self.0 = Some(PiocState::Raw(p.into_inner()));
        }
        match self.0.as_mut() {
            Some(PiocState::Raw(p)) => p,
            _ => unreachable!(),
        }
    }
    pub(crate) fn load(&mut self, code: &[u16]) -> Result<(), u32> {
        let program = weird_hal::pioc::Program::new(code);
        self.raw().load(&program).map_err(pioc_status)
    }
    pub(crate) fn start(&mut self) {
        self.raw().start();
    }
    pub(crate) fn stop(&mut self) {
        self.raw().stop();
    }
    pub(crate) fn reset(&mut self) {
        self.raw().reset();
    }
    pub(crate) fn write_sram(&mut self, word: u32, data: &[u16]) -> Result<(), u32> {
        self.raw()
            .write_sram(word as usize, data)
            .map_err(pioc_status)
    }
    pub(crate) fn write_data(&mut self, index: usize, bytes: &[u8]) {
        self.raw().write_data(index, bytes);
    }
    pub(crate) fn read_data(&mut self, index: usize, bytes: &mut [u8]) {
        self.raw().read_data(index, bytes);
    }
    pub(crate) fn send(&mut self, byte: u8) -> Result<(), u32> {
        self.raw().try_send(byte).map_err(|_| WEIRD_WOULD_BLOCK)
    }
    pub(crate) fn receive(&mut self) -> Result<u8, u32> {
        self.raw().try_receive().ok_or(WEIRD_WOULD_BLOCK)
    }
    pub(crate) fn status(&mut self) -> u32 {
        let p = self.raw();
        let (x, y) = p.general_bits();
        u32::from(p.interrupt_pending())
            | u32::from(p.reply_pending()) << 1
            | u32::from(p.send_pending()) << 2
            | u32::from(p.is_running()) << 3
            | u32::from(x) << 4
            | u32::from(y) << 5
            | u32::from(p.port_io()) << 8
    }
    pub(crate) fn neopixel(&mut self, bytes: &[u8]) -> Result<(), u32> {
        if let Some(PiocState::Raw(_)) = &self.0 {
            let Some(PiocState::Raw(p)) = self.0.take() else {
                unreachable!()
            };
            match weird_hal::pioc::Ws2812::new(p) {
                Ok(pixels) => self.0 = Some(PiocState::Pixels(pixels)),
                Err((e, p)) => {
                    self.0 = Some(PiocState::Raw(p));
                    return Err(pioc_status(e));
                }
            }
        }
        let Some(PiocState::Pixels(pixels)) = self.0.as_mut() else {
            unreachable!()
        };
        pixels.blocking_write_bytes(bytes).map_err(pioc_status)
    }
}

#[cfg(feature = "pioc")]
impl Platform {
    /// Offer the PIOC with the board's `[pioc]` pins (none, IO0 and/or IO1).
    pub fn add_pioc(
        &mut self,
        io0: Option<Peri<'static, AnyPin>>,
        io1: Option<Peri<'static, AnyPin>>,
    ) {
        self.pioc = Some((io0, io1));
    }
    pub(crate) fn open_pioc(&mut self) -> Result<Pioc, u32> {
        let (io0, io1) = self.pioc.take().ok_or(WEIRD_BUSY)?;
        match weird_hal::pioc::Pioc::new(io0, io1) {
            Ok(p) => Ok(Pioc(Some(PiocState::Raw(p)))),
            Err((e, io0, io1)) => {
                self.pioc = Some((io0, io1));
                Err(pioc_status(e))
            }
        }
    }
    pub(crate) fn release_pioc(&mut self, mut pioc: Pioc) {
        let raw = match pioc.0.take() {
            Some(PiocState::Raw(p)) => p,
            Some(PiocState::Pixels(p)) => p.into_inner(),
            None => return,
        };
        self.pioc = Some(raw.free());
    }
}

/// A running op-amp and its claimed pads: positive, negative (none for the
/// internal PGA) and output.
#[cfg(feature = "analog-front")]
pub(crate) struct Opamp {
    unit: weird_hal::opa::Opamp,
    pins: [Option<Peri<'static, AnyPin>>; 3],
}

/// A running comparator and its claimed input and output pads.
#[cfg(feature = "analog-front")]
pub(crate) struct Comparator {
    unit: weird_hal::opa::Comparator,
    pins: [Peri<'static, AnyPin>; 3],
    #[cfg(feature = "irq")]
    listening: bool,
}
#[cfg(feature = "analog-front")]
impl Comparator {
    pub(crate) fn read(&self) -> bool {
        self.unit.read()
    }
    /// Edge callbacks on the output pad's EXTI line, as for [`Pin::irq`].
    #[cfg(feature = "irq")]
    pub(crate) fn irq(
        &mut self,
        trigger: u32,
        callback: Option<crate::irq_callbacks::Callback>,
    ) -> Result<(), u32> {
        use weird_hal::gpio_irq;
        let id = self.unit.output_pad();
        let line = usize::from(id % 32);
        let Some(callback) = callback else {
            if self.listening {
                gpio_irq::unlisten(id);
                crate::irq_callbacks::set(line, None);
                self.listening = false;
            }
            return Ok(());
        };
        let (rising, falling) = match trigger {
            0 => (false, true),
            1 => (true, false),
            4 => (true, true),
            _ => return Err(WEIRD_NOT_SUPPORTED),
        };
        critical_section::with(|_| {
            gpio_irq::set_handler(|line| crate::irq_callbacks::dispatch(line.into()));
            gpio_irq::listen(id, rising, falling).map_err(|_| WEIRD_BUSY)?;
            crate::irq_callbacks::set(line, Some(callback));
            self.listening = true;
            Ok(())
        })
    }
}

/// A touch-key pad with its debounce state.
#[cfg(feature = "analog-front")]
pub(crate) struct TouchKey {
    pin: Peri<'static, AnyPin>,
    channel: u8,
    charge: u16,
    discharge: u16,
    filter: weird_hal::touchkey::Filter,
}
#[cfg(feature = "analog-front")]
impl TouchKey {
    pub(crate) fn configure(&mut self, threshold: u16, debounce: u8) {
        self.filter.set(threshold, debounce);
        self.filter.reset();
    }
    /// Fixed charge and discharge times; resets the baseline.
    pub(crate) fn set_timing(&mut self, charge: u16, discharge: u16) {
        (self.charge, self.discharge) = (charge, discharge);
        self.filter.reset();
    }
}

#[cfg(feature = "analog-front")]
impl Platform {
    fn opa_status(error: weird_hal::opa::Error) -> u32 {
        use weird_hal::opa::Error;
        match error {
            Error::Unit => WEIRD_NOT_SUPPORTED,
            Error::Route => WEIRD_INVALID_ARGUMENT,
            Error::Busy => WEIRD_BUSY,
        }
    }
    /// OPA1/OPA2. Validates the routes before claiming any pad.
    pub(crate) fn open_opamp(
        &mut self,
        unit: u32,
        positive: u32,
        negative: u32,
        output: u32,
        gain: u32,
    ) -> Result<Opamp, u32> {
        use weird_hal::opa::{Feedback, Gain, OpampConfig, PGA_REFERENCE};
        let unit = u8::try_from(unit)
            .ok()
            .filter(|u| (1..=2).contains(u))
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        let pad8 = |id: u32| u8::try_from(id).map_err(|_| WEIRD_INVALID_ARGUMENT);
        let feedback = match gain {
            0 => Feedback::Pin(pad8(negative)?),
            16 if negative == u32::from(PGA_REFERENCE) => Feedback::PgaReferenced,
            _ if negative == WEIRD_NO_PIN => {
                Feedback::Pga(Gain::from_factor(gain).ok_or(WEIRD_INVALID_ARGUMENT)?)
            }
            _ => return Err(WEIRD_INVALID_ARGUMENT),
        };
        let config = OpampConfig {
            positive: pad8(positive)?,
            feedback,
            output: pad8(output)?,
        };
        weird_hal::opa::opamp_fields(unit, &config).map_err(Self::opa_status)?;
        if self.opa.is_none() {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let pins = if negative == WEIRD_NO_PIN {
            let [p, o] = self.take_pins([positive, output])?;
            [Some(p), None, Some(o)]
        } else {
            let [p, n, o] = self.take_pins([positive, negative, output])?;
            [Some(p), Some(n), Some(o)]
        };
        match self.opa.as_mut().unwrap().open_opamp(unit, config) {
            Ok(unit) => Ok(Opamp { unit, pins }),
            Err(e) => {
                for pin in pins.into_iter().flatten() {
                    self.give_pin(pin);
                }
                Err(Self::opa_status(e))
            }
        }
    }
    pub(crate) fn read_opamp(&mut self, opamp: &mut Opamp) -> Result<u32, u32> {
        let channel = opamp.unit.adc_channel().ok_or(WEIRD_NOT_SUPPORTED)?;
        self.adc()?
            .read(channel)
            .map(u32::from)
            .map_err(|_| WEIRD_TIMEOUT)
    }
    pub(crate) fn release_opamp(&mut self, opamp: Opamp) {
        if let Some(opa) = self.opa.as_mut() {
            opa.close_opamp(opamp.unit);
        }
        for pin in opamp.pins.into_iter().flatten() {
            self.give_pin(pin);
        }
    }
    /// CMP1–CMP3; the output pad is claimed with the inputs.
    pub(crate) fn open_comparator(
        &mut self,
        unit: u32,
        positive: u32,
        negative: u32,
        hysteresis: bool,
    ) -> Result<Comparator, u32> {
        use weird_hal::opa::ComparatorConfig;
        let unit = u8::try_from(unit)
            .ok()
            .filter(|u| (1..=3).contains(u))
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        let pad8 = |id: u32| u8::try_from(id).map_err(|_| WEIRD_INVALID_ARGUMENT);
        let config = ComparatorConfig {
            positive: pad8(positive)?,
            negative: pad8(negative)?,
            hysteresis,
        };
        weird_hal::opa::comparator_bits(unit, &config).map_err(Self::opa_status)?;
        let output = weird_hal::opa::comparator_output(unit).ok_or(WEIRD_NOT_SUPPORTED)?;
        if self.opa.is_none() {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let pins = self.take_pins([positive, negative, output.into()])?;
        match self.opa.as_mut().unwrap().open_comparator(unit, config) {
            Ok(unit) => Ok(Comparator {
                unit,
                pins,
                #[cfg(feature = "irq")]
                listening: false,
            }),
            Err(e) => {
                for pin in pins {
                    self.give_pin(pin);
                }
                Err(Self::opa_status(e))
            }
        }
    }
    pub(crate) fn release_comparator(&mut self, comparator: Comparator) {
        #[cfg(feature = "irq")]
        let mut comparator = comparator;
        #[cfg(feature = "irq")]
        let _ = comparator.irq(0, None);
        if let Some(opa) = self.opa.as_mut() {
            opa.close_comparator(comparator.unit);
        }
        for pin in comparator.pins {
            self.give_pin(pin);
        }
    }
    /// A touch key on any ADC pad, calibrated while untouched. If no charge
    /// time brings the pad into range, WCH's example time is kept.
    pub(crate) fn open_touchkey(&mut self, id: u32) -> Result<TouchKey, u32> {
        self.adc()?;
        let channel = u8::try_from(id)
            .ok()
            .and_then(weird_hal::adc::channel)
            .ok_or(WEIRD_INVALID_ARGUMENT)?;
        let pin = self.take_pin(id)?;
        self.adc.as_mut().unwrap().configure_pad(pad(&pin));
        let mut key = TouchKey {
            pin,
            channel,
            charge: weird_hal::touchkey::CHARGE,
            discharge: weird_hal::touchkey::DISCHARGE,
            filter: weird_hal::touchkey::Filter::default(),
        };
        let _ = self.calibrate_touchkey(&mut key);
        Ok(key)
    }
    /// Recalibrate the charge time. Value is charge | untouched reading << 16;
    /// WEIRD_IO keeps the previous timing when no step reaches 25-85%.
    pub(crate) fn calibrate_touchkey(&mut self, key: &mut TouchKey) -> Result<u32, u32> {
        let (charge, reading) = self
            .adc()?
            .calibrate_touch(key.channel, key.discharge)
            .ok_or(WEIRD_IO)?;
        key.set_timing(charge, key.discharge);
        Ok(u32::from(charge) | u32::from(reading) << 16)
    }
    pub(crate) fn read_touchkey(&mut self, key: &mut TouchKey) -> Result<u32, u32> {
        self.adc()?
            .touch(key.channel, key.charge, key.discharge)
            .map(u32::from)
            .map_err(|_| WEIRD_TIMEOUT)
    }
    pub(crate) fn touchkey_touched(&mut self, key: &mut TouchKey) -> Result<u32, u32> {
        let raw = self.read_touchkey(key)? as u16;
        Ok(u32::from(key.filter.update(raw)))
    }
    pub(crate) fn release_touchkey(&mut self, key: TouchKey) {
        self.give_pin(key.pin);
    }
}
