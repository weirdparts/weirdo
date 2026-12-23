//! Experimental D121 continuous RGB scanout from owned, uncached PSRAM regions.
//!
//! Register programming follows the D12x manual and Luban-Lite 77fbe30d.
//! Internal scanout passed 12 alternating RGB565 flips on a D121BAV, with
//! repeatable hardware frame CRCs. The Q343 board profile also passed a physical
//! color-bar test. Other output routes and boards remain hardware-untested.
//! `Internal` output supports controller tests without assigning panel pins.
//! A board package must supply verified wiring
//! and panel timing before using parallel output.

use super::{
    gpio::{Pin, Port},
    mmio,
    psram::Region,
    timer,
};
pub use crate::display_config::Timing;
use crate::{
    calculations::pll_rate,
    display_config::clock,
    scanout_state::{FlipState, Phase},
};

const DE: usize = 0x18a0_0000;
const RGB: usize = 0x1880_0000;
const UPDATE: usize = DE + 8;
const STATUS: usize = DE + 0x1d8;
const TIMEOUT: u64 = 2_000_000; // 500 ms at the 4 MHz core timer

/// Exclusive display engine, RGB interface, and display PLL ownership.
pub struct Instance {
    _private: (),
}
impl Instance {
    pub(crate) const fn new() -> Self {
        Self { _private: () }
    }
}

/// RGB output routing. Pins must be supplied in the documented order.
pub enum Output {
    /// Exercise internal scanout only. Rejects already-muxed RGB pads.
    Internal,
    /// PRGB16_LD: PD8 through PD27, in ascending order.
    Rgb565Low([Pin; 20]),
    /// PRGB16_HD: PD0 through PD15, then PD24 through PD27.
    Rgb565High([Pin; 20]),
    /// PRGB24: PD0 through PD27, in ascending order.
    Rgb888([Pin; 28]),
}

impl Output {
    fn valid(&self) -> bool {
        match self {
            Self::Internal => (0..28).all(|n| mmio::read(mmio::GPIO + 0x380 + n * 4) & 0xf != 2),
            Self::Rgb565Low(pins) => pins
                .iter()
                .enumerate()
                .all(|(i, p)| p.matches(Port::D, i as u8 + 8)),
            Self::Rgb565High(pins) => pins
                .iter()
                .enumerate()
                .all(|(i, p)| p.matches(Port::D, if i < 16 { i as u8 } else { i as u8 + 8 })),
            Self::Rgb888(pins) => pins
                .iter()
                .enumerate()
                .all(|(i, p)| p.matches(Port::D, i as u8)),
        }
    }
    fn format(&self) -> u32 {
        match self {
            Self::Internal | Self::Rgb888(_) => 0,
            Self::Rgb565Low(_) => 3,
            Self::Rgb565High(_) => 4,
        }
    }
    fn configure(self) -> Self {
        match self {
            Self::Internal => Self::Internal,
            Self::Rgb565Low(p) => Self::Rgb565Low(p.map(|p| p.alternate(2))),
            Self::Rgb565High(p) => Self::Rgb565High(p.map(|p| p.alternate(2))),
            Self::Rgb888(p) => Self::Rgb888(p.map(|p| p.alternate(2))),
        }
    }
}

/// RGB output-clock phase relative to the display engine.
#[derive(Clone, Copy)]
#[repr(u32)]
pub enum ClockPhase {
    /// No phase shift.
    Degrees0 = 0,
    /// Quarter cycle.
    Degrees90 = 1,
    /// Half cycle.
    Degrees180 = 2,
    /// Three-quarter cycle.
    Degrees270 = 3,
}

/// Scanout configuration or runtime failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// Invalid dimensions, porches, sync widths, or byte stride.
    Timing,
    /// Requested clock cannot be represented exactly in supported integer mode.
    Clock,
    /// A display clock consumer is already enabled.
    InUse,
    /// Pins do not match the route, or internal output would drive muxed pads.
    Pins,
    /// Buffers are too small, or addresses/row strides are not 64-byte aligned.
    Buffer,
    /// Unexpected DE hardware revision.
    Version,
    /// A previous presentation is still pending.
    Busy,
    /// The display engine could not fetch pixels in time. Buffers stay reserved.
    Underflow,
    /// No completed presentation within 500 ms. Buffers stay reserved.
    Timeout,
    /// A prior failure prevents further drawing and presentation.
    Fault,
}

