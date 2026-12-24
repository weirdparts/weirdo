//! Explicit host conformance backend, never compiled for firmware.
use crate::devices::Devices;
use crate::*;
/// One callback slot per pad ID, matching the D121 encoding.
pub(crate) const IRQ_SLOTS: usize = 160;
pub(crate) struct Watchdog;
impl Watchdog {
    pub(crate) fn feed(&mut self) {}
}
pub(crate) fn reset() -> Result<(), u32> {
    Err(WEIRD_NOT_SUPPORTED)
}
pub(crate) fn reset_flags() -> u32 {
    1
}

/// Interrupts are always enabled on the host fixture; sleep returns at once.
pub(crate) fn power_sleep() -> Result<(), u32> {
    Ok(())
}
pub(crate) fn power_wake_pad(pin: &Pin) -> Result<u32, u32> {
    if pin.mode == WEIRD_OUTPUT {
        return Err(WEIRD_INVALID_ARGUMENT);
    }
    Ok(pin.id)
}
/// The fixture's pin edge arrives first when both sources are requested.
pub(crate) fn power_deep_sleep(
    _standby: bool,
    timeout_ms: u32,
    pin: Option<(u32, u32)>,
) -> Result<u32, u32> {
    Ok(if pin.is_some() {
        WEIRD_WAKE_PIN
    } else if timeout_ms > 0 {
        WEIRD_WAKE_TIMER
    } else {
        return Err(WEIRD_INVALID_ARGUMENT);
    })
}
/// A fixed 3.3 V fixture supply.
pub(crate) fn power_vdd_below(mv: u32) -> Result<u32, u32> {
    if !matches!(mv, 2100 | 2300 | 3000 | 4000) {
        return Err(WEIRD_INVALID_ARGUMENT);
    }
    Ok(u32::from(mv > 3300))
}

