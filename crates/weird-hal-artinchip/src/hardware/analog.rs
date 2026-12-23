//! D121 single-shot 12-bit ADC and owned PWM outputs.
//! Register definitions: ArtInChip Luban-Lite 77fbe30d, GPAI v1.1/PWM v1.1.
use super::{
    gpio::{Pin, Port},
    mmio, timer,
};
const GPAI: usize = 0x1925_1000;
const PWM: usize = 0x1924_0000;
/// Analog configuration/conversion error.
#[derive(Debug, Clone, Copy)]
pub enum Error {
    /// Unsupported pad or frequency.
    Configuration,
    /// Conversion did not finish within 100 ms.
    Timeout,
    /// Unsupported hardware revision or FIFO error.
    Hardware,
}
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for Error {}
/// Exclusive ADCIM/GPAI ownership. No temperature/resistive-touch driver may
/// change ADCIM while this owner exists.
#[derive(Debug)]
pub struct AdcInstance {
    _private: (),
}
impl AdcInstance {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }
}
/// One-shot ADC controller. Reference is the chip's LDO25, nominally 2.5 V.
pub struct Adc {
    _instance: AdcInstance,
    initialized: bool,
}
/// Pad configured for analog conversion, PA0..PA5.
pub struct AnalogPin(Pin);
impl AnalogPin {
    /// Claim an analog route; invalid pads are returned unchanged.
    pub fn new(pin: Pin) -> Result<Self, Pin> {
        if pin.id().port() != Port::A || pin.id().number() > 5 {
            return Err(pin);
        }
        Ok(Self(pin.alternate(2)))
    }
    /// Return the pad as floating input.
    pub fn free(self) -> Pin {
        self.0.into_floating()
    }
}
// Shared PLL_INT1 is read only. Each driver owns its module gate/divider.
fn module_clock(offset: usize, max_hz: u32) -> Result<u32, Error> {
    let pll = mmio::read(mmio::CMU + 4);
    if pll & 0x0015_0000 != 0x0015_0000 {
        return Err(Error::Configuration);
    }
    let source = crate::calculations::pll_rate(pll, 24_000_000);
    let divider = source.div_ceil(max_hz).max(1);
    if divider > 32 {
        return Err(Error::Configuration);
    }
    mmio::write(mmio::CMU + offset, 0x1000 | (divider - 1));
    timer::delay_us(10);
    mmio::write(mmio::CMU + offset, 0x3100 | (divider - 1));
    timer::delay_us(10);
    Ok(source / divider)
}
impl Adc {
    /// Retain exclusive ownership. Hardware is initialized lazily on first read.
    pub fn new(instance: AdcInstance) -> Self {
        Self {
            _instance: instance,
            initialized: false,
        }
    }
    /// Return an unscaled 12-bit sample. Acquisition and cleanup are bounded.
    pub fn read(&mut self, pin: &mut AnalogPin) -> Result<u16, Error> {
        if !self.initialized {
            module_clock(0x9a0, 48_000_000)?;
            mmio::enable_clock(0x9a4, false);
            if !matches!(mmio::read(GPAI + 0xffc), 0x100 | 0x101) {
                return Err(Error::Hardware);
            }
            mmio::write(GPAI, 1);
            mmio::write(GPAI + 4, 0);
            self.initialized = true;
        }
        let channel = u32::from(pin.0.id().number());
        let base = GPAI + 0x100 + channel as usize * 0x40;
        mmio::write(base + 0x20, 0x101); // flush, one-sample FIFO threshold
        mmio::write(base + 4, 0xffff_0000); // clear latched flags, no interrupts
        mmio::write(GPAI, 1 | (1 << (8 + channel)));
        mmio::write(base, (3 << 24) | 1); // eight-point acquisition, one shot
        let start = timer::now();
        let result = loop {
            let fifo = mmio::read(base + 0x20);
            if fifo & (3 << 17) != 0 {
                break Err(Error::Hardware);
            }
            if fifo >> 24 & 0x7f != 0 {
                break Ok((mmio::read(base + 0x24) & 0xfff) as u16);
            }
            if timer::now().wrapping_sub(start) >= 400_000 {
                break Err(Error::Timeout);
            }
        };
        mmio::write(base, 0);
        mmio::write(GPAI, 1);
        mmio::write(base + 4, 0xffff_0000);
        result
    }
}
/// Exclusive PWM module before splitting it into its two independent counters.
#[derive(Debug)]
pub struct PwmInstance {
    _private: (),
}
impl PwmInstance {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }
    /// Initialize the module and create exclusive counter owners. Each counter
    /// exposes one selected A or B output; complementary outputs are not exposed.
    pub fn split(self) -> Result<[PwmChannel; 2], (Error, Self)> {
        let hz = match module_clock(0x990, 24_000_000) {
            Ok(hz) => hz,
            Err(e) => return Err((e, self)),
        };
        mmio::write(PWM + 4, 0);
        mmio::write(PWM + 0xc, 0);
        mmio::write(PWM + 8, 3);
        mmio::write(PWM, 1);
        Ok(core::array::from_fn(|n| PwmChannel { index: n as u8, hz }))
    }
}
/// Exclusive PWM counter. A and B share this owner and cannot conflict.
#[derive(Debug)]
pub struct PwmChannel {
    index: u8,
    hz: u32,
}
/// Owned PWM counter and one output pad. Implements embedded-hal SetDutyCycle.
pub struct Pwm {
    channel: PwmChannel,
    pin: Pin,
    period: u16,
    divider: u16,
    duty: u16,
    output_b: bool,
}
/// Return (counter, B output, mux) for a documented D121 PWM pad.
pub fn pwm_route(id: super::gpio::PinId) -> Option<(u8, bool, u8)> {
    use Port::*;
    match (id.port(), id.number()) {
        (C, 4) => Some((0, false, 3)),
        (C, 5) => Some((0, true, 3)),
        (C, 6) => Some((1, false, 3)),
        (C, 7) => Some((1, true, 3)),
        (D, 6) => Some((0, false, 4)),
        (D, 7) => Some((0, true, 4)),
        (D, 8) => Some((1, false, 4)),
        (D, 25) => Some((0, true, 6)),
        (D, 26) => Some((1, false, 6)),
        (D, 27) => Some((1, true, 6)),
        (E, 12) => Some((1, true, 3)),
        (E, 13) => Some((0, false, 3)),
        _ => None,
    }
}
impl PwmChannel {
    /// Configure an output at the requested frequency, initially inactive.
    pub fn output(self, pin: Pin, hz: u32) -> Result<Pwm, (Error, Self, Pin)> {
        let Some((channel, output_b, mux)) = pwm_route(pin.id()) else {
            return Err((Error::Configuration, self, pin));
        };
        if channel != self.index || hz == 0 || hz > self.hz / 2 {
            return Err((Error::Configuration, self, pin));
        }
        let Some((divider, period)) = crate::calculations::pwm_timing(self.hz, hz) else {
            return Err((Error::Configuration, self, pin));
        };
        let base = PWM + 0x300 + self.index as usize * 0x100;
        mmio::write(base, u32::from(divider - 1) << 16);
        mmio::write(base + 0x10, 0);
        mmio::write(base + 0x14, u32::from(period) - 1);
        mmio::write(base + 0x18, 0xa);
        // Counter zero sets high; compare-up clears. Force low until first duty.
        mmio::write(base + 0x28, 2 | (1 << 4));
        mmio::write(base + 0x2c, 2 | (1 << 8));
        mmio::write(base + 0x34, if output_b { 1 << 2 } else { 1 });
        let pin = pin.alternate(mux);
        critical_section::with(|_| mmio::write(PWM + 4, mmio::read(PWM + 4) | (1 << self.index)));
        Ok(Pwm {
            channel: self,
            pin,
            period,
            divider,
            duty: 0,
            output_b,
        })
    }
}
impl Pwm {
    /// Achieved frequency, rounded to the nearest whole Hz (at least one).
    pub fn frequency(&self) -> u32 {
        let ticks = u32::from(self.divider) * u32::from(self.period);
        ((u64::from(self.channel.hz) + u64::from(ticks / 2)) / u64::from(ticks)).max(1) as u32
    }
    /// Reconfigure this exclusive counter, preserving normalized duty. Invalid
    /// rates leave the running waveform unchanged. The update restarts a period.
    pub fn set_frequency(&mut self, hz: u32) -> Result<u32, Error> {
        let (divider, period) =
            crate::calculations::pwm_timing(self.channel.hz, hz).ok_or(Error::Configuration)?;
        let base = PWM + 0x300 + self.channel.index as usize * 0x100;
        critical_section::with(|_| {
            mmio::write(PWM + 4, mmio::read(PWM + 4) & !(1 << self.channel.index));
            mmio::write(base, u32::from(divider - 1) << 16);
            mmio::write(base + 0x10, 0);
            mmio::write(base + 0x14, u32::from(period) - 1);
            self.divider = divider;
            self.period = period;
            let _ = embedded_hal::pwm::SetDutyCycle::set_duty_cycle(self, self.duty);
            mmio::write(PWM + 4, mmio::read(PWM + 4) | (1 << self.channel.index));
        });
        Ok(self.frequency())
    }
    /// Stop this counter before releasing its pin and token.
    pub fn free(self) -> (PwmChannel, Pin) {
        critical_section::with(|_| {
            mmio::write(PWM + 4, mmio::read(PWM + 4) & !(1 << self.channel.index))
        });
        (self.channel, self.pin.into_floating())
    }
}
impl embedded_hal::pwm::ErrorType for Pwm {
    type Error = core::convert::Infallible;
}
impl embedded_hal::pwm::SetDutyCycle for Pwm {
    fn max_duty_cycle(&self) -> u16 {
        u16::MAX
    }
    fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Self::Error> {
        self.duty = duty;
        let base = PWM + 0x300 + self.channel.index as usize * 0x100;
        let forced = if duty == 0 {
            1
        } else if duty == u16::MAX {
            2
        } else {
            0
        };
        mmio::write(
            base + if self.output_b { 0x24 } else { 0x20 },
            (u32::from(duty) * u32::from(self.period)) / 65535,
        );
        mmio::write(base + 0x34, forced << if self.output_b { 2 } else { 0 });
        Ok(())
    }
}
