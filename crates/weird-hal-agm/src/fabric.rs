//! The FPGA fabric: loading an image and talking to the cores in it.
//!
//! A project lists its cores in `weird.toml`. `weirdo build` turns them into
//! one fabric image, and the generated `board::init()` loads that image and
//! returns one handle per core. Nothing here is normally called by hand.

use core::ptr::{read_volatile, write_volatile};

const CLK_CNTL: *mut u32 = 0x0300_000c as *mut u32;
const SWJ_CNTL: *mut u32 = 0x0300_0014 as *mut u32;
const APB_ENABLE: *mut u32 = 0x0300_0060 as *mut u32;
const FCB_CTRL: *mut u32 = 0x4001_0000 as *mut u32;
const FCB_AUTO: *mut u32 = 0x4001_000c as *mut u32;
const FCB_STAT: *const u32 = 0x4001_0010 as *const u32;

const CLK_SOURCE: u32 = 0x3;
const CLK_SOURCE_PLL: u32 = 2;
const CLK_HSE_ON: u32 = 1 << 2;
const CLK_HSE_READY: u32 = 1 << 4;
const CLK_PLL_ON: u32 = 1 << 5;
const CLK_FLASH_DIVIDER: u32 = 0xff00;
const FLASH_MAX_HZ: u32 = 100_000_000;
const READY_SPINS: u32 = 2_000_000;

/// Status the configuration block reports for an accepted image.
pub const CONFIGURED: u32 = 0x000f_0002;
/// A fabric image: an 8-byte header and the raw configuration, in words.
pub const IMAGE_WORDS: usize = 24_986;
/// Nominal internal oscillator, used when the PLL does not lock.
pub const RC_HZ: u32 = 14_470_000;

fn wait(mask: u32) -> bool {
    for _ in 0..READY_SPINS {
        // SAFETY: CLK_CNTL is a readable system register.
        if unsafe { read_volatile(CLK_CNTL) } & mask != 0 {
            return true;
        }
    }
    false
}

/// Load a fabric image and move the system clock to the PLL it configures.
///
/// Returns the system clock in hertz: `pll_hz`, the rate the image's PLL was
/// built for, or the internal oscillator's if the PLL does not lock. The
/// configuration status and the clock
/// register are left in words 4 and 5 of the diagnostic mailbox. If the image
/// is refused, this does not return: the cores do not exist, and a read of
/// their registers would hang the bus.
///
/// # Safety
/// `image` must point to [`IMAGE_WORDS`] readable words holding an image built
/// for this part. Call once, before anything uses the fabric or the pins it
/// drives. With `release_jtag` the JTAG-only pins IO26, IO27 and IO28 are
/// handed to the fabric; SWD keeps working.
#[cfg(not(browser))]
pub unsafe fn start(image: *const u32, release_jtag: bool, pll_hz: u32) -> u32 {
    // SAFETY: the caller supplies IMAGE_WORDS valid words for this device.
    unsafe {
        start_from_words(
            (0..IMAGE_WORDS).map(|index| read_volatile(image.add(index))),
            release_jtag,
            pll_hz,
        )
    }
}

