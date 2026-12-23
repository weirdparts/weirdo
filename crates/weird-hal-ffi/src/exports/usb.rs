use super::*;
// USB classes and the USB-PD sink. Each is a board-installed device claimed
// by one handle at a time; closing a handle keeps the function enumerated.

#[cfg(any(
    feature = "usb-hid-abi",
    feature = "usb-midi-abi",
    feature = "pd-sink-abi"
))]
fn claim(claimed: &mut bool, present: bool) -> Result<(), u32> {
    if !present {
        return Err(WEIRD_NOT_SUPPORTED);
    }
    if *claimed {
        return Err(WEIRD_BUSY);
    }
    *claimed = true;
    Ok(())
}

/// Claim the HID interface. WEIRD_NOT_SUPPORTED unless the board's `[usb]`
/// configuration lists HID reports (CH32X035 only).
#[unsafe(no_mangle)]
pub extern "C" fn weird_usb_hid_open() -> WeirdResult {
    #[cfg(not(feature = "usb-hid-abi"))]
    {
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "usb-hid-abi")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let present = s.platform.hid.is_some();
        claim(&mut s.platform.hid_claimed, present)?;
        s.handles.insert(h, Resource::UsbHid);
        Ok(h)
    }))
}
#[cfg(feature = "usb-hid-abi")]
fn hid(s: &mut State, handle: u32) -> Result<&mut crate::backend::Hid, u32> {
    if !matches!(s.handles.get(handle)?, Resource::UsbHid) {
        return Err(WEIRD_INVALID_HANDLE);
    }
    s.platform.hid.as_mut().ok_or(WEIRD_NOT_SUPPORTED)
}
/// Offered reports as a bit set: 1 << WEIRD_HID_MOUSE, 1 << WEIRD_HID_KEYBOARD, ...
#[unsafe(no_mangle)]
pub extern "C" fn weird_usb_hid_reports(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "usb-hid-abi"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "usb-hid-abi")]
    result(with(|s| Ok(hid(s, handle)?.reports())))
}
/// Value 1 once a host has configured the device; reports are refused before.
#[unsafe(no_mangle)]
pub extern "C" fn weird_usb_hid_ready(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "usb-hid-abi"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "usb-hid-abi")]
    result(with(|s| Ok(u32::from(hid(s, handle)?.ready()))))
}
/// Keyboard LED state from the host: bit 0 Num, 1 Caps, 2 Scroll Lock.
#[unsafe(no_mangle)]
pub extern "C" fn weird_usb_hid_leds(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "usb-hid-abi"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "usb-hid-abi")]
    result(with(|s| Ok(u32::from(hid(s, handle)?.leds()))))
}
/// Queue one input report without its ID byte: 4 bytes for the mouse, 8 for
/// the keyboard, 2 for consumer control, 7 for the gamepad. WOULD_BLOCK while
/// the previous report awaits the host's poll (about 1 ms) or before the host
/// configures the device; NOT_SUPPORTED for a report the board does not offer;
/// INVALID_ARGUMENT for a wrong length. The bytes are copied before returning.
/// # Safety
/// For nonzero len, data covers len readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_usb_hid_send(
    handle: u32,
    report: u32,
    data: *const u8,
    len: u32,
) -> u32 {
    if len > 8 || (len != 0 && data.is_null()) || report > 255 {
        return WEIRD_INVALID_ARGUMENT;
    }
    let mut bytes = [0; 8];
    if len != 0 {
        // SAFETY: the caller guarantees len readable bytes; len <= 8.
        unsafe { core::ptr::copy_nonoverlapping(data, bytes.as_mut_ptr(), len as usize) };
    }
    #[cfg(not(feature = "usb-hid-abi"))]
    {
        let _ = (handle, bytes);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "usb-hid-abi")]
    with(|s| hid(s, handle)?.send(report as u8, &bytes[..len as usize]))
        .err()
        .unwrap_or(WEIRD_OK)
}

