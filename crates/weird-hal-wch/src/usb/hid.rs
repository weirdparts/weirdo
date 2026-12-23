//! HID report formats for the composite USB device.
//!
//! One HID interface carries every selected report on a single interrupt IN
//! endpoint, each prefixed by its fixed report ID (the Arduino HID layout:
//! mouse 1, keyboard 2). Keyboard LEDs arrive as SET_REPORT on EP0. The
//! descriptors are written from the HID 1.11 specification and usage tables.

/// Report set offered by the HID interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HidReports(u8);
#[cfg_attr(not(any(feature = "usb-hid", feature = "usb-midi")), allow(dead_code))]
impl HidReports {
    /// No HID interface.
    pub const NONE: Self = Self(0);
    /// Boot-layout keyboard: modifiers, reserved byte, six key usages; LED output.
    pub const KEYBOARD: Self = Self(1);
    /// Five buttons and relative X, Y and wheel.
    pub const MOUSE: Self = Self(2);
    /// One consumer-control usage (media keys) at a time.
    pub const CONSUMER: Self = Self(4);
    /// Sixteen buttons, four signed axes and a hat switch.
    pub const GAMEPAD: Self = Self(8);
    /// Both sets.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    /// Whether every report in `other` is offered.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
    /// No report offered.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    /// Raw bit set: keyboard 1, mouse 2, consumer 4, gamepad 8.
    pub const fn bits(self) -> u8 {
        self.0
    }
    /// The report set with these bits, ignoring unknown bits.
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 15)
    }
}

/// Report ID of the mouse report.
pub const MOUSE_ID: u8 = 1;
/// Report ID of the keyboard input and LED output reports.
pub const KEYBOARD_ID: u8 = 2;
/// Report ID of the consumer-control report.
pub const CONSUMER_ID: u8 = 3;
/// Report ID of the gamepad report.
pub const GAMEPAD_ID: u8 = 4;

#[rustfmt::skip]
const KEYBOARD: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, // Generic Desktop, Keyboard, Application
    0x85, KEYBOARD_ID,
    0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, // Keyboard page, Left Control..Right GUI
    0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, // 8 modifier bits
    0x75, 0x08, 0x95, 0x01, 0x81, 0x01, // reserved byte
    0x05, 0x08, 0x19, 0x01, 0x29, 0x05, // LED page, Num Lock..Kana
    0x75, 0x01, 0x95, 0x05, 0x91, 0x02, // 5 LED outputs
    0x75, 0x03, 0x95, 0x01, 0x91, 0x01, // output padding
    0x05, 0x07, 0x19, 0x00, 0x2a, 0xff, 0x00, // Keyboard page, usages 0..255
    0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x06, 0x81, 0x00, // 6-key array
    0xc0,
];
#[rustfmt::skip]
const MOUSE: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, // Generic Desktop, Mouse, Application
    0x85, MOUSE_ID,
    0x09, 0x01, 0xa1, 0x00, // Pointer, Physical
    0x05, 0x09, 0x19, 0x01, 0x29, 0x05, // Buttons 1..5
    0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x05, 0x81, 0x02,
    0x75, 0x03, 0x95, 0x01, 0x81, 0x01, // padding
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, // X, Y, Wheel
    0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, // relative -127..127
    0xc0, 0xc0,
];
#[rustfmt::skip]
const CONSUMER: &[u8] = &[
    0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, // Consumer page, Consumer Control, Application
    0x85, CONSUMER_ID,
    0x19, 0x00, 0x2a, 0xff, 0x03, 0x15, 0x00, 0x26, 0xff, 0x03, // usages 0..0x3ff
    0x75, 0x10, 0x95, 0x01, 0x81, 0x00, // one 16-bit array entry
    0xc0,
];
#[rustfmt::skip]
const GAMEPAD: &[u8] = &[
    0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, // Generic Desktop, Game Pad, Application
    0x85, GAMEPAD_ID,
    0x05, 0x09, 0x19, 0x01, 0x29, 0x10, // Buttons 1..16
    0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x10, 0x81, 0x02,
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x32, 0x09, 0x35, // X, Y, Z, Rz
    0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x04, 0x81, 0x02, // absolute -127..127
    0x09, 0x39, 0x15, 0x00, 0x25, 0x07, 0x35, 0x00, 0x46, 0x3b, 0x01, // Hat switch, 0..315 degrees
    0x65, 0x14, 0x75, 0x04, 0x95, 0x01, 0x81, 0x42, // 4 bits with a null state
    0x65, 0x00, 0x75, 0x04, 0x95, 0x01, 0x81, 0x01, // padding
    0xc0,
];

