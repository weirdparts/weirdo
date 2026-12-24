//! Diretta USB and what the project's circuit connects to pins. The FFI guard
//! serializes access to the registers that pins of one core share.
use crate::irq_callbacks::{self, Callback};
use crate::*;
use core::sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, AtomicUsize, Ordering::Relaxed};
use weird_hal::chip::{can, fabric, i2c, irq, port, system, timer, uart, usb::UsbSerial};

/// One slot for each pin of the package.
pub(crate) const IRQ_SLOTS: usize = 32;

/// One core of the circuit, as `connections` in `weird-board-config` lists it.
#[derive(Clone, Copy)]
struct Connection([u32; 6]);
const GPIO: u8 = 0;
const PORT: u8 = 1;
const UART: u8 = 2;
const SPI: u8 = 3;
const I2C: u8 = 4;
const PWM: u8 = 5;
const TIMER: u8 = 6;
const ADC: u8 = 7;
const CAN: u8 = 8;

impl Connection {
    fn kind(&self) -> u8 {
        self.0[0] as u8
    }
    fn number(&self) -> usize {
        (self.0[0] >> 8 & 0xff) as usize
    }
    fn base(&self) -> usize {
        self.0[1] as usize
    }
    fn pad(&self, lane: usize) -> u32 {
        self.0[2 + lane / 4] >> (8 * (lane % 4)) & 0xff
    }
    /// Whether `pad` is the pin on `lane`, or leaves the choice to the circuit.
    fn has(&self, lane: usize, pad: u32) -> bool {
        pad == WEIRD_PIN_ANY || pad == self.pad(lane)
    }
}

// The list outlives the platform, for the interrupt handlers.
static LIST: AtomicPtr<[u32; 6]> = AtomicPtr::new(core::ptr::null_mut());
static LENGTH: AtomicUsize = AtomicUsize::new(0);
fn connections() -> impl Iterator<Item = Connection> {
    let list = LIST.load(Relaxed);
    // SAFETY: `Platform::new` stored a static slice.
    (0..LENGTH.load(Relaxed)).map(move |n| Connection(unsafe { *list.add(n) }))
}
fn numbered(kind: u8, number: u32) -> Result<Connection, u32> {
    connections()
        .find(|c| c.kind() == kind && c.number() == number as usize)
        .ok_or(WEIRD_NOT_SUPPORTED)
}

pub(crate) enum Console {
    Usb(UsbSerial),
    Uart(usize),
}
impl Console {
    pub(crate) fn read(&mut self) -> Result<Option<u8>, u32> {
        Ok(match self {
            Self::Usb(usb) => usb.read_byte(),
            Self::Uart(number) => RECEIVED[*number].take(),
        })
    }
    pub(crate) fn write(&mut self, byte: u8) -> bool {
        match self {
            Self::Usb(usb) => !usb.is_open() || usb.write(&[byte]) == 1,
            Self::Uart(number) => port_of(*number).try_write(byte),
        }
    }
    pub(crate) fn idle(&mut self) -> bool {
        match self {
            Self::Usb(usb) => !usb.is_open() || usb.tx_idle(),
            Self::Uart(number) => !port_of(*number).is_busy(),
        }
    }
}

fn port_of(number: usize) -> uart::AnyUart {
    // SAFETY: only an open UART gets here. The interrupt handler reads and the
    // foreground writes, which are separate registers.
    unsafe { uart::AnyUart::steal(number) }
}

/// Bytes received while the program did something else.
struct Received {
    bytes: [AtomicU8; 128],
    first: AtomicU8,
    next: AtomicU8,
}
static RECEIVED: [Received; 5] = [const {
    Received {
        bytes: [const { AtomicU8::new(0) }; 128],
        first: AtomicU8::new(0),
        next: AtomicU8::new(0),
    }
}; 5];
impl Received {
    fn take(&self) -> Option<u8> {
        let first = self.first.load(Relaxed);
        if first == self.next.load(Relaxed) {
            return None;
        }
        let byte = self.bytes[usize::from(first)].load(Relaxed);
        self.first.store((first + 1) % 128, Relaxed);
        Some(byte)
    }
    fn put(&self, byte: u8) {
        let next = self.next.load(Relaxed);
        let after = (next + 1) % 128;
        // A full buffer keeps the older bytes.
        if after != self.first.load(Relaxed) {
            self.bytes[usize::from(next)].store(byte, Relaxed);
            self.next.store(after, Relaxed);
        }
    }
}
fn received<const N: usize>() {
    let mut uart = port_of(N);
    while let Some(byte) = uart.read_byte() {
        RECEIVED[N].put(byte);
    }
}
fn uart_interrupt(number: usize) -> irq::Interrupt {
    // SAFETY: the FFI owns every UART that it opens.
    unsafe { irq::Interrupt::new(irq::UART0 + number as u8) }
}

