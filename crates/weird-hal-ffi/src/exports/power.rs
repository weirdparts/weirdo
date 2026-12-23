use super::*;

/// Sleep until the next interrupt. Peripherals, the console and the monotonic
/// clock keep running. BUSY while interrupts are masked (it would never wake).
#[unsafe(no_mangle)]
pub extern "C" fn weird_power_sleep() -> u32 {
    with(|_| crate::backend::power_sleep())
        .err()
        .unwrap_or(WEIRD_OK)
}

/// Stop the clocks until a wake source fires. mode is WEIRD_POWER_STOP or
/// WEIRD_POWER_STANDBY. timeout_ms (0: none) wakes on the chip's low-power
/// timer; pin (0: none) is an open input handle, woken by trigger falling=0,
/// rising=1 or change=4. At least one source is required. Value is a
/// WEIRD_WAKE_* mask. The monotonic clock does not advance while asleep.
/// CH32X035: the USB console detaches and re-enumerates afterwards; BUSY if a
/// running watchdog would expire first or the pin's EXTI line belongs to
/// another port. Unsupported backends return NOT_SUPPORTED.
#[unsafe(no_mangle)]
pub extern "C" fn weird_power_deep_sleep(
    mode: u32,
    timeout_ms: u32,
    pin: u32,
    trigger: u32,
) -> WeirdResult {
    if mode > WEIRD_POWER_STANDBY || !matches!(trigger, 0 | 1 | 4) {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    result(with(|s| {
        let wake_pin = if pin == 0 {
            None
        } else {
            match s.handles.get(pin)? {
                Resource::Pin(p) => Some((crate::backend::power_wake_pad(p)?, trigger)),
                _ => return Err(WEIRD_INVALID_HANDLE),
            }
        };
        if timeout_ms == 0 && wake_pin.is_none() {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        crate::backend::power_deep_sleep(mode == WEIRD_POWER_STANDBY, timeout_ms, wake_pin)
    }))
}

/// Whether the supply is below millivolts: 2100, 2300, 3000 or 4000 on
/// CH32X035 (the PVD thresholds). Value is 1 when below, 0 otherwise.
#[unsafe(no_mangle)]
pub extern "C" fn weird_power_vdd_below(millivolts: u32) -> WeirdResult {
    result(with(|_| crate::backend::power_vdd_below(millivolts)))
}