/// Report descriptor bytes, in report-ID order, plus input payload sizes.
const PARTS: [(HidReports, u8, &[u8], usize); 4] = [
    (HidReports::MOUSE, MOUSE_ID, MOUSE, 4),
    (HidReports::KEYBOARD, KEYBOARD_ID, KEYBOARD, 8),
    (HidReports::CONSUMER, CONSUMER_ID, CONSUMER, 2),
    (HidReports::GAMEPAD, GAMEPAD_ID, GAMEPAD, 7),
];
/// Space for the descriptor with every report selected.
pub const DESCRIPTOR_CAPACITY: usize =
    KEYBOARD.len() + MOUSE.len() + CONSUMER.len() + GAMEPAD.len();
/// Largest input report including its ID byte.
pub const MAX_REPORT: usize = 9;

/// Write the report descriptor for `reports` into `buffer`; returns its length.
pub fn compose(reports: HidReports, buffer: &mut [u8; DESCRIPTOR_CAPACITY]) -> usize {
    let mut len = 0;
    for (set, _, bytes, _) in PARTS {
        if reports.contains(set) {
            buffer[len..len + bytes.len()].copy_from_slice(bytes);
            len += bytes.len();
        }
    }
    len
}

/// Input payload size (without the ID byte) of an offered report.
pub fn input_len(reports: HidReports, id: u8) -> Option<usize> {
    PARTS
        .iter()
        .find(|p| p.1 == id && reports.contains(p.0))
        .map(|p| p.3)
}

/// Keyboard state: modifier bits (bit 0 Left Control .. bit 7 Right GUI) and
/// up to six pressed key usages from the HID Keyboard/Keypad page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyboardReport {
    /// Modifier bits.
    pub modifiers: u8,
    /// Pressed keys; zero entries are unused.
    pub keys: [u8; 6],
}
impl KeyboardReport {
    /// Wire payload after the report ID.
    pub fn bytes(&self) -> [u8; 8] {
        let k = self.keys;
        [self.modifiers, 0, k[0], k[1], k[2], k[3], k[4], k[5]]
    }
}

/// Mouse movement since the previous report and the held buttons
/// (bit 0 left, 1 right, 2 middle, 3 back, 4 forward).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseReport {
    /// Held buttons.
    pub buttons: u8,
    /// Relative X, -127..=127.
    pub x: i8,
    /// Relative Y, -127..=127.
    pub y: i8,
    /// Wheel detents, -127..=127.
    pub wheel: i8,
}
impl MouseReport {
    /// Wire payload after the report ID. -128 is sent as -127.
    pub fn bytes(&self) -> [u8; 4] {
        let c = |v: i8| v.max(-127) as u8;
        [self.buttons & 31, c(self.x), c(self.y), c(self.wheel)]
    }
}

/// Gamepad state. Hat: 0 = up, clockwise in 45 degree steps to 7; 8 or more is centered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GamepadReport {
    /// Buttons 1..16 in bits 0..15.
    pub buttons: u16,
    /// X, Y, Z and Rz axes, -127..=127.
    pub axes: [i8; 4],
    /// Hat direction, or 8 for centered.
    pub hat: u8,
}
impl Default for GamepadReport {
    fn default() -> Self {
        Self {
            buttons: 0,
            axes: [0; 4],
            hat: 8,
        }
    }
}
impl GamepadReport {
    /// Wire payload after the report ID.
    pub fn bytes(&self) -> [u8; 7] {
        let [lo, hi] = self.buttons.to_le_bytes();
        let a = self.axes.map(|v| v.max(-127) as u8);
        // Values outside the logical range 0..7 are the null (centered) state.
        let hat = if self.hat < 8 { self.hat } else { 15 };
        [lo, hi, a[0], a[1], a[2], a[3], hat]
    }
}

