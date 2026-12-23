//! Application handle for the HID interface.
use super::{
    CLASS_WAKER, UsbError,
    hid::{
        CONSUMER_ID, GAMEPAD_ID, GamepadReport, HidReports, KEYBOARD_ID, KeyboardReport,
        MAX_REPORT, MOUSE_ID, MouseReport, consumer_bytes, input_len,
    },
    with_state,
};
use core::{future::poll_fn, task::Poll};

/// Owned handle for the HID reports configured at USB start. The USB
/// interrupt keeps servicing the interface when the handle is dropped.
pub struct Hid {
    reports: HidReports,
}
impl Hid {
    /// The HID function, once per boot, if the device started with HID reports.
    pub fn take() -> Option<Self> {
        with_state(|s| {
            let reports = s.dev.hid_reports;
            if s.dev.hid.is_none() || s.hid_taken {
                return None;
            }
            s.hid_taken = true;
            Some(Self { reports })
        })
        .flatten()
    }
    /// Reports offered by the interface.
    pub fn reports(&self) -> HidReports {
        self.reports
    }
    /// Whether a host has configured the device; reports are refused until then.
    pub fn ready(&self) -> bool {
        with_state(|s| s.dev.configured()).unwrap_or(false)
    }
    /// Keyboard LED state from the host: bit 0 Num, 1 Caps, 2 Scroll Lock.
    pub fn keyboard_leds(&self) -> u8 {
        with_state(|s| s.dev.leds).unwrap_or(0)
    }
    /// Queue one input report: `payload` excludes the report ID byte.
    ///
    /// `Unsupported` for a report not offered, `BufferOverflow` for a wrong
    /// payload length, `InvalidState` before a host configures the device and
    /// `WouldBlock` while the previous report awaits the host's poll.
    pub fn try_send(&mut self, id: u8, payload: &[u8]) -> Result<(), UsbError> {
        let len = input_len(self.reports, id).ok_or(UsbError::Unsupported)?;
        if payload.len() != len {
            return Err(UsbError::BufferOverflow);
        }
        let mut report = [0; MAX_REPORT];
        report[0] = id;
        report[1..=len].copy_from_slice(payload);
        with_state(|s| {
            if !s.dev.configured() {
                return Err(UsbError::InvalidState);
            }
            let hid = s.dev.hid.as_ref().ok_or(UsbError::Unsupported)?;
            hid.push_raw_input(&report[..=len]).map(|_| ())
        })
        .unwrap_or(Err(UsbError::InvalidState))
    }
    /// Queue a report, waiting while the previous one is still pending.
    pub async fn send(&mut self, id: u8, payload: &[u8]) -> Result<(), UsbError> {
        poll_fn(|cx| {
            CLASS_WAKER.register(cx.waker());
            match self.try_send(id, payload) {
                Err(UsbError::WouldBlock) => Poll::Pending,
                result => Poll::Ready(result),
            }
        })
        .await
    }
    /// [`Hid::try_send`] for the keyboard report.
    pub fn try_keyboard(&mut self, report: &KeyboardReport) -> Result<(), UsbError> {
        self.try_send(KEYBOARD_ID, &report.bytes())
    }
    /// [`Hid::try_send`] for the mouse report.
    pub fn try_mouse(&mut self, report: &MouseReport) -> Result<(), UsbError> {
        self.try_send(MOUSE_ID, &report.bytes())
    }
    /// [`Hid::try_send`] for the gamepad report.
    pub fn try_gamepad(&mut self, report: &GamepadReport) -> Result<(), UsbError> {
        self.try_send(GAMEPAD_ID, &report.bytes())
    }
    /// [`Hid::try_send`] for one consumer-control usage; 0 releases it.
    pub fn try_consumer(&mut self, usage: u16) -> Result<(), UsbError> {
        self.try_send(CONSUMER_ID, &consumer_bytes(usage))
    }
}