/// Double-buffered RGB565 scanout, independent of a renderer or executor.
///
/// Owns exactly two stable PSRAM regions. The rest of PSRAM may remain with the
/// application. `back_buffer_mut` never lends front or pending storage.
/// Dropping/forgetting this object does not make its memory or pins available
/// again. There is intentionally no buffer-recovery API until DMA shutdown has
/// been validated. Cancelled async waits retain the pending flip in this object.
pub struct Scanout {
    _instance: Instance,
    _output: Output,
    buffers: [Region; 2],
    timing: Timing,
    words: usize,
    state: FlipState,
    submitted_at: u64,
}

impl Scanout {
    /// Start scanout with buffer zero as the first front buffer.
    ///
    /// Requires the 24 MHz oscillator and 4 MHz core timer used by `chip::init`.
    /// The display PLL must have no enabled consumers. CPU, UART, and PSRAM PLLs
    /// are preserved. Buffer addresses and byte strides must be 64-byte aligned.
    /// Both buffers must contain initialized RGB565 words; spare
    /// capacity is not scanned. Panel reset/initialization/backlight are separate.
    /// Initialization failure consumes the supplied memory and peripheral tokens.
    pub fn new(
        instance: Instance,
        buffers: [Region; 2],
        timing: Timing,
        output: Output,
        phase: ClockPhase,
    ) -> Result<Self, Error> {
        let words = timing.words().ok_or(Error::Timing)?;
        let plan = clock(timing.pixel_clock_hz).ok_or(Error::Clock)?;
        if timing.stride_words & 31 != 0
            || buffers
                .iter()
                .any(|b| b.len_words() < words || b.address() & 63 != 0)
        {
            return Err(Error::Buffer);
        }
        mmio::enable_clock(0x83c, true);
        if !output.valid() {
            return Err(Error::Pins);
        }
        // RGB, MDI, and DE. MDI shares PLL_FRA2 with RGB on D12x.
        if [0x880, 0x884, 0x8c0]
            .iter()
            .any(|o| mmio::read(mmio::CMU + o) & (1 << 8) != 0)
        {
            return Err(Error::InUse);
        }
        let source = pll_rate(mmio::read(mmio::CMU + 4), 24_000_000);
        let divider = source.div_ceil(100_000_000);
        if divider == 0 || divider > 16 {
            return Err(Error::Clock);
        }
        // Private display PLL, integer mode, no spread spectrum. Use the same
        // bias/charge-pump defaults as the vendor PLL driver and PSRAM bring-up.
        mmio::write(mmio::CMU + 0x28, 0x0808_0000 | plan.factors);
        mmio::write(mmio::CMU + 0x68, 0);
        mmio::write(mmio::CMU + 0x88, 0);
        mmio::write(mmio::CMU + 0x28, 0x080d_0000 | plan.factors);
        timer::delay_us(200);
        mmio::write(mmio::CMU + 0x28, 0x081d_0000 | plan.factors);
        mmio::write(mmio::CMU + 0x220, plan.display_divider);
        for (offset, div) in [(0x880, 0), (0x8c0, divider - 1)] {
            mmio::write(mmio::CMU + offset, 0x1000 | div);
            timer::delay_us(10);
            mmio::write(mmio::CMU + offset, 0x3100 | div);
            timer::delay_us(10);
        }
        let mut this = Self {
            _instance: instance,
            _output: output,
            buffers,
            timing,
            words,
            state: FlipState::new(),
            submitted_at: timer::now(),
        };
        if mmio::read(DE + 0x10) & 0xffff != 0x0102 {
            return Err(Error::Version);
        }
        let size = u32::from(timing.height) << 16 | u32::from(timing.width);
        for (offset, value) in [
            (0x1d0, 0),
            (0x1d4, 0),
            (0x008, 0),
            (0x000, 0),
            (0x004, 0),
            (0x0a0, 0x0e01),
            (0x0a4, size),
            (0x0a8, 0xff00_0000),
            (0x0b0, 1),
            (0x0c0, size),
            (0x0c4, 0),
            (0x0c8, u32::from(timing.stride_words) * 2),
            (0x0cc, this.buffers[0].address() as u32),
            (0x104, size),
            (0x10c, 0),
            (0x170, 0x8001_0000), // CRC enabled, vendor soft-reset enable
            (0x1dc, 2 << 16),
            (0x1e0, size),
            (
                0x1e4,
                u32::from(timing.hback) << 16 | u32::from(timing.hfront),
            ),
            (
                0x1e8,
                u32::from(timing.vback) << 16 | u32::from(timing.vfront),
            ),
            (
                0x1ec,
                u32::from(timing.vsync) << 16 | u32::from(timing.hsync),
            ),
            (
                0x1f0,
                u32::from(timing.vsync_high) << 1 | u32::from(timing.hsync_high),
            ),
            (0x88c, 0xd060_d040),
            (0x890, 0x0060_c040),
        ] {
            mmio::write(DE + offset, value);
        }
        mmio::write(RGB + 0x10, phase as u32);
        mmio::write(RGB + 0x20, 0x0210_0210); // R,G,B ordering
        mmio::write(RGB + 0x30, 0);
        // Move pins through a temporary Internal value without duplicating them.
        let output = core::mem::replace(&mut this._output, Output::Internal);
        this._output = output.configure();
        mmio::fence();
        mmio::write(STATUS, 7);
        mmio::write(UPDATE, 1);
        mmio::write(RGB, 1 | this._output.format() << 8);
        mmio::write(DE + 0x1d0, 1);
        // Establish one working frame before allowing CPU access to back storage.
        let mut latched = false;
        loop {
            let update_done = mmio::read(UPDATE) & 1 == 0;
            let status = mmio::read(STATUS);
            mmio::write(STATUS, status & 7);
            if status & 4 != 0 {
                return Err(Error::Underflow);
            }
            if latched && status & 1 != 0 {
                break;
            }
            latched |= update_done;
            if timer::now().wrapping_sub(this.submitted_at) >= TIMEOUT {
                return Err(Error::Timeout);
            }
        }
        mmio::fence();
        Ok(this)
    }

