use super::*;

/// Claim a GPIO, returning a nonzero handle. Initial level must be 0 or 1.
/// D121 pad IDs are bank * 32 + pad, with bank A=0 through E=4. This identifies
/// logical pads, not package bonding or PCB accessibility. Invalid modes do not
/// claim pins. Console pads remain reserved even without an open console handle.
#[unsafe(no_mangle)]
pub extern "C" fn weird_gpio_open(pin: u32, mode: u32, initial: u32) -> WeirdResult {
    if mode > WEIRD_OUTPUT || initial > 1 {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    result(with(|s| {
        let h = s.handles.vacant()?;
        let p = s.platform.open(pin, mode, initial)?;
        s.handles.insert(h, Resource::Pin(p));
        Ok(h)
    }))
}

/// Read an input, or the programmed latch of an output. Value is 0 or 1.
#[unsafe(no_mangle)]
pub extern "C" fn weird_gpio_read(handle: u32) -> WeirdResult {
    result(with(|s| match s.handles.get(handle)? {
        #[cfg(feature = "ag32vf303kcu6")]
        Resource::Pin(p) => Ok(u32::from(s.platform.read(p))),
        #[cfg(not(feature = "ag32vf303kcu6"))]
        Resource::Pin(p) => Ok(u32::from(p.read())),
        _ => Err(WEIRD_INVALID_HANDLE),
    }))
}

/// Set an output to 0 or 1. Inputs reject writes without changing their mode.
#[unsafe(no_mangle)]
pub extern "C" fn weird_gpio_write(handle: u32, high: u32) -> u32 {
    if high > 1 {
        return WEIRD_INVALID_ARGUMENT;
    }
    with(|s| match s.handles.get(handle)? {
        #[cfg(feature = "ag32vf303kcu6")]
        Resource::Pin(p) => s.platform.write(p, high != 0),
        #[cfg(not(feature = "ag32vf303kcu6"))]
        Resource::Pin(p) => p.write(high != 0),
        _ => Err(WEIRD_INVALID_HANDLE),
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Install or detach an input-pad ISR callback. trigger: falling=0, rising=1,
/// low=2, high=3, change=4. Null callback detaches. Closing the handle also detaches.
/// Callbacks run with interrupts masked and must not block or re-enable IRQs.
/// Foreground FFI calls may be interrupted; an ISR re-entering them receives BUSY.
/// # Safety
/// A non-null callback and its context must remain valid until detach/close
/// returns. The callback must obey the non-nesting ISR execution contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_gpio_irq(
    handle: u32,
    trigger: u32,
    callback: Option<unsafe extern "C" fn(usize)>,
    context: usize,
) -> u32 {
    if trigger > 4 {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "irq"))]
    {
        let _ = (handle, callback, context);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "irq")]
    with(|s| {
        let Resource::Pin(pin) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        pin.irq(
            trigger,
            callback.map(|function| crate::irq_callbacks::Callback { function, context }),
        )
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
/// Set global maskable-interrupt state, returning the previous state (0 or 1).
/// Startup must have installed the platform. Do not enable from inside an ISR.
#[unsafe(no_mangle)]
pub extern "C" fn weird_interrupts_set(enabled: u32) -> WeirdResult {
    if enabled > 1 {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(feature = "irq"))]
    {
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "irq")]
    result(with(|_| Ok(crate::backend::interrupts_set(enabled != 0))))
}
