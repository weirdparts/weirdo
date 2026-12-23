use super::*;

#[cfg(feature = "pioc-abi")]
fn pioc<T>(
    handle: u32,
    f: impl FnOnce(&mut crate::backend::Pioc) -> Result<T, u32>,
) -> Result<T, u32> {
    with(|s| match s.handles.get(handle)? {
        Resource::Pioc(p) => f(p),
        _ => Err(WEIRD_INVALID_HANDLE),
    })
}

/// Claim the CH32X035 PIOC with the board's `[pioc]` pins. NOT_SUPPORTED
/// without `[pioc]` (its SRAM is not reserved) or on other chips. The PIOC
/// starts reset and stopped. Closing the handle resets it and returns the pins.
#[unsafe(no_mangle)]
pub extern "C" fn weird_pioc_open() -> WeirdResult {
    #[cfg(not(feature = "pioc-abi"))]
    {
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "pioc-abi")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let p = s.platform.open_pioc()?;
        s.handles.insert(h, Resource::Pioc(p));
        Ok(h)
    }))
}

/// Reset the PIOC, copy `words` program words (at most WEIRD_PIOC_WORDS)
/// into its SRAM and verify them. Word 0 is never executed. Call
/// weird_pioc_start to run. No caller storage is retained.
/// # Safety
/// `code` covers `words` readable, aligned u16 values, or is null with words = 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_pioc_load(handle: u32, code: *const u16, words: u32) -> u32 {
    if words > WEIRD_PIOC_WORDS || (words != 0 && (code.is_null() || !code.is_aligned())) {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    {
        let code = if words == 0 {
            &[][..]
        } else {
            // SAFETY: the caller guarantees `words` readable, aligned values.
            unsafe { core::slice::from_raw_parts(code, words as usize) }
        };
        pioc(handle, |p| p.load(code)).err().unwrap_or(WEIRD_OK)
    }
}

/// Write data words into the PIOC SRAM (for `RDCODE` tables or buffers)
/// while it is stopped; BUSY while running.
/// # Safety
/// `data` covers `words` readable, aligned u16 values, or is null with words = 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_pioc_write_sram(
    handle: u32,
    word: u32,
    data: *const u16,
    words: u32,
) -> u32 {
    if words > WEIRD_PIOC_WORDS || (words != 0 && (data.is_null() || !data.is_aligned())) {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = (handle, word);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    {
        let data = if words == 0 {
            &[][..]
        } else {
            // SAFETY: the caller guarantees `words` readable, aligned values.
            unsafe { core::slice::from_raw_parts(data, words as usize) }
        };
        pioc(handle, |p| p.write_sram(word, data))
            .err()
            .unwrap_or(WEIRD_OK)
    }
}

/// Run the PIOC: from address 1 after load/reset, otherwise where it stopped.
#[unsafe(no_mangle)]
pub extern "C" fn weird_pioc_start(handle: u32) -> u32 {
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    pioc(handle, |p| {
        p.start();
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Pause the PIOC clock; its SRAM becomes writable.
#[unsafe(no_mangle)]
pub extern "C" fn weird_pioc_stop(handle: u32) -> u32 {
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    pioc(handle, |p| {
        p.stop();
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Hold the PIOC in reset (stopped). Its registers clear; SRAM is kept.
#[unsafe(no_mangle)]
pub extern "C" fn weird_pioc_reset(handle: u32) -> u32 {
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    pioc(handle, |p| {
        p.reset();
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Write shared data registers `index..index + len` (index + len <= 32). The
/// PIOC must be out of reset (started) for writes to take effect.
/// # Safety
/// `bytes` covers `len` readable bytes, or is null with len = 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_pioc_write_data(
    handle: u32,
    index: u32,
    bytes: *const u8,
    len: u32,
) -> u32 {
    if index
        .checked_add(len)
        .is_none_or(|end| end > WEIRD_PIOC_DATA_REGISTERS)
        || (len != 0 && bytes.is_null())
    {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    {
        let data = if len == 0 {
            &[][..]
        } else {
            // SAFETY: the caller guarantees `len` readable bytes.
            unsafe { core::slice::from_raw_parts(bytes, len as usize) }
        };
        pioc(handle, |p| {
            p.write_data(index as usize, data);
            Ok(())
        })
        .err()
        .unwrap_or(WEIRD_OK)
    }
}

/// Read shared data registers `index..index + len` (index + len <= 32).
/// # Safety
/// `bytes` covers `len` writable bytes, or is null with len = 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_pioc_read_data(
    handle: u32,
    index: u32,
    bytes: *mut u8,
    len: u32,
) -> u32 {
    if index
        .checked_add(len)
        .is_none_or(|end| end > WEIRD_PIOC_DATA_REGISTERS)
        || (len != 0 && bytes.is_null())
    {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    {
        let data = if len == 0 {
            &mut [][..]
        } else {
            // SAFETY: the caller guarantees `len` writable bytes.
            unsafe { core::slice::from_raw_parts_mut(bytes, len as usize) }
        };
        pioc(handle, |p| {
            p.read_data(index as usize, data);
            Ok(())
        })
        .err()
        .unwrap_or(WEIRD_OK)
    }
}

/// Send a byte to the program (`SFR_CTRL_WR`). WOULD_BLOCK while the
/// previous byte is unread. Never waits.
#[unsafe(no_mangle)]
pub extern "C" fn weird_pioc_send(handle: u32, byte: u32) -> u32 {
    if byte > 255 {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    pioc(handle, |p| p.send(byte as u8))
        .err()
        .unwrap_or(WEIRD_OK)
}

/// Take the program's reply (`SFR_CTRL_RD`) in value, clearing its
/// interrupt request. WOULD_BLOCK if none is waiting. Never waits.
#[unsafe(no_mangle)]
pub extern "C" fn weird_pioc_receive(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "pioc-abi")]
    result(pioc(handle, |p| p.receive().map(u32::from)))
}

/// Status bits in value: 0 interrupt request, 1 reply waiting, 2 sent byte
/// unread, 3 running, 4/5 general bits X/Y; bits 8..15 `SFR_PORT_IO`.
#[unsafe(no_mangle)]
pub extern "C" fn weird_pioc_status(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "pioc-abi")]
    result(pioc(handle, |p| Ok(p.status())))
}

/// Send WS2812/NeoPixel bytes (GRB per LED) on IO0 and wait until the strip
/// latches; loads the built-in WS2812 program on first use (replacing a
/// loaded program). At most about 3.8 KB; blocks about 9.5 us per byte.
/// # Safety
/// `bytes` covers `len` readable bytes, or is null with len = 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_pioc_neopixel_show(handle: u32, bytes: *const u8, len: u32) -> u32 {
    if len > WEIRD_MAX_TRANSFER || (len != 0 && bytes.is_null()) {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "pioc-abi"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "pioc-abi")]
    {
        let data = if len == 0 {
            &[][..]
        } else {
            // SAFETY: the caller guarantees `len` readable bytes.
            unsafe { core::slice::from_raw_parts(bytes, len as usize) }
        };
        pioc(handle, |p| p.neopixel(data)).err().unwrap_or(WEIRD_OK)
    }
}