    /// Configured dimensions, stride, clock, and porches.
    pub fn timing(&self) -> Timing {
        self.timing
    }

    /// Borrow the drawable buffer, or `None` while presentation is pending/faulted.
    /// Construct a `weird_hal::framebuffer::Rgb565Framebuffer` over this slice.
    pub fn back_buffer_mut(&mut self) -> Option<&mut [u16]> {
        let index = self.state.writable()?;
        Some(&mut self.buffers[index].words_mut()[..self.words])
    }

    /// Queue the back buffer. Completion is observed separately and is not
    /// implied by a readback of the software-visible framebuffer-address register.
    pub fn queue_present(&mut self) -> Result<(), Error> {
        if self.state.phase() == Phase::Fault {
            return Err(Error::Fault);
        }
        let next = self.state.submit().ok_or(Error::Busy)?;
        mmio::fence(); // uncached CPU pixel writes precede DMA address publication
        mmio::write(UPDATE, 0);
        mmio::write(DE + 0xcc, self.buffers[next].address() as u32);
        mmio::write(STATUS, 1); // discard earlier vblank before submission
        self.submitted_at = timer::now();
        mmio::write(UPDATE, 1);
        Ok(())
    }

    /// Poll latch acknowledgement and then a fresh vertical blank. This retains
    /// the old front for an additional boundary, trading latency for conservative
    /// retirement. No interrupts are required. `true` means the back is writable.
    pub fn poll_present(&mut self) -> Result<bool, Error> {
        if self.state.phase() == Phase::Fault {
            return Err(Error::Fault);
        }
        let latched = mmio::read(UPDATE) & 1 == 0;
        let status = mmio::read(STATUS);
        mmio::write(STATUS, status & 7);
        self.state
            .observe(latched, status & 1 != 0, status & 4 != 0);
        if status & 4 != 0 {
            return Err(Error::Underflow);
        }
        if self.state.phase() == Phase::Idle {
            // Observing device completion must precede later CPU pixel writes.
            mmio::fence();
            return Ok(true);
        }
        if timer::now().wrapping_sub(self.submitted_at) >= TIMEOUT {
            self.state.observe(false, false, true);
            return Err(Error::Timeout);
        }
        Ok(false)
    }

    /// Await an already-queued presentation using an executor's async delay.
    /// Pass Embassy's `Delay` for Embassy applications. Cancellation keeps buffer
    /// ownership in `self`; call this again or `poll_present` to finish the flip.
    /// Polling sleeps for 1 ms. A future IRQ implementation can retain this API.
    #[cfg(feature = "async")]
    pub async fn wait_present<D: embedded_hal_async::delay::DelayNs>(
        &mut self,
        delay: &mut D,
    ) -> Result<(), Error> {
        while !self.poll_present()? {
            delay.delay_ms(1).await;
        }
        Ok(())
    }

    /// Most recently completed frame's hardware CRC, for diagnostics only.
    pub fn frame_crc(&self) -> u32 {
        mmio::read(DE + 0x194)
    }
}

impl Drop for Scanout {
    fn drop(&mut self) {
        mmio::write(DE + 0x1d0, 0);
        mmio::write(RGB, 0);
        mmio::fence();
        // No reclamation: even outstanding reads cannot outlive valid storage.
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}
impl core::error::Error for Error {}
