//! CAN0, the processor's CAN 2.0B controller (SJA1000 PeliCAN registers).
//!
//! The controller has no pins of its own. The fabric image carries its
//! transmit and receive lines to pads, for a transceiver, so a handle comes
//! from a `can0` core in the project's fabric.

use core::ptr::{read_volatile, write_volatile};

const APB_RESET: *mut u32 = 0x0300_0040 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;
const ENABLE: u32 = 1 << 26;
/// `(GPIO port, bit)` of the transmit and receive lanes.
const LANES: [(usize, u32); 2] = [(8, 7), (7, 3)];

const BASE: usize = 0x4002_a000;
const MOD: *mut u32 = BASE as *mut u32;
const CMR: *mut u32 = (BASE + 0x04) as *mut u32;
const SR: *const u32 = (BASE + 0x08) as *const u32;
const BTR0: *mut u32 = (BASE + 0x18) as *mut u32;
const BTR1: *mut u32 = (BASE + 0x1c) as *mut u32;
const OCR: *mut u32 = (BASE + 0x20) as *mut u32;
const RXERR: *mut u32 = (BASE + 0x38) as *mut u32;
const TXERR: *mut u32 = (BASE + 0x3c) as *mut u32;
const FRAME: *mut u32 = (BASE + 0x40) as *mut u32;
const ACR: *mut u32 = (BASE + 0x40) as *mut u32;
const AMR: *mut u32 = (BASE + 0x50) as *mut u32;

const MOD_RESET: u32 = 1;
const MOD_SELF_TEST: u32 = 1 << 2;
const MOD_SINGLE_FILTER: u32 = 1 << 3;
const CMR_TRANSMIT: u32 = 1;
const CMR_RELEASE: u32 = 1 << 2;
const CMR_CLEAR_OVERRUN: u32 = 1 << 3;
const CMR_SELF_RECEIVE: u32 = 1 << 4;
const SR_RECEIVED: u32 = 1;
const SR_OVERRUN: u32 = 1 << 1;
const SR_TX_FREE: u32 = 1 << 2;
const SR_BUS_OFF: u32 = 1 << 7;
const OCR_NORMAL: u32 = 0b10;
const FRAME_EXTENDED: u32 = 1 << 7;
const FRAME_REMOTE: u32 = 1 << 6;

/// One CAN frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Frame {
    /// 11-bit standard or 29-bit extended identifier.
    pub id: u32,
    /// The identifier is 29 bits.
    pub extended: bool,
    /// A remote frame: a request with no data.
    pub remote: bool,
    /// Data length, 0 to 8.
    pub len: u8,
    /// Data; bytes past `len` are not sent.
    pub data: [u8; 8],
}

impl Frame {
    /// A data frame with a standard identifier.
    pub fn new(id: u16, data: &[u8]) -> Self {
        let len = data.len().min(8);
        let mut bytes = [0; 8];
        bytes[..len].copy_from_slice(&data[..len]);
        Self {
            id: u32::from(id) & 0x7ff,
            extended: false,
            remote: false,
            len: len as u8,
            data: bytes,
        }
    }

    /// The data bytes.
    pub fn data(&self) -> &[u8] {
        &self.data[..usize::from(self.len.min(8))]
    }
}

/// The processor's CAN0.
pub struct Can {
    clock_hz: u32,
    self_test: bool,
    /// Acceptance code and mask bytes; a set mask bit is "don't care".
    filter: ([u32; 4], [u32; 4]),
}