/// One consumer-control usage held down, e.g. 0xe9 Volume Increment; 0 releases.
pub fn consumer_bytes(usage: u16) -> [u8; 2] {
    (usage & 0x3ff).to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Walk short items and check each collection closes and every main item
    // has a report size/count, which catches transcription slips.
    fn check_items(bytes: &[u8]) -> (usize, usize) {
        let (mut i, mut depth, mut inputs, mut outputs) = (0, 0i32, 0, 0);
        let (mut size, mut count) = (0u32, 0u32);
        while i < bytes.len() {
            let prefix = bytes[i];
            let len = [0, 1, 2, 4][usize::from(prefix & 3)];
            let mut value = 0u32;
            for (k, b) in bytes[i + 1..i + 1 + len].iter().enumerate() {
                value |= u32::from(*b) << (8 * k);
            }
            match prefix & 0xfc {
                0xa0 => depth += 1,
                0xc0 => depth -= 1,
                0x74 => size = value,
                0x94 => count = value,
                0x80 => inputs += (size * count) as usize,
                0x90 => outputs += (size * count) as usize,
                _ => {}
            }
            assert!(depth >= 0);
            i += 1 + len;
        }
        assert_eq!((i, depth), (bytes.len(), 0));
        (inputs, outputs)
    }

    #[test]
    fn descriptors_match_report_sizes() {
        for (_, _, bytes, len) in PARTS {
            let (inputs, _) = check_items(bytes);
            assert_eq!(inputs, len * 8);
        }
        assert_eq!(check_items(KEYBOARD).1, 8);
        assert_eq!(KeyboardReport::default().bytes().len(), 8);
        assert_eq!(MouseReport::default().bytes().len(), 4);
        assert_eq!(GamepadReport::default().bytes().len(), 7);
        assert_eq!(MAX_REPORT, 1 + PARTS.iter().map(|p| p.3).max().unwrap());
    }

    #[test]
    fn compose_selects_reports_in_id_order() {
        let mut buffer = [0; DESCRIPTOR_CAPACITY];
        let all = HidReports::KEYBOARD
            .union(HidReports::MOUSE)
            .union(HidReports::CONSUMER)
            .union(HidReports::GAMEPAD);
        assert_eq!(compose(all, &mut buffer), DESCRIPTOR_CAPACITY);
        assert_eq!(&buffer[..MOUSE.len()], MOUSE);
        let gamepad = compose(HidReports::GAMEPAD, &mut buffer);
        assert_eq!(&buffer[..gamepad], GAMEPAD);
        assert_eq!(input_len(HidReports::GAMEPAD, GAMEPAD_ID), Some(7));
        assert_eq!(input_len(HidReports::GAMEPAD, KEYBOARD_ID), None);
        assert_eq!(input_len(all, 9), None);
        assert_eq!(HidReports::from_bits(0xff), all);
    }

    #[test]
    fn reports_clamp_to_logical_ranges() {
        let mouse = MouseReport {
            buttons: 0xff,
            x: -128,
            y: 5,
            wheel: -1,
        };
        assert_eq!(mouse.bytes(), [31, 0x81, 5, 0xff]);
        let pad = GamepadReport {
            buttons: 0x8001,
            axes: [-128, 127, 0, -1],
            hat: 9,
        };
        assert_eq!(pad.bytes(), [1, 0x80, 0x81, 0x7f, 0, 0xff, 15]);
        assert_eq!(GamepadReport::default().bytes()[6], 15);
        assert_eq!(consumer_bytes(0xe9), [0xe9, 0]);
        let keys = KeyboardReport {
            modifiers: 2,
            keys: [4, 5, 0, 0, 0, 0],
        };
        assert_eq!(keys.bytes(), [2, 0, 4, 5, 0, 0, 0, 0]);
    }
}
