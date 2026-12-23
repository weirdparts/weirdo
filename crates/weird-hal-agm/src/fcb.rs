//! The fabric RC oscillator's settings, read and rewritten at run time through
//! the configuration block's I/O chain (address 0x400), without reloading the
//! fabric image.
//!
//! The PLL's own chain (0x401) is deliberately not offered. On the Diretta each
//! read of it moved the live PLL settings by one bit and a write did not take,
//! so three reads stopped the chip, debugger included, until a power cycle.
//! Change the PLL by loading an image built for the new rate.
//!
//! A board without a crystal runs the PLL from the RC oscillator
//! (`pll_input = "oscillator"` under `[fabric]`), and [`OscillatorTrim`]
//! keeps it on frequency from the host's USB frames.

use core::ptr::{read_volatile, write_volatile};

const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;
const CTRL: *mut u32 = 0x4001_0000 as *mut u32;
const ADDR: *mut u32 = 0x4001_0004 as *mut u32;
const DATA: *mut u32 = 0x4001_0008 as *mut u32;

const WRITE: u32 = 1 << 1;
const READ: u32 = 1 << 2;
const UPDATE: u32 = 1 << 3;

const IO_CHAIN: u32 = 0x400;

fn read_chain<const W: usize>(address: u32) -> [u32; W] {
    let mut words = [0; W];
    // SAFETY: the configuration block's chain registers; reading a chain does
    // not change the fabric.
    unsafe {
        write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | 1);
        write_volatile(ADDR, address);
        write_volatile(CTRL, READ);
        for word in &mut words {
            *word = read_volatile(DATA);
        }
    }
    words
}

fn write_chain(address: u32, words: &[u32]) {
    // SAFETY: the configuration block's chain registers; the caller's type
    // holds a whole chain read back from the device.
    unsafe {
        write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | 1);
        write_volatile(ADDR, address);
        write_volatile(CTRL, WRITE | UPDATE);
        for &word in words {
            write_volatile(DATA, word);
        }
    }
}

fn field(words: &[u32], bit: usize, width: usize) -> u32 {
    (0..width).fold(0, |value, n| {
        let at = bit + n;
        value | ((words[at / 32] >> (at % 32)) & 1) << n
    })
}

fn set_field(words: &mut [u32], bit: usize, width: usize, value: u32) {
    for n in 0..width {
        let at = bit + n;
        words[at / 32] = words[at / 32] & !(1 << (at % 32)) | ((value >> n) & 1) << (at % 32);
    }
}

/// The I/O chain, which also holds the fabric RC oscillator's settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct IoConfig(pub [u32; 27]);

const OSC_BIT: usize = 52 * 8;

impl IoConfig {
    /// Read the I/O chain.
    pub fn read() -> Self {
        Self(read_chain::<27>(IO_CHAIN))
    }

    /// Write the chain back.
    pub fn write(&self) {
        write_chain(IO_CHAIN, &self.0);
    }

    fn oscillator(&self) -> u32 {
        let byte = |n: usize| (field(&self.0, OSC_BIT + 8 * n, 8) as u8).reverse_bits() as u32;
        byte(0) | byte(1) << 8
    }

    fn set_oscillator(&mut self, value: u32) {
        for n in 0..2 {
            let byte = ((value >> (8 * n)) as u8).reverse_bits() as u32;
            set_field(&mut self.0, OSC_BIT + 8 * n, 8, byte);
        }
    }

    /// The RC oscillator's 7-bit calibration.
    pub fn rc_calibration(&self) -> u8 {
        ((self.oscillator() >> 7) & 0x7f) as u8
    }

    /// Set the RC oscillator's calibration; takes effect on [`IoConfig::write`].
    pub fn set_rc_calibration(&mut self, calibration: u8) {
        let value = self.oscillator() & !(0x7f << 7) | u32::from(calibration & 0x7f) << 7;
        self.set_oscillator(value);
    }

    /// Whether the RC oscillator runs.
    pub fn rc_enabled(&self) -> bool {
        self.oscillator() & 1 << 14 != 0
    }
}

/// Keeps the RC oscillator, and the PLL and system clock built on it, on
/// frequency against the host's 1 ms USB frames, as AGM's crystal-less USB
/// example does. Call [`OscillatorTrim::update`] from the program's USB loop.
///
/// It counts machine-timer ticks over 256 frames and moves the calibration
/// one step when the clock is more than 0.25% off. On the Diretta one step is
/// about 0.46%, so the clock settles within 0.25% of its nominal rate, inside
/// USB full speed's tolerance.
pub struct OscillatorTrim {
    ticks_per_frame: u32,
    start: Option<(u16, u64)>,
}

const TRIM_FRAMES: u32 = 256;

impl OscillatorTrim {
    /// Trim for a system clock of `system_clock_hz` (`board::FABRIC_CLOCK_HZ`).
    pub fn new(system_clock_hz: u32) -> Self {
        Self {
            ticks_per_frame: system_clock_hz / 1000,
            start: None,
        }
    }

    /// Note the current USB frame number ([`crate::usb::UsbSerial::frame`]).
    /// Returns the new calibration when it changed it.
    pub fn update(&mut self, frame: u16) -> Option<u8> {
        let now = crate::system::mtime() * (u64::from(crate::system::mtime_prescaler()) + 1);
        let Some((first, then)) = self.start else {
            self.start = Some((frame, now));
            return None;
        };
        let frames = u32::from(frame.wrapping_sub(first) & 0x7ff);
        if frames == 0 {
            // Frame numbers stop while suspended; start again from here.
            self.start = Some((frame, now));
            return None;
        }
        if frames < TRIM_FRAMES {
            return None;
        }
        self.start = Some((frame, now));
        let expected = u64::from(frames * self.ticks_per_frame);
        let counted = now - then;
        // A window longer than the frame counter's 2.048 s wrap, or a stall,
        // is no measurement.
        if counted.abs_diff(expected) > expected / 10 {
            return None;
        }
        let step: i8 = if counted * 400 < expected * 399 {
            1
        } else if counted * 400 > expected * 401 {
            -1
        } else {
            return None;
        };
        let mut config = IoConfig::read();
        let calibration = config.rc_calibration().checked_add_signed(step)?;
        if calibration > 0x7f {
            return None;
        }
        config.set_rc_calibration(calibration);
        config.write();
        Some(calibration)
    }
}