impl Can {
    /// Reset the controller and start it at `bitrate`, accepting every frame.
    ///
    /// # Safety
    /// The loaded fabric image must route CAN0 to pads, `clock_hz` must be the
    /// current system clock, and no other handle to it may exist.
    pub unsafe fn new(clock_hz: u32, bitrate: u32) -> Self {
        // SAFETY: fixed registers of this part, owned through this handle.
        unsafe {
            write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | ENABLE);
            for lane in LANES {
                crate::uart::peripheral_lane(lane);
            }
            write_volatile(APB_RESET, read_volatile(APB_RESET) | ENABLE);
            write_volatile(APB_RESET, read_volatile(APB_RESET) & !ENABLE);
        }
        let mut can = Self {
            clock_hz,
            self_test: false,
            filter: ([0; 4], [0xff; 4]),
        };
        can.set_bitrate(bitrate);
        can
    }

    fn configure(&mut self, change: impl FnOnce()) {
        // SAFETY: registers owned through this handle.
        unsafe {
            write_volatile(MOD, MOD_RESET);
            change();
            for index in 0..4 {
                write_volatile(ACR.add(index), self.filter.0[index]);
                write_volatile(AMR.add(index), self.filter.1[index]);
            }
            write_volatile(RXERR, 0);
            write_volatile(TXERR, 0);
            let mode = MOD_SINGLE_FILTER | if self.self_test { MOD_SELF_TEST } else { 0 };
            write_volatile(MOD, mode);
        }
    }

    /// Set the bit rate and return the rate set. A bit is 10 to 25 time
    /// quanta of 2 to 128 system clocks, sampled at about 75 %.
    pub fn set_bitrate(&mut self, bitrate: u32) -> u32 {
        let bitrate = bitrate.max(1);
        let mut best = (u32::MAX, 0, 10);
        for quanta in (10..=25).rev() {
            let prescale = (self.clock_hz / (2 * quanta * bitrate)).clamp(1, 64);
            let actual = self.clock_hz / (2 * quanta * prescale);
            let error = actual.abs_diff(bitrate);
            if error < best.0 {
                best = (error, prescale, quanta);
            }
        }
        let (_, prescale, quanta) = best;
        let after = (quanta / 4).max(quanta.saturating_sub(17)).clamp(2, 8);
        let before = quanta - 1 - after;
        self.configure(|| {
            // SAFETY: registers owned through this handle, in reset mode.
            unsafe {
                write_volatile(BTR0, prescale - 1);
                write_volatile(BTR1, (after - 1) << 4 | (before - 1));
                write_volatile(OCR, OCR_NORMAL);
            }
        });
        self.clock_hz / (2 * quanta * prescale)
    }

    /// Receive only standard frames whose identifier matches `id` in every
    /// bit clear in `ignore` (11 bits). Extended frames are matched on their
    /// top 11 identifier bits. `accept_all` undoes it.
    pub fn set_filter(&mut self, id: u16, ignore: u16) {
        let (id, ignore) = (u32::from(id & 0x7ff), u32::from(ignore & 0x7ff));
        self.filter = (
            [id >> 3, (id & 7) << 5, 0, 0],
            [ignore >> 3, (ignore & 7) << 5 | 0x1f, 0xff, 0xff],
        );
        self.configure(|| ());
    }

    /// Receive only extended frames whose 29-bit identifier matches `id` in
    /// every bit clear in `ignore`.
    pub fn set_extended_filter(&mut self, id: u32, ignore: u32) {
        let (id, ignore) = (id & 0x1fff_ffff, ignore & 0x1fff_ffff);
        let split = |v: u32| [v >> 21, (v >> 13) & 0xff, (v >> 5) & 0xff, (v & 0x1f) << 3];
        let mut mask = split(ignore);
        mask[3] |= 0x7;
        self.filter = (split(id), mask);
        self.configure(|| ());
    }

    /// Receive every frame.
    pub fn accept_all(&mut self) {
        self.filter = ([0; 4], [0xff; 4]);
        self.configure(|| ());
    }

    /// In self-test mode a transmitted frame needs no acknowledgement from
    /// another node and is received by this controller too.
    pub fn set_self_test(&mut self, on: bool) {
        self.self_test = on;
        self.configure(|| ());
    }

    /// Queue a frame. Returns `false` while the previous one is still being sent.
    pub fn transmit(&mut self, frame: &Frame) -> bool {
        // SAFETY: registers owned through this handle.
        unsafe {
            if read_volatile(SR) & SR_TX_FREE == 0 {
                return false;
            }
            let len = u32::from(frame.len.min(8));
            let mut info = if frame.remote { FRAME_REMOTE } else { 0 } | len;
            let id = frame.id;
            let header: &[u32] = if frame.extended {
                info |= FRAME_EXTENDED;
                &[id >> 21, id >> 13, id >> 5, id << 3]
            } else {
                &[id >> 3, id << 5]
            };
            write_volatile(FRAME, info);
            for (index, byte) in header.iter().enumerate() {
                write_volatile(FRAME.add(1 + index), byte & 0xff);
            }
            let start = 1 + header.len();
            for index in 0..len as usize {
                write_volatile(FRAME.add(start + index), u32::from(frame.data[index]));
            }
            let command = if self.self_test {
                CMR_SELF_RECEIVE
            } else {
                CMR_TRANSMIT
            };
            write_volatile(CMR, command);
        }
        true
    }

    /// The next received frame, if there is one.
    pub fn receive(&mut self) -> Option<Frame> {
        // SAFETY: registers owned through this handle.
        unsafe {
            let status = read_volatile(SR);
            if status & SR_OVERRUN != 0 {
                write_volatile(CMR, CMR_CLEAR_OVERRUN);
            }
            if status & SR_RECEIVED == 0 {
                return None;
            }
            let info = read_volatile(FRAME);
            let byte = |index: usize| read_volatile(FRAME.add(index)) & 0xff;
            let mut frame = Frame {
                extended: info & FRAME_EXTENDED != 0,
                remote: info & FRAME_REMOTE != 0,
                len: (info & 0x0f).min(8) as u8,
                ..Frame::default()
            };
            let start = if frame.extended {
                frame.id = byte(1) << 21 | byte(2) << 13 | byte(3) << 5 | byte(4) >> 3;
                5
            } else {
                frame.id = byte(1) << 3 | byte(2) >> 5;
                3
            };
            if !frame.remote {
                for index in 0..usize::from(frame.len) {
                    frame.data[index] = byte(start + index) as u8;
                }
            }
            write_volatile(CMR, CMR_RELEASE);
            Some(frame)
        }
    }

    /// Receive and transmit error counters.
    pub fn errors(&self) -> (u8, u8) {
        // SAFETY: registers owned through this handle.
        unsafe { (read_volatile(RXERR) as u8, read_volatile(TXERR) as u8) }
    }

    /// The controller has left the bus after too many errors. Setting the
    /// bit rate or self-test mode brings it back.
    pub fn is_bus_off(&self) -> bool {
        // SAFETY: registers owned through this handle.
        unsafe { read_volatile(SR) & SR_BUS_OFF != 0 }
    }

    /// The status register, for diagnosis.
    pub fn status(&self) -> u32 {
        // SAFETY: registers owned through this handle.
        unsafe { read_volatile(SR) }
    }
}
