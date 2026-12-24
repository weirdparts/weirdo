//! Fixed-width ABI values. Unknown integer tags are rejected at entry.

/// Experimental ABI revision. Check for exact equality before using other calls.
pub const WEIRD_ABI_VERSION: u32 = 10;
/// Operation completed.
pub const WEIRD_OK: u32 = 0;
/// Invalid integer tag, pin identity, pointer shape, or length.
pub const WEIRD_INVALID_ARGUMENT: u32 = 1;
/// Zero, stale, unknown, or wrong-kind handle.
pub const WEIRD_INVALID_HANDLE: u32 = 2;
/// Resource is reserved, or another call is active. Never waits for a lock.
pub const WEIRD_BUSY: u32 = 3;
/// No handle slot remains.
pub const WEIRD_CAPACITY: u32 = 4;
/// Startup has not installed the platform.
pub const WEIRD_NOT_INITIALIZED: u32 = 5;
/// UART cannot make further progress now. Inspect value for partial progress.
pub const WEIRD_WOULD_BLOCK: u32 = 6;
/// Hardware I/O error. Inspect value for bytes transferred before the error.
pub const WEIRD_IO: u32 = 7;
/// The board/runtime has no installed implementation of this operation.
pub const WEIRD_NOT_SUPPORTED: u32 = 8;
/// I2C target did not acknowledge its address.
pub const WEIRD_ADDRESS_NACK: u32 = 9;
/// I2C target did not acknowledge data.
pub const WEIRD_DATA_NACK: u32 = 10;
/// A bounded hardware operation exceeded its deadline.
pub const WEIRD_TIMEOUT: u32 = 11;
/// Diretta: use the pins that the circuit gives the peripheral.
pub const WEIRD_PIN_ANY: u32 = 0xffff_ffff;
/// WeirdCanFrame.flags bit: the identifier has 29 bits instead of 11.
pub const WEIRD_CAN_EXTENDED: u32 = 1;
/// WeirdCanFrame.flags bit: a request for data, which carries none.
pub const WEIRD_CAN_REMOTE: u32 = 2;
/// Digital input without a pull resistor.
pub const WEIRD_INPUT: u32 = 0;
/// Digital input with a pull-up.
pub const WEIRD_INPUT_PULL_UP: u32 = 1;
/// Digital input with a pull-down.
pub const WEIRD_INPUT_PULL_DOWN: u32 = 2;
/// Push-pull output.
pub const WEIRD_OUTPUT: u32 = 3;
/// PIOC program SRAM in 16-bit words. Word 0 is never executed.
pub const WEIRD_PIOC_WORDS: u32 = 2048;
/// PIOC shared data registers (`SFR_DATA_REG0..31`).
pub const WEIRD_PIOC_DATA_REGISTERS: u32 = 32;
/// weird_power_deep_sleep mode: stop. SRAM and registers are kept; clocks stop.
pub const WEIRD_POWER_STOP: u32 = 0;
/// weird_power_deep_sleep mode: standby. Stop with the regulator in low-power mode.
pub const WEIRD_POWER_STANDBY: u32 = 1;
/// Wake flag: the timeout elapsed.
pub const WEIRD_WAKE_TIMER: u32 = 1;
/// Wake flag: the requested pin edge occurred.
pub const WEIRD_WAKE_PIN: u32 = 2;
/// Wake flag: another wake line fired, such as a pin with an attached interrupt.
pub const WEIRD_WAKE_OTHER: u32 = 4;
/// No pad: an op-amp's inverting input stays internal (PGA modes).
pub const WEIRD_NO_PIN: u32 = 0xffff_ffff;
/// Bytes an I2C target receives or replies per transaction; further received
/// bytes are acknowledged and dropped, further read bytes are 0xff.
pub const WEIRD_I2C_TARGET_BUFFER: u32 = 64;
/// Maximum byte buffer processed by one nonblocking UART call.
pub const WEIRD_MAX_TRANSFER: u32 = 4096;
/// Erase block size of D121 storage partitions. Query weird_storage_block_size
/// for the installed partition; CH32X035 uses 256-byte blocks.
pub const WEIRD_STORAGE_BLOCK_SIZE: u32 = 4096;

