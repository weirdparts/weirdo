use super::*;

/// Acquire the board's console at its configured baud, 8N1. Value is a handle.
/// Only one handle may own it. Closing the handle retains the board's console
/// wiring and baud for subsequent opens, without draining or discarding bytes.
#[unsafe(no_mangle)]
pub extern "C" fn weird_console_open() -> WeirdResult {
    result(with(|s| {
        let h = s.handles.vacant()?;
        let u = s.platform.console.take().ok_or(WEIRD_BUSY)?;
        s.handles.insert(h, Resource::Console(u));
        Ok(h)
    }))
}

fn buffer_valid(address: usize, len: u32) -> bool {
    len <= WEIRD_MAX_TRANSFER
        && (len == 0 || (address != 0 && address.checked_add(len as usize).is_some()))
}

/// Poll UART transmit; never wait for capacity. Value is the number accepted.
/// WEIRD_WOULD_BLOCK may include partial progress. WEIRD_OK means queued, not
/// transmitted on the wire. Use weird_console_flush to poll for completion.
/// Null is accepted only with len=0; len must not exceed WEIRD_MAX_TRANSFER.
/// No buffer is retained, and no DMA or callback accesses it after return.
///
/// # Safety
/// For nonzero len, data must point to len initialized readable bytes in a single
/// allocation, unmodified for this call. It must not overlap Rust-owned state or
/// peripheral registers. Pointer checks cannot prove validity of foreign memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_console_write(
    handle: u32,
    data: *const u8,
    len: u32,
) -> WeirdResult {
    // SAFETY: forwarded unchanged from the public caller contract.
    unsafe { write(handle, data, len, false) }
}

unsafe fn write(handle: u32, data: *const u8, len: u32, serial: bool) -> WeirdResult {
    if !buffer_valid(data as usize, len) {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    let r = with(|s| {
        let uart = if serial {
            s.uart(handle)?
        } else {
            s.console(handle)?
        };
        let bytes = if len == 0 {
            &[]
        } else {
            // SAFETY: required by this function's foreign caller contract.
            unsafe { core::slice::from_raw_parts(data, len as usize) }
        };
        let mut count = 0;
        for &byte in bytes {
            if !uart.write(byte) {
                return Ok(WeirdResult {
                    status: WEIRD_WOULD_BLOCK,
                    value: count,
                });
            }
            count += 1;
        }
        Ok(WeirdResult {
            status: WEIRD_OK,
            value: count,
        })
    });
    r.unwrap_or_else(|status| result(Err(status)))
}

/// Poll UART receive; never wait for bytes. Value is the number received.
/// Returns WEIRD_OK for any progress or len=0; WEIRD_WOULD_BLOCK for no progress.
/// WEIRD_IO may include bytes received before a damaged byte was consumed.
/// Null is accepted only with len=0; len must not exceed WEIRD_MAX_TRANSFER.
/// No buffer is retained, and no DMA or callback accesses it after return.
///
/// # Safety
/// For nonzero len, data must point to len writable bytes in a single allocation,
/// exclusively accessible for this call. It must not overlap Rust-owned state or
/// peripheral registers. Pointer checks cannot prove validity of foreign memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_console_read(handle: u32, data: *mut u8, len: u32) -> WeirdResult {
    // SAFETY: forwarded unchanged from the public caller contract.
    unsafe { read(handle, data, len, false) }
}

unsafe fn read(handle: u32, data: *mut u8, len: u32, serial: bool) -> WeirdResult {
    if !buffer_valid(data as usize, len) {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    let r = with(|s| {
        let uart = if serial {
            s.uart(handle)?
        } else {
            s.console(handle)?
        };
        let mut count = 0;
        while count < len {
            match uart.read() {
                Ok(Some(byte)) => {
                    // SAFETY: the caller supplies exclusive writable storage. Raw
                    // writes also permit initially uninitialized foreign buffers.
                    unsafe {
                        data.add(count as usize).write(byte);
                    }
                    count += 1;
                }
                Ok(None) => {
                    return Ok(WeirdResult {
                        status: if count == 0 {
                            WEIRD_WOULD_BLOCK
                        } else {
                            WEIRD_OK
                        },
                        value: count,
                    });
                }
                Err(status) => {
                    return Ok(WeirdResult {
                        status,
                        value: count,
                    });
                }
            }
        }
        Ok(WeirdResult {
            status: WEIRD_OK,
            value: count,
        })
    });
    r.unwrap_or_else(|status| result(Err(status)))
}

/// Poll until the last stop bit has left the UART. Never waits internally.
#[unsafe(no_mangle)]
pub extern "C" fn weird_console_flush(handle: u32) -> u32 {
    flush(handle, false)
}
fn flush(handle: u32, serial: bool) -> u32 {
    with(|s| {
        if (if serial {
            s.uart(handle)?
        } else {
            s.console(handle)?
        })
        .idle()
        {
            Ok(())
        } else {
            Err(WEIRD_WOULD_BLOCK)
        }
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Acquire a non-console UART at 8N1. Pins use the GPIO pad-ID encoding.
/// The HAL validates supported pin pairs and baud rates; failed opens return
/// every reservation. Close discards pending traffic and frees pads/controller.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_uart")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_uart_open(index: u32, tx: u32, rx: u32, baud: u32) -> WeirdResult {
    result(with(|s| {
        let h = s.handles.vacant()?;
        let uart = s.platform.open_uart(index, tx, rx, baud)?;
        s.handles.insert(h, Resource::Uart(uart));
        Ok(h)
    }))
}
/// Poll general UART TX, with the same progress rules as weird_console_write.
/// Console handles are rejected; no buffer is retained.
/// # Safety
/// `data` must satisfy the complete pointer contract of weird_console_write.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_uart")
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_uart_write(handle: u32, data: *const u8, len: u32) -> WeirdResult {
    // SAFETY: identical buffer contract, forwarded unchanged.
    unsafe { write(handle, data, len, true) }
}
/// Poll general UART RX, with the same progress rules as weird_console_read.
/// Console handles are rejected; no buffer is retained.
/// # Safety
/// `data` must satisfy the complete pointer contract of weird_console_read.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_uart")
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_uart_read(handle: u32, data: *mut u8, len: u32) -> WeirdResult {
    // SAFETY: identical buffer contract, forwarded unchanged.
    unsafe { read(handle, data, len, true) }
}
/// Poll TX completion for a general UART; console handles are rejected.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_uart")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_uart_flush(handle: u32) -> u32 {
    flush(handle, true)
}
