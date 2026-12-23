//! Compact serial status shared by the UI and reporting task.
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
use weird_gt911::Contacts;

pub struct Telemetry {
    status: AtomicU32,
    frames: AtomicU32,
    heartbeat: AtomicU32,
    touches: AtomicU32,
    releases: AtomicU32,
    contact: AtomicU32,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl Telemetry {
    pub const fn new() -> Self {
        Self {
            status: AtomicU32::new(0),
            frames: AtomicU32::new(0),
            heartbeat: AtomicU32::new(0),
            touches: AtomicU32::new(0),
            releases: AtomicU32::new(0),
            contact: AtomicU32::new(0),
        }
    }

    pub fn contacts(&self, previous: &Contacts, next: &Contacts) {
        let count = next.len() as u32;
        let ids = next.ids();
        let peak = ((self.contact.load(Relaxed) >> 8) & 0xff).max(count);
        self.releases
            .fetch_add((previous.ids() & !ids).count_ones(), Relaxed);
        self.touches.fetch_add(count, Relaxed);
        self.contact
            .store((ids << 16) | (peak << 8) | count, Relaxed);
    }

    pub fn presented(&self) {
        self.frames.fetch_add(1, Relaxed);
        self.status.store(1, Relaxed);
    }

    pub fn failed(&self, code: u32) {
        self.status.store(code, Relaxed);
    }

    /// Count each 10 ms heartbeat and report every hundred ticks.
    pub fn tick(&self) -> bool {
        self.heartbeat
            .fetch_add(1, Relaxed)
            .wrapping_add(1)
            .is_multiple_of(100)
    }

    pub fn line(&self) -> [u8; 59] {
        // Both tasks are cooperative. The UI never yields during an update,
        // and this snapshot completes before the UART write can yield.
        let values = [
            &self.status,
            &self.frames,
            &self.heartbeat,
            &self.touches,
            &self.releases,
            &self.contact,
        ];
        let mut line = [b' '; 59];
        line[..3].copy_from_slice(b"UI ");
        for (index, value) in values.into_iter().enumerate() {
            hex(
                value.load(Relaxed),
                &mut line[3 + index * 9..11 + index * 9],
            );
        }
        line[57..].copy_from_slice(b"\r\n");
        line
    }
}

pub(crate) fn hex(value: u32, digits: &mut [u8]) {
    for (digit, byte) in digits.iter_mut().enumerate() {
        *byte = b"0123456789abcdef"[((value >> ((7 - digit) * 4)) & 15) as usize];
    }
}
