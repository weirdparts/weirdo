use super::*;

/// Number of installed touch controllers, independent of the display count.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touch_count() -> WeirdResult {
    result(with(|s| Ok(s.platform.touch_count())))
}
/// Claim one touch controller by index. Its lifetime is independent of displays.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touch_open(index: u32) -> WeirdResult {
    result(with(|s| {
        let handle = s.handles.vacant()?;
        s.platform.claim_touch(index)?;
        s.handles.insert(handle, Resource::Touch(index));
        Ok(handle)
    }))
}
/// Poll a fresh report from a touch handle. WOULD_BLOCK preserves last contacts;
/// OK with no contacts is a release. Copies values only, never returns pointers.
#[unsafe(no_mangle)]
pub extern "C" fn weird_touch_poll(handle: u32) -> WeirdTouchReport {
    with(|s| {
        let index = s.touch(handle)?;
        s.platform.touch_poll(index)
    })
    .unwrap_or_else(|status| WeirdTouchReport {
        status,
        ..Default::default()
    })
}
