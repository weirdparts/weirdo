//! Checked D121 RGB timing and exact integer clock calculation.

/// Continuous parallel-RGB timing. Units are pixels horizontally and lines
/// vertically. Stride is in native RGB565 words, including row padding.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, allow(dead_code))] // These fields are consumed by target-only MMIO code.
pub struct Timing {
    /// Visible pixels per row.
    pub width: u16,
    /// Visible rows per frame.
    pub height: u16,
    /// Allocated RGB565 words per row.
    pub stride_words: u16,
    /// Requested pixel frequency. Only exactly representable rates are accepted.
    pub pixel_clock_hz: u32,
    /// Horizontal front porch.
    pub hfront: u16,
    /// Horizontal back porch.
    pub hback: u16,
    /// Horizontal sync pulse width.
    pub hsync: u16,
    /// Vertical front porch.
    pub vfront: u16,
    /// Vertical back porch.
    pub vback: u16,
    /// Vertical sync pulse width.
    pub vsync: u16,
    /// HSYNC active high when true.
    pub hsync_high: bool,
    /// VSYNC active high when true.
    pub vsync_high: bool,
}

impl Timing {
    pub(crate) fn words(self) -> Option<usize> {
        if self.width == 0
            || self.height == 0
            || self.width > 4096
            || self.height > 4096
            || self.stride_words < self.width
            || self.stride_words > 0x3fff
            || self.hsync == 0
            || self.vsync == 0
            || self.hsync > 0x7ff
            || self.vsync > 0x7ff
            || [self.hfront, self.hback, self.vfront, self.vback]
                .iter()
                .any(|v| *v > 0x1fff)
            || u32::from(self.width)
                + u32::from(self.hfront)
                + u32::from(self.hback)
                + u32::from(self.hsync)
                > 0x1fff
            || u32::from(self.height)
                + u32::from(self.vfront)
                + u32::from(self.vback)
                + u32::from(self.vsync)
                > 0x1fff
        {
            return None;
        }
        usize::from(self.stride_words).checked_mul(usize::from(self.height))
    }
}

pub(crate) struct Clock {
    pub(crate) factors: u32,
    pub(crate) display_divider: u32,
}

pub(crate) fn clock(pixel_hz: u32) -> Option<Clock> {
    // D12x PRGB uses SCLK = 2 * pixel clock. PLL VCO range comes from the
    // D12x manual, section 8.1.3. Integer mode avoids unverified SSC settings.
    if pixel_hz == 0 || pixel_hz > 100_000_000 {
        return None;
    }
    for divn in 0..=7 {
        let output = u64::from(pixel_hz) * 2 * (1u64 << divn);
        if output < 360_000_000 {
            continue;
        } // Vendor display PLL minimum.
        for m in 1..=4u64 {
            let vco = output * m;
            if !(720_000_000..=1_584_000_000).contains(&vco) {
                continue;
            }
            for p in 1..=2u64 {
                let scaled = vco * p;
                if !scaled.is_multiple_of(24_000_000) {
                    continue;
                }
                let n = scaled / 24_000_000;
                if !(1..=256).contains(&n) {
                    continue;
                }
                return Some(Clock {
                    factors: ((n - 1) << 8 | (m - 1) << 4 | (p - 1)) as u32,
                    display_divider: divn | (1 << 4), // SCLK / 2 pixel clock
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_clocks_have_valid_vco_and_reconstruct_requested_rate() {
        for hz in (1_000_000..=100_000_000).step_by(125_000) {
            if let Some(c) = clock(hz) {
                let n = u64::from((c.factors >> 8) & 255) + 1;
                let m = u64::from((c.factors >> 4) & 3) + 1;
                let p = u64::from(c.factors & 1) + 1;
                let vco = 24_000_000 * n / p;
                assert!((720_000_000..=1_584_000_000).contains(&vco));
                assert_eq!(vco / m / (1 << (c.display_divider & 7)) / 2, u64::from(hz));
            }
        }
        assert!(clock(9_000_000).is_some());
        assert!(clock(0).is_none());
        assert!(clock(9_000_001).is_none());
        assert!(clock(u32::MAX).is_none());
    }
    #[test]
    fn reject_truncated_register_fields_and_row_storage() {
        let t = Timing {
            width: 480,
            height: 272,
            stride_words: 480,
            pixel_clock_hz: 9_000_000,
            hfront: 8,
            hback: 43,
            hsync: 4,
            vfront: 8,
            vback: 12,
            vsync: 4,
            hsync_high: false,
            vsync_high: false,
        };
        assert_eq!(t.words(), Some(480 * 272));
        for bad in [
            Timing { width: 0, ..t },
            Timing {
                stride_words: 479,
                ..t
            },
            Timing { hsync: 2048, ..t },
            Timing { hback: 8191, ..t },
            Timing { height: 4097, ..t },
            Timing {
                stride_words: 16384,
                ..t
            },
        ] {
            assert_eq!(bad.words(), None);
        }
    }
}
