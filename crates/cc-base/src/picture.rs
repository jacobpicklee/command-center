//! Image files, and changing pictures once they are in memory.

use crate::Image;
use std::path::Path;
use windows::Win32::Foundation::{E_INVALIDARG, GENERIC_READ};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapDecoder, IWICImagingFactory, IWICPalette,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{HSTRING, Result};

const MAX_PIXELS: u64 = 16_000_000;

/// Whatever Windows can decode: PNG, JPEG, BMP, WebP. These need COM on the calling thread, and belong on a worker.
impl Image {
    /// At no more than `longest` px on the longer side.
    pub fn from_file(path: &Path, longest: u32) -> Result<Image> {
        decode(longest, |wic| unsafe {
            wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
        })
    }

    /// The same for a file that is already in memory.
    pub fn from_bytes(bytes: &[u8], longest: u32) -> Result<Image> {
        decode(longest, |wic| unsafe {
            let stream = wic.CreateStream()?;
            // WIC does not copy `bytes`. It is done with them when `decode` returns.
            stream.InitializeFromMemory(bytes)?;
            wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
        })
    }
}

/// WIC works row by row, so a big picture stays out of memory.
fn decode(longest: u32, open: impl FnOnce(&IWICImagingFactory) -> Result<IWICBitmapDecoder>) -> Result<Image> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let frame = open(&wic)?.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || longest == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(E_INVALIDARG.into());
        }
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (w, h) = within(w, h, longest);
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&converter, w, h, WICBitmapInterpolationModeFant)?;
        let mut bgra = vec![0; (w * h * 4) as usize];
        scaler.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        Ok(Image { w, h, bgra })
    }
}

fn within(w: u32, h: u32, longest: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= longest {
        return (w, h);
    }
    let scale = |side: u32| ((u64::from(side) * u64::from(longest) / u64::from(long)) as u32).max(1);
    (scale(w), scale(h))
}

impl Image {
    /// Fits the picture into a `px` square, keeping its shape. Every new pixel is the average of the area it covers,
    /// which keeps thin lines that Direct2D's filter would skip.
    pub fn fit(&self, px: u32) -> Option<Image> {
        let longest = self.w.max(self.h);
        if self.w == 0 || self.h == 0 || px == 0 || self.bgra.len() != (self.w * self.h * 4) as usize {
            return None;
        }
        if self.w == px && self.h == px {
            return Some(self.clone());
        }
        let step = longest as f32 / px as f32;
        // Where the square starts in the source, with the picture in its middle.
        let (left, top) = ((self.w as f32 - longest as f32) / 2.0, (self.h as f32 - longest as f32) / 2.0);
        let columns: Vec<Vec<(usize, f32)>> = (0..px).map(|i| covered(left + i as f32 * step, step, self.w)).collect();
        let mut bgra = Vec::with_capacity((px * px * 4) as usize);
        for y in 0..px {
            let rows = covered(top + y as f32 * step, step, self.h);
            for column in &columns {
                let mut sum = [0.0f32; 4];
                for &(sy, wy) in &rows {
                    for &(sx, wx) in column {
                        let at = (sy * self.w as usize + sx) * 4;
                        for (s, &v) in sum.iter_mut().zip(&self.bgra[at..at + 4]) {
                            *s += f32::from(v) * wx * wy;
                        }
                    }
                }
                bgra.extend(sum.map(|s| (s / (step * step)).round() as u8));
            }
        }
        Some(Image { w: px, h: px, bgra })
    }

    /// The square in the middle.
    pub fn square(&self) -> Image {
        let px = self.w.min(self.h);
        let (left, top) = ((self.w - px) / 2, (self.h - px) / 2);
        let row = |y: u32| {
            let from = ((top + y) * self.w + left) as usize * 4;
            self.bgra.get(from..from + px as usize * 4).unwrap_or_default()
        };
        Image { w: px, h: px, bgra: (0..px).flat_map(row).copied().collect() }
    }

    /// Cuts the corners off, with smooth edges. `radius` is in pixels of this picture.
    pub fn round(&mut self, radius: f32) {
        let (w, h) = (self.w as f32, self.h as f32);
        let radius = radius.clamp(0.0, w.min(h) / 2.0);
        let width = self.w.max(1) as usize;
        for (i, p) in self.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
            let (dx, dy) = (x - x.clamp(radius, w - radius), y - y.clamp(radius, h - radius));
            let inside = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            if inside < 1.0 {
                p.iter_mut().for_each(|c| *c = (f32::from(*c) * inside).round() as u8);
            }
        }
    }
}