/// Stream a fabric configuration without reserving a 100 KiB SRAM buffer.
///
/// # Safety
/// Supply exactly IMAGE_WORDS words for this part, with the clock and pad
/// assignments promised by the generated board, as for [`start`].
#[cfg(not(browser))]
pub unsafe fn start_from_words(
    mut words: impl Iterator<Item = u32>,
    release_jtag: bool,
    pll_hz: u32,
) -> u32 {
    // SAFETY: fixed system and configuration registers of this part; the
    // caller vouches for the image.
    unsafe {
        // The stream is clocked from the internal oscillator.
        write_volatile(
            CLK_CNTL,
            read_volatile(CLK_CNTL) & !(CLK_SOURCE | CLK_HSE_ON | CLK_PLL_ON),
        );
        write_volatile(APB_ENABLE, read_volatile(APB_ENABLE) | 1);
        write_volatile(FCB_CTRL, 1 << 6);
        for _ in 0..IMAGE_WORDS {
            write_volatile(FCB_AUTO, words.next().expect("truncated circuit"));
        }
        let status = read_volatile(FCB_STAT);
        crate::DIAGNOSTIC.add(4).write_volatile(status);
        crate::DIAGNOSTIC
            .add(5)
            .write_volatile(read_volatile(CLK_CNTL));
        if status != CONFIGURED {
            loop {
                core::hint::spin_loop();
            }
        }
        let mut clock = RC_HZ;
        // Flash reads at most 100 MHz: divide its clock before the PLL drives it.
        let divider = (pll_hz.saturating_sub(1) / FLASH_MAX_HZ).min(15);
        write_volatile(
            CLK_CNTL,
            read_volatile(CLK_CNTL) & !CLK_FLASH_DIVIDER | divider << 8 | divider << 12,
        );
        write_volatile(CLK_CNTL, read_volatile(CLK_CNTL) | CLK_HSE_ON);
        if wait(CLK_HSE_READY) {
            write_volatile(CLK_CNTL, read_volatile(CLK_CNTL) | CLK_PLL_ON);
            if crate::system::wait_for_pll() {
                write_volatile(
                    CLK_CNTL,
                    (read_volatile(CLK_CNTL) & !CLK_SOURCE) | CLK_SOURCE_PLL,
                );
                clock = pll_hz;
            }
        }
        crate::DIAGNOSTIC
            .add(5)
            .write_volatile(read_volatile(CLK_CNTL));
        if release_jtag {
            write_volatile(SWJ_CNTL, 0x1c);
        }
        #[cfg(feature = "embassy-time-driver")]
        crate::time_driver::init(clock);
        clock
    }
}

/// A core with no registers, such as a fixed blinker. It runs by itself.
pub struct Core {
    _private: (),
}

impl Core {
    /// # Safety
    /// The loaded fabric image must contain the core this stands for.
    pub const unsafe fn new() -> Self {
        Self { _private: () }
    }
}

/// `N` 32-bit registers of one core on the processor's bus.
pub struct Registers<const N: usize> {
    base: *mut u32,
}

// SAFETY: the registers are device memory owned through this handle.
unsafe impl<const N: usize> Send for Registers<N> {}

impl<const N: usize> Registers<N> {
    /// # Safety
    /// The loaded fabric image must decode `N` registers at `base`, and no
    /// other handle may cover them.
    pub const unsafe fn at(base: usize) -> Self {
        Self {
            base: base as *mut u32,
        }
    }

    /// Read register `index`.
    pub fn read(&self, index: usize) -> u32 {
        assert!(index < N);
        // SAFETY: in bounds of the block this handle owns.
        unsafe { self.base.add(index).read_volatile() }
    }

    /// Write register `index`.
    pub fn write(&mut self, index: usize, value: u32) {
        assert!(index < N);
        // SAFETY: in bounds of the block this handle owns.
        unsafe { self.base.add(index).write_volatile(value) }
    }
}