/// Claim the USB-MIDI function. WEIRD_NOT_SUPPORTED unless the board's
/// `[usb]` configuration enables MIDI (CH32X035 only).
#[unsafe(no_mangle)]
pub extern "C" fn weird_usb_midi_open() -> WeirdResult {
    #[cfg(not(feature = "usb-midi-abi"))]
    {
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "usb-midi-abi")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let present = s.platform.midi.is_some();
        claim(&mut s.platform.midi_claimed, present)?;
        s.handles.insert(h, Resource::UsbMidi);
        Ok(h)
    }))
}
#[cfg(feature = "usb-midi-abi")]
fn midi(s: &mut State, handle: u32) -> Result<&mut crate::backend::Midi, u32> {
    if !matches!(s.handles.get(handle)?, Resource::UsbMidi) {
        return Err(WEIRD_INVALID_HANDLE);
    }
    s.platform.midi.as_mut().ok_or(WEIRD_NOT_SUPPORTED)
}
/// Queue one USB-MIDI event packet; byte 0 (cable and code index) is the
/// packet's least significant byte. WOULD_BLOCK while the previous packet
/// awaits the host or before the host configures the device.
#[unsafe(no_mangle)]
pub extern "C" fn weird_usb_midi_send(handle: u32, packet: u32) -> u32 {
    #[cfg(not(feature = "usb-midi-abi"))]
    {
        let _ = (handle, packet);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "usb-midi-abi")]
    with(|s| midi(s, handle)?.send(packet.to_le_bytes()))
        .err()
        .unwrap_or(WEIRD_OK)
}
/// The next received event packet in value, least significant byte first;
/// WOULD_BLOCK when none is waiting.
#[unsafe(no_mangle)]
pub extern "C" fn weird_usb_midi_receive(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "usb-midi-abi"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "usb-midi-abi")]
    result(with(|s| midi(s, handle)?.receive().map(u32::from_le_bytes)))
}

/// Claim the USB-PD sink, starting the PHY on first use. The first request
/// is 5 V; nothing above the board's usb_pd.max_mv is ever requested.
/// WEIRD_NOT_SUPPORTED unless the board configures `[usb_pd]` (CH32X035).
#[unsafe(no_mangle)]
pub extern "C" fn weird_usbpd_open() -> WeirdResult {
    #[cfg(not(feature = "pd-sink-abi"))]
    {
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "pd-sink-abi")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        let present = s.platform.usbpd.is_some();
        claim(&mut s.platform.usbpd_claimed, present)?;
        s.platform.usbpd.as_mut().unwrap().start();
        s.handles.insert(h, Resource::UsbPd);
        Ok(h)
    }))
}
#[cfg(feature = "pd-sink-abi")]
fn usbpd(s: &mut State, handle: u32) -> Result<&mut crate::backend::UsbPd, u32> {
    if !matches!(s.handles.get(handle)?, Resource::UsbPd) {
        return Err(WEIRD_INVALID_HANDLE);
    }
    s.platform.usbpd.as_mut().ok_or(WEIRD_NOT_SUPPORTED)
}
/// Want millivolts (capped at the board limit, at least 5000) and milliamps
/// (0 = the source's maximum for the chosen PDO). Value is the effective
/// voltage target. A running contract is renegotiated from the last offer;
/// only fixed PDOs are requested.
#[unsafe(no_mangle)]
pub extern "C" fn weird_usbpd_request(handle: u32, millivolts: u32, milliamps: u32) -> WeirdResult {
    #[cfg(not(feature = "pd-sink-abi"))]
    {
        let _ = (handle, millivolts, milliamps);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "pd-sink-abi")]
    result(with(|s| {
        Ok(usbpd(s, handle)?.request(millivolts, milliamps))
    }))
}
/// State, contract and events. Also runs any due protocol timers.
#[unsafe(no_mangle)]
pub extern "C" fn weird_usbpd_status(handle: u32) -> WeirdUsbPdStatus {
    #[cfg(not(feature = "pd-sink-abi"))]
    let status: Result<WeirdUsbPdStatus, u32> = {
        let _ = handle;
        Err(WEIRD_NOT_SUPPORTED)
    };
    #[cfg(feature = "pd-sink-abi")]
    let status = with(|s| Ok(usbpd(s, handle)?.status()));
    status.unwrap_or_else(|status| WeirdUsbPdStatus {
        status,
        ..Default::default()
    })
}
/// Raw 32-bit source PDO `index` (0-based) from the last Source_Capabilities.
#[unsafe(no_mangle)]
pub extern "C" fn weird_usbpd_source_pdo(handle: u32, index: u32) -> WeirdResult {
    #[cfg(not(feature = "pd-sink-abi"))]
    {
        let _ = (handle, index);
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "pd-sink-abi")]
    result(with(|s| usbpd(s, handle)?.source_pdo(index)))
}

