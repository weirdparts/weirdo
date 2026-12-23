//! Op-amps, comparators and touch keys. CH32X035 only; other backends return
//! WEIRD_NOT_SUPPORTED. These are additive exports of ABI revision 7.
use super::*;

#[cfg(all(
    feature = "analog-front",
    any(feature = "d121bav", feature = "d121bbv")
))]
compile_error!("`analog-front` is only implemented for CH32X035");

/// Open op-amp `unit` (1 or 2) with non-inverting input `positive` and output
/// `output`. gain=0: `negative` is an inverting-input pad (external feedback,
/// a follower when wired to the output, or an open-loop comparator).
/// gain=4/8/16/32: internal PGA with `negative` = WEIRD_NO_PIN; gain=16 with
/// `negative` = PA1 returns the PGA ladder to PA1 instead of ground. Pads are
/// claimed until close. CH32X035: OPA1 P PB0/PB8/PB4, N PA6/PB6/PA1, OUT
/// PA3/PB5; OPA2 P PA7/PB3/PB7, N PA5/PB1/PA1, OUT PA4/PA2.
#[unsafe(no_mangle)]
pub extern "C" fn weird_opamp_open(
    unit: u32,
    positive: u32,
    negative: u32,
    output: u32,
    gain: u32,
) -> WeirdResult {
    if !matches!(gain, 0 | 4 | 8 | 16 | 32) || (gain == 0 && negative == WEIRD_NO_PIN) {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = (unit, positive, output);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let opamp = s
            .platform
            .open_opamp(unit, positive, negative, output, gain)?;
        s.handles.insert(h, Resource::Opamp(opamp));
        Ok(h)
    }))
}

/// Sample the op-amp output with ADC1: a raw 12-bit value referenced to VDD.
/// NOT_SUPPORTED when the output pad has no ADC channel (PB5).
#[unsafe(no_mangle)]
pub extern "C" fn weird_opamp_read(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| {
        let Resource::Opamp(opamp) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        s.platform.read_opamp(opamp)
    }))
}

/// Open comparator `unit` (1..=3) on input pads `positive` and `negative`,
/// with hysteresis 0 or 1. Its fixed output pad is claimed too and driven high
/// while positive is above negative. CH32X035: CMP1 P PA0, N PA23/PC3, out
/// PA1; CMP2 P PA12/PA11, N PA22/PC3, out PB2; CMP3 P PA13/PA14, N PA2/PC3,
/// out PB3. The hardware has no output-polarity setting.
#[unsafe(no_mangle)]
pub extern "C" fn weird_comparator_open(
    unit: u32,
    positive: u32,
    negative: u32,
    hysteresis: u32,
) -> WeirdResult {
    if hysteresis > 1 {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = (unit, positive, negative);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let comparator = s
            .platform
            .open_comparator(unit, positive, negative, hysteresis != 0)?;
        s.handles.insert(h, Resource::Comparator(comparator));
        Ok(h)
    }))
}

/// Read the comparator output: 1 while positive is above negative.
#[unsafe(no_mangle)]
pub extern "C" fn weird_comparator_read(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| match s.handles.get(handle)? {
        Resource::Comparator(c) => Ok(u32::from(c.read())),
        _ => Err(WEIRD_INVALID_HANDLE),
    }))
}

/// Install or detach an output-edge ISR callback, with the trigger values
/// of weird_gpio_irq (falling=0, rising=1, change=4; level triggers are
/// NOT_SUPPORTED). Rising means positive crossed above negative. The output
/// pad's EXTI line is shared with same-numbered pads of other ports.
/// # Safety
/// As for weird_gpio_irq.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_comparator_irq(
    handle: u32,
    trigger: u32,
    callback: Option<unsafe extern "C" fn(usize)>,
    context: usize,
) -> u32 {
    if trigger > 4 {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(all(feature = "analog-front", feature = "irq")))]
    {
        let _ = (handle, callback, context);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(all(feature = "analog-front", feature = "irq"))]
    with(|s| {
        let Resource::Comparator(comparator) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        comparator.irq(
            trigger,
            callback.map(|function| crate::irq_callbacks::Callback { function, context }),
        )
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Claim a touch-key pad (an ADC pad) for capacitive sensing on ADC1. The
/// charge time is calibrated at once (as weird_touchkey_calibrate), so keep
/// the pad untouched; if calibration fails, WCH's example timing is kept.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touchkey_open(pin: u32) -> WeirdResult {
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = pin;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let key = s.platform.open_touchkey(pin)?;
        s.handles.insert(h, Resource::TouchKey(key));
        Ok(h)
    }))
}

/// One raw touch measurement (12-bit). A touch usually lowers it.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touchkey_read(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| {
        let Resource::TouchKey(key) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        s.platform.read_touchkey(key)
    }))
}

/// Take one measurement and update the debounce filter; value is 1 while
/// touched. The first sample after open or configure seeds the baseline, so
/// take it untouched. Call regularly, for example every 10 ms.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touchkey_touched(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| {
        let Resource::TouchKey(key) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        s.platform.touchkey_touched(key)
    }))
}