/// Name the registers of a core.
///
/// ```ignore
/// weird_hal::chip::fabric::registers! {
///     /// Driver for `fabric/counter.v`.
///     pub struct Counter: 2 {
///         0 => limit / set_limit,
///         1 => count,
///     }
/// }
/// let mut counter = Counter::from(board.fabric.counter);
/// counter.set_limit(1000);
/// ```
///
/// `name / set_name` makes a reader and a writer; a single name makes a reader.
#[macro_export]
macro_rules! fabric_registers {
    ($(#[$meta:meta])* $vis:vis struct $name:ident : $count:literal {
        $($index:literal => $get:ident $(/ $set:ident)?),* $(,)?
    }) => {
        $(#[$meta])*
        $vis struct $name($crate::fabric::Registers<$count>);
        impl From<$crate::fabric::Registers<$count>> for $name {
            fn from(registers: $crate::fabric::Registers<$count>) -> Self {
                Self(registers)
            }
        }
        impl $name {
            $(
                #[doc = concat!("Read register ", stringify!($index), ".")]
                pub fn $get(&self) -> u32 {
                    self.0.read($index)
                }
                $(
                    #[doc = concat!("Write register ", stringify!($index), ".")]
                    pub fn $set(&mut self, value: u32) {
                        self.0.write($index, value)
                    }
                )?
            )*
        }
    };
}
pub use fabric_registers as registers;

/// A `dac0` or `dac1` core: the chip's DAC0, whose output is pin IO11, or
/// DAC1, whose output is pin IO12.
pub struct Dac {
    registers: Registers<2>,
}

impl Dac {
    /// Full scale, which gives the converter's reference voltage.
    pub const FULL_SCALE: u32 = 1024;

    /// # Safety
    /// As [`Registers::at`], for a `dac0` or `dac1` core.
    pub const unsafe fn at(base: usize) -> Self {
        Self {
            // SAFETY: forwarded to the caller.
            registers: unsafe { Registers::at(base) },
        }
    }

    /// Output `value` / 1024 of the reference voltage (`value` up to 1023)
    /// and turn the converter on. `buffered` drives the pin through the
    /// output buffer.
    pub fn set(&mut self, value: u32, buffered: bool) {
        self.registers.write(0, value.min(Self::FULL_SCALE - 1));
        self.registers.write(1, 1 | (buffered as u32) << 1);
    }

    /// Turn the converter off.
    pub fn stop(&mut self) {
        self.registers.write(1, 0);
    }

    /// The value last set.
    pub fn value(&self) -> u32 {
        self.registers.read(0)
    }
}

/// An `adc0`, `adc1` or `adc2` core: one of the chip's three ADCs, converting
/// continuously, one input or a sequence of up to 16. All three take the same
/// inputs. Inputs 0 to 3 are pins IO7 to IO10, 4 is IO11 (DAC0's output), 5 is
/// IO12 (DAC1's output), and 6 and 7 are IO13 and IO14.
pub struct Adc {
    registers: Registers<8>,
    clock_hz: u32,
    line: u8,
}

impl Adc {
    /// Full scale, which reads the converter's reference voltage.
    pub const FULL_SCALE: u32 = 4096;
    /// The most inputs [`scan`](Self::scan) steps through.
    pub const MAX_SEQUENCE: usize = 16;
    const CONVERTER_HZ: u32 = 1_000_000;
    const ENABLE: u32 = 1;
    const DMA: u32 = 1 << 1;

    /// # Safety
    /// As [`Registers::at`], for core `adcN` with `line` = N, clocked at
    /// `clock_hz`.
    pub const unsafe fn at(base: usize, clock_hz: u32, line: u8) -> Self {
        Self {
            // SAFETY: forwarded to the caller.
            registers: unsafe { Registers::at(base) },
            clock_hz,
            line,
        }
    }

    fn control(&self, input: u8) -> u32 {
        let divider = self
            .clock_hz
            .div_ceil(2 * Self::CONVERTER_HZ)
            .clamp(1, 0x100)
            - 1;
        Self::ENABLE | ((input as u32 + 1) & 31) << 8 | divider << 16
    }

    fn count(&self) -> u8 {
        (self.registers.read(1) >> 16) as u8
    }

    /// Convert `input` (0 to 20) continuously.
    pub fn start(&mut self, input: u8) {
        self.registers.write(2, 0);
        let control = self.control(input);
        self.registers.write(0, control);
    }

    /// Convert each of `inputs` in turn, over and over; up to
    /// [`MAX_SEQUENCE`](Self::MAX_SEQUENCE) are used. [`sample`](Self::sample)
    /// gives a result with the input it came from.
    pub fn scan(&mut self, inputs: &[u8]) {
        self.registers.write(0, 0);
        let inputs = &inputs[..inputs.len().min(Self::MAX_SEQUENCE)];
        let mut words = [0u32; 4];
        for (i, input) in inputs.iter().enumerate() {
            words[i / 4] |= ((*input as u32 + 1) & 31) << (8 * (i % 4));
        }
        for (i, word) in words.iter().enumerate() {
            self.registers.write(4 + i, *word);
        }
        self.registers.write(2, inputs.len() as u32);
        let control = self.control(0);
        self.registers.write(0, control);
    }

    /// Start filling `buffer` with results on DMA channel `n`, and return.
    /// Each word is a result as [`decode`](Self::decode) reads it. Call
    /// [`start`](Self::start) or [`scan`](Self::scan) first; the converter
    /// waits for the controller, so no result is lost. When the channel is
    /// done, [`stop`](Self::stop) or restart the converter.
    pub fn dma(
        &mut self,
        dma: &mut crate::dma::Dma,
        n: usize,
        buffer: &'static mut [u32],
    ) -> Result<(), crate::dma::Error> {
        let control = self.registers.read(0) & !Self::DMA;
        self.registers.write(0, control);
        let register = self.registers.base as usize + 4;
        dma.from_fabric(n, self.line as usize, register, buffer)?;
        self.registers.write(0, control | Self::DMA);
        Ok(())
    }

    /// Split a word [`dma`](Self::dma) wrote into the input and the result.
    /// The input is 255 when a register was written during the conversion,
    /// as for the first word after a start.
    pub fn decode(word: u32) -> (u8, u16) {
        (
            (((word >> 24) & 31) as u8).wrapping_sub(1),
            word as u16 & 0xfff,
        )
    }

    /// Turn the converter off.
    pub fn stop(&mut self) {
        self.registers.write(0, 0);
    }

    /// The last result, out of [`Self::FULL_SCALE`].
    pub fn last(&self) -> u16 {
        self.registers.read(1) as u16 & 0xfff
    }

    /// The last result and the input it came from, read together. The input
    /// is 255 when a register was written during the conversion.
    pub fn sample(&self) -> (u8, u16) {
        Self::decode(self.registers.read(1))
    }

    /// A conversion of `input` started after this call.
    pub fn read(&mut self, input: u8) -> u16 {
        if self.registers.read(0) != self.control(input) || self.registers.read(2) != 0 {
            self.start(input);
        }
        let first = self.count();
        while self.count().wrapping_sub(first) < 2 {}
        loop {
            let (from, value) = self.sample();
            if from == input {
                return value;
            }
            let now = self.count();
            while self.count() == now {}
        }
    }
}

/// One unit of the chip's comparator: a `cmp0` core, or either half of a
/// `cmp` core.
pub struct Comparator {
    registers: Registers<3>,
    config: usize,
    output: u32,
}

impl Comparator {
    /// # Safety
    /// As [`Registers::at`], for a `cmp0` core.
    pub const unsafe fn at(base: usize) -> Self {
        Self {
            // SAFETY: forwarded to the caller; only registers 0 and 1 are used.
            registers: unsafe { Registers::at(base) },
            config: 0,
            output: 1,
        }
    }

    /// Units 1 and 2 of a `cmp` core.
    ///
    /// # Safety
    /// As [`Registers::at`], for a `cmp` core. The two handles share its
    /// read-only output register and write only their own settings.
    pub const unsafe fn pair(base: usize) -> (Self, Self) {
        // SAFETY: forwarded to the caller.
        unsafe {
            (
                Self {
                    registers: Registers::at(base),
                    config: 0,
                    output: 1,
                },
                Self {
                    registers: Registers::at(base),
                    config: 2,
                    output: 2,
                },
            )
        }
    }

    /// Compare input `plus` (0 to 3) against input `minus` (0 to 7).
    /// Positive input 2 is DAC0 on unit 1; on unit 2 it does not follow
    /// DAC1, and is likely pin IO10. Negative inputs 4 to 7 are a quarter,
    /// half, three quarters and all of the internal reference.
    pub fn enable(&mut self, plus: u8, minus: u8) {
        self.enable_with(plus, minus, false, false);
    }

    /// As [`enable`](Self::enable), with the hysteresis and mode bits.
    /// Measured on both units, hysteresis opens a window of about 50 mV
    /// around a quarter of the reference, narrowing to about 20 mV at three
    /// quarters; the mode bit roughly halves it. What else the mode bit
    /// changes is not known.
    pub fn enable_with(&mut self, plus: u8, minus: u8, hysteresis: bool, mode: bool) {
        self.registers.write(
            self.config,
            1 | (hysteresis as u32) << 1
                | (mode as u32) << 2
                | (plus as u32 & 3) << 4
                | (minus as u32 & 7) << 8,
        );
    }

    /// Turn the comparator off.
    pub fn disable(&mut self) {
        self.registers.write(self.config, 0);
    }

    /// Whether the positive input is the higher.
    pub fn output(&self) -> bool {
        self.registers.read(1) & self.output != 0
    }
}

/// The library `pwm` core: one output with a period and a high time.
pub struct Pwm {
    registers: Registers<7>,
    clock_hz: u32,
}

/// The core's reload word for a count of `ticks` (register 3 or 5) and the
/// upper part of `ticks - 1`, minus 1 (register 4 or 6).
fn pwm_load(ticks: u32) -> (u32, u32) {
    let ticks = ticks & 0x00ff_ffff;
    let less = ticks.wrapping_sub(1) & 0x00ff_ffff;
    let upper = less >> 4;
    let word = less
        | u32::from(upper == 0) << 24
        | u32::from(upper == 1) << 25
        | u32::from(ticks == 1) << 26
        | u32::from(ticks != 0) << 27;
    (word, upper.wrapping_sub(1) & 0x000f_ffff)
}

impl Pwm {
    /// # Safety
    /// As [`Registers::at`], for a `pwm` core clocked at `clock_hz`.
    pub const unsafe fn at(base: usize, clock_hz: u32) -> Self {
        Self {
            // SAFETY: forwarded to the caller.
            registers: unsafe { Registers::at(base) },
            clock_hz,
        }
    }

    /// Set the frequency and the duty cycle in parts per thousand, and start.
    /// The period counter is 24 bits: at 10 MHz the lowest frequency is 1 Hz.
    pub fn set(&mut self, hz: u32, per_mille: u32) {
        let period = (self.clock_hz / hz.max(1)).clamp(2, 0x00ff_ffff);
        let share = per_mille.min(1000);
        let high = period / 1000 * share + period % 1000 * share / 1000;
        self.set_ticks(period, high);
    }

    /// Set the period and the high time in clock ticks, and start.
    pub fn set_ticks(&mut self, period: u32, high: u32) {
        let (word, upper) = pwm_load(period);
        self.registers.write(3, word);
        self.registers.write(4, upper);
        let (word, upper) = pwm_load(high);
        self.registers.write(5, word);
        self.registers.write(6, upper);
        self.registers.write(0, period);
        self.registers.write(1, high);
        self.registers.write(2, 1);
    }

    /// Drive the output low.
    pub fn stop(&mut self) {
        self.registers.write(2, 0);
    }

    /// Period and high time in clock ticks.
    pub fn ticks(&self) -> (u32, u32) {
        (self.registers.read(0), self.registers.read(1))
    }
}

/// The library `spi` core: an SPI controller that sends and receives at once.
/// Drive each device's chip select yourself, from a `gpio` core.
pub struct Spi {
    registers: Registers<2>,
    clock_hz: u32,
    reversed: bool,
}

impl Spi {
    /// # Safety
    /// As [`Registers::at`], for a `spi` core clocked at `clock_hz`.
    pub const unsafe fn at(base: usize, clock_hz: u32) -> Self {
        Self {
            // SAFETY: forwarded to the caller.
            registers: unsafe { Registers::at(base) },
            clock_hz,
            reversed: false,
        }
    }

    /// Set the fastest clock rate, the mode, 0 to 3, and whether the lowest bit
    /// goes first. Returns the rate used, at most half the core's clock.
    pub fn configure(&mut self, hz: u32, mode: u8, lowest_first: bool) -> u32 {
        let half = self
            .clock_hz
            .div_ceil(hz.max(1).saturating_mul(2))
            .clamp(1, 0x1000);
        let (polarity, phase) = (u32::from(mode >> 1 & 1), u32::from(mode & 1));
        let settings = phase << 17 | polarity << 16 | (half - 1);
        self.reversed = lowest_first;
        self.registers.write(1, settings);
        self.clock_hz / (2 * half)
    }

    /// Send a byte and return the one received with it.
    /// Call [`configure`](Self::configure) first.
    pub fn exchange(&mut self, byte: u8) -> u8 {
        let byte = if self.reversed {
            byte.reverse_bits()
        } else {
            byte
        };
        self.registers.write(0, u32::from(byte));
        while self.registers.read(1) != 0 {}
        let byte = self.registers.read(0) as u8;
        if self.reversed {
            byte.reverse_bits()
        } else {
            byte
        }
    }

    /// Send every byte, replacing it with the one received.
    pub fn transfer(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            *byte = self.exchange(*byte);
        }
    }
}

