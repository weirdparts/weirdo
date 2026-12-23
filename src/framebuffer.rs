//! CPU-owned framebuffer storage, independent of any chip or graphics library.
//!
//! These types validate the layout of initialized memory borrowed from a caller.
//! They do not initialize PSRAM, allocate memory, establish DMA reachability,
//! synchronize caches, or submit buffers to a display controller. A hardware
//! backend must enforce those requirements before using this memory for scanout.

/// Invalid framebuffer dimensions or storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutError {
    /// Dimensions must be nonzero and fit signed 32-bit drawing coordinates.
    InvalidDimensions,
    /// The row stride must be at least the visible width, in pixels.
    StrideTooSmall,
    /// The backing storage size cannot be represented on this target.
    SizeOverflow,
    /// The slice does not contain enough words for every row, including padding.
    BufferTooSmall,
}

/// Checked layout for native `u16` RGB565 pixels, including trailing row padding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb565Layout {
    width: u32,
    height: u32,
    stride: usize,
    words: usize,
}

impl Rgb565Layout {
    /// Validate dimensions and a row stride measured in `u16` pixels, not bytes.
    ///
    /// Every row occupies `stride` words, including the last row. The resulting
    /// byte count is also checked against Rust's maximum slice size.
    pub fn new(width: u32, height: u32, stride: usize) -> Result<Self, LayoutError> {
        if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(LayoutError::InvalidDimensions);
        }
        let width_usize = usize::try_from(width).map_err(|_| LayoutError::SizeOverflow)?;
        let height_usize = usize::try_from(height).map_err(|_| LayoutError::SizeOverflow)?;
        if stride < width_usize {
            return Err(LayoutError::StrideTooSmall);
        }
        let words = stride
            .checked_mul(height_usize)
            .ok_or(LayoutError::SizeOverflow)?;
        let bytes = words.checked_mul(2).ok_or(LayoutError::SizeOverflow)?;
        if bytes > isize::MAX as usize {
            return Err(LayoutError::SizeOverflow);
        }
        Ok(Self {
            width,
            height,
            stride,
            words,
        })
    }

    /// Visible width in pixels.
    pub const fn width(self) -> u32 {
        self.width
    }
    /// Visible height in pixels.
    pub const fn height(self) -> u32 {
        self.height
    }
    /// Distance between row starts, in `u16` words.
    pub const fn stride(self) -> usize {
        self.stride
    }
    /// Required storage in `u16` words, including row padding.
    pub const fn required_words(self) -> usize {
        self.words
    }
    /// Required storage in bytes, including row padding.
    pub const fn required_bytes(self) -> usize {
        self.words * 2
    }
}

/// Exclusive CPU access to initialized RGB565 storage supplied by the caller.
///
/// Each word encodes red in bits 15..11, green in 10..5, and blue in 4..0.
/// Memory uses native-endian `u16` words. A transport must explicitly handle
/// byte order; these words are not automatically an SPI wire-format buffer.
///
/// With `embedded-graphics`, this implements `DrawTarget<Color = Rgb565>`.
/// Drawing clips to visible dimensions and leaves row padding untouched.
/// Storage beyond [`Rgb565Layout::required_words`] is not exposed by this view.
///
/// No DMA safety is implied by constructing a view. A future display backend
/// must lend this view only while the CPU has exclusive access to its buffer.
#[derive(Debug)]
pub struct Rgb565Framebuffer<'a> {
    layout: Rgb565Layout,
    words: &'a mut [u16],
}

impl<'a> Rgb565Framebuffer<'a> {
    /// Borrow existing storage without clearing or allocating it.
    pub fn new(layout: Rgb565Layout, words: &'a mut [u16]) -> Result<Self, LayoutError> {
        let words = words
            .get_mut(..layout.words)
            .ok_or(LayoutError::BufferTooSmall)?;
        Ok(Self { layout, words })
    }

    /// Checked dimensions and row stride.
    pub const fn layout(&self) -> Rgb565Layout {
        self.layout
    }
    /// All storage in this view, including row padding.
    pub fn words(&self) -> &[u16] {
        self.words
    }
    /// Mutable storage for other CPU renderers, including row padding.
    pub fn words_mut(&mut self) -> &mut [u16] {
        self.words
    }
    /// Visible pixels of a row, excluding padding; `None` outside the image.
    pub fn row(&self, y: u32) -> Option<&[u16]> {
        if y >= self.layout.height {
            return None;
        }
        let start = y as usize * self.layout.stride;
        Some(&self.words[start..start + self.layout.width as usize])
    }
    /// Mutable visible pixels of a row, excluding padding.
    pub fn row_mut(&mut self, y: u32) -> Option<&mut [u16]> {
        if y >= self.layout.height {
            return None;
        }
        let start = y as usize * self.layout.stride;
        Some(&mut self.words[start..start + self.layout.width as usize])
    }
}

#[cfg(feature = "embedded-graphics")]
mod graphics;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_dimensions_stride_and_overflow() {
        for (w, h) in [(0, 1), (1, 0), (u32::MAX, 1), (1, u32::MAX)] {
            assert_eq!(
                Rgb565Layout::new(w, h, 1),
                Err(LayoutError::InvalidDimensions)
            );
        }
        assert_eq!(Rgb565Layout::new(3, 2, 2), Err(LayoutError::StrideTooSmall));
        assert_eq!(
            Rgb565Layout::new(1, 2, usize::MAX),
            Err(LayoutError::SizeOverflow)
        );
        assert_eq!(
            Rgb565Layout::new(1, 1, isize::MAX as usize),
            Err(LayoutError::SizeOverflow)
        );
    }

    #[test]
    fn rows_exclude_padding_and_short_storage_is_rejected() {
        let layout = Rgb565Layout::new(2, 2, 3).unwrap();
        assert_eq!(layout.required_words(), 6);
        assert_eq!(layout.required_bytes(), 12);
        assert!(matches!(
            Rgb565Framebuffer::new(layout, &mut [0; 5]),
            Err(LayoutError::BufferTooSmall)
        ));
        let mut words = [0xdead; 7];
        {
            let mut frame = Rgb565Framebuffer::new(layout, &mut words).unwrap();
            frame.row_mut(1).unwrap().copy_from_slice(&[0xf800, 0x07e0]);
            assert_eq!(frame.row(1), Some([0xf800, 0x07e0].as_slice()));
            assert_eq!(frame.words().len(), 6);
            assert_eq!(frame.row(2), None);
            assert_eq!(frame.row_mut(u32::MAX), None);
        }
        assert_eq!(
            words,
            [0xdead, 0xdead, 0xdead, 0xf800, 0x07e0, 0xdead, 0xdead]
        );
    }
}
