use super::*;

#[cfg(feature = "can")]
fn bus<T>(
    handle: u32,
    f: impl FnOnce(&mut crate::backend::Can) -> Result<T, u32>,
) -> Result<T, u32> {
    with(|s| match s.handles.get(handle)? {
        Resource::Can(can) => f(can),
        _ => Err(WEIRD_INVALID_HANDLE),
    })
}

/// Acquire a CAN controller at a bit rate of 5000 to 1000000. It receives
/// every frame. Only Diretta has one, index 0, with a `can0` core.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_can")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_can_open(index: u32, bitrate: u32) -> WeirdResult {
    #[cfg(not(feature = "can"))]
    {
        let _ = (index, bitrate);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "can")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let can = s.platform.open_can(index, bitrate)?;
        s.handles.insert(h, Resource::Can(can));
        Ok(h)
    }))
}

/// Queue a frame. WEIRD_WOULD_BLOCK while the previous one is still being sent.
/// # Safety
/// frame must point to a readable WeirdCanFrame.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_can")
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_can_send(handle: u32, frame: *const WeirdCanFrame) -> u32 {
    if frame.is_null() || !frame.is_aligned() {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "can"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "can")]
    {
        // SAFETY: the caller's contract; the copy does not outlive this call.
        let frame = unsafe { frame.read() };
        let extended = frame.flags & WEIRD_CAN_EXTENDED != 0;
        if frame.len > 8
            || frame.flags > WEIRD_CAN_EXTENDED | WEIRD_CAN_REMOTE
            || frame.id > if extended { 0x1fff_ffff } else { 0x7ff }
        {
            return WEIRD_INVALID_ARGUMENT;
        }
        bus(handle, |can| {
            can.send(&frame).then_some(()).ok_or(WEIRD_WOULD_BLOCK)
        })
        .err()
        .unwrap_or(WEIRD_OK)
    }
}

/// Take the next received frame, or WEIRD_WOULD_BLOCK. The controller holds 64
/// bytes of frames and drops new ones when it is full.
/// # Safety
/// frame must point to a writable WeirdCanFrame.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_can")
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_can_receive(handle: u32, frame: *mut WeirdCanFrame) -> u32 {
    if frame.is_null() || !frame.is_aligned() {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "can"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "can")]
    bus(handle, |can| {
        let received = can.receive().ok_or(WEIRD_WOULD_BLOCK)?;
        // SAFETY: the caller's contract.
        unsafe { frame.write(received) };
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// With on=1, a frame needs no other node and is received by this one too.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_can")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_can_self_test(handle: u32, on: u32) -> u32 {
    if on > 1 {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "can"))]
    {
        let _ = handle;
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "can")]
    bus(handle, |can| {
        can.self_test(on != 0);
        Ok(())
    })
    .err()
    .unwrap_or(WEIRD_OK)
}

/// Receive errors in bits 0 to 7, transmit errors in bits 8 to 15, and bit 16
/// once too many errors have taken the controller off the bus.
#[cfg_attr(
    feature = "ag32vf303kcu6",
    unsafe(link_section = ".text.weird_driver_can")
)]
#[unsafe(no_mangle)]
pub extern "C" fn weird_can_errors(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "can"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "can")]
    result(bus(handle, |can| Ok(can.errors())))
}

#[cfg(all(test, feature = "host-test"))]
pub(super) mod tests {
    use super::*;
    // One platform exists per process, so the exports' only test calls this.
    pub fn frames_are_checked_and_handles_are_exclusive() {
        assert_eq!(weird_can_open(1, 500_000).status, WEIRD_NOT_SUPPORTED);
        let can = weird_can_open(0, 500_000).value;
        assert_eq!(weird_can_open(0, 500_000).status, WEIRD_BUSY);
        let mut frame = WeirdCanFrame {
            id: 0x7ff,
            len: 2,
            data: [1, 2, 0, 0, 0, 0, 0, 0],
            ..WeirdCanFrame::default()
        };
        let send = |frame: &WeirdCanFrame| unsafe { weird_can_send(can, frame) };
        assert_eq!(send(&frame), WEIRD_WOULD_BLOCK);
        assert_eq!(weird_can_self_test(can, 1), WEIRD_OK);
        assert_eq!(send(&frame), WEIRD_OK);
        let mut received = WeirdCanFrame::default();
        assert_eq!(
            unsafe { weird_can_receive(can, &raw mut received) },
            WEIRD_OK
        );
        assert_eq!(received, frame);
        assert_eq!(
            unsafe { weird_can_receive(can, &raw mut received) },
            WEIRD_WOULD_BLOCK
        );
        frame.id = 0x800;
        assert_eq!(send(&frame), WEIRD_INVALID_ARGUMENT);
        frame.flags = WEIRD_CAN_EXTENDED;
        frame.len = 9;
        assert_eq!(send(&frame), WEIRD_INVALID_ARGUMENT);
        assert_eq!(
            unsafe { weird_can_send(can, core::ptr::null()) },
            WEIRD_INVALID_ARGUMENT
        );
        assert_eq!(weird_close(can), WEIRD_OK);
        assert_eq!(weird_can_errors(can).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_close(weird_can_open(0, 125_000).value), WEIRD_OK);
    }
}