/// The library `scope` core: a logic analyzer recording probes `p0` to `p7`
/// (bit `n` of a sample is `p<n>`) into 512 samples around a trigger.
pub struct Scope {
    registers: Registers<4>,
}

/// Number of samples a [`Scope`] holds.
pub const SCOPE_SAMPLES: usize = 512;

impl Scope {
    /// # Safety
    /// As [`Registers::at`], for a `scope` core.
    pub const unsafe fn at(base: usize) -> Self {
        Self {
            // SAFETY: forwarded to the caller.
            registers: unsafe { Registers::at(base) },
        }
    }

    /// Start recording, one sample every `clocks_per_sample` core clocks.
    /// The trigger is the first sample whose bits under `mask` equal those of
    /// `value` (a zero mask triggers at once); `after` more samples (1 to
    /// 511) are recorded after it.
    pub fn arm(&mut self, mask: u8, value: u8, after: u16, clocks_per_sample: u32) {
        self.registers
            .write(1, clocks_per_sample.clamp(1, 0x1_0000) - 1);
        self.registers.write(3, u32::from(after.clamp(1, 511)));
        self.registers
            .write(0, 1 | u32::from(mask) << 8 | u32::from(value) << 16);
    }

    /// Stop recording.
    pub fn stop(&mut self) {
        self.registers.write(0, 0);
    }

