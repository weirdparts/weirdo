use super::Platform;
use crate::*;
pub(crate) use analog::{AnalogPin, Pwm};
use weird_hal::{
    chip::{analog, gpio},
    embedded_hal::pwm::SetDutyCycle,
};
fn id(value: u32) -> Option<gpio::PinId> {
    let port = match value / 32 {
        0 => gpio::Port::A,
        1 => gpio::Port::B,
        2 => gpio::Port::C,
        3 => gpio::Port::D,
        4 => gpio::Port::E,
        _ => return None,
    };
    gpio::PinId::new(port, (value % 32) as u8)
}
impl Platform {
    /// Install analog controllers. No pad or clock is changed until first use.
    pub fn add_analog(
        &mut self,
        adc: analog::AdcInstance,
        pwm: analog::PwmInstance,
    ) -> Result<(), (analog::AdcInstance, analog::PwmInstance)> {
        if self.adc.is_some()
            || self.pwm_instance.is_some()
            || self.pwm_channels.iter().any(Option::is_some)
        {
            return Err((adc, pwm));
        }
        self.adc = Some(analog::Adc::new(adc));
        self.pwm_instance = Some(pwm);
        Ok(())
    }
    pub(crate) fn open_adc(&mut self, value: u32) -> Result<AnalogPin, u32> {
        if self.adc.is_none() {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        if value > 5 {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let pin = self
            .pins
            .take_id(id(value).ok_or(WEIRD_INVALID_ARGUMENT)?)
            .ok_or(WEIRD_BUSY)?;
        analog::AnalogPin::new(pin).map_err(|pin| {
            self.pins.release(pin);
            WEIRD_INVALID_ARGUMENT
        })
    }
    pub(crate) fn read_adc(&mut self, pin: &mut AnalogPin) -> Result<u32, u32> {
        self.adc
            .as_mut()
            .ok_or(WEIRD_NOT_SUPPORTED)?
            .read(pin)
            .map(u32::from)
            .map_err(|e| match e {
                analog::Error::Timeout => WEIRD_TIMEOUT,
                _ => WEIRD_IO,
            })
    }
    pub(crate) fn release_adc(&mut self, pin: AnalogPin) {
        self.pins.release(pin.free());
    }
    pub(crate) fn open_pwm(&mut self, value: u32, hz: u32) -> Result<Pwm, u32> {
        let id = id(value).ok_or(WEIRD_INVALID_ARGUMENT)?;
        let (index, _, _) = analog::pwm_route(id).ok_or(WEIRD_NOT_SUPPORTED)?;
        if let Some(instance) = self.pwm_instance.take() {
            match instance.split() {
                Ok(channels) => self.pwm_channels = channels.map(Some),
                Err((_, instance)) => {
                    self.pwm_instance = Some(instance);
                    return Err(WEIRD_IO);
                }
            }
        }
        let slot = &mut self.pwm_channels[index as usize];
        let token = slot.take().ok_or(WEIRD_BUSY)?;
        let Some(pin) = self.pins.take_id(id) else {
            *slot = Some(token);
            return Err(WEIRD_BUSY);
        };
        token.output(pin, hz).map_err(|(_, token, pin)| {
            *slot = Some(token);
            self.pins.release(pin);
            WEIRD_INVALID_ARGUMENT
        })
    }
    pub(crate) fn release_pwm(&mut self, pwm: Pwm) {
        let (token, pin) = pwm.free();
        let (index, _, _) = analog::pwm_route(pin.id()).unwrap();
        self.pwm_channels[index as usize] = Some(token);
        self.pins.release(pin);
    }
}
pub(crate) fn duty(pwm: &mut Pwm, value: u16) {
    pwm.set_duty_cycle(value).unwrap();
}