/// A pin of a `gpio` core or of one of the processor's ports.
pub(crate) struct Pin {
    connection: Connection,
    lane: usize,
}
impl Pin {
    fn bit(&self) -> u8 {
        1 << (self.lane % 8)
    }
    fn pad(&self) -> u32 {
        self.connection.pad(self.lane)
    }
    /// The core of a pin that is not on a processor port.
    fn core(&self) -> Option<fabric::Gpio> {
        // SAFETY: the circuit has this core, and the FFI guard serializes use.
        (self.connection.kind() == GPIO)
            .then(|| unsafe { fabric::Gpio::at(self.connection.base()) })
    }
    fn port(&self) -> port::AnyPort {
        // SAFETY: board startup started this port; the FFI guard serializes use.
        unsafe { port::AnyPort::steal(self.connection.number()) }
    }
    fn is_output(&self) -> bool {
        match self.core() {
            Some(core) => core.outputs() & self.bit() != 0,
            None => self.lane < 8,
        }
    }
    pub(crate) fn read(&self) -> bool {
        let levels = match self.core() {
            Some(core) if core.outputs() & self.bit() != 0 => core.levels(),
            Some(core) => core.read(),
            None => self.port().read(),
        };
        levels & self.bit() != 0
    }
    pub(crate) fn write(&mut self, high: bool) -> Result<(), u32> {
        if !self.is_output() {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        self.set(high);
        Ok(())
    }
    fn set(&mut self, high: bool) {
        match self.core() {
            Some(mut core) => core.set(self.lane as u8, high),
            None => self.port().write(self.bit(), if high { 0xff } else { 0 }),
        }
    }
    /// trigger: falling=0, rising=1, change=4.
    pub(crate) fn irq(&mut self, trigger: u32, callback: Option<Callback>) -> Result<(), u32> {
        let (pad, bit) = (self.pad(), self.bit());
        let rising = matches!(trigger, 1 | 4);
        let falling = matches!(trigger, 0 | 4);
        if callback.is_some() && (self.is_output() || !(rising || falling)) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let on = callback.is_some();
        critical_section::with(|_| {
            let edge = |mask: &AtomicU32, wanted| {
                let others = mask.load(Relaxed) & !(1 << pad);
                mask.store(others | u32::from(on && wanted) << pad, Relaxed);
            };
            edge(&RISING, rising);
            edge(&FALLING, falling);
            irq_callbacks::set(pad as usize, callback);
            if let Some(mut core) = self.core() {
                let others = core.watched() & !bit;
                core.watch(others | if on { bit } else { 0 });
            } else if on {
                self.port().listen(
                    bit,
                    match trigger {
                        0 => port::Trigger::Falling,
                        1 => port::Trigger::Rising,
                        _ => port::Trigger::Both,
                    },
                );
            } else {
                self.port().unlisten(bit);
            }
        });
        if on {
            let number = self.connection.number() as u8;
            // SAFETY: the FFI owns the interrupts of the pins it opens.
            unsafe {
                if self.connection.kind() == GPIO {
                    fabric::Interrupt::new(number).enable(pins_changed);
                } else {
                    irq::Interrupt::new(irq::GPIO0 + number).enable(pins_changed);
                }
            }
        }
        Ok(())
    }
}

/// The pins whose callback wants each edge.
static RISING: AtomicU32 = AtomicU32::new(0);
static FALLING: AtomicU32 = AtomicU32::new(0);
fn pins_changed() {
    for connection in connections() {
        // SAFETY: as in `Pin`. A foreground call can't be halfway through a
        // register that this reads or clears.
        let (changed, levels, first) = unsafe {
            match connection.kind() {
                GPIO => {
                    let mut core = fabric::Gpio::at(connection.base());
                    (core.take_changed(), core.read(), 0)
                }
                PORT => {
                    let mut port = port::AnyPort::steal(connection.number());
                    let changed = port.pending();
                    port.clear(changed);
                    (changed, port.read(), 8)
                }
                _ => continue,
            }
        };
        for bit in (0..8).filter(|bit| changed & 1 << bit != 0) {
            let pad = connection.pad(first + bit);
            let edges = if levels & 1 << bit != 0 {
                &RISING
            } else {
                &FALLING
            };
            if pad < 32 && edges.load(Relaxed) & 1 << pad != 0 {
                irq_callbacks::dispatch(pad as usize);
            }
        }
    }
}

pub(crate) fn interrupts_set(enabled: bool) -> u32 {
    let previous: u32;
    // SAFETY: changes only the global machine interrupt enable.
    unsafe {
        core::arch::asm!("csrrci {previous}, mstatus, 8", previous = out(reg) previous);
        if enabled {
            core::arch::asm!("csrsi mstatus, 8");
        }
    }
    previous >> 3 & 1
}

pub(crate) struct AnalogPin {
    pad: u32,
}

pub(crate) struct Pwm {
    pad: u32,
    duty: u16,
    output: PwmOutput,
}
enum PwmOutput {
    Core(fabric::Pwm, u32),
    Channel(timer::AnyTimer, usize),
}
impl Pwm {
    pub(crate) fn frequency(&self) -> u32 {
        match &self.output {
            PwmOutput::Core(core, clock_hz) => clock_hz / core.ticks().0.max(1),
            PwmOutput::Channel(timer, _) => timer.tick_hz() / timer.period(),
        }
    }
    /// Fails while another output of the same timer runs at another rate.
    pub(crate) fn set_frequency(&mut self, hz: u32) -> Result<u32, u32> {
        if hz == 0 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        match &mut self.output {
            PwmOutput::Core(core, clock_hz) => {
                core.set_ticks((*clock_hz / hz).clamp(2, 0x00ff_ffff), 0);
            }
            PwmOutput::Channel(timer, channel) => {
                if timer.outputs() & !(1 << *channel) == 0 {
                    timer.set_frequency(hz);
                } else if (timer.tick_hz() / timer.period()).abs_diff(hz) > hz / 100 {
                    return Err(WEIRD_BUSY);
                }
            }
        }
        self.apply();
        Ok(self.frequency())
    }
    fn apply(&mut self) {
        let high = |period| (u64::from(period) * u64::from(self.duty)).div_ceil(65535) as u32;
        match &mut self.output {
            PwmOutput::Core(core, _) => {
                let period = core.ticks().0;
                core.set_ticks(period, high(period));
            }
            PwmOutput::Channel(timer, channel) => {
                timer.set_high_ticks(*channel, high(timer.period()));
            }
        }
    }
}
pub(crate) fn pwm_duty(pwm: &mut Pwm, duty: u16) {
    pwm.duty = duty;
    pwm.apply();
}

pub(crate) struct I2cBus {
    bus: i2c::AnyI2c,
    number: usize,
}
impl I2cBus {
    fn status(error: i2c::Error, nack: u32) -> u32 {
        match error {
            i2c::Error::Nack => nack,
            i2c::Error::ArbitrationLost => WEIRD_IO,
            i2c::Error::Timeout => WEIRD_TIMEOUT,
        }
    }
    fn address(&mut self, address: u8, read: bool) -> Result<(), u32> {
        let sent = self.bus.address(address, read);
        sent.map_err(|e| Self::status(e, WEIRD_ADDRESS_NACK))
    }
    pub(crate) fn probe(&mut self, address: u8) -> Result<(), u32> {
        self.address(address, false)?;
        self.bus.stop();
        Ok(())
    }
    pub(crate) fn segment(
        &mut self,
        address: u8,
        tx: &[u8],
        rx: &mut [u8],
        stop: bool,
    ) -> Result<(), u32> {
        if !tx.is_empty() {
            self.address(address, false)?;
            let sent = self.bus.send(tx, stop && rx.is_empty());
            sent.map_err(|e| Self::status(e, WEIRD_DATA_NACK))?;
        }
        if !rx.is_empty() {
            self.address(address, true)?;
            let received = self.bus.receive(rx, stop);
            received.map_err(|e| Self::status(e, WEIRD_DATA_NACK))?;
        }
        Ok(())
    }
    pub(crate) fn cancel(&mut self) -> Result<(), u32> {
        self.bus.stop();
        Ok(())
    }
    pub(crate) fn set_frequency(&mut self, hz: u32) -> Result<(), u32> {
        if !matches!(hz, 100_000 | 400_000) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        self.bus.set_speed(hz);
        Ok(())
    }
}

/// The `spi` core.
pub(crate) struct HardwareSpi {
    bus: fabric::Spi,
    pad: u32,
}
impl HardwareSpi {
    pub(crate) fn configure(&mut self, hz: u32, mode: u32, lsb: bool) -> Result<u32, u32> {
        Ok(self.bus.configure(hz, mode as u8, lsb))
    }
    pub(crate) fn transfer(&mut self, bytes: &mut [u8]) -> Result<(), u32> {
        self.bus.transfer(bytes);
        Ok(())
    }
}

/// Owns the USB serial controller and what the circuit connects.
pub struct Platform {
    pub(crate) console: Option<Console>,
    clock_hz: u32,
    core_hz: u32,
    /// Pins that a handle uses; a bus counts as its first pin.
    claimed: u32,
    epoch: u64,
    cycles_per_us: u64,
}

impl Platform {
    /// `connections` is the list in the generated `board.rs`.
    ///
    /// # Safety
    /// The loaded circuit must match the list, board startup must have started
    /// its peripherals, and nothing else may use them.
    pub unsafe fn new(
        usb: Option<UsbSerial>,
        connections: &'static [[u32; 6]],
        clock_hz: u32,
        core_hz: u32,
    ) -> Self {
        LIST.store(connections.as_ptr().cast_mut(), Relaxed);
        LENGTH.store(connections.len(), Relaxed);
        system::set_mtime_prescaler(0);
        Self {
            console: usb.map(Console::Usb),
            clock_hz,
            core_hz,
            claimed: 0,
            epoch: system::mtime(),
            cycles_per_us: u64::from(clock_hz / 1_000_000).max(1),
        }
    }
    pub(crate) fn now_us(&mut self) -> u64 {
        system::mtime().wrapping_sub(self.epoch) / self.cycles_per_us
    }
    pub(crate) fn delay_us(&mut self, us: u32) {
        let start = self.now_us();
        while self.now_us().wrapping_sub(start) < u64::from(us) {
            core::hint::spin_loop();
        }
    }
    fn claim(&mut self, pad: u32) -> Result<(), u32> {
        if pad >= 32 {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        if self.claimed & 1 << pad != 0 {
            return Err(WEIRD_BUSY);
        }
        self.claimed |= 1 << pad;
        Ok(())
    }
    fn free(&mut self, pad: u32) {
        self.claimed &= !(1 << pad);
    }

    pub(crate) fn open(&mut self, id: u32, mode: u32, initial: u32) -> Result<Pin, u32> {
        let output = match mode {
            WEIRD_INPUT => false,
            WEIRD_OUTPUT => true,
            _ => return Err(WEIRD_NOT_SUPPORTED),
        };
        let mut pin = connections()
            .filter(|c| c.kind() <= PORT)
            .find_map(|connection| {
                let lane = (0..16).find(|&lane| connection.pad(lane) == id)?;
                Some(Pin { connection, lane })
            })
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        // The circuit decides the direction of a processor port's pins.
        if pin.core().is_none() && pin.is_output() != output {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        self.claim(id)?;
        if output {
            pin.set(initial != 0);
            if let Some(mut core) = pin.core() {
                core.set_outputs(core.outputs() | pin.bit());
            }
        }
        Ok(pin)
    }
    pub(crate) fn release(&mut self, pin: Pin) {
        if let Some(mut core) = pin.core() {
            core.set_outputs(core.outputs() & !pin.bit());
        }
        self.free(pin.pad());
    }

    pub(crate) fn open_uart(
        &mut self,
        index: u32,
        tx: u32,
        rx: u32,
        baud: u32,
    ) -> Result<Console, u32> {
        let connection = numbered(UART, index)?;
        // Lanes: tx, rts, rx, cts.
        if !connection.has(0, tx) || !connection.has(2, rx) {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if baud == 0 || baud > self.clock_hz / 16 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        self.claim(connection.pad(0))?;
        let number = connection.number();
        // SAFETY: the circuit connects this UART, and the claim makes it ours.
        let mut uart = unsafe { uart::AnyUart::new(number, self.clock_hz, baud) }
            .with_flow_control(connection.pad(3) != 255, connection.pad(1) != 255);
        while RECEIVED[number].take().is_some() {}
        uart.listen(true);
        uart_interrupt(number).enable(match number {
            0 => received::<0>,
            1 => received::<1>,
            2 => received::<2>,
            3 => received::<3>,
            _ => received::<4>,
        });
        Ok(Console::Uart(number))
    }
    pub(crate) fn release_uart(&mut self, uart: Console) {
        if let Console::Uart(number) = uart {
            port_of(number).listen(false);
            uart_interrupt(number).disable();
            if let Ok(connection) = numbered(UART, number as u32) {
                self.free(connection.pad(0));
            }
        }
    }

    pub(crate) fn open_i2c(
        &mut self,
        index: u32,
        scl: u32,
        sda: u32,
        frequency: u32,
    ) -> Result<I2cBus, u32> {
        let connection = numbered(I2C, index)?;
        if !connection.has(0, scl) || !connection.has(1, sda) {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if !matches!(frequency, 100_000 | 400_000) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        self.claim(connection.pad(0))?;
        let number = connection.number();
        // SAFETY: the circuit connects this controller, and it is ours now.
        let mut bus = unsafe { i2c::AnyI2c::new(number, self.clock_hz) };
        bus.set_speed(frequency);
        Ok(I2cBus { bus, number })
    }
    pub(crate) fn release_i2c(&mut self, mut bus: I2cBus) -> Result<(), u32> {
        bus.bus.stop();
        if let Ok(connection) = numbered(I2C, bus.number as u32) {
            self.free(connection.pad(0));
        }
        Ok(())
    }

    pub(crate) fn open_hardware_spi(
        &mut self,
        index: u32,
        sck: u32,
        mosi: u32,
        miso: u32,
    ) -> Result<HardwareSpi, u32> {
        let connection = connections()
            .filter(|c| c.kind() == SPI)
            .nth(index as usize)
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        if !connection.has(0, sck) || !connection.has(1, mosi) || !connection.has(2, miso) {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let pad = connection.pad(0);
        self.claim(pad)?;
        // SAFETY: the circuit has this core, and the claim makes it ours.
        let mut bus = unsafe { fabric::Spi::at(connection.base(), self.core_hz) };
        bus.configure(1_000_000, 0, false);
        Ok(HardwareSpi { bus, pad })
    }
    pub(crate) fn release_hardware_spi(&mut self, spi: HardwareSpi) {
        self.free(spi.pad);
    }

    /// Any `adc` core converts any analog pin, IO7 to IO14.
    pub(crate) fn open_adc(&mut self, pad: u32) -> Result<AnalogPin, u32> {
        if !connections().any(|c| c.kind() == ADC) || !(7..=14).contains(&pad) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        self.claim(pad)?;
        Ok(AnalogPin { pad })
    }
    pub(crate) fn read_adc(&mut self, pin: &mut AnalogPin) -> Result<u32, u32> {
        let connection = connections()
            .find(|c| c.kind() == ADC)
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        let line = connection.number() as u8;
        // SAFETY: the circuit has this core; the FFI guard serializes its use.
        let mut adc = unsafe { fabric::Adc::at(connection.base(), self.core_hz, line) };
        Ok(adc.read(pin.pad as u8 - 7).into())
    }
    pub(crate) fn release_adc(&mut self, pin: AnalogPin) {
        self.free(pin.pad);
    }

    pub(crate) fn open_pwm(&mut self, pad: u32, hz: u32) -> Result<Pwm, u32> {
        let (connection, channel) = connections()
            .find_map(|c| {
                let lanes = match c.kind() {
                    PWM => 1,
                    TIMER => 4,
                    _ => 0,
                };
                Some((c, (0..lanes).find(|&lane| c.pad(lane) == pad)?))
            })
            .ok_or(WEIRD_NOT_SUPPORTED)?;
        self.claim(pad)?;
        // SAFETY: the circuit has this core or timer, which board startup
        // started, and the claim makes this output ours.
        let output = unsafe {
            if connection.kind() == PWM {
                let core = fabric::Pwm::at(connection.base(), self.core_hz);
                PwmOutput::Core(core, self.core_hz)
            } else {
                let timer = timer::AnyTimer::steal(connection.number(), self.clock_hz);
                PwmOutput::Channel(timer, channel)
            }
        };
        let mut pwm = Pwm {
            pad,
            duty: 0,
            output,
        };
        match pwm.set_frequency(hz) {
            Ok(_) => Ok(pwm),
            Err(status) => {
                self.free(pad);
                Err(status)
            }
        }
    }
    pub(crate) fn release_pwm(&mut self, mut pwm: Pwm) {
        match &mut pwm.output {
            PwmOutput::Core(core, _) => core.stop(),
            PwmOutput::Channel(timer, channel) => timer.release(*channel),
        }
        self.free(pwm.pad);
    }

    pub(crate) fn open_can(&mut self, index: u32, bitrate: u32) -> Result<Can, u32> {
        let connection = numbered(CAN, index)?;
        if !(5_000..=1_000_000).contains(&bitrate) {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        self.claim(connection.pad(0))?;
        // SAFETY: the circuit connects the controller, and it is ours now.
        Ok(Can(unsafe { can::Can::new(self.clock_hz, bitrate) }))
    }
    pub(crate) fn release_can(&mut self, _: Can) {
        if let Ok(connection) = numbered(CAN, 0) {
            self.free(connection.pad(0));
        }
    }

    pub(crate) fn watchdog_start(&mut self, _: u32) -> Result<Watchdog, u32> {
        Err(WEIRD_NOT_SUPPORTED)
    }
    pub(crate) fn watchdog_release(&mut self, _: Watchdog) {}
}

pub(crate) struct Can(can::Can);
impl Can {
    pub(crate) fn send(&mut self, frame: &WeirdCanFrame) -> bool {
        self.0.transmit(&can::Frame {
            id: frame.id,
            extended: frame.flags & WEIRD_CAN_EXTENDED != 0,
            remote: frame.flags & WEIRD_CAN_REMOTE != 0,
            len: frame.len as u8,
            data: frame.data,
        })
    }
    pub(crate) fn receive(&mut self) -> Option<WeirdCanFrame> {
        let frame = self.0.receive()?;
        Some(WeirdCanFrame {
            id: frame.id,
            flags: if frame.extended {
                WEIRD_CAN_EXTENDED
            } else {
                0
            } | if frame.remote { WEIRD_CAN_REMOTE } else { 0 },
            len: frame.len.into(),
            data: frame.data,
        })
    }
    pub(crate) fn self_test(&mut self, on: bool) {
        self.0.set_self_test(on);
    }
    /// Receive errors, transmit errors, and whether the controller left the bus.
    pub(crate) fn errors(&self) -> u32 {
        let (receive, transmit) = self.0.errors();
        u32::from(receive) | u32::from(transmit) << 8 | u32::from(self.0.is_bus_off()) << 16
    }
}

pub(crate) enum Watchdog {}
impl Watchdog {
    pub(crate) fn feed(&mut self) {
        match *self {}
    }
}
pub(crate) fn reset() -> Result<(), u32> {
    system::reset()
}
pub(crate) fn reset_flags() -> u32 {
    system::reset_cause().0
}
pub(crate) fn power_sleep() -> Result<(), u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_wake_pad(_: &Pin) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_deep_sleep(_: bool, _: u32, _: Option<(u32, u32)>) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn power_vdd_below(_: u32) -> Result<u32, u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