    /// Whether the trigger has been seen.
    pub fn triggered(&self) -> bool {
        self.registers.read(0) & 2 != 0
    }

    /// Whether the recording after the trigger is complete.
    pub fn done(&self) -> bool {
        self.registers.read(0) & 4 != 0
    }

    /// Copy the recording into `samples`, oldest first, and return how many
    /// there are and the index of the trigger sample, if it was seen.
    pub fn read(&mut self, samples: &mut [u8; SCOPE_SAMPLES]) -> (usize, Option<usize>) {
        let state = self.registers.read(3);
        let next = (state & 0x1ff) as usize;
        let trigger = ((state >> 16) & 0x1ff) as usize;
        let (start, count) = if state >> 31 != 0 {
            (next, SCOPE_SAMPLES)
        } else {
            (0, next)
        };
        for (i, sample) in samples.iter_mut().take(count).enumerate() {
            self.registers
                .write(2, ((start + i) % SCOPE_SAMPLES) as u32);
            *sample = self.registers.read(2) as u8;
        }
        let trigger = self
            .triggered()
            .then(|| (trigger + SCOPE_SAMPLES - start) % SCOPE_SAMPLES);
        (count, trigger)
    }
}

/// The library `gpio` core: up to eight pins, each an input or an output.
/// Bit `n` of every mask is pin `p<n>` of the core.
pub struct Gpio {
    registers: Registers<5>,
}