/// The source pixels under `from..from + length`, each with how much of it is covered.
fn covered(from: f32, length: f32, count: u32) -> Vec<(usize, f32)> {
    let to = from + length;
    let pixels = from.floor().max(0.0) as u32..(to.ceil().max(0.0) as u32).min(count);
    let part = |i: u32| (to.min(i as f32 + 1.0) - from.max(i as f32)).max(0.0);
    pixels.map(|i| (i as usize, part(i))).filter(|p| p.1 > 0.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [0, 0, 255, 255];

    fn red(w: u32, h: u32) -> Image {
        Image { w, h, bgra: RED.repeat((w * h) as usize) }
    }

    #[test]
    fn any_size_becomes_the_wanted_square() {
        for size in [1, 15, 16, 20, 24, 32, 48, 64, 256] {
            let small = red(size, size).fit(16).unwrap();
            assert_eq!((small.w, small.h), (16, 16));
            assert!(small.bgra.as_chunks::<4>().0.iter().all(|p| *p == RED), "{size}: an even colour stays even");
        }
    }

    #[test]
    fn pixels_are_averaged() {
        let half = Image { w: 2, h: 2, bgra: [RED, [0; 4], RED, [0; 4]].concat() };
        assert_eq!(half.fit(1).unwrap().bgra, [0, 0, 128, 128]);
    }

    #[test]
    fn a_wide_picture_is_centred() {
        let out = red(4, 2).fit(4).unwrap().bgra;
        assert_eq!(out, [vec![0; 16], RED.repeat(8), vec![0; 16]].concat());
    }

    #[test]
    fn broken_pictures_are_refused() {
        let broken = Image { w: 4, h: 4, bgra: vec![0; 8] };
        assert!(Image { w: 0, h: 0, bgra: vec![] }.fit(16).is_none());
        assert!(broken.fit(16).is_none());
        assert!(broken.square().bgra.len() < 64, "cut short, not read past the end");
    }

    #[test]
    fn the_middle_square() {
        let blue = [255, 0, 0, 255];
        let wide = Image { w: 4, h: 1, bgra: [blue, RED, RED, blue].concat() };
        assert_eq!(wide.square().bgra, RED, "one row high, so one pixel");
        assert_eq!(red(3, 5).square(), red(3, 3));
    }

    #[test]
    fn corners_become_transparent() {
        let mut image = red(20, 20);
        image.round(6.0);
        let alpha = |x: usize, y: usize| image.bgra[(y * 20 + x) * 4 + 3];
        assert_eq!([alpha(0, 0), alpha(19, 0), alpha(0, 19), alpha(19, 19)], [0; 4]);
        assert_eq!([alpha(10, 0), alpha(0, 10), alpha(10, 10)], [255; 3]);
        assert!(image.bgra.as_chunks::<4>().0.iter().all(|p| p[2] == p[3]), "still premultiplied");
    }

    #[test]
    fn sizes() {
        assert_eq!(within(16, 16, 32), (16, 16));
        assert_eq!(within(256, 256, 32), (32, 32));
        assert_eq!(within(400, 200, 32), (32, 16));
        assert_eq!(within(10_000, 1, 32), (32, 1));
    }

    #[test]
    fn decodes_from_memory() {
        crate::keep_mta();
        // A 1-bit bitmap, all white, 40 x 20.
        let pixels = 8 * 20u32;
        let mut bmp = b"BM".to_vec();
        for n in [62 + pixels, 0, 62, 40, 40, 20, 1 | 1 << 16, 0, pixels, 0, 0, 2, 0, 0, 0x00FF_FFFF] {
            bmp.extend(n.to_le_bytes());
        }
        bmp.resize((62 + pixels) as usize, 0xFF);
        let image = Image::from_bytes(&bmp, 10).unwrap();
        assert_eq!((image.w, image.h), (10, 5));
        assert!(image.bgra.iter().all(|&b| b == 255));
        assert!(Image::from_bytes(b"not a picture", 10).is_err());
        assert!(Image::from_bytes(b"", 10).is_err());
    }
}
