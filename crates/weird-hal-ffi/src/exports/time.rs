use super::*;

/// Claim/start the watchdog. Dropping/closing the handle does NOT stop it.
/// Reopen after a VM soft reset and resume feeding, or a chip reset will occur.
#[unsafe(no_mangle)]
pub extern "C" fn weird_watchdog_open(timeout_ms: u32) -> WeirdResult {
    result(with(|s| {
        let handle = s.handles.vacant()?;
        let watchdog = s.platform.watchdog_start(timeout_ms)?;
        s.handles.insert(handle, Resource::Watchdog(watchdog));
        Ok(handle)
    }))
}
/// Feed the watchdog owned by this handle.
#[unsafe(no_mangle)]
pub extern "C" fn weird_watchdog_feed(handle: u32) -> u32 {
    with(|s| match s.handles.get(handle)? {
        Resource::Watchdog(w) => {
            w.feed();
            Ok(())
        }
        _ => Err(WEIRD_INVALID_HANDLE),
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
/// Request a chip reset. Flush filesystem writes first. Success never returns.
#[unsafe(no_mangle)]
pub extern "C" fn weird_reset() -> u32 {
    with(|_| backend::reset()).err().unwrap_or(WEIRD_OK)
}
/// Read raw chip reset flags without clearing them. D121 WRI bit definitions
/// are hardware-specific; this is not an invented portable reset-cause enum.
#[unsafe(no_mangle)]
pub extern "C" fn weird_reset_flags() -> WeirdResult {
    result(with(|_| Ok(backend::reset_flags())))
}

/// Read the platform monotonic clock. No clock or interrupt owner is created.
#[unsafe(no_mangle)]
pub extern "C" fn weird_time_now() -> WeirdTime {
    match with(|s| Ok(s.platform.now_us())) {
        Ok(micros) => WeirdTime {
            status: WEIRD_OK,
            reserved: 0,
            micros,
        },
        Err(status) => WeirdTime {
            status,
            reserved: 0,
            micros: 0,
        },
    }
}

/// Busy-wait for a hardware setup delay in microseconds. This is deliberately
/// blocking; event loops should poll weird_time_now instead. Interrupts are not
/// masked, but recursive calls return WEIRD_BUSY while this call owns the state.
#[unsafe(no_mangle)]
pub extern "C" fn weird_delay_us(micros: u32) -> u32 {
    with(|s| {
        s.platform.delay_us(micros);
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
