use super::hal;
use hal::{{
    chip::{{gpio, i2c, timer}},
    embedded_hal::digital::OutputPin,
}};

pub const ADDRESS: u8 = {address};
pub const WIDTH: u16 = {width};
pub const HEIGHT: u16 = {height};

pub struct Touch {{
    pub bus: i2c::I2c<{bus}>,
    pub interrupt: gpio::Input,
    _reset: gpio::Input,
}}
impl Touch {{
    /// Transfer the initialized bus and both control-pad owners to an adapter.
    pub fn into_parts(self) -> (i2c::I2c<{bus}>, [gpio::Input; 2]) {{
        (self.bus, [self.interrupt, self._reset])
    }}
}}

/// One-shot setup. Failure can consume resources; use `try_take` to retry.
pub fn take(
    instance: i2c::Instance<{bus}>,
    pins: &mut gpio::Pins,
) -> Option<Result<Touch, i2c::Error>> {{
    let scl = pins.take({scl})?;
    let sda = pins.take({sda})?;
    let reset = pins.take({reset})?;
    let interrupt = pins.take({interrupt})?;
    Some(i2c::I2c::new(instance, scl, sda).map(|bus| reset_device(bus, reset, interrupt)))
}}

/// Reserve all pads together and return the controller on configuration failure.
pub fn try_take(
    instance: i2c::Instance<{bus}>,
    pins: &mut gpio::Pins,
) -> Result<Touch, (i2c::Error, i2c::Instance<{bus}>)> {{
    let Some([scl, sda, reset, interrupt]) = pins.take_many([
        ({scl}), ({sda}), ({reset}), ({interrupt}),
    ]) else {{ return Err((i2c::Error::InvalidPins, instance)); }};
    let bus = match i2c::I2c::try_new(instance, scl, sda) {{
        Ok(bus) => bus,
        Err((error, instance, scl, sda)) => {{
            for pin in [scl, sda, reset, interrupt] {{ pins.release(pin); }}
            return Err((error, instance));
        }}
    }};
    Ok(reset_device(bus, reset, interrupt))
}}

fn reset_device(bus: i2c::I2c<{bus}>, reset: gpio::Pin, interrupt: gpio::Pin) -> Touch {{
    use gpio::{{Level, Pull}};
    let mut reset = reset.into_output(Level::Low);
    timer::delay_us(10_000);
    let interrupt = interrupt.into_output(Level::{address_level});
    timer::delay_us(2_000);
    reset.set_high().unwrap();
    timer::delay_us(5_000);
    let reset = reset.into_input(Pull::Up);
    timer::delay_us(50_000);
    Touch {{
        bus,
        interrupt: interrupt.into_input(Pull::Up),
        _reset: reset,
    }}
}}