/// Run from the shared FFI test: the platform is process-global.
#[cfg(all(test, feature = "host-test"))]
pub(super) mod tests {
    use super::*;
    pub(in crate::exports) fn usb_functions_are_claimed_validated_and_released() {
        let hid = weird_usb_hid_open();
        assert_eq!(hid.status, WEIRD_OK);
        assert_eq!(weird_usb_hid_open().status, WEIRD_BUSY);
        assert_eq!(weird_usb_hid_ready(hid.value).value, 1);
        let reports = weird_usb_hid_reports(hid.value).value;
        assert_eq!(reports, 1 << WEIRD_HID_KEYBOARD | 1 << WEIRD_HID_GAMEPAD);
        let pad = [1u8, 0, 0, 0, 0, 0, 15];
        // SAFETY: live arrays of the declared lengths.
        unsafe {
            assert_eq!(
                weird_usb_hid_send(hid.value, WEIRD_HID_GAMEPAD, pad.as_ptr(), 7),
                WEIRD_OK
            );
            assert_eq!(
                weird_usb_hid_send(hid.value, WEIRD_HID_GAMEPAD, pad.as_ptr(), 7),
                WEIRD_WOULD_BLOCK
            );
            assert_eq!(
                weird_usb_hid_send(hid.value, WEIRD_HID_MOUSE, pad.as_ptr(), 4),
                WEIRD_NOT_SUPPORTED
            );
            assert_eq!(
                weird_usb_hid_send(hid.value, WEIRD_HID_KEYBOARD, pad.as_ptr(), 7),
                WEIRD_INVALID_ARGUMENT
            );
            assert_eq!(
                weird_usb_hid_send(hid.value, WEIRD_HID_KEYBOARD, core::ptr::null(), 8),
                WEIRD_INVALID_ARGUMENT
            );
            assert_eq!(
                weird_usb_hid_send(hid.value, WEIRD_HID_KEYBOARD, pad.as_ptr(), 9),
                WEIRD_INVALID_ARGUMENT
            );
        }
        assert_eq!(weird_usb_hid_leds(hid.value).value, 2);
        let midi = weird_usb_midi_open();
        assert_eq!(weird_usb_hid_leds(midi.value).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_usb_midi_receive(midi.value).status, WEIRD_WOULD_BLOCK);
        assert_eq!(weird_usb_midi_send(midi.value, 0x6440_9009), WEIRD_OK);
        assert_eq!(weird_usb_midi_receive(midi.value).value, 0x6440_9009);
        let pd = weird_usbpd_open();
        assert_eq!(pd.status, WEIRD_OK);
        assert_eq!(weird_usbpd_open().status, WEIRD_BUSY);
        let status = weird_usbpd_status(pd.value);
        assert_eq!(
            (status.state, status.max_millivolts),
            (WEIRD_USB_PD_READY, 9000)
        );
        assert_eq!(status.events, WEIRD_USB_PD_EVENT_CONTRACT);
        assert_eq!(weird_usbpd_status(pd.value).events, 0);
        assert_eq!(weird_usbpd_request(pd.value, 20000, 0).value, 9000);
        assert_eq!(weird_usbpd_request(pd.value, 0, 0).value, 5000);
        assert_eq!(weird_usbpd_source_pdo(pd.value, 0).value >> 10 & 1023, 100);
        assert_eq!(
            weird_usbpd_source_pdo(pd.value, 7).status,
            WEIRD_INVALID_ARGUMENT
        );
        assert_eq!(weird_usbpd_status(hid.value).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_close(pd.value), WEIRD_OK);
        assert_eq!(weird_usbpd_status(pd.value).status, WEIRD_INVALID_HANDLE);
        assert_eq!(weird_release_all(), WEIRD_OK);
        assert_eq!(weird_usb_hid_open().status, WEIRD_OK);
        assert_eq!(weird_usbpd_open().status, WEIRD_OK);
        assert_eq!(weird_release_all(), WEIRD_OK);
    }
}
