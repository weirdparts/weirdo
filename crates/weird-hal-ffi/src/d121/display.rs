//! Scanout and drawing over owned framebuffer memory.
use crate::*;
use weird_hal::{
    chip::{display::Scanout, timer},
    embedded_graphics_core::{
        draw_target::DrawTarget,
        geometry::{Point, Size},
        pixelcolor::{Rgb565, raw::RawU16},
        primitives::Rectangle,
    },
    framebuffer::{Rgb565Framebuffer, Rgb565Layout},
};

/// A display controller retaining both scanout buffers across foreign closes.
pub struct Display {
    display: Scanout,
}
impl Display {
    /// Transfer an initialized scanout controller and its framebuffer owners.
    pub fn new(display: Scanout) -> Self {
        Self { display }
    }
    pub(super) fn info(&self) -> WeirdDisplayInfo {
        let t = self.display.timing();
        WeirdDisplayInfo {
            status: WEIRD_OK,
            width: u32::from(t.width),
            height: u32::from(t.height),
        }
    }
    pub(super) fn fill_rect(
        &mut self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        color: u16,
    ) -> Result<(), u32> {
        let t = self.display.timing();
        // Clip in wide integers before handing bounded coordinates to graphics.
        let left = i64::from(x).clamp(0, i64::from(t.width));
        let top = i64::from(y).clamp(0, i64::from(t.height));
        let right = (i64::from(x) + i64::from(width)).clamp(left, i64::from(t.width));
        let bottom = (i64::from(y) + i64::from(height)).clamp(top, i64::from(t.height));
        let layout = Rgb565Layout::new(
            u32::from(t.width),
            u32::from(t.height),
            usize::from(t.stride_words),
        )
        .map_err(|_| WEIRD_IO)?;
        let pixels = self.display.back_buffer_mut().ok_or(WEIRD_BUSY)?;
        let mut frame = Rgb565Framebuffer::new(layout, pixels).map_err(|_| WEIRD_IO)?;
        let rect = Rectangle::new(
            Point::new(left as i32, top as i32),
            Size::new((right - left) as u32, (bottom - top) as u32),
        );
        frame
            .fill_solid(&rect, Rgb565::from(RawU16::new(color)))
            .unwrap();
        Ok(())
    }
    pub(super) fn blit(
        &mut self,
        x: i32,
        y: i32,
        source: &crate::exports::pixels::Pixels<'_>,
    ) -> Result<(), u32> {
        let t = self.display.timing();
        let pixels = self.display.back_buffer_mut().ok_or(WEIRD_BUSY)?;
        source.copy_to(
            x,
            y,
            pixels,
            t.width as usize,
            t.height as usize,
            t.stride_words as usize,
        );
        Ok(())
    }
    pub(super) fn present(&mut self) -> Result<(), u32> {
        self.display.queue_present().map_err(|_| WEIRD_IO)?;
        // Driver retains both buffers, including on timeout. No foreign pointer
        // or buffer view survives this call. Interrupts stay in the caller's state.
        while !self.display.poll_present().map_err(|_| WEIRD_IO)? {
            timer::delay_us(1000);
        }
        Ok(())
    }
}
