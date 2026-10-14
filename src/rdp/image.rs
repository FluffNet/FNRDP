//! Clipboard pixels owned by Rust; PNG uses the system libpng, DIB stays in Rust.
use super::abi::*;
use crate::clipboard::{MAX_IMAGE, bitmap_file, dimensions};
#[derive(Default, Clone)]
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}
impl Image {
    pub fn new(width: i32, height: i32, pixels: &[u8]) -> Self {
        if !dimensions(width, height, pixels.len())
            || pixels.len() != width as usize * height as usize * 4
        {
            return Self::default();
        }
        Self {
            width,
            height,
            pixels: pixels.to_vec(),
        }
    }
    pub fn encode(&self, kind: i32) -> Vec<u8> {
        if self.pixels.is_empty() {
            return Vec::new();
        }
        if kind == 2 {
            // Match Windows' canonical CF_DIB: bottom-up 24-bit BGR with DWORD padding.
            // Alpha remains available through the advertised PNG format.
            let stride = (self.width as usize * 3).div_ceil(4) * 4;
            let mut out = vec![0u8; 40 + stride * self.height as usize];
            out[0..4].copy_from_slice(&40u32.to_le_bytes());
            out[4..8].copy_from_slice(&self.width.to_le_bytes());
            out[8..12].copy_from_slice(&self.height.to_le_bytes());
            out[12..14].copy_from_slice(&1u16.to_le_bytes());
            out[14..16].copy_from_slice(&24u16.to_le_bytes());
            out[20..24].copy_from_slice(&((stride * self.height as usize) as u32).to_le_bytes());
            for y in 0..self.height as usize {
                for x in 0..self.width as usize {
                    let from = (y * self.width as usize + x) * 4;
                    let to = 40 + (self.height as usize - 1 - y) * stride + x * 3;
                    out[to..to + 3].copy_from_slice(&self.pixels[from..from + 3]);
                }
            }
            return out;
        }
        if kind != 1 {
            return Vec::new();
        }
        unsafe {
            let mut png: PngImage = zero();
            png.version = PNG_IMAGE_VERSION;
            png.width = self.width as u32;
            png.height = self.height as u32;
            png.format = PNG_FORMAT_BGRA;
            let mut size = 0;
            let mut data = Vec::new();
            if png_image_write_to_memory(
                &mut png,
                std::ptr::null_mut(),
                &mut size,
                0,
                self.pixels.as_ptr().cast(),
                0,
                std::ptr::null(),
            ) != 0
                && size <= MAX_IMAGE
            {
                data.resize(size, 0);
                if png_image_write_to_memory(
                    &mut png,
                    data.as_mut_ptr().cast(),
                    &mut size,
                    0,
                    self.pixels.as_ptr().cast(),
                    0,
                    std::ptr::null(),
                ) == 0
                {
                    data.clear();
                } else {
                    data.truncate(size);
                }
            }
            png_image_free(&mut png);
            data
        }
    }
    pub fn decode(data: &[u8], kind: i32) -> Self {
        if data.is_empty() || data.len() > MAX_IMAGE {
            return Self::default();
        }
        if kind != 1 {
            return dib(data).unwrap_or_default();
        }
        unsafe {
            let mut png: PngImage = zero();
            png.version = PNG_IMAGE_VERSION;
            let mut image = Self::default();
            if png_image_begin_read_from_memory(&mut png, data.as_ptr().cast(), data.len()) != 0
                && dimensions(png.width as i32, png.height as i32, data.len())
            {
                png.format = PNG_FORMAT_BGRA;
                let mut pixels = vec![0; png.width as usize * png.height as usize * 4];
                if png_image_finish_read(
                    &mut png,
                    std::ptr::null(),
                    pixels.as_mut_ptr().cast(),
                    0,
                    std::ptr::null_mut(),
                ) != 0
                {
                    image = Self {
                        width: png.width as i32,
                        height: png.height as i32,
                        pixels,
                    };
                }
            }
            png_image_free(&mut png);
            image
        }
    }
}
fn dib(data: &[u8]) -> Option<Image> {
    let file = bitmap_file(data)?;
    let at = |p| Some(u32::from_le_bytes(data.get(p..p + 4)?.try_into().ok()?));
    let short = |p| Some(u16::from_le_bytes(data.get(p..p + 2)?.try_into().ok()?));
    let header = at(0)? as usize;
    let core = header == 12;
    let (w, h) = if core {
        (short(4)? as i32, short(6)? as i32)
    } else {
        (at(4)? as i32, at(8)? as i32)
    };
    if !dimensions(w, h, data.len()) || short(if core { 8 } else { 12 })? != 1 {
        return None;
    }
    let bits = short(if core { 10 } else { 14 })? as usize;
    let compression = if core { 0 } else { at(16)? };
    if !matches!(compression, 0 | 3 | 6) {
        return None;
    }
    let offset = u32::from_le_bytes(file[10..14].try_into().ok()?) as usize - 14;
    let stride = (w as usize * bits).div_ceil(32) * 4;
    let height = h.unsigned_abs() as usize;
    if offset.checked_add(stride.checked_mul(height)?)? > data.len() {
        return None;
    }
    let masks = if compression == 3 || compression == 6 {
        [
            at(40)?,
            at(44)?,
            at(48)?,
            if header >= 56 || compression == 6 {
                at(52)?
            } else {
                0
            },
        ]
    } else if bits == 16 {
        [0x7c00, 0x3e0, 0x1f, 0]
    } else {
        [0xff0000, 0xff00, 0xff, 0]
    };
    if (compression == 3 || compression == 6)
        && (masks[..3].contains(&0)
            || masks[0] & masks[1] != 0
            || masks[1] & masks[2] != 0
            || masks[0] & masks[2] != 0)
    {
        return None;
    }
    let channel = |pixel: u32, mask: u32| -> u8 {
        if mask == 0 {
            return 255;
        }
        let value = (pixel & mask) >> mask.trailing_zeros();
        let max = mask >> mask.trailing_zeros();
        ((value as u64 * 255) / max as u64) as u8
    };
    let mut pixels = vec![0; w as usize * height * 4];
    for y in 0..height {
        let row = offset + if h > 0 { height - 1 - y } else { y } * stride;
        for x in 0..w as usize {
            let color = if bits <= 8 {
                let bit = x * bits;
                let index = ((data[row + bit / 8] >> (8 - bits - bit % 8))
                    & ((1u16 << bits) - 1) as u8) as usize;
                let p = header + index * if core { 3 } else { 4 };
                if p + 3 > offset {
                    return None;
                }
                [data[p], data[p + 1], data[p + 2], 255]
            } else if bits == 24 {
                let p = row + x * 3;
                [data[p], data[p + 1], data[p + 2], 255]
            } else {
                let p = row + x * (bits / 8);
                let value = if bits == 16 { short(p)? as u32 } else { at(p)? };
                [
                    channel(value, masks[2]),
                    channel(value, masks[1]),
                    channel(value, masks[0]),
                    channel(value, masks[3]),
                ]
            };
            pixels[(y * w as usize + x) * 4..(y * w as usize + x) * 4 + 4].copy_from_slice(&color);
        }
    }
    Some(Image {
        width: w,
        height: height as i32,
        pixels,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn u32_at(v: &mut [u8], p: usize, n: u32) {
        v[p..p + 4].copy_from_slice(&n.to_le_bytes());
    }
    fn u16_at(v: &mut [u8], p: usize, n: u16) {
        v[p..p + 2].copy_from_slice(&n.to_le_bytes());
    }
    #[test]
    fn png_alpha_and_dib_rgb_orientation() {
        let mut pixels = Vec::new();
        for y in 0..3 {
            for x in 0..5 {
                pixels.extend_from_slice(&[149, y * 83, x * 41, x * 37 + 50]);
            }
        }
        let image = Image::new(5, 3, &pixels);
        assert_eq!(Image::decode(&image.encode(1), 1).pixels, pixels);
        let decoded = Image::decode(&image.encode(2), 2);
        for (a, b) in pixels.chunks_exact(4).zip(decoded.pixels.chunks_exact(4)) {
            assert_eq!(&a[..3], &b[..3]);
            assert_eq!(b[3], 255);
        }
    }
    #[test]
    fn indexed_top_down_padding_and_dib_v5_masks() {
        let mut indexed = vec![0; 56];
        u32_at(&mut indexed, 0, 40);
        u32_at(&mut indexed, 4, 3);
        u32_at(&mut indexed, 8, (-2i32) as u32);
        u16_at(&mut indexed, 12, 1);
        u16_at(&mut indexed, 14, 8);
        u32_at(&mut indexed, 20, 8);
        u32_at(&mut indexed, 32, 2);
        u32_at(&mut indexed, 40, 0xff0000);
        u32_at(&mut indexed, 44, 0x00ff00);
        indexed[49] = 1;
        indexed[52] = 1;
        indexed[54] = 1;
        let image = Image::decode(&indexed, 2);
        assert_eq!((image.width, image.height), (3, 2));
        assert_eq!(&image.pixels[0..8], &[0, 0, 255, 255, 0, 255, 0, 255]);
        assert_eq!(&image.pixels[12..16], &[0, 255, 0, 255]);
        u32_at(&mut indexed, 4, 0x7fffffff);
        assert!(Image::decode(&indexed, 2).pixels.is_empty());
        let mut v5 = vec![0; 140];
        u32_at(&mut v5, 0, 124);
        u32_at(&mut v5, 4, 2);
        u32_at(&mut v5, 8, (-2i32) as u32);
        u16_at(&mut v5, 12, 1);
        u16_at(&mut v5, 14, 32);
        u32_at(&mut v5, 16, 3);
        u32_at(&mut v5, 20, 16);
        for (p, n) in [
            (40, 0xff0000),
            (44, 0xff00),
            (48, 0xff),
            (52, 0xff000000),
            (56, 0x73524742),
            (124, 0xffff0000),
            (128, 0xff00ff00),
            (132, 0xff0000ff),
            (136, 0xffffffff),
        ] {
            u32_at(&mut v5, p, n)
        }
        let image = Image::decode(&v5, 3);
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(&image.pixels[0..4], &[0, 0, 255, 255]);
        assert_eq!(&image.pixels[8..12], &[255, 0, 0, 255]);
        assert!(Image::decode(&v5[..20], 3).pixels.is_empty());
        assert!(Image::decode(b"invalid", 1).pixels.is_empty());
        assert!(!dimensions(8192, 2049, 8192 * 2049));
    }
    #[test]
    fn image_roundtrip_uses_rust_and_system_png() {
        let i = Image::new(2, 1, &[0, 0, 255, 255, 0, 255, 0, 255]);
        for kind in [1, 2] {
            let j = Image::decode(&i.encode(kind), kind);
            assert_eq!(j.pixels, i.pixels);
            assert_eq!((j.width, j.height), (2, 1));
        }
    }
    #[test]
    fn rejects_truncated_and_hostile_images() {
        for n in 0..128 {
            assert!(Image::decode(&vec![255; n], 2).pixels.is_empty());
        }
        assert!(Image::new(16384, 16384, &[]).pixels.is_empty());
    }
}