/// Recalibrate with the pad untouched: pick the charge time whose reading is
/// nearest 60% of full scale, accepting 25-85%, and reset the baseline.
/// value = charge time | untouched reading << 16. WEIRD_IO when no charge
/// time reaches that range; the previous timing is kept.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touchkey_calibrate(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "analog-front")]
    result(with(|s| {
        let Resource::TouchKey(key) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        s.platform.calibrate_touchkey(key)
    }))
}

/// Use fixed charge and discharge times (1..=65535 ADC clock cycles each)
/// instead of the calibrated ones, and reset the baseline.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touchkey_set_timing(handle: u32, charge: u32, discharge: u32) -> u32 {
    if !(1..=0xffff).contains(&charge) || !(1..=0xffff).contains(&discharge) {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "analog-front")]
    with(|s| {
        let Resource::TouchKey(key) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        key.set_timing(charge as u16, discharge as u16);
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Set the touch threshold (raw counts from the baseline, 1..=65535) and the
/// number of agreeing samples (1..=255), and reset the baseline.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touchkey_configure(handle: u32, threshold: u32, debounce: u32) -> u32 {
    if !(1..=0xffff).contains(&threshold) || !(1..=255).contains(&debounce) {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "analog-front"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "analog-front")]
    with(|s| {
        let Resource::TouchKey(key) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        key.configure(threshold as u16, debounce as u8);
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Called from the single host test that owns the installed fixture.
#[cfg(all(test, feature = "host-test"))]
pub(super) mod tests {
    use super::*;
    pub(in crate::exports) fn analog_front_handles_are_kind_checked() {
        assert_eq!(weird_release_all(), WEIRD_OK);
        assert_eq!(
            weird_opamp_open(1, 2, WEIRD_NO_PIN, 3, 0).status,
            WEIRD_INVALID_ARGUMENT
        );
        assert_eq!(
            weird_opamp_open(1, 2, 4, 3, 5).status,
            WEIRD_INVALID_ARGUMENT
        );
        let amp = weird_opamp_open(1, 2, WEIRD_NO_PIN, 3, 4);
        assert_eq!(amp.status, WEIRD_OK);
        assert_eq!(weird_opamp_open(1, 4, 5, 6, 0).status, WEIRD_BUSY);
        assert_eq!(weird_opamp_open(3, 4, 5, 6, 0).status, WEIRD_NOT_SUPPORTED);
        assert_eq!(weird_gpio_open(2, WEIRD_INPUT, 0).status, WEIRD_BUSY);
        assert_eq!(weird_opamp_read(amp.value).status, WEIRD_OK);
        let cmp = weird_comparator_open(1, 8, 9, 1);
        assert_eq!(cmp.status, WEIRD_OK);
        assert_eq!(
            weird_comparator_open(1, 10, 11, 2).status,
            WEIRD_INVALID_ARGUMENT
        );
        assert_eq!(weird_comparator_read(cmp.value).value, 0);
        assert_eq!(
            weird_comparator_read(amp.value).status,
            WEIRD_INVALID_HANDLE
        );
        assert_eq!(weird_opamp_read(cmp.value).status, WEIRD_INVALID_HANDLE);
        // SAFETY: no callback is installed.
        unsafe {
            assert_eq!(
                weird_comparator_irq(cmp.value, 2, None, 0),
                WEIRD_NOT_SUPPORTED
            );
            assert_eq!(
                weird_comparator_irq(cmp.value, 5, None, 0),
                WEIRD_INVALID_ARGUMENT
            );
            assert_eq!(weird_comparator_irq(cmp.value, 4, None, 0), WEIRD_OK);
        }
        let key = weird_touchkey_open(12);
        assert_eq!(key.status, WEIRD_OK);
        assert_eq!(
            weird_touchkey_configure(key.value, 0, 1),
            WEIRD_INVALID_ARGUMENT
        );
        assert_eq!(weird_touchkey_configure(key.value, 50, 1), WEIRD_OK);
        assert_eq!(weird_touchkey_touched(key.value).value, 0);
        assert_eq!(weird_touchkey_calibrate(key.value).value & 0xffff, 16);
        assert_eq!(
            weird_touchkey_calibrate(amp.value).status,
            WEIRD_INVALID_HANDLE
        );
        assert_eq!(
            weird_touchkey_set_timing(key.value, 0, 8),
            WEIRD_INVALID_ARGUMENT
        );
        assert_eq!(weird_touchkey_set_timing(key.value, 24, 8), WEIRD_OK);
        assert_eq!(weird_touchkey_read(key.value).status, WEIRD_OK);
        assert_eq!(
            weird_touchkey_touched(amp.value).status,
            WEIRD_INVALID_HANDLE
        );
        assert_eq!(weird_close(amp.value), WEIRD_OK);
        assert_eq!(weird_opamp_read(amp.value).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_gpio_open(2, WEIRD_INPUT, 0).status, WEIRD_OK);
        assert_eq!(weird_release_all(), WEIRD_OK);
        assert_eq!(weird_touchkey_read(key.value).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_comparator_open(1, 8, 9, 0).status, WEIRD_OK);
        assert_eq!(weird_release_all(), WEIRD_OK);
    }
}
