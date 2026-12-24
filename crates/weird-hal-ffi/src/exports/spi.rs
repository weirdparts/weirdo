use super::*;
/// Acquire a hardware SPI bus; chip select remains caller-owned. On D121 only
/// SPI1 is exposed here, on PB4/PB5/PB1 or PB9/PB8/PB7 (SCK/MOSI/MISO). On
/// CH32X035C8T6 SPI1 uses PA5/PA7/PA6 or PA11/PA10/PA9; CH32X035G8U6 offers none.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_spi")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_spi_open(index: u32, sck: u32, mosi: u32, miso: u32) -> WeirdResult {
    #[cfg(not(feature = "spi"))]
    {
        let _ = (index, sck, mosi, miso);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "spi")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let bus = s.platform.open_hardware_spi(index, sck, mosi, miso)?;
        s.handles.insert(h, Resource::HardwareSpi(bus));
        Ok(h)
    }))
}
/// Configure hardware SPI. Returns achieved clock rate, never greater than hz.
/// mode is 0..3, lsb_first is 0 or 1. Invalid settings preserve prior config.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_spi")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_spi_configure(
    handle: u32,
    hz: u32,
    mode: u32,
    lsb_first: u32,
) -> WeirdResult {
    if hz == 0 || mode > 3 || lsb_first > 1 {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(feature = "spi"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "spi")]
    result(with(|s| {
        let Resource::HardwareSpi(bus) = s.handles.get(handle)? else {
            return Err(WEIRD_INVALID_HANDLE);
        };
        bus.configure(hz, mode, lsb_first != 0)
    }))
}
/// Acquire an eight-bit software SPI bus on three independently owned GPIOs.
/// Mode is 0..3; lsb_first is 0 or 1. Requested baud is 10000..500000 Hz;
/// actual frequency is lower due to GPIO/delay overhead. CS is caller-owned.
#[unsafe(no_mangle)]
pub extern "C" fn weird_soft_spi_open(
    sck: u32,
    mosi: u32,
    miso: u32,
    baud: u32,
    mode: u32,
    lsb_first: u32,
) -> WeirdResult {
    if !(10_000..=500_000).contains(&baud) || mode > 3 || lsb_first > 1 {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(feature = "soft-spi"))]
    {
        let _ = (sck, mosi, miso);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "soft-spi")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let bus = s
            .platform
            .open_spi(sck, mosi, miso, baud, mode, lsb_first != 0)?;
        s.handles.insert(h, Resource::Spi(bus));
        Ok(h)
    }))
}
/// Clock len bytes, optionally transmitting and/or receiving. Null TX sends
/// fill (0..255); null RX discards received bytes. Exact in-place buffers are
/// supported; other overlap is rejected. len <= WEIRD_MAX_TRANSFER. CH32X035
/// uses DMA on SRAM buffers of 16 bytes or more and then reports 0 bytes on
/// failure; otherwise value reports completed bytes on success or failure.
/// No buffer is retained after the call returns.
/// # Safety
/// Non-null TX/RX must cover len readable/writable bytes in valid allocations,
/// exclusively accessible during this call and not overlapping Rust state or
/// peripheral registers. Pointer-shape checks cannot prove memory validity.
// The early returns are needed when software SPI follows the match.
#[cfg_attr(
    all(feature = "spi", not(feature = "soft-spi")),
    allow(clippy::needless_return)
)]
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_spi")
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_spi_transfer(
    handle: u32,
    tx: *const u8,
    rx: *mut u8,
    len: u32,
    fill: u32,
) -> WeirdResult {
    if len > WEIRD_MAX_TRANSFER
        || fill > 255
        || (len != 0 && tx.is_null() && rx.is_null())
        || (tx as usize).checked_add(len as usize).is_none()
        || (rx as usize).checked_add(len as usize).is_none()
    {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    if !tx.is_null()
        && !rx.is_null()
        && !core::ptr::eq(tx, rx)
        && (tx as usize) < rx as usize + len as usize
        && (rx as usize) < tx as usize + len as usize
    {
        return result(Err(WEIRD_INVALID_ARGUMENT));
    }
    #[cfg(not(any(feature = "soft-spi", feature = "spi")))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(any(feature = "soft-spi", feature = "spi"))]
    with(|s| {
        let bus = s.handles.get(handle)?;
        // Validate even a zero-length transfer. Hardware uses FIFO-sized local
        // chunks so exact TX/RX aliasing never creates aliased Rust references.
        match bus {
            // DMA uses caller memory directly; the whole call either completes
            // or reports no progress, since spans are not individually confirmed.
            #[cfg(all(feature = "spi", feature = "x035"))]
            Resource::HardwareSpi(bus) if bus.direct(len as usize) => {
                // SAFETY: the caller's contract; exact aliasing is in place and
                // other overlap was rejected above.
                let status = unsafe { bus.transfer_raw(tx, rx, len as usize, fill as u8) }
                    .err()
                    .unwrap_or(WEIRD_OK);
                return Ok(WeirdResult {
                    status,
                    value: if status == WEIRD_OK { len } else { 0 },
                });
            }
            #[cfg(feature = "spi")]
            Resource::HardwareSpi(bus) => {
                let mut completed = 0usize;
                while completed < len as usize {
                    let count = (len as usize - completed).min(64);
                    let mut bytes = [fill as u8; 64];
                    if !tx.is_null() {
                        // SAFETY: caller owns len readable bytes, no references escape.
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                tx.add(completed),
                                bytes.as_mut_ptr(),
                                count,
                            );
                        }
                    }
                    if let Err(status) = bus.transfer(&mut bytes[..count]) {
                        return Ok(WeirdResult {
                            status,
                            value: completed as u32,
                        });
                    }
                    if !rx.is_null() {
                        // SAFETY: caller owns len writable bytes; TX was copied first.
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                bytes.as_ptr(),
                                rx.add(completed),
                                count,
                            );
                        }
                    }
                    completed += count;
                }
                return Ok(WeirdResult {
                    status: WEIRD_OK,
                    value: len,
                });
            }
            #[cfg(feature = "soft-spi")]
            Resource::Spi(_) => {}
            _ => return Err(WEIRD_INVALID_HANDLE),
        }
        #[cfg(feature = "soft-spi")]
        {
            let Resource::Spi(bus) = bus else {
                unreachable!()
            };
            for n in 0..len {
                // SAFETY: caller guarantees the ranges. Read before writing permits
                // exact in-place transfer without creating aliased Rust references.
                let byte = if tx.is_null() {
                    fill as u8
                } else {
                    unsafe { tx.add(n as usize).read() }
                };
                let shifted = bus.byte(byte);
                let byte = match shifted {
                    Ok(byte) => byte,
                    Err(status) => return Ok(WeirdResult { status, value: n }),
                };
                if !rx.is_null() {
                    // SAFETY: same caller-owned writable range; no reference exists.
                    unsafe {
                        rx.add(n as usize).write(byte);
                    }
                }
            }
            Ok(WeirdResult {
                status: WEIRD_OK,
                value: len,
            })
        }
    })
    .unwrap_or_else(|status| result(Err(status)))
}
