use super::*;

/// Send only an address in write direction, then STOP. No data byte is written.
/// D121 temporarily borrows the owned bus pads as open-drain GPIO at <=100 kHz;
/// stretching is bounded by 100 ms. CH32X035 probes through the controller.
/// Aborts an earlier held sequence first.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_i2c")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_i2c_probe(handle: u32, address: u32) -> u32 {
    if address > 127 {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "i2c"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "i2c")]
    with(|s| {
        let Resource::I2c(bus) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        bus.probe(address as u8)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Acquire a seven-bit I2C master at 100000 or 400000 Hz. CH32X035C8T6 offers
/// index 1 on PA10/PA11 or PA13/PA14 (SCL/SDA); CH32X035G8U6 has no route.
/// The controller and pins must not be owned by touch or another handle.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_i2c")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_i2c_open(index: u32, scl: u32, sda: u32, frequency: u32) -> WeirdResult {
    #[cfg(not(feature = "i2c"))]
    {
        let _ = (index, scl, sda, frequency);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "i2c")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let bus = s.platform.open_i2c(index, scl, sda, frequency)?;
        s.handles.insert(h, Resource::I2c(bus));
        Ok(h)
    }))
}

/// Write, read, or write then repeated-start read in one bounded transaction.
/// Each buffer is at most WEIRD_MAX_TRANSFER bytes; at least one is nonempty.
/// Empty buffers may be null. Address must be seven-bit. No storage is retained.
/// D121 uses a 100 ms whole-transaction deadline, CH32X035 about 25 ms per bus
/// phase and WEIRD_IO at once for a bus held low; both attempt abort on error.
/// Set stop=0 to hold SCL for a subsequent repeated
/// START to the same address. stop=1 releases the bus. Errors abort the sequence.
/// An empty write is unsupported; no address-only probe is emulated with data.
/// # Safety
/// TX must cover tx_len initialized readable bytes and RX must cover rx_len
/// writable bytes in their respective allocations. The ranges must not overlap
/// each other, Rust-owned state, or registers, and must be exclusively accessible
/// for this call. Pointer-shape checks cannot establish foreign memory validity.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_i2c")
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_i2c_segment(
    handle: u32,
    address: u32,
    tx: *const u8,
    tx_len: u32,
    rx: *mut u8,
    rx_len: u32,
    stop: u32,
) -> u32 {
    if stop > 1 {
        return WEIRD_INVALID_ARGUMENT;
    }
    let valid = |ptr: usize, len: u32| {
        len <= WEIRD_MAX_TRANSFER
            && (len == 0 || (ptr != 0 && ptr.checked_add(len as usize).is_some()))
    };
    if address > 127
        || (tx_len == 0 && rx_len == 0)
        || !valid(tx as usize, tx_len)
        || !valid(rx as usize, rx_len)
    {
        return WEIRD_INVALID_ARGUMENT;
    }
    if tx_len != 0
        && rx_len != 0
        && (tx as usize) < rx as usize + rx_len as usize
        && (rx as usize) < tx as usize + tx_len as usize
    {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "i2c"))]
    {
        let _ = (handle, stop);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "i2c")]
    with(|s| {
        let Resource::I2c(bus) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        // SAFETY: caller guarantees valid disjoint allocations; empty slices
        // avoid constructing references from null. No references escape the call.
        let tx = if tx_len == 0 {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(tx, tx_len as usize) }
        };
        let rx = if rx_len == 0 {
            &mut []
        } else {
            unsafe { core::slice::from_raw_parts_mut(rx, rx_len as usize) }
        };
        bus.segment(address as u8, tx, rx, stop != 0)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Abort a held I2C sequence without relinquishing its pins or handle.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_i2c")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_i2c_cancel(handle: u32) -> u32 {
    #[cfg(not(feature = "i2c"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "i2c")]
    with(|s| {
        let Resource::I2c(bus) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        bus.cancel()
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Change I2C frequency: 100000 or 400000 Hz. An unfinished held
/// sequence is aborted before reconfiguration. Invalid speed preserves state.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_i2c")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_i2c_set_frequency(handle: u32, hz: u32) -> u32 {
    #[cfg(not(feature = "i2c"))]
    {
        let _ = (handle, hz);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "i2c")]
    with(|s| {
        let Resource::I2c(bus) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        bus.set_frequency(hz)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Answer a seven-bit address (0x08..=0x77) as an I2C target (slave) on the
/// same controllers and routes as weird_i2c_open. CH32X035C8T6 offers index
/// 1; other platforms return WEIRD_NOT_SUPPORTED. Callbacks run from the I2C
/// interrupt with interrupts masked: receive gets the bytes a controller
/// wrote (at most WEIRD_I2C_TARGET_BUFFER, valid during the call) at STOP or
/// repeated START, including zero bytes for an address-only write. request
/// fills at most capacity reply bytes and returns the count; SCL is stretched
/// while it runs and bytes past the reply read as 0xff. Null callbacks drop
/// received data or reply with 0xff. Close the handle to stop answering;
/// callbacks may do so, while foreground FFI calls they interrupt make
/// re-entrant calls return WEIRD_BUSY.
/// # Safety
/// Non-null callbacks and context must remain valid until close returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_i2c_target_open(
    index: u32,
    scl: u32,
    sda: u32,
    address: u32,
    receive: Option<unsafe extern "C" fn(usize, *const u8, u32)>,
    request: Option<unsafe extern "C" fn(usize, *mut u8, u32) -> u32>,
    context: usize,
) -> WeirdResult {
    if !(0x08..=0x77).contains(&address) {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(all(feature = "i2c-target", any(feature = "host-test", feature = "x035"))))]
    {
        let _ = (index, scl, sda, receive, request, context);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(all(feature = "i2c-target", any(feature = "host-test", feature = "x035")))]
    result(with(|s| {
        let h = s.handles.vacant()?;
        // No interrupt can see the target before its callbacks are installed.
        let target = critical_section::with(|_| {
            let target = s.platform.open_i2c_target(index, scl, sda, address as u8)?;
            crate::i2c_target::set(Some(crate::i2c_target::Callbacks {
                receive,
                request,
                context,
            }));
            Ok::<_, u32>(target)
        })?;
        s.handles.insert(h, Resource::I2cTarget(target));
        Ok(h)
    }))
}
