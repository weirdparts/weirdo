//! Checked, borrowed RGB565 input. Foreign memory is never retained for scanout.
use crate::WEIRD_INVALID_ARGUMENT;

#[cfg_attr(not(any(feature = "display", feature = "host-test")), allow(dead_code))]
pub(crate) struct Pixels<'a> {
    bytes: &'a [u8],
    width: usize,
    height: usize,
    stride: usize,
}
impl<'a> Pixels<'a> {
    pub(crate) fn new(bytes: &'a [u8], width: u32, height: u32, stride: u32) -> Result<Self, u32> {
        let (width, height, stride) = (width as usize, height as usize, stride as usize);
        if width == 0 || height == 0 || stride < width {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        let required = (height - 1)
            .checked_mul(stride)
            .and_then(|n| n.checked_add(width))
            .and_then(|n| n.checked_mul(2))
            .ok_or(WEIRD_INVALID_ARGUMENT)?;
        if bytes.len() < required {
            return Err(WEIRD_INVALID_ARGUMENT);
        }
        Ok(Self {
            bytes,
            width,
            height,
            stride,
        })
    }
    #[cfg(any(feature = "display", feature = "host-test"))]
    pub(crate) fn copy_to(
        &self,
        x: i32,
        y: i32,
        target: &mut [u16],
        width: usize,
        height: usize,
        stride: usize,
    ) {
        let left = i64::from(x).max(0).min(width as i64) as usize;
        let top = i64::from(y).max(0).min(height as i64) as usize;
        let right = (i64::from(x) + self.width as i64)
            .max(left as i64)
            .min(width as i64) as usize;
        let bottom = (i64::from(y) + self.height as i64)
            .max(top as i64)
            .min(height as i64) as usize;
        if left == right || top == bottom {
            return;
        }
        for row in top..bottom {
            let start = ((row as i64 - i64::from(y)) as usize * self.stride
                + (left as i64 - i64::from(x)) as usize)
                * 2;
            for (dst, src) in target[row * stride + left..row * stride + right]
                .iter_mut()
                .zip(self.bytes[start..start + (right - left) * 2].chunks_exact(2))
            {
                *dst = u16::from_le_bytes([src[0], src[1]]);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stride_clip_endian_and_unchanged_padding() {
        let data = [1, 2, 3, 4, 99, 99, 5, 6, 7, 8];
        let p = Pixels::new(&data, 2, 2, 3).unwrap();
        let mut target = [0xffff; 12];
        p.copy_to(-1, 1, &mut target, 2, 3, 4);
        assert_eq!(
            target,
            [
                0xffff, 0xffff, 0xffff, 0xffff, 0x0403, 0xffff, 0xffff, 0xffff, 0x0807, 0xffff,
                0xffff, 0xffff
            ]
        );
        p.copy_to(i32::MIN, i32::MAX, &mut target, 2, 3, 4);
        assert!(Pixels::new(&data[..9], 2, 2, 3).is_err());
        assert!(Pixels::new(&data, 2, 2, 1).is_err());
        assert!(Pixels::new(&data, u32::MAX, u32::MAX, u32::MAX).is_err());
    }
}
