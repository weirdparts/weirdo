use super::*;
/// Get the achieved PWM frequency in whole Hz, without changing ownership.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_pwm")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_pwm_frequency(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "analog"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog")]
    result(with(|s| {
        let Resource::Pwm(pwm) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        Ok(pwm.frequency())
    }))
}
/// Set frequency while retaining the pin/counter and normalized duty. Returns
/// achieved Hz. Invalid rates preserve the prior configuration.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_pwm")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_pwm_set_frequency(handle: u32, hz: u32) -> WeirdResult {
    #[cfg(not(feature = "analog"))]
    {
        let _ = (handle, hz);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog")]
    result(with(|s| {
        let Resource::Pwm(pwm) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        pwm.set_frequency(hz).map_err(|_| WEIRD_INVALID_ARGUMENT)
    }))
}
/// Own an ADC input pad. D121 supports PA0..PA5, with nominal 2.5 V reference.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_adc")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_adc_open(pin: u32) -> WeirdResult {
    #[cfg(not(feature = "analog"))]
    {
        let _ = pin;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let pin = s.platform.open_adc(pin)?;
        s.handles.insert(h, Resource::Adc(pin));
        Ok(h)
    }))
}
/// Perform one bounded conversion, returning a raw 12-bit sample on D121.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_adc")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_adc_read(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "analog"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog")]
    result(with(|s| {
        let Resource::Adc(pin) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        s.platform.read_adc(pin)
    }))
}
/// Own a PWM output and its shared counter. Frequency is Hz. One A/B output per
/// counter is supported; opening its complementary output concurrently is BUSY.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_pwm")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_pwm_open(pin: u32, hz: u32) -> WeirdResult {
    if hz == 0 {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(feature = "analog"))]
    {
        let _ = pin;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let pwm = s.platform.open_pwm(pin, hz)?;
        s.handles.insert(h, Resource::Pwm(pwm));
        Ok(h)
    }))
}
/// Set normalized 16-bit duty: 0 is constant low and 65535 is constant high.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_pwm")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_pwm_write(handle: u32, value: u32) -> u32 {
    if value > 65535 {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "analog"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "analog")]
    with(|s| {
        let Resource::Pwm(pwm) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        crate::backend::pwm_duty(pwm, value as u16);
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
