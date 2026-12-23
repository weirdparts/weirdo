use super::Rgb565Framebuffer;
use core::convert::Infallible;
use embedded_graphics_core::{
    Pixel,
    draw_target::DrawTarget,
    geometry::{OriginDimensions, Size},
    pixelcolor::{IntoStorage, Rgb565},
    primitives::Rectangle,
};

impl OriginDimensions for Rgb565Framebuffer<'_> {
    fn size(&self) -> Size {
        Size::new(self.layout.width(), self.layout.height())
    }
}

impl DrawTarget for Rgb565Framebuffer<'_> {
    type Color = Rgb565;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Rgb565>>,
    {
        for Pixel(point, color) in pixels {
            // Negative coordinates cast above the maximum accepted dimension.
            let (x, y) = (point.x as u32, point.y as u32);
            if x < self.layout.width() && y < self.layout.height() {
                self.words[y as usize * self.layout.stride() + x as usize] = color.into_storage();
            }
        }
        Ok(())
    }

    fn fill_contiguous<I>(&mut self, area: &Rectangle, colors: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Rgb565>,
    {
        // Consume colors in the ORIGINAL rectangle's row order. Clipping the
        // rectangle first would shift colors whenever its left/top is offscreen.
        // Wide arithmetic also handles rectangles extending beyond i32::MAX.
        if area.size.width == 0 || area.size.height == 0 {
            return Ok(());
        }
        let mut colors = colors.into_iter();
        for row in 0..area.size.height {
            let y = i64::from(area.top_left.y) + i64::from(row);
            for column in 0..area.size.width {
                let Some(color) = colors.next() else {
                    return Ok(());
                };
                let x = i64::from(area.top_left.x) + i64::from(column);
                if x >= 0
                    && y >= 0
                    && x < i64::from(self.layout.width())
                    && y < i64::from(self.layout.height())
                {
                    self.words[y as usize * self.layout.stride() + x as usize] =
                        color.into_storage();
                }
            }
        }
        Ok(())
    }

    fn fill_solid(&mut self, area: &Rectangle, color: Rgb565) -> Result<(), Self::Error> {
        let x0 = i64::from(area.top_left.x).max(0);
        let y0 = i64::from(area.top_left.y).max(0);
        let x1 = (i64::from(area.top_left.x) + i64::from(area.size.width))
            .min(i64::from(self.layout.width()));
        let y1 = (i64::from(area.top_left.y) + i64::from(area.size.height))
            .min(i64::from(self.layout.height()));
        if x0 >= x1 || y0 >= y1 {
            return Ok(());
        }
        let word = color.into_storage();
        for y in y0 as usize..y1 as usize {
            let start = y * self.layout.stride();
            self.words[start + x0 as usize..start + x1 as usize].fill(word);
        }
        Ok(())
    }

    fn clear(&mut self, color: Rgb565) -> Result<(), Self::Error> {
        let word = color.into_storage();
        for row in self.words.chunks_exact_mut(self.layout.stride()) {
            row[..self.layout.width() as usize].fill(word);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framebuffer::Rgb565Layout;
    use embedded_graphics_core::{geometry::Point, pixelcolor::RgbColor};

    #[test]
    fn pixel_colors_and_extreme_coordinates() {
        let mut words = [0xa55a; 8];
        let mut frame =
            Rgb565Framebuffer::new(Rgb565Layout::new(3, 2, 4).unwrap(), &mut words).unwrap();
        frame.clear(Rgb565::BLACK).unwrap();
        frame
            .draw_iter([
                Pixel(Point::new(0, 0), Rgb565::RED),
                Pixel(Point::new(1, 0), Rgb565::GREEN),
                Pixel(Point::new(2, 0), Rgb565::BLUE),
                Pixel(Point::new(-1, 0), Rgb565::WHITE),
                Pixel(Point::new(0, -1), Rgb565::WHITE),
                Pixel(Point::new(3, 0), Rgb565::WHITE),
                Pixel(Point::new(0, 2), Rgb565::WHITE),
                Pixel(Point::new(i32::MIN, i32::MAX), Rgb565::WHITE),
            ])
            .unwrap();
        assert_eq!(
            frame.words(),
            &[0xf800, 0x07e0, 0x001f, 0xa55a, 0, 0, 0, 0xa55a]
        );

        let outside = Rectangle::new(
            Point::new(i32::MAX, i32::MAX),
            Size::new(u32::MAX, u32::MAX),
        );
        frame.fill_solid(&outside, Rgb565::WHITE).unwrap();
        frame.fill_contiguous(&outside, [Rgb565::WHITE; 4]).unwrap();
        assert_eq!(frame.row(0).unwrap(), &[0xf800, 0x07e0, 0x001f]);

        let covering = Rectangle::new(
            Point::new(i32::MIN, i32::MIN),
            Size::new(u32::MAX, u32::MAX),
        );
        frame.fill_solid(&covering, Rgb565::WHITE).unwrap();
        assert_eq!(
            frame.words(),
            &[
                0xffff, 0xffff, 0xffff, 0xa55a, 0xffff, 0xffff, 0xffff, 0xa55a
            ]
        );
        for size in [Size::new(0, u32::MAX), Size::new(u32::MAX, 0)] {
            frame
                .fill_contiguous(
                    &Rectangle::new(Point::zero(), size),
                    core::iter::repeat(Rgb565::BLACK),
                )
                .unwrap();
        }
        assert_eq!(frame.row(0).unwrap(), &[0xffff; 3]);
    }
}
