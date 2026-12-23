use super::*;

/// Copy little-endian RGB565 pixels into the owned back buffer, clipping at its
/// edges. Stride is in pixels. The source is consumed synchronously, never
/// retained or used by DMA. Call present separately after composing the frame.
///
/// # Safety
/// `data` must address `len` readable bytes for the call, without concurrent
/// mutation. Unaligned byte buffers are allowed. No Rust-owned scanout memory
/// may alias the source. Invalid dimensions/lengths return INVALID_ARGUMENT.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_display_blit_rgb565(
    handle: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    stride: u32,
    data: *const u8,
    len: u32,
) -> u32 {
    if data.is_null() || len as usize > isize::MAX as usize {
        return WEIRD_INVALID_ARGUMENT;
    }
    with(|s| {
        let index = s.display(handle)?;
        // SAFETY: caller guarantees a readable, immutable source for this call.
        let bytes = unsafe { core::slice::from_raw_parts(data, len as usize) };
        let pixels = pixels::Pixels::new(bytes, width, height, stride)?;
        s.platform.blit(index, x, y, &pixels)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Number of installed displays. Indices are contiguous, starting at zero.
#[unsafe(no_mangle)]
pub extern "C" fn weird_display_count() -> WeirdResult {
    result(with(|s| Ok(s.platform.display_count())))
}
/// Claim one installed display by index, returning a generation-checked handle.
/// A second open returns BUSY. An absent index returns NOT_SUPPORTED.
#[unsafe(no_mangle)]
pub extern "C" fn weird_display_open(index: u32) -> WeirdResult {
    result(with(|s| {
        let handle = s.handles.vacant()?;
        s.platform.claim_display(index)?;
        s.handles.insert(handle, Resource::Display(index));
        Ok(handle)
    }))
}
/// Dimensions of the display selected by an open display handle.
#[unsafe(no_mangle)]
pub extern "C" fn weird_display_info(handle: u32) -> WeirdDisplayInfo {
    with(|s| {
        let index = s.display(handle)?;
        s.platform.display_info(index)
    })
    .unwrap_or_else(|status| WeirdDisplayInfo {
        status,
        ..Default::default()
    })
}
/// Fill a clipped rectangle in the CPU-owned back buffer. Color is RGB565.
/// Neither zero-sized nor offscreen rectangles write outside the framebuffer.
#[unsafe(no_mangle)]
pub extern "C" fn weird_display_fill_rect(
    handle: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    color: u32,
) -> u32 {
    let Ok(color) = u16::try_from(color) else {
        return WEIRD_INVALID_ARGUMENT;
    };
    with(|s| {
        let index = s.display(handle)?;
        s.platform.fill_rect(index, x, y, width, height, color)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
/// Present and wait for retirement of the old front buffer. Blocking, bounded
/// by the display driver timeout; interrupts are not masked during the wait.
/// On error the driver keeps ownership of both buffers. No storage is freed.
#[unsafe(no_mangle)]
pub extern "C" fn weird_display_present(handle: u32) -> u32 {
    with(|s| {
        let index = s.display(handle)?;
        s.platform.present(index)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