/// HID report IDs and bits of weird_usb_hid_reports: the mouse report (ID 1).
pub const WEIRD_HID_MOUSE: u32 = 1;
/// Keyboard input and LED output report (ID 2).
pub const WEIRD_HID_KEYBOARD: u32 = 2;
/// Consumer-control report (ID 3).
pub const WEIRD_HID_CONSUMER: u32 = 3;
/// Gamepad report (ID 4).
pub const WEIRD_HID_GAMEPAD: u32 = 4;
/// USB-PD sink states reported in WeirdUsbPdStatus.state: no source on CC.
pub const WEIRD_USB_PD_DETACHED: u32 = 0;
/// Waiting for Source_Capabilities.
pub const WEIRD_USB_PD_WAIT_CAPABILITIES: u32 = 1;
/// Request sent, waiting for Accept.
pub const WEIRD_USB_PD_WAIT_ACCEPT: u32 = 2;
/// Accepted; the source is changing VBUS. No contract is valid.
pub const WEIRD_USB_PD_TRANSITION: u32 = 3;
/// Explicit contract in place.
pub const WEIRD_USB_PD_READY: u32 = 4;
/// The source did not answer PD after repeated hard resets: 5 V only.
pub const WEIRD_USB_PD_NO_PD: u32 = 5;
/// WeirdUsbPdStatus.events bit: a new explicit contract.
pub const WEIRD_USB_PD_EVENT_CONTRACT: u32 = 1;
/// Event: a hard reset was sent or received; VBUS returns to 5 V.
pub const WEIRD_USB_PD_EVENT_HARD_RESET: u32 = 2;
/// Event: Source_Capabilities received.
pub const WEIRD_USB_PD_EVENT_CAPABILITIES: u32 = 4;
/// Event: the source left CC.
pub const WEIRD_USB_PD_EVENT_DETACHED: u32 = 8;
/// Event: the source rejected or deferred a request.
pub const WEIRD_USB_PD_EVENT_REJECTED: u32 = 16;
/// Event: a soft reset was sent or received; the contract ended.
pub const WEIRD_USB_PD_EVENT_SOFT_RESET: u32 = 32;

/// USB-PD sink snapshot. Events accumulate between calls and are cleared by
/// each weird_usbpd_status call.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeirdUsbPdStatus {
    /// WEIRD_OK or an error; other fields are zero on error.
    pub status: u32,
    /// One of the WEIRD_USB_PD_* states.
    pub state: u32,
    /// Contract voltage, or 0 without an explicit contract (Type-C 5 V default).
    pub millivolts: u32,
    /// Contract operating current, or 0 without an explicit contract.
    pub milliamps: u32,
    /// Source PDOs in the last Source_Capabilities.
    pub source_pdos: u32,
    /// Hard resets sent or received since the sink started.
    pub hard_resets: u32,
    /// WEIRD_USB_PD_EVENT_* bits since the previous status call.
    pub events: u32,
    /// Board limit (usb_pd.max_mv); requests are capped at it.
    pub max_millivolts: u32,
}

/// One CAN frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeirdCanFrame {
    /// 11-bit identifier, or 29-bit with WEIRD_CAN_EXTENDED.
    pub id: u32,
    /// WEIRD_CAN_* bits.
    pub flags: u32,
    /// Bytes of data, 0 to 8.
    pub len: u32,
    /// Data; bytes past len are zero.
    pub data: [u8; 8],
}

/// One active touch, within the board's configured coordinate bounds. ID follows the finger.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeirdContact {
    /// Controller tracking ID, stable while a finger remains down.
    pub id: u32,
    /// Horizontal display coordinate in pixels.
    pub x: u32,
    /// Vertical display coordinate in pixels.
    pub y: u32,
}

/// A fresh touch report. WOULD_BLOCK means keep the previous contacts;
/// OK with count=0 means all fingers were released. Unused slots are zero.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeirdTouchReport {
    /// WEIRD_OK, WOULD_BLOCK, or an error. Errors carry no contacts.
    pub status: u32,
    /// Number of active entries, at most five.
    pub count: u32,
    /// Active entries first, remaining slots zeroed.
    pub contacts: [WeirdContact; 5],
}

/// Installed display dimensions, or zero dimensions on error.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeirdDisplayInfo {
    /// WEIRD_OK or an error.
    pub status: u32,
    /// Visible width in pixels, zero on error.
    pub width: u32,
    /// Visible height in pixels, zero on error.
    pub height: u32,
}

/// Fixed-layout status and operation-specific result. No Rust enum crosses the ABI.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeirdResult {
    /// One of the WEIRD status constants. Future statuses must be treated as errors.
    pub status: u32,
    /// Handle, logical level, or transferred byte count; zero unless documented.
    pub value: u32,
}

/// Monotonic timestamp in microseconds. No wall-clock epoch. Rollover follows
/// the platform counter, after 2^62 microseconds on D121's 4 MHz 64-bit timer.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeirdTime {
    /// WEIRD_OK, WEIRD_BUSY or WEIRD_NOT_INITIALIZED.
    pub status: u32,
    /// Always zero. Reserved for a future ABI revision.
    pub reserved: u32,
    /// Timestamp on success; zero on error.
    pub micros: u64,
}

// These must also hold on the firmware target, not just in host C tests.
const _: () = {
    assert!(core::mem::size_of::<WeirdContact>() == 12);
    assert!(core::mem::size_of::<WeirdTouchReport>() == 68);
    assert!(core::mem::size_of::<WeirdCanFrame>() == 20);
    assert!(core::mem::size_of::<WeirdDisplayInfo>() == 12);
    assert!(core::mem::size_of::<WeirdResult>() == 8);
    assert!(core::mem::offset_of!(WeirdResult, value) == 4);
    assert!(core::mem::size_of::<WeirdTime>() == 16);
    assert!(core::mem::size_of::<WeirdUsbPdStatus>() == 32);
    assert!(core::mem::offset_of!(WeirdUsbPdStatus, max_millivolts) == 28);
    assert!(core::mem::offset_of!(WeirdTime, micros) == 8);
};