impl Gpio {
    /// # Safety
    /// As [`Registers::at`], for a `gpio` core.
    pub const unsafe fn at(base: usize) -> Self {
        Self {
            // SAFETY: forwarded to the caller.
            registers: unsafe { Registers::at(base) },
        }
    }

    /// Drive the pins in `mask`; the others are inputs.
    pub fn set_outputs(&mut self, mask: u8) {
        self.registers.write(1, u32::from(mask));
    }

    /// Set the level of every output pin.
    pub fn write(&mut self, levels: u8) {
        self.registers.write(0, u32::from(levels));
    }

    /// Set one output pin high or low.
    pub fn set(&mut self, pin: u8, high: bool) {
        let levels = self.registers.read(0) as u8;
        let bit = 1 << (pin & 7);
        self.write(if high { levels | bit } else { levels & !bit });
    }

    /// The levels last set, for the pins that are outputs.
    pub fn levels(&self) -> u8 {
        self.registers.read(0) as u8
    }

    /// The pins being driven.
    pub fn outputs(&self) -> u8 {
        self.registers.read(1) as u8
    }

    /// The pins whose change raises the interrupt.
    pub fn watched(&self) -> u8 {
        self.registers.read(3) as u8
    }

    /// The level on every pin, outputs included.
    pub fn read(&self) -> u8 {
        self.registers.read(2) as u8
    }