pub(crate) struct Console {
    pins: Option<(u32, u32)>,
    bytes: [u8; 8],
    read: usize,
    len: usize,
}
impl Console {
    pub fn read(&mut self) -> Result<Option<u8>, u32> {
        if self.len == 0 {
            return Ok(None);
        }
        let value = self.bytes[self.read];
        self.read = (self.read + 1) % 8;
        self.len -= 1;
        // Fixture fault injection: a damaged byte is consumed like the HAL UART.
        if value == 0xff {
            return Err(WEIRD_IO);
        }
        Ok(Some(value))
    }
    pub fn write(&mut self, byte: u8) -> bool {
        if self.len == 8 {
            return false;
        }
        self.bytes[(self.read + self.len) % 8] = byte;
        self.len += 1;
        true
    }
    pub fn idle(&self) -> bool {
        self.len == 0
    }
}
pub(crate) struct Pin {
    id: u32,
    mode: u32,
    high: bool,
}
impl Pin {
    pub fn read(&mut self) -> bool {
        self.high
    }
    pub fn write(&mut self, high: bool) -> Result<(), u32> {
        if self.mode != WEIRD_OUTPUT {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        self.high = high;
        Ok(())
    }
}

/// Host conformance fixture. PA0/PA1 are reserved; 30 other simulated pads exist.
/// This type is only available with the explicit host-test feature.
pub struct Platform {
    watchdog_claimed: bool,
    taken: u32,
    /// Open op-amps (bits 0-1) and comparators (bits 2-4).
    analog_units: u8,
    time: u64,
    pub(crate) console: Option<Console>,
    pub(crate) storage: Option<Storage>,
    pub(crate) storage_claimed: bool,
    pub(crate) hid: Option<Hid>,
    pub(crate) hid_claimed: bool,
    pub(crate) can_claimed: bool,
    pub(crate) midi: Option<Midi>,
    pub(crate) midi_claimed: bool,
    pub(crate) usbpd: Option<UsbPd>,
    pub(crate) usbpd_claimed: bool,
    displays: Devices<Display>,
    touches: Devices<u32>,
    pioc_claimed: bool,
}
struct Display {
    width: u32,
    height: u32,
    pixels: [u16; 32],
}
impl Platform {
    pub(crate) fn watchdog_start(&mut self, timeout: u32) -> Result<Watchdog, u32> {
        if !(1..=60_000).contains(&timeout) {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if self.watchdog_claimed {
            return Err(WEIRD_BUSY);
        }
        self.watchdog_claimed = true;
        Ok(Watchdog)
    }
    pub(crate) fn watchdog_release(&mut self, _watchdog: Watchdog) {
        self.watchdog_claimed = false;
    }
    pub(crate) fn display_count(&self) -> u32 {
        self.displays.count()
    }
    pub(crate) fn touch_count(&self) -> u32 {
        self.touches.count()
    }
    pub(crate) fn claim_display(&mut self, index: u32) -> Result<(), u32> {
        self.displays.claim(index)
    }
    pub(crate) fn claim_touch(&mut self, index: u32) -> Result<(), u32> {
        self.touches.claim(index)
    }
    pub(crate) fn release_display(&mut self, index: u32) {
        self.displays.release(index);
    }
    pub(crate) fn release_touch(&mut self, index: u32) {
        self.touches.release(index);
    }
    pub(crate) fn touch_poll(&mut self, index: u32) -> Result<WeirdTouchReport, u32> {
        let polls = self.touches.get(index);
        let phase = *polls % 3;
        *polls += 1;
        if phase == 1 {
            return Err(WEIRD_WOULD_BLOCK);
        }
        let mut report = WeirdTouchReport::default();
        if phase == 0 {
            report.count = 1;
            report.contacts[0] = WeirdContact {
                id: index,
                x: index + 1,
                y: 2,
            };
        }
        Ok(report)
    }
    pub(crate) fn display_info(&mut self, index: u32) -> Result<WeirdDisplayInfo, u32> {
        let d = self.displays.get(index);
        Ok(WeirdDisplayInfo {
            status: WEIRD_OK,
            width: d.width,
            height: d.height,
        })
    }
    pub(crate) fn fill_rect(
        &mut self,
        index: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        color: u16,
    ) -> Result<(), u32> {
        let d = self.displays.get(index);
        for row in i64::from(y).max(0)..(i64::from(y) + i64::from(height)).min(i64::from(d.height))
        {
            for col in
                i64::from(x).max(0)..(i64::from(x) + i64::from(width)).min(i64::from(d.width))
            {
                d.pixels[row as usize * d.width as usize + col as usize] = color;
            }
        }
        Ok(())
    }
    pub(crate) fn blit(
        &mut self,
        index: u32,
        x: i32,
        y: i32,
        source: &crate::exports::pixels::Pixels<'_>,
    ) -> Result<(), u32> {
        let d = self.displays.get(index);
        source.copy_to(
            x,
            y,
            &mut d.pixels,
            d.width as usize,
            d.height as usize,
            d.width as usize,
        );
        Ok(())
    }
    pub(crate) fn present(&mut self, _index: u32) -> Result<(), u32> {
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn pixels(&mut self, index: u32) -> &[u16] {
        &self.displays.get(index).pixels
    }
    /// Construct an in-memory fixture, without accessing hardware.
    pub fn new() -> Self {
        let mut displays = Devices::new();
        for width in [4, 8] {
            assert!(
                displays
                    .add(Display {
                        width,
                        height: 4,
                        pixels: [0; 32]
                    })
                    .is_ok()
            );
        }
        let mut touches = Devices::new();
        touches.add(0).unwrap();
        touches.add(0).unwrap();
        Self {
            watchdog_claimed: false,
            storage: Some(Storage {
                bytes: [0xff; 32 * 4096],
            }),
            storage_claimed: false,
            hid: Some(Hid { pending: false }),
            hid_claimed: false,
            can_claimed: false,
            midi: Some(Midi { packet: None }),
            midi_claimed: false,
            usbpd: Some(UsbPd {
                target: 5000,
                events: 1,
            }),
            usbpd_claimed: false,
            taken: 3,
            analog_units: 0,
            time: 0,
            console: Some(Console {
                pins: None,
                bytes: [0; 8],
                read: 0,
                len: 0,
            }),
            displays,
            touches,
            pioc_claimed: false,
        }
    }
    pub(crate) fn open(&mut self, id: u32, mode: u32, initial: u32) -> Result<Pin, u32> {
        if id >= 32 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if self.taken & (1 << id) != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= 1 << id;
        Ok(Pin {
            id,
            mode,
            high: initial != 0 || mode == WEIRD_INPUT_PULL_UP,
        })
    }
    pub(crate) fn release(&mut self, pin: Pin) {
        self.taken &= !(1 << pin.id);
    }
    pub(crate) fn open_uart(
        &mut self,
        index: u32,
        tx: u32,
        rx: u32,
        baud: u32,
    ) -> Result<Console, u32> {
        if index == 0 {
            return Err(WEIRD_BUSY);
        }
        if !(1..=2).contains(&index) || tx != index * 2 || rx != tx + 1 || baud == 0 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let mask = (1 << tx) | (1 << rx);
        if self.taken & mask != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= mask;
        Ok(Console {
            pins: Some((tx, rx)),
            bytes: [0; 8],
            read: 0,
            len: 0,
        })
    }
    pub(crate) fn release_uart(&mut self, uart: Console) {
        let (tx, rx) = uart.pins.unwrap();
        self.taken &= !((1 << tx) | (1 << rx));
    }
    pub(crate) fn now_us(&mut self) -> u64 {
        self.time
    }
    pub(crate) fn delay_us(&mut self, micros: u32) {
        self.time = self.time.wrapping_add(u64::from(micros));
    }
}

/// HID fixture offering the keyboard and gamepad reports. A report stays
/// pending until the next send attempt, which reports WOULD_BLOCK.
pub(crate) struct Hid {
    pending: bool,
}
impl Hid {
    pub(crate) fn reports(&self) -> u32 {
        1 << WEIRD_HID_KEYBOARD | 1 << WEIRD_HID_GAMEPAD
    }
    pub(crate) fn ready(&self) -> bool {
        true
    }
    pub(crate) fn leds(&self) -> u8 {
        2
    }
    pub(crate) fn send(&mut self, id: u8, data: &[u8]) -> Result<(), u32> {
        let len = match u32::from(id) {
            WEIRD_HID_KEYBOARD => 8,
            WEIRD_HID_GAMEPAD => 7,
            _ => return Err(WEIRD_NOT_SUPPORTED),
        };
        if data.len() != len {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        self.pending = !self.pending;
        if self.pending {
            Ok(())
        } else {
            Err(WEIRD_WOULD_BLOCK)
        }
    }
}
/// MIDI fixture: one packet of loopback.
pub(crate) struct Midi {
    packet: Option<[u8; 4]>,
}
impl Midi {
    pub(crate) fn send(&mut self, packet: [u8; 4]) -> Result<(), u32> {
        if self.packet.is_some() {
            return Err(WEIRD_WOULD_BLOCK);
        }
        self.packet = Some(packet);
        Ok(())
    }
    pub(crate) fn receive(&mut self) -> Result<[u8; 4], u32> {
        self.packet.take().ok_or(WEIRD_WOULD_BLOCK)
    }
}
/// USB-PD fixture: a 9 V limit and a 5 V / 3 A contract with one fixed PDO.
pub(crate) struct UsbPd {
    target: u32,
    events: u32,
}
impl UsbPd {
    pub(crate) fn start(&mut self) {}
    pub(crate) fn request(&mut self, mv: u32, _ma: u32) -> u32 {
        self.target = mv.clamp(5000, 9000);
        self.target
    }
    pub(crate) fn status(&mut self) -> WeirdUsbPdStatus {
        WeirdUsbPdStatus {
            status: WEIRD_OK,
            state: WEIRD_USB_PD_READY,
            millivolts: 5000,
            milliamps: 3000,
            source_pdos: 1,
            hard_resets: 0,
            events: core::mem::take(&mut self.events),
            max_millivolts: 9000,
        }
    }
    pub(crate) fn source_pdo(&mut self, index: u32) -> Result<u32, u32> {
        if index == 0 {
            Ok(100 << 10 | 300)
        } else {
            Err(WEIRD_INVALID_ARGUMENT)
        }
    }
}

pub(crate) struct Storage {
    bytes: [u8; 32 * 4096],
}
impl Storage {
    pub(crate) fn block_size(&self) -> u32 {
        WEIRD_STORAGE_BLOCK_SIZE
    }
    pub(crate) fn blocks(&self) -> u32 {
        32
    }
    fn range(&self, offset: u32, len: usize) -> Result<core::ops::Range<usize>, u32> {
        let start = offset as usize;
        let end = start.checked_add(len).ok_or(WEIRD_INVALID_ARGUMENT)?;
        if end > self.bytes.len() {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        Ok(start..end)
    }
    pub(crate) fn read(&mut self, offset: u32, out: &mut [u8]) -> Result<(), u32> {
        let range = self.range(offset, out.len())?;
        out.copy_from_slice(&self.bytes[range]);
        Ok(())
    }
    pub(crate) fn program(&mut self, offset: u32, data: &[u8]) -> Result<(), u32> {
        let range = self.range(offset, data.len())?;
        if self.bytes[range.clone()]
            .iter()
            .zip(data)
            .any(|(old, new)| old & new != *new)
        {
            return Err(WEIRD_IO);
        }
        self.bytes[range].copy_from_slice(data);
        Ok(())
    }
    pub(crate) fn erase(&mut self, block: u32) -> Result<(), u32> {
        if block >= self.blocks() {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let start = block as usize * 4096;
        self.bytes[start..start + 4096].fill(0xff);
        Ok(())
    }
}
impl Default for Platform {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct I2cBus {
    scl: u32,
    sda: u32,
}
impl I2cBus {
    pub(crate) fn probe(&mut self, address: u8) -> Result<(), u32> {
        if address == 0x50 {
            Ok(())
        } else {
            Err(WEIRD_ADDRESS_NACK)
        }
    }
    pub(crate) fn set_frequency(&mut self, hz: u32) -> Result<(), u32> {
        if matches!(hz, 100_000 | 400_000) {
            Ok(())
        } else {
            Err(WEIRD_NOT_SUPPORTED)
        }
    }
    pub(crate) fn segment(
        &mut self,
        address: u8,
        tx: &[u8],
        rx: &mut [u8],
        _stop: bool,
    ) -> Result<(), u32> {
        if address != 0x50 {
            return Err(WEIRD_ADDRESS_NACK);
        }
        for (i, byte) in rx.iter_mut().enumerate() {
            *byte = tx.first().copied().unwrap_or(0).wrapping_add(i as u8);
        }
        Ok(())
    }
    pub(crate) fn cancel(&mut self) -> Result<(), u32> {
        Ok(())
    }
}
impl Platform {
    pub(crate) fn open_i2c(
        &mut self,
        index: u32,
        scl: u32,
        sda: u32,
        frequency: u32,
    ) -> Result<I2cBus, u32> {
        if !matches!(frequency, 100_000 | 400_000) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        if index == 1 {
            return Err(WEIRD_BUSY);
        } // touch owns I2C1 in this fixture
        if index != 0 || scl != 8 || sda != 9 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let mask = (1 << scl) | (1 << sda);
        if self.taken & mask != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= mask;
        Ok(I2cBus { scl, sda })
    }
    pub(crate) fn release_i2c(&mut self, bus: I2cBus) -> Result<(), u32> {
        self.taken &= !((1 << bus.scl) | (1 << bus.sda));
        Ok(())
    }
    /// The same controller and pins as the master; `test_i2c_target` plays
    /// the remote controller.
    pub(crate) fn open_i2c_target(
        &mut self,
        index: u32,
        scl: u32,
        sda: u32,
        _address: u8,
    ) -> Result<I2cTarget, u32> {
        let bus = self.open_i2c(index, scl, sda, 100_000)?;
        Ok(I2cTarget(bus))
    }
    pub(crate) fn release_i2c_target(&mut self, target: I2cTarget) {
        let _ = self.release_i2c(target.0);
    }
}
pub(crate) struct I2cTarget(I2cBus);

pub(crate) struct SoftSpi {
    pins: [u32; 3],
}
impl SoftSpi {
    pub(crate) fn byte(&mut self, value: u8) -> Result<u8, u32> {
        Ok(value)
    }
}
impl Platform {
    pub(crate) fn open_spi(
        &mut self,
        sck: u32,
        mosi: u32,
        miso: u32,
        _baud: u32,
        _mode: u32,
        _lsb: bool,
    ) -> Result<SoftSpi, u32> {
        if sck >= 32 || mosi >= 32 || miso >= 32 || sck == mosi || sck == miso || mosi == miso {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let mask = (1 << sck) | (1 << mosi) | (1 << miso);
        if self.taken & mask != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= mask;
        Ok(SoftSpi {
            pins: [sck, mosi, miso],
        })
    }
    pub(crate) fn release_spi(&mut self, bus: SoftSpi) {
        for pin in bus.pins {
            self.taken &= !(1 << pin);
        }
    }
}

pub(crate) struct HardwareSpi {
    pins: [u32; 3],
}
impl HardwareSpi {
    pub(crate) fn transfer(&mut self, _bytes: &mut [u8]) -> Result<(), u32> {
        Ok(())
    }
    pub(crate) fn configure(&mut self, hz: u32, _mode: u32, _lsb: bool) -> Result<u32, u32> {
        if hz == 0 {
            Err(WEIRD_INVALID_ARGUMENT)
        } else {
            Ok(hz)
        }
    }
}
impl Platform {
    pub(crate) fn open_hardware_spi(
        &mut self,
        index: u32,
        sck: u32,
        mosi: u32,
        miso: u32,
    ) -> Result<HardwareSpi, u32> {
        if index != 1 || [sck, mosi, miso] != [10, 11, 12] {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let mask = (1 << sck) | (1 << mosi) | (1 << miso);
        if self.taken & mask != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= mask;
        Ok(HardwareSpi {
            pins: [sck, mosi, miso],
        })
    }
    pub(crate) fn release_hardware_spi(&mut self, bus: HardwareSpi) {
        for p in bus.pins {
            self.taken &= !(1 << p);
        }
    }
}

/// Loops frames back in self-test mode, and never has a free bus otherwise.
pub(crate) struct Can {
    held: Option<WeirdCanFrame>,
    self_test: bool,
}
impl Can {
    pub(crate) fn send(&mut self, frame: &WeirdCanFrame) -> bool {
        let sent = self.self_test && self.held.is_none();
        if sent {
            self.held = Some(*frame);
        }
        sent
    }
    pub(crate) fn receive(&mut self) -> Option<WeirdCanFrame> {
        self.held.take()
    }
    pub(crate) fn self_test(&mut self, on: bool) {
        self.self_test = on;
    }
    pub(crate) fn errors(&self) -> u32 {
        0
    }
}
impl Platform {
    pub(crate) fn open_can(&mut self, index: u32, bitrate: u32) -> Result<Can, u32> {
        if index != 0 || bitrate < 5_000 {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        if core::mem::replace(&mut self.can_claimed, true) {
            return Err(WEIRD_BUSY);
        }
        Ok(Can {
            held: None,
            self_test: false,
        })
    }
    pub(crate) fn release_can(&mut self, _: Can) {
        self.can_claimed = false;
    }
}

pub(crate) struct AnalogPin(u32);
pub(crate) struct Pwm(u32, u16, u32);
impl Pwm {
    pub(crate) fn frequency(&self) -> u32 {
        self.2
    }
    pub(crate) fn set_frequency(&mut self, hz: u32) -> Result<u32, ()> {
        if hz == 0 || hz > 12_000_000 {
            return Err(());
        }
        self.2 = hz;
        Ok(hz)
    }
}
pub(crate) fn pwm_duty(pwm: &mut Pwm, value: u16) {
    pwm.1 = value;
}
impl Platform {
    pub(crate) fn open_adc(&mut self, pin: u32) -> Result<AnalogPin, u32> {
        if pin > 5 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if self.taken & (1 << pin) != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= 1 << pin;
        Ok(AnalogPin(pin))
    }
    pub(crate) fn read_adc(&mut self, pin: &mut AnalogPin) -> Result<u32, u32> {
        Ok(pin.0 * 512)
    }
    pub(crate) fn release_adc(&mut self, pin: AnalogPin) {
        self.taken &= !(1 << pin.0);
    }
    pub(crate) fn open_pwm(&mut self, pin: u32, hz: u32) -> Result<Pwm, u32> {
        if pin != 20 {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        if hz == 0 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if self.taken & (1 << pin) != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= 1 << pin;
        Ok(Pwm(pin, 0, hz))
    }
    pub(crate) fn release_pwm(&mut self, pwm: Pwm) {
        self.taken &= !(1 << pwm.0);
    }
}

impl Pin {
    pub(crate) fn irq(
        &mut self,
        _trigger: u32,
        callback: Option<crate::irq_callbacks::Callback>,
    ) -> Result<(), u32> {
        if self.mode == WEIRD_OUTPUT {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        crate::irq_callbacks::set(self.id as usize, callback);
        Ok(())
    }
}
pub(crate) fn interrupts_set(enabled: bool) -> u32 {
    use core::cell::Cell;
    static ENABLED: critical_section::Mutex<Cell<bool>> =
        critical_section::Mutex::new(Cell::new(false));
    critical_section::with(|cs| u32::from(ENABLED.borrow(cs).replace(enabled)))
}

/// The PIOC fixture: the cycle-counting simulator runs the loaded program;
/// each reply wait advances it by up to 100k clocks.
pub(crate) struct Pioc {
    pixels: bool,
}
static SIM: critical_section::Mutex<core::cell::RefCell<Option<weird_pioc::sim::Sim>>> =
    critical_section::Mutex::new(core::cell::RefCell::new(None));
fn sim<T>(f: impl FnOnce(&mut weird_pioc::sim::Sim) -> T) -> T {
    critical_section::with(|cs| {
        let mut sim = SIM.borrow_ref_mut(cs);
        f(sim.get_or_insert_with(weird_pioc::sim::Sim::new))
    })
}
const PIOC_RUNNING: u8 = 0b1101;
const PIOC_RESET: u8 = 0b1110;
impl Pioc {
    fn cfg() -> u8 {
        sim(|s| s.peek(weird_pioc::sfr::SYS_CFG))
    }
    pub(crate) fn load(&mut self, code: &[u16]) -> Result<(), u32> {
        self.pixels = false;
        sim(|s| {
            s.host_write(weird_pioc::sfr::SYS_CFG, PIOC_RESET);
            s.load(0, code).map_err(|_| WEIRD_INVALID_ARGUMENT)
        })
    }
    pub(crate) fn start(&mut self) {
        sim(|s| s.host_write(weird_pioc::sfr::SYS_CFG, PIOC_RUNNING));
    }
    pub(crate) fn stop(&mut self) {
        sim(|s| s.host_write(weird_pioc::sfr::SYS_CFG, 0b1100));
    }
    pub(crate) fn reset(&mut self) {
        sim(|s| s.host_write(weird_pioc::sfr::SYS_CFG, PIOC_RESET));
    }
    pub(crate) fn write_sram(&mut self, word: u32, data: &[u16]) -> Result<(), u32> {
        sim(|s| {
            s.load(word as usize, data).map_err(|e| match e {
                weird_pioc::sim::HostError::SramOwnedByPioc => WEIRD_BUSY,
                weird_pioc::sim::HostError::TooLarge => WEIRD_INVALID_ARGUMENT,
            })
        })
    }
    pub(crate) fn write_data(&mut self, index: usize, bytes: &[u8]) {
        sim(|s| {
            for (i, &b) in bytes.iter().enumerate().take(32usize.saturating_sub(index)) {
                s.host_write(weird_pioc::sfr::DATA_REG0 + (index + i) as u8, b);
            }
        })
    }
    pub(crate) fn read_data(&mut self, index: usize, bytes: &mut [u8]) {
        sim(|s| {
            for (i, b) in bytes
                .iter_mut()
                .enumerate()
                .take(32usize.saturating_sub(index))
            {
                *b = s.host_read(weird_pioc::sfr::DATA_REG0 + (index + i) as u8);
            }
        })
    }
    pub(crate) fn send(&mut self, byte: u8) -> Result<(), u32> {
        if Self::cfg() & 0x20 != 0 {
            return Err(WEIRD_WOULD_BLOCK);
        }
        sim(|s| s.host_write(weird_pioc::sfr::CTRL_WR, byte));
        Ok(())
    }
    fn wait_reply(clocks: u64) {
        sim(|s| {
            let _ = s.run_until(clocks, |s| s.peek(weird_pioc::sfr::SYS_CFG) & 0x40 != 0);
        })
    }
    pub(crate) fn receive(&mut self) -> Result<u8, u32> {
        Self::wait_reply(100_000);
        sim(|s| {
            if s.peek(weird_pioc::sfr::SYS_CFG) & 0x40 == 0 {
                return Err(WEIRD_WOULD_BLOCK);
            }
            Ok(s.host_read(weird_pioc::sfr::CTRL_RD))
        })
    }
    pub(crate) fn status(&mut self) -> u32 {
        let cfg = Self::cfg();
        u32::from(cfg >> 7)
            | u32::from(cfg >> 6 & 1) << 1
            | u32::from(cfg >> 5 & 1) << 2
            | u32::from(cfg & 1) << 3
            | u32::from(sim(|s| s.peek(weird_pioc::sfr::PORT_IO))) << 8
    }
    pub(crate) fn neopixel(&mut self, bytes: &[u8]) -> Result<(), u32> {
        use weird_pioc_programs::ws2812;
        if bytes.len() > ws2812::CAPACITY {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if !self.pixels {
            self.load(ws2812::PROGRAM.code)?;
            self.pixels = true;
        }
        self.reset();
        let mut words = [0u16; weird_pioc::PROGRAM_WORDS];
        let n = bytes.len().div_ceil(2);
        ws2812::pack(bytes, &mut words[..n]);
        self.write_sram(ws2812::DATA_WORD.into(), &words[..n])?;
        self.start();
        if bytes.is_empty() {
            return Ok(());
        }
        self.write_data(0, &ws2812::parameters(bytes.len() as u16, 48_000_000, 300));
        self.send(ws2812::CMD_SEND)?;
        Self::wait_reply(80_000_000);
        match self.receive()? {
            0 => Ok(()),
            _ => Err(WEIRD_IO),
        }
    }
}
impl Platform {
    pub(crate) fn open_pioc(&mut self) -> Result<Pioc, u32> {
        if core::mem::replace(&mut self.pioc_claimed, true) {
            return Err(WEIRD_BUSY);
        }
        sim(|s| *s = weird_pioc::sim::Sim::new());
        Ok(Pioc { pixels: false })
    }
    pub(crate) fn release_pioc(&mut self, _pioc: Pioc) {
        self.pioc_claimed = false;
    }
}
/// Fixture op-amp: unit, claimed pad mask.
pub(crate) struct Opamp(u32, u32);
/// Fixture comparator: unit, claimed pad mask, output pad. Output reads low.
pub(crate) struct Comparator(u32, u32, u32);
impl Comparator {
    pub(crate) fn read(&self) -> bool {
        false
    }
    pub(crate) fn irq(
        &mut self,
        trigger: u32,
        callback: Option<crate::irq_callbacks::Callback>,
    ) -> Result<(), u32> {
        if !matches!(trigger, 0 | 1 | 4) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        crate::irq_callbacks::set(self.2 as usize, callback);
        Ok(())
    }
}
/// Fixture touch key: pad and threshold.
pub(crate) struct TouchKey(u32, u32);
impl TouchKey {
    pub(crate) fn configure(&mut self, threshold: u16, _debounce: u8) {
        self.1 = threshold.into();
    }
    pub(crate) fn set_timing(&mut self, _charge: u16, _discharge: u16) {}
}
impl Platform {
    fn claim_analog(&mut self, unit_bit: u8, pads: &[u32]) -> Result<u32, u32> {
        let mut mask = 0;
        for &pad in pads {
            if pad >= 32 || mask & (1 << pad) != 0 {
                return Err(WEIRD_INVALID_ARGUMENT);
            }
            mask |= 1 << pad;
        }
        if self.analog_units & unit_bit != 0 || self.taken & mask != 0 {
            return Err(WEIRD_BUSY);
        }
        self.analog_units |= unit_bit;
        self.taken |= mask;
        Ok(mask)
    }
    pub(crate) fn open_opamp(
        &mut self,
        unit: u32,
        positive: u32,
        negative: u32,
        output: u32,
        gain: u32,
    ) -> Result<Opamp, u32> {
        if !(1..=2).contains(&unit) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let bit = 1 << (unit - 1);
        let mask = if negative == WEIRD_NO_PIN {
            self.claim_analog(bit, &[positive, output])?
        } else if gain == 0 || gain == 16 {
            self.claim_analog(bit, &[positive, negative, output])?
        } else {
            return Err(WEIRD_INVALID_ARGUMENT);
        };
        Ok(Opamp(unit, mask))
    }
    pub(crate) fn read_opamp(&mut self, opamp: &mut Opamp) -> Result<u32, u32> {
        Ok(opamp.0 * 1024)
    }
    pub(crate) fn release_opamp(&mut self, opamp: Opamp) {
        self.analog_units &= !(1 << (opamp.0 - 1));
        self.taken &= !opamp.1;
    }
    pub(crate) fn open_comparator(
        &mut self,
        unit: u32,
        positive: u32,
        negative: u32,
        _hysteresis: bool,
    ) -> Result<Comparator, u32> {
        if !(1..=3).contains(&unit) {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        let output = 24 + unit;
        let mask = self.claim_analog(1 << (unit + 1), &[positive, negative, output])?;
        Ok(Comparator(unit, mask, output))
    }
    pub(crate) fn release_comparator(&mut self, mut comparator: Comparator) {
        let _ = comparator.irq(0, None);
        self.analog_units &= !(1 << (comparator.0 + 1));
        self.taken &= !comparator.1;
    }
    pub(crate) fn open_touchkey(&mut self, pin: u32) -> Result<TouchKey, u32> {
        if pin >= 32 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        if self.taken & (1 << pin) != 0 {
            return Err(WEIRD_BUSY);
        }
        self.taken |= 1 << pin;
        Ok(TouchKey(pin, 80))
    }
    pub(crate) fn read_touchkey(&mut self, key: &mut TouchKey) -> Result<u32, u32> {
        Ok(2000 + key.0)
    }
    pub(crate) fn calibrate_touchkey(&mut self, key: &mut TouchKey) -> Result<u32, u32> {
        Ok(16 | (2000 + key.0) << 16)
    }
    pub(crate) fn touchkey_touched(&mut self, _key: &mut TouchKey) -> Result<u32, u32> {
        Ok(0)
    }
    pub(crate) fn release_touchkey(&mut self, key: TouchKey) {
        self.taken &= !(1 << key.0);
    }
}