    /// Raise the core's interrupt when a pin in `mask` changes level.
    pub fn watch(&mut self, mask: u8) {
        self.registers.write(3, u32::from(mask));
    }

    /// The watched pins that changed since the last call. Taking them lowers
    /// the interrupt.
    pub fn take_changed(&mut self) -> u8 {
        let changed = self.registers.read(4);
        self.registers.write(4, changed);
        changed as u8
    }
}

/// One of the fabric's four interrupt lines to the processor.
///
/// A line interrupts for as long as its core holds it high, so the handler
/// must make the core lower it, or disable the line.
pub struct Interrupt {
    line: u8,
}

// See `irq` about the browser.
#[cfg(not(browser))]
static HANDLERS: [crate::irq::AtomicUsize; 4] = [const { crate::irq::AtomicUsize::new(0) }; 4];

impl Interrupt {
    /// # Safety
    /// The loaded fabric image must drive this line, 0 to 3, and no other
    /// handle for it may exist.
    pub const unsafe fn new(line: u8) -> Self {
        Self { line }
    }

    /// The machine interrupt this line raises: 16 to 19.
    pub const fn cause(&self) -> u32 {
        16 + self.line as u32
    }

    /// Call `handler` from the trap whenever the line is high, and enable it.
    /// The handler runs with interrupts off and must be short.
    pub fn enable(&mut self, handler: fn()) {
        #[cfg(not(browser))]
        HANDLERS[usize::from(self.line)]
            .store(handler as usize, core::sync::atomic::Ordering::Release);
        #[cfg(browser)]
        crate::set_handler(crate::FABRIC_LINES + usize::from(self.line), handler);
        #[cfg(target_arch = "riscv32")]
        // SAFETY: sets this line's enable and the global machine enable; the
        // trap entry and a handler are in place.
        unsafe {
            core::arch::asm!(
                "csrs mie, {mask}",
                "csrsi mstatus, 8",
                mask = in(reg) 1u32 << self.cause(),
                options(nomem, nostack)
            );
        }
    }

    /// Stop the line from interrupting.
    pub fn disable(&mut self) {
        mask(self.cause());
    }

    /// Whether the core holds the line high now.
    pub fn is_pending(&self) -> bool {
        #[cfg(target_arch = "riscv32")]
        {
            let pending: u32;
            // SAFETY: reads a machine CSR.
            unsafe {
                core::arch::asm!("csrr {value}, mip", value = out(reg) pending, options(nomem, nostack));
            }
            pending & 1 << self.cause() != 0
        }
        #[cfg(not(target_arch = "riscv32"))]
        false
    }
}

fn mask(cause: u32) {
    #[cfg(target_arch = "riscv32")]
    // SAFETY: clears one machine interrupt enable.
    unsafe {
        core::arch::asm!("csrc mie, {mask}", mask = in(reg) 1u32 << cause, options(nomem, nostack));
    }
    #[cfg(not(target_arch = "riscv32"))]
    let _ = cause;
}

/// Run the handler of a fabric interrupt. Returns false for any other cause.
#[cfg(not(browser))]
#[cfg_attr(not(target_arch = "riscv32"), allow(dead_code))]
pub(crate) fn dispatch(cause: u32) -> bool {
    if cause & 0x8000_0000 == 0 || !(16..20).contains(&(cause & 0xfff)) {
        return false;
    }
    let line = (cause & 0xfff) - 16;
    match HANDLERS[line as usize].load(core::sync::atomic::Ordering::Acquire) {
        // A line with no handler would interrupt forever.
        0 => mask(16 + line),
        // SAFETY: only `Interrupt::enable` stores here, and it stores a `fn()`.
        handler => unsafe { core::mem::transmute::<usize, fn()>(handler)() },
    }
    true
}
